//! System action handling and volume management per PROTOCOL.md v1.1.
//!
//! Handles:
//! - Volume control via Linux audio subsystems (`wpctl` with `pactl` fallback).
//! - Media control keys (play/pause, next, previous) via the virtual keyboard.
//! - PUSH_TO_TALK key press/release (default F13).
//! - Coalesced volume changes on background tasks with timeouts.
//! - Volume watcher task emitting PC_INFO events on volume/mute state changes.

use crate::protocol::codec::system_actions;
use crate::target::keyboard::DedicatedKeyboardWriter;
use evdev::KeyCode;
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;
use tokio::time::sleep;

/// Audio backend for volume control.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioBackend {
    Wpctl,
    Pactl,
    None,
}

impl AudioBackend {
    /// Detects available audio backend (prioritizing wpctl, then pactl).
    pub fn detect() -> Self {
        if which_tool("wpctl") {
            tracing::info!("Detected PipeWire audio backend via 'wpctl'");
            Self::Wpctl
        } else if which_tool("pactl") {
            tracing::info!("Detected PulseAudio/PipeWire audio backend via 'pactl'");
            Self::Pactl
        } else {
            tracing::warn!("No supported audio backend found (neither wpctl nor pactl found)");
            Self::None
        }
    }

    /// Sets volume (0..100) on default audio sink.
    pub fn set_volume(&self, vol_pct: u8) -> bool {
        let vol_pct = vol_pct.min(100);
        match self {
            Self::Wpctl => {
                let frac = (vol_pct as f32) / 100.0;
                let arg = format!("{:.2}", frac);
                Command::new("wpctl")
                    .args(["set-volume", "@DEFAULT_AUDIO_SINK@", &arg])
                    .status()
                    .map(|s| s.success())
                    .unwrap_or(false)
            }
            Self::Pactl => {
                let arg = format!("{}%", vol_pct);
                Command::new("pactl")
                    .args(["set-sink-volume", "@DEFAULT_SINK@", &arg])
                    .status()
                    .map(|s| s.success())
                    .unwrap_or(false)
            }
            Self::None => false,
        }
    }

    /// Toggles mute state on default audio sink.
    pub fn toggle_mute(&self) -> bool {
        match self {
            Self::Wpctl => Command::new("wpctl")
                .args(["set-mute", "@DEFAULT_AUDIO_SINK@", "toggle"])
                .status()
                .map(|s| s.success())
                .unwrap_or(false),
            Self::Pactl => Command::new("pactl")
                .args(["set-sink-mute", "@DEFAULT_SINK@", "toggle"])
                .status()
                .map(|s| s.success())
                .unwrap_or(false),
            Self::None => false,
        }
    }

    /// Queries current volume percentage (0..100) and muted status (true/false).
    pub fn get_volume_and_mute(&self) -> Option<(u8, bool)> {
        match self {
            Self::Wpctl => {
                let output = Command::new("wpctl")
                    .args(["get-volume", "@DEFAULT_AUDIO_SINK@"])
                    .output()
                    .ok()?;
                if !output.status.success() {
                    return None;
                }
                let text = String::from_utf8_lossy(&output.stdout);
                parse_wpctl_get_volume(&text)
            }
            Self::Pactl => {
                let output = Command::new("pactl")
                    .args(["get-sink-volume", "@DEFAULT_SINK@"])
                    .output()
                    .ok()?;
                let mute_out = Command::new("pactl")
                    .args(["get-sink-mute", "@DEFAULT_SINK@"])
                    .output()
                    .ok()?;
                if !output.status.success() {
                    return None;
                }
                let vol_text = String::from_utf8_lossy(&output.stdout);
                let mute_text = String::from_utf8_lossy(&mute_out.stdout);
                let vol = parse_pactl_volume(&vol_text)?;
                let muted = mute_text.to_lowercase().contains("yes");
                Some((vol, muted))
            }
            Self::None => None,
        }
    }
}

fn which_tool(name: &str) -> bool {
    Command::new("which")
        .arg(name)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// Parses output like "Volume: 0.76" or "Volume: 0.76 [MUTED]"
pub fn parse_wpctl_get_volume(output: &str) -> Option<(u8, bool)> {
    let muted = output.contains("[MUTED]");
    for part in output.split_whitespace() {
        if let Ok(v) = part.parse::<f32>() {
            let pct = ((v * 100.0).round() as u8).min(100);
            return Some((pct, muted));
        }
    }
    None
}

/// Parses pactl get-sink-volume output (e.g. "... 65% / -11.23 dB ...")
pub fn parse_pactl_volume(output: &str) -> Option<u8> {
    for part in output.split_whitespace() {
        if part.ends_with('%')
            && let Ok(num) = part.trim_end_matches('%').parse::<u8>() {
                return Some(num.min(100));
            }
    }
    None
}

/// Current PC audio status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AudioStatus {
    pub volume: u8,
    pub muted: bool,
}

/// System service controller that coordinates system actions and background workers.
pub struct SystemService {
    backend: AudioBackend,
    ptt_key: KeyCode,
    vol_tx: watch::Sender<Option<u8>>,
    status_rx: watch::Receiver<AudioStatus>,
}

impl SystemService {
    /// Creates a new SystemService with a background worker for volume changes
    /// and a background watcher for volume updates.
    pub fn new(
        _keyboard: Option<Arc<DedicatedKeyboardWriter>>,
        ptt_key: KeyCode,
    ) -> (Self, watch::Receiver<AudioStatus>) {
        let backend = AudioBackend::detect();
        let (vol_tx, mut vol_rx) = watch::channel::<Option<u8>>(None);
        let initial_status = backend.get_volume_and_mute().map(|(v, m)| AudioStatus {
            volume: v,
            muted: m,
        }).unwrap_or_default();
        let (status_tx, status_rx) = watch::channel(initial_status);

        // 1. Dedicated task for coalesced volume setting
        let backend_setter = backend;
        tokio::spawn(async move {
            while vol_rx.changed().await.is_ok() {
                let maybe_vol = *vol_rx.borrow_and_update();
                if let Some(vol) = maybe_vol {
                    // Run command with timeout on blocking thread so the async runtime is never blocked
                    let _ = tokio::time::timeout(
                        Duration::from_millis(500),
                        tokio::task::spawn_blocking(move || {
                            backend_setter.set_volume(vol);
                        }),
                    )
                    .await;
                }
            }
        });

        // 2. Background volume watcher polling every 500 ms
        let backend_watcher = backend;
        let status_tx_clone = status_tx.clone();
        tokio::spawn(async move {
            let mut last_status = AudioStatus::default();
            loop {
                sleep(Duration::from_millis(500)).await;
                let res = tokio::task::spawn_blocking(move || {
                    backend_watcher.get_volume_and_mute()
                })
                .await;

                if let Ok(Some((vol, muted))) = res {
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

        let service = Self {
            backend,
            ptt_key,
            vol_tx,
            status_rx: status_rx.clone(),
        };

        (service, status_rx)
    }

    pub fn audio_status(&self) -> AudioStatus {
        *self.status_rx.borrow()
    }

    /// Handles a SYSTEM message action per PROTOCOL.md.
    pub fn handle_action(
        &self,
        action: u8,
        value: u8,
        keyboard: Option<&DedicatedKeyboardWriter>,
    ) {
        match action {
            system_actions::SET_VOLUME => {
                // Coalesced: newest wins via watch channel
                let _ = self.vol_tx.send(Some(value));
            }
            system_actions::TOGGLE_MUTE => {
                let backend = self.backend;
                tokio::task::spawn_blocking(move || {
                    backend.toggle_mute();
                });
            }
            system_actions::PLAY_PAUSE => {
                if let Some(kb) = keyboard {
                    let _ = kb.set_key(KeyCode::KEY_PLAYPAUSE, true);
                    thread_sleep_release_key(kb, KeyCode::KEY_PLAYPAUSE);
                }
            }
            system_actions::NEXT => {
                if let Some(kb) = keyboard {
                    let _ = kb.set_key(KeyCode::KEY_NEXTSONG, true);
                    thread_sleep_release_key(kb, KeyCode::KEY_NEXTSONG);
                }
            }
            system_actions::PREV => {
                if let Some(kb) = keyboard {
                    let _ = kb.set_key(KeyCode::KEY_PREVIOUSSONG, true);
                    thread_sleep_release_key(kb, KeyCode::KEY_PREVIOUSSONG);
                }
            }
            system_actions::PUSH_TO_TALK => {
                // 1 down, 0 up
                if let Some(kb) = keyboard {
                    let pressed = value != 0;
                    let _ = kb.set_key(self.ptt_key, pressed);
                }
            }
            _ => {
                tracing::debug!(action = action, "Ignoring unknown system action");
            }
        }
    }
}

fn thread_sleep_release_key(kb: &DedicatedKeyboardWriter, key: KeyCode) {
    // Media key press pulse: spawn short task to release after 50 ms
    std::thread::sleep(Duration::from_millis(50));
    let _ = kb.set_key(key, false);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_wpctl_volume() {
        let normal = "Volume: 0.76";
        assert_eq!(parse_wpctl_get_volume(normal), Some((76, false)));

        let muted = "Volume: 0.76 [MUTED]";
        assert_eq!(parse_wpctl_get_volume(muted), Some((76, true)));

        let full = "Volume: 1.00";
        assert_eq!(parse_wpctl_get_volume(full), Some((100, false)));

        let zero = "Volume: 0.00";
        assert_eq!(parse_wpctl_get_volume(zero), Some((0, false)));

        let invalid = "Sink not found";
        assert_eq!(parse_wpctl_get_volume(invalid), None);
    }

    #[test]
    fn test_parse_pactl_volume() {
        let sample = "Volume: front-left: 42598 /  65% / -11.23 dB,   front-right: 42598 /  65% / -11.23 dB";
        assert_eq!(parse_pactl_volume(sample), Some(65));
    }
}
