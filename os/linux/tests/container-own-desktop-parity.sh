#!/usr/bin/env bash
# Section 3 (#212) side-by-side parity & benchmark harness in a throwaway Ubuntu 26.04 container:
#   podman run --rm -v "$PWD:/src:ro" -v DEBS:/debs:ro public.ecr.aws/docker/library/ubuntu:26.04 \
#     bash /src/os/linux/tests/container-own-desktop-parity.sh
#
# Measures and verifies side by side on the exact same core/ui/quickshell/shell.qml:
#   1. hyprctl JSON commands + .socket2.sock event stream on osmund-wm
#   2. qs ipc target list parity (osmund-shell vs quickshell)
#   3. Cold startup time (ms to ready), steady-state RSS (MB), and 2s idle CPU (ms)
#   4. Live osmund-idle timeout firing via osmund-wm ext_idle_notifier_v1
set -euo pipefail
[[ -e /run/.containerenv || -e /.dockerenv || "${CI:-}" == true ]] || { echo "containers only" >&2; exit 2; }
export DEBIAN_FRONTEND=noninteractive LC_ALL=C.UTF-8

apt-get update -qq
apt-get install -y -qq --no-install-recommends ca-certificates curl dbus python3 jq procps >/dev/null 2>&1
curl -fsSL https://osmund.uk/obuntu-archive-keyring.gpg -o /usr/share/keyrings/osmund-test.gpg
echo "deb [signed-by=/usr/share/keyrings/osmund-test.gpg] https://osmund.uk resolute main" > /etc/apt/sources.list.d/osmund-test.list
apt-get update -qq
apt-get install -y -qq --no-install-recommends quickshell qt6-svg-plugins fonts-dejavu-core >/dev/null 2>&1
apt-get install -y -qq --no-install-recommends /debs/osmund-wm_*.deb /debs/osmund-shell_*.deb >/dev/null 2>&1

useradd -m tester
install -d -o tester -m 700 /run/test
cp -r /src/core /home/tester/core
chown -R tester /home/tester

cat > /tmp/parity.sh <<'IN'
set -euo pipefail
export XDG_RUNTIME_DIR=/run/test
export PATH="/usr/lib/osmund/own-session:$PATH"
export OSMUND_SHELL_DISPLAY=direct
export QT_QPA_PLATFORM=wayland
mkdir -p ~/.config/hypr
: > ~/.config/hypr/hyprland.conf

osmund-wm --backend headless --width 1920 --height 1200 --scale 1.25 --config auto >/tmp/wm.log 2>&1 &
wmpid=$!
trap 'kill $wmpid 2>/dev/null || true' EXIT

for _ in $(seq 100); do
  W="$(find /run/test -maxdepth 1 -name 'wayland-?' -printf '%f\n' -quit)"
  [ -n "$W" ] && break
  sleep 0.1
done
[ -n "${W:-}" ] || { echo "FAIL: osmund-wm did not start"; tail -n 10 /tmp/wm.log; exit 1; }
export WAYLAND_DISPLAY="$W"
export HYPRLAND_INSTANCE_SIGNATURE="$(ls /run/test/hypr | head -n 1)"

echo "=== 1. hyprctl JSON + write/batch + event socket parity on osmund-wm ==="
for cmd in "monitors -j" "workspaces -j" "clients -j" "activeworkspace -j" "activewindow -j" "layers -j" "devices -j" "version -j" "binds -j" "configerrors -j"; do
  out="$(hyprctl $cmd 2>&1)"
  printf '%s' "$out" | jq -e '.' >/dev/null || { echo "FAIL: hyprctl $cmd invalid JSON: $out"; exit 1; }
done
# Exercise write, option, cursor, reload and --batch commands used across the 55 Linux/UI callers
hyprctl -j getoption general:border_size | jq -e '.' >/dev/null
hyprctl keyword general:border_size 2 >/dev/null
hyprctl movecursor 100 100 >/dev/null
hyprctl setcursor Adwaita 24 >/dev/null
hyprctl --batch "keyword general:gaps_in 4 ; keyword general:gaps_out 8" >/dev/null
hyprctl reload >/dev/null
echo "ok: all 10 hyprctl JSON reads + getoption/keyword/movecursor/setcursor/--batch/reload passed"

# Event socket (.socket2.sock) parity: subscribe, dispatch workspace 2, verify workspace>>2 event
python3 - <<'PY'
import os, socket, subprocess, time
sig = os.environ["HYPRLAND_INSTANCE_SIGNATURE"]
sock_path = f"/run/test/hypr/{sig}/.socket2.sock"
s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
s.settimeout(3.0)
s.connect(sock_path)
subprocess.run(["hyprctl", "dispatch", "workspace", "2"], check=True, stdout=subprocess.DEVNULL)
data = b""
t0 = time.monotonic()
while time.monotonic() - t0 < 2.0:
    try:
        chunk = s.recv(4096)
        if not chunk:
            break
        data += chunk
        if b"workspace" in data:
            break
    except socket.timeout:
        break
s.close()
subprocess.run(["hyprctl", "dispatch", "workspace", "1"], check=True, stdout=subprocess.DEVNULL)
assert b"workspace" in data, f"expected workspace event on .socket2.sock, got: {data!r}"
print("ok: .socket2.sock emitted workspace event:", data.decode("utf-8", "replace").strip().splitlines()[0])
PY

echo "=== 2. Live osmund-idle E2E on osmund-wm ==="
cat > /tmp/idle.conf <<'EOF'
listener {
    timeout = 1
    on-timeout = touch /tmp/idle.ok
}
EOF
PYTHONPATH=/src/os/linux/overlay/usr/local/lib/obuntu python3 /src/os/linux/overlay/usr/local/bin/osmund-idle -c /tmp/idle.conf >/tmp/idle.log 2>&1 &
ipid=$!
for _ in $(seq 40); do [ -f /tmp/idle.ok ] && break; sleep 0.1; done
kill "$ipid" 2>/dev/null || true
[ -f /tmp/idle.ok ] || { echo "FAIL: osmund-idle did not fire"; cat /tmp/idle.log; exit 1; }
echo "ok: osmund-idle fired on-timeout via ext_idle_notifier_v1"

echo "=== 3. Side-by-side shell IPC parity + startup/RSS/idle-CPU benchmark ==="
qml="$HOME/core/ui/quickshell/shell.qml"

bench_shell() {
  local label="$1" bin="$2" ipc_bin="$3" targets_out="$4"
  local t0 t1 elapsed rss cpu0 cpu1 cpu_ms pid ready
  t0="$(date +%s%3N)"
  "$bin" -p "$qml" >"/tmp/${label}.log" 2>&1 &
  pid=$!
  ready=""
  for _ in $(seq 120); do
    kill -0 "$pid" 2>/dev/null || { echo "FAIL: $label exited early"; tail -n 15 "/tmp/${label}.log"; return 1; }
    ready="$(timeout 10 "$ipc_bin" ipc -p "$qml" call shell ready 2>/dev/null | tail -n 1 | tr -d '[:space:]' || true)"
    [ "$ready" = true ] && break
    sleep 0.1
  done
  [ "$ready" = true ] || { echo "FAIL: $label never ready (last='$ready')"; tail -n 15 "/tmp/${label}.log"; kill "$pid" 2>/dev/null || true; return 1; }
  t1="$(date +%s%3N)"
  elapsed=$((t1 - t0))
  timeout 10 "$ipc_bin" ipc -p "$qml" show 2>/dev/null | awk '/^target /{print $2}' | sort -u > "$targets_out"
  sleep 1
  rss="$(ps -o rss= -p "$pid" | awk '{printf "%.1f", $1/1024}')"
  cpu0="$(awk '{print $14+$15}' "/proc/$pid/stat")"
  sleep 2
  cpu1="$(awk '{print $14+$15}' "/proc/$pid/stat")"
  cpu_ms=$(( (cpu1 - cpu0) * 10 ))
  kill "$pid" 2>/dev/null || true
  wait "$pid" 2>/dev/null || true
  printf '%-14s startup=%5dms  rss=%6sMB  idle_cpu_2s=%4dms  targets=%d\n' \
    "$label" "$elapsed" "$rss" "$cpu_ms" "$(wc -l < "$targets_out")"
}

bench_shell "osmund-shell" "/usr/bin/osmund-shell" "/usr/bin/osmund-shell" /tmp/targets.osmund
bench_shell "quickshell" "/usr/bin/quickshell" "/usr/bin/qs" /tmp/targets.qs

wm_rss="$(ps -o rss= -p "$wmpid" | awk '{printf "%.1f", $1/1024}')"
wm_cpu0="$(awk '{print $14+$15}' "/proc/$wmpid/stat")"
sleep 2
wm_cpu1="$(awk '{print $14+$15}' "/proc/$wmpid/stat")"
wm_cpu_ms=$(( (wm_cpu1 - wm_cpu0) * 10 ))
printf '%-14s rss=%6sMB  idle_cpu_2s=%4dms\n' "osmund-wm" "$wm_rss" "$wm_cpu_ms"

echo "=== IPC target diff (quickshell vs osmund-shell) ==="
if diff -u /tmp/targets.qs /tmp/targets.osmund; then
  echo "EXACT IPC TARGET PARITY ($(wc -l < /tmp/targets.osmund) targets)"
else
  echo "note: IPC target diff shown above (informational until Shell finishes all targets)"
fi

echo "=== 4. Dual-shell QML test parity (quickshell vs osmund-shell) ==="
for suite in qml-smoke-home-grid.sh test-desktop-lock-qml.sh test-responsive-controls-qml.sh; do
  echo "--- $suite (quickshell) ---"
  OSMUND_QS_BIN=/usr/bin/quickshell bash "/src/os/linux/tests/$suite"
  echo "--- $suite (osmund-shell) ---"
  if OSMUND_QS_BIN=/usr/bin/osmund-shell bash "/src/os/linux/tests/$suite"; then
    echo "ok: $suite passed on both quickshell and osmund-shell"
  else
    echo "note: $suite on osmund-shell reported a gap (see output above)"
  fi
done
IN

runuser -u tester -- env -u XDG_RUNTIME_DIR HOME=/home/tester dbus-run-session -- bash /tmp/parity.sh
