//! Persistent pairing store with 0600 file permissions.
//!
//! Stores paired phones and PC identity in OS config directory (`~/.config/padly/pairings.json`).
//! Secures files with mode `0600` on Unix systems.
//! Implements `PairingRegistry` for the session engine.

use super::{PairedPhone, PairingRegistry};
use crate::protocol::crypto::PairingKey;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::SystemTime;

/// Metadata for a single paired phone record.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PairedPhoneRecord {
    pub id: String,
    pub name: String,
    pub key: String, // base64url encoded
    #[serde(rename = "createdAt")]
    pub created_at: u64,
    #[serde(rename = "lastSeen")]
    pub last_seen: Option<u64>,
    #[serde(rename = "lastTransport")]
    pub last_transport: Option<String>,
}

/// Root persistent data format stored in pairings.json.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PairingData {
    pub pc_id: String,
    pub pc_name: String,
    pub rfcomm_uuid: String,
    pub phones: Vec<PairedPhoneRecord>,
}

/// Thread-safe persistent pairing store.
#[derive(Clone)]
pub struct PairingStore {
    path: PathBuf,
    data: Arc<RwLock<PairingData>>,
}

impl PairingStore {
    /// Loads or creates pairings.json in the default system config directory (`~/.config/padly/`).
    pub fn load_default() -> io::Result<Self> {
        let config_dir = dirs::config_dir()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "OS config directory not found"))?
            .join("padly");
        let path = config_dir.join("pairings.json");
        Self::load_or_create(&path)
    }

    /// Loads or creates pairings file at a specific path.
    pub fn load_or_create(path: &Path) -> io::Result<Self> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
            #[cfg(unix)]
            {
                let _ = fs::set_permissions(parent, fs::Permissions::from_mode(0o700));
            }
        }

        let data = if path.exists() {
            let content = fs::read_to_string(path)?;
            serde_json::from_str::<PairingData>(&content)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?
        } else {
            let initial = Self::generate_initial_data();
            Self::write_file_0600(path, &initial)?;
            initial
        };

        Ok(Self {
            path: path.to_path_buf(),
            data: Arc::new(RwLock::new(data)),
        })
    }

    fn generate_initial_data() -> PairingData {
        let mut pc_id_bytes = [0u8; 8];
        rand::thread_rng().fill_bytes(&mut pc_id_bytes);
        let pc_id = hex::encode(pc_id_bytes);

        let pc_name = std::env::var("HOSTNAME")
            .or_else(|_| std::env::var("NAME"))
            .unwrap_or_else(|_| "Padly-PC".to_string());

        // Generate RFC4122 random UUID
        let mut uuid_bytes = [0u8; 16];
        rand::thread_rng().fill_bytes(&mut uuid_bytes);
        // Set version 4 and variant
        uuid_bytes[6] = (uuid_bytes[6] & 0x0f) | 0x40;
        uuid_bytes[8] = (uuid_bytes[8] & 0x3f) | 0x80;
        let rfcomm_uuid = format!(
            "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
            uuid_bytes[0], uuid_bytes[1], uuid_bytes[2], uuid_bytes[3],
            uuid_bytes[4], uuid_bytes[5],
            uuid_bytes[6], uuid_bytes[7],
            uuid_bytes[8], uuid_bytes[9],
            uuid_bytes[10], uuid_bytes[11], uuid_bytes[12], uuid_bytes[13], uuid_bytes[14], uuid_bytes[15]
        );

        PairingData {
            pc_id,
            pc_name,
            rfcomm_uuid,
            phones: Vec::new(),
        }
    }

    #[cfg(unix)]
    fn write_file_0600(path: &Path, data: &PairingData) -> io::Result<()> {
        let json = serde_json::to_string_pretty(data)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;

        let mut file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(path)?;

        file.write_all(json.as_bytes())?;
        file.sync_all()?;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
        Ok(())
    }

    #[cfg(not(unix))]
    fn write_file_0600(path: &Path, data: &PairingData) -> io::Result<()> {
        let json = serde_json::to_string_pretty(data)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
        fs::write(path, json)?;
        Ok(())
    }

    fn persist(&self) -> io::Result<()> {
        let data = self.data.read().unwrap();
        Self::write_file_0600(&self.path, &data)
    }

    pub fn pc_id(&self) -> String {
        self.data.read().unwrap().pc_id.clone()
    }

    pub fn pc_name(&self) -> String {
        self.data.read().unwrap().pc_name.clone()
    }

    pub fn rfcomm_uuid(&self) -> String {
        self.data.read().unwrap().rfcomm_uuid.clone()
    }

    pub fn set_pc_name(&self, name: String) -> io::Result<()> {
        {
            let mut data = self.data.write().unwrap();
            data.pc_name = name;
        }
        self.persist()
    }

    /// Adds a new phone with label. Generates a new 32-byte random pairing key.
    /// Returns (phone_id, raw_key_bytes, base64url_key).
    pub fn add_phone(&self, label: &str) -> io::Result<(String, [u8; 32], String)> {
        let mut key_bytes = [0u8; 32];
        rand::thread_rng().fill_bytes(&mut key_bytes);
        let key_b64 = URL_SAFE_NO_PAD.encode(key_bytes);

        let mut id_bytes = [0u8; 8];
        rand::thread_rng().fill_bytes(&mut id_bytes);
        let id = format!("phone-{}", hex::encode(id_bytes));

        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();

        let record = PairedPhoneRecord {
            id: id.clone(),
            name: label.to_string(),
            key: key_b64.clone(),
            created_at: now,
            last_seen: None,
            last_transport: None,
        };

        {
            let mut data = self.data.write().unwrap();
            data.phones.push(record);
        }
        self.persist()?;

        Ok((id, key_bytes, key_b64))
    }

    /// List all paired phone records.
    pub fn list(&self) -> Vec<PairedPhoneRecord> {
        self.data.read().unwrap().phones.clone()
    }

    /// Rename a paired phone.
    pub fn rename(&self, phone_id: &str, new_name: &str) -> io::Result<bool> {
        let mut found = false;
        {
            let mut data = self.data.write().unwrap();
            if let Some(p) = data.phones.iter_mut().find(|p| p.id == phone_id) {
                p.name = new_name.to_string();
                found = true;
            }
        }
        if found {
            self.persist()?;
        }
        Ok(found)
    }

    /// Revoke a phone's pairing key (removes it so phone can no longer connect).
    pub fn revoke(&self, phone_id: &str) -> io::Result<Option<PairedPhoneRecord>> {
        let removed = {
            let mut data = self.data.write().unwrap();
            data.phones.iter().position(|p| p.id == phone_id).map(|pos| data.phones.remove(pos))
        };

        if removed.is_some() {
            self.persist()?;
        }
        Ok(removed)
    }

    /// Updates last_seen timestamp and transport when a packet arrives.
    pub fn update_last_seen(&self, phone_id: &str, transport: &str) -> io::Result<()> {
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();

        let mut updated = false;
        {
            let mut data = self.data.write().unwrap();
            if let Some(p) = data.phones.iter_mut().find(|p| p.id == phone_id) {
                p.last_seen = Some(now);
                p.last_transport = Some(transport.to_string());
                updated = true;
            }
        }
        if updated {
            self.persist()?;
        }
        Ok(())
    }
}

impl PairingRegistry for PairingStore {
    fn list_paired(&self) -> Vec<PairedPhone> {
        let data = self.data.read().unwrap();
        data.phones
            .iter()
            .filter_map(|p| {
                if let Ok(decoded) = URL_SAFE_NO_PAD.decode(&p.key)
                    && decoded.len() == 32
                {
                    let mut arr = [0u8; 32];
                    arr.copy_from_slice(&decoded);
                    return Some(PairedPhone {
                        id: p.id.clone(),
                        name: p.name.clone(),
                        key: PairingKey::new(arr),
                    });
                }
                None
            })
            .collect()
    }
}

mod hex {
    pub fn encode(bytes: impl AsRef<[u8]>) -> String {
        bytes
            .as_ref()
            .iter()
            .map(|b| format!("{:02x}", b))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_pairing_store_crud_and_permissions() {
        let temp_dir = std::env::temp_dir().join(format!("padly_store_test_{}", rand::random::<u64>()));
        let file_path = temp_dir.join("pairings.json");

        let store = PairingStore::load_or_create(&file_path).unwrap();
        assert_eq!(store.pc_id().len(), 16);
        assert!(!store.rfcomm_uuid().is_empty());

        // Check file permissions on Unix
        #[cfg(unix)]
        {
            let metadata = fs::metadata(&file_path).unwrap();
            let mode = metadata.permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "File permissions must be 0600");
        }

        // Add phone
        let (id1, key_bytes, _key_b64) = store.add_phone("Pixel 8").unwrap();
        assert_eq!(key_bytes.len(), 32);
        assert_eq!(store.list().len(), 1);

        // PairingRegistry trait check
        let paired = store.list_paired();
        assert_eq!(paired.len(), 1);
        assert_eq!(paired[0].id, id1);
        assert_eq!(paired[0].key.as_bytes(), &key_bytes);

        // Rename
        store.rename(&id1, "Pixel 8 Pro").unwrap();
        assert_eq!(store.list()[0].name, "Pixel 8 Pro");

        // Revoke
        let revoked = store.revoke(&id1).unwrap();
        assert!(revoked.is_some());
        assert!(store.list().is_empty());
        assert!(store.list_paired().is_empty());

        // Key uniqueness check across multiple generated phones
        let mut keys = std::collections::HashSet::new();
        for i in 0..10 {
            let (_, key, _) = store.add_phone(&format!("Phone {i}")).unwrap();
            assert!(keys.insert(key), "Generated pairing keys must be unique!");
        }

        let _ = fs::remove_dir_all(temp_dir);
    }
}
