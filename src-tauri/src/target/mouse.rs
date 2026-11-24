//! Virtual mouse implementation using Linux evdev / uinput per PROTOCOL.md v1.1.
//!
//! Emulates "Padly Virtual Mouse" with relative axes (REL_X, REL_Y, REL_WHEEL, REL_HWHEEL,
//! REL_WHEEL_HI_RES, REL_HWHEEL_HI_RES) and buttons (BTN_LEFT, BTN_RIGHT, BTN_MIDDLE,
//! BTN_SIDE, BTN_EXTRA).

use crate::protocol::codec::mouse_buttons;
use evdev::{
    uinput::VirtualDevice, AttributeSet, InputEvent, KeyCode, KeyEvent,
    RelativeAxisCode, RelativeAxisEvent, SynchronizationCode, SynchronizationEvent,
};
use std::collections::BTreeSet;
use std::fs::OpenOptions;
use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// Trait abstracting event emission for mouse tests without requiring `/dev/uinput`.
pub trait MouseEventSink: Send + 'static {
    fn emit_events(&mut self, events: &[InputEvent]) -> io::Result<()>;
}

impl MouseEventSink for VirtualDevice {
    fn emit_events(&mut self, events: &[InputEvent]) -> io::Result<()> {
        self.emit(events)
    }
}

/// Settings for mouse processing.
#[derive(Debug, Clone, Copy)]
pub struct MouseSettings {
    /// Multiplier applied to dx and dy (default 1.0).
    pub sensitivity: f32,
}

impl Default for MouseSettings {
    fn default() -> Self {
        Self { sensitivity: 1.0 }
    }
}

/// Core stateful mouse mapper that translates incoming MOUSE messages into evdev events.
pub struct MouseMapper<S: MouseEventSink> {
    sink: S,
    prev_buttons: u8,
    held_buttons: BTreeSet<u16>,
    settings: MouseSettings,
    // Fractional accumulator for sub-pixel deltas
    sub_x: f32,
    sub_y: f32,
}

impl<S: MouseEventSink> MouseMapper<S> {
    pub fn new(sink: S, settings: MouseSettings) -> Self {
        Self {
            sink,
            prev_buttons: 0,
            held_buttons: BTreeSet::new(),
            settings,
            sub_x: 0.0,
            sub_y: 0.0,
        }
    }

    pub fn set_settings(&mut self, settings: MouseSettings) {
        self.settings = settings;
    }

    pub fn settings(&self) -> MouseSettings {
        self.settings
    }

    pub fn has_held_buttons(&self) -> bool {
        !self.held_buttons.is_empty()
    }

    /// Process relative movement and snapshot of mouse buttons.
    pub fn apply_mouse(
        &mut self,
        dx: i16,
        dy: i16,
        wheel: i8,
        hwheel: i8,
        mbuttons: u8,
    ) -> io::Result<()> {
        let mut events: Vec<InputEvent> = Vec::with_capacity(16);

        // Apply sensitivity and subpixel accumulation
        let total_x = (dx as f32) * self.settings.sensitivity + self.sub_x;
        let total_y = (dy as f32) * self.settings.sensitivity + self.sub_y;

        let emit_dx = total_x.trunc() as i32;
        let emit_dy = total_y.trunc() as i32;

        self.sub_x = total_x.fract();
        self.sub_y = total_y.fract();

        if emit_dx != 0 {
            events.push(
                RelativeAxisEvent::new(RelativeAxisCode::REL_X, emit_dx).into(),
            );
        }
        if emit_dy != 0 {
            events.push(
                RelativeAxisEvent::new(RelativeAxisCode::REL_Y, emit_dy).into(),
            );
        }

        // Standard wheel and hi-res wheel (120 units per notch)
        if wheel != 0 {
            let w = wheel as i32;
            events.push(
                RelativeAxisEvent::new(RelativeAxisCode::REL_WHEEL, w).into(),
            );
            events.push(
                RelativeAxisEvent::new(RelativeAxisCode::REL_WHEEL_HI_RES, w * 120).into(),
            );
        }

        if hwheel != 0 {
            let hw = hwheel as i32;
            events.push(
                RelativeAxisEvent::new(RelativeAxisCode::REL_HWHEEL, hw).into(),
            );
            events.push(
                RelativeAxisEvent::new(RelativeAxisCode::REL_HWHEEL_HI_RES, hw * 120).into(),
            );
        }

        // Diff mbuttons snapshot
        let button_defs: [(u8, KeyCode); 5] = [
            (mouse_buttons::LEFT, KeyCode::BTN_LEFT),
            (mouse_buttons::RIGHT, KeyCode::BTN_RIGHT),
            (mouse_buttons::MIDDLE, KeyCode::BTN_MIDDLE),
            (mouse_buttons::BACK, KeyCode::BTN_SIDE),
            (mouse_buttons::FORWARD, KeyCode::BTN_EXTRA),
        ];

        let changed_bits = self.prev_buttons ^ mbuttons;
        if changed_bits != 0 {
            for &(mask, key_code) in &button_defs {
                if (changed_bits & mask) != 0 {
                    let is_pressed = (mbuttons & mask) != 0;
                    let val = if is_pressed {
                        self.held_buttons.insert(key_code.0);
                        1
                    } else {
                        self.held_buttons.remove(&key_code.0);
                        0
                    };
                    events.push(KeyEvent::new(key_code, val).into());
                }
            }
            self.prev_buttons = mbuttons;
        }

        if !events.is_empty() {
            events.push(SynchronizationEvent::new(SynchronizationCode::SYN_REPORT, 0).into());
            self.sink.emit_events(&events)?;
        }

        Ok(())
    }

    /// Releases all held mouse buttons.
    pub fn release_all(&mut self) -> io::Result<()> {
        if self.held_buttons.is_empty() && self.prev_buttons == 0 {
            return Ok(());
        }

        let mut events: Vec<InputEvent> = Vec::with_capacity(self.held_buttons.len() + 1);
        for &code in &self.held_buttons {
            events.push(KeyEvent::new(KeyCode(code), 0).into());
        }
        self.held_buttons.clear();
        self.prev_buttons = 0;
        self.sub_x = 0.0;
        self.sub_y = 0.0;

        events.push(SynchronizationEvent::new(SynchronizationCode::SYN_REPORT, 0).into());
        self.sink.emit_events(&events)
    }
}

/// Commands passed to the dedicated mouse writer task.
#[derive(Debug, Clone)]
pub enum MouseCommand {
    Apply {
        dx: i16,
        dy: i16,
        wheel: i8,
        hwheel: i8,
        mbuttons: u8,
    },
    ReleaseAll,
    SetSettings(MouseSettings),
}

/// Controller writer for the virtual mouse device.
pub struct DedicatedMouseWriter {
    cmd_tx: std::sync::mpsc::Sender<MouseCommand>,
    shutdown: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl DedicatedMouseWriter {
    pub fn new(settings: MouseSettings) -> io::Result<Self> {
        let uinput_path = Path::new("/dev/uinput");
        if !uinput_path.exists() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "/dev/uinput does not exist. Please run 'sudo ./scripts/setup-linux.sh' to configure permissions.",
            ));
        }

        // Test writability
        if OpenOptions::new().write(true).open(uinput_path).is_err() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Cannot write to /dev/uinput. Ensure your user belongs to 'input' group and run 'sudo ./scripts/setup-linux.sh', then log out and log back in.",
            ));
        }

        let mut relative_axes = AttributeSet::<RelativeAxisCode>::new();
        relative_axes.insert(RelativeAxisCode::REL_X);
        relative_axes.insert(RelativeAxisCode::REL_Y);
        relative_axes.insert(RelativeAxisCode::REL_WHEEL);
        relative_axes.insert(RelativeAxisCode::REL_HWHEEL);
        relative_axes.insert(RelativeAxisCode::REL_WHEEL_HI_RES);
        relative_axes.insert(RelativeAxisCode::REL_HWHEEL_HI_RES);

        let mut keys = AttributeSet::<KeyCode>::new();
        keys.insert(KeyCode::BTN_LEFT);
        keys.insert(KeyCode::BTN_RIGHT);
        keys.insert(KeyCode::BTN_MIDDLE);
        keys.insert(KeyCode::BTN_SIDE);
        keys.insert(KeyCode::BTN_EXTRA);

        let vdevice = VirtualDevice::builder()?
            .name("Padly Virtual Mouse")
            .with_relative_axes(&relative_axes)?
            .with_keys(&keys)?
            .build()?;

        let (cmd_tx, cmd_rx) = std::sync::mpsc::channel::<MouseCommand>();
        let shutdown = Arc::new(AtomicBool::new(false));
        let shutdown_clone = Arc::clone(&shutdown);

        let handle = thread::Builder::new()
            .name("padly-mouse-writer".into())
            .spawn(move || {
                let mut mapper = MouseMapper::new(vdevice, settings);
                let mut last_mouse_packet = Instant::now();

                while !shutdown_clone.load(Ordering::Relaxed) {
                    // Check every 10ms so we can enforce the 300ms watchdog
                    match cmd_rx.recv_timeout(Duration::from_millis(10)) {
                        Ok(cmd) => match cmd {
                            MouseCommand::Apply {
                                dx,
                                dy,
                                wheel,
                                hwheel,
                                mbuttons,
                            } => {
                                last_mouse_packet = Instant::now();
                                if let Err(e) = mapper.apply_mouse(dx, dy, wheel, hwheel, mbuttons)
                                {
                                    tracing::error!(
                                        error = %e,
                                        "Failed to emit virtual mouse events"
                                    );
                                }
                            }
                            MouseCommand::ReleaseAll => {
                                if let Err(e) = mapper.release_all() {
                                    tracing::error!(
                                        error = %e,
                                        "Failed to release all mouse buttons"
                                    );
                                }
                            }
                            MouseCommand::SetSettings(s) => {
                                mapper.set_settings(s);
                            }
                        },
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                            // Watchdog rule: release all mouse buttons if no MOUSE packet arrives for 300 ms while any is held
                            if mapper.has_held_buttons()
                                && last_mouse_packet.elapsed() >= Duration::from_millis(300)
                            {
                                tracing::warn!("Mouse watchdog triggered: releasing held buttons after 300ms inactivity");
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
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

/// Scripted test mode for `--test-mouse`.
/// Moves in a square, clicks left button, and scrolls.
pub fn run_test_mouse() -> io::Result<()> {
    println!("=== Padly Virtual Mouse Test Mode ===");
    println!("Creating virtual mouse...");

    let writer = DedicatedMouseWriter::new(MouseSettings::default())?;
    println!("Virtual mouse created successfully as 'Padly Virtual Mouse'!");
    println!("Starting test sequence in 1 second...");
    thread::sleep(Duration::from_secs(1));

    println!("1. Moving mouse in a 200x200 square...");
    let steps = 40;
    let step_dist = 5;

    // Right
    for _ in 0..steps {
        writer.send_mouse(step_dist, 0, 0, 0, 0).unwrap();
        thread::sleep(Duration::from_millis(15));
    }
    // Down
    for _ in 0..steps {
        writer.send_mouse(0, step_dist, 0, 0, 0).unwrap();
        thread::sleep(Duration::from_millis(15));
    }
    // Left
    for _ in 0..steps {
        writer.send_mouse(-step_dist, 0, 0, 0, 0).unwrap();
        thread::sleep(Duration::from_millis(15));
    }
    // Up
    for _ in 0..steps {
        writer.send_mouse(0, -step_dist, 0, 0, 0).unwrap();
        thread::sleep(Duration::from_millis(15));
    }

    thread::sleep(Duration::from_millis(300));
    println!("2. Performing left click (press and release)...");
    writer
        .send_mouse(0, 0, 0, 0, mouse_buttons::LEFT)
        .unwrap();
    thread::sleep(Duration::from_millis(100));
    writer.send_mouse(0, 0, 0, 0, 0).unwrap();

    thread::sleep(Duration::from_millis(300));
    println!("3. Performing vertical scroll (down 3 notches, then up 3 notches)...");
    for _ in 0..3 {
        writer.send_mouse(0, 0, -1, 0, 0).unwrap();
        thread::sleep(Duration::from_millis(150));
    }
    for _ in 0..3 {
        writer.send_mouse(0, 0, 1, 0, 0).unwrap();
        thread::sleep(Duration::from_millis(150));
    }

    println!("Virtual mouse test sequence complete. Releasing all buttons and exiting.");
    writer.release_all().unwrap();
    thread::sleep(Duration::from_millis(100));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use evdev::EventType;
    use std::sync::{Arc, Mutex};

    #[derive(Default, Clone)]
    struct MockSink {
        events: Arc<Mutex<Vec<InputEvent>>>,
    }

    impl MouseEventSink for MockSink {
        fn emit_events(&mut self, events: &[InputEvent]) -> io::Result<()> {
            self.events.lock().unwrap().extend_from_slice(events);
            Ok(())
        }
    }

    #[test]
    fn test_mouse_relative_motion_and_syn() {
        let sink = MockSink::default();
        let mut mapper = MouseMapper::new(sink.clone(), MouseSettings::default());

        mapper.apply_mouse(10, -5, 0, 0, 0).unwrap();

        let events = sink.events.lock().unwrap().clone();
        assert_eq!(events.len(), 3); // REL_X, REL_Y, SYN_REPORT
        assert_eq!(events[0].event_type(), EventType::RELATIVE);
        assert_eq!(events[0].code(), RelativeAxisCode::REL_X.0);
        assert_eq!(events[0].value(), 10);

        assert_eq!(events[1].event_type(), EventType::RELATIVE);
        assert_eq!(events[1].code(), RelativeAxisCode::REL_Y.0);
        assert_eq!(events[1].value(), -5);

        assert_eq!(events[2].event_type(), EventType::SYNCHRONIZATION);
    }

    #[test]
    fn test_mouse_sensitivity() {
        let sink = MockSink::default();
        let mut mapper = MouseMapper::new(
            sink.clone(),
            MouseSettings {
                sensitivity: 2.5,
            },
        );

        mapper.apply_mouse(10, 0, 0, 0, 0).unwrap();
        let events = sink.events.lock().unwrap().clone();
        assert_eq!(events[0].value(), 25);
    }

    #[test]
    fn test_mouse_buttons_diff() {
        let sink = MockSink::default();
        let mut mapper = MouseMapper::new(sink.clone(), MouseSettings::default());

        // Press Left + Right
        mapper
            .apply_mouse(0, 0, 0, 0, mouse_buttons::LEFT | mouse_buttons::RIGHT)
            .unwrap();
        assert!(mapper.has_held_buttons());

        let events1 = sink.events.lock().unwrap().clone();
        // BTN_LEFT=1, BTN_RIGHT=1, SYN
        assert_eq!(events1.len(), 3);
        assert_eq!(events1[0].code(), KeyCode::BTN_LEFT.0);
        assert_eq!(events1[0].value(), 1);
        assert_eq!(events1[1].code(), KeyCode::BTN_RIGHT.0);
        assert_eq!(events1[1].value(), 1);

        sink.events.lock().unwrap().clear();

        // Release Right, hold Left
        mapper
            .apply_mouse(0, 0, 0, 0, mouse_buttons::LEFT)
            .unwrap();
        assert!(mapper.has_held_buttons());

        let events2 = sink.events.lock().unwrap().clone();
        // BTN_RIGHT=0, SYN
        assert_eq!(events2.len(), 2);
        assert_eq!(events2[0].code(), KeyCode::BTN_RIGHT.0);
        assert_eq!(events2[0].value(), 0);

        sink.events.lock().unwrap().clear();

        // Release all
        mapper.release_all().unwrap();
        assert!(!mapper.has_held_buttons());

        let events3 = sink.events.lock().unwrap().clone();
        // BTN_LEFT=0, SYN
        assert_eq!(events3.len(), 2);
        assert_eq!(events3[0].code(), KeyCode::BTN_LEFT.0);
        assert_eq!(events3[0].value(), 0);
    }

    #[test]
    fn test_mouse_wheel_and_hires() {
        let sink = MockSink::default();
        let mut mapper = MouseMapper::new(sink.clone(), MouseSettings::default());

        mapper.apply_mouse(0, 0, 1, -1, 0).unwrap();
        let events = sink.events.lock().unwrap().clone();
        // REL_WHEEL (1), REL_WHEEL_HI_RES (120), REL_HWHEEL (-1), REL_HWHEEL_HI_RES (-120), SYN
        assert_eq!(events.len(), 5);
        assert_eq!(events[0].code(), RelativeAxisCode::REL_WHEEL.0);
        assert_eq!(events[0].value(), 1);
        assert_eq!(events[1].code(), RelativeAxisCode::REL_WHEEL_HI_RES.0);
        assert_eq!(events[1].value(), 120);

        assert_eq!(events[2].code(), RelativeAxisCode::REL_HWHEEL.0);
        assert_eq!(events[2].value(), -1);
        assert_eq!(events[3].code(), RelativeAxisCode::REL_HWHEEL_HI_RES.0);
        assert_eq!(events[3].value(), -120);
    }
}
