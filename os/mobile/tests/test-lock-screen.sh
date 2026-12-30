#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Runs the real lock screen in osmund-shell against a real Ubuntu user and PIN.
#   test-lock-screen.sh <osmund-shell binary>
set -euo pipefail
if [[ "${1:-}" != "--inside" ]]; then
  bin="$(realpath "${1:?osmund-shell binary}")"
  here="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
  engine="$(command -v podman || command -v docker)"
  exec "$engine" run --rm --platform "linux/$(dpkg --print-architecture)" -v "$here:/m:ro" -v "$bin:/usr/bin/osmund-shell:ro" \
    "${OSMUND_TEST_IMAGE:-public.ecr.aws/docker/library/ubuntu:26.04}" bash /m/tests/test-lock-screen.sh --inside
fi
export DEBIAN_FRONTEND=noninteractive
apt-get update -qq && apt-get install -y -qq --no-install-recommends libwayland-client0 libxkbcommon0 libfreetype6 libfontconfig1 libpng16-16t64 fonts-dejavu-core >/dev/null 2>&1
useradd -m sam; echo 'sam:482615' | chpasswd
cat > /usr/local/bin/fprintd-list <<'X'
#!/bin/sh
echo "found 1 devices"; echo " - #0: right-index-finger"
X
cat > /usr/local/bin/fprintd-verify <<'X'
#!/bin/sh
# Waits for a finger like a real reader: "no" and "match" are one touch, "bad" is a wrong finger held on
while [ ! -s /tmp/finger ]; do sleep 0.1; done
f=$(cat /tmp/finger); [ "$f" = bad ] || rm -f /tmp/finger
if [ "$f" = match ]; then echo "Verify result: verify-match (done)"; else echo "Verify result: verify-no-match (done)"; exit 1; fi
X
chmod +x /usr/local/bin/fprintd-*
mkdir -p /run/user/1000; chown sam /run/user/1000
setpriv --reuid=sam --regid=sam --init-groups env HOME=/home/sam USER=sam XDG_RUNTIME_DIR=/run/user/1000 \
  osmund-shell --headless --width 480 --height 1040 --enable-processes -p /m/tests/LockScreenTest.qml >/tmp/log 2>&1 &
for _ in $(seq 100); do sleep 1; grep -qx end /tmp/result 2>/dev/null && break; done
cat /tmp/result 2>/dev/null || { tail -20 /tmp/log; exit 1; }
tail -5 /tmp/log
grep -qx end /tmp/result && ! grep -q FAIL /tmp/result
