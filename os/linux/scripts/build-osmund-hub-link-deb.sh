#!/usr/bin/env bash
# Builds the `osmund-hub-link` .deb for this machine's architecture: the service that gives a paired phone this
# computer's AI threads (ai/docs/HUB-LINK.md). Statically linked (musl). Nothing is switched on by installing it.
#   build-osmund-hub-link-deb.sh [output-dir]
set -euo pipefail

LINUX_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
REPO_ROOT="$(cd "${LINUX_DIR}/../.." && pwd)"
CRATES="${REPO_ROOT}/ai/crates"
OUT_DIR="${1:-${LINUX_DIR}/build/debs}"
case "$(dpkg --print-architecture)" in
  amd64) ARCH=amd64 TARGET=x86_64-unknown-linux-musl ;;
  arm64) ARCH=arm64 TARGET=aarch64-unknown-linux-musl ;;
  *) echo "ERROR: osmund-hub-link is built for amd64 and arm64 only" >&2; exit 1 ;;
esac
# Same numbering as build-osmund-debs.sh, so both upgrade together.
VERSION="${OSMUND_PKG_VERSION:-26.04.1+r$((1500 + $(git -C "$REPO_ROOT" rev-list --count HEAD)))~26.04}"

if command -v rustup >/dev/null 2>&1; then rustup target add "$TARGET" >/dev/null 2>&1; fi
cargo build --release --locked --target "$TARGET" --manifest-path "${CRATES}/Cargo.toml" --bin osmund-hub-link
TARGET_DIR="${CARGO_TARGET_DIR:-${CRATES}/target}"

ROOT="$(mktemp -d)"
trap 'rm -rf "$ROOT"' EXIT
chmod 755 "$ROOT"
install -Dm755 "${TARGET_DIR}/${TARGET}/release/osmund-hub-link" "$ROOT/usr/local/bin/osmund-hub-link"
install -Dm644 "${CRATES}/osmund-hub-link/osmund-hub-link.service" "$ROOT/usr/lib/systemd/user/osmund-hub-link.service"
install -Dm644 "${REPO_ROOT}/ai/docs/HUB-LINK.md" "$ROOT/usr/share/doc/osmund-hub-link/HUB-LINK.md"
"$ROOT/usr/local/bin/osmund-hub-link" help >/dev/null
install -d "$ROOT/DEBIAN" "$OUT_DIR"
cat > "$ROOT/DEBIAN/control" <<EOF
Package: osmund-hub-link
Version: ${VERSION}
Architecture: ${ARCH}
Maintainer: OSmund Maintainers <security@osmund.uk>
Section: utils
Priority: optional
Depends: bubblewrap, curl
Suggests: osmund-phone (>= ${VERSION})
Homepage: https://osmund.uk
Description: OSmund shared AI Hub sandbox and opt-in phone relay
 Provides the hardened Bubblewrap thread sandbox (osmund-hub-link box, desk and
 phone profiles) used by the AI Hub, plus the opt-in phone relay service over
 Tailscale.
 .
 The phone relay service is off until switched on in Phone companion, and then
 off for each phone. Before you remove it, run "osmund-hub-link off": it is
 switched on per person, and the link that starts it would stay behind.
EOF
dpkg-deb --root-owner-group --build "$ROOT" "${OUT_DIR}/osmund-hub-link_${VERSION}_${ARCH}.deb"
