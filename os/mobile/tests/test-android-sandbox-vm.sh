#!/usr/bin/env bash
# Boots the phone's own kernel in an emulator and tests the Android sandbox there as real root.
#   test-android-sandbox-vm.sh KERNEL_IMAGE
# Needs qemu-system-aarch64, cpio and the Rust target aarch64-unknown-linux-musl. No root, no phone.
# QEMU can be set to another command, for example one that runs it in a container.
set -euo pipefail
kernel="$(realpath "${1:?usage: $0 KERNEL_IMAGE}")"
here="$(cd "$(dirname "$0")/.." && pwd)"
target=aarch64-unknown-linux-musl
CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER="${CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER:-rust-lld}" \
  cargo build --quiet --release --locked --manifest-path "$here/Cargo.toml" -p osmund-android-sandbox --bins --examples --target "$target"
built="${CARGO_TARGET_DIR:-$here/target}/$target/release"
work="$(mktemp -d /var/tmp/osmund-sandbox-vm.XXXXXX)"
trap 'rm -rf "$work"' EXIT
mkdir "$work/root"
cp "$built/osmund-android-sandbox" "$built/examples/probe" "$work/root/"
cp "$built/examples/vm_test" "$work/root/init"
(cd "$work/root" && find . | cpio --quiet -o -H newc -R 0:0) > "$work/initrd"
# shellcheck disable=SC2086
timeout 300 ${QEMU:-qemu-system-aarch64} -M virt -cpu cortex-a76 -smp 4 -m 2G -nic none -accel tcg,thread=multi \
  -nographic -no-reboot -kernel "$kernel" -initrd "$work/initrd" \
  -append "console=ttyAMA0 quiet panic=-1 rdinit=/init" < /dev/null | tee "$work/log"
grep -aq "^RESULT ALL PASS" "$work/log"
