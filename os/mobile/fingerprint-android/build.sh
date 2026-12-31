#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Build the two Android programs into FILES, the private directory "osmund-fingerprint extract" made. They
# are linked against the libraries in it, so what they need is sure to be on the phone.
#   build.sh FILES
set -euo pipefail
files="$(realpath "${1:?FILES}")"
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
libs="$files/root/apex/com.android.runtime/lib64/bionic"
[[ -f "$libs/libc.so" ]] || { echo "build.sh: $files has no extracted files" >&2; exit 1; }

# The machine code for Android and for other Linux is the same. Only the start of the program and the C
# library differ, and both are given here. ld.lld by itself, so nothing of this computer's is linked in.
target=aarch64-unknown-linux-gnu
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=rust-lld
common=(-C linker-flavor=ld.lld -C link-self-contained=no -C relocation-model=pic)
cd "$here"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$here/target}"
cargo rustc --release --target "$target" --lib -- "${common[@]}" \
  -C link-args="-z now -z relro --no-undefined -soname standins.so $libs/libc.so $libs/libdl.so"
cargo rustc --release --target "$target" --bin fp-bridge -- "${common[@]}" \
  -C link-args="-pie -z now -z relro --allow-shlib-undefined --dynamic-linker=/system/bin/linker64 -e _start $files/root/system/lib64/libbinder_ndk.so $libs/libc.so"
install -m 755 "$CARGO_TARGET_DIR/$target/release/libstandins.so" "$files/standins.so"
install -m 755 "$CARGO_TARGET_DIR/$target/release/fp-bridge" "$files/fp-bridge"
echo "built standins.so and fp-bridge in $files"
