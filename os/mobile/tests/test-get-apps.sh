#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Get apps, for real, in a throwaway Ubuntu container: sizes, progress, stopping, no internet, no room, no
# version for phones, one at a time, and removing. Nothing is installed on this computer.
#   test-get-apps.sh [stand-ins | real]    both when not said. "real" downloads two small packages
set -euo pipefail
if [[ "${1:-}" != --inside ]]; then
  here="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
  engine="$(command -v podman || command -v docker)"
  exec "$engine" run --rm --platform "linux/$(dpkg --print-architecture)" -v "$here:/m:ro" \
    "${OSMUND_TEST_IMAGE:-public.ecr.aws/docker/library/ubuntu:26.04}" bash /m/tests/test-get-apps.sh --inside "${1:-both}"
fi
part=$2
export DEBIAN_FRONTEND=noninteractive
if ! { command -v socat && command -v curl; } >/dev/null 2>&1; then apt-get update -qq && apt-get install -y -qq --no-install-recommends socat curl ca-certificates procps >/dev/null 2>&1; fi
mkdir -p /usr/share/osmund/mobile /etc/osmund/mobile /usr/lib/osmund /usr/share/applications
cp /m/rootfs-overlay/usr/share/osmund/mobile/{get-apps,system-packages} /usr/share/osmund/mobile/
cp /m/rootfs-overlay/usr/lib/osmund/{apps,apps-root} /usr/lib/osmund/
sed -i 's|^export PATH=|export PATH=/usr/local/sbin:/usr/local/bin:|' /usr/lib/osmund/apps-root      # so that stand-ins are found
echo 'nothing|apt|no-such-package-at-all|Nothing||' >> /usr/share/osmund/mobile/get-apps
useradd -m sam
apps=/usr/lib/osmund/apps
fail() { echo "FAIL: $*" >&2; tail -n 20 /tmp/root.log >&2; exit 1; }
as() { runuser -u sam -- "$@"; }
socat -t 900 UNIX-LISTEN:/run/osmund-apps.sock,fork,mode=666 EXEC:/usr/lib/osmund/apps-root 2>/tmp/root.log &
for _ in {1..50}; do [[ -S /run/osmund-apps.sock ]] && break; sleep 0.1; done
last() { tail -n1 <<< "$1"; }
get() { as "$apps" get "$1" < /dev/null; }
stop_after() { ( sleep "$1"; as "$apps" stop ) & }
wants() { [[ "$(last "$2")" == *"$3"* ]] || fail "$1: $2"; }

for bad in '../x' '-rf' 'a b' '' '$(id)'; do as "$apps" get "$bad" > /tmp/o 2>&1 && fail "took '$bad'"; grep -q '"ok":false' /tmp/o || fail "'$bad': $(cat /tmp/o)"; done
wants "one nobody knows" "$(as "$apps" get bash < /dev/null)" '"wrong":"phones"'
for bad in 'get bash' 'get ../../etc/passwd' 'get hx; id' 'drop socat' 'look .*' 'shell x' 'get'; do
  r=$(echo "$bad" | socat -t 20 - UNIX-CONNECT:/run/osmund-apps.sock); [[ $r == *'false'* && $r != *uid=* ]] || fail "the root side took '$bad': $r"
done
echo "OK: only names from the list"

# Web apps, and ones that came with the phone
wants "a web app" "$(as "$apps" get notion < /dev/null)" '"ok":true'
desk=/home/sam/.local/share/applications
grep -qx 'Exec=/usr/lib/osmund/phone-webapp notion https://www.notion.so' "$desk/notion.desktop" || fail "$(cat "$desk/notion.desktop")"
as mkdir -p /home/sam/.local/share/osmund/webapps/notion /home/sam/.local/share/osmund/webapps/x
wants "what it is" "$(as "$apps" can-remove notion)" '"how":"web"'
wants "a web app goes" "$(as "$apps" remove notion)" '"ok":true'
[[ ! -e $desk/notion.desktop && ! -e /home/sam/.local/share/osmund/webapps/notion && -e /home/sam/.local/share/osmund/webapps/x ]] || fail "the web app left something, or took too much"
cp /m/rootfs-overlay/usr/share/applications/t3-code.desktop /usr/share/applications/
wants "T3 Code goes" "$(as "$apps" remove t3-code)" '"ok":true'
grep -q '"id":"t3-code","how":"own","in":false' <<< "$(as "$apps" list)" || fail "T3 Code still counts as there"
wants "and comes back" "$(as "$apps" get t3-code < /dev/null)" '"ok":true'
grep -q '"id":"t3-code","how":"own","in":true' <<< "$(as "$apps" list)" || fail "T3 Code did not come back"
rm /usr/share/applications/t3-code.desktop
echo "OK: web apps, and our own"

if [[ $part != real ]]; then
  # A pretend npm, and tools that are slow or fail
  printf '#!/bin/sh\nexit 0\n' > /usr/local/bin/npm; chmod +x /usr/local/bin/npm
  tool() { printf '#!/bin/bash\n%s\n' "$1" > /usr/lib/osmund/ai-clis; chmod +x /usr/lib/osmund/ai-clis; }
  tool 'echo "npm ERR! code ENOTFOUND registry"; exit 1'; wants "a tool, no internet" "$(get codex)" '"wrong":"internet"'
  tool 'echo "npm ERR! ENOSPC: no space left"; exit 1'; wants "a tool, no room" "$(get codex)" '"wrong":"space"'
  tool 'echo "npm ERR! EBADPLATFORM"; exit 1'; wants "a tool, not for phones" "$(get codex)" '"wrong":"phones"'
  tool 'echo gone > /tmp/tool-ran; sleep 300; echo late > /tmp/tool-late'
  from=$SECONDS; stop_after 2; r=$(get codex); wants "a tool, stopped" "$r" '"wrong":"stopped"'
  (( SECONDS - from < 15 )) || fail "stopping took $((SECONDS - from)) s"
  pgrep -f 'sleep 300' >/dev/null && fail "the stopped tool still runs"
  tool 'mkdir -p ~/.local/bin; printf "#!/bin/sh\n" > ~/.local/bin/codex; chmod +x ~/.local/bin/codex'
  wants "a tool" "$(get codex)" '"ok":true'
  grep -q 'Exec=foot .* bash -ic codex' "$desk/codex.desktop" || fail "no way to open it"
  wants "a tool goes" "$(as "$apps" drop codex)" '"ok":true'
  [[ ! -e $desk/codex.desktop ]] || fail "its icon stayed"
  rm /usr/local/bin/npm
  echo "OK: AI tools: no internet, no room, not for phones, stopped, and right"

  # Pretend apt: slow, then each thing that goes wrong
  touch /var/lib/apt/lists/x_Packages
  pretend() { cat > /usr/local/sbin/apt-get <<< "#!/bin/bash
case \" \$* \" in *' -s '*) echo 'Inst hx (1)';; *--print-uris*) echo \"'http://x/y' y 5000000 z\";; *--download-only*) $1;; *) $2;; esac"; chmod +x /usr/local/sbin/apt-get; }
  hash -r
  pretend 'for p in 10 50 90; do echo "dlstatus:1:$p.0:x"; sleep 0.2; done' 'echo "pmstatus:hx:50.0:x" >&3; touch /tmp/placed'
  r=$(get helix); wants "slow, then there" "$r" '"ok":true'
  for w in '"at":"download","stop":true,"part":0.500' '"at":"install","stop":false,"part":0.500'; do grep -qF "$w" <<< "$r" || fail "no $w in $r"; done
  [[ -e /tmp/placed ]] || fail "never put in place"; rm /tmp/placed
  pretend 'echo "dlstatus:1:5.0:x"; exec sleep 301' 'touch /tmp/placed'
  get helix > /tmp/first & first=$!
  sleep 2; wants "one at a time" "$(get remmina)" '"wrong":"busy"'
  as "$apps" stop; wait "$first"; wants "the first was stopped" "$(cat /tmp/first)" '"wrong":"stopped"'
  stop_after 3; r=$(get helix); wants "stopped" "$r" '"wrong":"stopped"'
  as timeout -s KILL 2 "$apps" get helix < /dev/null > /dev/null 2>&1 || true      # whoever asked is gone
  for _ in {1..100}; do flock -n /run/osmund-apps.lock true && break; sleep 0.3; done
  pgrep -f 'sleep 301' >/dev/null && fail "a stopped download still runs"
  [[ ! -e /tmp/placed ]] || fail "stopped, and installed all the same"
  for w in "Temporary failure resolving 'ports.ubuntu.com'|internet" 'E: Failed to fetch http://x|internet' 'No space left on device|space' "You don't have enough free space in /var|space" 'E: Unable to locate package hx|phones' 'Something odd|other'; do
    pretend "echo \"${w%|*}\" >&2; exit 100" 'touch /tmp/placed'
    wants "${w%|*}" "$(get helix)" "\"wrong\":\"${w#*|}\""
  done
  [[ ! -e /tmp/placed ]] || fail "a failed download was installed"
  pretend 'true' 'echo "dpkg: error" >&2; exit 100'; wants "broken at the end" "$(get helix)" 'could not be put in place'
  printf '#!/bin/sh\nprintf "Avail\\n1000000\\n"\n' > /usr/local/bin/df; chmod +x /usr/local/bin/df
  pretend true true; wants "a full phone" "$(get helix)" '"wrong":"space"'
  rm /usr/local/bin/df /usr/local/sbin/apt-get /var/lib/apt/lists/x_Packages; hash -r

  # Pretend Flathub
  printf '#!/bin/sh\necho "{\\"download_size\\": 170000000, \\"installed_size\\": 444000000, \\"arches\\": [\\"x86_64\\", \\"aarch64\\"], \\"metadata\\": {\\"runtime\\": \\"org.x.P/x86_64/1\\"}}"\n' > /usr/local/bin/curl
  cat > /usr/local/bin/flatpak <<'F'
#!/bin/bash
case $1 in info) exit 1;; install) for p in 1 2; do printf 'Installing %s/2… 50%%  1.2 MB/s\r' $p; sleep 0.1; done; echo;; uninstall) echo "$@" >> /tmp/flat;; esac
F
  chmod +x /usr/local/bin/{curl,flatpak}
  wants "Flathub's size" "$(as "$apps" look zen)" '"get":170000000,"use":444000000'
  r=$(get zen); wants "from Flathub" "$r" '"ok":true'
  for w in 0.250 0.750; do grep -qF "\"part\":$w" <<< "$r" || fail "no $w in $r"; done
  grep -q 'Exec=flatpak run .*app.zen_browser.zen$' "$desk/zen.desktop" || fail "no icon for Zen"
  wants "Zen may go" "$(as "$apps" can-remove zen)" '"can":true'
  wants "Zen goes" "$(as "$apps" remove zen)" '"ok":true'
  grep -q 'app.zen_browser.zen' /tmp/flat || fail "Zen was not removed"; [[ ! -e $desk/zen.desktop ]] || fail "Zen's icon stayed"
  printf '#!/bin/sh\necho "{\\"arches\\": [\\"s390x\\"]}"\n' > /usr/local/bin/curl
  wants "not made for phones" "$(as "$apps" look zen)" '"wrong":"phones"'
  printf '#!/bin/sh\necho "curl: (6) Could not resolve host: flathub.org" >&2; exit 6\n' > /usr/local/bin/curl
  wants "no internet" "$(as "$apps" look zen)" '"wrong":"internet"'
  rm /usr/local/bin/{curl,flatpak}; hash -r
  echo "OK: apps: slow, stopped, one at a time, no internet, no room, not for phones, broken"
fi

if [[ $part != stand-ins ]]; then
  r=$(as "$apps" look helix); wants "a real size" "$r" '"ok":true'; [[ $r =~ \"get\":([0-9]+),\"use\":([0-9]+) ]] && (( BASH_REMATCH[1] > 1000000 && BASH_REMATCH[2] > BASH_REMATCH[1] )) || fail "$r"
  r=$(get helix); wants "a real app" "$r" '"ok":true'; command -v hx >/dev/null || fail "hx isn't there"
  grep -q '"at":"download"' <<< "$r" && grep -q '"at":"install"' <<< "$r" || fail "no progress: $r"
  grep -q '"id":"helix","how":"apt","in":true' <<< "$(as "$apps" list)" || fail "the list doesn't know"
  wants "on home it may go" "$(as "$apps" can-remove Helix)" '"can":true'
  wants "a real app goes" "$(as "$apps" drop helix)" '"ok":true'; command -v hx >/dev/null && fail "hx is still there"
  [[ ! -e $desk/Helix.desktop ]] || fail "its icon stayed"
  wants "nobody has it" "$(get nothing)" '"wrong":"phones"'
  echo "OK: a real app came and went, with its size and progress"
fi
echo "get apps: ok"
