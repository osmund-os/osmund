#!/usr/bin/env bash
# Builds the `osmund-linux` .deb for this machine's architecture: the helper that remembers which
# windows MorphGlass has fused. Statically linked (musl), so it has no library dependencies.
#   build-osmund-linux-deb.sh [output-dir]
set -euo pipefail

LINUX_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
REPO_ROOT="$(cd "${LINUX_DIR}/../.." && pwd)"
OUT_DIR="${1:-${LINUX_DIR}/build/debs}"
case "$(dpkg --print-architecture)" in
  amd64) ARCH=amd64 TARGET=x86_64-unknown-linux-musl ;;
  arm64) ARCH=arm64 TARGET=aarch64-unknown-linux-musl ;;
  *) echo "ERROR: osmund-linux is built for amd64 and arm64 only" >&2; exit 1 ;;
esac
# Same numbering as build-osmund-debs.sh, so both upgrade together.
VERSION="${OSMUND_PKG_VERSION:-26.04.1+r$((1500 + $(git -C "$REPO_ROOT" rev-list --count HEAD)))~26.04}"

if command -v rustup >/dev/null 2>&1; then rustup target add "$TARGET" >/dev/null 2>&1; fi
cargo build --release --locked --target "$TARGET" --manifest-path "${LINUX_DIR}/Cargo.toml" --bin osmund-linux
TARGET_DIR="${CARGO_TARGET_DIR:-${LINUX_DIR}/target}"

ROOT="$(mktemp -d)"
trap 'rm -rf "$ROOT"' EXIT
chmod 755 "$ROOT"
install -Dm755 "${TARGET_DIR}/${TARGET}/release/osmund-linux" "$ROOT/usr/local/bin/osmund-linux"
"$ROOT/usr/local/bin/osmund-linux" morphglass serve </dev/null
install -d "$ROOT/DEBIAN" "$OUT_DIR"
cat > "$ROOT/DEBIAN/control" <<EOF
Package: osmund-linux
Version: ${VERSION}
Architecture: ${ARCH}
Maintainer: OSmund Maintainers <security@osmund.uk>
Section: utils
Priority: optional
Homepage: https://osmund.uk
Description: OSmund native helper (MorphGlass window groups, status and doctor)
 Keeps track of windows fused with MorphGlass and provides the osmund-linux command.
EOF
dpkg-deb --root-owner-group --build "$ROOT" "${OUT_DIR}/osmund-linux_${VERSION}_${ARCH}.deb"
