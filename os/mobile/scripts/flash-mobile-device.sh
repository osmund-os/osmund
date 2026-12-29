#!/usr/bin/env bash
# Safe Reproducible Flasher & Custom-AVB Relock Planner (Pixel 6 Pro `google-raven` + ANY phone)
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
MOBILE_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"

DEVICE="google-raven"
PROFILE_PATH=""
TRACK=""
AVB_KEY_FILE=""
DRY_RUN=0

usage() {
  cat <<'EOF'
Usage: flash-mobile-device.sh [options]

Options:
  --device <codename>     Built-in device codename (default: google-raven)
  --profile <path.toml>   Custom device profile TOML for any phone
  --track <a|b|c|d>       Track override (defaults to device's recommended track)
  --avb-key <pkmd.bin>    Custom AVB public key for Track A hardware-verified relock
  --dry-run               Validate plan & print exact commands without touching attached USB devices
  -h, --help              Show this help
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --device)
      DEVICE="${2:?--device requires a value}"
      shift 2
      ;;
    --profile)
      PROFILE_PATH="${2:?--profile requires a path}"
      shift 2
      ;;
    --track)
      TRACK="${2:?--track requires a value}"
      shift 2
      ;;
    --avb-key)
      AVB_KEY_FILE="${2:?--avb-key requires a file}"
      shift 2
      ;;
    --dry-run)
      DRY_RUN=1
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "ERROR: unknown argument: $1" >&2
      usage >&2
      exit 2
      ;;
  esac
done

OSMUND_MOBILE_BIN="${OSMUND_MOBILE_BIN:-}"
if [[ -z "${OSMUND_MOBILE_BIN}" ]]; then
  if [[ -x "${MOBILE_ROOT}/target/debug/osmund-mobile" ]]; then
    OSMUND_MOBILE_BIN="${MOBILE_ROOT}/target/debug/osmund-mobile"
  else
    cargo build --manifest-path "${MOBILE_ROOT}/Cargo.toml" --quiet
    OSMUND_MOBILE_BIN="${MOBILE_ROOT}/target/debug/osmund-mobile"
  fi
fi

CLI_ARGS=()
if [[ -n "${PROFILE_PATH}" ]]; then
  CLI_ARGS+=(--profile "${PROFILE_PATH}")
else
  CLI_ARGS+=(--device "${DEVICE}")
fi
if [[ -n "${TRACK}" ]]; then
  CLI_ARGS+=(--track "${TRACK}")
fi

if [[ -n "${AVB_KEY_FILE}" && ! -f "${AVB_KEY_FILE}" ]]; then
  echo "ERROR: AVB key file not found: ${AVB_KEY_FILE}" >&2
  exit 1
fi

"${OSMUND_MOBILE_BIN}" plan-flash "${CLI_ARGS[@]}"

if [[ "${DRY_RUN}" -eq 1 ]]; then
  echo "[DRY-RUN] Flash plan verified cleanly. No USB/fastboot/adb operations were executed."
  exit 0
fi

if ! command -v fastboot >/dev/null 2>&1; then
  echo "ERROR: 'fastboot' not found in PATH. Install android-tools-fastboot or run with --dry-run." >&2
  exit 1
fi

echo "Safety stop: interactive hardware flashing requires confirming device serial via 'fastboot devices'."
fastboot devices
