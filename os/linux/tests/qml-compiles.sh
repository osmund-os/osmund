#!/usr/bin/env bash
# Every QML file must compile in the real Quickshell, used or not: one that doesn't takes down whatever names it,
# and that has been the whole desktop (a parameter called "long", a reserved word). Off screen, in its own
# runtime folder; it never talks to the running shell. Nothing is made from the files, only compiled.
# What only fails because there is no screen for panels here is left out.
set -uo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
UI="${1:-$HERE/../../../core/ui/quickshell}"
QS="${OSMUND_QS_BIN:-$(command -v quickshell || command -v qs || true)}"
[ -n "$QS" ] || { echo "SKIP: compiling the QML needs quickshell"; exit 0; }
T="$(mktemp -d)"; trap 'rm -rf "${T:?}"' EXIT; chmod 700 "$T"
cp -r "$UI" "$T/q"
# The installer's folder is named so that Quickshell knows it; spacedock is a shell of its own
python3 - "$T/q" <<'P'
import json, pathlib, sys
q = pathlib.Path(sys.argv[1])
files = sorted(str(f.relative_to(q)) for f in q.rglob("*.qml") if f.relative_to(q).parts[0] != "spacedock" and f != q / "shell.qml")
assert len(files) > 100, files
folders = sorted({str(pathlib.Path(f).parent) for f in files} - {"."})
(q / "shell.qml").write_text("import QtQuick\nimport Quickshell\n" + "".join(f"import qs.{d.replace('/', '.')}\n" for d in folders) + """
ShellRoot { Component.onCompleted: {
    const all = %s;
    for (const f of all) {
        const c = Qt.createComponent(Qt.resolvedUrl(f));
        if (c.status === Component.Error) for (const line of c.errorString().split("\\n")) if (line) console.log("BAD " + line);
    }
    console.log("DONE " + all.length);
    Qt.quit();
} }
""" % json.dumps(files))
P
env -u WAYLAND_DISPLAY -u DISPLAY XDG_RUNTIME_DIR="$T" HOME="$T" XDG_CONFIG_HOME="$T" XDG_CACHE_HOME="$T" QT_QPA_PLATFORM=offscreen \
    timeout 60 "$QS" -p "$T/q/shell.qml" > "$T/log" 2>&1
N="$(grep -o 'DONE [0-9]*' "$T/log" | head -1 | cut -d' ' -f2)"
[ -n "$N" ] || { echo "FAIL: the QML couldn't be compiled at all"; tail -20 "$T/log"; exit 1; }
BAD="$(grep -o 'BAD .*' "$T/log" | grep -vE 'No PanelWindow backend loaded|Type [A-Za-z0-9_.]+ unavailable' | sed 's|qs:@/qs/||' | sort -u)"
if [ -n "$BAD" ]; then echo "FAIL: QML that doesn't compile"; echo "$BAD"; exit 1; fi
echo "PASS: $N QML files compile"
