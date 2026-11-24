//! Bluetooth RFCOMM byte-stream transport.
//!
//! TODO: Implements PROTOCOL.md sections:
//! - "Transports": Bluetooth RFCOMM: byte stream; each wire frame is prefixed with u16 length.
//! - Uses `bluer` RFCOMM socket listener on Linux.
