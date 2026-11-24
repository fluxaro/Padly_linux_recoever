//! Bluetooth RFCOMM byte-stream transport.
//!
//! PROTOCOL.md:
//! - "Transports": Bluetooth RFCOMM: byte stream; each wire frame is prefixed with u16 length.
//! - Uses `bluer` RFCOMM socket listener on Linux.
//!
//! Note on Windows Bluetooth Support:
//! Windows Bluetooth RFCOMM listener APIs (Winsock `AF_BTH` / `SOCK_STREAM` with `BTHPROTO_RFCOMM`)
//! require an unauthenticated SPP service record published via `WSASetServiceW`, and
//! in many Windows setups, non-elevated user mode RFCOMM listeners require pre-paired
//! devices in the Windows Settings Bluetooth UI. Padly marks Bluetooth as unavailable on Windows
//! unless an adapter is explicitly configured, recommending Wi-Fi and USB (ADB reverse)
//! which offer significantly lower latency (<2 ms vs ~15-20 ms) and jitter-free polling.

use std::io;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BluetoothAvailability {
    Available,
    NotSupported,
    NoAdapter,
}

pub fn check_bluetooth_availability() -> BluetoothAvailability {
    #[cfg(target_os = "windows")]
    {
        BluetoothAvailability::NotSupported
    }
    #[cfg(target_os = "linux")]
    {
        let bt_status = std::process::Command::new("systemctl")
            .args(["is-active", "--quiet", "bluetooth"])
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if bt_status {
            BluetoothAvailability::Available
        } else {
            BluetoothAvailability::NoAdapter
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        BluetoothAvailability::NotSupported
    }
}
