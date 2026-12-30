#!/usr/bin/env bash
# OSmund Mobile Multi-Device GitHub Release Packager (`mobile-v*`)
# Produces flat release assets compatible with `https://osmund.uk/mobile/install/` & WebUSB Fastboot:
#   osmund-mobile-<device>-boot.img
#   osmund-mobile-<device>-vendor_boot.img
#   osmund-mobile-<device>-rootfs.img
#   osmund-mobile-<device>-rootfs.squashfs
#   SHA256SUMS
#   manifest.json
# Automatically cleans up intermediate build trees to keep disk usage lean.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
MOBILE_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"

TAG="mobile-v0.1.0-dev"
KERNEL_PATH=""
OSMUND_BIN=""
OUT_DIR=""
PREVIEW_MODE="0"
DEVICES=("google-raven" "qualcomm-fairphone5" "google-pixel-modern")

usage() {
  cat <<'EOF'
Usage: package-mobile-release.sh [options]

Options:
  --tag <mobile-vX.Y.Z>    Release tag (default: mobile-v0.1.0-dev)
  --kernel <path>          Optional ARM64 Linux kernel Image/vmlinuz
  --osmund-bin <path>      Optional static aarch64 osmund-mobile ELF binary
  --output-dir <dir>       Output directory for release artifacts (required)
  --devices <csv>          Comma-separated device list (default: google-raven,qualcomm-fairphone5,google-pixel-modern)
  -h, --help               Show this help
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --tag) TAG="${2:?}"; shift 2 ;;
    --kernel) KERNEL_PATH="${2:?}"; shift 2 ;;
    --osmund-bin) OSMUND_BIN="${2:?}"; shift 2 ;;
    --output-dir) OUT_DIR="${2:?}"; shift 2 ;;
    --devices)
      IFS=',' read -r -a DEVICES <<< "${2:?}"
      shift 2
      ;;
    --preview)
      PREVIEW_MODE="1"
      shift
      ;;
    -h|--help) usage; exit 0 ;;
    *) echo "ERROR: unknown argument: $1" >&2; exit 2 ;;
  esac
done

if [[ -z "${OUT_DIR}" ]]; then
  echo "ERROR: --output-dir is required" >&2
  exit 2
fi

# A stable release is offered to real phones by https://osmund.uk/mobile/install/, so only
# images that have booted on that phone may be packaged unless --preview is explicitly passed.
if [[ "${PREVIEW_MODE}" != "1" ]]; then
python3 - "${MOBILE_ROOT}/image/hardware-tested.json" "${DEVICES[@]}" <<'PY'
import json, sys
tested = json.load(open(sys.argv[1], encoding="utf-8"))["devices"]
untested = [d for d in sys.argv[2:] if d not in tested]
if untested:
    sys.exit("ERROR: no image has booted on real hardware for: " + ", ".join(untested) + ". Refusing to package a stable release.")
PY
else
  echo "INFO: Packaging QEMU-verified --preview pre-release for: ${DEVICES[*]}"
fi

mkdir -p "${OUT_DIR}"
WORK_TMP="$(mktemp -d)"
trap 'rm -rf "${WORK_TMP}"' EXIT

for dev in "${DEVICES[@]}"; do
  BUILD_ARGS=(
    --device "${dev}"
    --arch aarch64
    --output-dir "${WORK_TMP}/stage"
  )
  if [[ -n "${KERNEL_PATH}" ]]; then
    BUILD_ARGS+=(--kernel "${KERNEL_PATH}")
  fi
  if [[ -n "${OSMUND_BIN}" ]]; then
    BUILD_ARGS+=(--osmund-bin "${OSMUND_BIN}")
  fi

  bash "${MOBILE_ROOT}/image/build-osmund-mobile-os.sh" "${BUILD_ARGS[@]}"

  SRC="${WORK_TMP}/stage/${dev}"
  cp "${SRC}/boot.img" "${OUT_DIR}/osmund-mobile-${dev}-boot.img"
  cp "${SRC}/vendor_boot.img" "${OUT_DIR}/osmund-mobile-${dev}-vendor_boot.img"
  cp "${SRC}/rootfs.img" "${OUT_DIR}/osmund-mobile-${dev}-rootfs.img"
  cp "${SRC}/rootfs.squashfs" "${OUT_DIR}/osmund-mobile-${dev}-rootfs.squashfs"

  # Free staging space immediately after copying each device's final images
  rm -rf "${SRC}"
done

# Emit unified SHA256SUMS matching `https://osmund.uk/mobile/install/` parser
(
  cd "${OUT_DIR}"
  find . -maxdepth 1 -type f \( -name 'osmund-mobile-*.img' -o -name 'osmund-mobile-*.squashfs' \) -print0 \
    | sort -z \
    | sed -z 's|^\./||' \
    | xargs -0 sha256sum > SHA256SUMS
)

# Emit structured manifest.json consumed by WebUSB installer & fleet tooling
python3 - "${OUT_DIR}" "${TAG}" <<'PY'
import json, pathlib, sys
out_dir = pathlib.Path(sys.argv[1])
tag = sys.argv[2]
assets = []
for line in (out_dir / "SHA256SUMS").read_text(encoding="utf-8").splitlines():
    parts = line.strip().split()
    if len(parts) >= 2:
        digest, name = parts[0], parts[-1]
        p = out_dir / name
        assets.append({"name": name, "size_bytes": p.stat().st_size, "sha256": digest})

manifest = {
    "schema_version": "1.0.0",
    "tag": tag,
    "host_os": "native-linux",
    "arch": "aarch64",
    "web_installer_url": "https://osmund.uk/mobile/install/",
    "trust_charter_url": "https://osmund.uk/trust",
    "integrity_spoofing_forbidden": True,
    "ai_idle_ram_mb": 0,
    "assets": assets,
}
(out_dir / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
PY

echo "SUCCESS: Packaged OSmund Mobile release '${TAG}' in ${OUT_DIR} ($(wc -l < "${OUT_DIR}/SHA256SUMS") verified assets)."
