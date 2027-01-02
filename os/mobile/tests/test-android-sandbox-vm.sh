#!/usr/bin/env bash
# Boots the phone's own kernel in an emulator and tests the Android sandbox there as real root.
#   test-android-sandbox-vm.sh KERNEL_IMAGE
# Needs qemu-system-aarch64, cpio and the Rust target aarch64-unknown-linux-musl. No root, no phone.
# MAKER can be set to a folder with a phone maker's own power service and its libraries, from the
# owner's factory image. It is tested in a driver box too, and is never part of this repository.
# ONLY=drivers leaves out everything but the driver boxes.
# MODULES can be set to a folder with lib/modules/VERSION made for this kernel. Those that Android and the
# graphics chip need are then loaded too.
# QEMU can be set to another command, for example one that runs it in a container. SECONDS_MAX (300) is its time limit.
set -euo pipefail
kernel="$(realpath "${1:?usage: $0 KERNEL_IMAGE}")"
here="$(cd "$(dirname "$0")/.." && pwd)"
target=aarch64-unknown-linux-musl
CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER="${CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER:-rust-lld}" \
  cargo build --quiet --release --locked --manifest-path "$here/Cargo.toml" -p osmund-android-sandbox -p osmund-driver-host --bins --examples --target "$target"
built="${CARGO_TARGET_DIR:-$here/target}/$target/release"
work="$(mktemp -d /var/tmp/osmund-sandbox-vm.XXXXXX)"
trap 'rm -rf "$work"' EXIT
mkdir "$work/root"
cp "$built/osmund-android-sandbox" "$built/examples/probe" "$work/root/"
cp "$built/examples/vm_test" "$work/root/init"
cp "$built/osmund-driver-host" "$work/root/"
box() { mkdir -p "$1"/{data,dev,proc,sys,osmund} && cp "$built/osmund-driver-host" "$1/osmund/driver-host"; }
box "$work/root/drivers/fake"
cp "$built/examples/fake_power" "$work/root/drivers/fake/osmund/"
cat > "$work/root/drivers/fake/osmund/profile" <<'P'
phone none,stand-in
service power
  run /osmund/fake_power
  user 1000
  offers android.hardware.power.IPower/default
  device /dev/cpu_dma_latency
P
if [[ -n "${MAKER:-}" ]]; then
  cp -a "$MAKER" "$work/root/drivers/maker"
  box "$work/root/drivers/maker"
  cp "$here/profiles/drivers/google-raven.profile" "$work/root/drivers/maker/osmund/profile"
fi
if [[ -n "${MODULES:-}" ]]; then
  mkdir "$work/root/modules"
  version="$(basename "$MODULES"/lib/modules/*)"
  for m in veth nf_tables nft_ct nft_masq nft_chain_nat nft_reject_inet inet_diag panfrost; do
    /sbin/modprobe -d "$MODULES" -S "$version" --show-depends "$m" | awk '$1 == "insmod" { print $2 }'
  done | awk '!seen[$0]++' | while read -r file; do
    cp "$file" "$work/root/modules/"
    basename "$file" >> "$work/root/modules/order"
  done
fi
[[ "${ONLY:-}" != drivers ]] || touch "$work/root/drivers/only"
(cd "$work/root" && find . | cpio --quiet -o -H newc -R 0:0) > "$work/initrd"
# shellcheck disable=SC2086
timeout "${SECONDS_MAX:-300}" ${QEMU:-qemu-system-aarch64} -M virt -cpu cortex-a76 -smp 4 -m 2G -nic none -accel tcg,thread=multi \
  -nographic -no-reboot -kernel "$kernel" -initrd "$work/initrd" \
  -append "console=ttyAMA0 quiet panic=-1 rdinit=/init" < /dev/null | tee "$work/log"
grep -aq "^RESULT ALL PASS" "$work/log"
