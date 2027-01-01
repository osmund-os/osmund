#!/bin/bash
# Finds out how loud a Pixel 6 Pro's speakers may be. Run it on the phone as root, lying on a table, unplugged,
# in a quiet room. It takes about four minutes and plays a tune louder step by step. It stops by itself at the
# first reading that makes no sense, and afterwards the everyday sound comes back, whatever happened.
#   test.sh                   test only, up to 797/17
#   test.sh --keep            and use the highest level that passed from now on
#   test.sh --stock [--keep]  also try Android's own level, 817/17
#   test.sh --warm [--keep]   with twice the power that loud music gets now, if the coils stay cool enough
#   test.sh --back            back to the everyday level
# SPDX-License-Identifier: MIT
set -euo pipefail
R="${SWITCH_ROOT:-/}" # another root, for the test
sound="$R/usr/local/bin/osmund-sound"
stop() { echo "STOPPED: $*" >&2; exit 1; }
[ "$(id -u)" = 0 ] || stop "run this as root"

no_call() {
  local f="$R/run/osmund-modem/state.json"
  [ -r "$f" ] || ! systemctl -q is-active osmund-modemd || stop "the modem service does not say whether a call is on"
  if [ -r "$f" ] && tr '{' '\n' < "$f" | grep '"direction"' | grep -qv terminated; then stop "a call is in progress"; fi
}
# Music's share of heat has to fit the level that is kept: 1 dB less for every dB the amplifiers go up
usual="$R/usr/share/pipewire/pipewire.conf.d/60-osmund-limiter.conf"
own="$R/etc/pipewire/pipewire.conf.d/60-osmund-limiter.conf"
mark="# Written by speaker-level/test.sh"
fit_music() {
  local budget
  case "$("$sound" level)" in
    777/*) budget=-15.5 ;;
    797/*) budget=-18.0 ;;
    817/*) budget=-20.5 ;;
    *) budget= ;;
  esac
  # Kept from a test with --warm
  if [ -n "$budget" ] && [ -e "$R/var/lib/osmund-sound/warm" ]; then
    budget="$(awk -v b="$budget" 'BEGIN { printf "%.1f", b + 3 }')"
  fi
  if [ -e "$own" ] && ! grep -qF "$mark" "$own"; then
    echo "NOTE: $own is somebody's own. Its power budget should be ${budget:--13.0}"
    return
  fi
  if [ -n "$budget" ]; then
    mkdir -p "$(dirname "$own")"
    { echo "$mark"; sed 's/"Power budget (dBFS)" = [-0-9.]*/"Power budget (dBFS)" = '"$budget"'/' "$usual"; } > "$own.new"
    grep -q "= $budget" "$own.new" || stop "the music settings don't have a power budget"
    mv "$own.new" "$own"
  elif [ -e "$own" ]; then
    mv "$own" "$own.off"
  fi
  pkill -x pipewire || true # the phone's session starts it again
}

args=()
for a in "$@"; do
  case "$a" in
    --back)
      no_call
      "$sound" level everyday
      systemctl reset-failed osmund-speakers 2>/dev/null || true
      systemctl restart osmund-speakers
      fit_music
      "$sound" status
      exit ;;
    --stock|--warm|--keep) args+=("$a") ;;
    *) sed -n '2,11s/^# \{0,1\}//p' "$0"; exit 2 ;;
  esac
done

no_call
"$sound" check
grep -q "Power budget" "$usual" || stop "install the new music settings first: $usual"
"$sound" status | grep -q '^protected, checked' || stop "the speakers are not protected and checked yet: osmund-sound verify"
log="$R/var/log/osmund-speaker-level.$(date +%Y%m%d-%H%M%S).log"
systemctl stop osmund-speakers
# In a unit of its own: when the connection breaks it goes on by itself, and however it ends, the speakers are
# muted first and the everyday service comes back
result=0
systemd-run --quiet --wait --pipe --collect --unit=osmund-speaker-level \
  -p Conflicts=osmund-speakers.service -p RuntimeMaxSec=900 -p TimeoutStopSec=10 \
  -p ExecStopPost="$sound mute" -p "ExecStopPost=-/usr/bin/systemctl --no-block start osmund-speakers.service" \
  "$sound" level-test "${args[@]}" 2>&1 | tee "$log" || result=$?
if [ "$result" = 0 ] && [[ " ${args[*]} " = *" --keep "* ]]; then
  mkdir -p "$R/var/lib/osmund-sound"
  if [[ " ${args[*]} " = *" --warm "* ]]; then
    touch "$R/var/lib/osmund-sound/warm"
  else
    rm -f "${R:?}/var/lib/osmund-sound/warm"
  fi
fi
systemctl start osmund-speakers || true
"$sound" status || echo "The speakers are muted. Look at: journalctl -u osmund-speakers"
fit_music
echo "Kept now: $("$sound" level)"
echo "The readings are in $log"
exit "$result"
