#!/usr/bin/env bash
# Offline unit test verifying apply-branding.sh SHA-256 stamp fast-path:
#   - First run invokes cursor build, update-initramfs, and update-grub once.
#   - Second run with unchanged inputs skips all 3 heavy steps (0 redundant writes).
#   - Changing a Plymouth watermark invalidates ONLY initramfs (not cursor or grub).
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
SCRIPT="$ROOT/overlay/usr/local/lib/obuntu/sh/apply-branding.sh"
bash -n "$SCRIPT"

T="$(mktemp -d)"
trap 'rm -rf "$T"' EXIT

mkdir -p "$T/brand" "$T/ply" "$T/spinner" "$T/icons/hicolor" "$T/pixmaps" "$T/state" "$T/cursor-state" "$T/boot/grub" "$T/bin" "$T/applications"
printf '[Desktop Entry]\nType=Application\nName=Obuntu AI\nGenericName=AI coding threads\nExec=obuntu-ai-studio\n' > "$T/applications/obuntu-ai-studio.desktop"
printf '<svg/>' > "$T/brand/obuntu-logo.svg"
printf '<svg/>' > "$T/brand/obuntu-mark-white.svg"
printf '<svg/>' > "$T/brand/obuntu-mark-dark.svg"
printf 'png512' > "$T/brand/obuntu-logo-512.png"
printf 'png128' > "$T/brand/obuntu-logo-128.png"
printf '<svg/>' > "$T/brand/osmund-logo.svg"
printf 'png512' > "$T/brand/osmund-logo-512.png"
printf 'png128' > "$T/brand/osmund-logo-128.png"
printf '[Plymouth Theme]\n' > "$T/ply/obuntu.plymouth"
printf 'wm-v1' > "$T/ply/watermark.png"
printf 'spin' > "$T/spinner/throbber-0001.png"
printf 'kernel' > "$T/boot/vmlinuz-7.3.0-generic"
printf 'GRUB_CMDLINE_LINUX_DEFAULT="quiet splash"\n' > "$T/50-obuntu-splash.cfg"

LOG="$T/calls.log"
cat > "$T/cursor.py" <<EOF
import os, sys
open("$LOG", "a").write("cursor\n")
os.makedirs("$T/icons/Obuntu-Cursor-Drop", exist_ok=True)
EOF
for tool in update-initramfs update-grub gtk-update-icon-cache; do
  cat > "$T/bin/$tool" <<EOF
#!/usr/bin/env bash
printf '%s\n' "$tool" >> "$LOG"
EOF
  chmod +x "$T/bin/$tool"
done

run_apply() {
  PATH="$T/bin:$PATH" \
  OSMUND_BRAND_DIR="$T/brand" \
  OSMUND_PLYMOUTH_DIR="$T/ply" \
  OSMUND_SPINNER_DIR="$T/spinner" \
  OSMUND_ICONS_ROOT="$T/icons" \
  OSMUND_PIXMAPS_DIR="$T/pixmaps" \
  OSMUND_BRAND_STATE_DIR="$T/state" \
  OSMUND_CURSOR_SCRIPT="$T/cursor.py" \
  OSMUND_CURSOR_STATE_DIR="$T/cursor-state" \
  OSMUND_GRUB_SPLASH_CFG="$T/50-obuntu-splash.cfg" \
  OSMUND_BOOT_DIR="$T/boot" \
  OSMUND_APPLICATIONS_DIR="$T/applications" \
  OSMUND_SKIP_ALTERNATIVES=1 \
    bash "$SCRIPT" "$@" >/dev/null
}

# 1. First run: runs all 4 steps once
run_apply
[[ "$(grep -c '^cursor$' "$LOG")" -eq 1 ]]
[[ "$(grep -c '^update-initramfs$' "$LOG")" -eq 1 ]]
[[ "$(grep -c '^update-grub$' "$LOG")" -eq 1 ]]
[[ "$(grep -c '^gtk-update-icon-cache$' "$LOG")" -eq 1 ]]

# 2. Second run (unchanged): skips ALL heavy steps
: > "$LOG"
run_apply
[[ ! -s "$LOG" ]] || { echo "FAIL: second unchanged run executed heavy steps: $(cat "$LOG")" >&2; exit 1; }

# 3. Updating watermark.png triggers ONLY update-initramfs
printf 'wm-v2' > "$T/ply/watermark.png"
run_apply
[[ "$(grep -c '^update-initramfs$' "$LOG")" -eq 1 ]]
[[ "$(grep -c '^cursor$' "$LOG")" -eq 0 ]]
[[ "$(grep -c '^update-grub$' "$LOG")" -eq 0 ]]

grep -qx 'Name=OSmund AI' "$T/applications/obuntu-ai-studio.desktop"
grep -qx 'GenericName=OSmund AI coding threads' "$T/applications/obuntu-ai-studio.desktop"
grep -qx 'Exec=obuntu-ai-studio' "$T/applications/obuntu-ai-studio.desktop"

echo "ok: apply-branding.sh SHA-256 stamp fast-path verified"
