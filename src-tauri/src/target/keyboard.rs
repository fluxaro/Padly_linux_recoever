//! Virtual keyboard implementation using Linux evdev / uinput per PROTOCOL.md v1.1.
//!
//! Emulates "Padly Virtual Keyboard".
//! Maps USB HID usage IDs (Page 0x07) to Linux KEY_* codes, supports snapshot diffing
//! (up to 6 keys + 8 modifier bits), rate-limited text typing with US-ASCII layout mapping,
//! and fallback to wtype/xdotool for non-ASCII characters.

use crate::protocol::codec::key_modifiers;
use evdev::{
    uinput::VirtualDevice, AttributeSet, InputEvent, KeyCode, KeyEvent,
    SynchronizationCode, SynchronizationEvent,
};
use std::collections::BTreeSet;
use std::fs::OpenOptions;
use std::io;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// Trait abstracting event emission for keyboard tests without requiring `/dev/uinput`.
pub trait KeyboardEventSink: Send + 'static {
    fn emit_events(&mut self, events: &[InputEvent]) -> io::Result<()>;
}

impl KeyboardEventSink for VirtualDevice {
    fn emit_events(&mut self, events: &[InputEvent]) -> io::Result<()> {
        self.emit(events)
    }
}

/// Convert USB HID Usage ID (page 0x07) to Linux evdev KeyCode.
/// Returns None if usage is unmapped / unknown.
pub fn hid_usage_to_evdev(usage: u8) -> Option<KeyCode> {
    match usage {
        // 0x04 - 0x1D: Letters A-Z
        0x04 => Some(KeyCode::KEY_A),
        0x05 => Some(KeyCode::KEY_B),
        0x06 => Some(KeyCode::KEY_C),
        0x07 => Some(KeyCode::KEY_D),
        0x08 => Some(KeyCode::KEY_E),
        0x09 => Some(KeyCode::KEY_F),
        0x0A => Some(KeyCode::KEY_G),
        0x0B => Some(KeyCode::KEY_H),
        0x0C => Some(KeyCode::KEY_I),
        0x0D => Some(KeyCode::KEY_J),
        0x0E => Some(KeyCode::KEY_K),
        0x0F => Some(KeyCode::KEY_L),
        0x10 => Some(KeyCode::KEY_M),
        0x11 => Some(KeyCode::KEY_N),
        0x12 => Some(KeyCode::KEY_O),
        0x13 => Some(KeyCode::KEY_P),
        0x14 => Some(KeyCode::KEY_Q),
        0x15 => Some(KeyCode::KEY_R),
        0x16 => Some(KeyCode::KEY_S),
        0x17 => Some(KeyCode::KEY_T),
        0x18 => Some(KeyCode::KEY_U),
        0x19 => Some(KeyCode::KEY_V),
        0x1A => Some(KeyCode::KEY_W),
        0x1B => Some(KeyCode::KEY_X),
        0x1C => Some(KeyCode::KEY_Y),
        0x1D => Some(KeyCode::KEY_Z),

        // 0x1E - 0x27: Digits 1-9, 0
        0x1E => Some(KeyCode::KEY_1),
        0x1F => Some(KeyCode::KEY_2),
        0x20 => Some(KeyCode::KEY_3),
        0x21 => Some(KeyCode::KEY_4),
        0x22 => Some(KeyCode::KEY_5),
        0x23 => Some(KeyCode::KEY_6),
        0x24 => Some(KeyCode::KEY_7),
        0x25 => Some(KeyCode::KEY_8),
        0x26 => Some(KeyCode::KEY_9),
        0x27 => Some(KeyCode::KEY_0),

        // 0x28 - 0x38: Common controls & punctuation
        0x28 => Some(KeyCode::KEY_ENTER),
        0x29 => Some(KeyCode::KEY_ESC),
        0x2A => Some(KeyCode::KEY_BACKSPACE),
        0x2B => Some(KeyCode::KEY_TAB),
        0x2C => Some(KeyCode::KEY_SPACE),
        0x2D => Some(KeyCode::KEY_MINUS),
        0x2E => Some(KeyCode::KEY_EQUAL),
        0x2F => Some(KeyCode::KEY_LEFTBRACE),
        0x30 => Some(KeyCode::KEY_RIGHTBRACE),
        0x31 => Some(KeyCode::KEY_BACKSLASH),
        0x33 => Some(KeyCode::KEY_SEMICOLON),
        0x34 => Some(KeyCode::KEY_APOSTROPHE),
        0x35 => Some(KeyCode::KEY_GRAVE),
        0x36 => Some(KeyCode::KEY_COMMA),
        0x37 => Some(KeyCode::KEY_DOT),
        0x38 => Some(KeyCode::KEY_SLASH),
        0x39 => Some(KeyCode::KEY_CAPSLOCK),

        // 0x3A - 0x45: Function keys F1-F12
        0x3A => Some(KeyCode::KEY_F1),
        0x3B => Some(KeyCode::KEY_F2),
        0x3C => Some(KeyCode::KEY_F3),
        0x3D => Some(KeyCode::KEY_F4),
        0x3E => Some(KeyCode::KEY_F5),
        0x3F => Some(KeyCode::KEY_F6),
        0x40 => Some(KeyCode::KEY_F7),
        0x41 => Some(KeyCode::KEY_F8),
        0x42 => Some(KeyCode::KEY_F9),
        0x43 => Some(KeyCode::KEY_F10),
        0x44 => Some(KeyCode::KEY_F11),
        0x45 => Some(KeyCode::KEY_F12),

        // 0x46 - 0x52: Navigation & System
        0x46 => Some(KeyCode::KEY_SYSRQ), // PrintScreen
        0x47 => Some(KeyCode::KEY_SCROLLLOCK),
        0x48 => Some(KeyCode::KEY_PAUSE),
        0x49 => Some(KeyCode::KEY_INSERT),
        0x4A => Some(KeyCode::KEY_HOME),
        0x4B => Some(KeyCode::KEY_PAGEUP),
        0x4C => Some(KeyCode::KEY_DELETE),
        0x4D => Some(KeyCode::KEY_END),
        0x4E => Some(KeyCode::KEY_PAGEDOWN),
        0x4F => Some(KeyCode::KEY_RIGHT),
        0x50 => Some(KeyCode::KEY_LEFT),
        0x51 => Some(KeyCode::KEY_DOWN),
        0x52 => Some(KeyCode::KEY_UP),

        // 0x53 - 0x63: Keypad
        0x53 => Some(KeyCode::KEY_NUMLOCK),
        0x54 => Some(KeyCode::KEY_KPSLASH),
        0x55 => Some(KeyCode::KEY_KPASTERISK),
        0x56 => Some(KeyCode::KEY_KPMINUS),
        0x57 => Some(KeyCode::KEY_KPPLUS),
        0x58 => Some(KeyCode::KEY_KPENTER),
        0x59 => Some(KeyCode::KEY_KP1),
        0x5A => Some(KeyCode::KEY_KP2),
        0x5B => Some(KeyCode::KEY_KP3),
        0x5C => Some(KeyCode::KEY_KP4),
        0x5D => Some(KeyCode::KEY_KP5),
        0x5E => Some(KeyCode::KEY_KP6),
        0x5F => Some(KeyCode::KEY_KP7),
        0x60 => Some(KeyCode::KEY_KP8),
        0x61 => Some(KeyCode::KEY_KP9),
        0x62 => Some(KeyCode::KEY_KP0),
        0x63 => Some(KeyCode::KEY_KPDOT),

        // 0x68 - 0x73: Function keys F13-F24
        0x68 => Some(KeyCode::KEY_F13),
        0x69 => Some(KeyCode::KEY_F14),
        0x6A => Some(KeyCode::KEY_F15),
        0x6B => Some(KeyCode::KEY_F16),
        0x6C => Some(KeyCode::KEY_F17),
        0x6D => Some(KeyCode::KEY_F18),
        0x6E => Some(KeyCode::KEY_F19),
        0x6F => Some(KeyCode::KEY_F20),
        0x70 => Some(KeyCode::KEY_F21),
        0x71 => Some(KeyCode::KEY_F22),
        0x72 => Some(KeyCode::KEY_F23),
        0x73 => Some(KeyCode::KEY_F24),

        // 0xE0 - 0xE7: Standard HID modifier usage IDs
        0xE0 => Some(KeyCode::KEY_LEFTCTRL),
        0xE1 => Some(KeyCode::KEY_LEFTSHIFT),
        0xE2 => Some(KeyCode::KEY_LEFTALT),
        0xE3 => Some(KeyCode::KEY_LEFTMETA),
        0xE4 => Some(KeyCode::KEY_RIGHTCTRL),
        0xE5 => Some(KeyCode::KEY_RIGHTSHIFT),
        0xE6 => Some(KeyCode::KEY_RIGHTALT),
        0xE7 => Some(KeyCode::KEY_RIGHTMETA),

        _ => None,
    }
}

/// Modifier bit flag to KeyCode mapping.
pub fn modifier_bit_to_keycode(bit: u8) -> Option<KeyCode> {
    match bit {
        key_modifiers::LCTRL => Some(KeyCode::KEY_LEFTCTRL),
        key_modifiers::LSHIFT => Some(KeyCode::KEY_LEFTSHIFT),
        key_modifiers::LALT => Some(KeyCode::KEY_LEFTALT),
        key_modifiers::LMETA => Some(KeyCode::KEY_LEFTMETA),
        key_modifiers::RCTRL => Some(KeyCode::KEY_RIGHTCTRL),
        key_modifiers::RSHIFT => Some(KeyCode::KEY_RIGHTSHIFT),
        key_modifiers::RALT => Some(KeyCode::KEY_RIGHTALT),
        key_modifiers::RMETA => Some(KeyCode::KEY_RIGHTMETA),
        _ => None,
    }
}

/// Returns the (KeyCode, with_shift) required to type an ASCII character under standard US layout.
/// NOTE: The resulting character depends on the active PC keyboard layout.
pub fn ascii_to_key_combo(c: char) -> Option<(KeyCode, bool)> {
    match c {
        'a'..='z' => {
            let offset = (c as u8) - b'a';
            hid_usage_to_evdev(0x04 + offset).map(|k| (k, false))
        }
        'A'..='Z' => {
            let offset = (c as u8) - b'A';
            hid_usage_to_evdev(0x04 + offset).map(|k| (k, true))
        }
        '1' => Some((KeyCode::KEY_1, false)),
        '2' => Some((KeyCode::KEY_2, false)),
        '3' => Some((KeyCode::KEY_3, false)),
        '4' => Some((KeyCode::KEY_4, false)),
        '5' => Some((KeyCode::KEY_5, false)),
        '6' => Some((KeyCode::KEY_6, false)),
        '7' => Some((KeyCode::KEY_7, false)),
        '8' => Some((KeyCode::KEY_8, false)),
        '9' => Some((KeyCode::KEY_9, false)),
        '0' => Some((KeyCode::KEY_0, false)),

        '!' => Some((KeyCode::KEY_1, true)),
        '@' => Some((KeyCode::KEY_2, true)),
        '#' => Some((KeyCode::KEY_3, true)),
        '$' => Some((KeyCode::KEY_4, true)),
        '%' => Some((KeyCode::KEY_5, true)),
        '^' => Some((KeyCode::KEY_6, true)),
        '&' => Some((KeyCode::KEY_7, true)),
        '*' => Some((KeyCode::KEY_8, true)),
        '(' => Some((KeyCode::KEY_9, true)),
        ')' => Some((KeyCode::KEY_0, true)),

        '\n' | '\r' => Some((KeyCode::KEY_ENTER, false)),
        '\t' => Some((KeyCode::KEY_TAB, false)),
        ' ' => Some((KeyCode::KEY_SPACE, false)),
        '-' => Some((KeyCode::KEY_MINUS, false)),
        '_' => Some((KeyCode::KEY_MINUS, true)),
        '=' => Some((KeyCode::KEY_EQUAL, false)),
        '+' => Some((KeyCode::KEY_EQUAL, true)),
        '[' => Some((KeyCode::KEY_LEFTBRACE, false)),
        '{' => Some((KeyCode::KEY_LEFTBRACE, true)),
        ']' => Some((KeyCode::KEY_RIGHTBRACE, false)),
        '}' => Some((KeyCode::KEY_RIGHTBRACE, true)),
        '\\' => Some((KeyCode::KEY_BACKSLASH, false)),
        '|' => Some((KeyCode::KEY_BACKSLASH, true)),
        ';' => Some((KeyCode::KEY_SEMICOLON, false)),
        ':' => Some((KeyCode::KEY_SEMICOLON, true)),
        '\'' => Some((KeyCode::KEY_APOSTROPHE, false)),
        '"' => Some((KeyCode::KEY_APOSTROPHE, true)),
        '`' => Some((KeyCode::KEY_GRAVE, false)),
        '~' => Some((KeyCode::KEY_GRAVE, true)),
        ',' => Some((KeyCode::KEY_COMMA, false)),
        '<' => Some((KeyCode::KEY_COMMA, true)),
        '.' => Some((KeyCode::KEY_DOT, false)),
        '>' => Some((KeyCode::KEY_DOT, true)),
        '/' => Some((KeyCode::KEY_SLASH, false)),
        '?' => Some((KeyCode::KEY_SLASH, true)),

        _ => None,
    }
}

/// Fallback text injector for non-ASCII or layout-independent characters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FallbackInjector {
    Wtype,
    Xdotool,
    None,
}

impl FallbackInjector {
    pub fn detect() -> Self {
        // Check session type or tools available
        let session_type = std::env::var("XDG_SESSION_TYPE").unwrap_or_default();
        if session_type == "wayland" {
            if which_tool("wtype") {
                return Self::Wtype;
            }
            if which_tool("xdotool") {
                return Self::Xdotool;
            }
        } else {
            if which_tool("xdotool") {
                return Self::Xdotool;
            }
            if which_tool("wtype") {
                return Self::Wtype;
            }
        }
        Self::None
    }

    pub fn type_text(&self, text: &str) -> bool {
        match self {
            Self::Wtype => {
                tracing::info!(tool = "wtype", text = text, "Injecting text using wtype fallback");
                Command::new("wtype")
                    .arg(text)
                    .status()
                    .map(|s| s.success())
                    .unwrap_or(false)
            }
            Self::Xdotool => {
                tracing::info!(tool = "xdotool", text = text, "Injecting text using xdotool fallback");
                Command::new("xdotool")
                    .args(["type", "--delay", "5", "--", text])
                    .status()
                    .map(|s| s.success())
                    .unwrap_or(false)
            }
            Self::None => {
                tracing::warn!(
                    text = text,
                    "No fallback injector available (neither wtype nor xdotool found). Non-ASCII characters skipped."
                );
                false
            }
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

/// Core stateful keyboard mapper.
pub struct KeyboardMapper<S: KeyboardEventSink> {
    sink: S,
    held_keys: BTreeSet<u16>,
    fallback_injector: FallbackInjector,
}

impl<S: KeyboardEventSink> KeyboardMapper<S> {
    pub fn new(sink: S) -> Self {
        Self {
            sink,
            held_keys: BTreeSet::new(),
            fallback_injector: FallbackInjector::detect(),
        }
    }

    pub fn has_held_keys(&self) -> bool {
        !self.held_keys.is_empty()
    }

    /// Process a KEYS snapshot: up to 6 keys plus modifier bits.
    pub fn apply_keys(&mut self, modifiers: u8, keys: &[u8]) -> io::Result<()> {
        let mut target_set = BTreeSet::new();

        // 1. Process 8 modifier bits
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
        for mask in MOD_MASKS {
            if (modifiers & mask) != 0
                && let Some(code) = modifier_bit_to_keycode(mask) {
                    target_set.insert(code.0);
                }
        }

        // 2. Process up to 6 keys (ignore keys beyond index 5 per spec)
        let key_count = keys.len().min(6);
        for &usage in &keys[..key_count] {
            if usage == 0 {
                continue;
            }
            if let Some(code) = hid_usage_to_evdev(usage) {
                target_set.insert(code.0);
            }
        }

        // 3. Diff against held_keys
        let mut events = Vec::with_capacity(16);

        // Keys to release
        for &code in &self.held_keys {
            if !target_set.contains(&code) {
                events.push(KeyEvent::new(KeyCode(code), 0).into());
            }
        }

        // Keys to press
        for &code in &target_set {
            if !self.held_keys.contains(&code) {
                events.push(KeyEvent::new(KeyCode(code), 1).into());
            }
        }

        self.held_keys = target_set;

        if !events.is_empty() {
            events.push(SynchronizationEvent::new(SynchronizationCode::SYN_REPORT, 0).into());
            self.sink.emit_events(&events)?;
        }

        Ok(())
    }

    /// Releases all currently held keys and modifiers.
    pub fn release_all(&mut self) -> io::Result<()> {
        if self.held_keys.is_empty() {
            return Ok(());
        }

        let mut events = Vec::with_capacity(self.held_keys.len() + 1);
        for &code in &self.held_keys {
            events.push(KeyEvent::new(KeyCode(code), 0).into());
        }
        self.held_keys.clear();

        events.push(SynchronizationEvent::new(SynchronizationCode::SYN_REPORT, 0).into());
        self.sink.emit_events(&events)
    }

    /// Types characters rate-limited to ~200 cps (approx 5ms per char).
    /// US-ASCII is typed via virtual keyboard; non-ASCII uses the fallback injector.
    pub fn type_text(&mut self, text: &str) -> io::Result<()> {
        let mut fallback_buffer = String::new();

        for c in text.chars() {
            if let Some((code, with_shift)) = ascii_to_key_combo(c) {
                // If there were non-ASCII characters buffered, flush them through fallback injector first
                if !fallback_buffer.is_empty() {
                    self.fallback_injector.type_text(&fallback_buffer);
                    fallback_buffer.clear();
                }

                self.type_single_key(code, with_shift)?;
                // Rate limit: 5ms delay between characters (~200 chars/sec)
                thread::sleep(Duration::from_millis(5));
            } else {
                // Buffer non-ASCII / special unicode character
                fallback_buffer.push(c);
            }
        }

        if !fallback_buffer.is_empty() {
            self.fallback_injector.type_text(&fallback_buffer);
        }

        Ok(())
    }

    /// Types a single key with optional shift.
    fn type_single_key(&mut self, code: KeyCode, with_shift: bool) -> io::Result<()> {
        let mut events = Vec::with_capacity(6);

        if with_shift {
            events.push(KeyEvent::new(KeyCode::KEY_LEFTSHIFT, 1).into());
        }
        events.push(KeyEvent::new(code, 1).into());
        events.push(SynchronizationEvent::new(SynchronizationCode::SYN_REPORT, 0).into());
        self.sink.emit_events(&events)?;

        events.clear();
        events.push(KeyEvent::new(code, 0).into());
        if with_shift {
            events.push(KeyEvent::new(KeyCode::KEY_LEFTSHIFT, 0).into());
        }
        events.push(SynchronizationEvent::new(SynchronizationCode::SYN_REPORT, 0).into());
        self.sink.emit_events(&events)
    }

    /// Press or release a single key (e.g. for Push-To-Talk or media keys).
    pub fn set_key_state(&mut self, code: KeyCode, pressed: bool) -> io::Result<()> {
        let val = if pressed {
            self.held_keys.insert(code.0);
            1
        } else {
            self.held_keys.remove(&code.0);
            0
        };

        let events = [
            KeyEvent::new(code, val).into(),
            SynchronizationEvent::new(SynchronizationCode::SYN_REPORT, 0).into(),
        ];
        self.sink.emit_events(&events)
    }
}

/// Commands sent to dedicated keyboard writer.
#[derive(Debug, Clone)]
pub enum KeyboardCommand {
    ApplyKeys {
        modifiers: u8,
        keys: [u8; 6],
    },
    TypeText(String),
    SetKey {
        code: KeyCode,
        pressed: bool,
    },
    ReleaseAll,
}

/// Controller writer for the virtual keyboard device.
pub struct DedicatedKeyboardWriter {
    cmd_tx: std::sync::mpsc::Sender<KeyboardCommand>,
    shutdown: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl DedicatedKeyboardWriter {
    pub fn new() -> io::Result<Self> {
        let uinput_path = Path::new("/dev/uinput");
        if !uinput_path.exists() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "/dev/uinput does not exist. Please run 'sudo ./scripts/setup-linux.sh' to configure permissions.",
            ));
        }

        if OpenOptions::new().write(true).open(uinput_path).is_err() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Cannot write to /dev/uinput. Ensure your user belongs to 'input' group and run 'sudo ./scripts/setup-linux.sh', then log out and log back in.",
            ));
        }

        // Register all standard keyboard keys
        let mut keys = AttributeSet::<KeyCode>::new();

        // Letters A-Z
        for usage in 0x04..=0x1D {
            if let Some(k) = hid_usage_to_evdev(usage) {
                keys.insert(k);
            }
        }
        // Digits 0-9
        for usage in 0x1E..=0x27 {
            if let Some(k) = hid_usage_to_evdev(usage) {
                keys.insert(k);
            }
        }
        // Controls & punctuation
        for usage in 0x28..=0x39 {
            if let Some(k) = hid_usage_to_evdev(usage) {
                keys.insert(k);
            }
        }
        // F1-F12
        for usage in 0x3A..=0x45 {
            if let Some(k) = hid_usage_to_evdev(usage) {
                keys.insert(k);
            }
        }
        // Nav & System
        for usage in 0x46..=0x52 {
            if let Some(k) = hid_usage_to_evdev(usage) {
                keys.insert(k);
            }
        }
        // Keypad
        for usage in 0x53..=0x63 {
            if let Some(k) = hid_usage_to_evdev(usage) {
                keys.insert(k);
            }
        }
        // F13-F24
        for usage in 0x68..=0x73 {
            if let Some(k) = hid_usage_to_evdev(usage) {
                keys.insert(k);
            }
        }
        // Modifiers
        for usage in 0xE0..=0xE7 {
            if let Some(k) = hid_usage_to_evdev(usage) {
                keys.insert(k);
            }
        }
        // Media keys for system actions
        keys.insert(KeyCode::KEY_PLAYPAUSE);
        keys.insert(KeyCode::KEY_NEXTSONG);
        keys.insert(KeyCode::KEY_PREVIOUSSONG);
        keys.insert(KeyCode::KEY_MUTE);
        keys.insert(KeyCode::KEY_VOLUMEUP);
        keys.insert(KeyCode::KEY_VOLUMEDOWN);

        let vdevice = VirtualDevice::builder()?
            .name("Padly Virtual Keyboard")
            .with_keys(&keys)?
            .build()?;

        let (cmd_tx, cmd_rx) = std::sync::mpsc::channel::<KeyboardCommand>();
        let shutdown = Arc::new(AtomicBool::new(false));
        let shutdown_clone = Arc::clone(&shutdown);

        let handle = thread::Builder::new()
            .name("padly-keyboard-writer".into())
            .spawn(move || {
                let mut mapper = KeyboardMapper::new(vdevice);
                let mut last_keys_packet = Instant::now();

                while !shutdown_clone.load(Ordering::Relaxed) {
                    match cmd_rx.recv_timeout(Duration::from_millis(10)) {
                        Ok(cmd) => match cmd {
                            KeyboardCommand::ApplyKeys { modifiers, keys } => {
                                last_keys_packet = Instant::now();
                                if let Err(e) = mapper.apply_keys(modifiers, &keys) {
                                    tracing::error!(
                                        error = %e,
                                        "Failed to emit virtual keyboard events"
                                    );
                                }
                            }
                            KeyboardCommand::TypeText(text) => {
                                if let Err(e) = mapper.type_text(&text) {
                                    tracing::error!(
                                        error = %e,
                                        "Failed to type text"
                                    );
                                }
                            }
                            KeyboardCommand::SetKey { code, pressed } => {
                                if let Err(e) = mapper.set_key_state(code, pressed) {
                                    tracing::error!(
                                        error = %e,
                                        "Failed to set key state"
                                    );
                                }
                            }
                            KeyboardCommand::ReleaseAll => {
                                if let Err(e) = mapper.release_all() {
                                    tracing::error!(
                                        error = %e,
                                        "Failed to release all keyboard keys"
                                    );
                                }
                            }
                        },
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                            // Watchdog rule: release all keys if no KEYS packet arrives for 300 ms while any is held
                            if mapper.has_held_keys()
                                && last_keys_packet.elapsed() >= Duration::from_millis(300)
                            {
                                tracing::warn!("Keyboard watchdog triggered: releasing held keys after 300ms inactivity");
                                let _ = mapper.release_all();
                            }
                        }
                        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                            break;
                        }
                    }
                }

                let _ = mapper.release_all();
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
        self.cmd_tx
            .send(KeyboardCommand::ApplyKeys { modifiers, keys })
    }

    pub fn type_text(&self, text: String) -> Result<(), std::sync::mpsc::SendError<KeyboardCommand>> {
        self.cmd_tx.send(KeyboardCommand::TypeText(text))
    }

    pub fn set_key(
        &self,
        code: KeyCode,
        pressed: bool,
    ) -> Result<(), std::sync::mpsc::SendError<KeyboardCommand>> {
        self.cmd_tx.send(KeyboardCommand::SetKey { code, pressed })
    }

    pub fn release_all(&self) -> Result<(), std::sync::mpsc::SendError<KeyboardCommand>> {
        self.cmd_tx.send(KeyboardCommand::ReleaseAll)
    }
}

impl Drop for DedicatedKeyboardWriter {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Relaxed);
        let _ = self.cmd_tx.send(KeyboardCommand::ReleaseAll);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

/// Scripted test mode for `--test-keys`.
/// Counts down 3 seconds, then types "padly" into the focused window.
pub fn run_test_keys() -> io::Result<()> {
    println!("=== Padly Virtual Keyboard Test Mode ===");
    println!("Creating virtual keyboard...");

    let writer = DedicatedKeyboardWriter::new()?;
    println!("Virtual keyboard created successfully as 'Padly Virtual Keyboard'!");
    println!("Focus the target window/text input now. Typing will start in 3 seconds:");

    for i in (1..=3).rev() {
        println!("  {}...", i);
        thread::sleep(Duration::from_secs(1));
    }

    println!("Typing 'padly'...");
    writer.type_text("padly\n".to_string()).unwrap();

    // Give writer time to finish typing
    thread::sleep(Duration::from_millis(500));
    println!("Test complete. Exiting.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[derive(Default, Clone)]
    struct MockSink {
        events: Arc<Mutex<Vec<InputEvent>>>,
    }

    impl KeyboardEventSink for MockSink {
        fn emit_events(&mut self, events: &[InputEvent]) -> io::Result<()> {
            self.events.lock().unwrap().extend_from_slice(events);
            Ok(())
        }
    }

    #[test]
    fn test_hid_usage_table_coverage() {
        // Letters
        assert_eq!(hid_usage_to_evdev(0x04), Some(KeyCode::KEY_A));
        assert_eq!(hid_usage_to_evdev(0x1D), Some(KeyCode::KEY_Z));

        // Digits
        assert_eq!(hid_usage_to_evdev(0x1E), Some(KeyCode::KEY_1));
        assert_eq!(hid_usage_to_evdev(0x27), Some(KeyCode::KEY_0));

        // Controls
        assert_eq!(hid_usage_to_evdev(0x28), Some(KeyCode::KEY_ENTER));
        assert_eq!(hid_usage_to_evdev(0x29), Some(KeyCode::KEY_ESC));
        assert_eq!(hid_usage_to_evdev(0x2A), Some(KeyCode::KEY_BACKSPACE));
        assert_eq!(hid_usage_to_evdev(0x2B), Some(KeyCode::KEY_TAB));
        assert_eq!(hid_usage_to_evdev(0x2C), Some(KeyCode::KEY_SPACE));

        // Function keys F1-F24
        assert_eq!(hid_usage_to_evdev(0x3A), Some(KeyCode::KEY_F1));
        assert_eq!(hid_usage_to_evdev(0x45), Some(KeyCode::KEY_F12));
        assert_eq!(hid_usage_to_evdev(0x68), Some(KeyCode::KEY_F13));
        assert_eq!(hid_usage_to_evdev(0x73), Some(KeyCode::KEY_F24));

        // Navigation
        assert_eq!(hid_usage_to_evdev(0x4A), Some(KeyCode::KEY_HOME));
        assert_eq!(hid_usage_to_evdev(0x4D), Some(KeyCode::KEY_END));
        assert_eq!(hid_usage_to_evdev(0x4B), Some(KeyCode::KEY_PAGEUP));
        assert_eq!(hid_usage_to_evdev(0x4E), Some(KeyCode::KEY_PAGEDOWN));
        assert_eq!(hid_usage_to_evdev(0x49), Some(KeyCode::KEY_INSERT));
        assert_eq!(hid_usage_to_evdev(0x4C), Some(KeyCode::KEY_DELETE));
        assert_eq!(hid_usage_to_evdev(0x52), Some(KeyCode::KEY_UP));
        assert_eq!(hid_usage_to_evdev(0x51), Some(KeyCode::KEY_DOWN));
        assert_eq!(hid_usage_to_evdev(0x50), Some(KeyCode::KEY_LEFT));
        assert_eq!(hid_usage_to_evdev(0x4F), Some(KeyCode::KEY_RIGHT));

        // Keypad
        assert_eq!(hid_usage_to_evdev(0x58), Some(KeyCode::KEY_KPENTER));
        assert_eq!(hid_usage_to_evdev(0x57), Some(KeyCode::KEY_KPPLUS));

        // Modifiers
        assert_eq!(hid_usage_to_evdev(0xE0), Some(KeyCode::KEY_LEFTCTRL));
        assert_eq!(hid_usage_to_evdev(0xE7), Some(KeyCode::KEY_RIGHTMETA));

        // Unknown
        assert_eq!(hid_usage_to_evdev(0x00), None);
        assert_eq!(hid_usage_to_evdev(0xFF), None);
    }

    #[test]
    fn test_modifier_bits() {
        assert_eq!(
            modifier_bit_to_keycode(key_modifiers::LCTRL),
            Some(KeyCode::KEY_LEFTCTRL)
        );
        assert_eq!(
            modifier_bit_to_keycode(key_modifiers::RSHIFT),
            Some(KeyCode::KEY_RIGHTSHIFT)
        );
        assert_eq!(
            modifier_bit_to_keycode(key_modifiers::LMETA),
            Some(KeyCode::KEY_LEFTMETA)
        );
    }

    #[test]
    fn test_snapshot_diffing_and_6_key_limit() {
        let sink = MockSink::default();
        let mut mapper = KeyboardMapper::new(sink.clone());

        // Snapshot 1: LSHIFT + KEY_A (0x04) + KEY_B (0x05)
        let keys1 = [0x04, 0x05, 0x00, 0x00, 0x00, 0x00];
        mapper.apply_keys(key_modifiers::LSHIFT, &keys1).unwrap();
        assert!(mapper.has_held_keys());

        {
            let evs = sink.events.lock().unwrap();
            // Expected: KEY_LEFTSHIFT(1), KEY_A(1), KEY_B(1), SYN
            assert_eq!(evs.len(), 4);
            let codes: Vec<u16> = evs[..3].iter().map(|e| e.code()).collect();
            assert!(codes.contains(&KeyCode::KEY_LEFTSHIFT.0));
            assert!(codes.contains(&KeyCode::KEY_A.0));
            assert!(codes.contains(&KeyCode::KEY_B.0));
        }

        sink.events.lock().unwrap().clear();

        // Snapshot 2: Release KEY_A, keep KEY_B and LSHIFT, add KEY_C (0x06)
        let keys2 = [0x05, 0x06, 0x00, 0x00, 0x00, 0x00];
        mapper.apply_keys(key_modifiers::LSHIFT, &keys2).unwrap();

        {
            let evs = sink.events.lock().unwrap();
            // Expected: KEY_A(0), KEY_C(1), SYN
            assert_eq!(evs.len(), 3);
            let mut released = None;
            let mut pressed = None;
            for e in &evs[..2] {
                if e.value() == 0 {
                    released = Some(e.code());
                } else if e.value() == 1 {
                    pressed = Some(e.code());
                }
            }
            assert_eq!(released, Some(KeyCode::KEY_A.0));
            assert_eq!(pressed, Some(KeyCode::KEY_C.0));
        }

        sink.events.lock().unwrap().clear();

        // Snapshot 3: Test 6-key limit (provide 8 keys, verify only first 6 are processed)
        let keys_overflow = [0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0A, 0x0B];
        // 0x04=A, 0x05=B, 0x06=C, 0x07=D, 0x08=E, 0x09=F, 0x0A=G (should be ignored), 0x0B=H (ignored)
        mapper.apply_keys(0, &keys_overflow).unwrap();

        // Currently held keys set should have exactly 6 items: A, B, C, D, E, F
        assert_eq!(mapper.held_keys.len(), 6);
        assert!(mapper.held_keys.contains(&KeyCode::KEY_A.0));
        assert!(mapper.held_keys.contains(&KeyCode::KEY_F.0));
        assert!(!mapper.held_keys.contains(&KeyCode::KEY_G.0));
        assert!(!mapper.held_keys.contains(&KeyCode::KEY_H.0));

        // Release all
        sink.events.lock().unwrap().clear();
        mapper.release_all().unwrap();
        assert!(!mapper.has_held_keys());
        let evs = sink.events.lock().unwrap();
        assert_eq!(evs.len(), 7); // 6 keys released + SYN
        for e in &evs[..6] {
            assert_eq!(e.value(), 0);
        }
    }

    #[test]
    fn test_ascii_to_key_combo() {
        assert_eq!(ascii_to_key_combo('a'), Some((KeyCode::KEY_A, false)));
        assert_eq!(ascii_to_key_combo('A'), Some((KeyCode::KEY_A, true)));
        assert_eq!(ascii_to_key_combo('1'), Some((KeyCode::KEY_1, false)));
        assert_eq!(ascii_to_key_combo('!'), Some((KeyCode::KEY_1, true)));
        assert_eq!(ascii_to_key_combo('\n'), Some((KeyCode::KEY_ENTER, false)));
        assert_eq!(ascii_to_key_combo(' '), Some((KeyCode::KEY_SPACE, false)));
        // Non-ASCII
        assert_eq!(ascii_to_key_combo('é'), None);
        assert_eq!(ascii_to_key_combo('€'), None);
    }
}
