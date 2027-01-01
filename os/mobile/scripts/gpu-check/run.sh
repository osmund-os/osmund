#!/bin/bash
# Tries the Pixel 6 Pro's graphics chip, one step at a time, on the phone as root. Nothing is shown on the screen
# and the system's own graphics libraries stay as they are.
#   run.sh setup    puts our Mesa and the test program into place, and saves nothing else
#   run.sh STEP     look, empty-job, one-number, clear, draw, moving, share, load-slow, load, moving-crc
#   run.sh status   which steps passed since the phone started
#   run.sh remove   takes everything away again
# A step only runs if the one before it passed since the phone was started. After a fault nothing runs until the
# phone has been restarted. The chip is held at its lowest clock until "load".
# SPDX-License-Identifier: MIT
set -euo pipefail
R="${SWITCH_ROOT:-}" # another root, for the test
here="$(cd "$(dirname "$0")" && pwd)"
steps=(look empty-job one-number clear draw moving share load-slow load moving-crc)
state="$R/run/osmund-gpu"
logs="$R/var/log/osmund-gpu"
mesa="$R/opt/osmund-mesa"
program="$mesa/osmund-gpu"
stop() { echo "STOPPED: $*" >&2; exit 1; }
[ "$(id -u)" = 0 ] || stop "run this as root"

no_call() {
  local f="$R/run/osmund-modem/state.json"
  [ -r "$f" ] || ! systemctl -q is-active osmund-modemd || stop "the modem service does not say whether a call is on"
  if [ -r "$f" ] && tr '{' '\n' < "$f" | grep '"direction"' | grep -qv terminated; then stop "a call is in progress"; fi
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
[ "$at" -ge 0 ] && [ $# = 1 ] || { sed -n '2,10s/^# \{0,1\}//p' "$0"; exit 2; }
step="$1"
[ -x "$program" ] || stop "run first: $0 setup"
[ ! -e "$state/fault" ] || stop "there was a fault. Save the log, restart the phone, then start again with look"
[ "$at" = 0 ] || [ -e "$state/${steps[$((at - 1))]}" ] || stop "${steps[$((at - 1))]} has to pass first"
no_call

freq=
for d in "$R"/sys/class/devfreq/*.gpu; do [ ! -d "$d" ] || freq="$d"; done
[ -n "$freq" ] || stop "the chip has no clock control, so it can't be held slow"
fastest="$(tr ' ' '\n' < "$freq/available_frequencies" | sort -n | tail -1)"
slowest="$(tr ' ' '\n' < "$freq/available_frequencies" | grep . | sort -n | head -1)"
before="$(cat "$freq/max_freq")"
trap 'echo "$before" > "$freq/max_freq"' EXIT
case "$step" in
  load|moving-crc) echo "$fastest" > "$freq/max_freq" ;;
  *) echo "$slowest" > "$freq/max_freq" ;;
esac

arguments=("$step")
mesa_debug=
case "$step" in
  load-slow) arguments=(load 20) ;;
  load) arguments=(load 60) ;;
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
  stop "$step did not pass. Log: $log. Do not go on; restart the phone when it suits"
fi
echo "$step passed" > "$logs/last"
touch "$state/$step"
sync
next="${steps[$((at + 1))]:-}"
echo "Log: $log"
[ -z "$next" ] || echo "Next: $0 $next"
