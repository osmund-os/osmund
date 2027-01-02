#!/usr/bin/env bash
# A trial of the good part of a damaged screen ends by itself, although it stays in the file (theme/DisplaySafeArea.qml).
# Off screen and in a home of its own; it never talks to the running shell.
set -uo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
QS="${OSMUND_QS_BIN:-$(command -v quickshell || command -v qs || true)}"
[ -n "$QS" ] || { echo "SKIP: the trial of a damaged screen needs quickshell"; exit 0; }
EXTRA_ARGS=()
case "$(basename "$QS")" in osmund-shell*) EXTRA_ARGS=(--headless) ;; esac
T="$(mktemp -d)"; trap 'rm -rf "${T:?}"' EXIT; chmod 700 "$T"
cp -r "$HERE/../../../core/ui/quickshell" "$T/qml"; mkdir -p "$T/home/osmund"
until=$(( $(date +%s) + 6 ))
cat > "$T/home/osmund/display-safe-areas.json" <<J
{"version":2,"displays":[
 {"output":"A","only_trying":true,"trying":{"until":$until,"dead_zones":[{"x":0,"y":0,"width":200,"height":1080}]}},
 {"output":"B","dead_zones":[{"x":0,"y":0,"width":120,"height":1080}],"trying":{"until":1,"dead_zones":[{"x":0,"y":0,"width":700,"height":1080}]}}],
 "monitors":{"A":{"left":90}}}
J
cat > "$T/qml/shell.qml" <<'Q'
import Quickshell
import QtQuick
import qs.theme
ShellRoot {
    id: root
    property var seen: []
    readonly property string now: DisplaySafeArea.insetsFor("A", 1920, 1080).left + " " + DisplaySafeArea.insetsFor("B", 1920, 1080).left
    onNowChanged: root.seen = root.seen.concat([root.now])
    Timer { interval: 9000; running: true; onTriggered: { console.log("trial " + root.seen.join(" | ")); Qt.quit(); } }
}
Q
env -u WAYLAND_DISPLAY -u DISPLAY -u HYPRLAND_INSTANCE_SIGNATURE XDG_RUNTIME_DIR="$T" HOME="$T" XDG_CONFIG_HOME="$T/home" XDG_CACHE_HOME="$T" QT_QPA_PLATFORM=offscreen \
    timeout 40 "$QS" "${EXTRA_ARGS[@]}" -p "$T/qml/shell.qml" > "$T/log" 2>&1
# The trial, then the older program's margin again; an old trial left in the file never counts
if grep -qE "trial (0 0 \| )?200 120 \| 90 120$" "$T/log"; then echo "PASS: a trial ends by itself"; else echo "FAIL: a trial ends by itself"; grep -E "trial|rror" "$T/log" | tail; exit 1; fi
