//! Bluetooth RFCOMM byte-stream transport.
//!
//! PROTOCOL.md:
//! - "Transports": Bluetooth RFCOMM: byte stream; each wire frame is prefixed with u16 length.
//! - Uses `bluer` RFCOMM socket listener on Linux.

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
