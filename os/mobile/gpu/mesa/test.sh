#!/bin/bash
# Tries the phone's Mesa on a PC, with the test program for the phone and Mesa's pretend chip. It answers like a
# Mali-G78 and takes every job, but computes nothing. So: the library has to accept the chip, and every step that
# needs a result has to notice that there is none.
#   test.sh WORK PROGRAM     WORK is build.sh's folder, PROGRAM is osmund-gpu for arm64
# SPDX-License-Identifier: MIT
set -euo pipefail
[ $# = 2 ] || { sed -n '2,6s/^# \{0,1\}//p' "$0"; exit 2; }
work="$(cd "$1" && pwd)"
program="$(realpath "$2")"
image=localhost/osmund-mesa-build
out="$(mktemp -d)"
trap 'rm -rf "${out:?}"' EXIT
fail() { echo "FAILED: $*" >&2; exit 1; }

# on CHIP STEP: what the step says, with the chip that has this number
on() {
  : > "$out/kmsg-$1-$2"
  timeout 300 nice -n19 podman run --rm --network none \
    -v "$work/out/opt/osmund-mesa:/opt/osmund-mesa:ro" -v "$work/shim:/shim:ro" -v "$program:/osmund-gpu:ro" \
    -v "$out/kmsg-$1-$2:/dev/kmsg" -e PAN_GPU_ID="$1" "$image" bash -c '
      shim="$(echo /shim/libpanfrost_noop_drm_shim.so)"
      exec /opt/osmund-mesa/with-gpu /usr/bin/env LD_PRELOAD="$shim" /osmund-gpu '"$2" > "$out/$1-$2" 2>&1 \
    && echo "exit 0" >> "$out/$1-$2" || echo "exit $?" >> "$out/$1-$2"
}
for step in look empty-job one-number clear moving; do on 9202 "$step" & done
on 9209 look & # a chip that does not exist
wait

says() { grep -q "$2" "$out/$1" || { cat "$out/$1"; fail "$1 does not say: $2"; }; }
says 9202-look 'Mali-G78 MC'
says 9202-look 'osmund1'
says 9202-look 'look: PASSED'
for step in empty-job one-number clear moving; do
  says "9202-$step" '^STOPPED: '
  says "9202-$step" '^exit 1$'
done
says 9209-look '^STOPPED: '
grep -h 'Mali-G78\|^STOPPED' "$out"/9*
echo "mesa for the phone: good"
