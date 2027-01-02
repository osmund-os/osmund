#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Offscreen QML test for PhoneTailscale.qml (`osmund-headless dev` project sharing & touch controls).
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(cd "$HERE/../../.." && pwd)"
QS="${OSMUND_QS_BIN:-$(command -v quickshell || command -v qs || true)}"
[ -n "$QS" ] || { echo "SKIP: PhoneTailscale QML test requires quickshell"; exit 0; }

T="$(mktemp -d)"
trap 'rm -rf "${T:?}"' EXIT
chmod 700 "$T"

mkdir -p "$T/bin"
cp -r "$REPO/core/ui/quickshell" "$T/qs"
cp "$HERE/TailscaleDevTest.qml" "$T/qs/TailscaleDevTest.qml"

STATE_FILE="$T/ts-status.json"
DEV_OUT="$T/dev-out.txt"
DEV_CODE="$T/dev-code.txt"
DEV_CALLS="$T/dev-calls.log"
printf '{"BackendState":"Stopped"}\n' > "$STATE_FILE"
: > "$DEV_OUT"
printf '0\n' > "$DEV_CODE"

cat > "$T/bin/tailscale" <<EOF
#!/bin/sh
if [ "\$1" = status ] && [ "\$2" = --json ]; then
  cat "$STATE_FILE"
  exit 0
fi
exit 1
EOF
chmod +x "$T/bin/tailscale"

cat > "$T/bin/osmund-headless" <<EOF
#!/bin/sh
printf '%s\n' "\$*" >> "$DEV_CALLS"
cat "$DEV_OUT"
exit \$(cat "$DEV_CODE")
EOF
chmod +x "$T/bin/osmund-headless"

env -u WAYLAND_DISPLAY -u DISPLAY -u HYPRLAND_INSTANCE_SIGNATURE \
    PATH="$T/bin:$PATH" \
    XDG_RUNTIME_DIR="$T" \
    HOME="$T" \
    XDG_CONFIG_HOME="$T" \
    XDG_CACHE_HOME="$T" \
    QT_QPA_PLATFORM=offscreen \
    OSMUND_FORM=phone \
    OSMUND_DEV_HELPER="$T/bin/osmund-headless" \
    OSMUND_TS_STATE_FILE="$STATE_FILE" \
    OSMUND_DEV_OUT_FILE="$DEV_OUT" \
    OSMUND_DEV_CODE_FILE="$DEV_CODE" \
    timeout 30 "$QS" -p "$T/qs/TailscaleDevTest.qml" > "$T/log" 2>&1 || true

grep -E '(PASS|FAIL|SUMMARY) ' "$T/log" || { tail -30 "$T/log"; exit 1; }
grep -q 'SUMMARY failures=0' "$T/log" || { tail -30 "$T/log"; exit 1; }
grep -qx 'dev projects laptop' "$DEV_CALLS" || { echo "FAIL: expected exact CLI call 'dev projects laptop'"; cat "$DEV_CALLS" 2>/dev/null || true; exit 1; }
echo "OK: PhoneTailscale.qml offscreen QML & touch-target verification passed."
