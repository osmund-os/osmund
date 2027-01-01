#!/bin/bash
# Run in a throwaway Ubuntu 26.04 container with python3 and jq, never on a real machine:
#   podman run --rm --network none -v OLD_DEBS:/old:ro -v NEW_DEBS:/new:ro -v THIS_FILE:/t.sh:ro IMAGE bash /t.sh
# Upgrade old -> new one package at a time and stop after every step.
# Login must find every file it needs at each stop.
set -u; export DEBIAN_FRONTEND=noninteractive
F="--force-depends --force-confold --force-breaks --auto-deconfigure"
dpkg $F -i /old/osmund-*.deb /old/obuntu-*.deb >/tmp/i.log 2>&1; echo "old installed: $(dpkg-query -W -f='${Version}' osmund-desktop)"
crit() {  # files that sign-in needs, by both the old and the new code
  local bad=0 p f
  for f in /usr/local/bin/obuntu-session /usr/local/bin/obuntu-greeter /usr/share/wayland-sessions/obuntu.desktop /usr/share/wayland-sessions/osmund.desktop /etc/pam.d/obuntu-lock; do [ -r $f ] || { echo "  MISSING $f"; bad=1; }; done
  for f in /usr/local/bin/obuntu-session /usr/local/bin/obuntu-greeter /usr/local/bin/obuntu-shell-launcher /usr/local/lib/obuntu/sh/session-env.sh /usr/local/lib/obuntu/sh/init-user.sh /usr/local/lib/obuntu/sh/setup-greeter.sh /usr/share/obuntu/hypr/*.conf /usr/share/obuntu/greeter/*; do
    [ -r "$f" ] || { echo "  MISSING $f"; bad=1; continue; }
    for p in $(grep -v '^ *#' "$f" | grep -oE '(/usr/share|/usr/local/lib)/(obuntu|osmund)/[A-Za-z0-9_./-]+' | sed 's/[./-]*$//' | sort -u); do
      [ -e "$p" ] || grep -qx "$p" /tmp/known || { echo "  $f names $p: MISSING"; bad=1; }
    done
  done
  return $bad
}
: > /tmp/known; crit 2>&1 | sed -n 's/.* names \(.*\): MISSING/\1/p' | sort -u > /tmp/k; mv /tmp/k /tmp/known; echo "already absent before: $(tr '\n' ' ' </tmp/known)"
login() {  # run the real session script with a stand-in compositor
  mkdir -p /tmp/b /tmp/h; printf '#!/bin/sh\necho COMPOSITOR\n' >/tmp/b/Hyprland; chmod +x /tmp/b/Hyprland
  HOME=/tmp/h XDG_RUNTIME_DIR=/tmp PATH=/tmp/b:/usr/local/bin:/usr/bin:/bin timeout 60 bash /usr/local/bin/obuntu-session 2>/tmp/l | grep -q COMPOSITOR
}
login && echo "login before: ok" || echo "login before: FAIL $(tail -2 /tmp/l)"
n=0; fail=0
[ -e /.dockerenv ] || [ -e /run/.containerenv ] || { echo "containers only" >&2; exit 2; }
# dpkg itself must refuse to unpack the others before the new core is there
dpkg --auto-deconfigure --force-breaks --unpack /new/osmund-desktop_*.deb 2>&1 | grep -q 'pre-dependency problem' && echo "desktop before core: refused" || { echo "desktop before core: NOT refused"; fail=1; }
for d in osmund-core osmund-security osmund-ai osmund-phone osmund-desktop osmund-workstation; do
  dpkg $F --unpack /new/${d}_*.deb >/tmp/u.log 2>&1 || { echo "unpack $d failed"; tail -3 /tmp/u.log; fail=1; }
  n=$((n+1)); crit || { echo "STOP after unpacking $d: login files missing"; fail=1; }; login || { echo "STOP after unpacking $d: login FAILED"; tail -3 /tmp/l; fail=1; }
  [ $d = osmund-core ] && { dpkg $F --configure osmund-core >/tmp/cc.log 2>&1; n=$((n+1)); crit && login || { echo "STOP after setting up core: FAIL"; fail=1; }; }
done
dpkg $F --configure -a >/tmp/c.log 2>&1; crit || fail=1; login || fail=1
mkdir -p /usr/share/obuntu/cursor; dpkg $F -i /new/osmund-core_*.deb >/dev/null 2>&1; [ -e /usr/share/osmund/cursor ] && echo "install-time folder linked" || { echo "cursor link missing"; fail=1; }
echo "dangling: $(find /usr/share/osmund /etc/osmund /usr/local/lib/osmund -maxdepth 1 -xtype l | tr '\n' ' ')"
dpkg -V osmund-core osmund-desktop 2>/dev/null | head -3
echo "$n stops, $([ $fail = 0 ] && echo PASS || echo FAIL) -> $(dpkg-query -W -f='${Version}' osmund-desktop)"
# a new person signs in twice: nothing may be added to their files twice
useradd -m new 2>/dev/null; cp /etc/skel/.bashrc /home/new/ 2>/dev/null; chown -R new /home/new
for i in 1 2; do su new -s /bin/bash -c 'export XDG_RUNTIME_DIR=/tmp/rn; mkdir -p $XDG_RUNTIME_DIR; timeout 100 bash /usr/local/lib/obuntu/sh/init-user.sh --force; timeout 60 obuntu-migrate' >/tmp/n$i 2>&1; done
echo "new user: bashrc lines $(grep -c 'shell/bashrc.sh ] &&' /home/new/.bashrc), hyprland.conf sources twice: $(grep -hE '^source' /home/new/.config/hypr/hyprland.conf | sed 's#/obuntu/#/osmund/#' | sort | uniq -d | tr '\n' ' ')"
