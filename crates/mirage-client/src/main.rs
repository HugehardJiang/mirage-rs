use anyhow::{Context, Result};
use clap::Parser;
use mirage_core::{
    config::ClientConfig,
    http_connect::serve_http_connect,
    mux::Mux,
    relay::relay_local_socket,
    socks5::{encode_open_payload, serve_socks5, ConnectRequest},
    transport::{h2::connect_h2, ws::connect_ws},
    uri::parse_sip002_uri,
};
use tokio::{net::TcpListener, signal};
use tracing_subscriber::EnvFilter;

#[derive(Debug, Parser)]
struct Args {
    #[arg(short, long)]
    config: Option<String>,
    #[arg(long)]
    uri: Option<String>,
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::from_default_env().add_directive("info".parse()?))
        .init();
    let args = Args::parse();
    let config = match (args.config, args.uri) {
        (Some(path), _) => ClientConfig::from_file(path)?,
        (None, Some(uri)) => parse_sip002_uri(&uri)?.into_client_config(),
        (None, None) => anyhow::bail!("either --config or --uri is required"),
    };

    let session = match connect_h2(&config).await {
        Ok(session) => session,
        Err(err) => {
            tracing::warn!("h2 unavailable, falling back to websocket: {err}");
            connect_ws(&config)
                .await
                .context("websocket fallback failed")?
        }
    };
    let mux = Mux::new(session.outbound_tx.clone());
    let dispatch_mux = mux.clone();
    let mut inbound_rx = session.inbound_rx;
    tokio::spawn(async move {
        while let Some(frame) = inbound_rx.recv().await {
            if let Err(err) = dispatch_mux.dispatch(frame).await {
                tracing::debug!("dispatch ended: {err}");
                break;
            }
        }
    });

    let socks_listener = TcpListener::bind(&config.local.socks5).await?;
    let socks_mux = mux.clone();
    tokio::spawn(async move {
        let _ = serve_socks5(socks_listener, move |stream, req| {
            let mux = socks_mux.clone();
            async move { handle_connect(stream, req, mux).await }
        })
        .await;
    });

    if config.local.http_enabled {
        let http_listener = TcpListener::bind(&config.local.http).await?;
        let http_mux = mux.clone();
        tokio::spawn(async move {
            let _ = serve_http_connect(http_listener, move |stream, target| {
                let mux = http_mux.clone();
                async move {
                    let req = ConnectRequest { target };
                    handle_connect(stream, req, mux).await
                }
            })
            .await;
        });
    }

    signal::ctrl_c().await?;
    Ok(())
}

async fn handle_connect(
    stream: tokio::net::TcpStream,
    req: ConnectRequest,
    mux: Mux,
) -> mirage_core::Result<()> {
    let stream_id = mux.allocate_stream_id();
    let inbound_rx = mux.register_stream(stream_id).await;
    mux.send_open(stream_id, encode_open_payload(&req.target).freeze())
        .await?;
    relay_local_socket(stream, mux.clone(), stream_id, inbound_rx).await?;
    mux.unregister_stream(stream_id).await;
    Ok(())
}
