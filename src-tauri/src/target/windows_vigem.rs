//! Windows ViGEmBus virtual controller targets.
//!
//! Implements Xbox 360 and DualShock 4 targets using `vigem-client` over ViGEmBus.
//!
//! ViGEmBus Maintenance Status Notice:
//! ViGEmBus was officially declared End-Of-Life (EOL) in late 2023 by Nefarius due to
//! trademark disputes with ViGEM GmbH. However, driver version 1.22.0 remains fully
//! functional and stable on Windows 10 and Windows 11. It remains the universal standard
//! virtual gamepad driver in the PC gaming ecosystem (used by DS4Windows, Parsec, Moonlight,
//! RPCS3, and others). The installer is available at:
//! https://github.com/nefarius/ViGEmBus/releases/latest

use super::{ControllerState, ControllerTarget, Rumble};
use crate::protocol::codec::buttons;
use std::io;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use vigem_client::{Client, DualShock4Wired, TargetId, XButtons, XGamepad, Xbox360Wired};

/// Checks whether the ViGEmBus driver is currently installed and responding.
pub fn is_vigem_installed() -> bool {
    Client::connect().is_ok()
}

/// Windows Virtual Xbox 360 Controller using ViGEmBus.
pub struct WindowsXbox360Target {
    target: Xbox360Wired<Client>,
    rumble: Arc<Mutex<Option<Rumble>>>,
    last_state: ControllerState,
    _active: Arc<AtomicBool>,
}

impl WindowsXbox360Target {
    pub fn new() -> io::Result<Self> {
        let client = Client::connect().map_err(|e| {
            io::Error::new(
                io::ErrorKind::NotConnected,
                format!(
                    "ViGEmBus driver not installed or not running ({e:?}).\n\
                     Please install ViGEmBus driver from https://github.com/nefarius/ViGEmBus/releases/latest"
                ),
            )
        })?;

        let mut target = Xbox360Wired::new(client, TargetId::XBOX360_WIRED);
        target.plugin().map_err(|e| {
            io::Error::new(
                io::ErrorKind::Other,
                format!("Failed to plugin Xbox 360 target to ViGEmBus: {e:?}"),
            )
        })?;
        target.wait_ready().map_err(|e| {
            io::Error::new(
                io::ErrorKind::Other,
                format!("Failed waiting for Xbox 360 target ready: {e:?}"),
            )
        })?;

        let rumble = Arc::new(Mutex::new(None));
        let rumble_clone = Arc::clone(&rumble);
        let active = Arc::new(AtomicBool::new(true));

        // Register force feedback rumble notifications
        if let Ok(sub) = target.request_notification() {
            let _ = sub.spawn_thread(move |_, data| {
                let large_motor = data.large_motor;
                let small_motor = data.small_motor;
                let r = Rumble {
                    strong: large_motor,
                    weak: small_motor,
                    duration_ms: 100,
                };
                if let Ok(mut lock) = rumble_clone.lock() {
                    *lock = Some(r);
                }
            });
        }

        Ok(Self {
            target,
            rumble,
            last_state: ControllerState::default(),
            _active: active,
        })
    }
}

impl ControllerTarget for WindowsXbox360Target {
    fn apply(&mut self, state: &ControllerState) -> io::Result<()> {
        if state == &self.last_state {
            return Ok(());
        }

        let mut x_buttons = 0u16;
        let b = state.buttons;

        if (b & buttons::A) != 0 {
            x_buttons |= XButtons::A;
        }
        if (b & buttons::B) != 0 {
            x_buttons |= XButtons::B;
        }
        if (b & buttons::X) != 0 {
            x_buttons |= XButtons::X;
        }
        if (b & buttons::Y) != 0 {
            x_buttons |= XButtons::Y;
        }
        if (b & buttons::LB) != 0 {
            x_buttons |= XButtons::LB;
        }
        if (b & buttons::RB) != 0 {
            x_buttons |= XButtons::RB;
        }
        if (b & buttons::BACK) != 0 {
            x_buttons |= XButtons::BACK;
        }
        if (b & buttons::START) != 0 {
            x_buttons |= XButtons::START;
        }
        if (b & buttons::HOME) != 0 {
            x_buttons |= XButtons::GUIDE;
        }
        if (b & buttons::L3) != 0 {
            x_buttons |= XButtons::LTHUMB;
        }
        if (b & buttons::R3) != 0 {
            x_buttons |= XButtons::RTHUMB;
        }

        // D-pad directions (opposing directions cancel)
        let up = (b & buttons::UP) != 0;
        let down = (b & buttons::DOWN) != 0;
        let left = (b & buttons::LEFT) != 0;
        let right = (b & buttons::RIGHT) != 0;

        if up && !down {
            x_buttons |= XButtons::UP;
        } else if down && !up {
            x_buttons |= XButtons::DOWN;
        }
        if left && !right {
            x_buttons |= XButtons::LEFT;
        } else if right && !left {
            x_buttons |= XButtons::RIGHT;
        }

        // Thumbstick Y axis in XInput:
        // In XInput, positive Y is UP (+32767).
        // The phone sends evdev convention (negative Y is UP: -32768).
        // Therefore, we invert Y: -ly and -ry, clamping appropriately to avoid -(-32768) overflow.
        let thumb_lx = state.lx;
        let thumb_ly = if state.ly == -32768 {
            32767
        } else {
            -state.ly
        };
        let thumb_rx = state.rx;
        let thumb_ry = if state.ry == -32768 {
            32767
        } else {
            -state.ry
        };

        let report = XGamepad {
            buttons: XButtons(x_buttons),
            left_trigger: state.lt,
            right_trigger: state.rt,
            thumb_lx,
            thumb_ly,
            thumb_rx,
            thumb_ry,
        };

        self.target.update(&report).map_err(|e| {
            io::Error::new(io::ErrorKind::Other, format!("Xbox 360 update failed: {e:?}"))
        })?;

        self.last_state = *state;
        Ok(())
    }

    fn release_all(&mut self) -> io::Result<()> {
        let zero_state = ControllerState::default();
        self.apply(&zero_state)
    }

    fn poll_rumble(&mut self) -> Option<Rumble> {
        let mut lock = self.rumble.lock().ok()?;
        lock.take()
    }

    fn name(&self) -> &'static str {
        "Microsoft X-Box 360 pad (ViGEm)"
    }
}

impl Drop for WindowsXbox360Target {
    fn drop(&mut self) {
        let _ = self.release_all();
        let _ = self.target.unplug();
    }
}

/// Windows Virtual DualShock 4 Controller using ViGEmBus.
pub struct WindowsDualShock4Target {
    target: DualShock4Wired<Client>,
    rumble: Arc<Mutex<Option<Rumble>>>,
    last_state: ControllerState,
}

impl WindowsDualShock4Target {
    pub fn new() -> io::Result<Self> {
        let client = Client::connect().map_err(|e| {
            io::Error::new(
                io::ErrorKind::NotConnected,
                format!(
                    "ViGEmBus driver not installed or not running ({e:?}).\n\
                     Please install ViGEmBus driver from https://github.com/nefarius/ViGEmBus/releases/latest"
                ),
            )
        })?;

        let mut target = DualShock4Wired::new(client, TargetId::DUALSHOCK4_WIRED);
        target.plugin().map_err(|e| {
            io::Error::new(
                io::ErrorKind::Other,
                format!("Failed to plugin DS4 target to ViGEmBus: {e:?}"),
            )
        })?;
        target.wait_ready().map_err(|e| {
            io::Error::new(
                io::ErrorKind::Other,
                format!("Failed waiting for DS4 target ready: {e:?}"),
            )
        })?;

        let rumble = Arc::new(Mutex::new(None));

        // Note: vigem-client 0.1.4 exposes request_notification() for Xbox360Wired,
        // but omitted the safe wrapper for DualShock4Wired. DS4 rumble output remains
        // available on Xbox 360 target or via future ViGEmBus DS4 notification API.

        Ok(Self {
            target,
            rumble,
            last_state: ControllerState::default(),
        })
    }
}

impl ControllerTarget for WindowsDualShock4Target {
    fn apply(&mut self, state: &ControllerState) -> io::Result<()> {
        if state == &self.last_state {
            return Ok(());
        }

        let mut report = vigem_client::DS4Report::default();

        // Convert sticks: i16 (-32768..32767) -> u8 (0..255) with 128 center
        let lx = (((state.lx as i32) + 32768) >> 8).clamp(0, 255) as u8;
        let ly = (((state.ly as i32) + 32768) >> 8).clamp(0, 255) as u8;
        let rx = (((state.rx as i32) + 32768) >> 8).clamp(0, 255) as u8;
        let ry = (((state.ry as i32) + 32768) >> 8).clamp(0, 255) as u8;

        report.thumb_lx = lx;
        report.thumb_ly = ly;
        report.thumb_rx = rx;
        report.thumb_ry = ry;

        report.trigger_l = state.lt;
        report.trigger_r = state.rt;

        // D-pad Hat (0..7 clockwise starting N, 8 = neutral)
        let b = state.buttons;
        let up = (b & buttons::UP) != 0;
        let down = (b & buttons::DOWN) != 0;
        let left = (b & buttons::LEFT) != 0;
        let right = (b & buttons::RIGHT) != 0;

        let hat = match (up, down, left, right) {
            (true, false, false, false) => 0, // N
            (true, false, false, true) => 1,  // NE
            (false, false, false, true) => 2, // E
            (false, true, false, true) => 3,  // SE
            (false, true, false, false) => 4, // S
            (false, true, true, false) => 5,  // SW
            (false, false, true, false) => 6, // W
            (true, false, true, false) => 7,  // NW
            _ => 8,                           // Neutral
        };

        let mut b1 = hat & 0x0F;
        // Square = 0x10, Cross = 0x20, Circle = 0x40, Triangle = 0x80
        if (b & buttons::X) != 0 {
            b1 |= 0x10; // Square
        }
        if (b & buttons::A) != 0 {
            b1 |= 0x20; // Cross
        }
        if (b & buttons::B) != 0 {
            b1 |= 0x40; // Circle
        }
        if (b & buttons::Y) != 0 {
            b1 |= 0x80; // Triangle
        }

        // Additional buttons: L1, R1, L2 (button), R2 (button), Share, Options, L3, R3
        let mut b2 = 0u8;
        if (b & buttons::LB) != 0 {
            b2 |= 0x01; // L1
        }
        if (b & buttons::RB) != 0 {
            b2 |= 0x02; // R1
        }
        if state.lt > 0 {
            b2 |= 0x04; // L2 button
        }
        if state.rt > 0 {
            b2 |= 0x08; // R2 button
        }
        if (b & buttons::BACK) != 0 {
            b2 |= 0x10; // Share
        }
        if (b & buttons::START) != 0 {
            b2 |= 0x20; // Options
        }
        if (b & buttons::L3) != 0 {
            b2 |= 0x40; // L3
        }
        if (b & buttons::R3) != 0 {
            b2 |= 0x80; // R3
        }

        // Special buttons: PS button (0x01), Touchpad Click (0x02)
        let mut special = 0u8;
        if (b & buttons::HOME) != 0 {
            special |= 0x01;
        }

        report.special = special;
        report.buttons = (b1 as u16) | ((b2 as u16) << 8);

        self.target.update(&report).map_err(|e| {
            io::Error::new(io::ErrorKind::Other, format!("DS4 update failed: {e:?}"))
        })?;

        self.last_state = *state;
        Ok(())
    }

    fn release_all(&mut self) -> io::Result<()> {
        let zero_state = ControllerState::default();
        self.apply(&zero_state)
    }

    fn poll_rumble(&mut self) -> Option<Rumble> {
        let mut lock = self.rumble.lock().ok()?;
        lock.take()
    }

    fn name(&self) -> &'static str {
        "Sony DualShock 4 (ViGEm)"
    }
}

impl Drop for WindowsDualShock4Target {
    fn drop(&mut self) {
        let _ = self.release_all();
        let _ = self.target.unplug();
    }
}
