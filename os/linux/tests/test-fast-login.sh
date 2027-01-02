#!/usr/bin/env bash
# Regression tests for OSmund fast boot & instant login handoff:
#   1. obuntu-session skips synchronous Python config writers & init-user on repeat logins
#   2. init-user.sh honors the release+keyboard stamp fast-path and --force override
#   3. setup-greeter.sh --autologin / --no-autologin writes valid greetd config
#   4. systemd drop-ins enforce seamless Plymouth->greetd handoff & fast NM wait-online
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OVERLAY="$ROOT/overlay"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

# --- 1. obuntu-session fast-path on repeat login ---
HOME1="$TMP/home1"
BIN1="$TMP/bin1"
LOG1="$TMP/calls.log"
mkdir -p "$HOME1/.config/hypr" "$HOME1/.config/obuntu" "$HOME1/.local/state/obuntu" "$BIN1"
: > "$HOME1/.config/hypr/monitors.conf"
: > "$HOME1/.config/obuntu/titlebars.conf"
: > "$HOME1/.config/obuntu/window-layout.conf"
: > "$HOME1/.config/obuntu/corners.conf"
echo "1.0.0" > "$HOME1/.local/state/obuntu/initialized-version"

for stub in obuntu-display obuntu-titlebars obuntu-window obuntu-theme-set; do
  cat > "$BIN1/$stub" <<EOF
#!/usr/bin/env bash
echo "SYNC_CALL:$stub:\$*" >> "$LOG1"
EOF
  chmod +x "$BIN1/$stub"
done
cat > "$BIN1/mock-compositor" <<EOF
#!/usr/bin/env bash
echo "COMPOSITOR_STARTED:\$*" >> "$LOG1"
EOF
chmod +x "$BIN1/mock-compositor"
cat > "$BIN1/mock-init-user.sh" <<EOF
#!/usr/bin/env bash
echo "INIT_USER_CALLED" >> "$LOG1"
EOF
chmod +x "$BIN1/mock-init-user.sh"
: > "$TMP/mock-session-env.sh"

t0="$(date +%s%3N)"
HOME="$HOME1" XDG_CONFIG_HOME="$HOME1/.config" XDG_STATE_HOME="$HOME1/.local/state" \
  XDG_RUNTIME_DIR="$TMP" PATH="$BIN1:/usr/bin:/bin" \
  OSMUND_SESSION_ENV="$TMP/mock-session-env.sh" \
  OSMUND_INIT_USER="$BIN1/mock-init-user.sh" \
  OSMUND_COMPOSITOR="$BIN1/mock-compositor" \
  bash "$OVERLAY/usr/local/bin/obuntu-session" --test-arg
t1="$(date +%s%3N)"
elapsed_ms=$(( t1 - t0 ))

grep -q '^COMPOSITOR_STARTED:--test-arg$' "$LOG1" || { echo "FAIL: compositor was not exec'd"; exit 1; }
if grep -q '^SYNC_CALL:' "$LOG1"; then
  echo "FAIL: obuntu-session ran slow sync generators on repeat login:"
  cat "$LOG1"
  exit 1
fi
(( elapsed_ms < 1500 )) || { echo "FAIL: obuntu-session fast-path took ${elapsed_ms}ms"; exit 1; }

# --- 1b. an opt-in compositor that cannot start falls back to Hyprland; a logout does not ---
printf '#!/usr/bin/env bash\necho "HYPRLAND_STARTED:$*" >> "%s"\n' "$LOG1" > "$BIN1/Hyprland"
printf '#!/usr/bin/env bash\nexit "${MOCK_RC:-0}"\n' > "$BIN1/failing-compositor"
chmod +x "$BIN1/Hyprland" "$BIN1/failing-compositor"
hyprland_after() {  # compositor, exit code -> prints yes/no
  : > "$LOG1"
  HOME="$HOME1" XDG_CONFIG_HOME="$HOME1/.config" XDG_STATE_HOME="$HOME1/.local/state" \
    XDG_RUNTIME_DIR="$TMP" PATH="$BIN1:/usr/bin:/bin" MOCK_RC="$2" \
    OSMUND_SESSION_ENV="$TMP/mock-session-env.sh" OSMUND_INIT_USER="$BIN1/mock-init-user.sh" \
    OSMUND_COMPOSITOR="$1" \
    bash "$OVERLAY/usr/local/bin/obuntu-session" --test-arg 2>/dev/null || true
  if grep -q '^HYPRLAND_STARTED:--test-arg$' "$LOG1"; then echo yes; else echo no; fi
}
[[ "$(hyprland_after "$BIN1/failing-compositor" 1)" == yes ]] || { echo "FAIL: no fallback after a failed start"; exit 1; }
[[ "$(hyprland_after "$BIN1/not-installed" 0)" == yes ]] || { echo "FAIL: no fallback for a missing compositor"; exit 1; }
[[ "$(hyprland_after "$BIN1/failing-compositor" 0)" == no ]] || { echo "FAIL: clean exit started Hyprland"; exit 1; }
[[ "$(hyprland_after "$BIN1/failing-compositor" 143)" == no ]] || { echo "FAIL: logout started Hyprland"; exit 1; }

# --- 1c. our own session: our shell and our `qs` in it, and nothing of that in the desktop it falls back to ---
mkdir -p "$TMP/own"
printf '#!/usr/bin/env bash\necho "OWN:$*:$OSMUND_SHELL_ENGINE:$(command -v qs)" >> "%s"\nexit "${MOCK_RC:-0}"\n' "$LOG1" > "$BIN1/own-wm"
printf '#!/usr/bin/env bash\necho "HYPRLAND_STARTED:$*:${OSMUND_SHELL_ENGINE:-none}:${OSMUND_OWN_SESSION:-none}:$(command -v qs)" >> "%s"\n' "$LOG1" > "$BIN1/Hyprland"
for f in "$BIN1/qs" "$BIN1/osmund-shell" "$TMP/own/qs"; do printf '#!/bin/sh\n' > "$f"; chmod +x "$f"; done
chmod +x "$BIN1/own-wm"
own_login() {  # window manager, exit code
  : > "$LOG1"
  HOME="$HOME1" XDG_CONFIG_HOME="$HOME1/.config" XDG_STATE_HOME="$HOME1/.local/state" XDG_RUNTIME_DIR="$TMP" PATH="$BIN1:/usr/bin:/bin" MOCK_RC="$2" \
    OSMUND_SESSION_ENV="$TMP/mock-session-env.sh" OSMUND_INIT_USER="$BIN1/mock-init-user.sh" OSMUND_OWN_BIN="$TMP/own" \
    OSMUND_SESSION="$OVERLAY/usr/local/bin/obuntu-session" OSMUND_WM="$1" bash "$OVERLAY/usr/local/bin/osmund-own-session" 2>/dev/null || true
  grep -E '^(OWN|HYPRLAND)' "$LOG1" | tr '\n' ' '
}
args="--backend drm --config auto --run-exec-once"
fallback="HYPRLAND_STARTED::none:none:$BIN1/qs "
[[ "$(own_login "$BIN1/own-wm" 0)" == "OWN:$args:osmund-shell:$TMP/own/qs " ]] || { echo "FAIL: own session: $(own_login "$BIN1/own-wm" 0)"; exit 1; }
[[ "$(own_login "$BIN1/own-wm" 1)" == "OWN:$args:osmund-shell:$TMP/own/qs $fallback" ]] || { echo "FAIL: own session's fallback: $(own_login "$BIN1/own-wm" 1)"; exit 1; }
[[ "$(own_login "$BIN1/gone" 0)" == "$fallback" ]] || { echo "FAIL: own session without its window manager: $(own_login "$BIN1/gone" 0)"; exit 1; }
echo "ok: obuntu-session fast-path (${elapsed_ms}ms, 0 sync generators)"

# --- 2. init-user.sh fast-path stamp & --force ---
HOME2="$TMP/home2"
BIN2="$TMP/bin2"
LOG2="$TMP/init.log"
mkdir -p "$HOME2/.config/hypr" "$HOME2/.local/state/obuntu" "$BIN2"
echo "osmund-test-1" > "$TMP/release"
echo 'XKBLAYOUT="gb"' > "$TMP/keyboard"
: > "$HOME2/.config/hypr/hyprland.conf"
echo "osmund-admiralty" > "$HOME2/.local/state/obuntu/current-theme"

for stub in obuntu-flea-setup xdg-mime obuntu-appimage obuntu-cursor obuntu-apps-setup obuntu-migrate obuntu-theme-set systemctl; do
  cat > "$BIN2/$stub" <<EOF
#!/usr/bin/env bash
echo "CALLED:$stub" >> "$LOG2"
EOF
  chmod +x "$BIN2/$stub"
done

run_init() {
  HOME="$HOME2" XDG_CONFIG_HOME="$HOME2/.config" XDG_STATE_HOME="$HOME2/.local/state" \
    XDG_CACHE_HOME="$HOME2/.cache" XDG_DATA_HOME="$HOME2/.local/share" XDG_RUNTIME_DIR="$TMP" \
    PATH="$BIN2:/usr/bin:/bin" \
    OSMUND_COMMON_SH="$OVERLAY/usr/local/lib/obuntu/sh/common.sh" \
    OSMUND_RELEASE_FILE="$TMP/release" \
    OSMUND_KEYBOARD_FILE="$TMP/keyboard" \
    bash "$OVERLAY/usr/local/lib/obuntu/sh/init-user.sh" "$@"
}

# First run: full init writes stamp
run_init
[[ -f "$HOME2/.local/state/obuntu/init-stamp" ]] || { echo "FAIL: init-stamp not created"; exit 1; }
grep -q '^CALLED:obuntu-flea-setup$' "$LOG2" || { echo "FAIL: first run did not run full init"; exit 1; }

# Second run: stamp matches -> skips heavy tools
: > "$LOG2"
run_init
if grep -q '^CALLED:obuntu-flea-setup$' "$LOG2" || grep -q '^CALLED:xdg-mime$' "$LOG2"; then
  echo "FAIL: second run did not take stamp fast-path"
  cat "$LOG2"
  exit 1
fi
grep -q '^CALLED:obuntu-migrate$' "$LOG2" || { echo "FAIL: fast-path skipped obuntu-migrate"; exit 1; }

# Release bump invalidates stamp -> re-runs full init
echo "osmund-test-2" > "$TMP/release"
: > "$LOG2"
run_init
grep -q '^CALLED:obuntu-flea-setup$' "$LOG2" || { echo "FAIL: release change did not invalidate stamp"; exit 1; }

# --force always re-runs full init
: > "$LOG2"
run_init --force
grep -q '^CALLED:obuntu-flea-setup$' "$LOG2" || { echo "FAIL: --force did not bypass stamp"; exit 1; }
echo "ok: init-user.sh stamp fast-path & invalidation"

# --- 3. setup-greeter.sh --autologin / --no-autologin ---
GREETD_DST="$TMP/greetd/config.toml"
OSMUND_GREETD_SRC="$OVERLAY/usr/share/obuntu/greetd/config.toml" \
  OSMUND_GREETD_DST="$GREETD_DST" \
  bash "$OVERLAY/usr/local/lib/obuntu/sh/setup-greeter.sh" --autologin jordan >/dev/null
grep -q '^\[initial_session\]$' "$GREETD_DST"
grep -q '^command = "/usr/local/bin/obuntu-session"$' "$GREETD_DST"
grep -q '^user = "jordan"$' "$GREETD_DST"
grep -q '^\[default_session\]$' "$GREETD_DST"

OSMUND_GREETD_SRC="$OVERLAY/usr/share/obuntu/greetd/config.toml" \
  OSMUND_GREETD_DST="$GREETD_DST" \
  bash "$OVERLAY/usr/local/lib/obuntu/sh/setup-greeter.sh" --no-autologin >/dev/null
if grep -q '^\[initial_session\]$' "$GREETD_DST"; then
  echo "FAIL: --no-autologin left [initial_session] behind"
  exit 1
fi
echo "ok: setup-greeter.sh --autologin & --no-autologin"

# --- 4. systemd boot/VT1 drop-ins ---
VT1="$OVERLAY/etc/systemd/system/greetd.service.d/10-obuntu-vt1.conf"
grep -q 'plymouth-quit\.service' "$VT1"
grep -q 'plymouth-quit-wait\.service' "$VT1"
grep -q 'StandardOutput=null' "$VT1"
NM="$OVERLAY/etc/systemd/system/NetworkManager-wait-online.service.d/10-osmund-fast-boot.conf"
grep -q -- '--timeout=2' "$NM"
HW="$OVERLAY/etc/systemd/system/obuntu-hardware-tune.service"
grep -q '^Nice=10$' "$HW"
grep -q '^IOSchedulingClass=idle$' "$HW"
echo "ok: systemd fast-boot & seamless VT1 handoff drop-ins"
