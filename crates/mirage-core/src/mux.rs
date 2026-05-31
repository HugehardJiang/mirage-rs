use crate::{
    error::{MirageError, Result},
    frame::{Frame, FrameType},
};
use bytes::Bytes;
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicU32, Ordering},
        Arc,
    },
};
use tokio::sync::{mpsc, Mutex};

pub const DEFAULT_CHANNEL_CAPACITY: usize = 128;

#[derive(Clone)]
pub struct Mux {
    next_stream_id: Arc<AtomicU32>,
    outbound_tx: mpsc::Sender<Frame>,
    inbound_streams: Arc<Mutex<HashMap<u32, mpsc::Sender<Frame>>>>,
}

impl Mux {
    pub fn new(outbound_tx: mpsc::Sender<Frame>) -> Self {
        Self {
            next_stream_id: Arc::new(AtomicU32::new(1)),
            outbound_tx,
            inbound_streams: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn allocate_stream_id(&self) -> u32 {
        self.next_stream_id.fetch_add(2, Ordering::Relaxed)
    }

    pub async fn register_stream(&self, stream_id: u32) -> mpsc::Receiver<Frame> {
        let (tx, rx) = mpsc::channel(DEFAULT_CHANNEL_CAPACITY);
        self.inbound_streams.lock().await.insert(stream_id, tx);
        rx
    }

    pub async fn unregister_stream(&self, stream_id: u32) {
        self.inbound_streams.lock().await.remove(&stream_id);
    }

    pub async fn send_open(&self, stream_id: u32, payload: Bytes) -> Result<()> {
        self.outbound_tx
            .send(Frame::new(FrameType::Open, 0, stream_id, payload))
            .await
            .map_err(|_| MirageError::Protocol("mux closed".into()))
    }

    pub async fn send_data(&self, stream_id: u32, payload: Bytes) -> Result<()> {
        self.outbound_tx
            .send(Frame::new(FrameType::Data, 0, stream_id, payload))
            .await
            .map_err(|_| MirageError::Protocol("mux closed".into()))
    }

    pub async fn send_close(&self, stream_id: u32) -> Result<()> {
        self.outbound_tx
            .send(Frame::new(FrameType::Close, 0, stream_id, Bytes::new()))
            .await
            .map_err(|_| MirageError::Protocol("mux closed".into()))
    }

    pub async fn dispatch(&self, frame: Frame) -> Result<()> {
        let stream_id = frame.stream_id;
        let is_close = frame.frame_type == FrameType::Close;
        let tx = self
            .inbound_streams
            .lock()
            .await
            .get(&stream_id)
            .cloned()
            .ok_or_else(|| MirageError::Protocol(format!("unknown stream {stream_id}")))?;
        if tx.send(frame).await.is_err() && !is_close {
            return Err(MirageError::Protocol("stream receiver closed".into()));
        }
        if is_close {
            self.unregister_stream(stream_id).await;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn allocates_odd_stream_ids() {
        let (tx, _rx) = mpsc::channel(1);
        let mux = Mux::new(tx);
        assert_eq!(mux.allocate_stream_id(), 1);
        assert_eq!(mux.allocate_stream_id(), 3);
    }

    #[tokio::test]
    async fn dispatch_routes_to_correct_stream() {
        let (tx, _rx) = mpsc::channel(1);
        let mux = Mux::new(tx);
        let mut s1 = mux.register_stream(1).await;
        let mut s3 = mux.register_stream(3).await;
        mux.dispatch(Frame::new(FrameType::Data, 0, 3, Bytes::from_static(b"x")))
            .await
            .expect("dispatch");
        assert_eq!(
            s3.recv().await.expect("frame").payload,
            Bytes::from_static(b"x")
        );
        assert!(s1.try_recv().is_err());
    }

    #[tokio::test]
    async fn close_unregisters_stream() {
        let (tx, _rx) = mpsc::channel(1);
        let mux = Mux::new(tx);
        let _ = mux.register_stream(1).await;
        mux.dispatch(Frame::new(FrameType::Close, 0, 1, Bytes::new()))
            .await
            .expect("dispatch");
        assert!(mux.inbound_streams.lock().await.get(&1).is_none());
    }

    #[tokio::test]
    async fn bounded_channel_is_used() {
        let (tx, _rx) = mpsc::channel(1);
        let mux = Mux::new(tx);
        let _ = mux.register_stream(1).await;
        let cap = mux
            .inbound_streams
            .lock()
            .await
            .get(&1)
            .expect("stream")
            .capacity();
        assert!(cap <= DEFAULT_CHANNEL_CAPACITY);
    }
}
