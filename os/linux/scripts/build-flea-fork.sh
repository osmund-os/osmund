#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Builds OSmund's own Flea (github.com/osmund-os/flea) from a fixed commit and packages it.
#   build-flea-fork.sh <work dir> [output dir]      FLEA_ARCH=arm64|amd64 (default arm64)
# Runs in containers, so the host needs only podman (with arm64 emulation when building for a phone).
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
work="$(mkdir -p "${1:?work dir}" && realpath "$1")"
out="$(mkdir -p "${2:-$here/../build/debs}" && realpath "${2:-$here/../build/debs}")"
commit="${FLEA_COMMIT:-7ff0338709cee97d847630fb76cc7832f6685c69}"   # perf/all-combined: faster matching, search and JSON
rust="${FLEA_RUST:-1.100.1}"
arch="${FLEA_ARCH:-arm64}"
case "$arch" in
  arm64) triple=aarch64-unknown-linux-gnu; gnu=aarch64-linux-gnu; name=aarch64; pool=http://ports.ubuntu.com/ubuntu-ports ;;
  amd64) triple=x86_64-unknown-linux-gnu; gnu=x86_64-linux-gnu; name=x86_64; pool=http://archive.ubuntu.com/ubuntu ;;
  *) echo "unsupported architecture: $arch" >&2; exit 1 ;;
esac
host="$(dpkg --print-architecture)"
base="$(CONTAINER_ENGINE=podman "$here/base-image.sh")"

if [[ ! -d "$work/flea/.git" ]]; then git init -q "$work/flea"; git -C "$work/flea" remote add origin https://github.com/osmund-os/flea; fi
[[ "$(git -C "$work/flea" rev-parse -q --verify HEAD || true)" == "$commit" ]] || {
  git -C "$work/flea" fetch -q --depth 1 origin "$commit"; git -C "$work/flea" checkout -q --detach "$commit"; }
version="$(sed -n 's/^version = "\(.*\)"/\1/p;T;q' "$work/flea/Cargo.toml")"

podman build --platform "linux/$host" --network=pasta -q -t "localhost/osmund-flea-build-$arch" - >/dev/null <<X
FROM $base
RUN if [ "$arch" != "$host" ]; then dpkg --add-architecture $arch \\
 && sed -i 's/^Types: deb\$/Types: deb\\nArchitectures: $host/' /etc/apt/sources.list.d/ubuntu.sources \\
 && printf 'Types: deb\\nArchitectures: $arch\\nURIs: $pool\\nSuites: resolute resolute-updates resolute-security\\nComponents: main universe\\nSigned-By: /usr/share/keyrings/ubuntu-archive-keyring.gpg\\n' > /etc/apt/sources.list.d/target.sources; fi \\
 && apt-get update -qq && DEBIAN_FRONTEND=noninteractive apt-get install -y -qq --no-install-recommends curl ca-certificates git pkg-config cmake make clang lld \\
    gcc g++ gcc-${gnu/_/-} g++-${gnu/_/-} libxcb1-dev:$arch libxkbcommon-dev:$arch libxkbcommon-x11-dev:$arch libwayland-dev:$arch libfontconfig-dev:$arch libfreetype-dev:$arch libdbus-1-dev:$arch >/dev/null
RUN curl -fsSL https://sh.rustup.rs | sh -s -- -y -q --profile minimal --default-toolchain $rust -t $triple
ENV PATH=/root/.cargo/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin PKG_CONFIG_ALLOW_CROSS=1 PKG_CONFIG_LIBDIR=/usr/lib/$gnu/pkgconfig:/usr/share/pkgconfig
X
podman run --rm --platform "linux/$host" --network=pasta -v "$work/flea:/src" -w /src \
  -e "CARGO_TARGET_$(tr 'a-z-' 'A-Z_' <<<"$triple")_LINKER=$gnu-gcc" "localhost/osmund-flea-build-$arch" \
  cargo build --locked --release --target "$triple" --workspace

# Flea's own tarball script runs the program to check its version, so this step runs on the target's Ubuntu
rm -rf "$work/dist"; mkdir "$work/dist"
podman run --rm --platform "linux/$arch" -v "$work/flea:/src:ro" -v "$work/dist:/dist" -w /src "$base" bash -c '
  apt-get update -qq && apt-get install -y -qq --no-install-recommends git >/dev/null 2>&1
  git config --global --add safe.directory /src
  exec bash packaging/flea-bin-tarball "$@"' - "/src/target/$triple/release/flea" "$version" "$name" /dist
FLEA_TARBALL="$(ls "$work/dist/"*.tar.gz)" FLEA_ARCH="$arch" FLEA_TAG="v$version" FLEA_PKG_REV="${FLEA_PKG_REV:-1+osmund1}" \
  FLEA_HOMEPAGE=https://github.com/osmund-os/flea FLEA_ORIGIN="OSmund's fork, ${commit:0:7}" bash "$here/build-flea-deb.sh" "$out"
