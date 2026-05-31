use crate::{
    auth::{Authenticator, MirageAuthenticator},
    config::ClientConfig,
    error::{MirageError, Result},
    frame::{Frame, FrameCodec},
    mux::DEFAULT_CHANNEL_CAPACITY,
    transport::TransportSession,
};
use bytes::BytesMut;
use futures_util::{SinkExt, StreamExt};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio_rustls::rustls::{ClientConfig as RustlsClientConfig, RootCertStore};
use tokio_tungstenite::{
    connect_async_tls_with_config,
    tungstenite::{client::IntoClientRequest, Message},
    Connector,
};
use webpki_roots::TLS_SERVER_ROOTS;

pub async fn connect_ws(client: &ClientConfig) -> Result<TransportSession> {
    let auth = MirageAuthenticator::new(
        &client.auth.auth_key_base64,
        Duration::from_secs(300),
        Duration::from_secs(120),
    )?;
    let url = format!(
        "wss://{}:{}{}",
        client.remote.server, client.remote.port, client.remote.path
    );
    let mut req = url
        .clone()
        .into_client_request()
        .map_err(|err| MirageError::Protocol(err.to_string()))?;
    req.headers_mut().insert(
        http::header::AUTHORIZATION,
        auth.build_header("GET", &client.remote.path, &client.auth.client_id)?
            .parse()
            .map_err(|_| MirageError::Auth)?,
    );
    let mut roots = RootCertStore::empty();
    roots.extend(TLS_SERVER_ROOTS.iter().cloned());
    let tls = RustlsClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let (ws, _) = connect_async_tls_with_config(
        req,
        None,
        false,
        Some(Connector::Rustls(std::sync::Arc::new(tls))),
    )
    .await
    .map_err(|err| MirageError::Protocol(err.to_string()))?;
    let (mut sink, mut stream) = ws.split();
    let (outbound_tx, mut outbound_rx) = mpsc::channel::<Frame>(DEFAULT_CHANNEL_CAPACITY);
    let (inbound_tx, inbound_rx) = mpsc::channel::<Frame>(DEFAULT_CHANNEL_CAPACITY);

    tokio::spawn(async move {
        while let Some(frame) = outbound_rx.recv().await {
            let mut buf = BytesMut::new();
            if frame.encode(&mut buf).is_ok()
                && sink
                    .send(Message::Binary(buf.freeze().to_vec()))
                    .await
                    .is_err()
            {
                return;
            }
        }
    });

    tokio::spawn(async move {
        let mut codec = FrameCodec::default();
        while let Some(msg) = stream.next().await {
            match msg {
                Ok(Message::Binary(data)) => {
                    codec.push(&data);
                    loop {
                        match codec.next_frame() {
                            Ok(Some(frame)) => {
                                if inbound_tx.send(frame).await.is_err() {
                                    return;
                                }
                            }
                            Ok(None) => break,
                            Err(err) => {
                                tracing::warn!("ws decode error: {err}");
                                return;
                            }
                        }
                    }
                }
                Ok(Message::Close(_)) => return,
                Ok(_) => {}
                Err(err) => {
                    tracing::debug!("ws read ended: {err}");
                    return;
                }
            }
        }
    });

    Ok(TransportSession::new(outbound_tx, inbound_rx))
}
