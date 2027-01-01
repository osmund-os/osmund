#!/bin/bash
# SPDX-License-Identifier: MIT
# Runs osmund-camera against the kernel's pretend cameras (vimc and vivid) in a small virtual machine, so no
# module is loaded on this computer. Needs qemu, KVM, busybox-static, cpio, zstd and a readable kernel image.
#
#   camera-vm-test.sh [KERNEL]      default: /boot/vmlinuz of the running kernel
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
kernel=${1:-/boot/vmlinuz-$(uname -r)}
[ -r "$kernel" ] || { echo "can't read $kernel: give a readable copy" >&2; exit 2; }
release=$(file -bL "$kernel" | sed -n 's/.*version \([^ ]*\).*/\1/p')
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

cargo build --manifest-path "$here/../Cargo.toml" -p osmund-camera --example vm_test --target x86_64-unknown-linux-musl
target=$(cargo metadata --manifest-path "$here/../Cargo.toml" --format-version 1 --no-deps | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')

mkdir -p "$work"/{m,proc,sys,dev,tmp}
mkdir -p "$work/bin"; cp "$(command -v busybox)" "$work/bin/busybox"
cp "$target/x86_64-unknown-linux-musl/debug/examples/vm_test" "$work/bin/"
n=100
{ modprobe -S "$release" --show-depends vimc; modprobe -S "$release" --show-depends vivid; } |
  awk '$1 == "insmod" && !seen[$2]++ { print $2 }' | while read -r m; do
    n=$((n + 1)) # numbered, so that init loads them in this order
    zstd -qdc "$m" > "$work/m/$n-$(basename "$m" .zst)"
  done
cat > "$work/init" <<'I'
#!/bin/busybox sh
export PATH=/bin
/bin/busybox --install -s /bin
mount -t proc proc /proc; mount -t sysfs sys /sys; mount -t devtmpfs dev /dev
for m in /m/*; do insmod "$m" || echo "insmod $m failed"; done
sleep 1
RUST_BACKTRACE=1 vm_test
dmesg | grep -iE "warn|bug:|oops|leak|driver bug" && echo KERNEL-COMPLAINED
poweroff -f
I
chmod +x "$work/init"
(cd "$work" && find . -mindepth 1 | cpio -o -H newc --quiet) > "$work.cpio"
trap 'rm -rf "$work" "$work.cpio"' EXIT
out=$(timeout 100 qemu-system-x86_64 -enable-kvm -cpu host -smp 2 -m 768M -nodefaults -no-reboot -display none -serial stdio \
  -kernel "$kernel" -initrd "$work.cpio" -append "console=ttyS0 quiet panic=-1" < /dev/null)
printf '%s\n' "$out"
grep -q CAMERA-VM-TEST-PASSED <<< "$out" && ! grep -q KERNEL-COMPLAINED <<< "$out"
