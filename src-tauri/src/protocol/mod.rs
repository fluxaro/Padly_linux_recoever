//! Protocol definitions and frame processing.
//!
//! PROTOCOL.md sections:
//! - "Inner message (before encryption)"
//! - "Button bits (buttons u32)"
//! - "Axis rules"
//! - "Encryption (ChaCha20-Poly1305, 16-byte tag)"
//! - "Transports" stream framing
//! - "v1.1 additions"

pub mod codec;
pub mod crypto;
pub mod framing;

pub use codec::*;
pub use crypto::*;
pub use framing::*;

#[cfg(test)]
mod tests;
