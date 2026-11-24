//! Virtual DualShock 4 controller target implementation using Linux uhid / uhid-virt.
//!
//! Emulates a Sony DualShock 4 Wireless Controller (CUH-ZCT2x / DS4 v2):
//! - Name: "Wireless Controller"
//! - Bus: USB (Bus::USB)
//! - Vendor ID: 0x054c (Sony Interactive Entertainment)
//! - Product ID: 0x09cc (DualShock 4 USB Wireless Adapter / DS4 v2)
//! - Version: 0x0100
//!
//! Known Caveats & Driver Interactions:
//! 1. Linux Drivers (hid-playstation vs hid-sony):
//!    - On Linux 6.2+, the modern `hid-playstation` driver binds to 0x054c:0x09cc.
//!    - On older kernels, `hid-sony` binds it.
//!    - Both drivers create `/dev/input/jsX` (legacy joystick), `/dev/input/eventX` (evdev),
//!      `/dev/hidrawX`, and LED/battery nodes under `/sys/class/`.
//!    - Duplicate pad detection: some games opening both `/dev/input/js*` and `/dev/input/event*`
//!      may see the pad twice. Use SDL2/SDL3 (which prefers hidraw or filters duplicates)
//!      or configure `SDL_JOYSTICK_HIDAPI=1`.
//! 2. Steam Input:
//!    - Steam detects the DualShock 4 identity via hidraw and may layer its own Steam Input
//!      remapping or virtual controller on top. If games behave unexpectedly in Steam,
//!      either enable or disable "PlayStation Controller Support" in Steam Controller Settings.

use super::{ControllerState, ControllerTarget, Rumble};
use crate::protocol::codec::buttons;
use std::fs::OpenOptions;
use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{sleep, spawn, JoinHandle};
use std::time::Duration;
use uhid_virt::{Bus, CreateParams, OutputEvent, UHIDDevice};

pub const DS4_VENDOR_ID: u32 = 0x054c;
pub const DS4_PRODUCT_ID: u32 = 0x09cc;
pub const DS4_VERSION_ID: u32 = 0x0100;
pub const DS4_DEVICE_NAME: &str = "Wireless Controller";
pub const DS4_PHYS_PATH: &str = "uhid-virt/ds4";
pub const DS4_UNIQ: &str = "00:1a:7d:da:71:13";

pub const REPORT_ID_INPUT: u8 = 0x01;
pub const REPORT_ID_CALIBRATION: u8 = 0x02;
pub const REPORT_ID_OUTPUT: u8 = 0x05;
pub const REPORT_ID_PAIRING_INFO: u8 = 0x12;
pub const REPORT_ID_FIRMWARE_INFO: u8 = 0xA3;

/// Known-good DualShock 4 USB HID Report Descriptor (190 bytes).
/// Sourced from Frank Zhao's DualShock 4 reverse-engineering documentation (eleccelerator.com)
/// and the GIMX project (gimx.fr/wiki/index.php?title=Dualshock_4).
///
/// Report layout:
/// - Input Report 0x01: 63 bytes payload + 1 byte ID = 64 bytes total.
/// - Output Report 0x05: 31 bytes payload + 1 byte ID = 32 bytes total.
/// - Feature Report 0x02: 36 bytes payload + 1 byte ID = 37 bytes total (Calibration).
/// - Feature Report 0x04: 36 bytes payload + 1 byte ID = 37 bytes total.
/// - Feature Report 0x08: 3 bytes payload + 1 byte ID = 4 bytes total.
/// - Feature Report 0x10: 4 bytes payload + 1 byte ID = 5 bytes total.
/// - Feature Report 0x11: 2 bytes payload + 1 byte ID = 3 bytes total.
/// - Feature Report 0x12: 15 bytes payload + 1 byte ID = 16 bytes total (Pairing / MAC).
/// - Feature Report 0x13: 22 bytes payload + 1 byte ID = 23 bytes total.
/// - Feature Report 0x14: 16 bytes payload + 1 byte ID = 17 bytes total.
/// - Feature Report 0x15: 44 bytes payload + 1 byte ID = 45 bytes total.
/// - Feature Report 0xA3: 48 bytes payload + 1 byte ID = 49 bytes total (Firmware info).
pub const DS4_USB_REPORT_DESCRIPTOR: &[u8] = &[
    0x05, 0x01,        // Usage Page (Generic Desktop Ctrls)
    0x09, 0x05,        // Usage (Game Pad)
    0xA1, 0x01,        // Collection (Application)
    0x85, 0x01,        //   Report ID (1)
    0x09, 0x30,        //   Usage (X) - Left Stick X
    0x09, 0x31,        //   Usage (Y) - Left Stick Y
    0x09, 0x32,        //   Usage (Z) - Right Stick X
    0x09, 0x35,        //   Usage (Rz) - Right Stick Y
    0x15, 0x00,        //   Logical Minimum (0)
    0x26, 0xFF, 0x00,  //   Logical Maximum (255)
    0x75, 0x08,        //   Report Size (8)
    0x95, 0x04,        //   Report Count (4)
    0x81, 0x02,        //   Input (Data,Var,Abs)
    0x09, 0x39,        //   Usage (Hat switch) - D-Pad (0..7, 8=neutral)
    0x15, 0x00,        //   Logical Minimum (0)
    0x25, 0x07,        //   Logical Maximum (7)
    0x35, 0x00,        //   Physical Minimum (0)
    0x46, 0x3B, 0x01,  //   Physical Maximum (315)
    0x65, 0x14,        //   Unit (System: English Rotation, Centimeter)
    0x75, 0x04,        //   Report Size (4)
    0x95, 0x01,        //   Report Count (1)
    0x81, 0x42,        //   Input (Data,Var,Abs,Null)
    0x65, 0x00,        //   Unit (None)
    0x05, 0x09,        //   Usage Page (Button)
    0x19, 0x01,        //   Usage Minimum (Button 1: Square)
    0x29, 0x0E,        //   Usage Maximum (Button 14: Touchpad Click)
    0x15, 0x00,        //   Logical Minimum (0)
    0x25, 0x01,        //   Logical Maximum (1)
    0x75, 0x01,        //   Report Size (1)
    0x95, 0x0E,        //   Report Count (14)
    0x81, 0x02,        //   Input (Data,Var,Abs)
    0x06, 0x00, 0xFF,  //   Usage Page (Vendor Defined 0xFF00)
    0x09, 0x20,        //   Usage (0x20)
    0x75, 0x06,        //   Report Size (6)
    0x95, 0x01,        //   Report Count (1)
    0x81, 0x02,        //   Input (Data,Var,Abs)
    0x05, 0x01,        //   Usage Page (Generic Desktop Ctrls)
    0x09, 0x33,        //   Usage (Rx) - L2 Trigger Analog
    0x09, 0x34,        //   Usage (Ry) - R2 Trigger Analog
    0x15, 0x00,        //   Logical Minimum (0)
    0x26, 0xFF, 0x00,  //   Logical Maximum (255)
    0x75, 0x08,        //   Report Size (8)
    0x95, 0x02,        //   Report Count (2)
    0x81, 0x02,        //   Input (Data,Var,Abs)
    0x06, 0x00, 0xFF,  //   Usage Page (Vendor Defined 0xFF00)
    0x09, 0x21,        //   Usage (0x21)
    0x95, 0x36,        //   Report Count (54) - Motion sensors, battery, touch data
    0x81, 0x02,        //   Input (Data,Var,Abs)
    0x85, 0x05,        //   Report ID (5) - Rumble & Lightbar Output
    0x09, 0x22,        //   Usage (0x22)
    0x95, 0x1F,        //   Report Count (31)
    0x91, 0x02,        //   Output (Data,Var,Abs)
    0x85, 0x04,        //   Report ID (4)
    0x09, 0x23,        //   Usage (0x23)
    0x95, 0x24,        //   Report Count (36)
    0xB1, 0x02,        //   Feature (Data,Var,Abs)
    0x85, 0x02,        //   Report ID (2) - Calibration Data
    0x09, 0x24,        //   Usage (0x24)
    0x95, 0x24,        //   Report Count (36)
    0xB1, 0x02,        //   Feature (Data,Var,Abs)
    0x85, 0x08,        //   Report ID (8)
    0x09, 0x25,        //   Usage (0x25)
    0x95, 0x03,        //   Report Count (3)
    0xB1, 0x02,        //   Feature (Data,Var,Abs)
    0x85, 0x10,        //   Report ID (16)
    0x09, 0x26,        //   Usage (0x26)
    0x95, 0x04,        //   Report Count (4)
    0xB1, 0x02,        //   Feature (Data,Var,Abs)
    0x85, 0x11,        //   Report ID (17)
    0x09, 0x27,        //   Usage (0x27)
    0x95, 0x02,        //   Report Count (2)
    0xB1, 0x02,        //   Feature (Data,Var,Abs)
    0x85, 0x12,        //   Report ID (18 / 0x12) - Pairing / MAC Info
    0x09, 0x28,        //   Usage (0x28)
    0x95, 0x0F,        //   Report Count (15)
    0xB1, 0x02,        //   Feature (Data,Var,Abs)
    0x85, 0x13,        //   Report ID (19)
    0x09, 0x29,        //   Usage (0x29)
    0x95, 0x16,        //   Report Count (22)
    0xB1, 0x02,        //   Feature (Data,Var,Abs)
    0x85, 0x14,        //   Report ID (20)
    0x09, 0x2A,        //   Usage (0x2A)
    0x95, 0x10,        //   Report Count (16)
    0xB1, 0x02,        //   Feature (Data,Var,Abs)
    0x85, 0x15,        //   Report ID (21)
    0x09, 0x2B,        //   Usage (0x2B)
    0x95, 0x2C,        //   Report Count (44)
    0xB1, 0x02,        //   Feature (Data,Var,Abs)
    0x85, 0xA3,        //   Report ID (163 / 0xA3) - Firmware Info
    0x09, 0x4F,        //   Usage (0x4F)
    0x95, 0x30,        //   Report Count (48)
    0xB1, 0x02,        //   Feature (Data,Var,Abs)
    0xC0,              // End Collection
];

/// Helper to verify write permissions on `/dev/uhid`.
pub fn check_uhid_access() -> io::Result<()> {
    let path = Path::new("/dev/uhid");
    if !path.exists() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "Device /dev/uhid not found.\nPlease run 'sudo ./scripts/setup-linux.sh' to load kernel modules and configure udev rules.",
        ));
    }

    match OpenOptions::new().read(true).write(true).open(path) {
        Ok(_) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Permission denied accessing /dev/uhid.\nPlease run 'sudo ./scripts/setup-linux.sh' and then log out and back in (or run 'newgrp input' in active terminal).",
        )),
        Err(e) => Err(io::Error::new(
            e.kind(),
            format!("Error accessing /dev/uhid: {e}. Please run 'sudo ./scripts/setup-linux.sh'."),
        )),
    }
}

/// Generates Feature Report 0x02 (Calibration Data, 37 bytes).
/// Provides plausible static bias and sensitivity parameters so the Linux kernel driver
/// (`hid-playstation` / `hid-sony`) correctly calculates calibration factors without division-by-zero.
pub fn generate_calibration_feature_report() -> Vec<u8> {
    let mut buf = vec![0u8; 37];
    buf[0] = REPORT_ID_CALIBRATION;

    // Gyroscope biases (pitch, yaw, roll) = 0
    buf[1..3].copy_from_slice(&0i16.to_le_bytes());
    buf[3..5].copy_from_slice(&0i16.to_le_bytes());
    buf[5..7].copy_from_slice(&0i16.to_le_bytes());

    // Gyroscope plus/minus thresholds: +2000, -2000
    buf[7..9].copy_from_slice(&2000i16.to_le_bytes());
    buf[9..11].copy_from_slice(&(-2000i16).to_le_bytes());
    buf[11..13].copy_from_slice(&2000i16.to_le_bytes());
    buf[13..15].copy_from_slice(&(-2000i16).to_le_bytes());
    buf[15..17].copy_from_slice(&2000i16.to_le_bytes());
    buf[17..19].copy_from_slice(&(-2000i16).to_le_bytes());

    // Gyroscope speed: +2000, +2000
    buf[19..21].copy_from_slice(&2000i16.to_le_bytes());
    buf[21..23].copy_from_slice(&2000i16.to_le_bytes());

    // Accelerometer x/y/z plus/minus: +8192, -8192 (1G = 8192)
    buf[23..25].copy_from_slice(&8192i16.to_le_bytes());
    buf[25..27].copy_from_slice(&(-8192i16).to_le_bytes());
    buf[27..29].copy_from_slice(&8192i16.to_le_bytes());
    buf[29..31].copy_from_slice(&(-8192i16).to_le_bytes());
    buf[31..33].copy_from_slice(&8192i16.to_le_bytes());
    buf[33..35].copy_from_slice(&(-8192i16).to_le_bytes());

    buf
}

/// Generates Feature Report 0x12 (Pairing & MAC address information, 16 bytes).
pub fn generate_pairing_feature_report() -> Vec<u8> {
    let mut buf = vec![0u8; 16];
    buf[0] = REPORT_ID_PAIRING_INFO;
    // Controller MAC Address (Bytes 1..6)
    buf[1..7].copy_from_slice(&[0x00, 0x1A, 0x7D, 0xDA, 0x71, 0x13]);
    // Host Bluetooth MAC Address (Bytes 10..15)
    buf[10..16].copy_from_slice(&[0x00, 0x1A, 0x7D, 0xDA, 0x71, 0x14]);
    buf
}

/// Generates Feature Report 0xA3 (Firmware and Hardware Information, 49 bytes).
pub fn generate_firmware_feature_report() -> Vec<u8> {
    let mut buf = vec![0u8; 49];
    buf[0] = REPORT_ID_FIRMWARE_INFO;

    // Build timestamp/string placeholder
    let build_info = b"01.00 Nov 24 2026\0";
    let len = build_info.len().min(34);
    buf[1..1 + len].copy_from_slice(&build_info[..len]);

    // Hardware Version at offset 35 (u16 LE: 0x0100)
    buf[35..37].copy_from_slice(&0x0100u16.to_le_bytes());
    // Firmware Version at offset 41 (u16 LE: 0x0100)
    buf[41..43].copy_from_slice(&0x0100u16.to_le_bytes());

    buf
}

/// Mapper that converts `ControllerState` snapshots into 64-byte DS4 Input Reports (Report ID 0x01).
#[derive(Debug, Default)]
pub struct DualShock4Mapper {
    pub report_counter: u8,
    pub timestamp: u16,
}

impl DualShock4Mapper {
    pub fn new() -> Self {
        Self {
            report_counter: 0,
            timestamp: 0,
        }
    }

    /// Computes the 4-bit D-pad hat switch nibble with opposing cancellation:
    /// - 0: Up
    /// - 1: Up-Right
    /// - 2: Right
    /// - 3: Down-Right
    /// - 4: Down
    /// - 5: Down-Left
    /// - 6: Left
    /// - 7: Up-Left
    /// - 8: Neutral (Released)
    pub fn compute_dpad_hat(buttons_mask: u32) -> u8 {
        let up = (buttons_mask & buttons::UP) != 0;
        let down = (buttons_mask & buttons::DOWN) != 0;
        let left = (buttons_mask & buttons::LEFT) != 0;
        let right = (buttons_mask & buttons::RIGHT) != 0;

        let effective_up = up && !down;
        let effective_down = down && !up;
        let effective_left = left && !right;
        let effective_right = right && !left;

        match (effective_up, effective_down, effective_left, effective_right) {
            (true, false, false, false) => 0,
            (true, false, false, true) => 1,
            (false, false, false, true) => 2,
            (false, true, false, true) => 3,
            (false, true, false, false) => 4,
            (false, true, true, false) => 5,
            (false, false, true, false) => 6,
            (true, false, true, false) => 7,
            _ => 8, // Neutral / released
        }
    }

    /// Builds a full 64-byte USB Input Report (Report ID 0x01).
    pub fn build_input_report(&mut self, state: &ControllerState) -> [u8; 64] {
        let mut report = [0u8; 64];
        report[0] = REPORT_ID_INPUT;

        // 1. Sticks: convert signed i16 (-32768..32767) to unsigned u8 (0..255, 128 center).
        // The phone protocol sends up as negative Y (-32768), which corresponds to DS4 0=up.
        report[1] = (((state.lx as i32 + 32768) >> 8) as u8).clamp(0, 255);
        report[2] = (((state.ly as i32 + 32768) >> 8) as u8).clamp(0, 255);
        report[3] = (((state.rx as i32 + 32768) >> 8) as u8).clamp(0, 255);
        report[4] = (((state.ry as i32 + 32768) >> 8) as u8).clamp(0, 255);

        // 2. D-pad Hat (bits 0..3) & Face Buttons (bits 4..7):
        // Button 1 = Square   (X / West on Xbox)
        // Button 2 = Cross    (A / South on Xbox)
        // Button 3 = Circle   (B / East on Xbox)
        // Button 4 = Triangle (Y / North on Xbox)
        let hat = Self::compute_dpad_hat(state.buttons);
        let square = if (state.buttons & buttons::X) != 0 { 1 } else { 0 };
        let cross = if (state.buttons & buttons::A) != 0 { 1 } else { 0 };
        let circle = if (state.buttons & buttons::B) != 0 { 1 } else { 0 };
        let triangle = if (state.buttons & buttons::Y) != 0 { 1 } else { 0 };

        report[5] = (hat & 0x0F) | (square << 4) | (cross << 5) | (circle << 6) | (triangle << 7);

        // 3. Shoulder, Digital Trigger, and Center Buttons (byte 6):
        // Bit 0: L1 (LB on Xbox)
        // Bit 1: R1 (RB on Xbox)
        // Bit 2: L2 Digital (LT analog > 0)
        // Bit 3: R2 Digital (RT analog > 0)
        // Bit 4: Share (BACK on Xbox)
        // Bit 5: Options (START on Xbox)
        // Bit 6: L3 (THUMBL on Xbox)
        // Bit 7: R3 (THUMBR on Xbox)
        let l1 = if (state.buttons & buttons::LB) != 0 { 1 } else { 0 };
        let r1 = if (state.buttons & buttons::RB) != 0 { 1 } else { 0 };
        let l2 = if state.lt > 0 { 1 } else { 0 };
        let r2 = if state.rt > 0 { 1 } else { 0 };
        let share = if (state.buttons & buttons::BACK) != 0 { 1 } else { 0 };
        let options = if (state.buttons & buttons::START) != 0 { 1 } else { 0 };
        let l3 = if (state.buttons & buttons::L3) != 0 { 1 } else { 0 };
        let r3 = if (state.buttons & buttons::R3) != 0 { 1 } else { 0 };

        report[6] = l1 | (r1 << 1) | (l2 << 2) | (r2 << 3) | (share << 4) | (options << 5) | (l3 << 6) | (r3 << 7);

        // 4. PS Button, Touchpad Click, Sequence Counter (byte 7):
        // Bit 0: PS Button (HOME on Xbox)
        // Bit 1: Touchpad Click (mapped from phone small button SHARE)
        // Bits 2..7: 6-bit incrementing frame counter
        let ps = if (state.buttons & buttons::HOME) != 0 { 1 } else { 0 };
        let touch_click = if (state.buttons & buttons::SHARE) != 0 { 1 } else { 0 };
        let counter_bits = (self.report_counter & 0x3F) << 2;
        self.report_counter = self.report_counter.wrapping_add(1);

        report[7] = ps | (touch_click << 1) | counter_bits;

        // 5. Analog Triggers:
        report[8] = state.lt;
        report[9] = state.rt;

        // 6. Sensor Timestamp:
        report[10..12].copy_from_slice(&self.timestamp.to_le_bytes());
        self.timestamp = self.timestamp.wrapping_add(187); // ~187.5 ticks per report (~4ms interval)

        // 7. Sensor Temperature:
        report[12] = 16;

        // 8. Motion Sensors (Gyroscope X/Y/Z and Accelerometer X/Y/Z):
        // TODO: Gyroscope & Accelerometer motion data
        // Note: A future protocol extension could stream live 6-axis IMU readings from the phone
        // into bytes 13..25 (gyro_x, gyro_y, gyro_z, acc_x, acc_y, acc_z as i16 little-endian).
        report[13..25].copy_from_slice(&[0u8; 12]);

        // Reserved / padding:
        report[25..30].copy_from_slice(&[0u8; 5]);

        // 9. Status & Battery:
        // status[0] = 0x1B (USB connected bit 0x10 set + full battery 0x0B)
        report[30] = 0x1B;
        report[31] = 0x00;
        report[32] = 0x00;

        // 10. Touchpad Reports:
        // Byte 33: Number of touch reports (0x01)
        // Bytes 34..42: Touch report 0 (timestamp, touch point 0, touch point 1)
        // Bit 7 of contact byte = 1 indicates NO touch contact (inactive).
        report[33] = 0x01;
        report[34] = 0x00; // Touch timestamp
        report[35] = 0x80; // Touch point 0: inactive (no contact)
        report[36..39].copy_from_slice(&[0u8; 3]);
        report[39] = 0x80; // Touch point 1: inactive (no contact)
        report[40..43].copy_from_slice(&[0u8; 3]);

        // Remaining touch reports marked inactive:
        for idx in (43..61).step_by(9) {
            if idx < 64 {
                report[idx] = 0x80;
            }
        }

        // TODO: Touchpad coordinates (x: 0..1919, y: 0..942)
        // Note: A future protocol extension could map phone touchscreen trackpad coordinates
        // to touch point 0/1 fields for native PS4 touchpad cursor navigation and drawing.

        report
    }

    /// Parses an incoming Output Report (Report ID 0x05) for rumble and lightbar data.
    /// Output Report 0x05 format:
    /// - byte 0: Report ID (0x05)
    /// - byte 1: valid_flag0 (bit 0 = motor, bit 1 = LED, bit 2 = LED blink)
    /// - byte 2: valid_flag1
    /// - byte 3: reserved
    /// - byte 4: motor_right (weak / high-frequency rumble motor, 0..255)
    /// - byte 5: motor_left (strong / low-frequency rumble motor, 0..255)
    /// - bytes 6..8: Lightbar RGB (red, green, blue)
    pub fn parse_output_report(data: &[u8]) -> Option<Rumble> {
        if data.is_empty() || data[0] != REPORT_ID_OUTPUT {
            return None;
        }

        if data.len() < 6 {
            return None;
        }

        let valid_flag0 = data[1];
        if (valid_flag0 & 0x01) != 0 {
            let motor_right = data[4]; // weak motor
            let motor_left = data[5];  // strong motor

            Some(Rumble {
                strong: motor_left,
                weak: motor_right,
                duration_ms: 1000,
            })
        } else {
            None
        }
    }
}

/// Virtual DualShock 4 Controller target.
pub struct DualShock4Target {
    pending_state: Arc<Mutex<Option<ControllerState>>>,
    pending_rumble: Arc<Mutex<Option<Rumble>>>,
    stop_signal: Arc<AtomicBool>,
    worker_handle: Option<JoinHandle<()>>,
}

impl DualShock4Target {
    /// Creates and initializes the UHID virtual device and dedicated worker thread.
    pub fn new() -> io::Result<Self> {
        check_uhid_access()?;

        let params = CreateParams {
            name: DS4_DEVICE_NAME.to_string(),
            phys: DS4_PHYS_PATH.to_string(),
            uniq: DS4_UNIQ.to_string(),
            bus: Bus::USB,
            vendor: DS4_VENDOR_ID,
            product: DS4_PRODUCT_ID,
            version: DS4_VERSION_ID,
            country: 0,
            rd_data: DS4_USB_REPORT_DESCRIPTOR.to_vec(),
        };

        let mut uhid = UHIDDevice::create(params).map_err(|e| {
            io::Error::new(
                e.kind(),
                format!("Failed to create DualShock 4 UHID device: {e}"),
            )
        })?;

        tracing::info!(
            vendor = format!("0x{:04x}", DS4_VENDOR_ID),
            product = format!("0x{:04x}", DS4_PRODUCT_ID),
            "Initialized DualShock 4 virtual controller via /dev/uhid"
        );

        let pending_state = Arc::new(Mutex::new(None));
        let pending_rumble = Arc::new(Mutex::new(None));
        let stop_signal = Arc::new(AtomicBool::new(false));

        let state_clone = Arc::clone(&pending_state);
        let rumble_clone = Arc::clone(&pending_rumble);
        let stop_clone = Arc::clone(&stop_signal);

        let worker_handle = spawn(move || {
            let mut mapper = DualShock4Mapper::new();
            let mut current_state = ControllerState::default();

            // Initial neutral input report to settle kernel driver
            let initial_report = mapper.build_input_report(&current_state);
            let _ = uhid.write(&initial_report);

            while !stop_clone.load(Ordering::Relaxed) {
                // 1. Process all pending UHID events (Feature/GetReport/Output/Rumble)
                loop {
                    match uhid.read() {
                        Ok(event) => match event {
                            OutputEvent::GetReport { id, report_number, .. } => {
                                tracing::trace!(id, report_number, "Handling UHID GetReport request");
                                let reply_data = match report_number {
                                    REPORT_ID_CALIBRATION => generate_calibration_feature_report(),
                                    REPORT_ID_PAIRING_INFO => generate_pairing_feature_report(),
                                    REPORT_ID_FIRMWARE_INFO => generate_firmware_feature_report(),
                                    0x04 => {
                                        let mut b = vec![0u8; 37];
                                        b[0] = 0x04;
                                        b
                                    }
                                    other => {
                                        tracing::trace!(report_number = other, "Returning generic placeholder feature report");
                                        vec![other, 0x00]
                                    }
                                };
                                let _ = uhid.write_get_report_reply(id, 0, reply_data);
                            }
                            OutputEvent::SetReport { id, .. } => {
                                tracing::trace!(id, "Acknowledging UHID SetReport request");
                                let _ = uhid.write_set_report_reply(id, 0);
                            }
                            OutputEvent::Output { data } => {
                                tracing::trace!(len = data.len(), "Received UHID Output Report");
                                if let Some(rumble) = DualShock4Mapper::parse_output_report(&data) {
                                    if let Ok(mut lock) = rumble_clone.lock() {
                                        *lock = Some(rumble);
                                    }
                                }
                            }
                            OutputEvent::Start { .. } | OutputEvent::Open => {
                                tracing::debug!("UHID device opened/started by host subsystem");
                            }
                            OutputEvent::Close | OutputEvent::Stop => {
                                tracing::debug!("UHID device closed/stopped by host subsystem");
                            }
                        },
                        Err(uhid_virt::StreamError::Io(err)) if err.kind() == io::ErrorKind::WouldBlock => {
                            break; // No more pending UHID messages
                        }
                        Err(_) => {
                            break;
                        }
                    }
                }

                // 2. Check for newly arriving ControllerState from phone
                let new_state = {
                    let mut lock = state_clone.lock().unwrap();
                    lock.take()
                };

                if let Some(state) = new_state {
                    current_state = state;
                    let report = mapper.build_input_report(&current_state);
                    let _ = uhid.write(&report);
                }

                sleep(Duration::from_millis(2));
            }

            // Cleanup: send neutral state before destroying
            let neutral_report = mapper.build_input_report(&ControllerState::default());
            let _ = uhid.write(&neutral_report);
            let _ = uhid.destroy();
            tracing::info!("DualShock 4 UHID worker thread terminated");
        });

        Ok(Self {
            pending_state,
            pending_rumble,
            stop_signal,
            worker_handle: Some(worker_handle),
        })
    }
}

impl ControllerTarget for DualShock4Target {
    fn apply(&mut self, state: &ControllerState) -> io::Result<()> {
        let mut lock = self.pending_state.lock().unwrap();
        *lock = Some(*state);
        Ok(())
    }

    fn release_all(&mut self) -> io::Result<()> {
        let mut lock = self.pending_state.lock().unwrap();
        *lock = Some(ControllerState::default());
        Ok(())
    }

    fn poll_rumble(&mut self) -> Option<Rumble> {
        let mut lock = self.pending_rumble.lock().unwrap();
        lock.take()
    }

    fn name(&self) -> &'static str {
        "DualShock 4 (PlayStation-compatible)"
    }
}

impl Drop for DualShock4Target {
    fn drop(&mut self) {
        self.stop_signal.store(true, Ordering::Relaxed);
        if let Some(handle) = self.worker_handle.take() {
            let _ = handle.join();
        }
    }
}

/// Runs a self-contained pad test sweep specifically for the DualShock 4 target.
pub fn run_test_pad_ds4() -> io::Result<()> {
    println!("=== Padly DualShock 4 Hardware Self-Test ===");
    println!("Checking /dev/uhid access...");
    check_uhid_access()?;

    println!("Creating virtual DualShock 4 device (0x054c:0x09cc)...");
    let mut target = DualShock4Target::new()?;

    println!("Virtual device successfully registered. Waiting 1.0s for kernel driver enumeration...");
    sleep(Duration::from_millis(1000));

    println!("Testing button inputs (Square, Cross, Circle, Triangle, L1, R1, Share, Options, PS)...");
    let test_buttons = [
        ("Square", buttons::X),
        ("Cross", buttons::A),
        ("Circle", buttons::B),
        ("Triangle", buttons::Y),
        ("L1", buttons::LB),
        ("R1", buttons::RB),
        ("Share", buttons::BACK),
        ("Options", buttons::START),
        ("PS Button", buttons::HOME),
    ];

    for (name, btn) in test_buttons {
        print!("  Pressing {name}... ");
        target.apply(&ControllerState {
            buttons: btn,
            ..Default::default()
        })?;
        sleep(Duration::from_millis(50));
        target.release_all()?;
        sleep(Duration::from_millis(50));
        println!("OK");
    }

    println!("Testing D-pad directions (Up, Down, Left, Right)...");
    for (name, dpad) in [("Up", buttons::UP), ("Right", buttons::RIGHT), ("Down", buttons::DOWN), ("Left", buttons::LEFT)] {
        print!("  D-pad {name}... ");
        target.apply(&ControllerState {
            buttons: dpad,
            ..Default::default()
        })?;
        sleep(Duration::from_millis(50));
        target.release_all()?;
        sleep(Duration::from_millis(50));
        println!("OK");
    }

    println!("Testing Left & Right Analog Sticks sweep...");
    for angle_deg in (0..360).step_by(45) {
        let rad = (angle_deg as f32).to_radians();
        let lx = (rad.cos() * 32000.0) as i16;
        let ly = (rad.sin() * 32000.0) as i16;
        target.apply(&ControllerState {
            lx,
            ly,
            rx: -lx,
            ry: -ly,
            ..Default::default()
        })?;
        sleep(Duration::from_millis(20));
    }

    println!("Testing Analog Triggers L2 and R2 ramp (0..255)...");
    for val in (0..=255).step_by(25) {
        target.apply(&ControllerState {
            lt: val as u8,
            rt: val as u8,
            ..Default::default()
        })?;
        sleep(Duration::from_millis(15));
    }

    println!("Releasing all inputs...");
    target.release_all()?;
    sleep(Duration::from_millis(100));

    println!("DualShock 4 self-test completed successfully!");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_report_descriptor_length() {
        assert_eq!(DS4_USB_REPORT_DESCRIPTOR.len(), 190);
        assert_eq!(DS4_USB_REPORT_DESCRIPTOR[0], 0x05);
        assert_eq!(DS4_USB_REPORT_DESCRIPTOR[1], 0x01);
        assert_eq!(DS4_USB_REPORT_DESCRIPTOR[2], 0x09);
        assert_eq!(DS4_USB_REPORT_DESCRIPTOR[3], 0x05);
    }

    #[test]
    fn test_feature_reports_lengths_and_ids() {
        let calib = generate_calibration_feature_report();
        assert_eq!(calib.len(), 37);
        assert_eq!(calib[0], REPORT_ID_CALIBRATION);

        let pairing = generate_pairing_feature_report();
        assert_eq!(pairing.len(), 16);
        assert_eq!(pairing[0], REPORT_ID_PAIRING_INFO);

        let fw = generate_firmware_feature_report();
        assert_eq!(fw.len(), 49);
        assert_eq!(fw[0], REPORT_ID_FIRMWARE_INFO);
    }

    #[test]
    fn test_stick_conversion_and_axis_orientation() {
        let mut mapper = DualShock4Mapper::new();

        // 1. Centered state -> 128
        let neutral = ControllerState::default();
        let report = mapper.build_input_report(&neutral);
        assert_eq!(report[1], 128); // lx
        assert_eq!(report[2], 128); // ly
        assert_eq!(report[3], 128); // rx
        assert_eq!(report[4], 128); // ry

        // 2. Extreme values:
        // PROTOCOL.md: up is negative Y (-32768) -> DS4: 0 = up
        let state_up_left = ControllerState {
            lx: -32768,
            ly: -32768,
            rx: 32767,
            ry: 32767,
            ..Default::default()
        };
        let report = mapper.build_input_report(&state_up_left);
        assert_eq!(report[1], 0);   // full left
        assert_eq!(report[2], 0);   // full up
        assert_eq!(report[3], 255); // full right
        assert_eq!(report[4], 255); // full down
    }

    #[test]
    fn test_dpad_hat_values_and_cancellation() {
        assert_eq!(DualShock4Mapper::compute_dpad_hat(0), 8); // neutral
        assert_eq!(DualShock4Mapper::compute_dpad_hat(buttons::UP), 0);
        assert_eq!(DualShock4Mapper::compute_dpad_hat(buttons::UP | buttons::RIGHT), 1);
        assert_eq!(DualShock4Mapper::compute_dpad_hat(buttons::RIGHT), 2);
        assert_eq!(DualShock4Mapper::compute_dpad_hat(buttons::DOWN | buttons::RIGHT), 3);
        assert_eq!(DualShock4Mapper::compute_dpad_hat(buttons::DOWN), 4);
        assert_eq!(DualShock4Mapper::compute_dpad_hat(buttons::DOWN | buttons::LEFT), 5);
        assert_eq!(DualShock4Mapper::compute_dpad_hat(buttons::LEFT), 6);
        assert_eq!(DualShock4Mapper::compute_dpad_hat(buttons::UP | buttons::LEFT), 7);

        // Opposing cancel: UP + DOWN -> neutral (8)
        assert_eq!(DualShock4Mapper::compute_dpad_hat(buttons::UP | buttons::DOWN), 8);
        // Opposing cancel: LEFT + RIGHT -> neutral (8)
        assert_eq!(DualShock4Mapper::compute_dpad_hat(buttons::LEFT | buttons::RIGHT), 8);
        // Opposing cancel with diagonal: UP + DOWN + RIGHT -> RIGHT (2)
        assert_eq!(DualShock4Mapper::compute_dpad_hat(buttons::UP | buttons::DOWN | buttons::RIGHT), 2);
    }

    #[test]
    fn test_face_buttons_mapping() {
        let mut mapper = DualShock4Mapper::new();

        // Square (X on Xbox) -> bit 4 of byte 5
        let rep = mapper.build_input_report(&ControllerState { buttons: buttons::X, ..Default::default() });
        assert_eq!(rep[5] & (1 << 4), 1 << 4);

        // Cross (A on Xbox) -> bit 5 of byte 5
        let rep = mapper.build_input_report(&ControllerState { buttons: buttons::A, ..Default::default() });
        assert_eq!(rep[5] & (1 << 5), 1 << 5);

        // Circle (B on Xbox) -> bit 6 of byte 5
        let rep = mapper.build_input_report(&ControllerState { buttons: buttons::B, ..Default::default() });
        assert_eq!(rep[5] & (1 << 6), 1 << 6);

        // Triangle (Y on Xbox) -> bit 7 of byte 5
        let rep = mapper.build_input_report(&ControllerState { buttons: buttons::Y, ..Default::default() });
        assert_eq!(rep[5] & (1 << 7), 1 << 7);
    }

    #[test]
    fn test_shoulder_and_center_buttons_mapping() {
        let mut mapper = DualShock4Mapper::new();

        let state = ControllerState {
            buttons: buttons::LB | buttons::RB | buttons::BACK | buttons::START | buttons::L3 | buttons::R3,
            ..Default::default()
        };
        let rep = mapper.build_input_report(&state);
        assert_eq!(rep[6] & (1 << 0), 1 << 0); // L1
        assert_eq!(rep[6] & (1 << 1), 1 << 1); // R1
        assert_eq!(rep[6] & (1 << 4), 1 << 4); // Share
        assert_eq!(rep[6] & (1 << 5), 1 << 5); // Options
        assert_eq!(rep[6] & (1 << 6), 1 << 6); // L3
        assert_eq!(rep[6] & (1 << 7), 1 << 7); // R3

        // PS button (HOME) & Touchpad click (SHARE)
        let state2 = ControllerState {
            buttons: buttons::HOME | buttons::SHARE,
            ..Default::default()
        };
        let rep2 = mapper.build_input_report(&state2);
        assert_eq!(rep2[7] & (1 << 0), 1 << 0); // PS
        assert_eq!(rep2[7] & (1 << 1), 1 << 1); // Touchpad click
    }

    #[test]
    fn test_report_counter_increments() {
        let mut mapper = DualShock4Mapper::new();
        let state = ControllerState::default();

        let rep1 = mapper.build_input_report(&state);
        let rep2 = mapper.build_input_report(&state);
        let rep3 = mapper.build_input_report(&state);

        let count1 = (rep1[7] >> 2) & 0x3F;
        let count2 = (rep2[7] >> 2) & 0x3F;
        let count3 = (rep3[7] >> 2) & 0x3F;

        assert_eq!(count1, 0);
        assert_eq!(count2, 1);
        assert_eq!(count3, 2);
    }

    #[test]
    fn test_output_rumble_parsing() {
        // Output Report 0x05 with valid_flag0 = 0x01 (motor active)
        let mut data = vec![0u8; 32];
        data[0] = REPORT_ID_OUTPUT;
        data[1] = 0x01; // valid_flag0 motor bit
        data[4] = 120;  // motor_right (weak)
        data[5] = 200;  // motor_left (strong)

        let rumble = DualShock4Mapper::parse_output_report(&data).expect("parsed rumble");
        assert_eq!(rumble.strong, 200);
        assert_eq!(rumble.weak, 120);

        // Without motor bit in valid_flag0 -> None
        data[1] = 0x02; // only LED bit
        assert!(DualShock4Mapper::parse_output_report(&data).is_none());
    }
}
