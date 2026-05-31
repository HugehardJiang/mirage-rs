use crate::{
    auth::{Authenticator, MirageAuthenticator},
    config::{ClientConfig, ServerConfig},
    error::{MirageError, Result},
    frame::{Frame, FrameCodec},
    mux::DEFAULT_CHANNEL_CAPACITY,
    socks5::{decode_open_payload, TargetAddr},
    transport::TransportSession,
};
use bytes::{Bytes, BytesMut};
use futures_util::StreamExt;
use http_body_util::{BodyExt, StreamBody};
use hyper::{
    body::{Frame as BodyFrame, Incoming},
    client::conn::http2,
    header::{AUTHORIZATION, CONTENT_TYPE},
    service::service_fn,
    Method, Request, Response, StatusCode,
};
use hyper_util::{rt::TokioExecutor, rt::TokioIo, server::conn::auto};
use std::{
    convert::Infallible, future::Future, io::BufReader, pin::Pin, sync::Arc, time::Duration,
};
use tokio::{
    fs,
    net::{TcpListener, TcpStream},
    sync::mpsc,
};
use tokio_rustls::{
    rustls::{
        pki_types::{CertificateDer, PrivateKeyDer, ServerName},
        ClientConfig as RustlsClientConfig, RootCertStore, ServerConfig as RustlsServerConfig,
    },
    TlsAcceptor, TlsConnector,
};
use tokio_stream::wrappers::ReceiverStream;
use webpki_roots::TLS_SERVER_ROOTS;

type BoxBody = http_body_util::combinators::BoxBody<Bytes, Infallible>;
pub type TunnelFuture = Pin<Box<dyn Future<Output = Result<()>> + Send>>;
pub type TunnelHandler = Arc<
    dyn Fn(TargetAddr, u32, mpsc::Receiver<Frame>, mpsc::Sender<Frame>) -> TunnelFuture
        + Send
        + Sync,
>;

pub async fn connect_h2(client: &ClientConfig) -> Result<TransportSession> {
    let addr = format!("{}:{}", client.remote.server, client.remote.port);
    let tcp = TcpStream::connect(addr).await?;
    let mut roots = RootCertStore::empty();
    roots.extend(TLS_SERVER_ROOTS.iter().cloned());
    let mut tls = RustlsClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth();
    tls.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    let connector = TlsConnector::from(Arc::new(tls));
    let server_name = ServerName::try_from(client.remote.server_name.clone())
        .map_err(|_| MirageError::Tls("invalid server name".into()))?;
    let tls_stream = connector
        .connect(server_name, tcp)
        .await
        .map_err(|err| MirageError::Tls(err.to_string()))?;

    let (mut sender, conn) = http2::Builder::new(TokioExecutor::new())
        .handshake(TokioIo::new(tls_stream))
        .await?;
    tokio::spawn(async move {
        if let Err(err) = conn.await {
            tracing::debug!("h2 client connection ended: {err}");
        }
    });

    let auth = MirageAuthenticator::new(
        &client.auth.auth_key_base64,
        Duration::from_secs(300),
        Duration::from_secs(120),
    )?;
    let authz = auth.build_header("POST", &client.remote.path, &client.auth.client_id)?;

    let (wire_tx, wire_rx) = mpsc::channel::<Frame>(DEFAULT_CHANNEL_CAPACITY);
    let outbound_stream = ReceiverStream::new(wire_rx).map(|frame| {
        let mut buf = BytesMut::new();
        let _ = frame.encode(&mut buf);
        Ok::<_, Infallible>(BodyFrame::data(buf.freeze()))
    });
    let body = BodyExt::boxed(StreamBody::new(outbound_stream));
    let req = Request::builder()
        .method(Method::POST)
        .uri(client.remote.path.clone())
        .header(CONTENT_TYPE, "application/octet-stream")
        .header(AUTHORIZATION, authz)
        .body(body)?;
    let resp = sender.send_request(req).await?;
    if resp.status() != StatusCode::OK {
        return Err(MirageError::Protocol(format!(
            "unexpected h2 status {}",
            resp.status()
        )));
    }
    let inbound_rx = spawn_body_reader(resp.into_body());
    Ok(TransportSession::new(wire_tx, inbound_rx))
}

fn spawn_body_reader(body: Incoming) -> mpsc::Receiver<Frame> {
    let (tx, rx) = mpsc::channel(DEFAULT_CHANNEL_CAPACITY);
    tokio::spawn(async move {
        let mut body = body;
        let mut codec = FrameCodec::default();
        while let Some(next) = body.frame().await {
            match next {
                Ok(frame) => {
                    if let Ok(data) = frame.into_data() {
                        codec.push(&data);
                        loop {
                            match codec.next_frame() {
                                Ok(Some(frame)) => {
                                    if tx.send(frame).await.is_err() {
                                        return;
                                    }
                                }
                                Ok(None) => break,
                                Err(err) => {
                                    tracing::warn!("frame decode error: {err}");
                                    return;
                                }
                            }
                        }
                    }
                }
                Err(err) => {
                    tracing::debug!("h2 body read ended: {err}");
                    return;
                }
            }
        }
    });
    rx
}

pub async fn run_h2_server(config: ServerConfig, on_tunnel: TunnelHandler) -> Result<()> {
    let listener = TcpListener::bind(&config.listen.addr).await?;
    let tls = load_server_tls(&config).await?;
    let acceptor = TlsAcceptor::from(Arc::new(tls));
    loop {
        let (tcp, _) = listener.accept().await?;
        let acceptor = acceptor.clone();
        let cfg = config.clone();
        let on_tunnel = on_tunnel.clone();
        tokio::spawn(async move {
            match acceptor.accept(tcp).await {
                Ok(stream) => {
                    let io = TokioIo::new(stream);
                    let service =
                        service_fn(move |req| handle_request(req, cfg.clone(), on_tunnel.clone()));
                    let builder = auto::Builder::new(TokioExecutor::new());
                    if let Err(err) = builder.serve_connection_with_upgrades(io, service).await {
                        tracing::debug!("server connection ended: {err}");
                    }
                }
                Err(err) => tracing::debug!("tls accept failed: {err}"),
            }
        });
    }
}

async fn handle_request(
    req: Request<Incoming>,
    config: ServerConfig,
    on_tunnel: TunnelHandler,
) -> std::result::Result<Response<BoxBody>, Infallible> {
    if req.method() == Method::POST && req.uri().path() == config.mirage.path {
        let auth = MirageAuthenticator::new(
            &config.auth.auth_key_base64,
            Duration::from_secs(config.auth.replay_cache_seconds),
            Duration::from_secs(config.auth.timestamp_skew_seconds),
        );
        if let (Some(header), Ok(auth)) = (req.headers().get(AUTHORIZATION), auth) {
            if auth
                .verify_header(
                    req.method().as_str(),
                    req.uri().path(),
                    header.to_str().unwrap_or_default(),
                )
                .await
                .is_ok()
            {
                let body = tunnel_response(req.into_body(), on_tunnel).await;
                return Ok(Response::builder()
                    .status(StatusCode::OK)
                    .body(body)
                    .expect("response"));
            }
        }
    }
    Ok(static_fallback(&config))
}

async fn tunnel_response(body: Incoming, on_tunnel: TunnelHandler) -> BoxBody {
    let (to_client_tx, to_client_rx) = mpsc::channel::<Frame>(DEFAULT_CHANNEL_CAPACITY);
    let stream = ReceiverStream::new(to_client_rx).map(|frame| {
        let mut buf = BytesMut::new();
        let _ = frame.encode(&mut buf);
        Ok::<_, Infallible>(BodyFrame::data(buf.freeze()))
    });
    let body_out = BodyExt::boxed(StreamBody::new(stream));

    tokio::spawn(async move {
        let mut body = body;
        let mut codec = FrameCodec::default();
        let mut stream_channels: std::collections::HashMap<u32, mpsc::Sender<Frame>> =
            std::collections::HashMap::new();
        while let Some(next) = body.frame().await {
            match next {
                Ok(frame) => {
                    if let Ok(data) = frame.into_data() {
                        codec.push(&data);
                        loop {
                            match codec.next_frame() {
                                Ok(Some(frame)) => match frame.frame_type {
                                    crate::frame::FrameType::Open => {
                                        let target = match decode_open_payload(&frame.payload) {
                                            Ok(target) => target,
                                            Err(_) => continue,
                                        };
                                        let (tx, rx) = mpsc::channel(DEFAULT_CHANNEL_CAPACITY);
                                        stream_channels.insert(frame.stream_id, tx);
                                        let to_client = to_client_tx.clone();
                                        let fut = on_tunnel(target, frame.stream_id, rx, to_client);
                                        tokio::spawn(async move {
                                            let _ = fut.await;
                                        });
                                    }
                                    _ => {
                                        if let Some(tx) = stream_channels.get(&frame.stream_id) {
                                            let _ = tx.send(frame).await;
                                        }
                                    }
                                },
                                Ok(None) => break,
                                Err(err) => {
                                    tracing::warn!("tunnel decode error: {err}");
                                    return;
                                }
                            }
                        }
                    }
                }
                Err(err) => {
                    tracing::debug!("request body ended: {err}");
                    return;
                }
            }
        }
    });
    body_out
}

fn static_fallback(config: &ServerConfig) -> Response<BoxBody> {
    let html = format!(
        "<!doctype html><html><head><title>{}</title></head><body><h1>{}</h1><p>{}</p></body></html>",
        config.fallback.static_title, config.fallback.static_title, config.fallback.static_body
    );
    Response::builder()
        .status(StatusCode::OK)
        .header("content-type", "text/html; charset=utf-8")
        .body(http_body_util::Full::new(Bytes::from(html)).boxed())
        .expect("response")
}

async fn load_server_tls(config: &ServerConfig) -> Result<RustlsServerConfig> {
    let certs = load_certs(&config.tls.cert).await?;
    let key = load_key(&config.tls.key).await?;
    let mut tls = RustlsServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .map_err(|err| MirageError::Tls(err.to_string()))?;
    tls.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    Ok(tls)
}

async fn load_certs(path: &str) -> Result<Vec<CertificateDer<'static>>> {
    let data = fs::read(path).await?;
    let mut reader = BufReader::new(&data[..]);
    rustls_pemfile::certs(&mut reader)
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(|err| MirageError::Tls(err.to_string()))
}

async fn load_key(path: &str) -> Result<PrivateKeyDer<'static>> {
    let data = fs::read(path).await?;
    let mut reader = BufReader::new(&data[..]);
    let mut keys = rustls_pemfile::pkcs8_private_keys(&mut reader);
    if let Some(key) = keys.next() {
        return key
            .map(Into::into)
            .map_err(|err| MirageError::Tls(err.to_string()));
    }
    Err(MirageError::Tls("no private key found".into()))
}
