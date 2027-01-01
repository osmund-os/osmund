#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Runs the first-time setup helper for real, as root in a throwaway Ubuntu
# container, then checks the PIN the way the lock screen does.
set -euo pipefail
if [[ "${1:-}" != "--inside" ]]; then
  here="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
  engine="$(command -v podman || command -v docker)"
  exec "$engine" run --rm --platform "linux/$(dpkg --print-architecture)" -v "$here:/m:ro" \
    "${OSMUND_TEST_IMAGE:-public.ecr.aws/docker/library/ubuntu:26.04}" bash /m/tests/test-mobile-setup.sh --inside
fi

export DEBIAN_FRONTEND=noninteractive
apt-get update -qq && apt-get install -y -qq --no-install-recommends python3 sudo tzdata >/dev/null 2>&1
setup=/m/rootfs-overlay/usr/lib/osmund/mobile-setup
mkdir -p /etc/osmund/mobile; touch /etc/sudoers.d/osmund-setup
printf '#!/bin/sh\necho "$@" >> /tmp/systemctl\n' > /usr/local/bin/systemctl; chmod +x /usr/local/bin/systemctl
fail() { echo "FAIL: $*" >&2; exit 1; }
refused() { if echo "$2" | "$setup" "$1" > /tmp/out; then fail "accepted $1 $2"; fi; grep -q '"ok": false' /tmp/out; }
unlock() { printf '%s\0' "$1" | setpriv --reuid=sam --regid=sam --init-groups /usr/sbin/unix_chkpwd sam nonull; }

refused finish '{}'
for pin in 123 12a4 1111 1234 9876 12345678901234567; do refused create "{\"name\":\"Sam\",\"pin\":\"$pin\"}"; done
refused create '{"name":"a:b","pin":"4826"}'
refused create '{"name":"Sam","pin":"4826","timezone":"../../etc/passwd"}'
refused create '[]'
getent passwd sam && fail "a refused request made a user"

echo '{"name":"Sám O Neill","pin":"482615","theme":"light"}' | "$setup" create > /tmp/out
grep -q '"user": "sam"' /tmp/out || fail "$(cat /tmp/out)"
grep -q '"fingerprint": false' /tmp/out || fail "claims a reader that isn't there"
grep -q 482615 /tmp/out && fail "PIN printed"
unlock 482615 || fail "right PIN refused"
unlock 482616 && fail "wrong PIN accepted"
unlock "" && fail "empty PIN accepted"
# Going back and choosing again changes the same user
echo '{"name":"Sam","pin":"90210","theme":"dark"}' | "$setup" create >/dev/null
unlock 90210 || fail "new PIN refused"
unlock 482615 && fail "old PIN still works"
[[ -e /var/lib/osmund/setup-done ]] && fail "done too early"

# What the later pages chose ends up with the owner, and nothing odd does
printf '#!/bin/sh\necho "$@" >> /tmp/privacy\n' > /tmp/privacy-switches; chmod +x /tmp/privacy-switches
mkdir -p /usr/lib/osmund; ln -sf /tmp/privacy-switches /usr/lib/osmund/privacy-switches
echo '{}' | "$setup" sim | grep -q '"state": "unknown"' || fail "sim without a modem"
mkdir -p /run/osmund-modem; echo '{"modem":{"sim":{"state":"ready"},"operator":"Lebara"}}' > /run/osmund-modem/state.json
echo '{}' | "$setup" sim | grep -q '"operator": "Lebara"' || fail "sim with one"
echo '{"theme":"light","style":"ios","ai":true,"apps":["signal","../x","$(id)",7,"brave"],"privacy":{"location":true,"camera":"maybe"},"screen":{"enabled":true,"output":"DSI-1","marked_on":{"width":480,"height":1040},"dead_zones":[{"x":0,"y":520,"width":480,"height":520},"x",{"x":-4}]}}' | "$setup" finish >/dev/null
kept=/home/sam/.config/osmund
[[ "$(cat $kept/setup-next.json)" == '{"apps": ["signal", "brave"], "ai": true}' ]] || fail "$(cat $kept/setup-next.json)"
grep -q '"ios"' $kept/mobile-layout.json && grep -qx light $kept/look && grep -qx light /etc/osmund/mobile/theme || fail "look"
grep -q '"y": 520.*"marked_on": {"width": 480, "height": 1040}' $kept/display-safe-areas.json || fail "broken part"
[[ "$(cat /tmp/privacy)" == "set location on" ]] || fail "privacy: $(cat /tmp/privacy)"
[[ -z "$(find /home/sam/.config ! -user sam)" ]] || fail "not the owner's"
[[ -e /var/lib/osmund/setup-done && ! -e /etc/sudoers.d/osmund-setup ]] || fail "setup rights left behind"
grep -qx 'User=sam' /etc/systemd/system/osmund-phone.service.d/user.conf
grep -q 'restart osmund-phone.service' /tmp/systemctl
grep -q 'stop osmund-wm-mobile.service' /tmp/systemctl
grep -q 'enable osmund-phone.service' /tmp/systemctl
refused create '{"name":"Eve","pin":"4826"}'
# Finish after setup is done still leaves setup; it does not reopen it
"$setup" finish >/dev/null || fail "finish after setup should still hand over"
refused wifi-list ''
refused sim ''
echo "mobile setup: ok"
