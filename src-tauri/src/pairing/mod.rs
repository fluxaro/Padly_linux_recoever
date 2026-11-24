//! Pairing and service discovery per PROTOCOL.md.
//!
//! Provides:
//! - Persistent `PairingStore` with 0600 file permissions storing known phones and PC identity.
//! - QR payload string builder (`padly://pair?...`) and SVG renderer via `qrcode`.
//! - Network interface detector listing IPv4 addresses and detecting default route.
//! - mDNS discovery advertisement (`_padly._udp.local.` with TXT `id=<pc_id>`).
//! - Firewall helper detecting ufw, firewalld, nftables and displaying commands.

pub mod firewall;
pub mod mdns;
pub mod net;
pub mod qr;
pub mod store;

pub use firewall::detect_firewall_commands;
pub use mdns::MdnsService;
pub use net::{get_network_interfaces, NetworkInterface};
pub use qr::{generate_qr_svg, parse_pairing_url, render_qr_code, QrPayload};
pub use store::{PairedPhoneRecord, PairingStore};

use crate::protocol::crypto::PairingKey;
use std::collections::HashMap;
use std::sync::{Arc, RwLock};

/// Metadata for a registered paired phone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairedPhone {
    pub id: String,
    pub name: String,
    pub key: PairingKey,
}

/// Registry of paired devices and their keys used by the session engine.
pub trait PairingRegistry: Send + Sync + 'static {
    /// Returns a list of all currently known paired phones.
    fn list_paired(&self) -> Vec<PairedPhone>;

    /// Look up a paired phone by matching key bytes.
    fn find_by_key(&self, key_bytes: &[u8; 32]) -> Option<PairedPhone> {
        self.list_paired()
            .into_iter()
            .find(|p| p.key.as_bytes() == key_bytes)
    }
}

/// Thread-safe in-memory registry for testing and runtime tracking.
#[derive(Debug, Default, Clone)]
pub struct InMemoryPairingRegistry {
    devices: Arc<RwLock<HashMap<String, PairedPhone>>>,
}

impl InMemoryPairingRegistry {
    pub fn new() -> Self {
        Self {
            devices: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    pub fn add(&self, phone: PairedPhone) {
        let mut map = self.devices.write().unwrap();
        map.insert(phone.id.clone(), phone);
    }

    pub fn remove(&self, id: &str) -> Option<PairedPhone> {
        let mut map = self.devices.write().unwrap();
        map.remove(id)
    }

    pub fn clear(&self) {
        let mut map = self.devices.write().unwrap();
        map.clear();
    }
}

impl PairingRegistry for InMemoryPairingRegistry {
    fn list_paired(&self) -> Vec<PairedPhone> {
        let map = self.devices.read().unwrap();
        map.values().cloned().collect()
    }
}
