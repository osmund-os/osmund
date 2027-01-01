#!/usr/bin/env bash
# Offline verification for:
#   1. obuntu-greeter cleanly terminates its temporary Hyprland compositor via PID-file
#      SIGKILL after quickshell finishes (avoiding upstream libaquamarine9 __cxa_finalize SIGSEGV).
#   2. 90-obuntu-shutdown.conf gives upower/tailscaled --cleanup 25s headroom.
#   3. xdg-desktop-portal-gtk.service.d/obuntu.conf treats Wayland Broken-pipe exit 1 cleanly.
#   4. obuntu-instant-update.service defers unattended-upgrade cleanly (exit 0) when
#      /var/lib/dpkg/lock-frontend is still held by a concurrent .deb install.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
T="$(mktemp -d)"
trap 'rm -rf "$T"' EXIT

# 1. Verify greeter config/wrapper syntax & fake Hyprland PID-file termination
bash -n "$ROOT/overlay/usr/local/bin/obuntu-greeter"
grep -Fq 'echo $$ > "$1"; shift; exec "$@"' "$ROOT/overlay/usr/local/bin/obuntu-greeter"
grep -Fq 'read -r hp < ${WORK}/hypr.pid' "$ROOT/overlay/usr/local/bin/obuntu-greeter"
grep -Fq 'plymouth quit --retain-splash' "$ROOT/overlay/usr/local/bin/obuntu-greeter"

# Exercise the exact wrapper + exec-once kill path with a fake compositor process
mkdir -p "$T/work"
cat > "$T/fake-hyprland.sh" <<'EOF'
#!/usr/bin/env bash
# Simulate Hyprland spawning exec-once (quickshell finishes -> kills compositor pid)
work="$1"
(
  sleep 0.05
  : > "${work}/launched"
  read -r hp < "${work}/hypr.pid"
  kill -KILL "$hp"
) &
# Stay alive until killed by exec-once
sleep 30
EOF
chmod +x "$T/fake-hyprland.sh"

rc=0
bash -c 'echo $$ > "$1"; shift; exec "$@"' _ "$T/work/hypr.pid" "$T/fake-hyprland.sh" "$T/work" || rc=$?
[[ "$rc" -eq 137 ]] || { echo "expected SIGKILL exit 137, got $rc"; exit 1; }
[[ -f "$T/work/launched" ]] || { echo "expected marker file"; exit 1; }

# 2. Verify shutdown timeout & portal-gtk drop-in
grep -Fqx 'DefaultTimeoutStopSec=25s' "$ROOT/overlay/etc/systemd/system.conf.d/90-obuntu-shutdown.conf"
grep -Fqx 'SuccessExitStatus=1' "$ROOT/overlay/etc/systemd/user/xdg-desktop-portal-gtk.service.d/obuntu.conf"

# 3. Verify instant-update unattended-upgrade dpkg lock deferral
WRAPPER="$ROOT/overlay/usr/local/lib/obuntu/sh/run-unattended-upgrade.sh"
bash -n "$WRAPPER"
grep -Fqx 'ExecStart=/usr/local/lib/osmund/sh/run-unattended-upgrade.sh' \
  "$ROOT/overlay/etc/systemd/system/obuntu-instant-update.service"

mkdir -p "$T/dpkg"
: > "$T/dpkg/lock-frontend"
cat > "$T/fake-uu.sh" <<EOF
#!/usr/bin/env bash
echo "ran" > "$T/uu.ran"
EOF
chmod +x "$T/fake-uu.sh"

# 3a. When another process holds a POSIX fcntl lock on lock-frontend, wrapper defers with exit 0
python3 - "$T/dpkg/lock-frontend" "$T/dpkg" "$T/fake-uu.sh" "$WRAPPER" "$T/uu.ran" <<'PY'
import fcntl, os, subprocess, sys
lock_file, lock_dir, fake_uu, wrapper, marker = sys.argv[1:6]
fd = os.open(lock_file, os.O_RDWR)
try:
    fcntl.lockf(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
    env = dict(os.environ, OSMUND_DPKG_LOCK_DIR=lock_dir, OSMUND_UNATTENDED_UPGRADE_BIN=fake_uu)
    res = subprocess.run(["bash", wrapper], env=env, capture_output=True, text=True)
    assert res.returncode == 0, f"expected clean deferral exit 0, got {res.returncode}: {res.stderr}"
    assert "deferring unattended-upgrade" in res.stderr, f"expected deferral message, got: {res.stderr}"
    assert not os.path.exists(marker), "unattended-upgrade must not run while dpkg lock is held"
finally:
    os.close(fd)
PY

# 3b. Once the lock is released, wrapper invokes unattended-upgrade normally
OSMUND_DPKG_LOCK_DIR="$T/dpkg" OSMUND_UNATTENDED_UPGRADE_BIN="$T/fake-uu.sh" bash "$WRAPPER"
[[ -f "$T/uu.ran" ]] || { echo "expected fake unattended-upgrade to run when unlocked"; exit 1; }

echo "ok: greeter exit workaround, shutdown teardown drop-ins, and dpkg lock deferral"
