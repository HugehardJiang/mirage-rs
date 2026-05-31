use crate::error::{MirageError, Result};
use bytes::{Buf, BytesMut};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TargetAddr {
    Ip(SocketAddr),
    Domain(String, u16),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectRequest {
    pub target: TargetAddr,
}

pub async fn serve_socks5<F, Fut>(listener: TcpListener, handler: F) -> Result<()>
where
    F: Fn(TcpStream, ConnectRequest) -> Fut + Clone + Send + Sync + 'static,
    Fut: std::future::Future<Output = Result<()>> + Send + 'static,
{
    loop {
        let (stream, _) = listener.accept().await?;
        let handler = handler.clone();
        tokio::spawn(async move {
            if let Err(err) = handle_client(stream, handler).await {
                tracing::debug!("socks5 connection closed: {err}");
            }
        });
    }
}

async fn handle_client<F, Fut>(mut stream: TcpStream, handler: F) -> Result<()>
where
    F: Fn(TcpStream, ConnectRequest) -> Fut + Clone + Send + Sync + 'static,
    Fut: std::future::Future<Output = Result<()>> + Send + 'static,
{
    let mut greeting = [0u8; 2];
    stream.read_exact(&mut greeting).await?;
    if greeting[0] != 5 {
        return Err(MirageError::Protocol("unsupported socks version".into()));
    }
    let mut methods = vec![0u8; greeting[1] as usize];
    stream.read_exact(&mut methods).await?;
    stream.write_all(&[5, 0]).await?;
    let req = read_connect_request(&mut stream).await?;
    let reply = [5, 0, 0, 1, 0, 0, 0, 0, 0, 0];
    stream.write_all(&reply).await?;
    handler(stream, req).await
}

pub async fn read_connect_request(stream: &mut TcpStream) -> Result<ConnectRequest> {
    let mut header = [0u8; 4];
    stream.read_exact(&mut header).await?;
    if header[0] != 5 {
        return Err(MirageError::Protocol("unsupported socks version".into()));
    }
    if header[1] != 1 {
        return Err(MirageError::Protocol("unsupported socks command".into()));
    }
    parse_connect_request(&header, stream).await
}

async fn parse_connect_request(header: &[u8; 4], stream: &mut TcpStream) -> Result<ConnectRequest> {
    let atyp = header[3];
    let target = match atyp {
        1 => {
            let mut buf = [0u8; 6];
            stream.read_exact(&mut buf).await?;
            let ip = Ipv4Addr::new(buf[0], buf[1], buf[2], buf[3]);
            let port = u16::from_be_bytes([buf[4], buf[5]]);
            TargetAddr::Ip(SocketAddr::from((ip, port)))
        }
        3 => {
            let mut len = [0u8; 1];
            stream.read_exact(&mut len).await?;
            let mut buf = vec![0u8; len[0] as usize + 2];
            stream.read_exact(&mut buf).await?;
            let host = String::from_utf8(buf[..len[0] as usize].to_vec())
                .map_err(|_| MirageError::Protocol("invalid domain".into()))?;
            let port = u16::from_be_bytes([buf[len[0] as usize], buf[len[0] as usize + 1]]);
            TargetAddr::Domain(host, port)
        }
        4 => {
            let mut buf = [0u8; 18];
            stream.read_exact(&mut buf).await?;
            let ip = Ipv6Addr::from(
                <[u8; 16]>::try_from(&buf[..16])
                    .map_err(|_| MirageError::Protocol("invalid ipv6".into()))?,
            );
            let port = u16::from_be_bytes([buf[16], buf[17]]);
            TargetAddr::Ip(SocketAddr::from((ip, port)))
        }
        _ => return Err(MirageError::Protocol("unsupported address type".into())),
    };
    Ok(ConnectRequest { target })
}

pub fn encode_open_payload(target: &TargetAddr) -> BytesMut {
    let mut out = BytesMut::new();
    match target {
        TargetAddr::Ip(SocketAddr::V4(addr)) => {
            out.extend_from_slice(&[1]);
            out.extend_from_slice(&addr.port().to_be_bytes());
            out.extend_from_slice(&addr.ip().octets());
        }
        TargetAddr::Ip(SocketAddr::V6(addr)) => {
            out.extend_from_slice(&[2]);
            out.extend_from_slice(&addr.port().to_be_bytes());
            out.extend_from_slice(&addr.ip().octets());
        }
        TargetAddr::Domain(host, port) => {
            out.extend_from_slice(&[3]);
            out.extend_from_slice(&port.to_be_bytes());
            out.extend_from_slice(host.as_bytes());
        }
    }
    out
}

pub fn decode_open_payload(mut payload: &[u8]) -> Result<TargetAddr> {
    if payload.len() < 3 {
        return Err(MirageError::Protocol("open payload too short".into()));
    }
    let atyp = payload.get_u8();
    let port = payload.get_u16();
    match atyp {
        1 => {
            if payload.len() != 4 {
                return Err(MirageError::Protocol("invalid ipv4 payload".into()));
            }
            Ok(TargetAddr::Ip(SocketAddr::from((
                Ipv4Addr::new(payload[0], payload[1], payload[2], payload[3]),
                port,
            ))))
        }
        2 => {
            if payload.len() != 16 {
                return Err(MirageError::Protocol("invalid ipv6 payload".into()));
            }
            Ok(TargetAddr::Ip(SocketAddr::from((
                Ipv6Addr::from(
                    <[u8; 16]>::try_from(payload)
                        .map_err(|_| MirageError::Protocol("invalid ipv6".into()))?,
                ),
                port,
            ))))
        }
        3 => Ok(TargetAddr::Domain(
            String::from_utf8(payload.to_vec())
                .map_err(|_| MirageError::Protocol("invalid domain".into()))?,
            port,
        )),
        _ => Err(MirageError::Protocol("invalid address type".into())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connect_ipv4_payload() {
        let req = TargetAddr::Ip("127.0.0.1:80".parse().expect("addr"));
        let payload = encode_open_payload(&req);
        let out = decode_open_payload(&payload).expect("decode");
        assert_eq!(out, req);
    }

    #[test]
    fn connect_domain_payload() {
        let req = TargetAddr::Domain("example.com".into(), 443);
        let payload = encode_open_payload(&req);
        let out = decode_open_payload(&payload).expect("decode");
        assert_eq!(out, req);
    }

    #[tokio::test]
    async fn unsupported_command_errors() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let client = tokio::spawn(async move {
            let mut s = TcpStream::connect(addr).await.expect("connect");
            s.write_all(&[5, 1, 0]).await.expect("greeting");
            let mut resp = [0u8; 2];
            s.read_exact(&mut resp).await.expect("resp");
            s.write_all(&[5, 2, 0, 1, 127, 0, 0, 1, 0, 80])
                .await
                .expect("write");
        });
        let (mut stream, _) = listener.accept().await.expect("accept");
        let mut greeting = [0u8; 2];
        stream.read_exact(&mut greeting).await.expect("greeting");
        let mut methods = vec![0u8; greeting[1] as usize];
        stream.read_exact(&mut methods).await.expect("methods");
        stream.write_all(&[5, 0]).await.expect("reply");
        assert!(read_connect_request(&mut stream).await.is_err());
        client.await.expect("client");
    }
}
