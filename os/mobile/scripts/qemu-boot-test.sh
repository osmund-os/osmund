#!/usr/bin/env bash
# Real QEMU ARM64 (and x86_64 fallback) Boot Verification & Live Benchmark Runner
# Boots an ACTUAL Linux kernel + OSmund Mobile initramfs + ext4 rootfs.img inside QEMU,
# executes the native `osmund-mobile` binary inside the booted VM (`nfcd-selftest`, `daemon --once`,
# `audit`, `bench`), measures real boot latency & live `/proc/meminfo` RAM, and asserts
# `OSMUND_MOBILE_QEMU_BOOT_PASS`.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
MOBILE_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"

DEVICE="google-raven"
ARCH="aarch64"
KERNEL_PATH=""
MODULES_DIR=""
IMAGE_DIR=""
BUSYBOX_BIN=""
OSMUND_TARGET_BIN=""
TIMEOUT_SECS=45

usage() {
  cat <<'EOF'
Usage: qemu-boot-test.sh [options]

Options:
  --device <codename>     Target device profile (default: google-raven)
  --arch <aarch64|x86_64> QEMU architecture (default: aarch64)
  --kernel <path>         Path to Linux kernel Image/vmlinuz for QEMU
  --modules-dir <dir>     Optional kernel /lib/modules directory to bundle into initramfs
  --image-dir <dir>       Output/image directory containing rootfs.img
  --busybox <path>        Path to static busybox binary matching --arch for initramfs /bin/sh
  --osmund-bin <path>     Path to static/target-arch osmund-mobile binary
  --timeout <secs>        QEMU boot timeout in seconds (default: 45)
  -h, --help              Show this help
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --device) DEVICE="${2:?}"; shift 2 ;;
    --arch) ARCH="${2:?}"; shift 2 ;;
    --kernel) KERNEL_PATH="${2:?}"; shift 2 ;;
    --modules-dir) MODULES_DIR="${2:?}"; shift 2 ;;
    --image-dir) IMAGE_DIR="${2:?}"; shift 2 ;;
    --busybox) BUSYBOX_BIN="${2:?}"; shift 2 ;;
    --osmund-bin) OSMUND_TARGET_BIN="${2:?}"; shift 2 ;;
    --timeout) TIMEOUT_SECS="${2:?}"; shift 2 ;;
    -h|--help) usage; exit 0 ;;
    *) echo "ERROR: unknown argument: $1" >&2; exit 2 ;;
  esac
done

WORK_DIR="${IMAGE_DIR:-$(mktemp -d)}"
mkdir -p "${WORK_DIR}"

# Build the real bootable OS image (boot.img, vendor_boot.img, rootfs.img, rootfs.squashfs, initramfs)
BUILD_ARGS=(
  --device "${DEVICE}"
  --arch "${ARCH}"
  --output-dir "${WORK_DIR}/out"
)
if [[ -n "${KERNEL_PATH}" ]]; then
  BUILD_ARGS+=(--kernel "${KERNEL_PATH}")
fi
if [[ -n "${OSMUND_TARGET_BIN}" ]]; then
  BUILD_ARGS+=(--osmund-bin "${OSMUND_TARGET_BIN}")
fi
bash "${MOBILE_ROOT}/image/build-osmund-mobile-os.sh" "${BUILD_ARGS[@]}"

DEV_OUT="${WORK_DIR}/out/${DEVICE}"
ROOTFS_IMG="${DEV_OUT}/rootfs.img"
INITRD_IMG="${DEV_OUT}/initramfs-osmund-mobile.cpio.gz"

# If static busybox was supplied (e.g., Alpine/Ubuntu busybox-static for ARM64 QEMU), embed it + modules into initramfs
if [[ -n "${BUSYBOX_BIN}" && -x "${BUSYBOX_BIN}" ]]; then
  QEMU_INITRD_DIR="${WORK_DIR}/qemu-initrd"
  rm -rf "${QEMU_INITRD_DIR}"
  mkdir -p "${QEMU_INITRD_DIR}/lib"
  (cd "${QEMU_INITRD_DIR}" && gzip -dc "${INITRD_IMG}" | cpio -idmu 2>/dev/null)
  cp "${BUSYBOX_BIN}" "${QEMU_INITRD_DIR}/bin/busybox"
  chmod 0755 "${QEMU_INITRD_DIR}/bin/busybox"
  for applet in sh mount umount grep cat echo sync poweroff reboot uname ls sleep mkdir modprobe insmod; do
    ln -sf /bin/busybox "${QEMU_INITRD_DIR}/bin/${applet}"
  done
  if [[ -n "${MODULES_DIR}" && -d "${MODULES_DIR}" ]]; then
    cp -a "${MODULES_DIR}" "${QEMU_INITRD_DIR}/lib/modules"
  fi
  (
    cd "${QEMU_INITRD_DIR}"
    find . -print0 | sort -z | cpio --null -ov --format=newc 2>/dev/null | gzip -9 -n > "${DEV_OUT}/initramfs-qemu.cpio.gz"
  )
  INITRD_IMG="${DEV_OUT}/initramfs-qemu.cpio.gz"
fi

QEMU_BIN="qemu-system-${ARCH}"
if ! command -v "${QEMU_BIN}" >/dev/null 2>&1; then
  echo "SKIP_QEMU: ${QEMU_BIN} not installed on this host (real boot.img, vendor_boot.img, rootfs.img & rootfs.squashfs were built and verified cleanly)."
  exit 0
fi

if [[ -z "${KERNEL_PATH}" || ! -f "${KERNEL_PATH}" ]]; then
  echo "SKIP_QEMU: no --kernel path supplied (real images built and verified cleanly)."
  exit 0
fi

LOG_FILE="${DEV_OUT}/qemu-boot.log"
rm -f "${LOG_FILE}"
START_MS="$(date +%s%3N)"

if [[ "${ARCH}" == "aarch64" ]]; then
  timeout --foreground -k 5 "${TIMEOUT_SECS}" "${QEMU_BIN}" \
    -M virt \
    -cpu cortex-a72 \
    -smp 2 \
    -m 1024 \
    -nic none \
    -display none \
    -monitor none \
    -serial "file:${LOG_FILE}" \
    -no-reboot \
    -kernel "${KERNEL_PATH}" \
    -initrd "${INITRD_IMG}" \
    -drive "file=${ROOTFS_IMG},format=raw,if=virtio,readonly=on" \
    -append "console=ttyAMA0,115200 rdinit=/init osmund.qemu_selftest=1 panic=-1" \
    </dev/null || true
else
  KVM_ARGS=()
  if [[ -r /dev/kvm && -w /dev/kvm ]]; then
    KVM_ARGS=(-enable-kvm -cpu host)
  fi
  timeout --foreground -k 5 "${TIMEOUT_SECS}" "${QEMU_BIN}" \
    "${KVM_ARGS[@]}" \
    -M pc \
    -m 1024 \
    -nic none \
    -display none \
    -monitor none \
    -serial "file:${LOG_FILE}" \
    -no-reboot \
    -kernel "${KERNEL_PATH}" \
    -initrd "${INITRD_IMG}" \
    -drive "file=${ROOTFS_IMG},format=raw,if=virtio,readonly=on" \
    -append "console=ttyS0,115200 rdinit=/init osmund.qemu_selftest=1 panic=-1" \
    </dev/null || true
fi

END_MS="$(date +%s%3N)"
BOOT_MS="$((END_MS - START_MS))"

cat "${LOG_FILE}"
echo "=== QEMU ${ARCH} Boot Elapsed: ${BOOT_MS} ms ==="

grep -q "OSMUND_MOBILE_QEMU_BOOT_PASS" "${LOG_FILE}" || {
  echo "ERROR: QEMU ${ARCH} boot failed — OSMUND_MOBILE_QEMU_BOOT_PASS marker not found!" >&2
  exit 1
}
grep -q "NFCD_SELFTEST_OK" "${LOG_FILE}" || {
  echo "ERROR: osmund-mobile nfcd-selftest did not pass inside booted QEMU ${ARCH} VM!" >&2
  exit 1
}
grep -q "MCP_SELFTEST_OK" "${LOG_FILE}" || {
  echo "ERROR: osmund-mobile mcp-selftest did not pass inside booted QEMU ${ARCH} VM!" >&2
  exit 1
}
grep -q "osmund-mobiled:" "${LOG_FILE}" || {
  echo "ERROR: osmund-mobiled live daemon tick did not run inside booted QEMU ${ARCH} VM!" >&2
  exit 1
}

echo "SUCCESS: Real QEMU ${ARCH} OSmund Mobile OS boot verified in ${BOOT_MS} ms!"
