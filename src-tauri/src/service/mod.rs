//! Runtime services and background tasks.
//!
//! TODO: Implements PROTOCOL.md sections:
//! - "Transports": STATE heartbeat (100 ms) and timeout zeroing (300 ms)
//! - "v1.1 additions": Watchdog rules and SYSTEM / PC_INFO messages

pub mod session;
pub mod adb;
#[cfg(target_os = "linux")]
pub mod system;
#[cfg(target_os = "windows")]
pub mod windows_system;
#[cfg(target_os = "windows")]
pub use windows_system as system;
pub mod watchdog;
