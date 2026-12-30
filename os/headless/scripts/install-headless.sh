#!/usr/bin/env bash
# OSmund Headless — Deterministic Single-Command Ubuntu 26.04 LTS Provisioner
#
# Targets:
#   - Rented cloud VPS / GPU nodes (amd64 & arm64)
#   - Spare bare-metal PCs (with optional LUKS2 + TPM2/Clevis unattended unlock)
#
# Guarantees:
#   - Untouched Ubuntu 26.04 LTS APT base (zero GUI/compositor, <400 MB idle RAM)
#   - Cyber Essentials Plus v3.3.1 baseline intact (zero public TCP ports, Tailscale-only SSH)
#   - Non-root Bubblewrap sandboxing + rootless Podman + systemd-oomd MemoryLow=512M
#   - 4-hourly security updates with active-agent-aware deferred reboot gate
#   - Secrets are NEVER logged or written into persistent unit/config files

set -euo pipefail
umask 027

TARGET="vps"
HOSTNAME_VAL="$(hostname -s 2>/dev/null || echo osmund-headless)"
ADMIN_USER="${SUDO_USER:-osmund}"
AGENT_USER="osmund-agent"
SSH_PUBKEY_FILE=""
TS_AUTHKEY_FILE=""
TS_IPV4_OVERRIDE=""
OSMUND_BIN="${OSMUND_HEADLESS_BIN:-osmund-headless}"
TPM2_LUKS=false
ENABLE_LLM=false
DRY_RUN=false
SKIP_OS_CHECK=false
VERIFY_ONLY=false
OUTPUT_ROOT="/"

usage() {
  cat <<'EOF'
Usage: install-headless.sh [OPTIONS]

Options:
  --target <vps|bare-metal>       Deployment target (default: vps)
  --hostname <name>               RFC-1123 lowercase hostname (default: current host)
  --admin-user <user>             Non-root SSH admin account (default: $SUDO_USER or osmund)
  --agent-user <user>             Unprivileged agent daemon user (default: osmund-agent)
  --ssh-pubkey-file <path>        Path to SSH public key file (required unless --verify-only)
  --tailscale-authkey-file <path> Path to chmod-600 Tailscale auth key file (or set OSMUND_TS_AUTHKEY)
  --tailscale-ipv4 <100.x.y.z>    Explicit Tailscale IPv4 for dry-run/offline rendering
  --tpm2-luks                     Install & enable Clevis TPM2 LUKS2 unattended unlock (bare-metal)
  --enable-llm                    Install 0%-idle RTD3 socket-activated osmund-llm systemd units
  --output-dir <dir>              Write rendered configs into <dir> instead of / (for dry-run/staging)
  --dry-run                       Render and validate configs without mutating the live system
  --skip-os-check                 Bypass Ubuntu 26.04 LTS check (for CI/dry-run hosts)
  --verify-only                   Run post-install audit & doctor verification only
  -h, --help                      Show this help text
EOF
}

log() {
  printf '[osmund-headless] %s\n' "$*"
}

die() {
  printf '[osmund-headless] ERROR: %s\n' "$*" >&2
  exit 1
}

run_cmd() {
  if [[ "$DRY_RUN" == "true" ]]; then
    printf '[dry-run] %s\n' "$*"
  else
    "$@"
  fi
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --target) TARGET="${2:?missing value for --target}"; shift 2 ;;
    --hostname) HOSTNAME_VAL="${2:?missing value for --hostname}"; shift 2 ;;
    --admin-user) ADMIN_USER="${2:?missing value for --admin-user}"; shift 2 ;;
    --agent-user) AGENT_USER="${2:?missing value for --agent-user}"; shift 2 ;;
    --ssh-pubkey-file) SSH_PUBKEY_FILE="${2:?missing value for --ssh-pubkey-file}"; shift 2 ;;
    --tailscale-authkey-file) TS_AUTHKEY_FILE="${2:?missing value for --tailscale-authkey-file}"; shift 2 ;;
    --tailscale-ipv4) TS_IPV4_OVERRIDE="${2:?missing value for --tailscale-ipv4}"; shift 2 ;;
    --tpm2-luks) TPM2_LUKS=true; shift ;;
    --enable-llm) ENABLE_LLM=true; shift ;;
    --output-dir) OUTPUT_ROOT="${2:?missing value for --output-dir}"; shift 2 ;;
    --dry-run) DRY_RUN=true; shift ;;
    --skip-os-check) SKIP_OS_CHECK=true; shift ;;
    --verify-only) VERIFY_ONLY=true; shift ;;
    -h|--help) usage; exit 0 ;;
    *) die "unknown argument: $1" ;;
  esac
done

if [[ "$TARGET" != "vps" && "$TARGET" != "bare-metal" ]]; then
  die "--target must be 'vps' or 'bare-metal' (got '$TARGET')"
fi

if [[ "$ADMIN_USER" == "root" || "$AGENT_USER" == "root" ]]; then
  die "admin-user and agent-user must never be 'root'"
fi

verify_host_release() {
  if [[ "$SKIP_OS_CHECK" == "true" ]]; then
    log "Skipping Ubuntu 26.04 LTS check (--skip-os-check)"
    return
  fi
  [[ -r /etc/os-release ]] || die "/etc/os-release not found"
  # shellcheck disable=SC1091
  source /etc/os-release
  if [[ "${ID:-}" != "ubuntu" || "${VERSION_ID:-}" != "26.04" ]]; then
    die "OSmund Headless targets untouched Ubuntu 26.04 LTS (found ${ID:-unknown} ${VERSION_ID:-unknown}); pass --skip-os-check only for testing"
  fi
  local arch
  arch="$(uname -m)"
  if [[ "$arch" != "x86_64" && "$arch" != "aarch64" ]]; then
    die "unsupported CPU architecture '$arch' (expected x86_64 or aarch64)"
  fi
  log "Verified Ubuntu 26.04 LTS on ${arch}"
}

if [[ "$VERIFY_ONLY" == "true" ]]; then
  command -v "$OSMUND_BIN" >/dev/null 2>&1 || die "'$OSMUND_BIN' not found in PATH"
  "$OSMUND_BIN" status
  "$OSMUND_BIN" audit
  "$OSMUND_BIN" doctor
  exit 0
fi

if [[ "$DRY_RUN" != "true" && "${EUID:-$(id -u)}" -ne 0 ]]; then
  die "must run as root (or pass --dry-run --output-dir <dir>)"
fi

verify_host_release

[[ -n "$SSH_PUBKEY_FILE" ]] || die "--ssh-pubkey-file is required"
[[ -r "$SSH_PUBKEY_FILE" ]] || die "cannot read SSH public key file: $SSH_PUBKEY_FILE"
SSH_PUBKEY="$(head -n 1 "$SSH_PUBKEY_FILE" | tr -d '\r\n')"
[[ -n "$SSH_PUBKEY" ]] || die "SSH public key file is empty"

REQUIRED_PKGS=(
  bubblewrap podman uidmap slirp4netns
  nftables ufw openssh-server unattended-upgrades
  btrfs-progs systemd-oomd
  ripgrep fd-find jq bat git curl ca-certificates tmux
)
FORBIDDEN_PKGS=(
  hyprland quickshell xorg xserver-xorg gdm3 sddm lightdm
  ubuntu-desktop ubuntu-desktop-minimal wayland-sessions kwin-wayland mutter
  ubuntu-report popularity-contest whoopsie apport motd-news snapd
)

log "Step 1/7: Removing forbidden GUI/compositor & telemetry packages"
if [[ "$DRY_RUN" == "true" ]]; then
  run_cmd env DEBIAN_FRONTEND=noninteractive apt-get purge -y "${FORBIDDEN_PKGS[@]}" || true
else
  INSTALLED_FORBIDDEN=()
  for pkg in "${FORBIDDEN_PKGS[@]}"; do
    if dpkg-query -W -f='${Status}\n' "$pkg" 2>/dev/null | grep -q "install ok installed"; then
      INSTALLED_FORBIDDEN+=("$pkg")
    fi
  done
  if [[ ${#INSTALLED_FORBIDDEN[@]} -gt 0 ]]; then
    run_cmd env DEBIAN_FRONTEND=noninteractive apt-get purge -y "${INSTALLED_FORBIDDEN[@]}" || true
    run_cmd systemctl reset-failed 2>/dev/null || true
  fi
fi
run_cmd env DEBIAN_FRONTEND=noninteractive apt-get autoremove -y || true

log "Step 2/7: Installing minimal Ubuntu 26.04 LTS agent-only APT delta"
run_cmd apt-get update -qq
if [[ "$TPM2_LUKS" == "true" ]]; then
  REQUIRED_PKGS+=(cryptsetup clevis clevis-tpm2 clevis-initramfs)
fi
run_cmd env DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends "${REQUIRED_PKGS[@]}"

log "Step 3/7: Ensuring non-root admin (${ADMIN_USER}) and unprivileged agent (${AGENT_USER}) accounts"
if [[ "$DRY_RUN" == "true" ]]; then
  printf '[dry-run] id -u %s || useradd --create-home --shell /bin/bash %s\n' "$ADMIN_USER" "$ADMIN_USER"
  printf '[dry-run] id -u %s || useradd --system --create-home --shell /usr/sbin/nologin %s\n' "$AGENT_USER" "$AGENT_USER"
else
  id -u "$ADMIN_USER" >/dev/null 2>&1 || useradd --create-home --shell /bin/bash "$ADMIN_USER"
  id -u "$AGENT_USER" >/dev/null 2>&1 || useradd --system --create-home --shell /usr/sbin/nologin "$AGENT_USER"
  install -d -m 0700 -o "$ADMIN_USER" -g "$ADMIN_USER" "/home/${ADMIN_USER}/.ssh"
  grep -qxF "$SSH_PUBKEY" "/home/${ADMIN_USER}/.ssh/authorized_keys" 2>/dev/null || \
    printf '%s\n' "$SSH_PUBKEY" >> "/home/${ADMIN_USER}/.ssh/authorized_keys"
  chmod 0600 "/home/${ADMIN_USER}/.ssh/authorized_keys"
  chown "${ADMIN_USER}:${ADMIN_USER}" "/home/${ADMIN_USER}/.ssh/authorized_keys"
  install -d -m 0750 -o "$AGENT_USER" -g "$AGENT_USER" /var/lib/osmund-agents /run/osmund-agents
fi

log "Step 4/7: Configuring Tailscale transport (zero public TCP ports)"
TAILSCALE_IPV4="$TS_IPV4_OVERRIDE"
if [[ "$DRY_RUN" != "true" ]]; then
  if ! command -v tailscale >/dev/null 2>&1; then
    log "Installing Tailscale from official repository"
    curl -fsSL https://tailscale.com/install.sh | sh
    command -v tailscale >/dev/null 2>&1 || die "tailscale installation failed"
  fi
  systemctl enable --now tailscaled
  TS_KEY=""
  if [[ -n "$TS_AUTHKEY_FILE" ]]; then
    [[ -r "$TS_AUTHKEY_FILE" ]] || die "cannot read --tailscale-authkey-file: $TS_AUTHKEY_FILE"
    TS_KEY="$(head -n 1 "$TS_AUTHKEY_FILE" | tr -d '\r\n')"
  elif [[ -n "${OSMUND_TS_AUTHKEY:-}" ]]; then
    TS_KEY="$OSMUND_TS_AUTHKEY"
  fi
  if [[ -n "$TS_KEY" ]]; then
    tailscale up --authkey="$TS_KEY" --hostname="$HOSTNAME_VAL" --ssh=false
    unset TS_KEY
  fi
  if [[ -z "$TAILSCALE_IPV4" ]]; then
    TAILSCALE_IPV4="$(tailscale ip -4 2>/dev/null | head -n 1 || true)"
  fi
elif [[ -z "$TAILSCALE_IPV4" ]]; then
  TAILSCALE_IPV4="100.64.0.10"
fi
[[ -n "$TAILSCALE_IPV4" ]] || die "could not determine Tailscale IPv4; pass --tailscale-ipv4 or bring Tailscale online"

log "Step 5/7: Rendering deterministic OSmund Headless configs into ${OUTPUT_ROOT}"
ARCH_ARG="amd64"
if [[ "$(uname -m)" == "aarch64" ]]; then
  ARCH_ARG="arm64"
fi

RENDER_ARGS=(
  render-config
  --target "$TARGET"
  --arch "$ARCH_ARG"
  --hostname "$HOSTNAME_VAL"
  --admin-user "$ADMIN_USER"
  --ssh-pubkey "$SSH_PUBKEY"
  --tailscale-ipv4 "$TAILSCALE_IPV4"
  --output-dir "$OUTPUT_ROOT"
)
if [[ "$TPM2_LUKS" == "true" ]]; then
  RENDER_ARGS+=(--tpm2-luks)
fi
if [[ "$ENABLE_LLM" == "true" ]]; then
  RENDER_ARGS+=(--enable-llm)
fi

if command -v "$OSMUND_BIN" >/dev/null 2>&1 || [[ -x "$OSMUND_BIN" ]]; then
  if [[ "$DRY_RUN" != "true" && "$OUTPUT_ROOT" == "/" ]]; then
    RESOLVED_BIN="$(command -v "$OSMUND_BIN" || printf '%s' "$OSMUND_BIN")"
    if [[ "$(realpath "$RESOLVED_BIN")" != "$(realpath -m /usr/local/bin/osmund-headless)" ]]; then
      install -m 0755 "$RESOLVED_BIN" /usr/local/bin/osmund-headless
    fi
  fi
  "$OSMUND_BIN" "${RENDER_ARGS[@]}"
else
  die "'$OSMUND_BIN' binary not found; build with 'cargo build --release -p osmund-headless' or set OSMUND_HEADLESS_BIN"
fi

log "Step 6/7: Applying kernel tuning, fast-boot bloat masking, firewall, and hardened sshd"
run_cmd systemctl mask sleep.target suspend.target hibernate.target hybrid-sleep.target
BLOAT_UNITS=(
  ModemManager.service avahi-daemon.service bluetooth.service
  cups.service cups-browsed.service fwupd.service
  multipathd.service packagekit.service udisks2.service
)
run_cmd systemctl mask "${BLOAT_UNITS[@]}" || true
run_cmd sysctl --system
if [[ "$DRY_RUN" != "true" ]]; then
  if [[ -w /sys/module/zswap/parameters/enabled ]]; then
    echo Y > /sys/module/zswap/parameters/enabled
    if [[ -w /sys/module/zswap/parameters/compressor ]]; then
      echo zstd > /sys/module/zswap/parameters/compressor || true
    fi
    if [[ -w /sys/module/zswap/parameters/zpool ]]; then
      echo zsmalloc > /sys/module/zswap/parameters/zpool || true
    fi
  fi
  sshd -t
  nft -c -f /etc/nftables.d/99-osmund-headless.nft
  if [[ -f /etc/nftables.conf ]]; then
    grep -qxF 'include "/etc/nftables.d/*.nft"' /etc/nftables.conf || \
      printf '\ninclude "/etc/nftables.d/*.nft"\n' >> /etc/nftables.conf
  fi
  nft -f /etc/nftables.d/99-osmund-headless.nft
  systemctl daemon-reload
  # Disable Ubuntu's ssh.socket so sshd honours ListenAddress (Tailscale-only) instead of 0.0.0.0:22
  systemctl disable --now ssh.socket 2>/dev/null || true
  systemctl enable --now ssh.service 2>/dev/null || systemctl enable --now sshd.service 2>/dev/null || true
  systemctl enable osmund-boot-health.service
  systemctl enable --now systemd-oomd nftables osmund-headless-tuning.service osmund-deferred-reboot.timer osmund-headless-mcp.service
  if [[ "$ENABLE_LLM" == "true" ]]; then
    systemctl enable --now osmund-llm-proxy.socket
  fi
  systemctl restart ssh 2>/dev/null || systemctl restart sshd 2>/dev/null || true
fi

log "Step 7/7: Running final OSmund Headless verification"
if [[ "$DRY_RUN" == "true" ]]; then
  "$OSMUND_BIN" status --synthetic --hostname "$HOSTNAME_VAL"
  "$OSMUND_BIN" audit --synthetic --hostname "$HOSTNAME_VAL"
  "$OSMUND_BIN" doctor --synthetic --hostname "$HOSTNAME_VAL"
else
  "$OSMUND_BIN" status
  "$OSMUND_BIN" audit || log "Review any audit items reported above before moving workloads onto this node."
  "$OSMUND_BIN" doctor || true
fi

log "OSmund Headless provisioning complete for '${HOSTNAME_VAL}' (${TARGET}, ${ARCH_ARG})."
