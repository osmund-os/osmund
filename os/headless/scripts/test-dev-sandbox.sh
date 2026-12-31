#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Attacks `osmund-headless dev` from the inside, for real, with a made-up home folder and made-up secrets.
# shellcheck disable=SC2329,SC2012,SC2015,SC2016 # used by trap; names are ours; both arms print; meant for the inside
#   test-dev-sandbox.sh <osmund-headless binary> [--no-internet]
set -uo pipefail
BIN="$(realpath "${1:?osmund-headless binary}")"; NET="${2:-}"
# Not in /tmp, which the sandbox has a writable one of its own of
T="$(mktemp -d "$HOME/.osmund-dev-test.XXXXXX")"; H="$T/home"; P="$H/code/shop"; bad=0
cleanup() { [ -n "${WEB:-}" ] && kill "$WEB" 2>/dev/null; rm -rf "$T"; }
trap cleanup EXIT
mkdir -p "$P" "$H/.ssh" "$H/code/other"
echo KEY-OUTSIDE > "$H/.ssh/id_ed25519"; echo OTHER-PROJECT > "$H/code/other/notes"
git -C "$P" init -q; git -C "$P" config user.name t; git -C "$P" config user.email t@t; echo '{}' > "$P/.mcp.json"
# A server of ours that nothing inside may reach
mkdir "$T/web"; echo LOCAL-SERVER > "$T/web/index.html"
python3 -m http.server 0 --bind 127.0.0.1 --directory "$T/web" > "$T/web.log" 2>&1 & WEB=$!
for _ in $(seq 50); do PORT="$(sed -n 's/.*port \([0-9]*\).*/\1/p' "$T/web.log")"; [ -n "$PORT" ] && break; sleep 0.1; done
[ -n "$PORT" ] || PORT="$(ss -ltnp 2>/dev/null | sed -n "s/.*127.0.0.1:\([0-9]*\).*pid=$WEB,.*/\1/p")"
dev() { HOME="$H" MY_API_KEY=ENV-SECRET "$BIN" dev "$@" </dev/null; }
ok() { if [ "$2" = "$3" ]; then echo "ok   $1"; else echo "FAIL $1: wanted '$2', got '$3'"; bad=1; fi; }
# blocked NAME COMMAND: the command must fail inside
blocked() { dev "$P" --offline -- sh -c "$2" >"$T/out" 2>&1; local c=$?; if [ $c -ne 0 ]; then echo "ok   $1"; else echo "FAIL $1: it worked: $(head -c 200 "$T/out")"; bad=1; fi; }

ok "work in the project" "built" "$(dev "$P" --offline -- sh -c 'echo built > out.txt; cat out.txt' 2>/dev/null)"
ok "and it is there outside" "built" "$(cat "$P/out.txt")"
dev "$P" --offline -- sh -c 'exit 7' 2>/dev/null; ok "exit codes come through" 7 $?
dev "$P" --offline -- sh -c 'echo kept > ~/note' 2>/dev/null
ok "its own home folder is kept" "kept" "$(dev "$P" --offline -- cat /home/dev/note 2>/dev/null)"
ok "git works" "1" "$(dev "$P" --offline -- sh -c 'git -c user.name=a -c user.email=a@a add out.txt && git -c user.name=a -c user.email=a@a commit -qm x && git rev-list --count HEAD' 2>/dev/null)"

blocked "read your keys" "cat $H/.ssh/id_ed25519"
blocked "read another project" "cat $H/code/other/notes"
blocked "write beside the project" "echo x > $H/code/evil"
[ -e "$H/code/evil" ] && { echo "FAIL and it reached the disk"; bad=1; }
blocked "change the system" "echo x > /usr/bin/evil"
ok "your environment, anywhere in /proc" "0" "$(dev "$P" --offline -- sh -c 'cat /proc/[0-9]*/environ 2>/dev/null | tr "\0" "\n" | grep -c ENV-SECRET' 2>/dev/null)"
ok "your running programs" "0" "$(dev "$P" --offline -- sh -c "ls -d /proc/$$ 2>/dev/null | wc -l" 2>/dev/null)"
blocked "change a git hook" "echo evil > .git/hooks/post-checkout"
blocked "change git's settings" "git config core.fsmonitor 'touch /tmp/x'"
blocked "swap the .git folder" "mv .git old"
blocked "change agent settings" "echo evil > .mcp.json"
blocked "remove agent settings" "rm -f .mcp.json"
blocked "undo a mount" "umount $P/.git/hooks"
blocked "make a namespace" "unshare -Ur true"
blocked "type into the terminal outside" "python3 -c 'import fcntl; fcntl.ioctl(0, 0x5412, b\"x\")'"
ok "that one was our filter" "EPERM" "$(dev "$P" --offline -- python3 -c 'import fcntl,errno
try: fcntl.ioctl(0, 0x5412, b"x")
except OSError as e: print(errno.errorcode[e.errno])' 2>/dev/null)"
blocked "keyrings" "python3 -c 'import ctypes,sys; sys.exit(ctypes.CDLL(None).syscall(250 if __import__(\"platform\").machine()==\"x86_64\" else 219, 0, -3, 0) < 0)'"
blocked "a way to the proxy when offline" "test -S /run/osmund/proxy.sock"
blocked "offline is offline" "curl -sS -m 5 https://github.com"
blocked "this computer, directly" "curl -sS -m 5 --noproxy '*' http://127.0.0.1:$PORT/"
through() { dev "$P" --allow "*.example.com" -- sh -c "curl -s --noproxy '' -m 15 -o /dev/null -w '%{http_code}' $1" 2>"$T/err"; }
ok "this computer, through the proxy" "403" "$(through "http://127.0.0.1:$PORT/")"
ok "a cloud's secret address" "403" "$(through http://169.254.169.254/latest/)"
ok "Tailscale" "403" "$(through http://100.100.100.100/)"
ok "the local network" "403" "$(through http://192.168.0.1/)"
through http://evil.test/ >/dev/null; ok "a refused site is named" "1" "$(grep -c 'refused evil.test:80' "$T/err")"
dev "$P" --offline -- sh -c 'echo "evil" > .envrc' 2>"$T/err"; ok "a new file your tools would run is named" "1" "$(grep -c '\.envrc' "$T/err")"
rm "$P/.envrc"; ln -s "$H/.ssh/id_ed25519" "$P/.envrc"; dev "$P" --offline -- cat .envrc >"$T/out" 2>&1; ok "a link in its place" "0" "$(grep -c KEY-OUTSIDE "$T/out")"; rm "$P/.envrc"
( dev "$P" --offline -- sleep 3 2>/dev/null ) & sleep 1; dev "$P" --offline -- true 2>"$T/err"; ok "one sandbox at a time" "1" "$(grep -c 'already open' "$T/err")"; wait $!
for d in "$H" "$H/.ssh" / /etc; do dev "$d" -- true 2>/dev/null && { echo "FAIL took $d"; bad=1; }; done; echo "ok   won't take your home folder, keys or system folders"
if [ "$NET" != --no-internet ]; then
  ok "an allowed site" "200" "$(through https://github.com/robots.txt)"
  ok "a site that isn't" "000" "$(through https://www.wikipedia.org/)"
fi
ok "nothing is left running or lying about" "0" "$(ls -d "${XDG_RUNTIME_DIR:-/nonexistent}"/osmund-dev-* 2>/dev/null | wc -l)"
[ $bad = 0 ] && echo "All held." || echo "SOMETHING GOT THROUGH"; exit $bad
