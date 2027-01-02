#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Runs the real camera app (core/ui/quickshell/panels/PhoneCamera.qml) in osmund-shell, without a screen, with the real
# osmund-camera showing one saved frame. Uses its own folders: no camera, no files of yours.
#   test-phone-camera.sh <osmund-shell binary> <osmund-camera binary> [frame]
# With "frame", the live picture goes into one file (--live-file), and a second program reads that file by the rules in
# os/mobile/camera/INTERFACE.md. The shell needn't be able to show it: "stale" and
# the size it covers are pretended.
set -euo pipefail
shell="$(realpath "${1:?osmund-shell binary}")" camera="$(realpath "${2:?osmund-camera binary}")" way="${3:-png}"
here="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
d="$(mktemp -d)"
pid=
finish() { if [[ -n "$pid" ]]; then kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true; fi; rm -rf "$d"; }
trap finish EXIT
cp -r "$here/core/ui/quickshell" "$d/shell"; cp "$here/os/mobile/tests/CameraTest.qml" "$d/shell/"
if [[ $way == frame ]]; then
  sed -i -e 's/^            id: picture$/&; property bool stale: cam.testStale; property int pixelWidth: cam.testWide; property int pixelHeight: cam.testHigh/' -e 's/^    signal closeRequested()$/&; property bool testStale: false; property int testWide: 0; property int testHigh: 0/' \
    "$d/shell/panels/PhoneCamera.qml"
  [[ $(grep -c testStale "$d/shell/panels/PhoneCamera.qml") == 2 ]]
fi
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
env -i PATH=/usr/bin:/bin HOME="$d/home" XDG_RUNTIME_DIR="$d/run" LANG=C.UTF-8 OSMUND_FORM=phone OSMUND_CAMERA_LIVE="$way" OSMUND_CAMERA_HELPER="$d/helper" CAMERA_TEST_DIR="$d" \
  "$shell" --headless --width 480 --height 1040 --enable-processes -p "$d/shell/CameraTest.qml" > "$d/log" 2>&1 &
pid=$!
if [[ $way == frame ]]; then
  python3 -I - "$d/run/osmund-camera.frame" "$d/result" > "$d/reader" 2>&1 <<'P' &
import os, stat, struct, sys, time
path, result = sys.argv[1:]
def ended():
    try: return "\nend\n" in open(result).read()
    except OSError: return False
def header(f):
    b = os.pread(f, 64, 0)
    assert len(b) == 64 and b[:8] == b"OSFRAME1" and not any(b[36:]), b
    return struct.unpack_from("<4IQI", b, 8)
f, last, seen, late, inode, sizes = None, 0, 0, 0, None, set()
while not ended():
    time.sleep(0.01)
    if f is None:
        if not os.path.exists(path): continue
        s = os.lstat(path)
        assert stat.S_ISREG(s.st_mode) and s.st_mode & 0o7777 == 0o600, oct(s.st_mode)
        f, inode = os.open(path, os.O_RDONLY | os.O_NOFOLLOW), s.st_ino
    w, h, row, kind, n, at = header(f)
    if n in (0, last): continue
    assert (w, h) in ((142, 188), (300, 400)) and (row, kind) == (w * 4, 0) and at >= 64, (w, h, row, kind, at)
    p = os.pread(f, row * h, at)
    if header(f)[4] - n not in (0, 1): late += 1; continue
    # The test's picture is grey, two shades in turn (the frame's low bits differ)
    assert len(p) == row * h and all(max(p[c::4]) - min(p[c::4]) < 12 for c in range(3)), (n, p[:8])
    last, seen = n, seen + 1
    sizes.add((w, h))
time.sleep(0.5)
assert os.lstat(path).st_ino == inode, "another file"
assert header(f)[4] == 0 and not any(os.pread(f, 1 << 24, 64)), "a picture left in memory"
assert seen > 100 and len(sizes) == 2, (seen, sizes)
print(f"reader: {seen} live pictures, all right; {late} too late; none left behind")
P
  reader=$!
fi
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
if [[ $way == frame ]]; then wait "$reader" || bad=1; tail -3 "$d/reader"; fi
[[ $bad == 0 ]] && echo "OK: the camera app ($way)"
exit $bad
