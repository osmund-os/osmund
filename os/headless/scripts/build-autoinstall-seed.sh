#!/usr/bin/env bash
# OSmund Headless — Bare-Metal Ubuntu 26.04 LTS Unattended Autoinstall Seed Generator
#
# Generates a deterministic cloud-init NoCloud seed (`user-data` + `meta-data`, plus
# optional `cidata.iso` when --iso is passed) for flashing onto a spare bare-metal PC USB.

set -euo pipefail
umask 027

HOSTNAME_VAL=""
ADMIN_USER="osmund"
SSH_PUBKEY_FILE=""
TS_IPV4="100.64.0.10"
ARCH_VAL="amd64"
TPM2_LUKS=false
OUTPUT_DIR=""
ISO_PATH=""
OSMUND_BIN="${OSMUND_HEADLESS_BIN:-osmund-headless}"

usage() {
  cat <<'EOF'
Usage: build-autoinstall-seed.sh --hostname <name> --ssh-pubkey-file <path> --output-dir <dir> [OPTIONS]

Options:
  --hostname <name>         Target bare-metal hostname (RFC-1123 lowercase)
  --admin-user <user>       Non-root admin user (default: osmund)
  --ssh-pubkey-file <path>  Path to SSH public key file
  --tailscale-ipv4 <ip>     Tailscale IPv4 placeholder/assignment (default: 100.64.0.10)
  --arch <amd64|arm64>      Target architecture (default: amd64)
  --tpm2-luks               Include Clevis TPM2 unattended LUKS2 unlock
  --output-dir <dir>        Directory where seed + rendered configs will be written
  --iso <path>              Optional output path to build a NoCloud CIDATA ISO (requires xorriso)
  -h, --help                Show this help text
EOF
}

die() {
  printf '[osmund-seed] ERROR: %s\n' "$*" >&2
  exit 1
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --hostname) HOSTNAME_VAL="${2:?missing value}"; shift 2 ;;
    --admin-user) ADMIN_USER="${2:?missing value}"; shift 2 ;;
    --ssh-pubkey-file) SSH_PUBKEY_FILE="${2:?missing value}"; shift 2 ;;
    --tailscale-ipv4) TS_IPV4="${2:?missing value}"; shift 2 ;;
    --arch) ARCH_VAL="${2:?missing value}"; shift 2 ;;
    --tpm2-luks) TPM2_LUKS=true; shift ;;
    --output-dir) OUTPUT_DIR="${2:?missing value}"; shift 2 ;;
    --iso) ISO_PATH="${2:?missing value}"; shift 2 ;;
    -h|--help) usage; exit 0 ;;
    *) die "unknown argument: $1" ;;
  esac
done

[[ -n "$HOSTNAME_VAL" ]] || die "--hostname is required"
[[ -n "$SSH_PUBKEY_FILE" ]] || die "--ssh-pubkey-file is required"
[[ -r "$SSH_PUBKEY_FILE" ]] || die "cannot read --ssh-pubkey-file: $SSH_PUBKEY_FILE"
[[ -n "$OUTPUT_DIR" ]] || die "--output-dir is required"
command -v "$OSMUND_BIN" >/dev/null 2>&1 || die "'$OSMUND_BIN' not found in PATH (set OSMUND_HEADLESS_BIN)"

SSH_PUBKEY="$(head -n 1 "$SSH_PUBKEY_FILE" | tr -d '\r\n')"
[[ -n "$SSH_PUBKEY" ]] || die "SSH public key file is empty"

mkdir -p "$OUTPUT_DIR"

ARGS=(
  render-config
  --target bare-metal
  --arch "$ARCH_VAL"
  --hostname "$HOSTNAME_VAL"
  --admin-user "$ADMIN_USER"
  --ssh-pubkey "$SSH_PUBKEY"
  --tailscale-ipv4 "$TS_IPV4"
  --output-dir "$OUTPUT_DIR"
)
if [[ "$TPM2_LUKS" == "true" ]]; then
  ARGS+=(--tpm2-luks)
fi

"$OSMUND_BIN" "${ARGS[@]}"

SEED_DIR="${OUTPUT_DIR}/autoinstall"
[[ -f "${SEED_DIR}/user-data" && -f "${SEED_DIR}/meta-data" ]] || die "autoinstall seed files were not generated"

if [[ -n "$ISO_PATH" ]]; then
  command -v xorriso >/dev/null 2>&1 || die "--iso requires xorriso to be installed"
  xorriso -as mkisofs \
    -output "$ISO_PATH" \
    -volid CIDATA \
    -joliet -rock \
    "${SEED_DIR}/user-data" \
    "${SEED_DIR}/meta-data"
  printf '[osmund-seed] Built CIDATA ISO: %s\n' "$ISO_PATH"
fi

printf '[osmund-seed] Ready in %s\n' "$SEED_DIR"
