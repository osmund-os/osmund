#!/bin/bash
# Moves a Pixel 6 Pro from the test software to OSmund's own modem and sound services. Run it on the phone,
# from the folder it came in. It checks everything first and changes nothing if anything is missing. If a
# change fails, it undoes what it did.
#   switch-over.sh                check, change, restart the phone
#   switch-over.sh --check        only check
#   switch-over.sh --no-restart   check and change
#   switch-over.sh --after        after the restart: look whether all is well, and check the speakers
# SPDX-License-Identifier: MIT
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
# shellcheck source=/dev/null
. "$here/common.sh"
files="$here/files"
VENDOR="$R/usr/lib/omamobile-vendor/modem/root"
SUMS="$R/etc/omamobile/modem-nv.sha256"
BOARD="$R/var/lib/omamobile-vendor/modem/props.conf"
# The access point of the SIM in this phone, typed in so that nothing depends on recognising the SIM
APN="${APN-uk.lebara.mobi}" APN_USER="${APN_USER-wap}" APN_PASSWORD="${APN_PASSWORD-wap}"

[ "$(id -u)" = 0 ] || stop "run this as root"

after() {
  [ -e "$KEPT/switched" ] || stop "this phone was not switched over"
  no_call
  local n=0 unit bad=
  say "Waiting for the network, up to three minutes"
  while [ "$n" -lt 90 ]; do
    grep -q '"stage":"running"' "$NEW_STATE" 2>/dev/null && break
    n=$((n + 1)); sleep "${SWITCH_STEP:-2}"
  done
  for unit in "${OUR_UNITS[@]}"; do
    if systemctl -q is-active "$unit"; then echo "   $unit runs"; else echo "   $unit DOES NOT RUN"; bad=1; fi
  done
  grep -q '"stage":"running"' "$NEW_STATE" 2>/dev/null || { echo "   the modem is NOT registered"; bad=1; }
  "$R/usr/local/bin/osmund-sound" status || bad=1
  if [ -n "$bad" ]; then
    journalctl -b --no-pager -n 40 -u osmund-modem -u osmund-modemd -u osmund-speakers || true
    stop "not everything works. The way back is $here/roll-back.sh"
  fi
  if ! "$R/usr/local/bin/osmund-sound" status | grep -qx 'protected, checked'; then
    say "A quiet test sound plays for five seconds, to see that the speakers' protection works"
    if "$R/usr/local/bin/osmund-sound" verify; then
      no_call
      systemctl restart osmund-speakers
      "$R/usr/local/bin/osmund-sound" status
    else
      echo "   The speakers stay at their lower level. Stop what is playing and run this again"
    fi
  fi
  say "All is well. Now try a text each way, a call each way, and data without Wi-Fi"
}

check() {
  local f name
  say "Checking"
  grep -qa raven "$R/proc/device-tree/compatible" || stop "this is not a Pixel 6 Pro"
  [ ! -e "$KEPT/switched" ] || stop "this phone is switched over already. After its restart run: $here/switch-over.sh --after"
  [ ! -e "$KEPT" ] || stop "$KEPT is left from another try. Run roll-back.sh first"
  (cd "$here" && sha256sum --quiet -c SHA256SUMS) || stop "the files did not arrive whole"
  for name in osmund-modemd osmund-sound osmund-telephony; do
    f="$files/usr/local/bin/$name"
    [ -x "$f" ] || stop "$name is missing"
  done
  [ -e "$files/usr/lib/osmund/ladspa/osmund_limiter.so" ] || stop "the limiter is missing"
  for f in "$VENDOR" "$SUMS" "$BOARD"; do [ -e "$f" ] || stop "$f is missing"; done
  for name in debugfs modprobe ip pkill systemd-inhibit; do
    command -v "$name" >/dev/null || stop "the program $name is missing"
  done
  for name in pcie-gs201-cp shm_ipc boot_device_spi cpif snd_soc_cs35l41_spi; do
    modinfo "$name" >/dev/null 2>&1 || stop "the driver $name is missing"
  done
  modinfo -p snd_soc_cs35l41 | grep -q boost_en || echo "   note: this kernel can't switch the voltage booster off; the speakers may crackle"
  [ "$(df -Pm "$R/usr" | awk 'END { print $4 }')" -gt 200 ] || stop "less than 200 MB are free"
  # Reads the partitions and the calibration, and touches neither modem nor speakers
  "$files/usr/local/bin/osmund-modemd" check "$VENDOR" "$SUMS" "$BOARD" || stop "the modem would not start"
  "$files/usr/local/bin/osmund-sound" check || stop "the speakers would stay muted"
  no_call
  no_unread "$OLD_STATE"
}

change() {
  local f unit file
  install -d -m 700 "$KEPT" "$KEPT/units" "$KEPT/wireplumber"
  cp "$here/roll-back.sh" "$here/common.sh" "$KEPT/"
  # What is there now, and what is new
  : > "$KEPT/masked"
  (cd "$files" && find . -type f | sed 's|^\./||' | sort) > "$KEPT/files"
  while read -r f; do
    if [ -e "$R/$f" ] || [ -L "$R/$f" ]; then echo "$f"; fi
  done < "$KEPT/files" > "$KEPT/replaced"
  tar -C "$R" -cf "$KEPT/before.tar" -T "$KEPT/replaced"
  touch "$KEPT/changing"

  say "Installing"
  while read -r f; do
    install -d "$(dirname "$R/$f")"
    # A new file under the old name: a program that runs now keeps its own
    install -m "$(stat -c %a "$files/$f")" "$files/$f" "$R/$f.new"
    mv -f "$R/$f.new" "$R/$f"
  done < "$KEPT/files"
  if [ ! -e "$R/usr/lib/osmund/modem-vendor" ]; then
    install -d "$R/usr/lib/osmund"
    cp -a "$VENDOR" "$R/usr/lib/osmund/modem-vendor.new"
    mv "$R/usr/lib/osmund/modem-vendor.new" "$R/usr/lib/osmund/modem-vendor"
  fi
  install -d -m 700 "$R/etc/osmund/modem" "$R/var/lib/osmund-modem"
  install -m 600 "$SUMS" "$R/etc/osmund/modem/memory.sha256"
  (umask 077; grep cdt_hwid "$BOARD" > "$R/etc/osmund/modem/board.props")
  sed -i "s|^apn = auto\$|apn = $APN|; s|^apn_user =\$|apn_user = $APN_USER|; s|^apn_password =\$|apn_password = $APN_PASSWORD|" \
    "$R/etc/osmund/modem.conf"
  if [ -r "$R/var/lib/omamobile-sit/call-volume" ]; then
    install -m 600 "$R/var/lib/omamobile-sit/call-volume" "$R/var/lib/osmund-modem/call-volume"
  fi

  say "Old services off, ours on, from the next start"
  # Kept from starting, not stopped: the old modem goes off with the phone, as always
  systemctl list-unit-files --no-legend 'omamobile-*' | awk '$2 != "masked" { print $1 }' |
    { grep -Ex "$OLD_UNITS" || true; } > "$KEPT/old-units"
  while read -r unit; do
    file="$R/etc/systemd/system/$unit"
    if [ -f "$file" ] && [ ! -L "$file" ]; then mv "$file" "$KEPT/units/"; fi
    echo "$unit" >> "$KEPT/masked"
    systemctl mask "$unit"
  done < "$KEPT/old-units"
  for f in "$R"/usr/share/wireplumber/wireplumber.conf.d/5?-omamobile-*; do
    if [ -e "$f" ]; then mv "$f" "$KEPT/wireplumber/"; fi
  done
  systemctl daemon-reload
  systemctl enable "${OUR_UNITS[@]}"
  "$R/usr/local/bin/osmund-modemd" check
  no_call
  touch "$KEPT/switched"
}

case "${1:-}" in
  --after) after; exit ;;
  --check) check; say "Everything is in place. Nothing was changed"; exit ;;
  ''|--no-restart) ;;
  *) sed -n '2,9s/^# \{0,1\}//p' "$0"; exit 2 ;;
esac
check
undo() {
  trap - EXIT
  if [ ! -e "$KEPT/changing" ]; then
    mv "$KEPT" "$KEPT.unused.$(date +%s)" 2>/dev/null || true
    stop "nothing was changed yet"
  fi
  echo "A change failed; undoing" >&2
  "$KEPT/roll-back.sh" --undo || echo "UNDOING FAILED TOO. Look at $KEPT" >&2
  exit 1
}
trap undo EXIT
change
trap - EXIT
say "Changed. After the restart run: $here/switch-over.sh --after"
restart_phone "${1:-}"
