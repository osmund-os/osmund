#!/usr/bin/env bash
# First-login & upgrade-safe user configuration initialiser (preserves user overrides)
set -euo pipefail
# shellcheck source=/dev/null
source "${OSMUND_COMMON_SH:-/usr/local/lib/osmund/sh/common.sh}"

FORCE=0
[[ "${1:-}" == "--force" ]] && FORCE=1

obuntu_ensure_user_dirs
CFG="${XDG_CONFIG_HOME:-$HOME/.config}"

# Fast-path stamp: skip expensive idempotent xdg-mime/systemctl/flea setup when already
# initialised for the current release & keyboard layout (cuts repeat login cost from ~2.1s -> <15ms).
_sig_files=()
for _sf in "${OSMUND_RELEASE_FILE:-/etc/osmund/release}" "${OSMUND_KEYBOARD_FILE:-/etc/default/keyboard}"; do
  [[ -r "$_sf" ]] && _sig_files+=("$_sf")
done
if (( ${#_sig_files[@]} > 0 )); then
  REL_SIG="$(cksum "${_sig_files[@]}" 2>/dev/null | tr '\n' '|' || echo default)"
else
  REL_SIG="default"
fi
STAMP_FILE="${OBUNTU_USER_STATE}/init-stamp"
if [[ "$FORCE" -eq 0 && -f "$STAMP_FILE" && -f "${CFG}/hypr/hyprland.conf" && -f "${OBUNTU_USER_STATE}/current-theme" ]]; then
  if [[ "$(cat "$STAMP_FILE" 2>/dev/null)" == "$REL_SIG" ]]; then
    command -v obuntu-migrate >/dev/null 2>&1 && { obuntu-migrate >/dev/null 2>&1 || true; }
    exit 0
  fi
fi

link_or_copy_default() {
  local src="$1"
  local dst="$2"
  if [[ -e "$src" && ! -e "$dst" ]]; then
    mkdir -p "$(dirname "$dst")"
    cp -a "$src" "$dst"
  fi
}

# Hyprland config entrypoints (user overrides live in ~/.config/hypr/user.conf)
link_or_copy_default "/usr/share/osmund/hypr/hyprland.conf" "${CFG}/hypr/hyprland.conf"
link_or_copy_default "/usr/share/osmund/hypr/hypridle.conf" "${CFG}/hypr/hypridle.conf"
link_or_copy_default "/usr/share/osmund/hypr/hyprlock.conf" "${CFG}/hypr/hyprlock.conf"
link_or_copy_default "/usr/share/osmund/hypr/hyprpaper.conf" "${CFG}/hypr/hyprpaper.conf"
if [[ ! -f "${CFG}/hypr/user.conf" ]]; then
  cat > "${CFG}/hypr/user.conf" <<'EOF'
# Obuntu user overrides — preserved across package upgrades.
# Add custom monitor rules, keybindings, or window rules here.
EOF
fi

# Keyboard shortcuts changed in Super+K (hyprland.conf sources it, so it must exist)
if [[ ! -f "${CFG}/hypr/obuntu-keys.conf" ]]; then
  cat > "${CFG}/hypr/obuntu-keys.conf" <<'EOF'
# Obuntu keyboard shortcuts you changed (Super+K > Change shortcut).
# Written by obuntu-hotkeys: edits here are replaced. Put hand-written binds in user.conf,
# which is read after this file and wins.
EOF
fi

# Window layout config (hyprland.conf sources it, so it must exist on first login)
if [[ ! -f "${CFG}/obuntu/window-layout.conf" ]]; then
  if command -v obuntu-window >/dev/null 2>&1; then
    obuntu-window layout write >/dev/null 2>&1 || true
  fi
  if [[ ! -f "${CFG}/obuntu/window-layout.conf" ]]; then
    mkdir -p "${CFG}/obuntu"
    cat > "${CFG}/obuntu/window-layout.conf" <<'EOF'
# obuntu-layout: tiling
# Managed by `obuntu-window layout`. User overrides belong in ~/.config/hypr/user.conf

general {
    layout = dwindle
}

group {
    auto_group = false
}
EOF
  fi
fi

# Sync system keyboard layout (/etc/default/keyboard) into Hyprland so UK/US/ISO/ANSI baremetal keyboards work cleanly
if [[ ! -f "${CFG}/hypr/keyboard.conf" ]] || grep -q '^# auto-synced from /etc/default/keyboard' "${CFG}/hypr/keyboard.conf" 2>/dev/null; then
  k_lay="gb"; k_var=""; k_opt=""
  if [[ -f /etc/default/keyboard ]]; then
    # shellcheck source=/dev/null
    source /etc/default/keyboard 2>/dev/null || true
    [[ -n "${XKBLAYOUT:-}" ]] && k_lay="${XKBLAYOUT}"
    k_var="${XKBVARIANT:-}"
    k_opt="${XKBOPTIONS:-}"
  fi
  cat > "${CFG}/hypr/keyboard.conf" <<EOF
# auto-synced from /etc/default/keyboard (edit via obuntu-setup keyboard or override in user.conf)
input {
    kb_layout = ${k_lay}
    kb_variant = ${k_var}
    kb_options = ${k_opt}
}
EOF
fi

# Foot, Starship, Tmux, Btop, Fuzzel, Mako, Waybar defaults
link_or_copy_default "/usr/share/osmund/foot/foot.ini" "${CFG}/foot/foot.ini"
link_or_copy_default "/usr/share/osmund/starship/starship.toml" "${CFG}/starship.toml"
link_or_copy_default "/usr/share/osmund/tmux/tmux.conf" "${CFG}/tmux/tmux.conf"
link_or_copy_default "/usr/share/osmund/btop/btop.conf" "${CFG}/btop/btop.conf"
link_or_copy_default "/usr/share/osmund/waybar/config.jsonc" "${CFG}/waybar/config.jsonc"
link_or_copy_default "/usr/share/osmund/waybar/style.css" "${CFG}/waybar/style.css"
link_or_copy_default "/usr/share/osmund/mako/config" "${CFG}/mako/config"
link_or_copy_default "/usr/share/osmund/fuzzel/fuzzel.ini" "${CFG}/fuzzel/fuzzel.ini"
link_or_copy_default "/usr/share/osmund/thunar/uca.xml" "${CFG}/Thunar/uca.xml"

# Flea file manager: install/enable Obuntu plugins (AppImage + Tailscale shares), set default & picker
if command -v obuntu-flea-setup >/dev/null 2>&1; then
  obuntu-flea-setup >/dev/null 2>&1 || true
fi

# Ensure ~/Applications exists, register AppImage double-click handler & zero-RAM PathChanged watcher
mkdir -p "${HOME}/Applications"
if command -v xdg-mime >/dev/null 2>&1; then
  xdg-mime default obuntu-appimage-handler.desktop application/vnd.appimage 2>/dev/null || true
  xdg-mime default obuntu-appimage-handler.desktop application/x-iso9660-appimage 2>/dev/null || true
  # Zen is the default browser; set once so a later personal choice sticks
  if [[ -x /opt/zen/zen && ! -e "${HOME}/.config/obuntu/.zen-default-set" ]]; then
    /usr/local/bin/obuntu-zen set-default >/dev/null 2>&1 || true
    mkdir -p "${HOME}/.config/obuntu" && touch "${HOME}/.config/obuntu/.zen-default-set"
  fi
  # Double-clicked .deb files install through the GUI (obuntu-deb-install)
  for m in application/vnd.debian.binary-package application/x-deb application/x-debian-package; do
    xdg-mime default obuntu-deb-install.desktop "$m" 2>/dev/null || true
  done
fi
if command -v systemctl >/dev/null 2>&1 && [[ -n "${XDG_RUNTIME_DIR:-}" ]]; then
  systemctl --user daemon-reload 2>/dev/null || true
  # Tailscale machines that share files appear in Thunar's sidebar
  command -v tailscale >/dev/null 2>&1 && systemctl --user enable --now obuntu-tailscale-places.timer 2>/dev/null || true
  systemctl --user enable --now obuntu-appimage-watch.path 2>/dev/null || true
  systemctl --user enable --now obuntu-cleanup.timer 2>/dev/null || true
fi
if command -v obuntu-appimage >/dev/null 2>&1; then
  obuntu-appimage sync >/dev/null 2>&1 || true
fi

# Apply Obuntu dark/light cursor theme for GTK3/GTK4/XWayland/Qt/Hyprland
if command -v obuntu-cursor >/dev/null 2>&1; then
  obuntu-cursor apply || true
else
  mkdir -p "${HOME}/.icons/default"
  [[ -f "${HOME}/.icons/default/index.theme" ]] || printf '[Icon Theme]\nInherits=Obuntu-Cursor-White\n' > "${HOME}/.icons/default/index.theme"
fi

# Initialise default OSmund British Admiralty theme if none active yet
if [[ ! -f "${OBUNTU_USER_STATE}/current-theme" ]]; then
  if command -v obuntu-theme-set >/dev/null 2>&1; then
    obuntu-theme-set --no-reload osmund-admiralty 2>/dev/null || obuntu-theme-set --no-reload obuntu-obsidian || true
  fi
fi

# Existing users: share the active theme with the graphical login screen once
if [[ -d /var/lib/obuntu/greeter && ! -f "/var/lib/obuntu/greeter/$(id -u).json" && -f "${OBUNTU_USER_STATE}/current-theme" ]]; then
  obuntu-theme-set --no-reload "$(tr -d '[:space:]' < "${OBUNTU_USER_STATE}/current-theme")" >/dev/null 2>&1 || true
fi

# Ensure bashrc sources Obuntu shell integration
if [[ -f "${HOME}/.bashrc" ]] && ! grep -qE "(osmund|obuntu)/shell/bashrc\.sh" "${HOME}/.bashrc"; then
  printf '\n# Obuntu shell environment\n[ -f /usr/share/osmund/shell/bashrc.sh ] && source /usr/share/osmund/shell/bashrc.sh\n' >> "${HOME}/.bashrc"
fi

# Default browser + Ghostty terminal from the install-time choices (retried each login
# until an offline install has fetched the browser; a later personal choice sticks)
command -v obuntu-apps-setup >/dev/null 2>&1 && { obuntu-apps-setup user-steps >/dev/null 2>&1 || true; }
command -v obuntu-migrate >/dev/null 2>&1 && { obuntu-migrate || true; }  # one-time per-user upgrade steps

printf '%s\n' "$REL_SIG" > "$STAMP_FILE"
echo "1.0.0" > "${OBUNTU_USER_STATE}/initialized-version"
