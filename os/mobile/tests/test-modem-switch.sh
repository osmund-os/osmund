#!/bin/bash
# Runs switch-over.sh and roll-back.sh on a pretend phone in a temporary folder: there and back, during a
# call, with texts waiting, and with a failure half way. Needs root or bwrap.
# SPDX-License-Identifier: MIT
set -euo pipefail
[ "$(id -u)" = 0 ] || exec bwrap --unshare-user --uid 0 --gid 0 --dev-bind / / "$0" "$@"
mobile="$(cd "$(dirname "$0")/.." && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "${work:?}"' EXIT
fail() { echo "FAILED: $*" >&2; exit 1; }

mkdir -p "$work/bins" "$work/fake"
for n in osmund-modemd osmund-telephony; do printf '#!/bin/sh\necho %s "$@"\n' "$n" > "$work/bins/$n"; done
cat > "$work/bins/osmund-sound" <<'S'
#!/bin/sh
f="$SWITCH_ROOT/checked"
case "$1" in
  status) if [ -e "$f" ]; then echo "protected, checked"; else echo "protected, not checked yet: quieter"; fi ;;
  verify) : > "$f" ;;
esac
S
chmod +x "$work/bins/"*
: > "$work/bins/osmund_limiter.so"
for n in sync debugfs ip pkill systemd-inhibit modprobe modinfo journalctl; do printf '#!/bin/sh\n' > "$work/fake/$n"; done
cat > "$work/fake/systemctl" <<'S'
#!/bin/sh
echo "$*" >> "$SWITCH_ROOT/log"
u="$SWITCH_ROOT/etc/systemd/system"
case "$1" in
  list-unit-files) printf 'omamobile-modem.service enabled -\nomamobile-sitd.service enabled -\nomamobile-aoc.service enabled -\nomamobile-gnss.service enabled -\n' ;;
  mask) [ ! -e "$SWITCH_ROOT/break-mask" ] || [ "$2" != omamobile-aoc.service ] || exit 1; ln -s /dev/null "$u/$2" ;;
  unmask) unlink "$u/$2" 2>/dev/null || true ;;
esac
S
chmod +x "$work/fake/"*
export PATH="$work/fake:$PATH" SWITCH_STEP=0
"$mobile/scripts/modem-switch/make-bundle.sh" "$work/bins" "$work/b.tar"
mkdir "$work/bundle"; tar -xf "$work/b.tar" -C "$work/bundle"
cd "$work/bundle"

phone() {
  SWITCH_ROOT="$(mktemp -d "$work/phone.XXXX")"; export SWITCH_ROOT
  local r="$SWITCH_ROOT"
  mkdir -p "$r"/{proc/device-tree,etc/omamobile,etc/modprobe.d,etc/systemd/system,run/omamobile-sit,run/osmund-modem,usr/local/bin} \
    "$r"/usr/lib/omamobile-vendor/modem/root/vendor "$r"/var/lib/{omamobile-vendor/modem,omamobile-sit} \
    "$r"/usr/share/wireplumber/wireplumber.conf.d
  printf 'google,raven\0' > "$r/proc/device-tree/compatible"
  echo sums > "$r/etc/omamobile/modem-nv.sha256"
  printf 'ro.x=1\nro.boot.cdt_hwid=7\n' > "$r/var/lib/omamobile-vendor/modem/props.conf"
  echo 55 > "$r/var/lib/omamobile-sit/call-volume"
  echo old > "$r/etc/modprobe.d/osmund-raven.conf"; chmod 640 "$r/etc/modprobe.d/osmund-raven.conf"
  echo old > "$r/usr/local/bin/osmund-telephony"
  echo old > "$r/usr/share/wireplumber/wireplumber.conf.d/53-omamobile-raven-aoc.conf"
  echo unit > "$r/etc/systemd/system/omamobile-sitd.service"
  calls '{"state": "terminated", "direction": "incoming"}' 0
}
calls() { echo "{\"modem\": {}, \"calls\": [$1], \"sms\": {\"unread\": $2}}" > "$SWITCH_ROOT/run/omamobile-sit/state.json"; }
# Everything but the log and what is meant to stay
picture() {
  (cd "$SWITCH_ROOT" && find . \( -type f -o -type l \) ! -name log ! -name break-mask ! -path './var/lib/osmund*' ! -path './etc/osmund/modem/*' \
    ! -path './usr/lib/osmund/*' -printf '%m %p %l\n' -type f -exec sha256sum {} + | sort)
}

phone
before="$(picture)"
./switch-over.sh --check > /dev/null
[ "$(picture)" = "$before" ] || fail "--check changed something"
grep -q reboot "$SWITCH_ROOT/log" && fail "--check restarted the phone"

calls '{"state": "active", "direction": "outgoing"}' 0
if ./switch-over.sh > "$work/out" 2>&1; then fail "it went on during a call"; fi
grep -q "call is in progress" "$work/out" && [ "$(picture)" != "" ] || fail "it did not say why"
[ ! -e "$SWITCH_ROOT/var/lib/osmund-switch" ] || fail "it changed something during a call"
calls '' 2
if ./switch-over.sh > "$work/out" 2>&1; then fail "it left texts behind"; fi
grep -q "texts wait" "$work/out" || fail "it did not mention the texts"
if ./switch-over.sh --after > /dev/null 2>&1; then fail "--after before the switch"; fi

calls '{"state": "terminated", "direction": "incoming"}' 0
before="$(picture)"
./switch-over.sh > "$work/out" 2>&1 || { cat "$work/out"; fail "the switch"; }
r="$SWITCH_ROOT"
[ "$(tail -n1 "$r/log")" = reboot ] || fail "no restart at the end"
grep -q '^apn = uk.lebara.mobi$' "$r/etc/osmund/modem.conf" || fail "the access point"
[ "$(cat "$r/etc/osmund/modem/board.props")" = ro.boot.cdt_hwid=7 ] || fail "the board's number"
[ "$(cat "$r/var/lib/osmund-modem/call-volume")" = 55 ] || fail "the call volume"
grep -q 'stop\|gnss' <(grep -v list-unit "$r/log") && fail "it stopped a service or touched another"
[ -L "$r/etc/systemd/system/omamobile-sitd.service" ] || fail "the old service can still start"
[ ! -e "$r/usr/share/wireplumber/wireplumber.conf.d/53-omamobile-raven-aoc.conf" ] || fail "the old sound rules stay"
if ./switch-over.sh > /dev/null 2>&1; then fail "it switched twice"; fi

echo '{"calls":[],"modem":{"stage":"running"},"sms":{"unread":0}}' > "$r/run/osmund-modem/state.json"
./switch-over.sh --after > "$work/out" 2>&1 || { cat "$work/out"; fail "--after"; }
grep -q "protected, checked" "$work/out" && grep -q "restart osmund-speakers" "$r/log" || fail "the speakers' check"
unlink "$r/checked"

echo '{"calls":[{"direction":"incoming","state":"ringing-in"}],"modem":{},"sms":{"unread":0}}' > "$r/run/osmund-modem/state.json"
if ./roll-back.sh > /dev/null 2>&1; then fail "it went back during a call"; fi
echo '{"calls":[],"modem":{},"sms":{"unread":0}}' > "$r/run/osmund-modem/state.json"
./roll-back.sh --check > /dev/null
./roll-back.sh > "$work/out" 2>&1 || { cat "$work/out"; fail "the way back"; }
unlink "$r/run/osmund-modem/state.json"
diff <(echo "$before") <(picture) || fail "the phone is not as it was"
[ "$(tail -n1 "$r/log")" = reboot ] || fail "no restart after going back"

phone
touch "$SWITCH_ROOT/break-mask"
before="$(picture)"
if ./switch-over.sh > "$work/out" 2>&1; then fail "a failure was overlooked"; fi
diff <(echo "$before") <(picture) || { cat "$work/out"; fail "a failed switch was not undone"; }
grep -q reboot "$SWITCH_ROOT/log" && fail "it restarted after a failure"
unlink "$SWITCH_ROOT/break-mask"
./switch-over.sh > "$work/out" 2>&1 || { cat "$work/out"; fail "a second try"; }

echo x >> files/etc/osmund/modem.conf
phone
if ./switch-over.sh > /dev/null 2>&1; then fail "damaged files were installed"; fi
echo "OK: the switch-over and the way back"
