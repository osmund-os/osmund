#!/usr/bin/env bash
# Our own window manager and shell as packages next to Quickshell, in a throwaway Ubuntu 26.04 container:
#   podman run --rm -v "$PWD:/src:ro" -v DEBS:/debs:ro public.ecr.aws/docker/library/ubuntu:26.04 bash /src/os/linux/tests/container-own-desktop.sh
# Installing and removing them must change nothing for the desktop people have. Then the desktop's own pages have to
# load in osmund-shell on osmund-wm.
set -euo pipefail
[[ -e /run/.containerenv || -e /.dockerenv || "${CI:-}" == true ]] || { echo "containers only" >&2; exit 2; }
export DEBIAN_FRONTEND=noninteractive LC_ALL=C.UTF-8
apt-get update -qq
apt-get install -y -qq --no-install-recommends ca-certificates curl dbus python3 jq procps >/dev/null 2>&1
curl -fsSL https://osmund.uk/obuntu-archive-keyring.gpg -o /usr/share/keyrings/osmund-test.gpg
echo "deb [signed-by=/usr/share/keyrings/osmund-test.gpg] https://osmund.uk resolute main" > /etc/apt/sources.list.d/osmund-test.list
apt-get update -qq
apt-get install -y -qq --no-install-recommends quickshell qt6-svg-plugins fonts-dejavu-core >/dev/null 2>&1
state() { for f in qs quickshell hyprctl Hyprland; do printf '%s=%s ' "$f" "$(readlink -f "$(command -v "$f" || echo -)")"; done; quickshell --version 2>/dev/null; dpkg-query -W -f '${Version}\n' quickshell; }
before="$(state)"
apt-get install -y -qq --no-install-recommends /debs/osmund-wm_*.deb /debs/osmund-shell_*.deb >/dev/null 2>&1 || { apt-get install -y --no-install-recommends /debs/osmund-wm_*.deb /debs/osmund-shell_*.deb 2>&1 | tail -n 8; exit 1; }
[[ "$(state)" == "$before" ]] || { echo "Installing them changed the desktop people have:"; diff <(echo "$before") <(state); exit 1; }
echo "installed next to Quickshell: $(dpkg-query -W -f '${Package} ${Version}; ' osmund-wm osmund-shell)"
osmund-wm --version; osmund-shell --version
grep -qx Hidden=true /usr/share/wayland-sessions/osmund-own.desktop
[[ "$(readlink -f /usr/lib/osmund/own-session/qs)" == /usr/bin/osmund-shell ]]
[[ -x /usr/lib/osmund/own-session/hyprctl ]]

useradd -m tester; install -d -o tester -m 700 /run/test; cp -r /src/core /home/tester/core; chown -R tester /home/tester
cat > /tmp/in.sh <<'IN'
set -u
export XDG_RUNTIME_DIR=/run/test PATH="/usr/lib/osmund/own-session:$PATH" OSMUND_SHELL_DISPLAY=direct
mkdir -p ~/.config/hypr; : > ~/.config/hypr/hyprland.conf
osmund-wm --backend headless --width 1920 --height 1200 --scale 1.25 --config auto >/tmp/wm.log 2>&1 &
for _ in $(seq 100); do W="$(find /run/test -maxdepth 1 -name 'wayland-?' -printf '%f\n' -quit)"; [ -n "$W" ] && break; sleep 0.2; done
[ -n "${W:-}" ] || { echo "osmund-wm did not start:"; tail -n 5 /tmp/wm.log; exit 1; }
export WAYLAND_DISPLAY="$W" HYPRLAND_INSTANCE_SIGNATURE="$(ls /run/test/hypr | head -n 1)"
hyprctl monitors -j | jq -e 'length >= 1' >/dev/null || { echo "own-session hyprctl monitors failed"; exit 1; }
hyprctl workspaces -j | jq -e 'type == "array"' >/dev/null || { echo "own-session hyprctl workspaces failed"; exit 1; }
hyprctl clients -j | jq -e 'type == "array"' >/dev/null || { echo "own-session hyprctl clients failed"; exit 1; }
hyprctl activeworkspace -j | jq -e '.id >= 1' >/dev/null || { echo "own-session hyprctl activeworkspace failed"; exit 1; }

# Verify osmund-idle fires cleanly via osmund-wm's ext_idle_notifier_v1
cat > /tmp/test-idle.conf <<'IDLECFG'
listener {
    timeout = 1
    on-timeout = touch /tmp/osmund-idle.fired
}
IDLECFG
PYTHONPATH=/src/os/linux/overlay/usr/local/lib/obuntu python3 /src/os/linux/overlay/usr/local/bin/osmund-idle -c /tmp/test-idle.conf >/tmp/idle.log 2>&1 &
ipid=$!
for _ in $(seq 40); do [ -f /tmp/osmund-idle.fired ] && break; sleep 0.1; done
kill "$ipid" 2>/dev/null || true
[ -f /tmp/osmund-idle.fired ] || { echo "osmund-idle did not fire on osmund-wm:"; cat /tmp/idle.log; exit 1; }
echo "osmund-idle fired cleanly on osmund-wm"

qml="$HOME/core/ui/quickshell/shell.qml"
osmund-shell -p "$qml" >/tmp/shell.log 2>&1 & pid=$!
for _ in $(seq 120); do
  kill -0 $pid 2>/dev/null || { echo "osmund-shell ended:"; tail -n 15 /tmp/shell.log; exit 1; }
  a="$(timeout 10 qs ipc -p "$qml" call shell ready 2>/dev/null | tail -n 1 | tr -d '[:space:]')"
  [ "$a" = true ] && { echo "our desktop is ready on our own window manager: $(timeout 10 qs ipc -p "$qml" show 2>/dev/null | grep -c '^target') targets, $(ps -o rss= -p $pid | awk '{print int($1/1024)}') MB"; exit 0; }
  sleep 0.5
done
echo "never ready; last answer: '$a'"; tail -n 15 /tmp/shell.log; exit 1
IN
runuser -u tester -- env -u XDG_RUNTIME_DIR HOME=/home/tester dbus-run-session -- bash /tmp/in.sh
apt-get remove -y -qq osmund-wm osmund-shell >/dev/null 2>&1
[[ "$(state)" == "$before" ]] || { echo "Removing them changed the desktop people have"; exit 1; }
echo "removed again, nothing changed: own desktop ok"
