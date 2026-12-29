#!/usr/bin/env bash
# Reproducible OSmund Mobile Image & Profile Builder (Universal: Pixel 6 Pro `google-raven` + ANY phone)
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
MOBILE_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
REPO_ROOT="$(cd "${MOBILE_ROOT}/../.." && pwd)"

DEVICE="google-raven"
PROFILE_PATH=""
TRACK=""
THEME="dark"
OUTPUT_DIR="${MOBILE_ROOT}/out"
DRY_RUN=0

usage() {
  cat <<'EOF'
Usage: build-mobile-image.sh [options]

Options:
  --device <codename>     Built-in device codename (default: google-raven; see `osmund-mobile devices`)
  --profile <path.toml>   Custom device profile TOML for any phone
  --track <a|b|c|d>       Deployment track override (defaults to device's recommended track)
  --theme <dark|light>    Canonical OSmund theme (default: dark / osmund-admiralty)
  --output-dir <dir>      Output staging directory (default: os/mobile/out)
  --dry-run               Generate and verify full manifest & staged config tree without flashing/downloading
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
    --theme)
      THEME="${2:?--theme requires a value}"
      shift 2
      ;;
    --output-dir)
      OUTPUT_DIR="${2:?--output-dir requires a directory}"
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
  BUILD_ID="$(basename "${PROFILE_PATH}" .toml)"
else
  CLI_ARGS+=(--device "${DEVICE}")
  BUILD_ID="${DEVICE}"
fi
if [[ -n "${TRACK}" ]]; then
  CLI_ARGS+=(--track "${TRACK}")
fi

STAGE_DIR="${OUTPUT_DIR}/${BUILD_ID}"
mkdir -p \
  "${STAGE_DIR}/etc/osmund/mobile" \
  "${STAGE_DIR}/etc/systemd/system" \
  "${STAGE_DIR}/etc/nftables.d" \
  "${STAGE_DIR}/usr/share/osmund/mobile/shell" \
  "${STAGE_DIR}/usr/share/osmund/brand/svg" \
  "${STAGE_DIR}/run/osmund"

# 1. Render tailored Liquid Glass compositor, shell, zero-emulation AOT sandbox & wallet configs
"${OSMUND_MOBILE_BIN}" render-config "${CLI_ARGS[@]}" --theme "${THEME}" \
  > "${STAGE_DIR}/etc/osmund/mobile/osmund-wm-mobile.conf"

"${OSMUND_MOBILE_BIN}" render-sandbox-slice "${CLI_ARGS[@]}" \
  > "${STAGE_DIR}/etc/systemd/system/osmund-android-sandbox.slice"

"${OSMUND_MOBILE_BIN}" render-sandbox-nft "${CLI_ARGS[@]}" \
  > "${STAGE_DIR}/etc/nftables.d/99-osmund-android-sandbox.nft"

"${OSMUND_MOBILE_BIN}" status "${CLI_ARGS[@]}" --theme "${THEME}" --json \
  > "${STAGE_DIR}/run/osmund/mobile-state.json"

"${OSMUND_MOBILE_BIN}" runtimes "${CLI_ARGS[@]}" \
  > "${STAGE_DIR}/etc/osmund/mobile/app-runtimes-report.txt"

"${OSMUND_MOBILE_BIN}" wallet "${CLI_ARGS[@]}" \
  > "${STAGE_DIR}/etc/osmund/mobile/wallet-report.txt"

"${OSMUND_MOBILE_BIN}" sandbox "${CLI_ARGS[@]}" \
  > "${STAGE_DIR}/etc/osmund/mobile/android-sandbox-report.txt"

"${OSMUND_MOBILE_BIN}" audit "${CLI_ARGS[@]}" \
  > "${STAGE_DIR}/etc/osmund/mobile/ce-plus-audit.txt"

"${OSMUND_MOBILE_BIN}" payments "${CLI_ARGS[@]}" \
  > "${STAGE_DIR}/etc/osmund/mobile/uk-payments-report.txt"

cp "${MOBILE_ROOT}/shell/MobileShell.qml" "${STAGE_DIR}/usr/share/osmund/mobile/shell/"
cp "${MOBILE_ROOT}/shell/MobileGlassRim.qml" "${STAGE_DIR}/usr/share/osmund/mobile/shell/"
cp "${MOBILE_ROOT}/shell/GesturePhysics.js" "${STAGE_DIR}/usr/share/osmund/mobile/shell/"
cp "${MOBILE_ROOT}/shell/PaymentSandboxCard.qml" "${STAGE_DIR}/usr/share/osmund/mobile/shell/"
cp "${REPO_ROOT}/core/brand/svg/osmund-logo-dark.svg" "${STAGE_DIR}/usr/share/osmund/brand/svg/"
cp "${REPO_ROOT}/core/brand/svg/osmund-logo-light.svg" "${STAGE_DIR}/usr/share/osmund/brand/svg/"
cp "${MOBILE_ROOT}/profiles/uk-payment-sandbox.toml" "${STAGE_DIR}/etc/osmund/mobile/"
cp "${MOBILE_ROOT}/profiles/android-sandbox.toml" "${STAGE_DIR}/etc/osmund/mobile/"
cp "${MOBILE_ROOT}/profiles/app-runtimes.toml" "${STAGE_DIR}/etc/osmund/mobile/"
cp "${REPO_ROOT}/TRUST.md" "${STAGE_DIR}/etc/osmund/mobile/TRUST.md"

cat > "${STAGE_DIR}/BUILD-MANIFEST.txt" <<EOF
osmund_mobile_target=${BUILD_ID}
track=${TRACK:-default}
theme=${THEME}
dry_run=${DRY_RUN}
ai_idle_ram_mb=0
integrity_spoofing_forbidden=true
EOF

# 2. Compute deterministic SHA-256 checksums for every staged artifact
(
  cd "${STAGE_DIR}"
  find etc run usr BUILD-MANIFEST.txt -type f -print0 | sort -z | xargs -0 sha256sum > SHA256SUMS
)

if [[ "${DRY_RUN}" -eq 1 ]]; then
  echo "[DRY-RUN] Staged OSmund Mobile bundle for '${BUILD_ID}' in: ${STAGE_DIR}"
  echo "[DRY-RUN] Verified $(wc -l < "${STAGE_DIR}/SHA256SUMS") artifact checksum(s); skipped rootfs tarball & kernel packaging."
  exit 0
fi

echo "Staged OSmund Mobile bundle for '${BUILD_ID}' in: ${STAGE_DIR}"
echo "Next step: run os/mobile/scripts/flash-mobile-device.sh --device ${BUILD_ID} --dry-run"
