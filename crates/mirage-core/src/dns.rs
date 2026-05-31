use crate::{error::Result, socks5::TargetAddr};
use std::net::SocketAddr;
use tokio::net::lookup_host;

pub async fn resolve_target(target: &TargetAddr) -> Result<SocketAddr> {
    match target {
        TargetAddr::Ip(addr) => Ok(*addr),
        TargetAddr::Domain(host, port) => {
            let mut addrs = lookup_host((host.as_str(), *port)).await?;
            addrs
                .next()
                .ok_or_else(|| crate::MirageError::Protocol("no address resolved".into()))
        }
    }
}
