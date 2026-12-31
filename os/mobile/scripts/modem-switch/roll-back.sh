#!/bin/bash
# Puts the test software back where switch-over.sh replaced it, and restarts the phone. Run it on the phone.
#   roll-back.sh                go back, restart the phone
#   roll-back.sh --check        only check
#   roll-back.sh --no-restart   go back
# SPDX-License-Identifier: MIT
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
# shellcheck source=/dev/null
. "$here/common.sh"

[ "$(id -u)" = 0 ] || stop "run this as root"
case "${1:-}" in
  ''|--check|--no-restart|--undo) ;;
  *) sed -n '2,5s/^# \{0,1\}//p' "$0"; exit 2 ;;
esac

say "Checking"
for f in files replaced before.tar masked units wireplumber; do
  [ -e "$KEPT/$f" ] || stop "$KEPT/$f is missing: this phone was not switched over by switch-over.sh"
done
tar -tf "$KEPT/before.tar" > /dev/null || stop "the kept files can't be read"
if [ "${1:-}" != --undo ]; then
  no_call
  no_unread "$NEW_STATE"
fi
if [ "${1:-}" = --check ]; then say "The way back is open. Nothing was changed"; exit; fi

say "Going back"
systemctl disable "${OUR_UNITS[@]}" 2>/dev/null || true
while read -r unit; do systemctl unmask "$unit"; done < "$KEPT/masked"
for f in "$KEPT"/units/*; do if [ -e "$f" ]; then mv "$f" "$R/etc/systemd/system/"; fi; done
for f in "$KEPT"/wireplumber/*; do
  if [ -e "$f" ]; then mv "$f" "$R/usr/share/wireplumber/wireplumber.conf.d/"; fi
done
# Ours go, and what was there before comes back
while read -r f; do
  if ! grep -qxF "$f" "$KEPT/replaced"; then rm -f "${R:?}/${f:?}"; fi
done < "$KEPT/files"
tar -C "$R" --unlink-first -xpf "$KEPT/before.tar"
systemctl daemon-reload
# Texts, this phone's settings and Google's files stay where they are; they do no harm
if [ -r "$R/var/lib/osmund-modem/call-volume" ] && [ -d "$R/var/lib/omamobile-sit" ]; then
  cp "$R/var/lib/osmund-modem/call-volume" "$R/var/lib/omamobile-sit/call-volume"
fi
mv "$KEPT" "$KEPT.done.$(date +%s)"
say "The test software is back"
[ "${1:-}" != --undo ] || exit 0
restart_phone "${1:-}"
