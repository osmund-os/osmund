#!/usr/bin/env bash
# The home grid's rules in a real shell, off screen: the cases of test-home-grid.mjs, in Quickshell or, with
# OSMUND_QS=/path/to/osmund-shell, in OSmund Shell. Its own runtime folder; it never talks to the running shell.
set -uo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
QS="${OSMUND_QS_BIN:-${OSMUND_QS:-$(command -v quickshell || command -v qs || true)}}"
[ -n "$QS" ] || { echo "SKIP: home grid in a shell needs quickshell"; exit 0; }
IS_OSMUND=0
case "$(basename "$QS")" in osmund-shell*) IS_OSMUND=1 ;; esac
T="$(mktemp -d)"; trap 'rm -rf "${T:?}"' EXIT; chmod 700 "$T"
cp "$HERE/../../../core/ui/quickshell/home/GridModel.js" "$T/GridModel.js"
{ echo ".pragma library"; cat "$HERE/home-grid-cases.js"; } > "$T/Cases.js"
cat > "$T/shell.qml" <<'Q'
import Quickshell
import QtQuick
import "GridModel.js" as G
import "Cases.js" as Cases
ShellRoot { Component.onCompleted: { const bad = Cases.check(G); console.log("home-grid " + (bad.length ? "FAIL\n  " + bad.join("\n  ") : "PASS")); Qt.quit(); } }
Q
run() { env -u WAYLAND_DISPLAY -u DISPLAY XDG_RUNTIME_DIR="$T" HOME="$T" XDG_CONFIG_HOME="$T" XDG_CACHE_HOME="$T" QT_QPA_PLATFORM=offscreen OSMUND_FORM= timeout 30 "$QS" "$@" > "$T/log" 2>&1; }
ok() { if grep -q "$1 PASS" "$T/log"; then echo "PASS: $2 in $(basename "$QS")"; else echo "FAIL: $2 in $(basename "$QS")"; tail -20 "$T/log"; exit 1; fi; }
run $([ "$IS_OSMUND" = 1 ] && printf '%s' '--headless --max-frames 3') -p "$T/shell.qml"
ok "home-grid" "home grid rules"

# Real grids: two screens that share the file
cp -r "$HERE/../../../core/ui/quickshell" "$T/two"
cp "$HERE/home-grid-screens.qml" "$T/two/shell.qml"
mkdir -p "$T/osmund"
echo '{"schema":"osmund.home-grid/v1","phone":{"screens":{"osmund":{"items":[{"key":"t1","kind":"app","id":"a","page":0,"x":0,"y":0,"w":1,"h":1},{"key":"t2","kind":"app","id":"b","page":0,"x":3,"y":2,"w":1,"h":1}]}}}}' > "$T/osmund/home-grid.json"
run $([ "$IS_OSMUND" = 1 ] && printf '%s' '--headless --max-frames 400000000') -p "$T/two/shell.qml"
ok "home-grid screens" "two screens' home grids"
