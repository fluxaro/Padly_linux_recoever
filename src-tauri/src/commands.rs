//! Tauri IPC Commands and Event definitions for Padly UI.

use crate::pairing::firewall::{detect_firewall_commands, FirewallRecommendation};
use crate::pairing::mdns::MdnsService;
use crate::pairing::net::{get_network_interfaces, NetworkInterface};
use crate::pairing::qr::{generate_qr_svg, QrPayload};
use crate::pairing::store::{PairedPhoneRecord, PairingStore};
use crate::service::session::SessionCommand;
use crate::target::TargetKind;
use base64::Engine;
use serde::{Deserialize, Serialize};
use std::net::IpAddr;
use std::sync::Arc;
use tauri::State;
use tokio::sync::{mpsc, RwLock};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    pub pc_name: String,
    pub target: String, // "xbox" | "ds4"
    pub mouse_sensitivity: f32,
    pub ptt_key: String,
    pub volume_backend: String,
    pub start_with_login: bool,
    pub start_minimized: bool,
    pub log_level: String,
    pub udp_port: u16,
    pub tcp_port: u16,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppStatus {
    pub state: String, // "disconnected" | "waiting" | "connected" | "stalled"
    pub connected_phone: Option<String>,
    pub transport: Option<String>,
    pub packets_per_sec: u32,
    pub bytes_per_sec: u32,
    pub loss_estimate: f32,
    pub last_seen_age_ms: u32,
    pub last_rumble: Option<String>,
    pub target: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiagnosticChecks {
    pub uinput_writable: bool,
    pub uhid_writable: bool,
    pub in_input_group: bool,
    pub udev_rule_exists: bool,
    pub modules_load_exists: bool,
    pub bluetooth_active: bool,
    pub os_name: String,
    pub session_type: String,
}

/// Shared application state managed by Tauri.
pub struct AppState {
    pub store: PairingStore,
    pub mdns: Arc<MdnsService>,
    pub selected_interface: Arc<RwLock<Option<String>>>,
    pub settings: Arc<RwLock<AppSettings>>,
    pub status: Arc<RwLock<AppStatus>>,
    pub cmd_tx: mpsc::Sender<SessionCommand>,
    pub log_buffer: Arc<std::sync::Mutex<Vec<String>>>,
    pub adb_watcher: Arc<crate::service::adb::AdbWatcher>,
}

#[tauri::command]
pub async fn get_status(state: State<'_, AppState>) -> Result<AppStatus, String> {
    let s = state.status.read().await;
    Ok(s.clone())
}

#[tauri::command]
pub async fn list_interfaces() -> Result<Vec<NetworkInterface>, String> {
    Ok(get_network_interfaces())
}

#[tauri::command]
pub async fn set_interface(
    name: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let mut sel = state.selected_interface.write().await;
    *sel = Some(name.clone());

    // Update mDNS if matching interface is found
    let interfaces = get_network_interfaces();
    if let Some(iface) = interfaces.into_iter().find(|i| i.name == name) {
        let pc_id = state.store.pc_id();
        let pc_name = state.store.pc_name();
        let settings = state.settings.read().await;
        let _ = state
            .mdns
            .advertise(&pc_id, &pc_name, IpAddr::V4(iface.ip), settings.udp_port)
            .await;
    }
    Ok(())
}

#[tauri::command]
pub async fn add_phone(
    label: String,
    state: State<'_, AppState>,
) -> Result<PairedPhoneRecord, String> {
    let (id, _, _) = state
        .store
        .add_phone(&label)
        .map_err(|e| format!("Failed to add phone: {e}"))?;
    let list = state.store.list();
    list.into_iter()
        .find(|p| p.id == id)
        .ok_or_else(|| "Phone created but not found in list".to_string())
}

#[tauri::command]
pub async fn list_phones(state: State<'_, AppState>) -> Result<Vec<PairedPhoneRecord>, String> {
    Ok(state.store.list())
}

#[tauri::command]
pub async fn rename_phone(
    phone_id: String,
    new_name: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    state
        .store
        .rename(&phone_id, &new_name)
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
pub async fn revoke_phone(
    phone_id: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    state
        .store
        .revoke(&phone_id)
        .map_err(|e| e.to_string())?;
    let _ = state.cmd_tx.send(SessionCommand::Disconnect).await;
    Ok(())
}

#[derive(Serialize)]
pub struct QrResult {
    pub url: String,
    pub svg: String,
    pub host: String,
}

#[tauri::command]
pub async fn get_qr(
    phone_id: String,
    state: State<'_, AppState>,
) -> Result<QrResult, String> {
    let phones = state.store.list();
    let phone = phones
        .into_iter()
        .find(|p| p.id == phone_id)
        .ok_or_else(|| format!("Phone ID '{}' not found", phone_id))?;

    let decoded_key = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(&phone.key)
        .map_err(|e| e.to_string())?;
    let mut key = [0u8; 32];
    key.copy_from_slice(&decoded_key);

    let sel_iface = state.selected_interface.read().await.clone();
    let interfaces = get_network_interfaces();
    let host_ip = if let Some(name) = sel_iface {
        interfaces
            .iter()
            .find(|i| i.name == name)
            .map(|i| i.ip.to_string())
            .unwrap_or_else(|| "127.0.0.1".into())
    } else {
        interfaces
            .iter()
            .find(|i| i.is_default)
            .map(|i| i.ip.to_string())
            .unwrap_or_else(|| "127.0.0.1".into())
    };

    let settings = state.settings.read().await;
    let payload = QrPayload {
        pc_id: state.store.pc_id(),
        pc_name: state.store.pc_name(),
        key,
        host: host_ip.clone(),
        udp_port: settings.udp_port,
        tcp_port: settings.tcp_port,
        rfcomm_uuid: state.store.rfcomm_uuid(),
    };

    let url = payload.to_url();
    let svg = generate_qr_svg(&payload).map_err(|e| e.to_string())?;

    Ok(QrResult { url, svg, host: host_ip })
}

#[tauri::command]
pub async fn set_target(
    target: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let kind = match target.to_lowercase().as_str() {
        "xbox" | "xbox360" => TargetKind::Xbox360,
        _ => TargetKind::DualShock4,
    };
    {
        let mut s = state.settings.write().await;
        s.target = target.clone();
        let mut st = state.status.write().await;
        st.target = if kind == TargetKind::Xbox360 {
            "Xbox-compatible".into()
        } else {
            "PlayStation-compatible".into()
        };
    }
    let _ = state.cmd_tx.send(SessionCommand::SetTarget(kind)).await;
    Ok(())
}

#[tauri::command]
pub async fn get_settings(state: State<'_, AppState>) -> Result<AppSettings, String> {
    Ok(state.settings.read().await.clone())
}

#[tauri::command]
pub async fn set_settings(
    new_settings: AppSettings,
    state: State<'_, AppState>,
) -> Result<(), String> {
    state
        .store
        .set_pc_name(new_settings.pc_name.clone())
        .map_err(|e| e.to_string())?;
    let mut s = state.settings.write().await;
    *s = new_settings;
    Ok(())
}

#[tauri::command]
pub async fn run_pad_test(state: State<'_, AppState>) -> Result<String, String> {
    let target = state.settings.read().await.target.clone();
    #[cfg(target_os = "linux")]
    {
        tokio::task::spawn_blocking(move || {
            if target.to_lowercase().contains("ds4") || target.to_lowercase().contains("playstation") {
                crate::target::ds4::run_test_pad_ds4()
                    .map(|_| "DualShock 4 pad test completed successfully.".to_string())
                    .map_err(|e| e.to_string())
            } else {
                crate::target::xbox360::run_test_pad()
                    .map(|_| "Xbox 360 pad test completed successfully.".to_string())
                    .map_err(|e| e.to_string())
            }
        })
        .await
        .map_err(|e| e.to_string())?
    }
    #[cfg(not(target_os = "linux"))]
    {
        Err("Pad test is only supported on Linux".into())
    }
}

#[tauri::command]
pub async fn get_logs(state: State<'_, AppState>) -> Result<Vec<String>, String> {
    let logs = state
        .log_buffer
        .lock()
        .map_err(|e| e.to_string())?
        .clone();
    Ok(logs)
}

#[tauri::command]
pub async fn open_firewall_help(state: State<'_, AppState>) -> Result<FirewallRecommendation, String> {
    let port = state.settings.read().await.udp_port;
    Ok(detect_firewall_commands(port))
}

#[tauri::command]
pub async fn get_diagnostics() -> Result<DiagnosticChecks, String> {
    #[cfg(target_os = "windows")]
    {
        let vigem_installed = crate::target::windows_vigem::is_vigem_installed();
        Ok(DiagnosticChecks {
            uinput_writable: vigem_installed,
            uhid_writable: vigem_installed,
            in_input_group: true,
            udev_rule_exists: true,
            modules_load_exists: true,
            bluetooth_active: false,
            os_name: "Windows".into(),
            session_type: "Desktop".into(),
        })
    }
    #[cfg(not(target_os = "windows"))]
    {
        let uinput_writable = std::fs::OpenOptions::new()
            .write(true)
            .open("/dev/uinput")
            .is_ok();
        let uhid_writable = std::fs::OpenOptions::new()
            .write(true)
            .open("/dev/uhid")
            .is_ok();
        let udev_rule_exists = std::path::Path::new("/etc/udev/rules.d/99-padly.rules").exists();
        let modules_load_exists = std::path::Path::new("/etc/modules-load.d/padly.conf").exists();

        let groups_out = std::process::Command::new("groups")
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
            .unwrap_or_default();
        let in_input_group = groups_out.contains("input");

        let bt_status = std::process::Command::new("systemctl")
            .args(["is-active", "--quiet", "bluetooth"])
            .status()
            .map(|s| s.success())
            .unwrap_or(false);

        let os_name = std::fs::read_to_string("/etc/os-release")
            .unwrap_or_default()
            .lines()
            .find(|l| l.starts_with("PRETTY_NAME="))
            .map(|l| l.replace("PRETTY_NAME=", "").replace('"', ""))
            .unwrap_or_else(|| "Linux".into());

        let session_type = std::env::var("XDG_SESSION_TYPE").unwrap_or_else(|_| "unknown".into());

        Ok(DiagnosticChecks {
            uinput_writable,
            uhid_writable,
            in_input_group,
            udev_rule_exists,
            modules_load_exists,
            bluetooth_active: bt_status,
            os_name,
            session_type,
        })
    }
}

#[tauri::command]
pub async fn release_all_inputs(state: State<'_, AppState>) -> Result<(), String> {
    let _ = state.cmd_tx.send(SessionCommand::Disconnect).await;
    Ok(())
}

#[tauri::command]
pub async fn get_adb_status(state: State<'_, AppState>) -> Result<crate::service::adb::AdbStatus, String> {
    let s = state.adb_watcher.poll_and_update().await;
    Ok(s)
}

#[tauri::command]
pub async fn retry_adb_reverse(state: State<'_, AppState>) -> Result<crate::service::adb::AdbStatus, String> {
    state.adb_watcher.force_reverse().await
}
