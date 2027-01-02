#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Builds what runs inside Android.   build.sh ARCH OUT    (ARCH: aarch64 or x86_64)
# These are Android programs: they call Android's own libraries, which are found when they are loaded, so
# nothing of Android's is needed to build them. They need unsafe code, so they live outside crates/.
set -euo pipefail
arch="${1:?ARCH}"; out="$(realpath "${2:?OUT}")"
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
common=(--edition 2021 --target "$arch-unknown-linux-gnu" -C panic=abort -C opt-level=s -C linker=rust-lld
  -C linker-flavor=ld.lld -C link-self-contained=no -C relocation-model=pic --crate-type cdylib
  -C link-args="-z now -z relro -z max-page-size=16384 --allow-shlib-undefined -z undefs")
# A stand-in with the names we use, so that the real libraries are written down as needed
work="$(mktemp -d)"; trap 'rm -rf "$work"' EXIT
stub() { # stub LIBRARY NAMES...
  local lib="$1"; shift
  { echo '#![no_std]'; echo '#[panic_handler] fn panic(_: &core::panic::PanicInfo) -> ! { loop {} }'
    printf '#[no_mangle] pub extern "C" fn %s() {}\n' "$@"; } > "$work/$lib.rs"
  rustc "${common[@]}" --crate-name "$lib" -C link-args="-soname lib$lib.so" -o "$work/lib$lib.so" "$work/$lib.rs"
}
stub c __errno
rustc "${common[@]}" --crate-name osmund_ashmem -C link-args="--no-as-needed $work/libc.so" -C link-args="-soname libosmund_ashmem.so" -o "$out/libosmund_ashmem.so" "$here/src/ashmem.rs"
CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$here/tool/target}" RUSTFLAGS="-C linker=rust-lld" \
  cargo build --quiet --release --manifest-path "$here/tool/Cargo.toml" --target "$arch-unknown-linux-musl"
install -m 755 "${CARGO_TARGET_DIR:-$here/tool/target}/$arch-unknown-linux-musl/release/osmund-guest" "$out/osmund-guest"

# The agent is linked the same way: against names alone
android="$arch-linux-android"
stub dl dl_iterate_phdr
stub m fmod
stub log __android_log_write
stub android ANativeWindow_toSurface
stub mediandk AImageReader_newWithUsage AImageReader_delete AImageReader_getWindow AImageReader_setImageListener \
  AImageReader_acquireLatestImage AImage_delete AImage_getPlaneData AImage_getPlaneRowStride
printf '!<arch>\n' > "$work/libunwind.a"; cp "$work/libunwind.a" "$work/libgcc.a"
CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$here/agent/target}" \
RUSTFLAGS="-C linker=rust-lld -C linker-flavor=ld.lld -L native=$work -C link-args=-z -C link-args=undefs -C link-args=-soname -C link-args=libosmund_agent.so -C link-args=$work/libmediandk.so -C link-args=$work/libandroid.so -C link-args=$work/liblog.so" \
  cargo build --quiet --release --manifest-path "$here/agent/Cargo.toml" --target "$android"
install -m 644 "${CARGO_TARGET_DIR:-$here/agent/target}/$android/release/libosmund_agent.so" "$out/libosmund_agent.so"
rustc --edition 2021 -O -o "$work/make-dex" "$here/dex/src/main.rs"
"$work/make-dex" "$out/osmund-agent.dex"
