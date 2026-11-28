//! Network and communication transports.
//!
//! Provides the unified `IncomingFrame` stream and `FrameSender` abstraction,
//! with UDP (Wi-Fi/tethering), TCP (USB adb-reverse), and Bluetooth RFCOMM.

use std::fmt;
use std::io;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;

pub mod bluetooth;
pub mod tcp;
pub mod udp;

/// Transport medium over which a frame was received.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TransportKind {
    Udp,
    Tcp,
    Bluetooth,
    InMemory,
}

impl fmt::Display for TransportKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Udp => write!(f, "UDP"),
            Self::Tcp => write!(f, "TCP"),
            Self::Bluetooth => write!(f, "Bluetooth RFCOMM"),
            Self::InMemory => write!(f, "In-Memory"),
        }
    }
}

/// Unique endpoint identity for a connected peer or socket.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum PeerEndpoint {
    Socket(SocketAddr),
    TcpConnection(u64), // Connection ID for stream framing
    Bluetooth(String),
    InMemory(u64),
}

impl fmt::Display for PeerEndpoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Socket(addr) => write!(f, "{addr}"),
            Self::TcpConnection(id) => write!(f, "tcp-conn#{id}"),
            Self::Bluetooth(addr) => write!(f, "bt:{addr}"),
            Self::InMemory(id) => write!(f, "in-mem#{id}"),
        }
    }
}

/// A raw frame received from any transport.
#[derive(Debug, Clone)]
pub struct IncomingFrame {
    pub transport_kind: TransportKind,
    pub peer: PeerEndpoint,
    pub bytes: Vec<u8>,
}

/// Asynchronous handle for sending frames back to a peer.
pub trait FrameSender: Send + Sync + 'static {
    fn send_frame(&self, peer: &PeerEndpoint, frame: &[u8]) -> io::Result<()>;
}

/// Channel-based frame sender implementation for mocking/testing and async bridges.
#[derive(Clone)]
pub struct ChannelFrameSender {
    tx: mpsc::UnboundedSender<(PeerEndpoint, Vec<u8>)>,
}

impl ChannelFrameSender {
    pub fn new(tx: mpsc::UnboundedSender<(PeerEndpoint, Vec<u8>)>) -> Self {
        Self { tx }
    }
}

impl FrameSender for ChannelFrameSender {
    fn send_frame(&self, peer: &PeerEndpoint, frame: &[u8]) -> io::Result<()> {
        self.tx
            .send((peer.clone(), frame.to_vec()))
            .map_err(|e| io::Error::new(io::ErrorKind::BrokenPipe, e.to_string()))
    }
}

/// Pre-allocated reusable buffer pool to eliminate heap allocations in the frame stream.
#[derive(Clone, Default)]
pub struct BufferPool {
    pool: Arc<Mutex<Vec<Vec<u8>>>>,
}

impl BufferPool {
    pub fn new(initial_capacity: usize) -> Self {
        let buffers = (0..initial_capacity)
            .map(|_| Vec::with_capacity(2048))
            .collect();
        Self {
            pool: Arc::new(Mutex::new(buffers)),
        }
    }

    /// Acquires a cleared buffer from the pool, or allocates a new one if empty.
    pub fn acquire(&self) -> Vec<u8> {
        if let Ok(mut lock) = self.pool.lock()
            && let Some(mut buf) = lock.pop()
        {
            buf.clear();
            return buf;
        }
        Vec::with_capacity(2048)
    }

    /// Recycles a buffer back into the pool.
    pub fn release(&self, mut buf: Vec<u8>) {
        if buf.capacity() >= 2048
            && let Ok(mut lock) = self.pool.lock()
            && lock.len() < 128
        {
            buf.clear();
            lock.push(buf);
        }
    }
}
