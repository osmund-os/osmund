#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Runs the real lock screen (core/ui/quickshell/overlays/PhoneLock.qml) in osmund-shell against a real Ubuntu user and PIN.
#   test-lock-screen.sh <osmund-shell binary>
set -euo pipefail
if [[ "${1:-}" != "--inside" ]]; then
  bin="$(realpath "${1:?osmund-shell binary}")"
  here="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
  engine="$(command -v podman || command -v docker)"
  exec "$engine" run --rm --platform "linux/$(dpkg --print-architecture)" -v "$here:/m:ro" -v "$bin:/usr/bin/osmund-shell:ro" \
    "${OSMUND_TEST_IMAGE:-public.ecr.aws/docker/library/ubuntu:26.04}" bash /m/os/mobile/tests/test-lock-screen.sh --inside
fi
export DEBIAN_FRONTEND=noninteractive
apt-get update -qq && apt-get install -y -qq --no-install-recommends libwayland-client0 libxkbcommon0 libfreetype6 libfontconfig1 libpng16-16t64 fonts-dejavu-core >/dev/null 2>&1
useradd -m sam; echo 'sam:482615' | chpasswd
cat > /usr/local/bin/osmund-fingerprint <<'X'
#!/bin/sh
# Waits for a finger like the real one: "no" and "match" are one touch, "bad" is a wrong finger held on
[ "$1" = finger ] || exit 2
[ "$2" = list ] && exec echo '{"reader": true, "enrolled": 1, "x": 720, "y": 2361, "r": 120, "w": 1440, "h": 3120}'
echo "$$" > /tmp/waiting; trap 'rm -f /tmp/waiting' EXIT; trap 'exit 1' TERM
while [ ! -s /tmp/finger ]; do sleep 0.1; done
f=$(cat /tmp/finger); [ "$f" = bad ] || rm -f /tmp/finger
echo "touch-again 2"
if [ "$f" = match ]; then echo verify-match; else echo verify-no-match; exit 1; fi
X
chmod +x /usr/local/bin/osmund-fingerprint
# The setup helper: writes down what it was asked and says yes
printf '#!/bin/sh\n{ printf "%%s " "$1"; cat; } > /tmp/setup-got\necho "{\\"ok\\": true}"\n' > /usr/local/bin/setup-helper
printf '#!/bin/sh\nshift\nexec "$@"\n' > /usr/local/bin/sudo          # "sudo -n helper": the test user may already run it
chmod +x /usr/local/bin/setup-helper /usr/local/bin/sudo; touch /tmp/setup-got; chown sam /tmp/setup-got
cp -r /m/core/ui/quickshell /tmp/shell; cp /m/os/mobile/tests/LockScreenTest.qml /tmp/shell/; chmod -R a+rX /tmp/shell
mkdir -p /run/user/1000; chown sam /run/user/1000
setpriv --reuid=sam --regid=sam --init-groups env HOME=/home/sam USER=sam XDG_RUNTIME_DIR=/run/user/1000 OSMUND_FORM=phone OSMUND_SETUP_HELPER=/usr/local/bin/setup-helper \
  osmund-shell --headless --width 480 --height 1040 --enable-processes -p /tmp/shell/LockScreenTest.qml >/tmp/log 2>&1 &
for _ in $(seq 120); do sleep 1; grep -qx end /tmp/result 2>/dev/null && break; done
cat /tmp/result 2>/dev/null || { tail -20 /tmp/log; exit 1; }
tail -5 /tmp/log
grep -qx end /tmp/result && ! grep -q FAIL /tmp/result
