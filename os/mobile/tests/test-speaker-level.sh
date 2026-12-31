#!/bin/bash
# Runs speaker-level/test.sh on a pretend phone: during a call, with nothing passed, with a level kept, and back.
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
conf=etc/pipewire/pipewire.conf.d/60-osmund-limiter.conf
mkdir -p "$work/fake" "$r"/{usr/local/bin,usr/share/pipewire/pipewire.conf.d,run/osmund-modem,var/log}
cp "$mobile/rootfs-overlay/usr/share/pipewire/pipewire.conf.d/60-osmund-limiter.conf" "$r/usr/share/pipewire/pipewire.conf.d/"
cat > "$r/usr/local/bin/osmund-sound" <<'S'
#!/bin/sh
echo "sound $*" >> "$SWITCH_ROOT/log"
case "$*" in
  status) echo "protected, checked" ;;
  level) cat "$SWITCH_ROOT/level" 2>/dev/null || echo "everyday: 757/17, booster off" ;;
  "level everyday") mv "$SWITCH_ROOT/level" "$SWITCH_ROOT/old-level" ;;
  level-test*--keep*) echo "797/17, booster on" > "$SWITCH_ROOT/level" ;;
  level-test*) [ ! -e "$SWITCH_ROOT/break" ] ;;
esac
S
cat > "$work/fake/systemd-run" <<'S'
#!/bin/bash
while [ $# -gt 0 ]; do case "$1" in -p) shift 2 ;; -*) shift ;; *) break ;; esac; done
exec "$@"
S
printf '#!/bin/sh\necho "systemctl $*" >> "$SWITCH_ROOT/log"\n' > "$work/fake/systemctl"
printf '#!/bin/sh\necho "pkill $*" >> "$SWITCH_ROOT/log"\n' > "$work/fake/pkill"
chmod +x "$r/usr/local/bin/osmund-sound" "$work/fake/"*
export PATH="$work/fake:$PATH"
t="$mobile/scripts/speaker-level/test.sh"
calls() { echo "{\"calls\":[$1]}" > "$r/run/osmund-modem/state.json"; }

calls '{"direction":"incoming","state":"active"}'
if "$t" > "$work/out" 2>&1; then fail "it went on during a call"; fi
if grep -q 'stop osmund-speakers\|level-test' "$r/log"; then fail "it did something during a call"; fi
calls ''
: > "$r/log"
"$t" > "$work/out" 2>&1 || fail "a plain test"
[ ! -e "$r/$conf" ] || fail "a plain test changed the music settings"
grep -q 'systemctl start osmund-speakers' "$r/log" || fail "the everyday sound did not come back"
touch "$r/break"; : > "$r/log"
if "$t" > "$work/out" 2>&1; then fail "a failed test looks like a good one"; fi
grep -q 'systemctl start osmund-speakers' "$r/log" || fail "no everyday sound after a failed test"
"$t" --stock --keep > "$work/out" 2>&1 || fail "--keep"
grep -q '^sound level-test --stock --keep$' "$r/log" || fail "the wishes got lost"
grep -q '"Power budget (dBFS)" = -18.0' "$r/$conf" || fail "the power budget"
"$t" --warm --keep > "$work/out" 2>&1 || fail "--warm"
grep -q '"Power budget (dBFS)" = -15.0' "$r/$conf" || fail "the power budget for --warm"
"$t" --keep > "$work/out" 2>&1 || fail "--keep after --warm"
grep -q '= -18.0' "$r/$conf" || fail "the warm budget stayed"
"$t" --back > "$work/out" 2>&1 || fail "--back"
[ ! -e "$r/$conf" ] || fail "the music settings stayed"
echo "# mine" > "$r/$conf"
"$t" --keep > "$work/out" 2>&1 || fail "--keep with own settings"
[ "$(cat "$r/$conf")" = "# mine" ] && grep -q NOTE "$work/out" || fail "somebody's own settings"
echo "OK: the speaker level script"
