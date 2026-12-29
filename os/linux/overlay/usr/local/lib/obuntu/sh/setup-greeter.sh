#!/usr/bin/env bash
# Configure greetd for the OSmund graphical login (obuntu-greeter, tuigreet fallback)
# and optional straight-to-desktop auto-login for LUKS2-encrypted single-user machines.
#   setup-greeter.sh                    install /usr/share/obuntu/greetd/config.toml
#   setup-greeter.sh --upgrade          only replace a config that Obuntu/OSmund itself wrote
#   setup-greeter.sh --autologin <user> enable straight-to-desktop initial_session for <user>
#   setup-greeter.sh --no-autologin     disable initial_session auto-login (restore greeter prompt)
set -uo pipefail
MODE="${1:-install}"
SRC="${OSMUND_GREETD_SRC:-/usr/share/obuntu/greetd/config.toml}"
DST="${OSMUND_GREETD_DST:-/etc/greetd/config.toml}"

mkdir -p "$(dirname "$DST")"

if [[ "$MODE" == "--autologin" ]]; then
  USER_TARGET="${2:-}"
  if [[ -z "$USER_TARGET" || ! "$USER_TARGET" =~ ^[a-z_][a-z0-9_-]{0,31}$ ]]; then
    echo "setup-greeter.sh --autologin requires a valid Linux username" >&2
    exit 2
  fi
  cat > "$DST" <<EOF
[terminal]
vt = 1

[initial_session]
command = "/usr/local/bin/obuntu-session"
user = "${USER_TARGET}"

[default_session]
command = "/usr/local/bin/obuntu-greeter"
user = "_greetd"
EOF
  chmod 0644 "$DST"
  echo "Configured greetd straight-to-desktop initial_session for '${USER_TARGET}' (greeter remains active on logout)."
  exit 0
fi

if [[ "$MODE" == "--no-autologin" ]]; then
  [[ -f "$SRC" ]] && cp "$SRC" "$DST" && chmod 0644 "$DST"
  echo "Disabled greetd auto-login; graphical greeter will prompt on boot."
  exit 0
fi

[[ -f "$SRC" ]] || exit 0

replace=0
if [[ "$MODE" != "--upgrade" || ! -f "$DST" ]]; then
  replace=1
elif grep -q '/usr/local/bin/obuntu-session' "$DST" && grep -q 'tuigreet' "$DST"; then
  # Previous Obuntu tuigreet config -> move to the graphical greeter
  replace=1
fi
if [[ $replace -eq 1 ]]; then
  [[ -f "$DST" && ! -f "${DST}.ubuntu-orig" ]] && cp -a "$DST" "${DST}.ubuntu-orig"
  cp "$SRC" "$DST"
fi

# Greeter state dirs (theme hand-off + last user)
systemd-tmpfiles --create /usr/lib/tmpfiles.d/obuntu-greeter.conf 2>/dev/null || true

# The greeter runs Hyprland as _greetd: logind grants the seat, groups are a fallback for libseat/DRM
if id _greetd >/dev/null 2>&1; then
  for grp in video render input; do
    getent group "$grp" >/dev/null && usermod -aG "$grp" _greetd 2>/dev/null || true
  done
fi

# greetd PAM: logind seat (libseat/Aquamarine) + headless keyring unlock
if [[ -f /etc/pam.d/greetd ]]; then
  if ! grep -q "pam_systemd.so" /etc/pam.d/greetd && ! grep -qE "@include (common-session|login)" /etc/pam.d/greetd; then
    printf '\nsession    optional     pam_systemd.so\n' >> /etc/pam.d/greetd
  fi
  if ! grep -q "pam_gnome_keyring.so" /etc/pam.d/greetd; then
    printf '\n-auth      optional     pam_gnome_keyring.so\n-session   optional     pam_gnome_keyring.so auto_start\n' >> /etc/pam.d/greetd
  fi
fi

if command -v systemctl >/dev/null 2>&1 && [[ -d /run/systemd/system ]]; then
  systemctl daemon-reload 2>/dev/null || true
fi
exit 0
