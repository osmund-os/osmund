#!/usr/bin/env bash
# Automated tests for obuntu-screensaver styles/JSON status, Screensaver.qml wiring,
# and obuntu-cursor application on both Hyprland and osmund-wm (isolated HOME/XDG).
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
REPO_ROOT="$(cd "${ROOT_DIR}/../.." && pwd)"
SCREENSAVER_SRC="${ROOT_DIR}/overlay/usr/local/bin/obuntu-screensaver"
CURSOR_SRC="${ROOT_DIR}/overlay/usr/local/bin/obuntu-cursor"
COMMON_SH="${ROOT_DIR}/overlay/usr/local/lib/obuntu/sh/common.sh"
SCREENSAVER_QML="${REPO_ROOT}/core/ui/quickshell/overlays/Screensaver.qml"

WORK="$(mktemp -d)"
trap 'rm -rf "${WORK}"' EXIT

pass() { echo "  [PASS] $*"; }
fail() { echo "  [FAIL] $*" >&2; exit 1; }

# 1. Syntax checks
bash -n "$SCREENSAVER_SRC" && pass "obuntu-screensaver bash -n syntax ok" || fail "obuntu-screensaver syntax error"
bash -n "$CURSOR_SRC" && pass "obuntu-cursor bash -n syntax ok" || fail "obuntu-cursor syntax error"

# 2. Isolated environment and shims
mkdir -p "${WORK}/bin" "${WORK}/bin-no-hyprctl" "${WORK}/home" "${WORK}/cfg" "${WORK}/data/icons" "${WORK}/run"

sed "s#^source /usr/local/lib/osmund/sh/common.sh#source ${COMMON_SH}#; s#/tmp/obuntu-awake.active#${WORK}/awake.active#g" \
  "$SCREENSAVER_SRC" > "${WORK}/bin/obuntu-screensaver"
sed "s#^source /usr/local/lib/osmund/sh/common.sh#source ${COMMON_SH}#" \
  "$CURSOR_SRC" > "${WORK}/bin/obuntu-cursor"
chmod +x "${WORK}/bin/obuntu-screensaver" "${WORK}/bin/obuntu-cursor"

QS_LOG="${WORK}/qs.log"
QS_ACTIVE="${WORK}/qs.active"
HYPRCTL_LOG="${WORK}/hyprctl.log"
OSMUND_WM_LOG="${WORK}/osmund-wm.log"
GSETTINGS_LOG="${WORK}/gsettings.log"

cat > "${WORK}/bin/qs" <<EOF
#!/usr/bin/env bash
printf '%s\n' "\$*" >> "${QS_LOG}"
case "\$*" in
  *"ipc call screensaver start"*)
    touch "${QS_ACTIVE}"
    ;;
  *"ipc call screensaver stop"*)
    rm -f "${QS_ACTIVE}"
    ;;
  *"ipc call screensaver isActive"*)
    if [[ -f "${QS_ACTIVE}" ]]; then echo "true"; else echo "false"; fi
    ;;
esac
exit 0
EOF

cat > "${WORK}/bin/hyprctl" <<EOF
#!/usr/bin/env bash
printf '%s\n' "\$*" >> "${HYPRCTL_LOG}"
exit 0
EOF

cat > "${WORK}/bin/osmund-wm" <<EOF
#!/usr/bin/env bash
printf '%s\n' "\$*" >> "${OSMUND_WM_LOG}"
exit 0
EOF

cat > "${WORK}/bin/gsettings" <<EOF
#!/usr/bin/env bash
printf '%s\n' "\$*" >> "${GSETTINGS_LOG}"
exit 0
EOF

cat > "${WORK}/bin/notify-send" <<'EOF'
#!/usr/bin/env bash
exit 0
EOF

cat > "${WORK}/bin/pidof" <<'EOF'
#!/usr/bin/env bash
exit 1
EOF

chmod +x "${WORK}/bin/qs" "${WORK}/bin/hyprctl" "${WORK}/bin/osmund-wm" \
  "${WORK}/bin/gsettings" "${WORK}/bin/notify-send" "${WORK}/bin/pidof"

# Separate bin dir without hyprctl to simulate a pure osmund-wm session
cp "${WORK}/bin/obuntu-cursor" "${WORK}/bin/osmund-wm" "${WORK}/bin/gsettings" \
  "${WORK}/bin/notify-send" "${WORK}/bin-no-hyprctl/"

export HOME="${WORK}/home"
export XDG_CONFIG_HOME="${WORK}/cfg"
export XDG_DATA_HOME="${WORK}/data"
export XDG_RUNTIME_DIR="${WORK}/run"
export PATH="${WORK}/bin:${PATH}"
export OBUNTU_NO_ASK_AI=1
unset WAYLAND_DISPLAY HYPRLAND_INSTANCE_SIGNATURE

echo "=== Screensaver CLI tests ==="

# list
styles_out="$(obuntu-screensaver list)"
expected_styles=$'admiralty\ndover-chalk\nclock\nminimal\nstarfield'
[[ "$styles_out" == "$expected_styles" ]] \
  && pass "obuntu-screensaver list returns all 5 styles in order" \
  || fail "unexpected list output: ${styles_out}"

# default status (no config file)
status_out="$(obuntu-screensaver status)"
[[ "$(printf '%s' "$status_out" | cut -d' ' -f1)" == "off" ]] \
  && [[ "$status_out" == *"admiralty"* ]] \
  && pass "default status is off with admiralty style (${status_out})" \
  || fail "unexpected default status: ${status_out}"

# default status --json
status_json="$(obuntu-screensaver status --json)"
python3 - "$status_json" <<'PY' || fail "default status --json invalid: ${status_json}"
import json, sys
d = json.loads(sys.argv[1])
assert d == {"enabled": False, "running": False, "style": "admiralty"}, d
PY
pass "default status --json matches schema"

# default style query
[[ "$(obuntu-screensaver style)" == "admiralty" ]] \
  && pass "obuntu-screensaver style prints default admiralty" \
  || fail "unexpected default style"

# pick dover-chalk while disabled
: > "$QS_LOG"
picked="$(obuntu-screensaver style dover-chalk)"
[[ "$picked" == "dover-chalk" ]] || fail "style dover-chalk output: ${picked}"
CONF_FILE="${XDG_CONFIG_HOME}/obuntu/screensaver.json"
[[ -f "$CONF_FILE" ]] || fail "screensaver.json not created"
python3 - "$CONF_FILE" <<'PY' || fail "screensaver.json mismatch after style set"
import json, sys
d = json.load(open(sys.argv[1]))
assert d == {"enabled": False, "style": "dover-chalk"}, d
PY
grep -q 'ipc call screensaver setStyle dover-chalk' "$QS_LOG" \
  && pass "style dover-chalk persisted and sent over qs IPC" \
  || fail "qs IPC setStyle not called"

# turn on preserves style
obuntu-screensaver on
python3 - "$CONF_FILE" <<'PY' || fail "obuntu-screensaver on did not preserve style"
import json, sys
d = json.load(open(sys.argv[1]))
assert d == {"enabled": True, "style": "dover-chalk"}, d
PY
pass "obuntu-screensaver on preserves selected style"

# start + running status
obuntu-screensaver start
status_running="$(obuntu-screensaver status)"
[[ "$(printf '%s' "$status_running" | cut -d' ' -f1)" == "on" ]] \
  && [[ "$status_running" == *"running"* ]] \
  && [[ "$status_running" == *"dover-chalk"* ]] \
  && pass "running status reports on running with style (${status_running})" \
  || fail "unexpected running status: ${status_running}"

status_running_json="$(obuntu-screensaver status --json)"
python3 - "$status_running_json" <<'PY' || fail "running status --json invalid: ${status_running_json}"
import json, sys
d = json.loads(sys.argv[1])
assert d == {"enabled": True, "running": True, "style": "dover-chalk"}, d
PY
pass "running status --json reports enabled=true, running=true, style=dover-chalk"

# cycle through all valid styles
for st in admiralty dover-chalk clock minimal starfield; do
  obuntu-screensaver style "$st" >/dev/null
  [[ "$(obuntu-screensaver style)" == "$st" ]] || fail "style round-trip failed for ${st}"
done
pass "all 5 styles round-trip cleanly"

# reject invalid style without clobbering config
if obuntu-screensaver style invalid-theme >/dev/null 2>&1; then
  fail "invalid style should exit non-zero"
fi
[[ "$(obuntu-screensaver style)" == "starfield" ]] \
  && pass "invalid style rejected without altering persisted style" \
  || fail "invalid style altered persisted style"

# turn off stops running screensaver and preserves style
obuntu-screensaver off
python3 - "$CONF_FILE" <<'PY' || fail "obuntu-screensaver off did not preserve style"
import json, sys
d = json.load(open(sys.argv[1]))
assert d == {"enabled": False, "style": "starfield"}, d
PY
[[ ! -f "$QS_ACTIVE" ]] && pass "obuntu-screensaver off stops active screensaver and keeps style" \
  || fail "screensaver still active after off"

# legacy config without style field defaults cleanly to admiralty
printf '{"enabled": true}\n' > "$CONF_FILE"
legacy_json="$(obuntu-screensaver status --json)"
python3 - "$legacy_json" <<'PY' || fail "legacy config fallback failed: ${legacy_json}"
import json, sys
d = json.loads(sys.argv[1])
assert d == {"enabled": True, "running": False, "style": "admiralty"}, d
PY
pass "legacy screensaver.json without style defaults to admiralty"

# reject unknown status flag
if obuntu-screensaver status --bogus >/dev/null 2>&1; then
  fail "status --bogus should exit non-zero"
fi
pass "unknown status flag rejected"

echo "=== Screensaver.qml wiring checks ==="
grep -q 'screensaver.json' "$SCREENSAVER_QML" \
  && grep -q 'FileView' "$SCREENSAVER_QML" \
  && grep -q 'function setStyle' "$SCREENSAVER_QML" \
  && grep -q 'function getStyle' "$SCREENSAVER_QML" \
  && grep -q '"admiralty"' "$SCREENSAVER_QML" \
  && grep -q '"dover-chalk"' "$SCREENSAVER_QML" \
  && grep -q '"clock"' "$SCREENSAVER_QML" \
  && grep -q '"minimal"' "$SCREENSAVER_QML" \
  && grep -q '"starfield"' "$SCREENSAVER_QML" \
  && pass "Screensaver.qml reads screensaver.json, exposes IPC style hooks, and handles all 5 styles" \
  || fail "Screensaver.qml missing expected style wiring"

echo "=== Cursor tests (Hyprland + osmund-wm) ==="

# status should succeed even when no user cursor dirs exist yet
obuntu-cursor status >/dev/null \
  && pass "obuntu-cursor status succeeds cleanly before themes are installed" \
  || fail "obuntu-cursor status failed with empty icons dir"

# Install mock Droplet cursor themes in isolated XDG_DATA_HOME/icons
mkdir -p \
  "${XDG_DATA_HOME}/icons/Obuntu-Cursor-Drop/cursors" \
  "${XDG_DATA_HOME}/icons/Obuntu-Cursor-Drop-Light/cursors"

# A. Hyprland session (hyprctl on PATH, no ~/.config/hypr present)
: > "$HYPRCTL_LOG"
: > "$GSETTINGS_LOG"
WAYLAND_DISPLAY="wayland-1" HYPRLAND_INSTANCE_SIGNATURE="hypr_test" \
  obuntu-cursor set drop-light >/dev/null
WAYLAND_DISPLAY="wayland-1" HYPRLAND_INSTANCE_SIGNATURE="hypr_test" \
  obuntu-cursor size 28 >/dev/null

grep -q '^setcursor Obuntu-Cursor-Drop-Light 28$' "$HYPRCTL_LOG" \
  && pass "Hyprland: hyprctl setcursor called with Obuntu-Cursor-Drop-Light 28" \
  || fail "Hyprland: hyprctl setcursor not recorded: $(cat "$HYPRCTL_LOG")"

grep -q '^Inherits=Obuntu-Cursor-Drop-Light$' "${HOME}/.icons/default/index.theme" \
  && grep -q '^Inherits=Obuntu-Cursor-Drop-Light$' "${XDG_DATA_HOME}/icons/default/index.theme" \
  && pass "XCursor default index.theme updated in both ~/.icons and XDG_DATA_HOME/icons" \
  || fail "XCursor index.theme mismatch"

for gtk_ver in gtk-3.0 gtk-4.0; do
  ini="${XDG_CONFIG_HOME}/${gtk_ver}/settings.ini"
  grep -q '^gtk-cursor-theme-name=Obuntu-Cursor-Drop-Light$' "$ini" \
    && grep -q '^gtk-cursor-theme-size=28$' "$ini" \
    || fail "${gtk_ver}/settings.ini mismatch: $(cat "$ini" 2>/dev/null || true)"
done
pass "GTK 3 and GTK 4 settings.ini updated with cursor theme and size"

grep -q '^env = XCURSOR_THEME,Obuntu-Cursor-Drop-Light$' "${XDG_CONFIG_HOME}/obuntu/current/cursor.conf" \
  && grep -q '^env = XCURSOR_SIZE,28$' "${XDG_CONFIG_HOME}/obuntu/current/cursor.conf" \
  && pass "cursor.conf updated cleanly" \
  || fail "cursor.conf mismatch"

grep -q 'set org.gnome.desktop.interface cursor-theme Obuntu-Cursor-Drop-Light' "$GSETTINGS_LOG" \
  && grep -q 'set org.gnome.desktop.interface cursor-size 28' "$GSETTINGS_LOG" \
  && pass "gsettings cursor-theme and cursor-size updated" \
  || fail "gsettings calls missing"

[[ ! -e "${XDG_CONFIG_HOME}/hypr" && ! -e "${HOME}/.config/hypr" ]] \
  && pass "no Hyprland-only config directory required or created" \
  || fail "unexpected Hyprland-only config directory created"

# B. osmund-wm own-session (osmund_wm_* signature + osmund shell.json appearance)
mkdir -p "${XDG_CONFIG_HOME}/osmund/current"
printf '{"appearance": "dark"}\n' > "${XDG_CONFIG_HOME}/osmund/current/shell.json"
: > "$OSMUND_WM_LOG"
WAYLAND_DISPLAY="wayland-1" HYPRLAND_INSTANCE_SIGNATURE="osmund_wm_42" XDG_CURRENT_DESKTOP="osmund:Hyprland" \
  obuntu-cursor set auto >/dev/null

grep -q '^ctl setcursor Obuntu-Cursor-Drop 28$' "$OSMUND_WM_LOG" \
  && grep -q '^Inherits=Obuntu-Cursor-Drop$' "${HOME}/.icons/default/index.theme" \
  && pass "osmund-wm (osmund_wm_* session): auto mode dark theme invokes osmund-wm ctl setcursor" \
  || fail "osmund-wm own-session apply failed: $(cat "$OSMUND_WM_LOG")"

# C. osmund-wm direct session (light appearance from osmund/current/shell.json, without hyprctl shim)
printf '{"appearance": "light"}\n' > "${XDG_CONFIG_HOME}/osmund/current/shell.json"
: > "$OSMUND_WM_LOG"
PATH_NO_HYPRCTL="${WORK}/bin-no-hyprctl:/usr/bin:/bin"
PATH="$PATH_NO_HYPRCTL" WAYLAND_DISPLAY="wayland-1" HYPRLAND_INSTANCE_SIGNATURE="osmund_wm_99" XDG_CURRENT_DESKTOP="osmund" \
  "${WORK}/bin-no-hyprctl/obuntu-cursor" apply >/dev/null

grep -q '^ctl setcursor Obuntu-Cursor-Drop-Light 28$' "$OSMUND_WM_LOG" \
  && grep -q '^Inherits=Obuntu-Cursor-Drop-Light$' "${HOME}/.icons/default/index.theme" \
  && grep -q '^gtk-cursor-theme-name=Obuntu-Cursor-Drop-Light$' "${XDG_CONFIG_HOME}/gtk-3.0/settings.ini" \
  && grep -q '^gtk-cursor-theme-name=Obuntu-Cursor-Drop-Light$' "${XDG_CONFIG_HOME}/gtk-4.0/settings.ini" \
  && pass "osmund-wm (light appearance): invokes osmund-wm ctl setcursor and updates GTK/XCursor" \
  || fail "osmund-wm direct fallback failed: $(cat "$OSMUND_WM_LOG")"

echo "=== SCREENSAVER AND CURSORS TESTS PASSED ==="
