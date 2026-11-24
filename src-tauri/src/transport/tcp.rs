//! TCP transport implementation per PROTOCOL.md.
//!
//! Default port: 47821.
//! Used for USB adb-reverse and local stream connections.
//! Each frame is prefixed with a u16 length (little-endian) and deframed via StreamDeframer.
//! On framing errors (zero length or >1500), connection is immediately closed.

use super::{FrameSender, IncomingFrame, PeerEndpoint, TransportKind};
use crate::protocol::framing::StreamDeframer;
use std::collections::HashMap;
use std::io;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, RwLock};

pub const DEFAULT_TCP_PORT: u16 = 47821;

/// Sender handle that tracks active TCP client connections by ID.
pub struct TcpFrameSender {
    clients: Arc<RwLock<HashMap<u64, mpsc::UnboundedSender<Vec<u8>>>>>,
}

impl FrameSender for TcpFrameSender {
    fn send_frame(&self, peer: &PeerEndpoint, frame: &[u8]) -> io::Result<()> {
        match peer {
            PeerEndpoint::TcpConnection(id) => {
                let clients = Arc::clone(&self.clients);
                let conn_id = *id;
                let payload = frame.to_vec();

                // Format frame with u16 LE length prefix
                let len = payload.len();
                if len == 0 || len > 1500 {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        format!("Frame length {} outside valid range 1..=1500", len),
                    ));
                }

                let mut wire = Vec::with_capacity(2 + len);
                wire.extend_from_slice(&(len as u16).to_le_bytes());
                wire.extend_from_slice(&payload);

                tokio::spawn(async move {
                    let map = clients.read().await;
                    if let Some(tx) = map.get(&conn_id) {
                        let _ = tx.send(wire);
                    }
                });

                Ok(())
            }
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "TcpFrameSender expects PeerEndpoint::TcpConnection",
            )),
        }
    }
}

/// Starts listening on TCP and streams deframed messages to `frame_tx`.
pub async fn start_tcp_transport(
    bind_port: u16,
    frame_tx: mpsc::Sender<IncomingFrame>,
) -> io::Result<Arc<TcpFrameSender>> {
    let bind_addr = format!("127.0.0.1:{}", bind_port);
    let listener = TcpListener::bind(&bind_addr).await?;
    tracing::info!(addr = %bind_addr, "TCP transport listening");

    let next_conn_id = Arc::new(AtomicU64::new(1));
    let clients = Arc::new(RwLock::new(HashMap::<u64, mpsc::UnboundedSender<Vec<u8>>>::new()));

    let sender = Arc::new(TcpFrameSender {
        clients: Arc::clone(&clients),
    });

    let clients_clone = Arc::clone(&clients);
    tokio::spawn(async move {
        loop {
            match listener.accept().await {
                Ok((socket, addr)) => {
                    let conn_id = next_conn_id.fetch_add(1, Ordering::Relaxed);
                    tracing::debug!(conn_id = conn_id, peer = %addr, "Accepted TCP connection");

                    let (mut reader, mut writer) = socket.into_split();
                    let (tx, mut rx) = mpsc::unbounded_channel::<Vec<u8>>();

                    {
                        let mut map = clients_clone.write().await;
                        map.insert(conn_id, tx);
                    }

                    // Writer task
                    tokio::spawn(async move {
                        while let Some(msg) = rx.recv().await {
                            if writer.write_all(&msg).await.is_err() {
                                break;
                            }
                        }
                    });

                    // Reader task with StreamDeframer
                    let frame_tx = frame_tx.clone();
                    let clients_inner = Arc::clone(&clients_clone);
                    tokio::spawn(async move {
                        let mut deframer = StreamDeframer::new();
                        let mut buf = [0u8; 2048];

                        loop {
                            match reader.read(&mut buf).await {
                                Ok(0) => {
                                    tracing::debug!(conn_id = conn_id, "TCP peer closed connection");
                                    break;
                                }
                                Ok(n) => {
                                    deframer.feed(&buf[..n]);
                                    let mut closed = false;
                                    loop {
                                        match deframer.next_frame() {
                                            Ok(Some(frame_bytes)) => {
                                                let incoming = IncomingFrame {
                                                    transport_kind: TransportKind::Tcp,
                                                    peer: PeerEndpoint::TcpConnection(conn_id),
                                                    bytes: frame_bytes,
                                                };
                                                if frame_tx.send(incoming).await.is_err() {
                                                    closed = true;
                                                    break;
                                                }
                                            }
                                            Ok(None) => break,
                                            Err(e) => {
                                                tracing::warn!(
                                                    conn_id = conn_id,
                                                    error = %e,
                                                    "Framing error on TCP stream. Closing connection."
                                                );
                                                closed = true;
                                                break;
                                            }
                                        }
                                    }
                                    if closed {
                                        break;
                                    }
                                }
                                Err(e) => {
                                    tracing::debug!(conn_id = conn_id, error = %e, "TCP read error");
                                    break;
                                }
                            }
                        }

                        // Remove from active clients
                        let mut map = clients_inner.write().await;
                        map.remove(&conn_id);
                    });
                }
                Err(e) => {
                    tracing::warn!(error = %e, "TCP accept error");
                }
            }
        }
    });

    Ok(sender)
}
