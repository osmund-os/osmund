#!/usr/bin/env bash
# Apply OSmund branding: icon, boot splash (Plymouth) and quiet-splash kernel args.
# Never touches /etc/os-release, lsb-release, base-files or GRUB_DISTRIBUTOR, so scanners
# (Qualys, CE+) still see genuine Ubuntu and the signed shim keeps finding /EFI/ubuntu.
#
# Uses SHA-256 stamps under /var/lib/osmund/ so unchanged osmund-desktop upgrades skip
# redundant cursor rebuilds, multi-kernel dracut/initramfs writes (~500 MiB), and
# update-grub scans (~100x faster upgrades & dramatically lower SSD write wear).
# Pass --force to unconditionally rebuild all stamped assets.
set -euo pipefail

FORCE=0
[[ "${1:-}" == "--force" ]] && FORCE=1

BRAND="${OSMUND_BRAND_DIR:-/usr/share/osmund/branding}"
THEME_DIR="${OSMUND_PLYMOUTH_DIR:-/usr/share/plymouth/themes/obuntu}"
ICONS_ROOT="${OSMUND_ICONS_ROOT:-/usr/share/icons}"
PIXMAPS_DIR="${OSMUND_PIXMAPS_DIR:-/usr/share/pixmaps}"
STATE_DIR="${OSMUND_BRAND_STATE_DIR:-/var/lib/osmund}"
CURSOR_SCRIPT="${OSMUND_CURSOR_SCRIPT:-/usr/local/lib/osmund/desktop/build-obuntu-cursor.py}"
GRUB_SPLASH_CFG="${OSMUND_GRUB_SPLASH_CFG:-/etc/default/grub.d/50-obuntu-splash.cfg}"
BOOT_DIR="${OSMUND_BOOT_DIR:-/boot}"

mkdir -p "$STATE_DIR"

install_if_changed() {
  local src="$1" dst="$2"
  [[ -f "$src" ]] || return 1
  if [[ -f "$dst" ]] && cmp -s "$src" "$dst"; then
    return 0
  fi
  install -Dm0644 "$src" "$dst"
}

hash_files() {
  local existing=() p
  for p in "$@"; do
    [[ -f "$p" ]] && existing+=("$p")
  done
  if (( ${#existing[@]} == 0 )); then
    printf 'empty\n'
  else
    sha256sum "${existing[@]}" | sha256sum | awk '{print $1}'
  fi
}

stamp_matches() {
  local stamp_file="$1" want="$2"
  [[ "$FORCE" -eq 0 && -f "$stamp_file" && "$(cat "$stamp_file" 2>/dev/null)" == "$want" ]]
}

icon_changed=0
for pair in \
  "$BRAND/obuntu-logo.svg:$ICONS_ROOT/hicolor/scalable/apps/obuntu.svg" \
  "$BRAND/obuntu-mark-white.svg:$ICONS_ROOT/hicolor/scalable/apps/obuntu-light.svg" \
  "$BRAND/obuntu-mark-dark.svg:$ICONS_ROOT/hicolor/scalable/apps/obuntu-dark.svg" \
  "$BRAND/obuntu-logo-512.png:$ICONS_ROOT/hicolor/512x512/apps/obuntu.png" \
  "$BRAND/obuntu-logo-128.png:$ICONS_ROOT/hicolor/128x128/apps/obuntu.png" \
  "$BRAND/obuntu-logo-512.png:$PIXMAPS_DIR/obuntu-logo.png"; do
  src="${pair%%:*}"; dst="${pair#*:}"
  if [[ -f "$src" ]] && { [[ ! -f "$dst" ]] || ! cmp -s "$src" "$dst"; }; then
    install -Dm0644 "$src" "$dst"
    icon_changed=1
  fi
done
# Canonical OSmund icon names (same OSmund Ring + Scarlet Arc mark)
for pair in \
  "$BRAND/osmund-logo.svg:$BRAND/obuntu-logo.svg:$ICONS_ROOT/hicolor/scalable/apps/osmund.svg" \
  "$BRAND/osmund-logo-dark.svg::$ICONS_ROOT/hicolor/scalable/apps/osmund-dark.svg" \
  "$BRAND/osmund-logo-light.svg::$ICONS_ROOT/hicolor/scalable/apps/osmund-light.svg" \
  "$BRAND/osmund-logo-512.png:$BRAND/obuntu-logo-512.png:$ICONS_ROOT/hicolor/512x512/apps/osmund.png" \
  "$BRAND/osmund-logo-128.png:$BRAND/obuntu-logo-128.png:$ICONS_ROOT/hicolor/128x128/apps/osmund.png" \
  "$BRAND/osmund-logo-512.png:$BRAND/obuntu-logo-512.png:$PIXMAPS_DIR/osmund-logo.png"; do
  primary="${pair%%:*}"; rest="${pair#*:}"
  fallback="${rest%%:*}"; dst="${rest#*:}"
  src=""
  if [[ -f "$primary" ]]; then
    src="$primary"
  elif [[ -n "$fallback" && -f "$fallback" ]]; then
    src="$fallback"
  fi
  if [[ -n "$src" ]] && { [[ ! -f "$dst" ]] || ! cmp -s "$src" "$dst"; }; then
    install -Dm0644 "$src" "$dst"
    icon_changed=1
  fi
done
if [[ "$icon_changed" -eq 1 || "$FORCE" -eq 1 ]]; then
  gtk-update-icon-cache -q "$ICONS_ROOT/hicolor" 2>/dev/null || true
fi

# Build ONLY the default Obuntu open-tip Droplet cursor set (~3 MB, zero bibata bloat by default).
# Users can fetch White, Black or Cobalt on demand anytime via `obuntu-cursor` (Appearance -> Cursor).
if [[ -f "$CURSOR_SCRIPT" ]]; then
  cursor_stamp="$STATE_DIR/branding-cursor.sha256"
  cursor_hash="$(hash_files "$CURSOR_SCRIPT")"
  if ! stamp_matches "$cursor_stamp" "$cursor_hash" || [[ ! -d "$ICONS_ROOT/Obuntu-Cursor-Drop" ]]; then
    PYTHONDONTWRITEBYTECODE=1 python3 "$CURSOR_SCRIPT" \
      --out-base "$ICONS_ROOT" \
      --variant drop
    printf '%s\n' "$cursor_hash" > "$cursor_stamp"
  fi
  # /usr/share/icons/default/index.theme is an alternatives symlink that may
  # point at another theme's cursor.theme (e.g. Adwaita's): never write through
  # it. Register our own file as the x-cursor-theme alternative instead.
  mkdir -p "$ICONS_ROOT/default" "${OSMUND_CURSOR_STATE_DIR:-/usr/share/osmund/cursor}"
  cursor_idx="${OSMUND_CURSOR_STATE_DIR:-/usr/share/osmund/cursor}/index.theme"
  printf '[Icon Theme]\nName=Default\nComment=OSmund Default Cursor Theme\nInherits=Obuntu-Cursor-Drop\n' > "$cursor_idx"
  if [[ "${OSMUND_SKIP_ALTERNATIVES:-0}" != "1" ]] && command -v update-alternatives >/dev/null 2>&1; then
    update-alternatives --install "$ICONS_ROOT/default/index.theme" x-cursor-theme \
      "$cursor_idx" 210 >/dev/null 2>&1 || true
    update-alternatives --set x-cursor-theme "$cursor_idx" >/dev/null 2>&1 || true
  fi
fi

# Boot splash: reuse Ubuntu's stock two-step spinner assets (throbber, LUKS lock/entry/bullet),
# with our mark as the watermark. -n keeps our watermark.png.
SPINNER_DIR="${OSMUND_SPINNER_DIR:-/usr/share/plymouth/themes/spinner}"
if [[ -d "$SPINNER_DIR" && -f "$THEME_DIR/obuntu.plymouth" ]]; then
  cp -n "$SPINNER_DIR"/*.png "$THEME_DIR/" 2>/dev/null || true
  if [[ "${OSMUND_SKIP_ALTERNATIVES:-0}" != "1" ]] && command -v update-alternatives >/dev/null 2>&1; then
    update-alternatives --install /usr/share/plymouth/themes/default.plymouth default.plymouth \
      "$THEME_DIR/obuntu.plymouth" 200 >/dev/null
    update-alternatives --set default.plymouth "$THEME_DIR/obuntu.plymouth" >/dev/null
  fi
  ply_stamp="$STATE_DIR/branding-plymouth.sha256"
  ply_hash="$(hash_files "$THEME_DIR/obuntu.plymouth" "$THEME_DIR/watermark.png" "$THEME_DIR/osmund-logo.png")"
  if ! stamp_matches "$ply_stamp" "$ply_hash"; then
    if ls "$BOOT_DIR"/vmlinuz-* >/dev/null 2>&1 && command -v update-initramfs >/dev/null 2>&1; then
      update-initramfs -u -k all >/dev/null 2>&1 || true
    fi
    printf '%s\n' "$ply_hash" > "$ply_stamp"
  fi
fi

if [[ -d "$BOOT_DIR/grub" ]] && command -v update-grub >/dev/null 2>&1; then
  grub_stamp="$STATE_DIR/branding-grub.sha256"
  grub_hash="$(hash_files "$GRUB_SPLASH_CFG")"
  if ! stamp_matches "$grub_stamp" "$grub_hash"; then
    update-grub >/dev/null 2>&1 || true
    printf '%s\n' "$grub_hash" > "$grub_stamp"
  fi
fi

# Optional companion packages still ship leftover Obuntu launcher names.
# Rewrite only the visible Name=/GenericName= lines; keep the Exec and file path
# so upgrades of those packages keep working.
APPS_DIR="${OSMUND_APPLICATIONS_DIR:-/usr/share/applications}"
studio_desktop="${APPS_DIR}/obuntu-ai-studio.desktop"
if [[ -f "$studio_desktop" && -w "$studio_desktop" ]] && grep -q '^Name=Obuntu AI$' "$studio_desktop"; then
  tmp_desktop="$(mktemp)"
  sed -e 's/^Name=Obuntu AI$/Name=OSmund AI/' \
      -e 's/^GenericName=AI coding threads$/GenericName=OSmund AI coding threads/' \
      "$studio_desktop" > "$tmp_desktop"
  if ! cmp -s "$tmp_desktop" "$studio_desktop"; then
    cat "$tmp_desktop" > "$studio_desktop"
  fi
  rm -f "$tmp_desktop"
fi
echo "OSmund branding applied."
