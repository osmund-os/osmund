#!/bin/bash
# make-bundle.sh BINARIES OUT.tar: packs the arm64 programs, their configuration and the two scripts, for
# moving a phone over (docs/MODEM.md).
# SPDX-License-Identifier: MIT
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
overlay="$here/../../rootfs-overlay"
bins="${1:?}" out="${2:?}"
work="$(mktemp -d)"
trap 'rm -rf "${work:?}"' EXIT
mkdir -p "$work/files/usr/local/bin"
for name in osmund-modemd osmund-sound osmund-telephony; do
  install -m 755 "$bins/$name" "$work/files/usr/local/bin/"
done
install -D -m 644 "$bins/osmund_limiter.so" "$work/files/usr/lib/osmund/ladspa/osmund_limiter.so"
(cd "$overlay" && tar -cf - \
  etc/osmund/modem.conf etc/modprobe.d/osmund-raven.conf etc/udev/rules.d/65-osmund-modem.rules \
  etc/NetworkManager/conf.d/99-osmund-mobile-privacy.conf \
  etc/systemd/system/osmund-{aoc,speakers,modem-awake,modem,modemd}.service \
  usr/share/alsa/ucm2 usr/share/wireplumber usr/share/pipewire) | tar -xf - -C "$work/files"
find "$work/files" -type f ! -path '*/bin/*' -exec chmod 644 {} +
install -m 755 "$here/switch-over.sh" "$here/roll-back.sh" "$work/"
install -m 644 "$here/common.sh" "$work/"
(cd "$work" && find . -type f ! -name SHA256SUMS -print0 | sort -z | xargs -0 sha256sum > SHA256SUMS)
tar -C "$work" --owner=0 --group=0 -cf "$out" .
