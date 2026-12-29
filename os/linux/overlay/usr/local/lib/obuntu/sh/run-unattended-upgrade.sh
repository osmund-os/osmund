#!/usr/bin/env bash
# Wrapper for unattended-upgrade in obuntu-instant-update.service.
# After apt-get's 900s lock wait, probe dpkg's POSIX fcntl (and BSD flock) locks
# non-blockingly so a long-running manual/CI .deb install defers cleanly with
# exit 0 instead of failing the unit and skipping browser/user tool updates.
set -euo pipefail

LOCK_DIR="${OSMUND_DPKG_LOCK_DIR:-/var/lib/dpkg}"
UPGRADE_BIN="${OSMUND_UNATTENDED_UPGRADE_BIN:-/usr/bin/unattended-upgrade}"

rc=0
python3 - "$LOCK_DIR" <<'PY' || rc=$?
import errno
import fcntl
import os
import sys

lock_dir = sys.argv[1]
for name in ("lock-frontend", "lock"):
    path = os.path.join(lock_dir, name)
    if not os.path.exists(path):
        continue
    try:
        fd = os.open(path, os.O_RDWR)
    except OSError:
        continue
    try:
        fcntl.lockf(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
        fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except OSError as exc:
        if exc.errno in (errno.EAGAIN, errno.EACCES, errno.EWOULDBLOCK):
            sys.exit(75)
        raise
    finally:
        os.close(fd)
PY

if [[ "$rc" -eq 75 ]]; then
  echo "osmund-instant-update: dpkg lock still busy after wait; deferring unattended-upgrade to next cycle" >&2
  exit 0
elif [[ "$rc" -ne 0 ]]; then
  exit "$rc"
fi

exec "$UPGRADE_BIN" "$@"
