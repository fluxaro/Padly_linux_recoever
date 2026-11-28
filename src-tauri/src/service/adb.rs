//! Automatic ADB USB Watcher and Tethering Service.
//!
//! Monitors Android device attachment via ADB and automatically executes
//! `adb reverse tcp:47821 tcp:47821` so the phone app can connect with 0.1ms wire latency.

use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tokio::sync::RwLock;
use tokio::time::{sleep, Duration};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdbStatus {
    pub available: bool,
    pub device_connected: bool,
    pub device_serial: Option<String>,
    pub reverse_active: bool,
    pub last_error: Option<String>,
}

pub struct AdbWatcher {
    port: u16,
    status: Arc<RwLock<AdbStatus>>,
}

impl AdbWatcher {
    pub fn new(port: u16) -> Self {
        Self {
            port,
            status: Arc::new(RwLock::new(AdbStatus::default())),
        }
    }

    pub fn status_handle(&self) -> Arc<RwLock<AdbStatus>> {
        self.status.clone()
    }

    pub async fn check_adb_available() -> bool {
        match tokio::process::Command::new("adb")
            .arg("version")
            .output()
            .await
        {
            Ok(out) => out.status.success(),
            Err(_) => false,
        }
    }

    pub async fn list_devices() -> Result<Vec<String>, String> {
        let out = tokio::process::Command::new("adb")
            .arg("devices")
            .output()
            .await
            .map_err(|e| e.to_string())?;

        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            return Err(err.into_owned());
        }

        let stdout = String::from_utf8_lossy(&out.stdout);
        Ok(parse_adb_devices(&stdout))
    }

    pub async fn reverse_device(serial: &str, port: u16) -> Result<(), String> {
        let port_spec = format!("tcp:{}", port);
        let out = tokio::process::Command::new("adb")
            .args(["-s", serial, "reverse", &port_spec, &port_spec])
            .output()
            .await
            .map_err(|e| e.to_string())?;

        if out.status.success() {
            Ok(())
        } else {
            let err = String::from_utf8_lossy(&out.stderr);
            Err(err.trim().to_string())
        }
    }

    pub async fn poll_and_update(&self) -> AdbStatus {
        let is_avail = Self::check_adb_available().await;
        if !is_avail {
            let mut st = self.status.write().await;
            st.available = false;
            st.device_connected = false;
            st.device_serial = None;
            st.reverse_active = false;
            st.last_error = None;
            return st.clone();
        }

        match Self::list_devices().await {
            Ok(devices) => {
                let mut st = self.status.write().await;
                st.available = true;
                if let Some(serial) = devices.first() {
                    let needs_reverse = !st.reverse_active || st.device_serial.as_deref() != Some(serial);
                    st.device_connected = true;
                    st.device_serial = Some(serial.clone());

                    if needs_reverse {
                        match Self::reverse_device(serial, self.port).await {
                            Ok(()) => {
                                tracing::info!(serial = %serial, port = self.port, "ADB reverse tunnel activated successfully");
                                st.reverse_active = true;
                                st.last_error = None;
                            }
                            Err(e) => {
                                tracing::warn!(serial = %serial, error = %e, "Failed to activate ADB reverse tunnel");
                                st.reverse_active = false;
                                st.last_error = Some(e);
                            }
                        }
                    }
                } else {
                    st.device_connected = false;
                    st.device_serial = None;
                    st.reverse_active = false;
                    st.last_error = None;
                }
                st.clone()
            }
            Err(e) => {
                let mut st = self.status.write().await;
                st.available = true;
                st.device_connected = false;
                st.reverse_active = false;
                st.last_error = Some(e);
                st.clone()
            }
        }
    }

    pub async fn force_reverse(&self) -> Result<AdbStatus, String> {
        let devices = Self::list_devices().await?;
        let serial = devices.first().ok_or_else(|| "No Android devices connected in 'device' state".to_string())?;
        Self::reverse_device(serial, self.port).await?;
        let mut st = self.status.write().await;
        st.available = true;
        st.device_connected = true;
        st.device_serial = Some(serial.clone());
        st.reverse_active = true;
        st.last_error = None;
        Ok(st.clone())
    }

    pub fn start_watcher(self: Arc<Self>) {
        tokio::spawn(async move {
            loop {
                self.poll_and_update().await;
                sleep(Duration::from_secs(3)).await;
            }
        });
    }
}

pub fn parse_adb_devices(output: &str) -> Vec<String> {
    let mut devices = Vec::new();
    for line in output.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with("List of devices") || trimmed.starts_with('*') {
            continue;
        }
        let parts: Vec<&str> = trimmed.split_whitespace().collect();
        if parts.len() >= 2 && parts[1] == "device" {
            devices.push(parts[0].to_string());
        }
    }
    devices
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_adb_devices() {
        let sample = "List of devices attached\n\
                      RFCR123456\tdevice\n\
                      emulator-5554\toffline\n\
                      192.168.1.50:5555\tunauthorized\n\
                      test-device-2\tdevice product:model\n";
        let parsed = parse_adb_devices(sample);
        assert_eq!(parsed, vec!["RFCR123456", "test-device-2"]);
    }

    #[test]
    fn test_parse_adb_devices_empty() {
        let sample = "List of devices attached\n\n";
        let parsed = parse_adb_devices(sample);
        assert!(parsed.is_empty());
    }
}
