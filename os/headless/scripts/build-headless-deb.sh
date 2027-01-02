#!/usr/bin/env bash
# OSmund Headless — Native Ubuntu 26.04 LTS Debian (.deb) Package Builder
#
# Produces a clean, reproducible `osmund-headless_<ver>_<arch>.deb` containing:
#   - Stripped `/usr/local/bin/osmund-headless` binary
#   - `/etc/apt/preferences.d/99-osmund-no-telemetry` (zero-GUI & zero-telemetry APT pins)
#   - `/etc/apt/apt.conf.d/99-osmund-headless-slim` (no recommends/suggests, minimal disk footprint)
#   - `/etc/systemd/journald.conf.d/99-osmund-headless.conf` (bounded RAM/disk journald)
#   - `/etc/systemd/system/osmund-agent.slice` (`MemoryLow=512M` for systemd-oomd)
#   - `/etc/systemd/system/osmund-headless-tuning.service` (zswap + performance governor)
#   - `/etc/systemd/system/osmund-boot-health.service` & `/etc/grub.d/41_osmund_headless_snapshots`
#   - `/usr/share/osmund/headless/ubuntu-26.04-headless.toml`
#   - SHA256SUMS manifest

set -euo pipefail
umask 022

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
HEADLESS_DIR="$(cd "${SCRIPT_DIR}/.." && pwd)"
REPO_ROOT="$(cd "${HEADLESS_DIR}/../.." && pwd)"

VERSION="0.1.0"
ARCH="$(dpkg --print-architecture 2>/dev/null || echo amd64)"
BIN_PATH="${OSMUND_HEADLESS_BIN:-${REPO_ROOT}/target/release/osmund-headless}"
HOST_BIN=""
OUT_DIR="${HEADLESS_DIR}/dist"

usage() {
  cat <<'EOF'
Usage: build-headless-deb.sh [OPTIONS]

Options:
  --version <ver>     Debian package version (default: 0.1.0)
  --arch <amd64|arm64> Package architecture (default: host dpkg arch)
  --bin <path>        Path to compiled osmund-headless binary
  --host-bin <path>   Host-architecture osmund-headless binary for cross-arch render-config (default: --bin)
  --out-dir <dir>     Output directory for .deb & SHA256SUMS (default: os/headless/dist)
  -h, --help          Show this help text
EOF
}

die() {
  printf '[osmund-deb] ERROR: %s\n' "$*" >&2
  exit 1
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --version) VERSION="${2:?missing value}"; shift 2 ;;
    --arch) ARCH="${2:?missing value}"; shift 2 ;;
    --bin) BIN_PATH="${2:?missing value}"; shift 2 ;;
    --host-bin) HOST_BIN="${2:?missing value}"; shift 2 ;;
    --out-dir) OUT_DIR="${2:?missing value}"; shift 2 ;;
    -h|--help) usage; exit 0 ;;
    *) die "unknown argument: $1" ;;
  esac
done

if [[ "$ARCH" != "amd64" && "$ARCH" != "arm64" ]]; then
  die "unsupported Debian architecture '$ARCH' (expected amd64 or arm64)"
fi
if [[ ! "$VERSION" =~ ^[A-Za-z0-9._-]+$ ]]; then
  die "--version '$VERSION' must contain only [A-Za-z0-9._-] (no '~' or spaces, which GitHub Releases rewrites)"
fi
[[ -x "$BIN_PATH" ]] || die "compiled binary not found or not executable: $BIN_PATH"
if [[ -z "$HOST_BIN" ]]; then
  HOST_BIN="$BIN_PATH"
fi
[[ -x "$HOST_BIN" ]] || die "host binary not found or not executable: $HOST_BIN"
command -v dpkg-deb >/dev/null 2>&1 || die "dpkg-deb is required to build .deb packages"

STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT
PKG_ROOT="${STAGE}/osmund-headless_${VERSION}_${ARCH}"

mkdir -p \
  "${PKG_ROOT}/DEBIAN" \
  "${PKG_ROOT}/usr/local/bin" \
  "${PKG_ROOT}/usr/share/osmund/headless" \
  "${PKG_ROOT}/etc/apt/apt.conf.d" \
  "${PKG_ROOT}/etc/systemd/journald.conf.d"

# Copy binary and strip debug symbols if strip is available for minimum footprint
install -m 0755 "$BIN_PATH" "${PKG_ROOT}/usr/local/bin/osmund-headless"
if command -v strip >/dev/null 2>&1; then
  strip --strip-unneeded "${PKG_ROOT}/usr/local/bin/osmund-headless" 2>/dev/null || true
fi

install -m 0644 \
  "${HEADLESS_DIR}/profiles/ubuntu-26.04-headless.toml" \
  "${PKG_ROOT}/usr/share/osmund/headless/ubuntu-26.04-headless.toml"

# Render canonical static system configs (excluding host-specific sshd/nftables IPs)
RENDER_TMP="${STAGE}/rendered"
"$HOST_BIN" render-config \
  --target vps \
  --arch "$ARCH" \
  --hostname "osmund-headless" \
  --admin-user "osmund" \
  --ssh-pubkey "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIBuildPlaceholderKey osmund" \
  --tailscale-ipv4 "100.64.0.10" \
  --enable-llm \
  --output-dir "$RENDER_TMP" >/dev/null

for rel in \
  "etc/sysctl.d/99-osmund-headless.conf" \
  "etc/ssl/osmund-pqc.cnf" \
  "etc/profile.d/99-osmund-console-hardening.sh" \
  "etc/security/faillock.conf" \
  "etc/ssh/ssh_config.d/99-osmund-pqc.conf" \
  "etc/apt/preferences.d/99-osmund-no-telemetry" \
  "etc/apt/apt.conf.d/51osmund-unattended-upgrades" \
  "etc/apt/apt.conf.d/99-osmund-headless-slim" \
  "etc/systemd/journald.conf.d/99-osmund-headless.conf" \
  "etc/systemd/system/osmund-agent.slice" \
  "etc/systemd/system/osmund-headless-tuning.service" \
  "etc/systemd/system/osmund-headless-mcp.service" \
  "etc/systemd/system/osmund-deferred-reboot.timer" \
  "etc/systemd/system/osmund-deferred-reboot.service" \
  "etc/systemd/system/osmund-boot-health.service" \
  "etc/systemd/system/osmund-llm-proxy.socket" \
  "etc/systemd/system/osmund-llm-proxy.service" \
  "etc/systemd/system/osmund-llm-worker.service" \
  "etc/systemd/system/systemd-networkd-wait-online.service.d/10-fast-boot.conf" \
  "etc/grub.d/41_osmund_headless_snapshots" \
  "etc/osmund/headless.conf" \
  "etc/motd"
do
  install -d "${PKG_ROOT}/$(dirname "$rel")"
  if [[ "$rel" == etc/grub.d/* ]]; then
    install -m 0755 "${RENDER_TMP}/${rel}" "${PKG_ROOT}/${rel}"
  else
    install -m 0644 "${RENDER_TMP}/${rel}" "${PKG_ROOT}/${rel}"
  fi
done

INSTALLED_KB="$(du -sk "$PKG_ROOT" | awk '{print $1}')"

cat > "${PKG_ROOT}/DEBIAN/control" <<EOF
Package: osmund-headless
Version: ${VERSION}
Section: admin
Priority: optional
Architecture: ${ARCH}
Installed-Size: ${INSTALLED_KB}
Maintainer: OSmund Contributors <hello@osmund.uk>
Homepage: https://osmund.uk
Depends: bubblewrap, podman, uidmap, slirp4netns, nftables, openssh-server, unattended-upgrades, btrfs-progs, systemd-oomd, ripgrep, fd-find, jq, bat, git, curl, ca-certificates, tmux
Conflicts: ubuntu-desktop, ubuntu-desktop-minimal, hyprland, quickshell, xorg, gdm3, sddm, lightdm, ubuntu-report, popularity-contest, whoopsie, apport
Description: OSmund Headless minimal agent-only Ubuntu 26.04 LTS runtime
 Zero-GUI, zero-telemetry Ubuntu 26.04 LTS delta (<400 MB idle RAM) with
 a default-deny firewall, Tailscale-only SSH/firewall policy,
 Bubblewrap sandboxing, Btrfs GRUB auto-rollback, 0%-idle 4-tier local LLM
 socket activation, and local osmund-mcp / osmund-doctor-core integration.
EOF

cat > "${PKG_ROOT}/DEBIAN/conffiles" <<'EOF'
/etc/sysctl.d/99-osmund-headless.conf
/etc/ssl/osmund-pqc.cnf
/etc/profile.d/99-osmund-console-hardening.sh
/etc/apt/preferences.d/99-osmund-no-telemetry
/etc/apt/apt.conf.d/51osmund-unattended-upgrades
/etc/apt/apt.conf.d/99-osmund-headless-slim
/etc/systemd/journald.conf.d/99-osmund-headless.conf
/etc/grub.d/41_osmund_headless_snapshots
/etc/osmund/headless.conf
/etc/motd
EOF

cat > "${PKG_ROOT}/DEBIAN/postinst" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
if ! id -u osmund-agent >/dev/null 2>&1; then
  useradd --system --create-home --shell /usr/sbin/nologin osmund-agent || true
fi
install -d -m 0750 -o osmund-agent -g osmund-agent /var/lib/osmund-agents /var/lib/osmund-headless /run/osmund /run/osmund-agents || true
if [[ -d /run/systemd/system ]]; then
  systemctl daemon-reload || true
  systemctl mask sleep.target suspend.target hibernate.target hybrid-sleep.target ctrl-alt-del.target || true
  systemctl mask ModemManager.service avahi-daemon.service bluetooth.service cups.service cups-browsed.service fwupd.service multipathd.service packagekit.service udisks2.service || true
  systemctl enable osmund-headless-tuning.service osmund-boot-health.service osmund-deferred-reboot.timer osmund-headless-mcp.service || true
fi
EOF
chmod 0755 "${PKG_ROOT}/DEBIAN/postinst"

cat > "${PKG_ROOT}/DEBIAN/prerm" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
if [[ "${1:-}" == "remove" && -d /run/systemd/system ]]; then
  systemctl disable --now osmund-deferred-reboot.timer osmund-headless-mcp.service osmund-llm-proxy.socket 2>/dev/null || true
fi
EOF
chmod 0755 "${PKG_ROOT}/DEBIAN/prerm"

mkdir -p "$OUT_DIR"
DEB_PATH="${OUT_DIR}/osmund-headless_${VERSION}_${ARCH}.deb"
dpkg-deb --root-owner-group --build "$PKG_ROOT" "$DEB_PATH" >/dev/null

(cd "$OUT_DIR" && sha256sum "$(basename "$DEB_PATH")" > SHA256SUMS)
printf '[osmund-deb] Built %s (%s)\n' "$DEB_PATH" "$(du -h "$DEB_PATH" | awk '{print $1}')"
