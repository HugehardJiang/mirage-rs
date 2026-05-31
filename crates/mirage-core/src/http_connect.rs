use crate::{
    error::{MirageError, Result},
    socks5::TargetAddr,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};

pub async fn serve_http_connect<F, Fut>(listener: TcpListener, handler: F) -> Result<()>
where
    F: Fn(TcpStream, TargetAddr) -> Fut + Clone + Send + Sync + 'static,
    Fut: std::future::Future<Output = Result<()>> + Send + 'static,
{
    loop {
        let (stream, _) = listener.accept().await?;
        let handler = handler.clone();
        tokio::spawn(async move {
            if let Err(err) = handle_client(stream, handler).await {
                tracing::debug!("http connect closed: {err}");
            }
        });
    }
}

async fn handle_client<F, Fut>(mut stream: TcpStream, handler: F) -> Result<()>
where
    F: Fn(TcpStream, TargetAddr) -> Fut + Clone + Send + Sync + 'static,
    Fut: std::future::Future<Output = Result<()>> + Send + 'static,
{
    let mut buf = vec![0u8; 4096];
    let n = stream.read(&mut buf).await?;
    let request = String::from_utf8(buf[..n].to_vec())
        .map_err(|_| MirageError::Protocol("invalid http".into()))?;
    let mut lines = request.lines();
    let first = lines
        .next()
        .ok_or_else(|| MirageError::Protocol("missing request line".into()))?;
    let mut parts = first.split_whitespace();
    if parts.next() != Some("CONNECT") {
        return Err(MirageError::Protocol("unsupported http method".into()));
    }
    let authority = parts
        .next()
        .ok_or_else(|| MirageError::Protocol("missing authority".into()))?;
    let target = if let Some((host, port)) = authority.rsplit_once(':') {
        let port = port
            .parse()
            .map_err(|_| MirageError::Protocol("invalid port".into()))?;
        TargetAddr::Domain(host.to_string(), port)
    } else {
        return Err(MirageError::Protocol("invalid authority".into()));
    };
    stream
        .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
        .await?;
    handler(stream, target).await
}
