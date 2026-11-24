#!/bin/sh
set -e

# Padly post-installation script

# 1. Load required virtual device kernel modules
modprobe uinput 2>/dev/null || true
modprobe uhid 2>/dev/null || true

# 2. Reload udev rules and trigger device nodes so permissions take effect immediately
if command -v udevadm >/dev/null 2>&1; then
    udevadm control --reload-rules 2>/dev/null || true
    udevadm trigger /dev/uinput /dev/uhid 2>/dev/null || udevadm trigger 2>/dev/null || true
fi

# 3. Create padly-desktop symlink if not already present
if [ -f /usr/bin/padly ] && [ ! -e /usr/bin/padly-desktop ]; then
    ln -sf /usr/bin/padly /usr/bin/padly-desktop 2>/dev/null || true
fi

# 4. Update icon and desktop database caches if available
if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database -q /usr/share/applications 2>/dev/null || true
fi

if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -q -t -f /usr/share/icons/hicolor 2>/dev/null || true
fi

exit 0
