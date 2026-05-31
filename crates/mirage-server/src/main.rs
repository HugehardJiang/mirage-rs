use anyhow::Result;
use bytes::Bytes;
use clap::Parser;
use mirage_core::{
    config::ServerConfig,
    dns::resolve_target,
    frame::{Frame, FrameType},
    mux::Mux,
    relay::relay_remote_target,
    socks5::TargetAddr,
    transport::h2::run_h2_server,
};
use std::{future::Future, pin::Pin, sync::Arc};
use tokio::{net::TcpStream, sync::mpsc};
use tracing_subscriber::EnvFilter;

#[derive(Debug, Parser)]
struct Args {
    #[arg(short, long)]
    config: String,
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::from_default_env().add_directive("info".parse()?))
        .init();
    let args = Args::parse();
    let config = ServerConfig::from_file(args.config)?;
    let handler = Arc::new(
        move |target: TargetAddr,
              stream_id: u32,
              inbound_rx: mpsc::Receiver<Frame>,
              outbound_tx: mpsc::Sender<Frame>|
              -> Pin<Box<dyn Future<Output = mirage_core::Result<()>> + Send>> {
            Box::pin(async move {
                let addr = resolve_target(&target).await?;
                let remote = TcpStream::connect(addr).await?;
                let mux = Mux::new(outbound_tx.clone());
                relay_remote_target(remote, mux.clone(), stream_id, inbound_rx).await?;
                let _ = outbound_tx
                    .send(Frame::new(FrameType::Close, 0, stream_id, Bytes::new()))
                    .await;
                Ok(())
            })
        },
    );
    run_h2_server(config, handler).await?;
    Ok(())
}
