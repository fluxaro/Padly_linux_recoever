//! Virtual Xbox 360 controller target implementation using Linux evdev / uinput.
//!
//! Emulates a "Microsoft X-Box 360 pad" (vendor 0x045e, product 0x028e, version 0x0110).

use super::{ControllerState, ControllerTarget, Rumble};
use crate::protocol::codec::buttons;
use evdev::{
    uinput::VirtualDevice, AbsInfo, AbsoluteAxisCode, AbsoluteAxisEvent, AttributeSet, BusType,
    EventSummary, FFEffectCode, FFEffectData, FFEffectKind, FFStatusCode, InputEvent, InputId,
    KeyCode, KeyEvent, SynchronizationCode, SynchronizationEvent, UInputCode, UinputAbsSetup,
};
use std::collections::{BTreeSet, HashMap};
use std::fs::OpenOptions;
use std::io;
use std::os::fd::AsRawFd;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{sleep, spawn, JoinHandle};
use std::time::Duration;

pub const XBOX_VENDOR_ID: u16 = 0x045e;
pub const XBOX_PRODUCT_ID: u16 = 0x028e;
pub const XBOX_VERSION_ID: u16 = 0x0110;
pub const XBOX_DEVICE_NAME: &str = "Microsoft X-Box 360 pad";

/// Abstraction for event emission to allow unit testing with mock sinks.
pub trait EventSink {
    fn emit(&mut self, events: &[InputEvent]) -> io::Result<()>;
}

impl EventSink for VirtualDevice {
    fn emit(&mut self, events: &[InputEvent]) -> io::Result<()> {
        VirtualDevice::emit(self, events)
    }
}

/// Helper to verify write permissions on `/dev/uinput`.
pub fn check_uinput_access() -> io::Result<()> {
    let path = Path::new("/dev/uinput");
    if !path.exists() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "Device /dev/uinput not found.\nPlease run 'sudo ./scripts/setup-linux.sh' to load kernel modules and configure udev rules.",
        ));
    }

    match OpenOptions::new().read(true).write(true).open(path) {
        Ok(_) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Permission denied accessing /dev/uinput.\nPlease run 'sudo ./scripts/setup-linux.sh' and then log out and back in (or run 'newgrp input' in active terminal).",
        )),
        Err(e) => Err(io::Error::new(
            e.kind(),
            format!("Error accessing /dev/uinput: {e}. Please run 'sudo ./scripts/setup-linux.sh'."),
        )),
    }
}

/// State-to-event mapper and change-tracking engine.
pub struct Xbox360Mapper<S: EventSink> {
    sink: S,
    last_state: ControllerState,
    last_hat_x: i32,
    last_hat_y: i32,
}

impl<S: EventSink> Xbox360Mapper<S> {
    pub fn new(sink: S) -> Self {
        Self {
            sink,
            last_state: ControllerState::default(),
            last_hat_x: 0,
            last_hat_y: 0,
        }
    }

    pub fn sink_mut(&mut self) -> &mut S {
        &mut self.sink
    }

    /// Computes d-pad hat values with cancel behavior (opposing directions cancel to 0).
    /// - Hat X: LEFT is -1, RIGHT is 1. Both or neither -> 0.
    /// - Hat Y: UP is -1 (evdev negative up), DOWN is 1. Both or neither -> 0.
    pub fn compute_hat(buttons_mask: u32) -> (i32, i32) {
        let up = (buttons_mask & buttons::UP) != 0;
        let down = (buttons_mask & buttons::DOWN) != 0;
        let left = (buttons_mask & buttons::LEFT) != 0;
        let right = (buttons_mask & buttons::RIGHT) != 0;

        let hat_x = (if right { 1 } else { 0 }) - (if left { 1 } else { 0 });
        let hat_y = (if down { 1 } else { 0 }) - (if up { 1 } else { 0 });

        (hat_x, hat_y)
    }

    /// Applies new state, emitting only changed buttons and axes batched with SYN_REPORT.
    pub fn apply(&mut self, state: &ControllerState) -> io::Result<()> {
        let mut events: Vec<InputEvent> = Vec::with_capacity(16);

        // 1. Button mapping:
        // A=BTN_SOUTH, B=BTN_EAST, X=BTN_WEST, Y=BTN_NORTH,
        // LB=BTN_TL, RB=BTN_TR, BACK=BTN_SELECT, START=BTN_START,
        // HOME=BTN_MODE, L3=BTN_THUMBL, R3=BTN_THUMBR. SHARE ignored.
        const BUTTON_MAP: &[(u32, KeyCode)] = &[
            (buttons::A, KeyCode::BTN_SOUTH),
            (buttons::B, KeyCode::BTN_EAST),
            (buttons::X, KeyCode::BTN_WEST),
            (buttons::Y, KeyCode::BTN_NORTH),
            (buttons::LB, KeyCode::BTN_TL),
            (buttons::RB, KeyCode::BTN_TR),
            (buttons::BACK, KeyCode::BTN_SELECT),
            (buttons::START, KeyCode::BTN_START),
            (buttons::HOME, KeyCode::BTN_MODE),
            (buttons::L3, KeyCode::BTN_THUMBL),
            (buttons::R3, KeyCode::BTN_THUMBR),
        ];

        for &(bit, key_code) in BUTTON_MAP {
            let was_pressed = (self.last_state.buttons & bit) != 0;
            let is_pressed = (state.buttons & bit) != 0;
            if was_pressed != is_pressed {
                events.push(*KeyEvent::new(key_code, if is_pressed { 1 } else { 0 }));
            }
        }

        // 2. D-pad (ABS_HAT0X, ABS_HAT0Y)
        let (hat_x, hat_y) = Self::compute_hat(state.buttons);
        if hat_x != self.last_hat_x {
            events.push(*AbsoluteAxisEvent::new(AbsoluteAxisCode::ABS_HAT0X, hat_x));
            self.last_hat_x = hat_x;
        }
        if hat_y != self.last_hat_y {
            events.push(*AbsoluteAxisEvent::new(AbsoluteAxisCode::ABS_HAT0Y, hat_y));
            self.last_hat_y = hat_y;
        }

        // 3. Stick axes (ABS_X, ABS_Y, ABS_RX, ABS_RY). Up is negative, no inversion.
        if state.lx != self.last_state.lx {
            events.push(*AbsoluteAxisEvent::new(
                AbsoluteAxisCode::ABS_X,
                state.lx as i32,
            ));
        }
        if state.ly != self.last_state.ly {
            events.push(*AbsoluteAxisEvent::new(
                AbsoluteAxisCode::ABS_Y,
                state.ly as i32,
            ));
        }
        if state.rx != self.last_state.rx {
            events.push(*AbsoluteAxisEvent::new(
                AbsoluteAxisCode::ABS_RX,
                state.rx as i32,
            ));
        }
        if state.ry != self.last_state.ry {
            events.push(*AbsoluteAxisEvent::new(
                AbsoluteAxisCode::ABS_RY,
                state.ry as i32,
            ));
        }

        // 4. Triggers (ABS_Z=LT, ABS_RZ=RT)
        if state.lt != self.last_state.lt {
            events.push(*AbsoluteAxisEvent::new(
                AbsoluteAxisCode::ABS_Z,
                state.lt as i32,
            ));
        }
        if state.rt != self.last_state.rt {
            events.push(*AbsoluteAxisEvent::new(
                AbsoluteAxisCode::ABS_RZ,
                state.rt as i32,
            ));
        }

        // 5. Emit batched events ending with SYN_REPORT only if values changed
        if !events.is_empty() {
            events.push(*SynchronizationEvent::new(
                SynchronizationCode::SYN_REPORT,
                0,
            ));
            self.sink.emit(&events)?;
        }

        self.last_state = *state;
        Ok(())
    }

    /// Releases all buttons and zeroes all axes.
    pub fn release_all(&mut self) -> io::Result<()> {
        let zero_state = ControllerState::default();
        self.apply(&zero_state)
    }
}

/// Linux Xbox 360 controller target using `evdev::uinput::VirtualDevice`.
pub struct Xbox360Target {
    mapper: Xbox360Mapper<VirtualDevice>,
    available_effect_ids: BTreeSet<u16>,
    uploaded_effects: HashMap<u16, FFEffectData>,
    active_rumble: Option<Rumble>,
}

impl Xbox360Target {
    pub fn new() -> io::Result<Self> {
        Self::create()
    }

    pub fn create() -> io::Result<Self> {
        check_uinput_access()?;

        // 1. Keys capability
        let keys = AttributeSet::from_iter([
            KeyCode::BTN_SOUTH,
            KeyCode::BTN_EAST,
            KeyCode::BTN_WEST,
            KeyCode::BTN_NORTH,
            KeyCode::BTN_TL,
            KeyCode::BTN_TR,
            KeyCode::BTN_SELECT,
            KeyCode::BTN_START,
            KeyCode::BTN_MODE,
            KeyCode::BTN_THUMBL,
            KeyCode::BTN_THUMBR,
        ]);

        // 2. Sticks setup: range -32768..32767, fuzz 16, flat 128
        let stick_info = AbsInfo::new(0, -32768, 32767, 16, 128, 0);
        let abs_x = UinputAbsSetup::new(AbsoluteAxisCode::ABS_X, stick_info);
        let abs_y = UinputAbsSetup::new(AbsoluteAxisCode::ABS_Y, stick_info);
        let abs_rx = UinputAbsSetup::new(AbsoluteAxisCode::ABS_RX, stick_info);
        let abs_ry = UinputAbsSetup::new(AbsoluteAxisCode::ABS_RY, stick_info);

        // 3. Triggers setup: range 0..255
        let trigger_info = AbsInfo::new(0, 0, 255, 0, 0, 0);
        let abs_z = UinputAbsSetup::new(AbsoluteAxisCode::ABS_Z, trigger_info);
        let abs_rz = UinputAbsSetup::new(AbsoluteAxisCode::ABS_RZ, trigger_info);

        // 4. D-pad setup: range -1..1
        let hat_info = AbsInfo::new(0, -1, 1, 0, 0, 0);
        let abs_hat0x = UinputAbsSetup::new(AbsoluteAxisCode::ABS_HAT0X, hat_info);
        let abs_hat0y = UinputAbsSetup::new(AbsoluteAxisCode::ABS_HAT0Y, hat_info);

        // 5. Force feedback capability
        let ff = AttributeSet::from_iter([FFEffectCode::FF_RUMBLE]);

        let id = InputId::new(
            BusType::BUS_USB,
            XBOX_VENDOR_ID,
            XBOX_PRODUCT_ID,
            XBOX_VERSION_ID,
        );

        let device = VirtualDevice::builder()?
            .name(XBOX_DEVICE_NAME)
            .input_id(id)
            .with_keys(&keys)?
            .with_absolute_axis(&abs_x)?
            .with_absolute_axis(&abs_y)?
            .with_absolute_axis(&abs_rx)?
            .with_absolute_axis(&abs_ry)?
            .with_absolute_axis(&abs_z)?
            .with_absolute_axis(&abs_rz)?
            .with_absolute_axis(&abs_hat0x)?
            .with_absolute_axis(&abs_hat0y)?
            .with_ff(&ff)?
            .with_ff_effects_max(16)
            .build()?;

        // Make device fd non-blocking so fetch_events does not block the thread
        let fd = device.as_raw_fd();
        unsafe {
            let flags = libc::fcntl(fd, libc::F_GETFL, 0);
            if flags >= 0 {
                libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK);
            }
        }

        let available_effect_ids = (0..16).collect();
        let mapper = Xbox360Mapper::new(device);

        Ok(Self {
            mapper,
            available_effect_ids,
            uploaded_effects: HashMap::new(),
            active_rumble: None,
        })
    }
}

impl ControllerTarget for Xbox360Target {
    fn apply(&mut self, state: &ControllerState) -> io::Result<()> {
        self.mapper.apply(state)
    }

    fn release_all(&mut self) -> io::Result<()> {
        self.mapper.release_all()
    }

    fn poll_rumble(&mut self) -> Option<Rumble> {
        // Fetch any pending force feedback events from the kernel
        let events: Vec<InputEvent> = match self.mapper.sink_mut().fetch_events() {
            Ok(iter) => iter.collect(),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => Vec::new(),
            Err(_) => Vec::new(),
        };

        const STOPPED: i32 = FFStatusCode::FF_STATUS_STOPPED.0 as i32;
        const PLAYING: i32 = FFStatusCode::FF_STATUS_PLAYING.0 as i32;

        for event in events {
            match event.destructure() {
                EventSummary::UInput(uinput_event, UInputCode::UI_FF_UPLOAD, ..) => {
                    if let Ok(mut upload) = self.mapper.sink_mut().process_ff_upload(uinput_event) {
                        let effect = upload.effect();
                        let id = self.available_effect_ids.iter().next().copied();
                        if let Some(effect_id) = id {
                            self.available_effect_ids.remove(&effect_id);
                            upload.set_effect_id(effect_id as i16);
                            upload.set_retval(0);
                            self.uploaded_effects.insert(effect_id, effect);
                        } else {
                            upload.set_retval(-1);
                        }
                    }
                }
                EventSummary::UInput(uinput_event, UInputCode::UI_FF_ERASE, ..) => {
                    if let Ok(erase) = self.mapper.sink_mut().process_ff_erase(uinput_event) {
                        let id = erase.effect_id() as u16;
                        self.available_effect_ids.insert(id);
                        self.uploaded_effects.remove(&id);
                    }
                }
                EventSummary::ForceFeedback(.., effect_id, PLAYING) => {
                    let id = effect_id.0;
                    if let Some(effect) = self.uploaded_effects.get(&id)
                        && let FFEffectKind::Rumble {
                            strong_magnitude,
                            weak_magnitude,
                        } = effect.kind
                    {
                        let strong = ((strong_magnitude as u32 * 255 + 32767) / 65535) as u8;
                        let weak = ((weak_magnitude as u32 * 255 + 32767) / 65535) as u8;
                        self.active_rumble = Some(Rumble {
                            strong,
                            weak,
                            duration_ms: effect.replay.length,
                        });
                    }
                }
                EventSummary::ForceFeedback(.., _effect_id, STOPPED) => {
                    self.active_rumble = Some(Rumble {
                        strong: 0,
                        weak: 0,
                        duration_ms: 0,
                    });
                }
                _ => {}
            }
        }

        self.active_rumble.take()
    }

    fn name(&self) -> &'static str {
        XBOX_DEVICE_NAME
    }
}

/// Dedicated controller writer thread owning the device.
/// Receives states over a bounded channel (capacity 1, newest wins) so network threads never block.
pub struct DedicatedControllerWriter {
    state_slot: Arc<(Mutex<Option<ControllerState>>, Condvar)>,
    rumble_slot: Arc<Mutex<Option<Rumble>>>,
    running: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl DedicatedControllerWriter {
    pub fn spawn<T: ControllerTarget + 'static>(mut target: T) -> Self {
        let state_slot = Arc::new((Mutex::new(None), Condvar::new()));
        let rumble_slot = Arc::new(Mutex::new(None));
        let running = Arc::new(AtomicBool::new(true));

        let thread_slot = Arc::clone(&state_slot);
        let thread_rumble = Arc::clone(&rumble_slot);
        let thread_running = Arc::clone(&running);

        let thread = spawn(move || {
            let (lock, cvar) = &*thread_slot;

            while thread_running.load(Ordering::Relaxed) {
                let state_opt = {
                    let mut guard = lock.lock().unwrap();
                    if guard.is_none() {
                        let (new_guard, _) = cvar
                            .wait_timeout(guard, Duration::from_millis(5))
                            .unwrap();
                        guard = new_guard;
                    }
                    guard.take()
                };

                if let Some(state) = state_opt {
                    let _ = target.apply(&state);
                }

                if let Some(rumble) = target.poll_rumble() {
                    let mut r_guard = thread_rumble.lock().unwrap();
                    *r_guard = Some(rumble);
                }
            }

            let _ = target.release_all();
        });

        Self {
            state_slot,
            rumble_slot,
            running,
            thread: Some(thread),
        }
    }

    /// Submits state snapshot (capacity 1, newest wins). Never blocks.
    pub fn send(&self, state: ControllerState) {
        let (lock, cvar) = &*self.state_slot;
        let mut guard = lock.lock().unwrap();
        *guard = Some(state);
        cvar.notify_one();
    }

    /// Polls for latest rumble event.
    pub fn poll_rumble(&self) -> Option<Rumble> {
        let mut guard = self.rumble_slot.lock().unwrap();
        guard.take()
    }
}

impl Drop for DedicatedControllerWriter {
    fn drop(&mut self) {
        self.running.store(false, Ordering::Relaxed);
        let (_, cvar) = &*self.state_slot;
        cvar.notify_one();
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

/// CLI test mode: `padly-desktop --test-pad`
/// Creates a virtual Xbox 360 gamepad and runs an automated test sequence.
pub fn run_test_pad() -> io::Result<()> {
    println!("============================================================");
    println!("Padly Desktop: Virtual Xbox 360 Controller Self-Test Mode");
    println!("============================================================");
    println!("Verifying /dev/uinput permissions...");

    check_uinput_access()?;

    println!("Creating virtual device '{}'...", XBOX_DEVICE_NAME);
    let mut target = Xbox360Target::create()?;
    println!("Device successfully registered with kernel.");
    println!();
    println!("How to monitor events:");
    println!("  1. 'evtest' or 'jstest /dev/input/jsX'");
    println!("  2. GUI: 'jstest-gtk'");
    println!("  3. Confirm vendor/product: 'sudo udevadm info -a -n /dev/input/eventX | grep -E \"id/vendor|id/product\"'");
    println!("     (Expected: idVendor=045e, idProduct=028e)");
    println!();
    println!("Starting automated test sequence in 2 seconds...");
    sleep(Duration::from_secs(2));

    let mut state = ControllerState::default();

    // 1. Buttons test (300 ms each)
    let test_buttons = [
        ("A (BTN_SOUTH)", buttons::A),
        ("B (BTN_EAST)", buttons::B),
        ("X (BTN_WEST)", buttons::X),
        ("Y (BTN_NORTH)", buttons::Y),
        ("LB (BTN_TL)", buttons::LB),
        ("RB (BTN_TR)", buttons::RB),
        ("BACK (BTN_SELECT)", buttons::BACK),
        ("START (BTN_START)", buttons::START),
        ("HOME / GUIDE (BTN_MODE)", buttons::HOME),
        ("L3 (BTN_THUMBL)", buttons::L3),
        ("R3 (BTN_THUMBR)", buttons::R3),
    ];

    println!("--> Testing buttons (300 ms each)...");
    for (name, bit) in test_buttons {
        println!("    Pressing: {name}");
        state.buttons |= bit;
        target.apply(&state)?;
        sleep(Duration::from_millis(300));

        state.buttons &= !bit;
        target.apply(&state)?;
        sleep(Duration::from_millis(50));
    }

    // 2. D-pad directions test
    println!("--> Testing D-pad directions (300 ms each)...");
    let dpad_dirs = [
        ("D-pad UP", buttons::UP),
        ("D-pad RIGHT", buttons::RIGHT),
        ("D-pad DOWN", buttons::DOWN),
        ("D-pad LEFT", buttons::LEFT),
    ];
    for (name, bit) in dpad_dirs {
        println!("    {name}");
        state.buttons |= bit;
        target.apply(&state)?;
        sleep(Duration::from_millis(300));
        state.buttons &= !bit;
        target.apply(&state)?;
        sleep(Duration::from_millis(50));
    }

    println!("--> Testing D-pad cancellation (opposing directions cancel to 0)...");
    println!("    UP + DOWN (expect HAT0Y = 0)");
    state.buttons |= buttons::UP | buttons::DOWN;
    target.apply(&state)?;
    sleep(Duration::from_millis(300));
    state.buttons &= !(buttons::UP | buttons::DOWN);
    target.apply(&state)?;

    println!("    LEFT + RIGHT (expect HAT0X = 0)");
    state.buttons |= buttons::LEFT | buttons::RIGHT;
    target.apply(&state)?;
    sleep(Duration::from_millis(300));
    state.buttons &= !(buttons::LEFT | buttons::RIGHT);
    target.apply(&state)?;

    // 3. Triggers ramping test
    println!("--> Testing Left Trigger ramp (0 -> 255 -> 0)...");
    for val in (0..=255).step_by(15) {
        state.lt = val;
        target.apply(&state)?;
        sleep(Duration::from_millis(15));
    }
    state.lt = 0;
    target.apply(&state)?;

    println!("--> Testing Right Trigger ramp (0 -> 255 -> 0)...");
    for val in (0..=255).step_by(15) {
        state.rt = val;
        target.apply(&state)?;
        sleep(Duration::from_millis(15));
    }
    state.rt = 0;
    target.apply(&state)?;

    // 4. Sticks drawing circles
    println!("--> Testing Left Stick drawing circle (32 steps)...");
    for step in 0..32 {
        let angle = (step as f32) * (2.0 * std::f32::consts::PI / 32.0);
        state.lx = (angle.cos() * 32767.0) as i16;
        state.ly = (angle.sin() * 32767.0) as i16;
        target.apply(&state)?;
        sleep(Duration::from_millis(25));
    }
    state.lx = 0;
    state.ly = 0;
    target.apply(&state)?;

    println!("--> Testing Right Stick drawing circle (32 steps)...");
    for step in 0..32 {
        let angle = (step as f32) * (2.0 * std::f32::consts::PI / 32.0);
        state.rx = (angle.cos() * 32767.0) as i16;
        state.ry = (angle.sin() * 32767.0) as i16;
        target.apply(&state)?;
        sleep(Duration::from_millis(25));
    }
    state.rx = 0;
    state.ry = 0;
    target.apply(&state)?;

    // 5. Clean release
    println!("--> Releasing all inputs...");
    target.release_all()?;
    println!("Test sequence completed successfully!");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct MockSink {
        events: Vec<InputEvent>,
    }

    impl EventSink for MockSink {
        fn emit(&mut self, events: &[InputEvent]) -> io::Result<()> {
            self.events.extend_from_slice(events);
            Ok(())
        }
    }

    #[test]
    fn test_change_only_emission() {
        let mock = MockSink::default();
        let mut mapper = Xbox360Mapper::new(mock);

        let mut state = ControllerState::default();

        // 1. Initial state is all zeroes -> nothing changed from default
        mapper.apply(&state).unwrap();
        assert_eq!(mapper.sink_mut().events.len(), 0);

        // 2. Press A button -> 1 Key event + 1 SYN_REPORT = 2 events
        state.buttons |= buttons::A;
        mapper.apply(&state).unwrap();
        assert_eq!(mapper.sink_mut().events.len(), 2);
        assert_eq!(mapper.sink_mut().events[0].code(), KeyCode::BTN_SOUTH.0);
        assert_eq!(mapper.sink_mut().events[0].value(), 1);
        assert_eq!(
            mapper.sink_mut().events[1].code(),
            SynchronizationCode::SYN_REPORT.0
        );

        // 3. Re-apply same state -> zero events emitted
        mapper.sink_mut().events.clear();
        mapper.apply(&state).unwrap();
        assert_eq!(mapper.sink_mut().events.len(), 0);

        // 4. Release A button -> 1 Key event + 1 SYN_REPORT
        state.buttons &= !buttons::A;
        mapper.apply(&state).unwrap();
        assert_eq!(mapper.sink_mut().events.len(), 2);
        assert_eq!(mapper.sink_mut().events[0].code(), KeyCode::BTN_SOUTH.0);
        assert_eq!(mapper.sink_mut().events[0].value(), 0);
    }

    #[test]
    fn test_dpad_cancellation() {
        let mock = MockSink::default();
        let mut mapper = Xbox360Mapper::new(mock);
        let mut state = ControllerState {
            buttons: buttons::UP,
            ..Default::default()
        };

        // UP only -> HAT0Y = -1
        mapper.apply(&state).unwrap();
        assert_eq!(mapper.sink_mut().events[0].code(), AbsoluteAxisCode::ABS_HAT0Y.0);
        assert_eq!(mapper.sink_mut().events[0].value(), -1);

        // UP + DOWN -> HAT0Y = 0 (cancellation)
        mapper.sink_mut().events.clear();
        state.buttons = buttons::UP | buttons::DOWN;
        mapper.apply(&state).unwrap();
        assert_eq!(mapper.sink_mut().events[0].code(), AbsoluteAxisCode::ABS_HAT0Y.0);
        assert_eq!(mapper.sink_mut().events[0].value(), 0);

        // DOWN only -> HAT0Y = 1
        mapper.sink_mut().events.clear();
        state.buttons = buttons::DOWN;
        mapper.apply(&state).unwrap();
        assert_eq!(mapper.sink_mut().events[0].code(), AbsoluteAxisCode::ABS_HAT0Y.0);
        assert_eq!(mapper.sink_mut().events[0].value(), 1);

        // LEFT only -> HAT0X = -1
        mapper.sink_mut().events.clear();
        state.buttons = buttons::LEFT;
        mapper.apply(&state).unwrap();
        let hat_x = mapper.sink_mut().events.iter().find(|e| e.code() == AbsoluteAxisCode::ABS_HAT0X.0).unwrap();
        assert_eq!(hat_x.value(), -1);

        // LEFT + RIGHT -> HAT0X = 0 (cancellation)
        mapper.sink_mut().events.clear();
        state.buttons = buttons::LEFT | buttons::RIGHT;
        mapper.apply(&state).unwrap();
        let hat_x = mapper.sink_mut().events.iter().find(|e| e.code() == AbsoluteAxisCode::ABS_HAT0X.0).unwrap();
        assert_eq!(hat_x.value(), 0);

        // RIGHT only -> HAT0X = 1
        mapper.sink_mut().events.clear();
        state.buttons = buttons::RIGHT;
        mapper.apply(&state).unwrap();
        let hat_x = mapper.sink_mut().events.iter().find(|e| e.code() == AbsoluteAxisCode::ABS_HAT0X.0).unwrap();
        assert_eq!(hat_x.value(), 1);
    }

    #[test]
    fn test_axis_mapping_and_no_inversion() {
        let mock = MockSink::default();
        let mut mapper = Xbox360Mapper::new(mock);

        let state = ControllerState {
            buttons: 0,
            lx: -12345,
            ly: -25000, // up is negative, preserved without inversion
            rx: 32000,
            ry: -100,
            lt: 128,
            rt: 255,
        };

        mapper.apply(&state).unwrap();
        let events = &mapper.sink_mut().events;

        let find_axis = |code: AbsoluteAxisCode| -> i32 {
            events
                .iter()
                .find(|e| e.code() == code.0)
                .map(|e| e.value())
                .expect("axis present")
        };

        assert_eq!(find_axis(AbsoluteAxisCode::ABS_X), -12345);
        assert_eq!(find_axis(AbsoluteAxisCode::ABS_Y), -25000);
        assert_eq!(find_axis(AbsoluteAxisCode::ABS_RX), 32000);
        assert_eq!(find_axis(AbsoluteAxisCode::ABS_RY), -100);
        assert_eq!(find_axis(AbsoluteAxisCode::ABS_Z), 128);
        assert_eq!(find_axis(AbsoluteAxisCode::ABS_RZ), 255);
    }

    #[test]
    fn test_release_all() {
        let mock = MockSink::default();
        let mut mapper = Xbox360Mapper::new(mock);

        let active = ControllerState {
            buttons: buttons::B | buttons::START,
            lx: 1000,
            ly: 2000,
            rx: -500,
            ry: -600,
            lt: 200,
            rt: 100,
        };
        mapper.apply(&active).unwrap();
        mapper.sink_mut().events.clear();

        // Release all
        mapper.release_all().unwrap();
        let events = &mapper.sink_mut().events;
        assert!(!events.is_empty());

        let find_key = |code: KeyCode| -> i32 {
            events
                .iter()
                .find(|e| e.code() == code.0)
                .map(|e| e.value())
                .expect("key present")
        };
        assert_eq!(find_key(KeyCode::BTN_EAST), 0);
        assert_eq!(find_key(KeyCode::BTN_START), 0);
    }
}
