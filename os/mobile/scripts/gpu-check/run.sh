#!/bin/bash
# Tries the Pixel 6 Pro's graphics chip, one step at a time, on the phone as root. Nothing is shown on the screen
# and the system's own graphics libraries stay as they are.
#   run.sh setup    puts our Mesa and the test program into place, and saves nothing else
#   run.sh STEP     look, empty-job, one-number, clear, draw, moving, share, load-slow, load, load-full,
#                   moving-crc
#   run.sh status   which steps passed since the phone started
#   run.sh remove   takes everything away again
# A step only runs if the one before it passed since the phone was started. After a fault nothing runs until the
# phone has been switched off and on. The chip is held at its lowest clock until "load", and at 572 MHz at most
# until "load-full".
# SPDX-License-Identifier: MIT
set -euo pipefail
R="${SWITCH_ROOT:-}" # another root, for the test
here="$(cd "$(dirname "$0")" && pwd)"
steps=(look empty-job one-number clear draw moving share load-slow load load-full moving-crc)
state="$R/run/osmund-gpu"
logs="$R/var/log/osmund-gpu"
mesa="$R/opt/osmund-mesa"
program="$mesa/osmund-gpu"
stop() { echo "STOPPED: $*" >&2; exit 1; }
[ "$(id -u)" = 0 ] || stop "run this as root"

no_call() {
  local f="$R/run/osmund-modem/state.json"
  [ -r "$f" ] || ! systemctl -q is-active osmund-modemd || stop "the modem service does not say whether a call is on"
  # Not grep -q: it ends early, and with pipefail a call could then go unseen
  if [ -r "$f" ] && tr '{' '\n' < "$f" | grep '"direction"' | grep -v terminated > /dev/null; then
    stop "a call is in progress"
  fi
}

case "${1:-}" in
  setup)
    (cd "$here" && sha256sum -c SHA256SUMS) || stop "a file is damaged"
    [ ! -e "$mesa" ] || stop "$mesa is there already. Use: run.sh remove"
    tar -C "${R:-/}" --no-same-owner -xf "$here/osmund-mesa-arm64.tar.xz"
    install -m 755 "$here/osmund-gpu" "$program"
    echo "Ready. Next: $0 look"
    exit ;;
  status)
    for s in "${steps[@]}"; do [ ! -e "$state/$s" ] || echo "$s passed"; done
    [ ! -e "$state/fault" ] || { echo "FAULT:"; cat "$state/fault"; }
    exit ;;
  remove)
    rm -rf "${mesa:?}"
    echo "Removed. The logs stay in $logs"
    exit ;;
esac

at=-1
for i in "${!steps[@]}"; do [ "${steps[$i]}" != "${1:-}" ] || at=$i; done
[ "$at" -ge 0 ] && [ $# = 1 ] || { sed -n '2,12s/^# \{0,1\}//p' "$0"; exit 2; }
step="$1"
[ -x "$program" ] || stop "run first: $0 setup"
[ ! -e "$state/fault" ] || stop "there was a fault. Save the log, switch the phone off and on, then start again with look"
[ "$at" = 0 ] || [ -e "$state/${steps[$((at - 1))]}" ] || stop "${steps[$((at - 1))]} has to pass first"
no_call

# On this chip the very first power-up can fail when the phone starts. Then every reset fails too, until the phone
# has been off: https://github.com/TheNoswad/pixel6-mainline-nura (kernel patch 0012)
bad='panfrost.*(error powering|timeout|timed out|js fault|gpu fault|page fault|AS_ACTIVE|soft-stop failed|fatal error)'
old="$({ journalctl -k -b --no-pager 2>/dev/null || true; dmesg; } | grep -iE "$bad" | tail -3 || true)"
[ -z "$old" ] || stop "the chip had trouble before this test. Switch the phone off and on, do not just restart it:
$old"

freq=
for d in "$R"/sys/class/devfreq/*.gpu; do [ ! -d "$d" ] || freq="$d"; done
[ -n "$freq" ] || stop "the chip has no clock control, so it can't be held slow"
fastest="$(tr ' ' '\n' < "$freq/available_frequencies" | sort -n | tail -1)"
slowest="$(tr ' ' '\n' < "$freq/available_frequencies" | grep . | sort -n | head -1)"
before="$(cat "$freq/max_freq")"
trap 'echo "$before" > "$freq/max_freq"' EXIT
middle="$(tr ' ' '\n' < "$freq/available_frequencies" | grep . | sort -n | awk '$1 <= 572000000' | tail -1)"
case "$step" in
  load*)
    # Nothing here slows the chip down when a weak battery can't keep up, as Android does
    charge="$(cat "$R"/sys/class/power_supply/*/capacity 2>/dev/null | head -1 || true)"
    [ "${charge:-0}" -ge 40 ] || stop "the battery has to be at 40 % or more for this. It says ${charge:-nothing}"
    ;;
esac
case "$step" in
  load-full) echo "$fastest" > "$freq/max_freq" ;;
  load|moving-crc) echo "$middle" > "$freq/max_freq" ;;
  *) echo "$slowest" > "$freq/max_freq" ;;
esac

arguments=("$step")
mesa_debug=
case "$step" in
  load-slow) arguments=(load 20) ;;
  load|load-full) arguments=(load 60) ;;
  moving-crc) arguments=(moving) mesa_debug=crc ;;
esac

mkdir -p "$state" "$logs"
log="$logs/$(date +%Y%m%d-%H%M%S)-$step.log"
# If the phone stops dead, this is what the next start finds
if grep -qs 'was running' "$logs/last"; then
  echo "NOTE: last time the phone stopped when $(cat "$logs/last"). Look in $R/sys/fs/pstore before going that far again"
fi
echo "$step was running" > "$logs/last"
sync
code=0
# A unit of its own goes on if the connection breaks, and ends by itself
systemd-run --quiet --wait --pipe --collect --unit=osmund-gpu-check \
  -p RuntimeMaxSec=180 -p TimeoutStopSec=5 -p MemoryMax=1500M -p PrivateNetwork=yes \
  -E PAN_MESA_DEBUG="$mesa_debug" -E MESA_SHADER_CACHE_DISABLE=true \
  "${mesa#"$R"}/with-gpu" "${program#"$R"}" "${arguments[@]}" 2>&1 | tee "$log" || code=$?
if [ "$code" = 0 ] && ! grep -q ': PASSED$' "$log"; then code=1; fi
{ echo "--- kernel"; dmesg | grep -iE 'panfrost|\.gpu|osmund-gpu|gs-decon' | tail -60 || true; } >> "$log"
if [ "$code" != 0 ]; then
  grep -m1 STOPPED "$log" > "$state/fault" || echo "$step ended with $code" > "$state/fault"
  echo "$step failed" > "$logs/last"
  for dump in "$R"/sys/class/devcoredump/devcd*/data; do
    [ ! -e "$dump" ] || { head -c 64M "$dump" > "${log%.log}.devcoredump" || true; break; }
  done
  sync
  stop "$step did not pass. Log: $log. Do not go on; switch the phone off and on when it suits"
fi
echo "$step passed" > "$logs/last"
touch "$state/$step"
sync
next="${steps[$((at + 1))]:-}"
echo "Log: $log"
[ -z "$next" ] || echo "Next: $0 $next"
