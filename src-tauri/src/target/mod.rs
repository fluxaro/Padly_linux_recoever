//! Virtual controller and device targets.
//!
//! Provides the `ControllerTarget` trait, `ControllerState`, and target implementations.

use std::io;

#[cfg(target_os = "linux")]
pub mod ds4;
#[cfg(target_os = "linux")]
pub mod keyboard;
#[cfg(target_os = "linux")]
pub mod mouse;
#[cfg(target_os = "linux")]
pub mod xbox360;

#[cfg(target_os = "windows")]
pub mod windows_input;
#[cfg(target_os = "windows")]
pub mod windows_vigem;

#[cfg(target_os = "windows")]
pub use windows_input as mouse;
#[cfg(target_os = "windows")]
pub use windows_input as keyboard;

/// Controller target type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetKind {
    Xbox360,
    DualShock4,
}

/// Normalized controller state snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ControllerState {
    pub buttons: u32,
    pub lx: i16,
    pub ly: i16,
    pub rx: i16,
    pub ry: i16,
    pub lt: u8,
    pub rt: u8,
}

impl From<&crate::protocol::codec::StateMessage> for ControllerState {
    fn from(msg: &crate::protocol::codec::StateMessage) -> Self {
        Self {
            buttons: msg.buttons,
            lx: msg.lx,
            ly: msg.ly,
            rx: msg.rx,
            ry: msg.ry,
            lt: msg.lt,
            rt: msg.rt,
        }
    }
}

/// Force feedback rumble parameters sent to phone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rumble {
    pub strong: u8,
    pub weak: u8,
    pub duration_ms: u16,
}

/// Trait implemented by virtual controller targets (Xbox 360, DualShock 4).
pub trait ControllerTarget: Send + Sync {
    /// Applies incoming controller state, emitting only changed inputs.
    fn apply(&mut self, state: &ControllerState) -> io::Result<()>;

    /// Releases all buttons and zeroes all axes.
    fn release_all(&mut self) -> io::Result<()>;

    /// Polls for pending force feedback rumble events from the operating system.
    fn poll_rumble(&mut self) -> Option<Rumble>;

    /// Returns human-readable target name.
    fn name(&self) -> &'static str;
}
