#!/usr/bin/env bash
# Reproducible OSmund Mobile RAM, Startup, Compositor & Battery Benchmark Runner
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
MOBILE_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"

DEVICE="google-raven"
RUN_ALL=0
JSON_FLAG=""

while [[ $# -gt 0 ]]; do
  case "$1" in
    --device)
      DEVICE="${2:?--device requires a codename}"
      shift 2
      ;;
    --all)
      RUN_ALL=1
      shift
      ;;
    --json)
      JSON_FLAG="--json"
      shift
      ;;
    -h|--help)
      echo "Usage: bench-mobile.sh [--device <codename> | --all] [--json]"
      exit 0
      ;;
    *)
      echo "ERROR: unknown argument: $1" >&2
      exit 2
      ;;
  esac
done

cargo build --manifest-path "${MOBILE_ROOT}/Cargo.toml" --release --quiet
BIN="${MOBILE_ROOT}/target/release/osmund-mobile"

if [[ "${RUN_ALL}" -eq 1 ]]; then
  for dev in google-raven google-pixel-modern qualcomm-fairphone5 linux-first-pinephonepro generic-arm64-phone; do
    if [[ -n "${JSON_FLAG}" ]]; then
      "${BIN}" bench --device "${dev}" --json
    else
      "${BIN}" bench --device "${dev}"
      echo ""
    fi
  done
else
  if [[ -n "${JSON_FLAG}" ]]; then
    "${BIN}" bench --device "${DEVICE}" --json
  else
    "${BIN}" bench --device "${DEVICE}"
  fi
fi
