#!/usr/bin/env bash
# Section 3 (#212) side-by-side visual screenshot parity harness:
# Captures real Wayland screenshots via grim on headless osmund-wm across
# 100% (1.0), 125% (1.25), and 150% (1.5) scaling in both dark (osmund-admiralty)
# and light (osmund-dover-chalk) themes for both osmund-shell and quickshell.
#
# Usage:
#   bash os/linux/tests/own-desktop-screenshot-parity.sh [OUT_DIR]
# Runs in an isolated temp XDG_RUNTIME_DIR and HOME; never touches the live desktop.
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
QML="$HERE/../../../core/ui/quickshell/shell.qml"
WM_BIN="${OSMUND_WM_BIN:-/usr/bin/osmund-wm}"
OS_SHELL_BIN="${OSMUND_SHELL_BIN:-/usr/bin/osmund-shell}"
QS_BIN="${QUICKSHELL_BIN:-/usr/bin/quickshell}"
QS_IPC_BIN="${QS_IPC_BIN:-/usr/bin/qs}"

for bin in "$WM_BIN" "$OS_SHELL_BIN" "$QS_BIN" grim python3; do
  if ! command -v "$bin" >/dev/null 2>&1; then
    echo "SKIP: screenshot parity needs $bin"
    exit 0
  fi
done
[ -x "$QS_IPC_BIN" ] || QS_IPC_BIN="$QS_BIN"

OUT="${1:-$(mktemp -d /tmp/osmund-screenshot-parity.XXXXXX)}"
mkdir -p "$OUT"
SCALES="${PARITY_SCALES:-1.0 1.25 1.5}"
THEMES="${PARITY_THEMES:-dark light}"
PAGES="${PARITY_PAGES:-desktop launcher panel notifications appgrid shortcuts}"

capture_combo() {
  local scale="$1" theme="$2" shell_label="$3" shell_bin="$4" ipc_bin="$5"
  local tmp rt home wmpid spid w ready page target
  tmp="$(mktemp -d)"
  rt="$tmp/rt"
  home="$tmp/home"
  mkdir -p "$rt" "$home/.config/hypr" "$home/.config/osmund/current" "$home/.config/obuntu/current"
  chmod 700 "$rt"
  : > "$home/.config/hypr/hyprland.conf"
  printf '%s\n' "$theme" > "$home/.config/osmund/look"
  python3 - "$HERE/../../../core/themes/manifest.json" "$theme" "$home/.config/osmund/current/shell.json" "$home/.config/obuntu/current/shell.json" <<'PY'
import json, pathlib, sys
manifest = json.loads(pathlib.Path(sys.argv[1]).read_text(encoding="utf-8"))
want = "osmund-dover-chalk" if sys.argv[2] == "light" else "osmund-admiralty"
entry = manifest.get("themes", {}).get(want) or {"id": want, "appearance": sys.argv[2], "colors": {}}
payload = json.dumps({
    "id": entry["id"],
    "appearance": entry.get("appearance", sys.argv[2]),
    "colors": entry.get("colors", {}),
})
for dst in sys.argv[3:]:
    pathlib.Path(dst).write_text(payload, encoding="utf-8")
PY

  env -u WAYLAND_DISPLAY -u DISPLAY -u HYPRLAND_INSTANCE_SIGNATURE \
    XDG_RUNTIME_DIR="$rt" HOME="$home" XDG_CONFIG_HOME="$home/.config" \
    "$WM_BIN" --backend headless --width 1920 --height 1200 --scale "$scale" --config auto \
    >"$tmp/wm.log" 2>&1 &
  wmpid=$!

  cleanup_combo() {
    kill "${spid:-}" 2>/dev/null || true
    kill "${wmpid:-}" 2>/dev/null || true
    wait "${spid:-}" 2>/dev/null || true
    wait "${wmpid:-}" 2>/dev/null || true
    rm -rf "${tmp:?}"
  }

  w=""
  for _ in $(seq 80); do
    w="$(find "$rt" -maxdepth 1 -name 'wayland-?' -printf '%f\n' -quit)"
    [ -n "$w" ] && break
    sleep 0.1
  done
  if [ -z "$w" ]; then
    echo "FAIL: osmund-wm failed to start at scale=$scale theme=$theme" >&2
    tail -n 15 "$tmp/wm.log" >&2 || true
    cleanup_combo
    return 1
  fi
  local sig
  sig="$(ls "$rt/hypr" 2>/dev/null | head -n 1 || true)"

  env -u DISPLAY XDG_RUNTIME_DIR="$rt" HOME="$home" XDG_CONFIG_HOME="$home/.config" \
    WAYLAND_DISPLAY="$w" HYPRLAND_INSTANCE_SIGNATURE="$sig" \
    OSMUND_SHELL_DISPLAY=direct QT_QPA_PLATFORM=wayland \
    "$shell_bin" -p "$QML" >"$tmp/shell.log" 2>&1 &
  spid=$!

  ready=""
  for _ in $(seq 120); do
    kill -0 "$spid" 2>/dev/null || { echo "FAIL: $shell_label exited early (scale=$scale theme=$theme)" >&2; tail -n 15 "$tmp/shell.log" >&2 || true; cleanup_combo; return 1; }
    ready="$(env -u DISPLAY XDG_RUNTIME_DIR="$rt" HOME="$home" WAYLAND_DISPLAY="$w" \
      timeout 10 "$ipc_bin" ipc -p "$QML" call shell ready 2>/dev/null | tail -n 1 | tr -d '[:space:]' || true)"
    [ "$ready" = true ] && break
    sleep 0.1
  done
  if [ "$ready" != true ]; then
    echo "FAIL: $shell_label never ready (scale=$scale theme=$theme)" >&2
    tail -n 15 "$tmp/shell.log" >&2 || true
    cleanup_combo
    return 1
  fi
  sleep 0.4

  for page in $PAGES; do
    if [ "$page" != "desktop" ]; then
      case "$page" in
        launcher)      env -u DISPLAY XDG_RUNTIME_DIR="$rt" HOME="$home" WAYLAND_DISPLAY="$w" timeout 10 "$ipc_bin" ipc -p "$QML" call launcher open root >/dev/null 2>&1 || true ;;
        panel)         env -u DISPLAY XDG_RUNTIME_DIR="$rt" HOME="$home" WAYLAND_DISPLAY="$w" timeout 10 "$ipc_bin" ipc -p "$QML" call panel open wifi >/dev/null 2>&1 || true ;;
        appgrid)       env -u DISPLAY XDG_RUNTIME_DIR="$rt" HOME="$home" WAYLAND_DISPLAY="$w" timeout 10 "$ipc_bin" ipc -p "$QML" call appgrid toggle >/dev/null 2>&1 || true ;;
        *)             env -u DISPLAY XDG_RUNTIME_DIR="$rt" HOME="$home" WAYLAND_DISPLAY="$w" timeout 10 "$ipc_bin" ipc -p "$QML" call "$page" open >/dev/null 2>&1 || \
                       env -u DISPLAY XDG_RUNTIME_DIR="$rt" HOME="$home" WAYLAND_DISPLAY="$w" timeout 10 "$ipc_bin" ipc -p "$QML" call "$page" toggle >/dev/null 2>&1 || true ;;
      esac
      sleep 0.5
    fi
    local png="$OUT/${scale}_${theme}_${page}_${shell_label}.png"
    env -u DISPLAY XDG_RUNTIME_DIR="$rt" WAYLAND_DISPLAY="$w" grim "$png"
    if [ "$page" != "desktop" ]; then
      env -u DISPLAY XDG_RUNTIME_DIR="$rt" HOME="$home" WAYLAND_DISPLAY="$w" \
        timeout 10 "$ipc_bin" ipc -p "$QML" call "$page" close >/dev/null 2>&1 || \
        env -u DISPLAY XDG_RUNTIME_DIR="$rt" HOME="$home" WAYLAND_DISPLAY="$w" \
        timeout 10 "$ipc_bin" ipc -p "$QML" call "$page" toggle >/dev/null 2>&1 || true
      sleep 0.2
    fi
  done

  cleanup_combo
}

for scale in $SCALES; do
  for theme in $THEMES; do
    echo "=== Capturing scale=$scale theme=$theme (osmund-shell vs quickshell) ==="
    capture_combo "$scale" "$theme" "osmund-shell" "$OS_SHELL_BIN" "$OS_SHELL_BIN"
    capture_combo "$scale" "$theme" "quickshell" "$QS_BIN" "$QS_IPC_BIN"
  done
done

python3 - "$OUT" "$SCALES" "$THEMES" "$PAGES" <<'PY'
import pathlib, struct, sys, zlib

out = pathlib.Path(sys.argv[1])
scales = sys.argv[2].split()
themes = sys.argv[3].split()
pages = sys.argv[4].split()

def inspect_png(p: pathlib.Path):
    data = p.read_bytes()
    assert data[:8] == b"\x89PNG\r\n\x1a\n", f"{p.name}: not a PNG"
    w, h = struct.unpack(">II", data[16:24])
    # Collect IDAT and check that the image is not a single flat colour
    pos = 8
    idat = bytearray()
    while pos < len(data):
        ln = struct.unpack(">I", data[pos:pos+4])[0]
        ctype = data[pos+4:pos+8]
        if ctype == b"IDAT":
            idat.extend(data[pos+8:pos+8+ln])
        elif ctype == b"IEND":
            break
        pos += 12 + ln
    raw = zlib.decompress(bytes(idat))
    sample = raw[:min(len(raw), 65536)]
    uniq = len(set(sample))
    return w, h, len(data), uniq, data

failures = []
total = 0
bytes_by = {}
for scale in scales:
    for theme in themes:
        for page in pages:
            total += 1
            p_os = out / f"{scale}_{theme}_{page}_osmund-shell.png"
            p_qs = out / f"{scale}_{theme}_{page}_quickshell.png"
            if not p_os.exists() or not p_qs.exists():
                failures.append(f"missing pair for {scale} {theme} {page}")
                continue
            w1, h1, s1, u1, d1 = inspect_png(p_os)
            w2, h2, s2, u2, d2 = inspect_png(p_qs)
            bytes_by[(scale, theme, page, "osmund")] = d1
            bytes_by[(scale, theme, page, "qs")] = d2
            status = "OK"
            if (w1, h1) != (w2, h2) or w1 < 640 or h1 < 480:
                status = "DIM_MISMATCH"
                failures.append(f"{scale} {theme} {page}: dims {w1}x{h1} vs {w2}x{h2}")
            elif u1 < 3 or u2 < 3:
                status = "BLANK"
                failures.append(f"{scale} {theme} {page}: blank frame (uniq {u1} vs {u2})")
            print(f"{status:4s} scale={scale:4s} theme={theme:5s} page={page:13s} osmund={w1}x{h1}({s1//1024:3d}K,u={u1:3d}) qs={w2}x{h2}({s2//1024:3d}K,u={u2:3d})")

# Verify overlays genuinely rendered (differ from desktop) and light differs from dark
for scale in scales:
    for sh in ("osmund", "qs"):
        if "dark" in themes and "light" in themes:
            if bytes_by.get((scale, "dark", "desktop", sh)) == bytes_by.get((scale, "light", "desktop", sh)):
                failures.append(f"{scale} {sh}: light desktop identical to dark desktop")
        for theme in themes:
            desk = bytes_by.get((scale, theme, "desktop", sh))
            for page in pages:
                if page != "desktop" and bytes_by.get((scale, theme, page, sh)) == desk:
                    failures.append(f"{scale} {theme} {sh}: page '{page}' identical to desktop (did not open)")

print(f"\nCaptured {total} side-by-side pairs ({total*2} PNGs) in {out}")
if failures:
    print("FAILURES:\n  " + "\n  ".join(failures), file=sys.stderr)
    sys.exit(1)
print("PASS: all side-by-side screenshot pairs valid, non-blank, distinct per page & theme across 100%/125%/150% light & dark")
PY
