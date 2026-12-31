# shellcheck shell=bash
# What switch-over.sh and roll-back.sh share. Both run on the phone.
# SPDX-License-Identifier: MIT
R="${SWITCH_ROOT:-/}"                   # another root, for the test. Never empty
KEPT="$R/var/lib/osmund-switch"         # what the way back needs
OLD_STATE="$R/run/omamobile-sit/state.json"
NEW_STATE="$R/run/osmund-modem/state.json"
# shellcheck disable=SC2034
OLD_UNITS='omamobile-(aoc|audio.*|speaker.*|earpiece.*|modem.*|sit.*|mmd)\.(service|timer|target)'
# shellcheck disable=SC2034
OUR_UNITS=(osmund-aoc osmund-speakers osmund-modem osmund-modemd)

say() { echo "== $*"; }
stop() { echo "STOPPED: $*" >&2; exit 1; }

# Ends everything here if a call is on, or if nobody can tell
no_call() {
  local f known=
  for f in "$OLD_STATE" "$NEW_STATE"; do
    [ -r "$f" ] || continue
    known=1
    if tr '{' '\n' < "$f" | grep '"direction"' | grep -qv terminated; then
      stop "a call is in progress. Run this again after it"
    fi
  done
  if [ -z "$known" ] && { systemctl -q is-active omamobile-sitd || systemctl -q is-active osmund-modemd; }; then
    stop "the modem service runs but does not say whether a call is on"
  fi
  if grep -q RUNNING "$R"/proc/asound/card*/pcm4p/sub0/status 2>/dev/null; then
    stop "the sound of a call is on"
  fi
}

# No text may be left behind in a service that is about to end
no_unread() {
  if [ -r "$1" ] && grep -Eq '"unread": ?[1-9]' "$1"; then
    stop "texts wait to be fetched. Unlock the phone, open Messages, and run this again"
  fi
}

restart_phone() {
  sync
  if [ "${1:-}" = --no-restart ]; then
    say "Restart the phone now: systemctl reboot"
  else
    no_call
    say "Restarting the phone"
    systemctl reboot
  fi
}
