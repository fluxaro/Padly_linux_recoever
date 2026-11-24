#!/bin/sh
set -e

# Padly pre-removal script
# Cleans up only what is safe; does not remove user configurations or groups.

if [ -L /usr/bin/padly-desktop ]; then
    rm -f /usr/bin/padly-desktop 2>/dev/null || true
fi

if command -v udevadm >/dev/null 2>&1; then
    udevadm control --reload-rules 2>/dev/null || true
fi

exit 0
