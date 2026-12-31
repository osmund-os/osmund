#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Sign OSmund Mobile A/B boot images with an operator-owned RSA-4096 AVB 2.0 key
# for any relockable Android Verified Boot 2.0 phone (Pixel, Fairphone, SHIFTphone, etc.).
#
# Never commit private keys to git. Store signing keys in an HSM or offline vault.
#
# Usage:
#   sign-avb-release.sh --key <avb_rsa4096.pem> --boot <boot.img> --vendor-boot <vendor_boot.img> \
#                       [--dtbo <dtbo.img>] --out <out_dir> [--boot-size 67108864] [--vb-size 67108864]
set -euo pipefail

KEY=""
BOOT_IMG=""
VB_IMG=""
DTBO_IMG=""
OUT_DIR=""
BOOT_SIZE=67108864
VB_SIZE=67108864
DTBO_SIZE=16777216
ROLLBACK_INDEX=1

while [[ $# -gt 0 ]]; do
    case "$1" in
        --key) KEY="$2"; shift 2 ;;
        --boot) BOOT_IMG="$2"; shift 2 ;;
        --vendor-boot) VB_IMG="$2"; shift 2 ;;
        --dtbo) DTBO_IMG="$2"; shift 2 ;;
        --out) OUT_DIR="$2"; shift 2 ;;
        --boot-size) BOOT_SIZE="$2"; shift 2 ;;
        --vb-size) VB_SIZE="$2"; shift 2 ;;
        --dtbo-size) DTBO_SIZE="$2"; shift 2 ;;
        --rollback-index) ROLLBACK_INDEX="$2"; shift 2 ;;
        -h|--help)
            sed -n '2,12p' "$0"
            exit 0
            ;;
        *) echo "Unknown flag: $1" >&2; exit 2 ;;
    esac
done

[[ -n "$KEY" && -f "$KEY" ]] || { echo "ERROR: --key <rsa4096.pem> required" >&2; exit 2; }
[[ -n "$BOOT_IMG" && -f "$BOOT_IMG" ]] || { echo "ERROR: --boot <boot.img> required" >&2; exit 2; }
[[ -n "$VB_IMG" && -f "$VB_IMG" ]] || { echo "ERROR: --vendor-boot <vendor_boot.img> required" >&2; exit 2; }
[[ -n "$OUT_DIR" ]] || { echo "ERROR: --out <out_dir> required" >&2; exit 2; }

AVBTOOL="${AVBTOOL:-$(command -v avbtool || true)}"
[[ -n "$AVBTOOL" ]] || { echo "ERROR: avbtool not found on PATH (install android-sdk-avbtool or set AVBTOOL)" >&2; exit 1; }

mkdir -p "$OUT_DIR"
cp "$BOOT_IMG" "$OUT_DIR/boot.img"
cp "$VB_IMG" "$OUT_DIR/vendor_boot.img"

"$AVBTOOL" extract_public_key --key "$KEY" --output "$OUT_DIR/avb_custom_key.bin"

"$AVBTOOL" add_hash_footer \
    --image "$OUT_DIR/boot.img" \
    --partition_name boot \
    --partition_size "$BOOT_SIZE" \
    --algorithm SHA256_RSA4096 \
    --key "$KEY" \
    --rollback_index "$ROLLBACK_INDEX"

"$AVBTOOL" add_hash_footer \
    --image "$OUT_DIR/vendor_boot.img" \
    --partition_name vendor_boot \
    --partition_size "$VB_SIZE" \
    --algorithm SHA256_RSA4096 \
    --key "$KEY" \
    --rollback_index "$ROLLBACK_INDEX"

VBMETA_ARGS=(
    --algorithm SHA256_RSA4096
    --key "$KEY"
    --rollback_index "$ROLLBACK_INDEX"
    --include_descriptors_from_image "$OUT_DIR/boot.img"
    --include_descriptors_from_image "$OUT_DIR/vendor_boot.img"
    --output "$OUT_DIR/vbmeta.img"
)

if [[ -n "$DTBO_IMG" && -f "$DTBO_IMG" ]]; then
    cp "$DTBO_IMG" "$OUT_DIR/dtbo.img"
    "$AVBTOOL" add_hash_footer \
        --image "$OUT_DIR/dtbo.img" \
        --partition_name dtbo \
        --partition_size "$DTBO_SIZE" \
        --algorithm SHA256_RSA4096 \
        --key "$KEY" \
        --rollback_index "$ROLLBACK_INDEX"
    VBMETA_ARGS+=(--include_descriptors_from_image "$OUT_DIR/dtbo.img")
fi

"$AVBTOOL" make_vbmeta_image "${VBMETA_ARGS[@]}"

# Verify all signed images before reporting success
"$AVBTOOL" verify_image --image "$OUT_DIR/vbmeta.img" --key "$OUT_DIR/avb_custom_key.bin"

echo "AVB 2.0 release signed & verified in $OUT_DIR:"
echo "  1. Flash & boot-verify while unlocked first:"
echo "     fastboot flash boot $OUT_DIR/boot.img"
echo "     fastboot flash vendor_boot $OUT_DIR/vendor_boot.img"
echo "     fastboot flash vbmeta $OUT_DIR/vbmeta.img"
echo "  2. Only after verifying full OS boot, install custom key & lock:"
echo "     fastboot erase avb_custom_key"
echo "     fastboot flash avb_custom_key $OUT_DIR/avb_custom_key.bin"
echo "     fastboot flashing lock"
