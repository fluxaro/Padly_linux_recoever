//! UDP transport implementation per PROTOCOL.md.
//!
//! Default port: 47820.
//! Each UDP datagram is exactly one wire frame.

use super::{BufferPool, FrameSender, IncomingFrame, PeerEndpoint, TransportKind};
use std::io;
use std::sync::Arc;
use tokio::net::UdpSocket;
use tokio::sync::mpsc;

pub const DEFAULT_UDP_PORT: u16 = 47820;

/// Sender handle for replying over UDP socket.
pub struct UdpFrameSender {
    socket: Arc<UdpSocket>,
}

impl FrameSender for UdpFrameSender {
    fn send_frame(&self, peer: &PeerEndpoint, frame: &[u8]) -> io::Result<()> {
        match peer {
            PeerEndpoint::Socket(addr) => {
                let socket = Arc::clone(&self.socket);
                let target = *addr;
                let payload = frame.to_vec();
                // Send immediately using try_send or spawn task to avoid blocking caller
                tokio::spawn(async move {
                    if let Err(e) = socket.send_to(&payload, target).await {
                        tracing::warn!(target = %target, error = %e, "Failed to send UDP frame");
                    }
                });
                Ok(())
            }
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "UdpFrameSender expects PeerEndpoint::Socket",
            )),
        }
    }
}

/// Starts listening on UDP socket and yields incoming frames to `frame_tx`.
/// Returns the `UdpFrameSender` handle.
pub async fn start_udp_transport(
    bind_port: u16,
    frame_tx: mpsc::Sender<IncomingFrame>,
) -> io::Result<Arc<UdpFrameSender>> {
    start_udp_transport_with_pool(bind_port, frame_tx, BufferPool::new(32)).await
}

/// Starts listening on UDP socket with a provided `BufferPool`.
pub async fn start_udp_transport_with_pool(
    bind_port: u16,
    frame_tx: mpsc::Sender<IncomingFrame>,
    pool: BufferPool,
) -> io::Result<Arc<UdpFrameSender>> {
    let bind_addr = format!("0.0.0.0:{}", bind_port);
    let socket = Arc::new(UdpSocket::bind(&bind_addr).await?);
    tracing::info!(addr = %bind_addr, "UDP transport listening");

    let sender = Arc::new(UdpFrameSender {
        socket: Arc::clone(&socket),
    });

    let reader_socket = Arc::clone(&socket);
    tokio::spawn(async move {
        let mut buf = [0u8; 2048];
        loop {
            match reader_socket.recv_from(&mut buf).await {
                Ok((len, peer_addr)) => {
                    let mut bytes = pool.acquire();
                    bytes.extend_from_slice(&buf[..len]);
                    let frame = IncomingFrame {
                        transport_kind: TransportKind::Udp,
                        peer: PeerEndpoint::Socket(peer_addr),
                        bytes,
                    };
                    if frame_tx.send(frame).await.is_err() {
                        tracing::debug!("UDP frame receiver closed, shutting down reader");
                        break;
                    }
                }
                Err(e) => {
                    tracing::warn!(error = %e, "UDP recv_from error");
                }
            }
        }
    });

    Ok(sender)
}
