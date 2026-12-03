#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Bartolomeo SANTORO <sbart64@iz0bec.info>
# Questo file fa parte di ScanRevive.

if command -v udevadm >/dev/null 2>&1; then
    udevadm control --reload-rules || true
fi
exit 0
