#!/bin/sh
#
# Tauri x25 — Debian postinst.
#
# Runs as root during `dpkg -i` / apt install (and on every upgrade), so this
# is where we set up everything that needs privilege. The end user never opens
# a terminal: installing the .deb is enough.
#
# What it does: installs a polkit rule so the app can run `nethogs`, `kill`
# and `vnstat` via pkexec WITHOUT a password prompt. Without this, the app
# asks for a password every time it launches (nethogs) and whenever it
# auto-registers a new interface (vnstat).
#
# The rule authorizes any user in an ACTIVE LOCAL session — we can't know the
# final username at package-install time, and this is the standard model for
# desktop helpers. It is scoped to these three specific binaries only.

set -e

RULE_PATH="/etc/polkit-1/rules.d/50-tauri-x25-nethogs.rules"

# Resolve absolute paths — pkexec authorizes against the resolved binary path,
# so the rule must list exactly what pkexec will execute.
resolve() {
    for p in "/usr/sbin/$1" "/usr/bin/$1" "/sbin/$1" "/bin/$1"; do
        [ -x "$p" ] && { echo "$p"; return 0; }
    done
    command -v "$1" 2>/dev/null || true
}

NETHOGS_BIN="$(resolve nethogs)"
VNSTAT_BIN="$(resolve vnstat)"
KILL_BIN="$(resolve kill)"
[ -n "$KILL_BIN" ] || KILL_BIN="/usr/bin/kill"

# Build the allowlist condition, including only binaries that are present.
COND=""
add_bin() {
    [ -n "$1" ] || return 0
    if [ -z "$COND" ]; then
        COND="program == \"$1\""
    else
        COND="$COND || program == \"$1\""
    fi
}
add_bin "$NETHOGS_BIN"
add_bin "$KILL_BIN"
add_bin "$VNSTAT_BIN"

# If nothing resolved (dependencies somehow missing), skip quietly rather than
# writing a rule that authorizes nothing.
if [ -z "$COND" ]; then
    echo "tauri-x25: no target binaries found, skipping polkit rule" >&2
    exit 0
fi

mkdir -p "$(dirname "$RULE_PATH")"
cat > "$RULE_PATH" <<EOF
// Tauri x25 — allow users in an active local session to run nethogs, kill and
// vnstat via pkexec without a password prompt. Installed automatically by the
// package postinst. Removed on package purge.
//
//   nethogs — per-process traffic (needs root to map other users' processes)
//   kill    — terminate a process shown in the live table
//   vnstat  — auto-register newly connected interfaces (e.g. USB tethering)
//             into the historical database, which is owned by the vnstat user
polkit.addRule(function(action, subject) {
    if (action.id != "org.freedesktop.policykit.exec") return;
    if (!subject.active || !subject.local) return;
    var program = action.lookup("program");
    if ($COND) {
        return polkit.Result.YES;
    }
});
EOF

chmod 644 "$RULE_PATH"
chown root:root "$RULE_PATH" 2>/dev/null || true

# polkit picks up rule changes automatically, but a reload doesn't hurt.
if command -v systemctl >/dev/null 2>&1; then
    systemctl reload polkit 2>/dev/null || systemctl restart polkit 2>/dev/null || true
fi

exit 0
