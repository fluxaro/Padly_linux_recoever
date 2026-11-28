//! Windows System Action Handling (Core Audio & Media Keys).
//!
//! Handles:
//! - Master volume and mute via Windows Core Audio API (`IAudioEndpointVolume`).
//! - Media keys (Play/Pause, Next Track, Prev Track) via `SendInput`.
//! - Background volume watcher emitting changes.

use crate::protocol::codec::system_actions;
use crate::target::keyboard::DedicatedKeyboardWriter;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;
use tokio::time::sleep;

#[cfg(target_os = "windows")]
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
#[cfg(target_os = "windows")]
use windows::Win32::Media::Audio::{
    eConsole, eRender, IMMDeviceEnumerator, MMDeviceEnumerator,
};
#[cfg(target_os = "windows")]
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED,
};
#[cfg(target_os = "windows")]
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
};

/// Current PC audio status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AudioStatus {
    pub volume: u8,
    pub muted: bool,
}

/// Service managing system actions on Windows.
pub struct SystemService {
    status_rx: watch::Receiver<AudioStatus>,
    vol_tx: watch::Sender<Option<u8>>,
    watcher_shutdown: Arc<AtomicBool>,
}

impl SystemService {
    pub fn new(
        _keyboard: Option<Arc<DedicatedKeyboardWriter>>,
        _ptt_key: u16,
    ) -> (Self, watch::Receiver<AudioStatus>) {
        let (current_vol, current_mute) = get_windows_volume_and_mute().unwrap_or((50, false));
        let initial_status = AudioStatus {
            volume: current_vol,
            muted: current_mute,
        };
        let (status_tx, status_rx) = watch::channel(initial_status);
        let (vol_tx, mut vol_rx) = watch::channel::<Option<u8>>(None);
        let watcher_shutdown = Arc::new(AtomicBool::new(false));

        // Coalesced volume setting worker
        tokio::spawn(async move {
            while vol_rx.changed().await.is_ok() {
                let maybe_vol = *vol_rx.borrow_and_update();
                if let Some(vol) = maybe_vol {
                    tokio::task::spawn_blocking(move || {
                        set_windows_volume(vol);
                    })
                    .await
                    .ok();
                }
            }
        });

        // Background volume watcher polling every 500 ms
        let status_tx_clone = status_tx.clone();
        let shutdown_clone = Arc::clone(&watcher_shutdown);
        tokio::spawn(async move {
            let mut last_status = initial_status;
            while !shutdown_clone.load(Ordering::Relaxed) {
                sleep(Duration::from_millis(500)).await;
                if let Some((vol, muted)) = get_windows_volume_and_mute() {
                    let current = AudioStatus {
                        volume: vol,
                        muted,
                    };
                    if current != last_status {
                        last_status = current;
                        let _ = status_tx_clone.send(current);
                    }
                }
            }
        });

        let svc = Self {
            status_rx: status_rx.clone(),
            vol_tx,
            watcher_shutdown,
        };

        (svc, status_rx)
    }

    pub fn audio_status(&self) -> AudioStatus {
        *self.status_rx.borrow()
    }

    /// Handles incoming SYSTEM action packet.
    pub fn handle_action(
        &self,
        action: u8,
        param: u8,
        _keyboard: Option<&DedicatedKeyboardWriter>,
    ) {
        match action {
            system_actions::SET_VOLUME => {
                let vol_pct = param.min(100);
                let _ = self.vol_tx.send(Some(vol_pct));
            }
            system_actions::TOGGLE_MUTE => {
                toggle_windows_mute();
            }
            system_actions::PLAY_PAUSE => {
                send_windows_media_key(0xB3); // VK_MEDIA_PLAY_PAUSE
            }
            system_actions::NEXT => {
                send_windows_media_key(0xB0); // VK_MEDIA_NEXT_TRACK
            }
            system_actions::PREV => {
                send_windows_media_key(0xB1); // VK_MEDIA_PREV_TRACK
            }
            system_actions::PUSH_TO_TALK => {
                // Default Windows PTT: F13 (Scan code 0x64)
                #[cfg(target_os = "windows")]
                send_windows_scancode_key(0x64, false, param != 0);
            }
            _ => {
                tracing::debug!(action = action, param = param, "Unknown system action ignored");
            }
        }
    }
}

impl Drop for SystemService {
    fn drop(&mut self) {
        self.watcher_shutdown.store(true, Ordering::Relaxed);
    }
}

#[cfg(target_os = "windows")]
fn get_audio_endpoint_volume() -> windows::core::Result<IAudioEndpointVolume> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let device = enumerator.GetDefaultAudioEndpoint(eRender, eConsole)?;
        device.Activate(CLSCTX_ALL, None)
    }
}

/// Reads current Windows master volume and mute.
pub fn get_windows_volume_and_mute() -> Option<(u8, bool)> {
    #[cfg(target_os = "windows")]
    {
        let endpoint = get_audio_endpoint_volume().ok()?;
        unsafe {
            let scalar = endpoint.GetMasterVolumeLevelScalar().unwrap_or(0.0);
            let muted = endpoint.GetMute().map(|m| m.as_bool()).unwrap_or(false);
            let pct = ((scalar * 100.0).round() as u8).min(100);
            Some((pct, muted))
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        None
    }
}

/// Sets Windows master volume (0..100).
pub fn set_windows_volume(vol_pct: u8) -> bool {
    #[cfg(target_os = "windows")]
    {
        if let Ok(endpoint) = get_audio_endpoint_volume() {
            let scalar = (vol_pct as f32 / 100.0).clamp(0.0, 1.0);
            unsafe {
                endpoint.SetMasterVolumeLevelScalar(scalar, std::ptr::null()).is_ok()
            }
        } else {
            false
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = vol_pct;
        false
    }
}

/// Toggles Windows mute state.
pub fn toggle_windows_mute() -> bool {
    #[cfg(target_os = "windows")]
    {
        if let Ok(endpoint) = get_audio_endpoint_volume() {
            unsafe {
                if let Ok(current_mute) = endpoint.GetMute() {
                    let new_mute = !current_mute.as_bool();
                    endpoint.SetMute(new_mute, std::ptr::null()).is_ok()
                } else {
                    false
                }
            }
        } else {
            false
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

#[cfg(target_os = "windows")]
fn send_windows_media_key(vk: u16) {
    unsafe {
        let mut down = std::mem::zeroed::<INPUT>();
        down.r#type = INPUT_KEYBOARD;
        down.Anonymous.ki = KEYBDINPUT {
            wVk: vk,
            wScan: 0,
            dwFlags: 0,
            time: 0,
            dwExtraInfo: 0,
        };

        let mut up = std::mem::zeroed::<INPUT>();
        up.r#type = INPUT_KEYBOARD;
        up.Anonymous.ki = KEYBDINPUT {
            wVk: vk,
            wScan: 0,
            dwFlags: KEYEVENTF_KEYUP,
            time: 0,
            dwExtraInfo: 0,
        };

        let inputs = [down, up];
        SendInput(2, inputs.as_ptr(), std::mem::size_of::<INPUT>() as i32);
    }
}

#[cfg(target_os = "windows")]
fn send_windows_scancode_key(scancode: u16, extended: bool, pressed: bool) {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        KEYEVENTF_EXTENDEDKEY, KEYEVENTF_SCANCODE,
    };
    unsafe {
        let mut input = std::mem::zeroed::<INPUT>();
        input.r#type = INPUT_KEYBOARD;
        let mut flags = KEYEVENTF_SCANCODE;
        if !pressed {
            flags |= KEYEVENTF_KEYUP;
        }
        if extended {
            flags |= KEYEVENTF_EXTENDEDKEY;
        }
        input.Anonymous.ki = KEYBDINPUT {
            wVk: 0,
            wScan: scancode,
            dwFlags: flags,
            time: 0,
            dwExtraInfo: 0,
        };
        SendInput(1, &input, std::mem::size_of::<INPUT>() as i32);
    }
}

#[cfg(not(target_os = "windows"))]
fn send_windows_media_key(_vk: u16) {}
