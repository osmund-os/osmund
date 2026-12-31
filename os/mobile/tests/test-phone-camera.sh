#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Runs the real camera app (core/ui/quickshell/panels/PhoneCamera.qml) in osmund-shell, without a screen, with the real
# osmund-camera showing one saved frame. Uses its own folders: no camera, no files of yours.
#   test-phone-camera.sh <osmund-shell binary> <osmund-camera binary>
set -euo pipefail
shell="$(realpath "${1:?osmund-shell binary}")" camera="$(realpath "${2:?osmund-camera binary}")"
here="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
d="$(mktemp -d)"
pid=
finish() { if [[ -n "$pid" ]]; then kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true; fi; rm -rf "$d"; }
trap finish EXIT
cp -r "$here/core/ui/quickshell" "$d/shell"; cp "$here/os/mobile/tests/CameraTest.qml" "$d/shell/"
mkdir -p "$d/home" "$d/run" "$d/photos"; chmod 700 "$d/run"
# One dim grey frame as the sensor packs it: 504x376, ten bits
head -c $((640 * 376)) /dev/zero | tr '\0' '\060' > "$d/frame.raw"
cat > "$d/helper" <<H
#!/bin/sh
world=\$(cat "$d/world")
case "\$1:\$world" in
list:none) echo '{"ok":true,"camera_allowed":true,"lenses":[{"lens":"0.7x","ready":false}],"error":null}' ;;
list:off) echo '{"ok":true,"camera_allowed":false,"lenses":[{"lens":"0.7x","ready":true}],"error":null}' ;;
list:*) echo '{"ok":true,"camera_allowed":true,"lenses":[{"lens":"0.7x","ready":true}],"error":null}' ;;
serve:broken) echo '{"event":"error","message":"The sensor doesn'"'"'t answer","stopped":true}'; exit 1 ;;
serve:dies) echo '{"event":"ready","lens":"0.7x"}'; exit 1 ;;
serve:works) exec "$camera" "\$@" --from "$d/frame.raw" --size 504x376 --photos "$d/photos" ;;
tell:*) exec "$camera" "\$@" ;;
*) echo "unexpected: \$*" >> "$d/result"; exit 1 ;;
esac
H
chmod +x "$d/helper"
env -i PATH=/usr/bin:/bin HOME="$d/home" XDG_RUNTIME_DIR="$d/run" LANG=C.UTF-8 OSMUND_FORM=phone OSMUND_CAMERA_HELPER="$d/helper" CAMERA_TEST_DIR="$d" \
  "$shell" --headless --width 480 --height 1040 --enable-processes -p "$d/shell/CameraTest.qml" > "$d/log" 2>&1 &
pid=$!
for _ in $(seq 100); do sleep 1; if grep -qx end "$d/result" 2>/dev/null; then break; fi; done
cat "$d/result" 2>/dev/null || { tail -20 "$d/log"; exit 1; }
sleep 1
bad=0
grep -qx end "$d/result" && ! grep -qE "FAIL|unexpected" "$d/result" || bad=1
# What it said it saved is there, whole; and nothing is left behind
[[ $(find "$d/photos" -name 'IMG_*.jpg' -size +1k | wc -l) == 2 ]] || { echo "FAIL two photos"; bad=1; }
[[ $(find "$d/photos" -name 'VID_*.avi' -size +10k | wc -l) == 2 ]] || { echo "FAIL two videos, the one cut short too"; bad=1; }
for v in "$d"/photos/*.avi; do grep -qa idx1 "$v" || { echo "FAIL $v isn't finished"; bad=1; }; done
[[ -z $(find "$d/run/osmund-camera" -type f -o -type s) ]] || { echo "FAIL left behind:"; ls "$d/run/osmund-camera"; bad=1; }
[[ $bad == 0 ]] && echo "OK: the camera app"
exit $bad
