#!/usr/bin/env bash
# Starts the real desktop shell in real Quickshell and fails when it doesn't load. Run as root in a throwaway
# Ubuntu 26.04 container with the repository mounted read-only:
#   podman run --rm -v "$PWD:/src:ro" public.ecr.aws/docker/library/ubuntu:26.04 bash /src/os/linux/tests/container-desktop-loads.sh
# One bad file anywhere the shell names takes the whole desktop down, and only Quickshell itself finds that.
# qml-smoke.sh checks the panels with stand-in windows and skips itself without Quickshell. This one runs the
# shell unchanged on a headless compositor, and a missing Quickshell counts as a failure.
set -euo pipefail
[[ -e /run/.containerenv || -e /.dockerenv || "${CI:-}" == true ]] || { echo "containers only" >&2; exit 2; }
export DEBIAN_FRONTEND=noninteractive
apt-get update -qq
apt-get install -y -qq --no-install-recommends ca-certificates curl util-linux sway dbus >/dev/null
curl -fsSL https://osmund.uk/obuntu-archive-keyring.gpg -o /usr/share/keyrings/osmund-test.gpg
echo "deb [signed-by=/usr/share/keyrings/osmund-test.gpg] https://osmund.uk resolute main" > /etc/apt/sources.list.d/osmund-test.list
apt-get update -qq
apt-get install -y -qq --no-install-recommends quickshell qt6-svg-plugins fonts-dejavu-core >/dev/null
quickshell --version
command -v qs >/dev/null || { echo "Quickshell is missing: nothing was tested" >&2; exit 1; }

useradd -m tester
install -d -o tester -m 700 /run/test
cat > /tmp/check.sh <<'IN'
set -u
qml="$1"; log=/tmp/shell.log
export LC_ALL=C.UTF-8 XDG_RUNTIME_DIR=/run/test WLR_BACKENDS=headless WLR_RENDERER=pixman WLR_LIBINPUT_NO_DEVICES=1 LIBGL_ALWAYS_SOFTWARE=1 QT_QPA_PLATFORM=wayland
echo > /tmp/sway.conf
sway -c /tmp/sway.conf >/tmp/sway.log 2>&1 &
for _ in $(seq 100); do sock="$(find "$XDG_RUNTIME_DIR" -maxdepth 1 -name 'wayland-?' -printf '%f\n' -quit)"; [ -n "$sock" ] && break; sleep 0.2; done
[ -n "${sock:-}" ] || { echo "The test compositor did not start:"; tail -5 /tmp/sway.log; exit 1; }
export WAYLAND_DISPLAY="$sock"
quickshell -p "$qml" --no-color >"$log" 2>&1 &
pid=$!
for _ in $(seq 180); do
  if grep -q 'Failed to load configuration' "$log" || ! kill -0 "$pid" 2>/dev/null; then
    echo "The desktop shell does not load:"; grep -E 'ERROR|caused by' "$log" || tail -20 "$log"; exit 1
  fi
  # "ready" comes after the panels that load late, so those are covered too
  if [ "$(timeout 10 quickshell ipc -p "$qml" call shell ready 2>/dev/null | tail -1 | tr -d '[:space:]')" = true ]; then
    grep -q 'Configuration Loaded' "$log" && { echo "desktop shell ok"; exit 0; }
  fi
  sleep 0.5
done
echo "The desktop shell never became ready:"; tail -20 "$log"; exit 1
IN
runuser -u tester -- env -u XDG_RUNTIME_DIR HOME=/home/tester dbus-run-session -- bash /tmp/check.sh "${1:-/src/core/ui/quickshell/shell.qml}"
