pub mod h2;
pub mod ws;

use crate::frame::Frame;
use tokio::sync::mpsc;

pub struct TransportSession {
    pub outbound_tx: mpsc::Sender<Frame>,
    pub inbound_rx: mpsc::Receiver<Frame>,
}

impl TransportSession {
    pub fn new(outbound_tx: mpsc::Sender<Frame>, inbound_rx: mpsc::Receiver<Frame>) -> Self {
        Self {
            outbound_tx,
            inbound_rx,
        }
    }
}
