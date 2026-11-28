//! Stream deframer for u16-length-prefixed stream transports (TCP, Bluetooth RFCOMM).
//!
//! Specifications from PROTOCOL.md:
//! - "each wire frame is prefixed with u16 length."
//! - Handles partial reads and coalesced multiple frames per chunk.
//! - A length of 0 or above 1500 returns an error so caller closes connection.

use thiserror::Error;

pub const MAX_FRAME_LENGTH: usize = 1500;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum FramingError {
    #[error("zero length frame received")]
    ZeroLength,

    #[error("frame length {0} exceeds max allowed {MAX_FRAME_LENGTH}")]
    FrameTooLarge(usize),
}

#[derive(Debug, Default)]
pub struct StreamDeframer {
    buffer: Vec<u8>,
}

impl StreamDeframer {
    pub fn new() -> Self {
        Self {
            buffer: Vec::new(),
        }
    }

    /// Appends incoming stream chunk to internal buffer.
    pub fn feed(&mut self, chunk: &[u8]) {
        self.buffer.extend_from_slice(chunk);
    }

    /// Extracts the next complete frame if available.
    /// Returns Ok(Some(frame)) when a full frame is deframed.
    /// Returns Ok(None) if more bytes are needed.
    /// Returns Err(FramingError) if length is 0 or > 1500.
    pub fn next_frame(&mut self) -> Result<Option<Vec<u8>>, FramingError> {
        if self.buffer.len() < 2 {
            return Ok(None);
        }

        let len = u16::from_le_bytes([self.buffer[0], self.buffer[1]]) as usize;

        if len == 0 {
            return Err(FramingError::ZeroLength);
        }

        if len > MAX_FRAME_LENGTH {
            return Err(FramingError::FrameTooLarge(len));
        }

        let total_needed = 2 + len;
        if self.buffer.len() < total_needed {
            return Ok(None);
        }

        let frame = self.buffer[2..total_needed].to_vec();
        self.buffer.drain(0..total_needed);
        Ok(Some(frame))
    }

    pub fn is_empty(&self) -> bool {
        self.buffer.is_empty()
    }

    pub fn buffer_len(&self) -> usize {
        self.buffer.len()
    }
}
