#!/bin/sh
#
# Tauri x25 — Debian prerm.
#
# Runs as root before the package is removed. We drop the polkit rule the
# postinst installed so an uninstall leaves no privileged leftovers behind.
# On upgrade the postinst runs again afterwards and re-creates it, so removing
# it here unconditionally is safe.

set -e

RULE_PATH="/etc/polkit-1/rules.d/50-tauri-x25-nethogs.rules"

rm -f "$RULE_PATH"

if command -v systemctl >/dev/null 2>&1; then
    systemctl reload polkit 2>/dev/null || true
fi

exit 0
