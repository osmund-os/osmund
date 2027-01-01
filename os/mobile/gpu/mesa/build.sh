#!/bin/bash
# Builds Mesa with our patches for the phone, as a folder of its own next to the system's Mesa.
#   build.sh WORK [JOBS]     WORK gets the source, the build and osmund-mesa-arm64.tar.xz
# Needs podman. About 3 GB of room, most of it the image (podman rmi localhost/osmund-mesa-build).
# Steps that are done are not done again; remove WORK to start over.
# SPDX-License-Identifier: MIT
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
version=26.2.4
sum=bce5f7fbebb934373b86c999a064d52fb5065878dc57f287f95346648ec832e9
image=localhost/osmund-mesa-build
prefix=/opt/osmund-mesa
[ $# -ge 1 ] || { sed -n '2,7s/^# \{0,1\}//p' "$0"; exit 2; }
mkdir -p "$1"
work="$(cd "$1" && pwd)"
jobs="${2:-4}"

tarball="$work/mesa-$version.tar.xz"
[ -e "$tarball" ] || curl -fL -o "$tarball" "https://archive.mesa3d.org/mesa-$version.tar.xz"
echo "$sum  $tarball" | sha256sum -c -
podman image exists "$image" || nice -n19 podman build --platform linux/amd64 -t "$image" -f "$here/Containerfile" "$here"

if [ ! -e "$work/src/.patched" ]; then
  rm -rf "${work:?}/src" "${work:?}/tools" "${work:?}/arm64" # the source changed, so they are out of date
  mkdir "$work/src"
  tar xf "$tarball" -C "$work/src" --strip-components=1
  for p in "$here"/0*.patch; do patch -d "$work/src" -p1 --fuzz=0 < "$p"; done
  # Shows in GL_VERSION and in the library's name, so nobody takes it for the system's
  echo "$version-osmund1" > "$work/src/VERSION"
  touch "$work/src/.patched"
fi

in_image() {
  nice -n19 podman run --rm --network none -v "$work:/work" -v "$here:/recipe:ro" -w /work "$image" bash -euc "$1"
}

# Everything but the one driver is off. No LLVM: the system's Mesa stays for drawing on the processor.
options="-Db_ndebug=true -Dgallium-drivers=panfrost -Dvulkan-drivers= -Dplatforms=wayland
  -Dglx=disabled -Dglvnd=enabled -Degl=enabled -Dgbm=enabled -Dgles1=disabled -Dgles2=enabled -Dopengl=true
  -Dgallium-va=disabled -Dvalgrind=disabled -Dlibunwind=disabled -Dlmsensors=disabled -Dtools=drm-shim"

# The compiler for the driver's own small programs runs on the PC, once and briefly, so it is built fast and not good
if [ ! -e "$work/tools/bin/panfrost_compile" ]; then
  # shellcheck disable=SC2086
  in_image "[ -e tools/build.ninja ] || meson setup tools src $(echo $options) -Dbuildtype=plain -Dllvm=enabled -Dmesa-clc=enabled -Dprecomp-compiler=enabled
    ninja -C tools -j$jobs src/compiler/clc/mesa_clc src/compiler/spirv/vtn_bindgen2 src/panfrost/clc/panfrost_compile
    mkdir -p tools/bin
    cp tools/src/compiler/clc/mesa_clc tools/src/compiler/spirv/vtn_bindgen2 tools/src/panfrost/clc/panfrost_compile tools/bin/"
fi

# shellcheck disable=SC2086
in_image "export PATH=/work/tools/bin:\$PATH
  [ -e arm64/build.ninja ] || meson setup arm64 src --cross-file /recipe/arm64.ini --prefix $prefix --libdir lib $(echo $options) \
    -Dbuildtype=release -Doptimization=2 -Dllvm=disabled -Dmesa-clc=system -Dprecomp-compiler=system
  ninja -C arm64 -j$jobs
  rm -rf out && DESTDIR=/work/out meson install -C arm64 --no-rebuild --strip >/dev/null"

# The pretend graphics chip is for tests on the PC and does not go to the phone
root="$work/out$prefix"
rm -rf "$work/shim" "$root/include" "$root/lib/pkgconfig"
mkdir "$work/shim"
mv "$root"/lib/lib*_noop_drm_shim.so "$work/shim/"
install -m 755 "$here/with-gpu" "$root/with-gpu"
install -m 644 "$work/src/docs/license.rst" "$root/LICENSE.rst"
tar -C "$work/out" --sort=name --owner=0 --group=0 --mtime=@0 -cJf "$work/osmund-mesa-arm64.tar.xz" "${prefix#/}"
sha256sum "$work/osmund-mesa-arm64.tar.xz"
