#!/usr/bin/env bash
# Package an OSmund open-weight AI model artifact into an Architecture: all .deb for the osmund.uk APT repository.
# Usage: scripts/build-model-deb.sh <pkg-name> <version> <src-dir> <install-subdir> [out-dir] [extra-depends] [description]
# Example: scripts/build-model-deb.sh osmund-model-s1 0.1.0 /path/to/s1 s1 build/debs
set -euo pipefail
PKG="${1:?package name required (e.g. osmund-model-s1)}"
VER="${2:?version required (e.g. 0.1.0)}"
SRC="${3:?source directory required}"
SUB="${4:?install subdir under /usr/share/osmund/models/ required}"
OUT="${5:-build/debs}"
EXTRA_DEPS="${6:-}"
DESC="${7:-OSmund on-device open-weight AI model package (${SUB})}"

[[ "$PKG" =~ ^(osmund|obuntu)-[a-z0-9-]+$ ]] || { echo "Package name must start with osmund- or obuntu-" >&2; exit 2; }
[[ -d "$SRC" ]] || { echo "Source dir not found: $SRC" >&2; exit 2; }

DEPS="osmund-ai | obuntu-ai"
if [[ -n "$EXTRA_DEPS" ]]; then
  DEPS="${DEPS}, ${EXTRA_DEPS}"
fi

STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT
mkdir -p "$STAGE/DEBIAN" "$STAGE/usr/share/osmund/models/$SUB" "$STAGE/usr/share/doc/$PKG" "$OUT"
cp -a "$SRC/." "$STAGE/usr/share/osmund/models/$SUB/"
# Install Debian-standard /usr/share/doc/<pkg>/copyright from bundled ATTRIBUTION + LICENSE files
{
  echo "Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/"
  echo "Upstream-Name: ${PKG}"
  echo "Source: https://github.com/osmund-os/osmund"
  echo ""
  for f in "$SRC"/ATTRIBUTION*.txt "$SRC"/NOTICE*.txt "$SRC"/LICENSE*.txt; do
    if [[ -f "$f" ]]; then
      echo "=== $(basename "$f") ==="
      cat "$f"
      echo ""
    fi
  done
} > "$STAGE/usr/share/doc/$PKG/copyright"
chmod -R a+rX,go-w "$STAGE/usr/share/osmund/models/$SUB" "$STAGE/usr/share/doc/$PKG"
SIZE="$(du -sk "$STAGE/usr" | awk '{print $1}')"

cat > "$STAGE/DEBIAN/control" <<CTRL
Package: ${PKG}
Version: ${VER}
Section: misc
Priority: optional
Architecture: all
Installed-Size: ${SIZE}
Maintainer: OSmund <security@osmund.uk>
Homepage: https://osmund.uk
Depends: ${DEPS}
Description: ${DESC}
 Open-weight model packaged by osmund-os/osmund for the OSmund APT repository.
CTRL

dpkg-deb -Zzstd -z1 --build --root-owner-group "$STAGE" "$OUT/${PKG}_${VER}_all.deb"
echo "Built $OUT/${PKG}_${VER}_all.deb"
