#!/bin/bash
# Runs gpu-check/run.sh on a pretend phone: order of the steps, a call, a fault, a freeze, and the clock.
# Needs root or bwrap.
# SPDX-License-Identifier: MIT
set -euo pipefail
[ "$(id -u)" = 0 ] || exec bwrap --unshare-user --uid 0 --gid 0 --dev-bind / / "$0" "$@"
mobile="$(cd "$(dirname "$0")/.." && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "${work:?}"' EXIT
fail() { echo "FAILED: $*" >&2; [ ! -e "$work/out" ] || cat "$work/out" >&2; exit 1; }
export SWITCH_ROOT="$work/phone"
r="$SWITCH_ROOT"
clock="$r/sys/class/devfreq/1c500000.gpu"
mkdir -p "$work/fake" "$work/kit/opt/osmund-mesa" "$r/run/osmund-modem" "$r/sys/class/power_supply/battery" "$clock"
echo "151000000 302000000 572000000 762000000" > "$clock/available_frequencies"
echo 762000000 > "$clock/max_freq"
echo 30 > "$r/sys/class/power_supply/battery/capacity"

# What the phone gets: a pretend Mesa and a pretend program
printf '#!/bin/sh\nexec "$@"\n' > "$work/kit/opt/osmund-mesa/with-gpu"
chmod +x "$work/kit/opt/osmund-mesa/with-gpu"
tar -C "$work/kit" -cJf "$work/kit/osmund-mesa-arm64.tar.xz" opt/osmund-mesa
rm -r "$work/kit/opt"
cp "$mobile/scripts/gpu-check/run.sh" "$work/kit/"
cat > "$work/kit/osmund-gpu" <<'S'
#!/bin/sh
echo "$* at $(cat "$SWITCH_ROOT"/sys/class/devfreq/*.gpu/max_freq) $PAN_MESA_DEBUG" >> "$SWITCH_ROOT/ran"
if [ -e "$SWITCH_ROOT/break" ]; then echo "STOPPED: the kernel complains"; exit 1; fi
[ -e "$SWITCH_ROOT/silent" ] || echo "$1: PASSED"
S
(cd "$work/kit" && sha256sum osmund-gpu osmund-mesa-arm64.tar.xz > SHA256SUMS)

cat > "$work/fake/systemd-run" <<'S'
#!/bin/bash
while [ $# -gt 0 ]; do case "$1" in -p) shift 2 ;; -E) export "${2?}"; shift 2 ;; -*) shift ;; *) break ;; esac; done
first="$SWITCH_ROOT$1" second="$SWITCH_ROOT$2"
shift 2
exec "$first" "$second" "$@"
S
printf '#!/bin/sh\nexit 0\n' > "$work/fake/systemctl"
printf '#!/bin/sh\ncat "$SWITCH_ROOT/dmesg"\n' > "$work/fake/dmesg"
printf '#!/bin/sh\nexit 1\n' > "$work/fake/journalctl"
{
  echo "panfrost 1c500000.gpu: [drm] Failed to register cooling device"
  echo "panfrost 1c500000.gpu: default coherency"
  echo "panfrost 1c500000.gpu: [drm] Initialized panfrost 1.6.0"
} > "$r/dmesg" # harmless
chmod +x "$work/fake/"*
export PATH="$work/fake:$PATH"
t="$work/kit/run.sh"
runs() { "$t" "$@" > "$work/out" 2>&1; }
call() { echo "{\"calls\":[$1]}" > "$r/run/osmund-modem/state.json"; }

call ''
if runs look; then fail "it ran without being set up"; fi
runs setup || fail "setup"
if runs setup; then fail "setup wrote over an older one"; fi
if runs draw; then fail "draw ran first"; fi
call '{"direction":"incoming","state":"active"}'
if runs look; then fail "it ran during a call"; fi
call '{"direction":"incoming","state":"terminated"}'
cp "$r/dmesg" "$work/good"
echo "panfrost 1c500000.gpu: error powering up gpu shader" >> "$r/dmesg"
if runs look; then fail "it used a chip that did not start"; fi
cp "$work/good" "$r/dmesg"
[ ! -e "$r/ran" ] || fail "something ran too early"

for s in look empty-job one-number clear draw moving share; do runs "$s" || fail "$s"; done
if runs load-slow; then fail "hard work on a low battery"; fi
echo 80 > "$r/sys/class/power_supply/battery/capacity"
for s in load-slow load load-full moving-crc; do runs "$s" || fail "$s"; done
cat > "$work/want" <<'S'
look at 151000000 
empty-job at 151000000 
one-number at 151000000 
clear at 151000000 
draw at 151000000 
moving at 151000000 
share at 151000000 
load 20 at 151000000 
load 60 at 572000000 
load 60 at 762000000 
moving at 572000000 crc
S
diff "$work/want" "$r/ran" || fail "not the right steps, or not at the right clock"
[ "$(cat "$clock/max_freq")" = 762000000 ] || fail "the clock did not come back"

# A fault: nothing runs any more, not even the first step
touch "$r/break"
if runs clear; then fail "a fault passed"; fi
rm "$r/break" "$r/ran"
if runs look; then fail "it went on after a fault"; fi
[ ! -e "$r/ran" ] || fail "the chip was used after a fault"
runs status && grep -q "the kernel complains" "$work/out" || fail "status does not tell the fault"
[ "$(cat "$clock/max_freq")" = 762000000 ] || fail "the clock did not come back after a fault"

# A restart after a freeze
rm -r "$r/run/osmund-gpu"
echo "clear was running" > "$r/var/log/osmund-gpu/last"
runs look && grep -q "stopped when clear was running" "$work/out" || fail "it does not tell where the phone stopped"
# A program that ends without a word has not passed
touch "$r/silent"
if runs empty-job; then fail "silence passed"; fi

runs remove
[ ! -e "$r/opt/osmund-mesa" ] || fail "something was left behind"
echo "gpu-check: good"
