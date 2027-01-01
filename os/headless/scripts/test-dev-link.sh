#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# `dev serve` and `dev join` for real, on this computer, with a stand-in for Tailscale that says who is calling.
#   test-dev-link.sh <osmund-headless binary>
# shellcheck disable=SC2015,SC2016 # both arms print; meant for the other side
set -uo pipefail
BIN="$(realpath "${1:?osmund-headless binary}")"
T="$(mktemp -d "$HOME/.osmund-dev-test.XXXXXX")"; H="$T/home"; bad=0; SRV=
trap '[ -n "$SRV" ] && kill "$SRV" 2>/dev/null; sleep 0.3; rm -rf "$T"' EXIT
mkdir -p "$H/code/shop" "$H/code/secret" "$H/.config/osmund" "$T/bin" "$T/run"; chmod 700 "$T/run"
echo KEY > "$H/code/secret/key"; echo '42 nPHONE' > "$T/who"
cat > "$T/bin/tailscale" <<X
#!/bin/sh
read -r user id < "$T/who"
case "\$1" in
  ip) echo 127.0.0.1 ;;
  status) echo '{"Self":{"UserID":42,"DNSName":"laptop.t.ts.net."},"Peer":{"k":{"ID":"nLAPTOP","UserID":42,"DNSName":"laptop.t.ts.net.","TailscaleIPs":["127.0.0.1"]}}}' ;;
  whois) echo "{\"Node\":{\"StableID\":\"\$id\"},\"UserProfile\":{\"ID\":\$user}}" ;;
esac
X
chmod +x "$T/bin/tailscale"
printf 'nPHONE\tpixel\tshop\t%s\nnTABLET\ttablet\tsecret\t%s\n' "$H/code/shop" "$H/code/secret" > "$H/.config/osmund/dev-share.tsv"
PORT=$((20000 + RANDOM % 20000))
run() { env HOME="$H" PATH="$T/bin:$PATH" XDG_RUNTIME_DIR="$T/run" OSMUND_DEV_PORT=$PORT TERM=xterm-256color MY_API_KEY=ENV-SECRET "$BIN" dev "$@"; }
run serve > "$T/log" 2>&1 & SRV=$!
for _ in $(seq 50); do grep -q "open to" "$T/log" && break; sleep 0.1; done
ok() { if [ "$2" = "$3" ]; then echo "ok   $1"; else echo "FAIL $1: wanted '$2', got '$3'"; bad=1; fi; }
has() { if grep -qa -- "$2" "$3"; then echo "ok   $1"; else echo "FAIL $1: no '$2' in: $(tail -c 400 "$3" | cat -v)"; bad=1; fi; }
hasnt() { if grep -qa -- "$2" "$3"; then echo "FAIL $1"; bad=1; else echo "ok   $1"; fi; }
# A terminal of 90 by 31 for the client, and what is typed in it: "wait", then words
client() { local out="$1"; shift; ( for w in "$@"; do case "$w" in wait) sleep 1 ;; *) printf '%b' "$w"; sleep 0.4 ;; esac; done ) |
  env HOME="$H" PATH="$T/bin:$PATH" XDG_RUNTIME_DIR="$T/run" OSMUND_DEV_PORT=$PORT SHELL=/bin/sh OSMUND_BIN="$BIN" timeout 25 script -qfec 'stty rows 31 columns 90; "$OSMUND_BIN" dev join laptop shop; echo CODE=$?' /dev/null > "$out" 2>&1; }

echo '42 nTABLET' > "$T/who"; ok "one project shared: joins it by itself" "0" "$(echo 'exit 0' | run join laptop >/dev/null 2>&1; echo $?)"
ok "the list alone, opening nothing" "secret" "$(run projects laptop 2>&1 </dev/null)"
echo '42 nPHONE' > "$T/who"
client "$T/1" wait wait 'echo in=$OSMUND_SANDBOX size=$(stty size | tr " " x)\r' 'cat ../secret/key; env | grep -c ENV-SECRET\r' 'echo made > file; N=still-here\r' wait '\x1d'
has "a shell in the sandbox" "in=dev" "$T/1"; has "as big as the phone's window" "size=31x90" "$T/1"
has "other projects are not there" "No such file" "$T/1"; hasnt "nor your keys" "^KEY" "$T/1"
ok "work lands in the project" "made" "$(cat "$H/code/shop/file" 2>/dev/null)"
has "leaving keeps it running" "goes on without you" "$T/1"
client "$T/2" wait 'echo again=$N\r' wait 'exit 3\r' wait
has "coming back shows the screen again" "in=dev" "$T/2"; has "and it is the same shell" "again=still-here" "$T/2"; has "its exit code comes along" "CODE=3" "$T/2"

run join laptop secret > "$T/o" 2>&1 </dev/null; has "a project shared with another device" "isn't shared with this device" "$T/o"
run join laptop ../secret > "$T/o" 2>&1 </dev/null; has "a path instead of a name" "isn't shared" "$T/o"
echo '7 nPHONE' > "$T/who"; run join laptop shop > "$T/o" 2>&1 </dev/null; has "someone else's account" "not one of this account's own" "$T/o"
echo '42 nOTHER' > "$T/who"; run join laptop shop > "$T/o" 2>&1 </dev/null; has "a device nobody named" "nothing is shared" "$T/o"
echo '42 nPHONE' > "$T/who"
head -c 3000 /dev/urandom | timeout 5 bash -c "cat > /dev/tcp/127.0.0.1/$PORT" 2>/dev/null; sleep 0.3
ok "nonsense doesn't bring it down" "yes" "$(kill -0 $SRV 2>/dev/null && echo yes)"
( client "$T/3" wait 'echo first\r' wait wait wait wait ) & sleep 2.5; client "$T/4" wait 'echo second\r' wait 'exit\r' wait; wait $!
has "a second screen takes over the same shell" "first" "$T/4"
has "and the first one is told, and stops" "opened on another screen" "$T/3"
[ $bad = 0 ] && echo "All held." || { echo "SOMETHING FAILED"; cat "$T/log"; }; exit $bad
