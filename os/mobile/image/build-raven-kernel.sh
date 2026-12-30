#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Build OSmund's Pixel 6 Pro kernel from an unmodified Linux source tree.
#   build-raven-kernel.sh <linux source dir> <output dir>
# Patches in kernel-patches/*.patch are OSmund's own; there may be none.
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
src="$(realpath "${1:?linux source dir}")"; mkdir -p "${2:?output dir}"; out="$(realpath "$2")"
mk=(make -C "$src" O="$out/build" ARCH=arm64 LLVM=1 -j"$(nproc)")

for p in "$here"/kernel-patches/*.patch; do
  [[ -e "$p" ]] || continue
  if patch -d "$src" -p1 -N --dry-run -s < "$p" >/dev/null; then patch -d "$src" -p1 -N -s < "$p"
  elif ! patch -d "$src" -p1 -R --dry-run -s < "$p" >/dev/null; then echo "does not apply: $p" >&2; exit 1; fi
done

"${mk[@]}" defconfig >/dev/null
"$src/scripts/kconfig/merge_config.sh" -m -O "$out/build" "$out/build/.config" "$here/raven.config" >/dev/null
"${mk[@]}" olddefconfig >/dev/null

missing=0
while IFS= read -r want; do
  grep -qxF -- "$want" "$out/build/.config" || { echo "option not accepted: $want" >&2; missing=1; }
done < <(grep -E '^CONFIG_' "$here/raven.config")
[[ "$missing" == 0 ]] || exit 1

"${mk[@]}" Image modules exynos/google/gs101-raven.dtb
rm -rf "$out/modules"
"${mk[@]}" INSTALL_MOD_PATH="$out/modules" INSTALL_MOD_STRIP=1 modules_install >/dev/null
lz4 -f -l -12 -q "$out/build/arch/arm64/boot/Image" "$out/Image.lz4"
cp "$out/build/arch/arm64/boot/dts/exynos/google/gs101-raven.dtb" "$out/"
"${mk[@]}" -s kernelrelease | tail -1 > "$out/release"
echo "built $(cat "$out/release")"
