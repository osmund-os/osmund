#!/usr/bin/env bash
# Offline verification for #212:
#   1. obuntu-greeter supports osmund-wm + osmund-shell (via OSMUND_OWN_GREETER=1 or when Hyprland/quickshell are absent)
#      and keeps the tuigreet text fallback when the graphical greeter exits without starting a session.
#   2. obuntu-capture color works without hyprpicker via slurp -p + grim -t ppm + wl-copy.
#   3. obuntu-titlebars write emits native hyprbars config in OSMUND_OWN_SESSION=1 without libhyprbars.so.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OVERLAY="$ROOT/overlay"
T="$(mktemp -d)"
trap 'rm -rf "$T"' EXIT

bash -n "$OVERLAY/usr/local/bin/obuntu-greeter"
bash -n "$OVERLAY/usr/local/bin/obuntu-capture"
bash -n "$OVERLAY/usr/local/bin/obuntu-titlebars"

# --- 1. obuntu-greeter own stack + text fallback ---
# Verify greeter selects osmund-wm + osmund-shell under OSMUND_OWN_GREETER=1 and falls back to tuigreet
# when the compositor exits without writing $MARKER.
BIN="$T/bin"
mkdir -p "$BIN" "$T/rt" "$T/home"
chmod 700 "$T/rt"
cat > "$BIN/osmund-wm" <<'EOF'
#!/usr/bin/env bash
printf '%s\n' "$*" > "$TEST_OUT/wm.args"
# Capture generated config to verify osmund-shell is invoked
while [[ $# -gt 0 ]]; do
  if [[ "$1" == "--config" ]]; then cp "$2" "$TEST_OUT/greeter.conf"; shift 2; else shift; fi
done
exit 1
EOF
cat > "$BIN/osmund-shell" <<'EOF'
#!/usr/bin/env bash
exit 0
EOF
cat > "$BIN/tuigreet" <<'EOF'
#!/usr/bin/env bash
printf 'TUIGREET:%s\n' "$*" > "$TEST_OUT/tui.out"
exit 0
EOF
chmod +x "$BIN/osmund-wm" "$BIN/osmund-shell" "$BIN/tuigreet"

mkdir -p "$T/out" "$T/share"
: > "$T/share/greeter.qml"
# Run a patched copy whose SHARE points to $T/share so the test needs no /usr/share/osmund/greeter
sed "s|^SHARE=.*|SHARE=$T/share|" "$OVERLAY/usr/local/bin/obuntu-greeter" > "$T/greeter-under-test"
chmod +x "$T/greeter-under-test"

PATH="$BIN:/usr/bin:/bin" HOME="$T/home" XDG_RUNTIME_DIR="$T/rt" \
  OSMUND_OWN_GREETER=1 OSMUND_WM_BACKEND=headless TEST_OUT="$T/out" \
  "$T/greeter-under-test"

grep -Fq -- "--backend headless" "$T/out/wm.args"
grep -Fq -- "--run-exec-once" "$T/out/wm.args"
grep -Fq "exec-once = osmund-shell -p $T/share/greeter.qml" "$T/out/greeter.conf"
grep -Fq "TUIGREET:" "$T/out/tui.out"

# --- 2. obuntu-capture color without hyprpicker ---
BIN2="$T/bin2"
mkdir -p "$BIN2" "$T/out2"
cat > "$BIN2/slurp" <<'EOF'
#!/usr/bin/env bash
echo "10,20 1x1"
EOF
cat > "$BIN2/grim" <<'EOF'
#!/usr/bin/env bash
python3 -c 'import sys; sys.stdout.buffer.write(b"P6\n1 1\n255\n\x12\xab\x34")'
EOF
cat > "$BIN2/wl-copy" <<'EOF'
#!/usr/bin/env bash
cat > "$TEST_OUT/clip.txt"
EOF
cat > "$BIN2/notify-send" <<'EOF'
#!/usr/bin/env bash
printf '%s\n' "$*" > "$TEST_OUT/notify.txt"
EOF
chmod +x "$BIN2/slurp" "$BIN2/grim" "$BIN2/wl-copy" "$BIN2/notify-send"

cat > "$T/common.sh" <<'EOF'
obuntu_notify() { notify-send "$@"; }
EOF

PATH="$BIN2:/usr/bin:/bin" HOME="$T/home" XDG_RUNTIME_DIR="$T/rt" \
  OBUNTU_COMMON_SH="$T/common.sh" OSMUND_OWN_SESSION=1 TEST_OUT="$T/out2" \
  "$OVERLAY/usr/local/bin/obuntu-capture" color

[[ "$(cat "$T/out2/clip.txt")" == "#12AB34" ]] || { echo "FAIL: expected #12AB34, got $(cat "$T/out2/clip.txt")"; exit 1; }
grep -Fq "#12AB34" "$T/out2/notify.txt"

# --- 3. obuntu-titlebars native osmund-wm mode without libhyprbars.so ---
XDG_CONFIG_HOME="$T/cfg" HOME="$T/home" OBUNTU_TITLEBARS_PLUGIN="" OSMUND_OWN_SESSION=1 \
  "$OVERLAY/usr/local/bin/obuntu-titlebars" write
tb="$T/cfg/obuntu/titlebars.conf"
grep -Fq "hyprbars {" "$tb"
grep -Fq "enabled = true" "$tb"
! grep -Fq "plugin = /" "$tb"

echo "ok: own greeter (+ tuigreet fallback), hyprpicker-free color picker, and native osmund-wm titlebars"
