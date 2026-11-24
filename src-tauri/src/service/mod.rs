//! Runtime services and background tasks.
//!
//! TODO: Implements PROTOCOL.md sections:
//! - "Transports": STATE heartbeat (100 ms) and timeout zeroing (300 ms)
//! - "v1.1 additions": Watchdog rules and SYSTEM / PC_INFO messages

pub mod session;
pub mod system;
pub mod watchdog;
