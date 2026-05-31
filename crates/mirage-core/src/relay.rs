use crate::{
    error::{MirageError, Result},
    frame::{Frame, FrameType},
    mux::Mux,
};
use bytes::Bytes;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    sync::mpsc,
};

pub async fn relay_local_socket(
    local: TcpStream,
    mux: Mux,
    stream_id: u32,
    mut inbound_rx: mpsc::Receiver<Frame>,
) -> Result<()> {
    let (mut lr, mut lw) = local.into_split();
    let mux_writer = mux.clone();
    let write_task = tokio::spawn(async move {
        let mut buf = vec![0u8; 16 * 1024];
        loop {
            let n = lr.read(&mut buf).await?;
            if n == 0 {
                mux_writer.send_close(stream_id).await?;
                break;
            }
            mux_writer
                .send_data(stream_id, Bytes::copy_from_slice(&buf[..n]))
                .await?;
        }
        Result::<()>::Ok(())
    });

    while let Some(frame) = inbound_rx.recv().await {
        match frame.frame_type {
            FrameType::Data => lw.write_all(&frame.payload).await?,
            FrameType::Close => break,
            FrameType::Error => return Err(MirageError::Protocol("remote stream error".into())),
            _ => {}
        }
    }
    write_task
        .await
        .map_err(|err| MirageError::Other(err.to_string()))??;
    Ok(())
}

pub async fn relay_remote_target(
    remote: TcpStream,
    mux: Mux,
    stream_id: u32,
    inbound_rx: mpsc::Receiver<Frame>,
) -> Result<()> {
    relay_local_socket(remote, mux, stream_id, inbound_rx).await
}
