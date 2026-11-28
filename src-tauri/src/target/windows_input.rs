//! Windows virtual mouse and keyboard implementation using SendInput.
//!
//! Provides scancode-based keyboard simulation for game compatibility,
//! Unicode text typing via `KEYEVENTF_UNICODE`, and mouse relative motion/buttons.

use crate::protocol::codec::{key_modifiers, mouse_buttons};
use std::collections::BTreeSet;
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

#[cfg(target_os = "windows")]
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY,
    KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE, KEYEVENTF_UNICODE, MOUSEEVENTF_HWHEEL,
    MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP,
    MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_WHEEL,
    MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, MOUSEINPUT,
};

#[cfg(target_os = "windows")]
const XBUTTON1_VAL: u32 = 0x0001;
#[cfg(target_os = "windows")]
const XBUTTON2_VAL: u32 = 0x0002;

/// Mouse sensitivity settings.
#[derive(Debug, Clone, Copy)]
pub struct MouseSettings {
    pub sensitivity: f32,
}

impl Default for MouseSettings {
    fn default() -> Self {
        Self { sensitivity: 1.0 }
    }
}

/// Mouse commands for dedicated worker thread.
#[derive(Debug, Clone)]
pub enum MouseCommand {
    Apply {
        dx: i16,
        dy: i16,
        wheel: i8,
        hwheel: i8,
        mbuttons: u8,
    },
    SetSettings(MouseSettings),
    ReleaseAll,
}

/// Windows virtual mouse writer running on dedicated thread.
pub struct DedicatedMouseWriter {
    cmd_tx: std::sync::mpsc::Sender<MouseCommand>,
    shutdown: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl DedicatedMouseWriter {
    pub fn new(settings: MouseSettings) -> io::Result<Self> {
        let (cmd_tx, cmd_rx) = std::sync::mpsc::channel::<MouseCommand>();
        let shutdown = Arc::new(AtomicBool::new(false));
        let shutdown_clone = Arc::clone(&shutdown);

        let handle = thread::Builder::new()
            .name("padly-win-mouse-writer".into())
            .spawn(move || {
                let mut current_settings = settings;
                let mut prev_buttons = 0u8;
                let mut sub_x = 0.0f32;
                let mut sub_y = 0.0f32;

                while !shutdown_clone.load(Ordering::Relaxed) {
                    match cmd_rx.recv_timeout(Duration::from_millis(50)) {
                        Ok(cmd) => match cmd {
                            MouseCommand::Apply {
                                dx,
                                dy,
                                wheel,
                                hwheel,
                                mbuttons,
                            } => {
                                #[cfg(target_os = "windows")]
                                {
                                    send_windows_mouse(
                                        dx,
                                        dy,
                                        wheel,
                                        hwheel,
                                        mbuttons,
                                        &mut prev_buttons,
                                        current_settings.sensitivity,
                                        &mut sub_x,
                                        &mut sub_y,
                                    );
                                }
                            }
                            MouseCommand::SetSettings(s) => {
                                current_settings = s;
                            }
                            MouseCommand::ReleaseAll => {
                                #[cfg(target_os = "windows")]
                                {
                                    release_windows_mouse_buttons(&mut prev_buttons);
                                }
                            }
                        },
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                }

                #[cfg(target_os = "windows")]
                release_windows_mouse_buttons(&mut prev_buttons);
            })?;

        Ok(Self {
            cmd_tx,
            shutdown,
            handle: Some(handle),
        })
    }

    pub fn send_mouse(
        &self,
        dx: i16,
        dy: i16,
        wheel: i8,
        hwheel: i8,
        mbuttons: u8,
    ) -> Result<(), std::sync::mpsc::SendError<MouseCommand>> {
        self.cmd_tx.send(MouseCommand::Apply {
            dx,
            dy,
            wheel,
            hwheel,
            mbuttons,
        })
    }

    pub fn release_all(&self) -> Result<(), std::sync::mpsc::SendError<MouseCommand>> {
        self.cmd_tx.send(MouseCommand::ReleaseAll)
    }

    pub fn set_settings(
        &self,
        settings: MouseSettings,
    ) -> Result<(), std::sync::mpsc::SendError<MouseCommand>> {
        self.cmd_tx.send(MouseCommand::SetSettings(settings))
    }
}

impl Drop for DedicatedMouseWriter {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Relaxed);
        let _ = self.cmd_tx.send(MouseCommand::ReleaseAll);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

#[cfg(target_os = "windows")]
fn send_windows_mouse(
    dx: i16,
    dy: i16,
    wheel: i8,
    hwheel: i8,
    mbuttons: u8,
    prev_buttons: &mut u8,
    sensitivity: f32,
    sub_x: &mut f32,
    sub_y: &mut f32,
) {
    let mut inputs: Vec<INPUT> = Vec::new();

    // 1. Movement with fractional accumulation
    let eff_x = (dx as f32) * sensitivity + *sub_x;
    let eff_y = (dy as f32) * sensitivity + *sub_y;
    let int_x = eff_x.trunc() as i32;
    let int_y = eff_y.trunc() as i32;
    *sub_x = eff_x.fract();
    *sub_y = eff_y.fract();

    if int_x != 0 || int_y != 0 {
        let mut input = unsafe { std::mem::zeroed::<INPUT>() };
        input.r#type = INPUT_MOUSE;
        input.Anonymous.mi = MOUSEINPUT {
            dx: int_x,
            dy: int_y,
            mouseData: 0,
            dwFlags: MOUSEEVENTF_MOVE,
            time: 0,
            dwExtraInfo: 0,
        };
        inputs.push(input);
    }

    // 2. Buttons diffing
    let diff = mbuttons ^ *prev_buttons;
    if diff != 0 {
        // Left
        if (diff & mouse_buttons::LEFT) != 0 {
            let mut input = unsafe { std::mem::zeroed::<INPUT>() };
            input.r#type = INPUT_MOUSE;
            input.Anonymous.mi.dwFlags = if (mbuttons & mouse_buttons::LEFT) != 0 {
                MOUSEEVENTF_LEFTDOWN
            } else {
                MOUSEEVENTF_LEFTUP
            };
            inputs.push(input);
        }
        // Right
        if (diff & mouse_buttons::RIGHT) != 0 {
            let mut input = unsafe { std::mem::zeroed::<INPUT>() };
            input.r#type = INPUT_MOUSE;
            input.Anonymous.mi.dwFlags = if (mbuttons & mouse_buttons::RIGHT) != 0 {
                MOUSEEVENTF_RIGHTDOWN
            } else {
                MOUSEEVENTF_RIGHTUP
            };
            inputs.push(input);
        }
        // Middle
        if (diff & mouse_buttons::MIDDLE) != 0 {
            let mut input = unsafe { std::mem::zeroed::<INPUT>() };
            input.r#type = INPUT_MOUSE;
            input.Anonymous.mi.dwFlags = if (mbuttons & mouse_buttons::MIDDLE) != 0 {
                MOUSEEVENTF_MIDDLEDOWN
            } else {
                MOUSEEVENTF_MIDDLEUP
            };
            inputs.push(input);
        }
        // Side (XBUTTON1)
        if (diff & mouse_buttons::BACK) != 0 {
            let mut input = unsafe { std::mem::zeroed::<INPUT>() };
            input.r#type = INPUT_MOUSE;
            input.Anonymous.mi.mouseData = XBUTTON1_VAL;
            input.Anonymous.mi.dwFlags = if (mbuttons & mouse_buttons::BACK) != 0 {
                MOUSEEVENTF_XDOWN
            } else {
                MOUSEEVENTF_XUP
            };
            inputs.push(input);
        }
        // Extra (XBUTTON2)
        if (diff & mouse_buttons::FORWARD) != 0 {
            let mut input = unsafe { std::mem::zeroed::<INPUT>() };
            input.r#type = INPUT_MOUSE;
            input.Anonymous.mi.mouseData = XBUTTON2_VAL;
            input.Anonymous.mi.dwFlags = if (mbuttons & mouse_buttons::FORWARD) != 0 {
                MOUSEEVENTF_XDOWN
            } else {
                MOUSEEVENTF_XUP
            };
            inputs.push(input);
        }
        *prev_buttons = mbuttons;
    }

    // 3. Vertical wheel (1 notch = WHEEL_DELTA 120)
    if wheel != 0 {
        let mut input = unsafe { std::mem::zeroed::<INPUT>() };
        input.r#type = INPUT_MOUSE;
        input.Anonymous.mi.dwFlags = MOUSEEVENTF_WHEEL;
        input.Anonymous.mi.mouseData = (wheel as i32 * 120) as u32;
        inputs.push(input);
    }

    // 4. Horizontal wheel (1 notch = WHEEL_DELTA 120)
    if hwheel != 0 {
        let mut input = unsafe { std::mem::zeroed::<INPUT>() };
        input.r#type = INPUT_MOUSE;
        input.Anonymous.mi.dwFlags = MOUSEEVENTF_HWHEEL;
        input.Anonymous.mi.mouseData = (hwheel as i32 * 120) as u32;
        inputs.push(input);
    }

    if !inputs.is_empty() {
        unsafe {
            SendInput(
                inputs.len() as u32,
                inputs.as_ptr(),
                std::mem::size_of::<INPUT>() as i32,
            );
        }
    }
}

#[cfg(target_os = "windows")]
fn release_windows_mouse_buttons(prev_buttons: &mut u8) {
    if *prev_buttons == 0 {
        return;
    }
    let mut inputs: Vec<INPUT> = Vec::new();

    if (*prev_buttons & mouse_buttons::LEFT) != 0 {
        let mut input = unsafe { std::mem::zeroed::<INPUT>() };
        input.r#type = INPUT_MOUSE;
        input.Anonymous.mi.dwFlags = MOUSEEVENTF_LEFTUP;
        inputs.push(input);
    }
    if (*prev_buttons & mouse_buttons::RIGHT) != 0 {
        let mut input = unsafe { std::mem::zeroed::<INPUT>() };
        input.r#type = INPUT_MOUSE;
        input.Anonymous.mi.dwFlags = MOUSEEVENTF_RIGHTUP;
        inputs.push(input);
    }
    if (*prev_buttons & mouse_buttons::MIDDLE) != 0 {
        let mut input = unsafe { std::mem::zeroed::<INPUT>() };
        input.r#type = INPUT_MOUSE;
        input.Anonymous.mi.dwFlags = MOUSEEVENTF_MIDDLEUP;
        inputs.push(input);
    }
    if (*prev_buttons & mouse_buttons::BACK) != 0 {
        let mut input = unsafe { std::mem::zeroed::<INPUT>() };
        input.r#type = INPUT_MOUSE;
        input.Anonymous.mi.mouseData = XBUTTON1_VAL;
        input.Anonymous.mi.dwFlags = MOUSEEVENTF_XUP;
        inputs.push(input);
    }
    if (*prev_buttons & mouse_buttons::FORWARD) != 0 {
        let mut input = unsafe { std::mem::zeroed::<INPUT>() };
        input.r#type = INPUT_MOUSE;
        input.Anonymous.mi.mouseData = XBUTTON2_VAL;
        input.Anonymous.mi.dwFlags = MOUSEEVENTF_XUP;
        inputs.push(input);
    }

    *prev_buttons = 0;

    if !inputs.is_empty() {
        unsafe {
            SendInput(
                inputs.len() as u32,
                inputs.as_ptr(),
                std::mem::size_of::<INPUT>() as i32,
            );
        }
    }
}

/// Commands for dedicated keyboard writer.
#[derive(Debug, Clone)]
pub enum KeyboardCommand {
    ApplyKeys {
        modifiers: u8,
        keys: [u8; 6],
    },
    TypeText(String),
    SetKey {
        scancode: u16,
        is_extended: bool,
        pressed: bool,
    },
    ReleaseAll,
}

/// Windows virtual keyboard writer running on dedicated thread.
pub struct DedicatedKeyboardWriter {
    cmd_tx: std::sync::mpsc::Sender<KeyboardCommand>,
    shutdown: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl DedicatedKeyboardWriter {
    pub fn new() -> io::Result<Self> {
        let (cmd_tx, cmd_rx) = std::sync::mpsc::channel::<KeyboardCommand>();
        let shutdown = Arc::new(AtomicBool::new(false));
        let shutdown_clone = Arc::clone(&shutdown);

        let handle = thread::Builder::new()
            .name("padly-win-keyboard-writer".into())
            .spawn(move || {
                let mut held_keys: BTreeSet<(u16, bool)> = BTreeSet::new();
                let mut last_keys_packet = Instant::now();

                while !shutdown_clone.load(Ordering::Relaxed) {
                    match cmd_rx.recv_timeout(Duration::from_millis(10)) {
                        Ok(cmd) => match cmd {
                            KeyboardCommand::ApplyKeys { modifiers, keys } => {
                                last_keys_packet = Instant::now();
                                #[cfg(target_os = "windows")]
                                apply_windows_keys(modifiers, &keys, &mut held_keys);
                            }
                            KeyboardCommand::TypeText(text) => {
                                #[cfg(target_os = "windows")]
                                type_windows_unicode_text(&text);
                            }
                            KeyboardCommand::SetKey {
                                scancode,
                                is_extended,
                                pressed,
                            } => {
                                #[cfg(target_os = "windows")]
                                set_windows_single_key(
                                    scancode,
                                    is_extended,
                                    pressed,
                                    &mut held_keys,
                                );
                            }
                            KeyboardCommand::ReleaseAll => {
                                #[cfg(target_os = "windows")]
                                release_all_windows_keys(&mut held_keys);
                            }
                        },
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                            // Watchdog rule: release all keys if no KEYS packet arrives for 300 ms while any is held
                            if !held_keys.is_empty()
                                && last_keys_packet.elapsed() >= Duration::from_millis(300)
                            {
                                #[cfg(target_os = "windows")]
                                release_all_windows_keys(&mut held_keys);
                            }
                        }
                        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                }

                #[cfg(target_os = "windows")]
                release_all_windows_keys(&mut held_keys);
            })?;

        Ok(Self {
            cmd_tx,
            shutdown,
            handle: Some(handle),
        })
    }

    pub fn send_keys(
        &self,
        modifiers: u8,
        keys: [u8; 6],
    ) -> Result<(), std::sync::mpsc::SendError<KeyboardCommand>> {
        self.cmd_tx.send(KeyboardCommand::ApplyKeys {
            modifiers,
            keys,
        })
    }

    pub fn type_text(&self, text: String) -> Result<(), std::sync::mpsc::SendError<KeyboardCommand>> {
        self.cmd_tx.send(KeyboardCommand::TypeText(text))
    }

    pub fn release_all(&self) -> Result<(), std::sync::mpsc::SendError<KeyboardCommand>> {
        self.cmd_tx.send(KeyboardCommand::ReleaseAll)
    }

    pub fn set_key(
        &self,
        scancode: u16,
        is_extended: bool,
        pressed: bool,
    ) -> Result<(), std::sync::mpsc::SendError<KeyboardCommand>> {
        self.cmd_tx.send(KeyboardCommand::SetKey {
            scancode,
            is_extended,
            pressed,
        })
    }
}

impl Drop for DedicatedKeyboardWriter {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Relaxed);
        let _ = self.cmd_tx.send(KeyboardCommand::ReleaseAll);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

/// Windows Scancode descriptor (Make scancode, extended flag).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct WinScancode {
    pub code: u16,
    pub extended: bool,
}

/// Maps USB HID Usage ID (Page 0x07) to Windows Make Scan Code (PS/2 Set 1 format).
/// Using hardware scan codes allows DirectInput and RawInput games to properly receive keystrokes.
pub fn hid_usage_to_scancode(usage: u8) -> Option<WinScancode> {
    let (code, extended) = match usage {
        // Letters A-Z
        0x04 => (0x1E, false), // A
        0x05 => (0x30, false), // B
        0x06 => (0x2E, false), // C
        0x07 => (0x20, false), // D
        0x08 => (0x12, false), // E
        0x09 => (0x21, false), // F
        0x0A => (0x22, false), // G
        0x0B => (0x23, false), // H
        0x0C => (0x17, false), // I
        0x0D => (0x24, false), // J
        0x0E => (0x25, false), // K
        0x0F => (0x26, false), // L
        0x10 => (0x32, false), // M
        0x11 => (0x31, false), // N
        0x12 => (0x18, false), // O
        0x13 => (0x19, false), // P
        0x14 => (0x10, false), // Q
        0x15 => (0x13, false), // R
        0x16 => (0x1F, false), // S
        0x17 => (0x14, false), // T
        0x18 => (0x16, false), // U
        0x19 => (0x2F, false), // V
        0x1A => (0x11, false), // W
        0x1B => (0x2D, false), // X
        0x1C => (0x15, false), // Y
        0x1D => (0x2C, false), // Z

        // Digits 1-9, 0
        0x1E => (0x02, false), // 1
        0x1F => (0x03, false), // 2
        0x20 => (0x04, false), // 3
        0x21 => (0x05, false), // 4
        0x22 => (0x06, false), // 5
        0x23 => (0x07, false), // 6
        0x24 => (0x08, false), // 7
        0x25 => (0x09, false), // 8
        0x26 => (0x0A, false), // 9
        0x27 => (0x0B, false), // 0

        // Common controls
        0x28 => (0x1C, false), // Enter
        0x29 => (0x01, false), // Escape
        0x2A => (0x0E, false), // Backspace
        0x2B => (0x0F, false), // Tab
        0x2C => (0x39, false), // Space
        0x2D => (0x0C, false), // -
        0x2E => (0x0D, false), // =
        0x2F => (0x1A, false), // [
        0x30 => (0x1B, false), // ]
        0x31 => (0x2B, false), // \
        0x33 => (0x27, false), // ;
        0x34 => (0x28, false), // '
        0x35 => (0x29, false), // `
        0x36 => (0x33, false), // ,
        0x37 => (0x34, false), // .
        0x38 => (0x35, false), // /
        0x39 => (0x3A, false), // CapsLock

        // Function keys F1-F12
        0x3A => (0x3B, false), // F1
        0x3B => (0x3C, false), // F2
        0x3C => (0x3D, false), // F3
        0x3D => (0x3E, false), // F4
        0x3E => (0x3F, false), // F5
        0x3F => (0x40, false), // F6
        0x40 => (0x41, false), // F7
        0x41 => (0x42, false), // F8
        0x42 => (0x43, false), // F9
        0x43 => (0x44, false), // F10
        0x44 => (0x57, false), // F11
        0x45 => (0x58, false), // F12

        // Nav & System keys (extended)
        0x46 => (0x37, true),  // PrintScreen
        0x47 => (0x46, false), // ScrollLock
        0x48 => (0x45, true),  // Pause/Break
        0x49 => (0x52, true),  // Insert
        0x4A => (0x47, true),  // Home
        0x4B => (0x49, true),  // PageUp
        0x4C => (0x53, true),  // Delete
        0x4D => (0x4F, true),  // End
        0x4E => (0x51, true),  // PageDown
        0x4F => (0x4D, true),  // Right
        0x50 => (0x4B, true),  // Left
        0x51 => (0x50, true),  // Down
        0x52 => (0x48, true),  // Up

        // Keypad
        0x53 => (0x45, false), // NumLock
        0x54 => (0x35, true),  // Keypad /
        0x55 => (0x37, false), // Keypad *
        0x56 => (0x4A, false), // Keypad -
        0x57 => (0x4E, false), // Keypad +
        0x58 => (0x1C, true),  // Keypad Enter
        0x59 => (0x4F, false), // Keypad 1
        0x5A => (0x50, false), // Keypad 2
        0x5B => (0x51, false), // Keypad 3
        0x5C => (0x4B, false), // Keypad 4
        0x5D => (0x4C, false), // Keypad 5
        0x5E => (0x4D, false), // Keypad 6
        0x5F => (0x47, false), // Keypad 7
        0x60 => (0x48, false), // Keypad 8
        0x61 => (0x49, false), // Keypad 9
        0x62 => (0x52, false), // Keypad 0
        0x63 => (0x53, false), // Keypad .

        // F13-F24 (Scan codes 0x64..0x6F)
        0x68 => (0x64, false), // F13
        0x69 => (0x65, false), // F14
        0x6A => (0x66, false), // F15
        0x6B => (0x67, false), // F16
        0x6C => (0x68, false), // F17
        0x6D => (0x69, false), // F18
        0x6E => (0x6A, false), // F19
        0x6F => (0x6B, false), // F20
        0x70 => (0x6C, false), // F21
        0x71 => (0x6D, false), // F22
        0x72 => (0x6E, false), // F23
        0x73 => (0x6F, false), // F24

        // Modifiers
        0xE0 => (0x1D, false), // LCtrl
        0xE1 => (0x2A, false), // LShift
        0xE2 => (0x38, false), // LAlt
        0xE3 => (0x5B, true),  // LMeta / Win
        0xE4 => (0x1D, true),  // RCtrl
        0xE5 => (0x36, false), // RShift
        0xE6 => (0x38, true),  // RAlt
        0xE7 => (0x5C, true),  // RMeta / Win

        _ => return None,
    };

    Some(WinScancode {
        code,
        extended,
    })
}

/// Maps modifier bit to scancode.
pub fn modifier_bit_to_scancode(bit: u8) -> Option<WinScancode> {
    match bit {
        key_modifiers::LCTRL => Some(WinScancode {
            code: 0x1D,
            extended: false,
        }),
        key_modifiers::LSHIFT => Some(WinScancode {
            code: 0x2A,
            extended: false,
        }),
        key_modifiers::LALT => Some(WinScancode {
            code: 0x38,
            extended: false,
        }),
        key_modifiers::LMETA => Some(WinScancode {
            code: 0x5B,
            extended: true,
        }),
        key_modifiers::RCTRL => Some(WinScancode {
            code: 0x1D,
            extended: true,
        }),
        key_modifiers::RSHIFT => Some(WinScancode {
            code: 0x36,
            extended: false,
        }),
        key_modifiers::RALT => Some(WinScancode {
            code: 0x38,
            extended: true,
        }),
        key_modifiers::RMETA => Some(WinScancode {
            code: 0x5C,
            extended: true,
        }),
        _ => None,
    }
}

#[cfg(target_os = "windows")]
fn apply_windows_keys(
    modifiers: u8,
    keys: &[u8; 6],
    held_keys: &mut BTreeSet<(u16, bool)>,
) {
    let mut target_set = BTreeSet::new();

    // Modifiers
    const MOD_MASKS: [u8; 8] = [
        key_modifiers::LCTRL,
        key_modifiers::LSHIFT,
        key_modifiers::LALT,
        key_modifiers::LMETA,
        key_modifiers::RCTRL,
        key_modifiers::RSHIFT,
        key_modifiers::RALT,
        key_modifiers::RMETA,
    ];
    for &m in &MOD_MASKS {
        if (modifiers & m) != 0 {
            if let Some(sc) = modifier_bit_to_scancode(m) {
                target_set.insert((sc.code, sc.extended));
            }
        }
    }

    // Up to 6 keys
    for &usage in keys {
        if usage != 0 {
            if let Some(sc) = hid_usage_to_scancode(usage) {
                target_set.insert((sc.code, sc.extended));
            }
        }
    }

    let mut inputs: Vec<INPUT> = Vec::new();

    // Releases: held - target
    for &(code, extended) in held_keys.iter() {
        if !target_set.contains(&(code, extended)) {
            let mut input = unsafe { std::mem::zeroed::<INPUT>() };
            input.r#type = INPUT_KEYBOARD;
            let mut flags = KEYEVENTF_SCANCODE | KEYEVENTF_KEYUP;
            if extended {
                flags |= KEYEVENTF_EXTENDEDKEY;
            }
            input.Anonymous.ki = KEYBDINPUT {
                wVk: 0,
                wScan: code,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            };
            inputs.push(input);
        }
    }

    // Presses: target - held
    for &(code, extended) in target_set.iter() {
        if !held_keys.contains(&(code, extended)) {
            let mut input = unsafe { std::mem::zeroed::<INPUT>() };
            input.r#type = INPUT_KEYBOARD;
            let mut flags = KEYEVENTF_SCANCODE;
            if extended {
                flags |= KEYEVENTF_EXTENDEDKEY;
            }
            input.Anonymous.ki = KEYBDINPUT {
                wVk: 0,
                wScan: code,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            };
            inputs.push(input);
        }
    }

    *held_keys = target_set;

    if !inputs.is_empty() {
        unsafe {
            SendInput(
                inputs.len() as u32,
                inputs.as_ptr(),
                std::mem::size_of::<INPUT>() as i32,
            );
        }
    }
}

#[cfg(target_os = "windows")]
fn release_all_windows_keys(held_keys: &mut BTreeSet<(u16, bool)>) {
    if held_keys.is_empty() {
        return;
    }
    let mut inputs: Vec<INPUT> = Vec::new();

    for &(code, extended) in held_keys.iter() {
        let mut input = unsafe { std::mem::zeroed::<INPUT>() };
        input.r#type = INPUT_KEYBOARD;
        let mut flags = KEYEVENTF_SCANCODE | KEYEVENTF_KEYUP;
        if extended {
            flags |= KEYEVENTF_EXTENDEDKEY;
        }
        input.Anonymous.ki = KEYBDINPUT {
            wVk: 0,
            wScan: code,
            dwFlags: flags,
            time: 0,
            dwExtraInfo: 0,
        };
        inputs.push(input);
    }

    held_keys.clear();

    if !inputs.is_empty() {
        unsafe {
            SendInput(
                inputs.len() as u32,
                inputs.as_ptr(),
                std::mem::size_of::<INPUT>() as i32,
            );
        }
    }
}

#[cfg(target_os = "windows")]
fn set_windows_single_key(
    scancode: u16,
    is_extended: bool,
    pressed: bool,
    held_keys: &mut BTreeSet<(u16, bool)>,
) {
    if pressed {
        held_keys.insert((scancode, is_extended));
    } else {
        held_keys.remove(&(scancode, is_extended));
    }

    let mut input = unsafe { std::mem::zeroed::<INPUT>() };
    input.r#type = INPUT_KEYBOARD;
    let mut flags = KEYEVENTF_SCANCODE;
    if !pressed {
        flags |= KEYEVENTF_KEYUP;
    }
    if is_extended {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    input.Anonymous.ki = KEYBDINPUT {
        wVk: 0,
        wScan: scancode,
        dwFlags: flags,
        time: 0,
        dwExtraInfo: 0,
    };

    unsafe {
        SendInput(1, &input, std::mem::size_of::<INPUT>() as i32);
    }
}

/// Types Unicode text using `KEYEVENTF_UNICODE`.
/// This sends UTF-16 code units directly to the focused window without requiring
/// the target keyboard layout to have mappings for the characters.
#[cfg(target_os = "windows")]
pub fn type_windows_unicode_text(text: &str) {
    for c in text.encode_utf16() {
        let mut down = unsafe { std::mem::zeroed::<INPUT>() };
        down.r#type = INPUT_KEYBOARD;
        down.Anonymous.ki = KEYBDINPUT {
            wVk: 0,
            wScan: c,
            dwFlags: KEYEVENTF_UNICODE,
            time: 0,
            dwExtraInfo: 0,
        };

        let mut up = unsafe { std::mem::zeroed::<INPUT>() };
        up.r#type = INPUT_KEYBOARD;
        up.Anonymous.ki = KEYBDINPUT {
            wVk: 0,
            wScan: c,
            dwFlags: KEYEVENTF_UNICODE | KEYEVENTF_KEYUP,
            time: 0,
            dwExtraInfo: 0,
        };

        let inputs = [down, up];
        unsafe {
            SendInput(2, inputs.as_ptr(), std::mem::size_of::<INPUT>() as i32);
        }
        // Rate limit: 5ms delay between characters (~200 chars/sec)
        thread::sleep(Duration::from_millis(5));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_scancode_mapping_letters() {
        assert_eq!(
            hid_usage_to_scancode(0x04),
            Some(WinScancode {
                code: 0x1E,
                extended: false
            })
        ); // A
        assert_eq!(
            hid_usage_to_scancode(0x1D),
            Some(WinScancode {
                code: 0x2C,
                extended: false
            })
        ); // Z
    }

    #[test]
    fn test_scancode_mapping_navigation() {
        // Arrow UP is extended scancode 0x48
        assert_eq!(
            hid_usage_to_scancode(0x52),
            Some(WinScancode {
                code: 0x48,
                extended: true
            })
        );
        // Delete is extended scancode 0x53
        assert_eq!(
            hid_usage_to_scancode(0x4C),
            Some(WinScancode {
                code: 0x53,
                extended: true
            })
        );
    }

    #[test]
    fn test_modifier_scancodes() {
        assert_eq!(
            modifier_bit_to_scancode(key_modifiers::LSHIFT),
            Some(WinScancode {
                code: 0x2A,
                extended: false
            })
        );
        assert_eq!(
            modifier_bit_to_scancode(key_modifiers::LMETA),
            Some(WinScancode {
                code: 0x5B,
                extended: true
            })
        );
    }
}
