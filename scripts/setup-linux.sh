#!/usr/bin/env bash
set -euo pipefail

# scripts/setup-linux.sh
# Performs modprobe, udev rules, modules-load, and group membership idempotently.
# Safe to run multiple times.

if [ "$EUID" -ne 0 ]; then
  echo "Error: This script must be run as root (e.g. sudo $0 [username])"
  exit 1
fi

TARGET_USER="${1:-${SUDO_USER:-$(logname 2>/dev/null || echo "")}}"
if [ -z "$TARGET_USER" ] || [ "$TARGET_USER" = "root" ]; then
  echo "Error: Could not determine regular user. Please pass username as argument: sudo $0 <username>"
  exit 1
fi

echo "==> Configuring Padly Linux environment for user: $TARGET_USER"

# 1. Configure persistent kernel modules to load on boot
MODULES_CONF="/etc/modules-load.d/padly.conf"
echo "==> Writing $MODULES_CONF..."
cat << 'EOF' > "$MODULES_CONF"
uinput
uhid
EOF

# 2. Configure udev rules for /dev/uinput and /dev/uhid access
UDEV_RULE="/etc/udev/rules.d/99-padly.rules"
echo "==> Writing $UDEV_RULE..."
cat << 'EOF' > "$UDEV_RULE"
# Padly Linux udev rules for virtual gamepad, mouse, and keyboard access.
KERNEL=="uinput", SUBSYSTEM=="misc", TAG+="uaccess", GROUP="input", MODE="0660", OPTIONS+="static_node=uinput"
KERNEL=="uhid", SUBSYSTEM=="misc", TAG+="uaccess", GROUP="input", MODE="0660"
EOF

# 3. Load kernel modules into running kernel
echo "==> Loading kernel modules (uinput, uhid)..."
modprobe uinput || true
modprobe uhid || true

# 4. Reload udev rules and trigger device nodes
echo "==> Reloading udev rules and triggering nodes..."
udevadm control --reload-rules
udevadm trigger /dev/uinput /dev/uhid 2>/dev/null || udevadm trigger

# 5. Ensure the input group exists and add user
echo "==> Verifying 'input' group membership for $TARGET_USER..."
if ! getent group input >/dev/null 2>&1; then
  groupadd input
fi

if id -nG "$TARGET_USER" | grep -qw "input"; then
  echo "User $TARGET_USER is already in the 'input' group."
else
  usermod -aG input "$TARGET_USER"
  echo "Added $TARGET_USER to 'input' group."
fi

echo ""
echo "==> Setup completed successfully."
echo "NOTE: Group membership changes require you to log out and log back in (or run 'newgrp input' in active terminal sessions)."
