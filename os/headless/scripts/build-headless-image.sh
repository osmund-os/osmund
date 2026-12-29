#!/usr/bin/env bash
# OSmund Headless — Bootable Ubuntu 26.04 LTS QCOW2 Image Builder (Rootless QEMU+KVM)
#
# Builds a sealed, bootable `<400 MB` idle-RAM Ubuntu 26.04 LTS (`resolute`) OSmund Headless
# Agent OS disk image (`osmund-headless-26.04-<arch>.qcow2` + `SHA256SUMS`) with:
#   - Official untouched Ubuntu 26.04 LTS base (SHA256-verified)
#   - Native `osmund-headless_<ver>_<arch>.deb` pre-installed
#   - Zero GUI, zero snapd/telemetry, 9 masked bloat units, fast-boot networkd cap
#   - Bubblewrap, rootless Podman, Btrfs tools + GRUB rollback hook, nftables, systemd-oomd
#   - 0%-idle RTD3 socket-activated `osmund-llm-proxy.socket`

set -euo pipefail
umask 022

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
HEADLESS_DIR="$(cd "${SCRIPT_DIR}/.." && pwd)"
REPO_ROOT="$(cd "${HEADLESS_DIR}/../.." && pwd)"

ARCH="amd64"
VERSION="0.1.0"
BASE_IMAGE=""
CACHE_DIR="${OSMUND_IMAGE_CACHE:-/tmp/osmund-headless-cache}"
DEB_PATH=""
BIN_PATH="${OSMUND_HEADLESS_BIN:-${REPO_ROOT}/target/release/osmund-headless}"
OUT_DIR="${HEADLESS_DIR}/dist/images"
VM_RAM_MB=2048
VM_CPUS=4
TIMEOUT_SECS=600
DRY_RUN=false

CLOUD_IMG_AMD64_URL="https://cloud-images.ubuntu.com/releases/resolute/release/ubuntu-26.04-server-cloudimg-amd64.img"
CLOUD_IMG_AMD64_SHA256="3deac6366b7ab3a2f0c60e96292362ec707ea245c8a5d3cbdff02f5afaa6f1c0"
CLOUD_IMG_ARM64_URL="https://cloud-images.ubuntu.com/releases/resolute/release/ubuntu-26.04-server-cloudimg-arm64.img"
CLOUD_IMG_ARM64_SHA256="7fd0f52ad740e2ab1b174b3019eded655ed9334a5815098eb0e8c0056b9ee950"

usage() {
  cat <<'EOF'
Usage: build-headless-image.sh [OPTIONS]

Options:
  --arch <amd64|arm64>     Target architecture (default: amd64)
  --version <ver>          OSmund Headless package version (default: 0.1.0)
  --base-image <path>      Pre-downloaded Ubuntu 26.04 cloudimg QCOW2 (default: auto-cached)
  --cache-dir <dir>        Cloud image download cache dir (default: /tmp/osmund-headless-cache)
  --deb <path>             Pre-built osmund-headless .deb (default: built from --bin)
  --bin <path>             Compiled osmund-headless binary (default: target/release/osmund-headless)
  --out-dir <dir>          Output directory for QCOW2 + SHA256SUMS (default: os/headless/dist/images)
  --ram-mb <mb>            QEMU builder RAM in MiB (default: 2048)
  --cpus <n>               QEMU builder vCPUs (default: 4)
  --timeout-secs <n>       Maximum QEMU provisioning timeout (default: 600)
  --dry-run                Validate inputs and render provisioning seed without launching QEMU
  -h, --help               Show this help text
EOF
}

log() {
  printf '[osmund-image] %s\n' "$*"
}

die() {
  printf '[osmund-image] ERROR: %s\n' "$*" >&2
  exit 1
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --arch) ARCH="${2:?missing value}"; shift 2 ;;
    --version) VERSION="${2:?missing value}"; shift 2 ;;
    --base-image) BASE_IMAGE="${2:?missing value}"; shift 2 ;;
    --cache-dir) CACHE_DIR="${2:?missing value}"; shift 2 ;;
    --deb) DEB_PATH="${2:?missing value}"; shift 2 ;;
    --bin) BIN_PATH="${2:?missing value}"; shift 2 ;;
    --out-dir) OUT_DIR="${2:?missing value}"; shift 2 ;;
    --ram-mb) VM_RAM_MB="${2:?missing value}"; shift 2 ;;
    --cpus) VM_CPUS="${2:?missing value}"; shift 2 ;;
    --timeout-secs) TIMEOUT_SECS="${2:?missing value}"; shift 2 ;;
    --dry-run) DRY_RUN=true; shift ;;
    -h|--help) usage; exit 0 ;;
    *) die "unknown argument: $1" ;;
  esac
done

if [[ "$ARCH" != "amd64" && "$ARCH" != "arm64" ]]; then
  die "--arch must be amd64 or arm64 (got '$ARCH')"
fi

for tool in qemu-img xorriso dpkg-deb; do
  command -v "$tool" >/dev/null 2>&1 || die "required tool '$tool' not found in PATH"
done

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

# 1. Build or locate osmund-headless .deb
if [[ -z "$DEB_PATH" ]]; then
  [[ -x "$BIN_PATH" ]] || die "osmund-headless binary not found at '$BIN_PATH'"
  log "Building native Debian package from ${BIN_PATH}"
  "${SCRIPT_DIR}/build-headless-deb.sh" \
    --version "$VERSION" \
    --arch "$ARCH" \
    --bin "$BIN_PATH" \
    --out-dir "${WORK}/deb"
  DEB_PATH="${WORK}/deb/osmund-headless_${VERSION}_${ARCH}.deb"
fi
[[ -r "$DEB_PATH" ]] || die "cannot read .deb package: $DEB_PATH"

# 2. Generate cloud-init provisioning seed + OSMUNDPKG ISO
SEED_DIR="${WORK}/cidata"
PKG_DIR="${WORK}/osmundpkg"
mkdir -p "$SEED_DIR" "$PKG_DIR"
cp "$DEB_PATH" "${PKG_DIR}/osmund-headless.deb"

cat > "${SEED_DIR}/meta-data" <<'EOF'
instance-id: osmund-headless-image-builder
local-hostname: osmund-headless
EOF

cat > "${SEED_DIR}/user-data" <<'EOF'
#cloud-config
manage_etc_hosts: true
package_update: false
package_upgrade: false
write_files:
  - path: /tmp/osmund-build.sh
    permissions: '0755'
    content: |
      #!/usr/bin/env bash
      set -euxo pipefail
      trap '' HUP
      trap 'echo "OSMUND_BUILD_FATAL_LINE=${LINENO}" >/dev/console 2>&1 || true; poweroff -f' ERR
      exec >/dev/console 2>&1
      echo "OSMUND_BUILD_STAGE=mount_pkg"
      mkdir -p /mnt/osmund-pkg
      mount -o ro /dev/disk/by-label/OSMUNDPKG /mnt/osmund-pkg

      echo "OSMUND_BUILD_STAGE=purge_bloat"
      export DEBIAN_FRONTEND=noninteractive
      APT_FAST=(-o Dpkg::Options::=--force-unsafe-io -o Dpkg::Options::=--force-confdef -o Dpkg::Options::=--force-confnew -o APT::Install-Recommends=false -o APT::Install-Suggests=false)
      # Mask Ubuntu Pro news/ESM ad hooks before apt runs
      systemctl mask apt-news.service esm-cache.service motd-news.timer motd-news.service 2>/dev/null || true
      rm -f /etc/apt/apt.conf.d/20apt-esm-hook.conf /etc/update-motd.d/88-esm-announce /etc/update-motd.d/91-contract-ua-esm-status || true

      apt-get "${APT_FAST[@]}" purge -y \
        snapd ubuntu-report popularity-contest whoopsie apport \
        multipath-tools fwupd modemmanager packagekit udisks2 \
        lxd-agent-loader lxd-installer landscape-common rsyslog \
        networkd-dispatcher sysstat update-notifier-common || true
      rm -rf /var/lib/snapd /var/cache/snapd /snap || true

      echo "OSMUND_BUILD_STAGE=install_delta"
      apt-get update -qq
      apt-get "${APT_FAST[@]}" install -y --no-install-recommends \
        bubblewrap podman uidmap slirp4netns \
        nftables openssh-server unattended-upgrades \
        btrfs-progs systemd-oomd \
        ripgrep fd-find jq bat git curl ca-certificates tmux

      echo "OSMUND_BUILD_STAGE=install_deb"
      dpkg --force-unsafe-io --force-confdef --force-confnew -i /mnt/osmund-pkg/osmund-headless.deb || apt-get "${APT_FAST[@]}" -f install -y --no-install-recommends
      umount /mnt/osmund-pkg

      echo "OSMUND_BUILD_STAGE=harden_and_tune"
      systemctl mask sleep.target suspend.target hibernate.target hybrid-sleep.target || true
      for u in ModemManager.service avahi-daemon.service bluetooth.service cups.service \
               cups-browsed.service fwupd.service multipathd.service packagekit.service \
               udisks2.service unattended-upgrades.service \
               plymouth-start.service plymouth-quit.service plymouth-quit-wait.service \
               iscsid.socket iscsid.service xfs_scrub_all.timer \
               netavark-dhcp-proxy.service netavark-dhcp-proxy.socket \
               polkit.service polkit-agent-helper.socket \
               e2scrub_reap.service setvtrgb.service grub2-common.service grub-initrd-fallback.service \
               apt-news.service esm-cache.service motd-news.timer motd-news.service; do
        systemctl mask "$u" 2>/dev/null || true
      done

      systemctl daemon-reload
      systemctl enable systemd-oomd nftables apt-daily.timer apt-daily-upgrade.timer \
        osmund-headless-tuning.service osmund-boot-health.service \
        osmund-deferred-reboot.timer osmund-headless-mcp.service osmund-llm-proxy.socket || true

      if [ -f /etc/default/grub ]; then
        sed -i 's/^GRUB_TIMEOUT=.*/GRUB_TIMEOUT=1/' /etc/default/grub || true
        sed -i 's/^GRUB_CMDLINE_LINUX_DEFAULT=.*/GRUB_CMDLINE_LINUX_DEFAULT="quiet noresume zswap.enabled=1 zswap.compressor=zstd zswap.zpool=zsmalloc zswap.max_pool_percent=25"/' /etc/default/grub || true
        update-grub || true
      fi

      echo "OS_TELEMETRY=0" >> /etc/environment
      apt-get autoremove -y --purge || true
      apt-get clean
      rm -rf /var/lib/apt/lists/* /tmp/osmund-build.sh /var/tmp/*

      cloud-init clean --logs || true
      rm -f /etc/machine-id
      : > /etc/machine-id
      fstrim -av || true
      sync

      echo "OSMUND_IMAGE_BUILD_SUCCESS=true"
      systemctl --no-block poweroff
runcmd:
  - [bash, /tmp/osmund-build.sh]
EOF

xorriso -as mkisofs \
  -output "${WORK}/cidata.iso" \
  -volid CIDATA \
  -joliet -rock \
  "${SEED_DIR}/user-data" \
  "${SEED_DIR}/meta-data" >/dev/null 2>&1

xorriso -as mkisofs \
  -output "${WORK}/osmundpkg.iso" \
  -volid OSMUNDPKG \
  -joliet -rock \
  "${PKG_DIR}/osmund-headless.deb" >/dev/null 2>&1

if [[ "$DRY_RUN" == "true" ]]; then
  mkdir -p "$OUT_DIR"
  cp "${WORK}/cidata.iso" "${OUT_DIR}/builder-cidata.iso"
  cp "${WORK}/osmundpkg.iso" "${OUT_DIR}/builder-osmundpkg.iso"
  log "Dry-run succeeded: rendered builder ISOs in ${OUT_DIR}"
  exit 0
fi

# 3. Resolve & SHA256-verify official Ubuntu 26.04 LTS cloud image
if [[ -z "$BASE_IMAGE" ]]; then
  mkdir -p "$CACHE_DIR"
  if [[ "$ARCH" == "amd64" ]]; then
    BASE_IMAGE="${CACHE_DIR}/ubuntu-26.04-server-cloudimg-amd64.img"
    URL="$CLOUD_IMG_AMD64_URL"
    EXPECTED_SHA="$CLOUD_IMG_AMD64_SHA256"
  else
    BASE_IMAGE="${CACHE_DIR}/ubuntu-26.04-server-cloudimg-arm64.img"
    URL="$CLOUD_IMG_ARM64_URL"
    EXPECTED_SHA="$CLOUD_IMG_ARM64_SHA256"
  fi
  if [[ ! -f "$BASE_IMAGE" ]]; then
    log "Downloading official Ubuntu 26.04 LTS (${ARCH}) cloud image"
    curl -fsSL -o "${BASE_IMAGE}.part" "$URL"
    printf '%s  %s\n' "$EXPECTED_SHA" "${BASE_IMAGE}.part" | sha256sum -c -
    mv "${BASE_IMAGE}.part" "$BASE_IMAGE"
  fi
fi
[[ -r "$BASE_IMAGE" ]] || die "base cloud image not readable: $BASE_IMAGE"

# 4. Prepare writable QCOW2 work disk and run QEMU provisioning
WORK_DISK="${WORK}/work.qcow2"
qemu-img create -f qcow2 -F qcow2 -b "$(realpath "$BASE_IMAGE")" "$WORK_DISK" 6G >/dev/null

QEMU_BIN="qemu-system-x86_64"
QEMU_ACCEL=(-accel tcg)
QEMU_CPU=(-cpu max)
if [[ "$ARCH" == "amd64" && "$(uname -m)" == "x86_64" && -r /dev/kvm && -w /dev/kvm ]]; then
  QEMU_ACCEL=(-enable-kvm)
  QEMU_CPU=(-cpu host)
elif [[ "$ARCH" == "arm64" ]]; then
  QEMU_BIN="qemu-system-aarch64"
  QEMU_ACCEL=(-machine virt -accel tcg)
  QEMU_CPU=(-cpu cortex-a72)
fi
command -v "$QEMU_BIN" >/dev/null 2>&1 || die "'$QEMU_BIN' not found in PATH"

BUILD_LOG="${WORK}/qemu-build.log"
log "Booting Ubuntu 26.04 LTS builder VM (${QEMU_BIN}, RAM=${VM_RAM_MB}M, vCPUs=${VM_CPUS})"
timeout --foreground "$TIMEOUT_SECS" "$QEMU_BIN" \
  "${QEMU_ACCEL[@]}" \
  "${QEMU_CPU[@]}" \
  -m "$VM_RAM_MB" \
  -smp "$VM_CPUS" \
  -display none \
  -monitor none \
  -serial "file:${BUILD_LOG}" \
  -no-reboot \
  -drive "file=${WORK_DISK},if=virtio,format=qcow2,cache=unsafe" \
  -drive "file=${WORK}/cidata.iso,if=virtio,media=cdrom,readonly=on" \
  -drive "file=${WORK}/osmundpkg.iso,if=virtio,media=cdrom,readonly=on" \
  -netdev user,id=net0 \
  -device virtio-net-pci,netdev=net0 \
  < /dev/null || true

if ! grep -q "OSMUND_IMAGE_BUILD_SUCCESS=true" "$BUILD_LOG"; then
  tail -n 60 "$BUILD_LOG" >&2
  die "QEMU image provisioning failed (see log above)"
fi

# 5. Flatten & compress sealed bootable QCOW2 + compute SHA256SUMS
mkdir -p "$OUT_DIR"
FINAL_IMG="${OUT_DIR}/osmund-headless-26.04-${ARCH}.qcow2"
log "Flattening and compressing sealed QCOW2 -> ${FINAL_IMG}"
if qemu-img convert -O qcow2 -c -o compression_type=zstd "$WORK_DISK" "$FINAL_IMG" 2>/dev/null; then
  :
else
  qemu-img convert -O qcow2 -c "$WORK_DISK" "$FINAL_IMG"
fi
DEST_DEB="${OUT_DIR}/osmund-headless_${VERSION}_${ARCH}.deb"
if [[ "$(realpath "$DEB_PATH")" != "$(realpath -m "$DEST_DEB")" ]]; then
  cp "$DEB_PATH" "$DEST_DEB"
fi
(
  cd "$OUT_DIR"
  sha256sum "$(basename "$FINAL_IMG")" "osmund-headless_${VERSION}_${ARCH}.deb" > SHA256SUMS
)
log "Built sealed bootable image: ${FINAL_IMG} ($(du -h "$FINAL_IMG" | awk '{print $1}'))"
