#!/usr/bin/env bash
# OSmund Mobile OS Image Builder for QEMU (Rootless-Capable)
# These images boot in QEMU only. They carry no phone kernel or device tree and
# must NOT be flashed to a phone. Produces:
#   - boot.img                      (Android Boot Image v4, verified by mkbootimg_v4.py)
#   - vendor_boot.img               (Android Vendor Boot Image v4 + compiled DTB + bootconfig)
#   - initramfs-osmund-mobile.cpio.gz (real bootable /init with rootfs mount & switch_root)
#   - rootfs.img                    (real ext4 filesystem via mkfs.ext4 -d, verified with e2fsck -fn)
#   - rootfs.squashfs               (immutable zstd SquashFS system image)
#   - SHA256SUMS + image-manifest.json
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
MOBILE_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
REPO_ROOT="$(cd "${MOBILE_ROOT}/../.." && pwd)"

DEVICE="google-raven"
TRACK=""
THEME="dark"
ARCH="aarch64"
KERNEL_IMAGE=""
OSMUND_BIN=""
TELEPHONY_BIN=""
MODEMD_BIN=""
SOUND_BIN=""
LIMITER_LIB=""
CLOCK_BIN=""
NOTIFY_BIN=""
BATTERY_BIN=""
TEXT_BIN=""
ANDROID_BINS=""
BLUETOOTH_BIN=""
KEYS_BIN=""
CAMERA_BIN=""
ASSISTANT_BIN=""
FILES_BIN=""
EVERYDAY_BIN=""
FLEA_DEB=""
ROOTFS_SIZE_MB=64
OUTPUT_DIR="${MOBILE_ROOT}/out/images"

usage() {
  cat <<'EOF'
Usage: build-osmund-mobile-os.sh [options]

Options:
  --device <codename>       Target phone codename (default: google-raven; supports any built-in device)
  --track <track>           Track override (default: device's Native Linux track)
  --theme <dark|light>      Default theme (default: dark / osmund-liquid-glass + osmund-admiralty)
  --arch <aarch64|x86_64>   Target CPU architecture (default: aarch64)
  --kernel <path>           Path to real Linux kernel Image / Image.gz / vmlinuz (optional placeholder if omitted)
  --osmund-bin <path>       Path to pre-built target-arch osmund-mobile binary
  --telephony-bin <path>    Path to pre-built target-arch osmund-telephony binary (calls, texts, contacts)
  --modemd-bin <path>       Path to pre-built target-arch osmund-modemd binary (the modem; Pixel 6 Pro)
  --sound-bin <path>        Path to pre-built target-arch osmund-sound binary (sound processor and speakers)
  --limiter-lib <path>      Path to pre-built target-arch osmund_limiter.so (louder speakers, same peaks)
  --keys-bin <path>         Path to pre-built target-arch osmund-keys binary (the on-screen keyboard's typist)
  --notify-bin <path>       Path to pre-built target-arch osmund-notify binary (notifications)
  --battery-bin <path>      Path to pre-built target-arch osmund-battery binary (what used the battery, a slower processor in the dark)
  --clock-bin <path>        Path to pre-built target-arch osmund-clock binary (alarms, timers, stopwatch)
  --android-bins <dir>      Folder with target-arch osmund-android-apps, -sandbox and -bridge (Android apps, without Android)
  --bluetooth-bin <path>    Path to pre-built target-arch osmund-bluetooth binary (pairing, headphones)
  --text-bin <path>         Path to pre-built target-arch osmund-text binary (links, numbers and addresses in text)
  --camera-bin <path>       Path to pre-built target-arch osmund-camera binary (photos and video)
  --files-bin <path>        Path to pre-built target-arch osmund-files binary (the Files app)
  --everyday-bin <path>     Path to pre-built target-arch osmund-everyday binary (Calculator, Notes, Calendar, Weather)
  --flea-deb <path>         Flea's package for the target arch: its engine, for the Files app
  --assistant-bin <path>    Path to pre-built target-arch osmund-assistant binary (commands, voice, AI)
  --rootfs-size-mb <N>      ext4 rootfs.img size in MiB (default: 64)
  --output-dir <dir>        Output directory (default: os/mobile/out/images)
  -h, --help                Show this help
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --device) DEVICE="${2:?}"; shift 2 ;;
    --track) TRACK="${2:?}"; shift 2 ;;
    --theme) THEME="${2:?}"; shift 2 ;;
    --arch) ARCH="${2:?}"; shift 2 ;;
    --kernel) KERNEL_IMAGE="${2:?}"; shift 2 ;;
    --osmund-bin) OSMUND_BIN="${2:?}"; shift 2 ;;
    --telephony-bin) TELEPHONY_BIN="${2:?}"; shift 2 ;;
    --modemd-bin) MODEMD_BIN="${2:?}"; shift 2 ;;
    --sound-bin) SOUND_BIN="${2:?}"; shift 2 ;;
    --limiter-lib) LIMITER_LIB="${2:?}"; shift 2 ;;
    --clock-bin) CLOCK_BIN="${2:?}"; shift 2 ;;
    --android-bins) ANDROID_BINS="${2:?}"; shift 2 ;;
    --notify-bin) NOTIFY_BIN="${2:?}"; shift 2 ;;
    --bluetooth-bin) BLUETOOTH_BIN="${2:?}"; shift 2 ;;
    --battery-bin) BATTERY_BIN="${2:?}"; shift 2 ;;
    --text-bin) TEXT_BIN="${2:?}"; shift 2 ;;
    --keys-bin) KEYS_BIN="${2:?}"; shift 2 ;;
    --camera-bin) CAMERA_BIN="${2:?}"; shift 2 ;;
    --assistant-bin) ASSISTANT_BIN="${2:?}"; shift 2 ;;
    --files-bin) FILES_BIN="${2:?}"; shift 2 ;;
    --everyday-bin) EVERYDAY_BIN="${2:?}"; shift 2 ;;
    --flea-deb) FLEA_DEB="${2:?}"; shift 2 ;;
    --rootfs-size-mb) ROOTFS_SIZE_MB="${2:?}"; shift 2 ;;
    --output-dir) OUTPUT_DIR="${2:?}"; shift 2 ;;
    -h|--help) usage; exit 0 ;;
    *) echo "ERROR: unknown argument: $1" >&2; exit 2 ;;
  esac
done

# Build host CLI to render deterministic configs
HOST_CLI="${MOBILE_ROOT}/target/release/osmund-mobile"
if [[ ! -x "${HOST_CLI}" ]]; then
  cargo build --manifest-path "${MOBILE_ROOT}/Cargo.toml" --release --quiet
fi

CLI_ARGS=(--device "${DEVICE}")
if [[ -n "${TRACK}" ]]; then
  CLI_ARGS+=(--track "${TRACK}")
fi

OUT_DEV="${OUTPUT_DIR}/${DEVICE}"
ROOTFS_DIR="${OUT_DEV}/rootfs-tree"
INITRD_DIR="${OUT_DEV}/initramfs-tree"
rm -rf "${ROOTFS_DIR}" "${INITRD_DIR}"
mkdir -p \
  "${OUT_DEV}" \
  "${ROOTFS_DIR}"/{bin,sbin,dev,proc,sys,tmp,run/osmund,var/lib/osmund/apps,lib/firmware} \
  "${ROOTFS_DIR}"/etc/{osmund/mobile,systemd/system,systemd/sleep.conf.d,nftables.d,udev/rules.d,wireplumber/main.lua.d,NetworkManager/conf.d} \
  "${ROOTFS_DIR}"/usr/{local/bin,lib/osmund,libexec/osmund,share/osmund/mobile/shell,share/osmund/mobile/quickshell,share/osmund/brand/svg,share/osmund/brand/wallpapers} \
  "${INITRD_DIR}"/{bin,sbin,dev,proc,sys,newroot,etc}

# 1. Populate real OSmund Mobile Linux OS identity & configuration overlay
cat > "${ROOTFS_DIR}/etc/os-release" <<EOF
NAME="OSmund Mobile"
VERSION="26.04 LTS (Native Linux)"
ID=osmund-mobile
ID_LIKE=ubuntu debian
PRETTY_NAME="OSmund Mobile 26.04 LTS (${DEVICE}, ${ARCH})"
HOME_URL="https://osmund.uk"
PRIVACY_POLICY_URL="https://osmund.uk/trust"
OSMUND_DEVICE="${DEVICE}"
OSMUND_HOST_OS="native-linux"
OSMUND_AI_IDLE_RAM_MB="0"
EOF

cat > "${ROOTFS_DIR}/etc/hostname" <<EOF
osmund-mobile-${DEVICE}
EOF

# Copy static rootfs overlay (systemd services, udev, WirePlumber audio, NetworkManager privacy, sleep, Waydroid LXC)
if [[ -d "${MOBILE_ROOT}/rootfs-overlay" ]]; then
  cp -a "${MOBILE_ROOT}/rootfs-overlay/." "${ROOTFS_DIR}/"
  # `cp -a` copies the checkout's directory modes (775 under umask 002) onto /etc, /usr, ...
  # sshd, sudo and systemd expect 755 system directories, so normalise every overlay directory.
  (cd "${MOBILE_ROOT}/rootfs-overlay" && find . -type d -print0) | while IFS= read -r -d '' d; do
    chmod 0755 "${ROOTFS_DIR}/${d#./}"
  done
fi

# Render tailored device-specific configs via osmund-mobile CLI
"${HOST_CLI}" render-config "${CLI_ARGS[@]}" --theme "${THEME}" \
  > "${ROOTFS_DIR}/etc/osmund/mobile/osmund-wm-mobile.conf"
"${HOST_CLI}" render-sandbox-slice "${CLI_ARGS[@]}" \
  > "${ROOTFS_DIR}/etc/systemd/system/osmund-android-sandbox.slice"
"${HOST_CLI}" render-sandbox-nft "${CLI_ARGS[@]}" \
  > "${ROOTFS_DIR}/etc/nftables.d/99-osmund-android-sandbox.nft"
"${HOST_CLI}" status "${CLI_ARGS[@]}" --theme "${THEME}" --json \
  > "${ROOTFS_DIR}/run/osmund/mobile-state.json"
"${HOST_CLI}" audit "${CLI_ARGS[@]}" \
  > "${ROOTFS_DIR}/etc/osmund/mobile/ce-plus-audit.txt"
"${HOST_CLI}" payments "${CLI_ARGS[@]}" \
  > "${ROOTFS_DIR}/etc/osmund/mobile/uk-payments-report.txt"
"${HOST_CLI}" wallet "${CLI_ARGS[@]}" \
  > "${ROOTFS_DIR}/etc/osmund/mobile/wallet-report.txt"
"${HOST_CLI}" runtimes "${CLI_ARGS[@]}" \
  > "${ROOTFS_DIR}/etc/osmund/mobile/app-runtimes-report.txt"

# Stage canonical OSmund phone UI (`core/ui/quickshell` with OSMUND_FORM=phone),
# ALL brand wallpapers, and ALL 33 desktop themes + theme switcher into `/usr/share/osmund/themes/`.
mkdir -p "${ROOTFS_DIR}/usr/share/osmund/themes" "${ROOTFS_DIR}/usr/local/bin"
cp -a "${REPO_ROOT}/core/ui/quickshell/." "${ROOTFS_DIR}/usr/share/osmund/mobile/quickshell/"
# The menu is the desktop's own file: it says which entries a phone has (docs/MENU.md)
install -Dm 0644 "${REPO_ROOT}/os/linux/overlay/usr/share/obuntu/menu/obuntu-menu.json" "${ROOTFS_DIR}/usr/share/obuntu/menu/obuntu-menu.json"
cp "${REPO_ROOT}/core/brand/wallpapers/"*.png \
   "${ROOTFS_DIR}/usr/share/osmund/brand/wallpapers/"
if [[ -d "${REPO_ROOT}/core/themes/linux" ]]; then
  cp -a "${REPO_ROOT}/core/themes/linux/." "${ROOTFS_DIR}/usr/share/osmund/themes/"
fi
if [[ -d "${REPO_ROOT}/os/linux/overlay/usr/share/obuntu/themes" ]]; then
  cp -a "${REPO_ROOT}/os/linux/overlay/usr/share/obuntu/themes/." "${ROOTFS_DIR}/usr/share/osmund/themes/"
fi
if [[ -f "${REPO_ROOT}/os/linux/overlay/usr/local/bin/obuntu-theme-set" ]]; then
  cp "${REPO_ROOT}/os/linux/overlay/usr/local/bin/obuntu-theme-set" "${ROOTFS_DIR}/usr/local/bin/osmund-theme-set"
  chmod 0755 "${ROOTFS_DIR}/usr/local/bin/osmund-theme-set"
  ln -sf osmund-theme-set "${ROOTFS_DIR}/usr/local/bin/obuntu-theme-set"
fi

# Keep legacy mobile shell files & official OSmund brand SVGs + profiles + TRUST.md
cp -L "${MOBILE_ROOT}/shell/"*.qml "${MOBILE_ROOT}/shell/"*.js "${ROOTFS_DIR}/usr/share/osmund/mobile/shell/"
cp "${REPO_ROOT}/core/brand/svg/osmund-logo-dark.svg" \
   "${REPO_ROOT}/core/brand/svg/osmund-logo-light.svg" \
   "${REPO_ROOT}/core/brand/svg/osmund-wordmark-dark.svg" \
   "${REPO_ROOT}/core/brand/svg/osmund-wordmark-light.svg" \
   "${ROOTFS_DIR}/usr/share/osmund/brand/svg/"
cp "${MOBILE_ROOT}/profiles/"*.toml "${ROOTFS_DIR}/etc/osmund/mobile/"
cp "${REPO_ROOT}/TRUST.md" "${ROOTFS_DIR}/etc/osmund/mobile/TRUST.md"
chmod 0755 "${ROOTFS_DIR}/usr/lib/osmund/"* 2>/dev/null || true
chmod 0755 "${ROOTFS_DIR}/usr/lib/osmund/mobile-phone-session" 2>/dev/null || true

# Pre-enable graphical Get Started GUI + mobile shell + USB gadget keeper & mask tty1 console
mkdir -p "${ROOTFS_DIR}/etc/systemd/system/graphical.target.wants" \
         "${ROOTFS_DIR}/etc/systemd/system/multi-user.target.wants"
ln -sf /etc/systemd/system/osmund-wm-mobile.service "${ROOTFS_DIR}/etc/systemd/system/graphical.target.wants/osmund-wm-mobile.service"
ln -sf /etc/systemd/system/osmund-phone.service "${ROOTFS_DIR}/etc/systemd/system/graphical.target.wants/osmund-phone.service"
ln -sf /etc/systemd/system/osmund-touch.service "${ROOTFS_DIR}/etc/systemd/system/graphical.target.wants/osmund-touch.service"
ln -sf /etc/systemd/system/osmund-boot-ok.service "${ROOTFS_DIR}/etc/systemd/system/graphical.target.wants/osmund-boot-ok.service"
ln -sf /etc/systemd/system/osmund-usb-gadget.service "${ROOTFS_DIR}/etc/systemd/system/multi-user.target.wants/osmund-usb-gadget.service"
ln -sf /etc/systemd/system/osmund-mobile-keys.service "${ROOTFS_DIR}/etc/systemd/system/multi-user.target.wants/osmund-mobile-keys.service"
mkdir -p "${ROOTFS_DIR}/etc/systemd/system/timers.target.wants"
ln -sf /etc/systemd/system/osmund-battery.timer "${ROOTFS_DIR}/etc/systemd/system/timers.target.wants/osmund-battery.timer"
ln -sf /etc/systemd/system/osmund-clock-wake.path "${ROOTFS_DIR}/etc/systemd/system/multi-user.target.wants/osmund-clock-wake.path"
mkdir -p "${ROOTFS_DIR}/etc/systemd/system/sockets.target.wants"
ln -sf /etc/systemd/system/osmund-apps.socket "${ROOTFS_DIR}/etc/systemd/system/sockets.target.wants/osmund-apps.socket"
ln -sf /etc/systemd/system/osmund-grow-root.service "${ROOTFS_DIR}/etc/systemd/system/multi-user.target.wants/osmund-grow-root.service"
ln -sf /usr/lib/systemd/system/graphical.target "${ROOTFS_DIR}/etc/systemd/system/default.target"
ln -sf /dev/null "${ROOTFS_DIR}/etc/systemd/system/getty@tty1.service"

# Stage target-architecture `osmund-mobile` binary into /usr/local/bin/osmund-mobile
if [[ -n "${OSMUND_BIN}" && -x "${OSMUND_BIN}" ]]; then
  cp "${OSMUND_BIN}" "${ROOTFS_DIR}/usr/local/bin/osmund-mobile"
  chmod 0755 "${ROOTFS_DIR}/usr/local/bin/osmund-mobile"
elif [[ "${ARCH}" == "$(uname -m)" ]]; then
  cp "${HOST_CLI}" "${ROOTFS_DIR}/usr/local/bin/osmund-mobile"
  chmod 0755 "${ROOTFS_DIR}/usr/local/bin/osmund-mobile"
fi

# The fingerprint reader's program, built beside it. Off on the phone until its owner turns it on
fingerprint_bin="$(dirname "${OSMUND_BIN:-${HOST_CLI}}")/osmund-fingerprint"
if [[ -x "${fingerprint_bin}" && ( -n "${OSMUND_BIN}" || "${ARCH}" == "$(uname -m)" ) ]]; then
  install -m 0755 "${fingerprint_bin}" "${ROOTFS_DIR}/usr/local/bin/osmund-fingerprint"
fi

# Calls, texts and contacts. /usr/lib/osmund/telephony starts it.
if [[ -n "${TELEPHONY_BIN}" ]]; then
  install -m 0755 "${TELEPHONY_BIN}" "${ROOTFS_DIR}/usr/local/bin/osmund-telephony"
fi

# The modem and sound services, switched on when their programs are there. They skip themselves on a phone
# without Google's files (docs/MODEM.md), which are never part of an image.
stage_service() {
  local bin="$1" name="$2" unit
  shift 2
  [[ -n "${bin}" ]] || return 0
  install -m 0755 "${bin}" "${ROOTFS_DIR}/usr/local/bin/${name}"
  for unit in "$@"; do
    ln -sf "/etc/systemd/system/${unit}.service" \
      "${ROOTFS_DIR}/etc/systemd/system/multi-user.target.wants/${unit}.service"
  done
}
stage_service "${SOUND_BIN}" osmund-sound osmund-aoc osmund-speakers
stage_service "${MODEMD_BIN}" osmund-modemd osmund-modem osmund-modemd
stage_service "${BATTERY_BIN}" osmund-battery osmund-battery-use
if [[ -n "${LIMITER_LIB}" ]]; then
  install -D -m 0644 "${LIMITER_LIB}" "${ROOTFS_DIR}/usr/lib/osmund/ladspa/osmund_limiter.so"
fi

# Alarms, timers and the stopwatch. /usr/lib/osmund/clock starts it.
if [[ -n "${CLOCK_BIN}" ]]; then
  install -m 0755 "${CLOCK_BIN}" "${ROOTFS_DIR}/usr/local/bin/osmund-clock"
fi
# Notifications. /usr/lib/osmund/notify starts it.
if [[ -n "${NOTIFY_BIN}" ]]; then
  install -m 0755 "${NOTIFY_BIN}" "${ROOTFS_DIR}/usr/local/bin/osmund-notify"
fi
if [[ -n "${BLUETOOTH_BIN}" ]]; then
  install -m 0755 "${BLUETOOTH_BIN}" "${ROOTFS_DIR}/usr/local/bin/osmund-bluetooth"
fi
if [[ -n "${TEXT_BIN}" ]]; then
  install -m 0755 "${TEXT_BIN}" "${ROOTFS_DIR}/usr/local/bin/osmund-text"
fi
# Android apps: the installer, the container and the windows. Android itself is an image of its own.
if [[ -n "${ANDROID_BINS}" ]]; then
  for part in apps sandbox bridge; do
    install -m 0755 "${ANDROID_BINS}/osmund-android-${part}" "${ROOTFS_DIR}/usr/local/bin/osmund-android-${part}"
  done
  ln -sf /etc/systemd/system/osmund-android.service \
    "${ROOTFS_DIR}/etc/systemd/system/multi-user.target.wants/osmund-android.service"
fi
if [[ -n "${KEYS_BIN}" ]]; then
  install -m 0755 "${KEYS_BIN}" "${ROOTFS_DIR}/usr/local/bin/osmund-keys"
fi

# Simple commands, voice and AI. /usr/lib/osmund/assistant starts it. AI and the microphone are off until
# the owner turns them on, and no speech engine is included.
if [[ -n "${ASSISTANT_BIN}" ]]; then
  install -m 0755 "${ASSISTANT_BIN}" "${ROOTFS_DIR}/usr/local/bin/osmund-assistant"
fi

# Files. /usr/lib/osmund/files starts it. Of Flea (MIT) only the engine is taken, never its window, with its
# licence and the notices of what is built into it: both must go wherever the program goes.
if [[ -n "${FILES_BIN}" ]]; then
  install -m 0755 "${FILES_BIN}" "${ROOTFS_DIR}/usr/local/bin/osmund-files"
fi
# Calculator, Notes, Calendar and Weather. /usr/lib/osmund/everyday starts it. Weather is made up until a source is set.
if [[ -n "${EVERYDAY_BIN}" ]]; then
  install -m 0755 "${EVERYDAY_BIN}" "${ROOTFS_DIR}/usr/local/bin/osmund-everyday"
fi
if [[ -n "${FLEA_DEB}" ]]; then
  flea="$(mktemp -d)"
  dpkg-deb -x "${FLEA_DEB}" "${flea}"
  install -m 0755 "${flea}/usr/bin/flea" "${ROOTFS_DIR}/usr/lib/osmund/flea"
  install -D -m 0644 -t "${ROOTFS_DIR}/usr/share/doc/osmund-flea" "${flea}/usr/share/licenses/flea/LICENSE" "${flea}/usr/share/licenses/flea/THIRD-PARTY-LICENSES.txt"
  rm -rf "${flea}"
fi

# Photos and video. /usr/lib/osmund/camera starts it. The sensor's settings files are Google's and
# made from each owner's own factory image (osmund-camera-settings): never in an image.
if [[ -n "${CAMERA_BIN}" ]]; then
  install -m 0755 "${CAMERA_BIN}" "${ROOTFS_DIR}/usr/local/bin/osmund-camera"
fi
if [[ -e "${ROOTFS_DIR}/usr/lib/firmware/osmund/camera" ]]; then
  echo "error: the camera's settings files must not be in an image" >&2
  exit 1
fi

# 2. Create real executable `/init` inside initramfs (mounts proc/sys/dev, mounts ext4 rootfs, runs osmund-mobile)
cat > "${INITRD_DIR}/init" <<'EOF'
#!/bin/sh
set -eu
mount -t proc proc /proc 2>/dev/null || true
mount -t sysfs sysfs /sys 2>/dev/null || true
mount -t devtmpfs devtmpfs /dev 2>/dev/null || true

echo "=== OSmund Mobile Native Linux Early Init ==="
echo "Kernel: $(uname -srm)"

# Load block & ext4 modules when kernel builds them as loadable modules (e.g. linux-virt)
for mod in virtio_pci_modern_dev virtio_pci_legacy_dev virtio_pci virtio_mmio virtio_blk crc16 crc32c_generic mbcache jbd2 ext4; do
  modprobe "$mod" 2>/dev/null || true
done

# Wait briefly for block device uevent settlement
ROOT_DEV=""
for _try in 1 2 3 4 5; do
  for dev in /dev/vda /dev/vda1 /dev/sda1 /dev/mmcblk0p2; do
    if [ -b "$dev" ]; then
      ROOT_DEV="$dev"
      break
    fi
  done
  [ -n "$ROOT_DEV" ] && break
  sleep 1
done

if [ -n "$ROOT_DEV" ]; then
  echo "Mounting OSmund Mobile rootfs from $ROOT_DEV..."
  mount -t ext4 -o ro "$ROOT_DEV" /newroot || mount -t ext4 "$ROOT_DEV" /newroot
  if [ -f /newroot/etc/os-release ]; then
    grep -E '^(PRETTY_NAME|OSMUND_DEVICE|OSMUND_HOST_OS|OSMUND_AI_IDLE_RAM_MB)=' /newroot/etc/os-release || true
  fi
  if [ -x /newroot/usr/local/bin/osmund-mobile ]; then
    /newroot/usr/local/bin/osmund-mobile nfcd-selftest
    /newroot/usr/local/bin/osmund-mobile mcp-selftest --device google-raven
    /newroot/usr/local/bin/osmund-mobile daemon --once --state-out /tmp/mobile-state.json
    cat /tmp/mobile-state.json
    /newroot/usr/local/bin/osmund-mobile audit --device google-raven
    /newroot/usr/local/bin/osmund-mobile bench --device google-raven
  fi
  echo "OSMUND_MOBILE_QEMU_BOOT_PASS"
fi

if grep -q "osmund.qemu_selftest=1" /proc/cmdline 2>/dev/null; then
  sync
  poweroff -f 2>/dev/null || reboot -f 2>/dev/null || exit 0
fi

exec /bin/sh
EOF
chmod 0755 "${INITRD_DIR}/init"

# Pack initramfs cpio.gz (works rootless!)
(
  cd "${INITRD_DIR}"
  find . -print0 | sort -z | cpio --null -ov --format=newc 2>/dev/null | gzip -9 -n > "${OUT_DEV}/initramfs-osmund-mobile.cpio.gz"
)

# 3. Build REAL populated ext4 `rootfs.img` (rootless via mkfs.ext4 -d) and verify with e2fsck -fn!
ROOTFS_IMG="${OUT_DEV}/rootfs.img"
rm -f "${ROOTFS_IMG}"
truncate -s "${ROOTFS_SIZE_MB}M" "${ROOTFS_IMG}"
/usr/sbin/mkfs.ext4 -q -F -L "osmund-mobile" -d "${ROOTFS_DIR}" "${ROOTFS_IMG}"
/usr/sbin/e2fsck -fn "${ROOTFS_IMG}" >/dev/null

# 4. Build immutable zstd SquashFS image (`rootfs.squashfs`)
SQUASH_IMG="${OUT_DEV}/rootfs.squashfs"
rm -f "${SQUASH_IMG}"
mksquashfs "${ROOTFS_DIR}" "${SQUASH_IMG}" -comp zstd -noappend -quiet

# 5. Compile GS101 / target DTB & pack byte-accurate Android Boot Image v4 (`boot.img` + `vendor_boot.img`)
bash "${SCRIPT_DIR}/gs101-kernel-bringup.sh" --dtb-only --output-dir "${OUT_DEV}/bringup" >/dev/null
DTB_PATH="${OUT_DEV}/bringup/dtb/gs101-raven.dtb"

KERNEL_STAGE="${OUT_DEV}/Image.gz"
if [[ -n "${KERNEL_IMAGE}" && -f "${KERNEL_IMAGE}" ]]; then
  cp "${KERNEL_IMAGE}" "${KERNEL_STAGE}"
else
  # Deterministic GKI ARM64 kernel header placeholder when building offline without kernel tarball
  python3 - "${KERNEL_STAGE}" <<'PY'
import gzip, pathlib, struct, sys
# ARM64 Linux kernel Image header (magic "ARM\x64" at offset 0x38)
hdr = bytearray(64)
struct.pack_into("<I", hdr, 0x38, 0x644D5241)
pathlib.Path(sys.argv[1]).write_bytes(gzip.compress(bytes(hdr), mtime=0))
PY
fi

CMDLINE="console=ttySAC0,115200n8 root=LABEL=osmund-mobile rw osmund.mobile=1 osmund.device=${DEVICE}"
BOOTCONFIG="androidboot.hardware=${DEVICE}
androidboot.osmund_mobile=1
androidboot.host_os=native-linux
"

python3 "${SCRIPT_DIR}/mkbootimg_v4.py" pack-boot \
  --kernel "${KERNEL_STAGE}" \
  --ramdisk "${OUT_DEV}/initramfs-osmund-mobile.cpio.gz" \
  --cmdline "${CMDLINE}" \
  --output "${OUT_DEV}/boot.img"

python3 "${SCRIPT_DIR}/mkbootimg_v4.py" pack-vendor-boot \
  --vendor-ramdisk "${OUT_DEV}/initramfs-osmund-mobile.cpio.gz" \
  --dtb "${DTB_PATH}" \
  --board "${DEVICE}" \
  --cmdline "${CMDLINE}" \
  --bootconfig "${BOOTCONFIG}" \
  --output "${OUT_DEV}/vendor_boot.img"

# 6. Strictly verify generated boot.img & vendor_boot.img v4 headers!
python3 "${SCRIPT_DIR}/mkbootimg_v4.py" verify \
  --boot "${OUT_DEV}/boot.img" \
  --vendor-boot "${OUT_DEV}/vendor_boot.img"

# 7. Emit SHA256SUMS + image-manifest.json
(
  cd "${OUT_DEV}"
  sha256sum boot.img vendor_boot.img initramfs-osmund-mobile.cpio.gz rootfs.img rootfs.squashfs > SHA256SUMS
)

cat > "${OUT_DEV}/image-manifest.json" <<EOF
{
  "device": "${DEVICE}",
  "arch": "${ARCH}",
  "host_os": "native-linux",
  "boot_img_version": 4,
  "rootfs_fs": "ext4+squashfs-zstd",
  "rootfs_size_mb": ${ROOTFS_SIZE_MB},
  "ai_idle_ram_mb": 0,
  "integrity_spoofing_forbidden": true
}
EOF

echo "SUCCESS: Built OSmund Mobile QEMU test images (not for flashing) in ${OUT_DEV}:"
ls -lh "${OUT_DEV}"/{boot.img,vendor_boot.img,initramfs-osmund-mobile.cpio.gz,rootfs.img,rootfs.squashfs}
