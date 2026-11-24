# Padly Desktop

Padly Desktop is the PC receiver for the Padly mobile gamepad application. It turns incoming phone input into virtual Xbox 360 / DualShock 4 gamepads, mouse, and keyboard events using low-latency local transports (UDP, TCP, Bluetooth RFCOMM).

The wire protocol and format specification is defined in [PROTOCOL.md](file:///home/fluxaro/padly-desktop/PROTOCOL.md).

## Prerequisites (Linux / Ubuntu)

### System Packages
Install development libraries for WebKitGTK, GTK3, Ayatana AppIndicator, libxdo, libudev, D-Bus, and BlueZ:

```bash
sudo apt update && sudo apt install -y \
  build-essential \
  pkg-config \
  libwebkit2gtk-4.1-dev \
  libgtk-3-dev \
  libssl-dev \
  librsvg2-dev \
  libayatana-appindicator3-dev \
  libxdo-dev \
  libudev-dev \
  libdbus-1-dev \
  libbluetooth-dev
```

### System Configuration (uinput, uhid, group)
Run the automated idempotent setup script to configure kernel modules and udev permissions:

```bash
sudo ./scripts/setup-linux.sh
```

> **Note:** Group changes require logging out and logging back in for full effect (or using `newgrp input` in your active shell).

To verify `/dev/uinput` write permissions:
```bash
test -w /dev/uinput && echo "OK: /dev/uinput is writable" || echo "FAIL: not writable"
```

### Toolchain
- **Node.js**: v18+ and `npm`
- **Rust**: Stable toolchain (1.77+) with `cargo`

## Running the Application

### Development Mode
Install JavaScript dependencies and start the Tauri v2 development server:

```bash
npm install
npm run tauri dev
```

### Build Verification
Run Rust cargo checks and tests:

```bash
cargo check --manifest-path src-tauri/Cargo.toml
cargo test --manifest-path src-tauri/Cargo.toml
```

### Production Packaging

Build the distribution bundles (`deb`, `rpm`, and `appimage`):

```bash
npm run tauri build
```

The resulting packages are generated in `target/release/bundle/`:
- Debian package: `target/release/bundle/deb/Padly_0.1.0_amd64.deb`
- RPM package: `target/release/bundle/rpm/Padly-0.1.0-1.x86_64.rpm`
- AppImage bundle: `target/release/bundle/appimage/Padly_0.1.0_amd64.AppImage`

### Installing Packages (.deb / .rpm)

The Debian and RPM packages automatically configure:
- Kernel modules (`uinput`, `uhid`) in `/etc/modules-load.d/padly.conf`
- Udev rules with `TAG+="uaccess"` in `/etc/udev/rules.d/99-padly.rules`
- Systemd user service unit in `/usr/lib/systemd/user/padly.service`
- Desktop entry and hicolor icons in `/usr/share/applications/` and `/usr/share/icons/`

Install on Debian / Ubuntu:
```bash
sudo dpkg -i target/release/bundle/deb/Padly_0.1.0_amd64.deb
sudo apt-get install -f # resolve any runtime dependencies
```

Install on Fedora / RHEL:
```bash
sudo rpm -i target/release/bundle/rpm/Padly-0.1.0-1.x86_64.rpm
```

### Running AppImage (First-Run Driver Setup)

Because AppImages run from userspace and cannot install system-level `/etc/udev/rules.d/` files directly, run the included setup script once before first launch:

```bash
sudo ./scripts/setup-linux.sh
```

Then mark the AppImage executable and launch:
```bash
chmod +x Padly_0.1.0_amd64.AppImage
./Padly_0.1.0_amd64.AppImage
```

If `/dev/uinput` permissions are missing when launching the AppImage, Padly will display an alert banner with direct instructions to run `sudo ./scripts/setup-linux.sh`.

### Systemd User Service (Headless Daemon)

Padly includes an optional systemd user service (`padly.service`) to run the receiver continuously in the background without a GUI. It is disabled by default.

To enable and run it:
```bash
# Copy unit to user systemd directory (already done if installed via .deb or .rpm):
mkdir -p ~/.config/systemd/user/
cp packaging/padly.service ~/.config/systemd/user/

# Reload systemd user daemon:
systemctl --user daemon-reload

# Enable service across logins and start now:
systemctl --user enable --now padly.service

# Check status and logs:
systemctl --user status padly.service
journalctl --user -u padly.service -f
```

## Testing Without a Phone (`tools/mock-phone`)

The `mock-phone` CLI behaves strictly per [PROTOCOL.md](file:///home/fluxaro/padly-desktop/PROTOCOL.md) (v1 & v1.1). It performs the cryptographic handshake (`HELLO` -> `HELLO_ACK`), derives session keys, sends heartbeats every 100 ms and pings every 1 s, prints round-trip time (RTT) and received `PC_INFO` / `RUMBLE` packets, and executes simulated input scenarios.

### 1. Start the PC Receiver in Headless Mode
Run the receiver without GUI (binds UDP `47820` and TCP `47821`):
```bash
cargo run --manifest-path src-tauri/Cargo.toml -- --headless
```

### 2. Run Mock Phone Scenarios
In another terminal, run `mock-phone`:
```bash
# Sweep scenario: buttons, sticks, and triggers
cargo run --manifest-path tools/mock-phone/Cargo.toml -- \
  --host 127.0.0.1 --port 47820 --transport udp --scenario sweep

# Mouse scenario: 200x200 box, left click, scroll
cargo run --manifest-path tools/mock-phone/Cargo.toml -- \
  --transport udp --scenario mouse

# Keys scenario: types "hello" and Enter
cargo run --manifest-path tools/mock-phone/Cargo.toml -- \
  --transport udp --scenario keys

# Volume scenario: ramp volume 0..100 then mute
cargo run --manifest-path tools/mock-phone/Cargo.toml -- \
  --transport udp --scenario volume

# Flood scenario: 1000 STATE packets/s for 2 s
cargo run --manifest-path tools/mock-phone/Cargo.toml -- \
  --transport udp --scenario flood

# Watchdog drop test: hold button A and stop sending; receiver zeroes inputs after 300 ms
cargo run --manifest-path tools/mock-phone/Cargo.toml -- \
  --transport udp --scenario drop

# Replay test: sends duplicate session frame; receiver drops duplicate
cargo run --manifest-path tools/mock-phone/Cargo.toml -- \
  --transport udp --scenario replay

# Bad key test: attempts handshake with corrupted key; receiver silently drops
cargo run --manifest-path tools/mock-phone/Cargo.toml -- \
  --transport udp --scenario badkey
```

### 3. Monitoring Virtual Devices with `evtest` and `udevadm`

To inspect the virtual devices created by Padly:

1. List and monitor event devices:
```bash
sudo evtest
```
Select `Microsoft X-Box 360 pad`, `Padly Virtual Mouse`, or `Padly Virtual Keyboard`. Move the sticks or trigger scenarios in `mock-phone` to observe live event reports ending with `SYN_REPORT`.

2. Verify Xbox 360 USB identity:
```bash
udevadm info --export-db | grep -B 5 -A 10 "Microsoft X-Box 360 pad"
```
Confirms Vendor `045e`, Product `028e`, Version `0110`.
