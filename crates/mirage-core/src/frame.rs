use crate::error::{MirageError, Result};
use bytes::{Buf, BufMut, Bytes, BytesMut};

pub const FRAME_HEADER_LEN: usize = 12;
pub const MAX_FRAME_LEN: usize = 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum FrameType {
    Open = 1,
    Data = 2,
    Close = 3,
    Error = 4,
    Ping = 5,
    Pong = 6,
    Udp = 7,
}

impl TryFrom<u8> for FrameType {
    type Error = MirageError;

    fn try_from(value: u8) -> Result<Self> {
        match value {
            1 => Ok(Self::Open),
            2 => Ok(Self::Data),
            3 => Ok(Self::Close),
            4 => Ok(Self::Error),
            5 => Ok(Self::Ping),
            6 => Ok(Self::Pong),
            7 => Ok(Self::Udp),
            _ => Err(MirageError::Frame(format!("unknown frame type {value}"))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub version: u8,
    pub frame_type: FrameType,
    pub flags: u16,
    pub stream_id: u32,
    pub payload: Bytes,
}

impl Frame {
    pub fn new(frame_type: FrameType, flags: u16, stream_id: u32, payload: Bytes) -> Self {
        Self {
            version: 1,
            frame_type,
            flags,
            stream_id,
            payload,
        }
    }

    pub fn encode(&self, buf: &mut BytesMut) -> Result<()> {
        if self.payload.len() > MAX_FRAME_LEN {
            return Err(MirageError::Frame("payload too large".into()));
        }
        buf.put_u8(self.version);
        buf.put_u8(self.frame_type as u8);
        buf.put_u16(self.flags);
        buf.put_u32(self.stream_id);
        buf.put_u32(self.payload.len() as u32);
        buf.extend_from_slice(&self.payload);
        Ok(())
    }
}

#[derive(Default)]
pub struct FrameCodec {
    buf: BytesMut,
}

impl FrameCodec {
    pub fn push(&mut self, data: &[u8]) {
        self.buf.extend_from_slice(data);
    }

    pub fn next_frame(&mut self) -> Result<Option<Frame>> {
        if self.buf.len() < FRAME_HEADER_LEN {
            return Ok(None);
        }
        let mut header = &self.buf[..FRAME_HEADER_LEN];
        let version = header.get_u8();
        let frame_type = FrameType::try_from(header.get_u8())?;
        let flags = header.get_u16();
        let stream_id = header.get_u32();
        let length = header.get_u32() as usize;
        if version != 1 {
            return Err(MirageError::Frame(format!("unsupported version {version}")));
        }
        if length > MAX_FRAME_LEN {
            return Err(MirageError::Frame("payload too large".into()));
        }
        if self.buf.len() < FRAME_HEADER_LEN + length {
            return Ok(None);
        }
        self.buf.advance(FRAME_HEADER_LEN);
        let payload = self.buf.split_to(length).freeze();
        Ok(Some(Frame {
            version,
            frame_type,
            flags,
            stream_id,
            payload,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_decode_frame() {
        let frame = Frame::new(FrameType::Data, 0, 1, Bytes::from_static(b"hello"));
        let mut buf = BytesMut::new();
        frame.encode(&mut buf).expect("encode");
        let mut codec = FrameCodec::default();
        codec.push(&buf);
        let out = codec.next_frame().expect("decode").expect("frame");
        assert_eq!(out, frame);
    }

    #[test]
    fn handle_partial_frame() {
        let frame = Frame::new(FrameType::Data, 0, 1, Bytes::from_static(b"hello"));
        let mut buf = BytesMut::new();
        frame.encode(&mut buf).expect("encode");
        let mut codec = FrameCodec::default();
        codec.push(&buf[..4]);
        assert!(codec.next_frame().expect("decode").is_none());
        codec.push(&buf[4..]);
        assert!(codec.next_frame().expect("decode").is_some());
    }

    #[test]
    fn decode_multiple_frames() {
        let mut buf = BytesMut::new();
        Frame::new(FrameType::Ping, 0, 1, Bytes::new())
            .encode(&mut buf)
            .expect("encode");
        Frame::new(FrameType::Pong, 0, 1, Bytes::new())
            .encode(&mut buf)
            .expect("encode");
        let mut codec = FrameCodec::default();
        codec.push(&buf);
        assert_eq!(
            codec
                .next_frame()
                .expect("decode")
                .expect("frame")
                .frame_type,
            FrameType::Ping
        );
        assert_eq!(
            codec
                .next_frame()
                .expect("decode")
                .expect("frame")
                .frame_type,
            FrameType::Pong
        );
    }

    #[test]
    fn reject_oversized_frame() {
        let mut buf = BytesMut::new();
        buf.put_u8(1);
        buf.put_u8(FrameType::Data as u8);
        buf.put_u16(0);
        buf.put_u32(1);
        buf.put_u32((MAX_FRAME_LEN + 1) as u32);
        let mut codec = FrameCodec::default();
        codec.push(&buf);
        assert!(codec.next_frame().is_err());
    }
}
