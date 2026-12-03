#!/bin/sh
# Ricarica le regole udev, così lo scanner già collegato è subito accessibile.
if command -v udevadm >/dev/null 2>&1; then
    udevadm control --reload-rules || true
    udevadm trigger --subsystem-match=usb --attr-match=idVendor=05a9 || true
fi
exit 0
