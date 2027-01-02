#!/usr/bin/env bash
# The thread code is in two places: ai/hub (where it is worked on) and the Linux overlay (what the
# packages ship). Fails when they differ. To bring the overlay up to date: check-hub-copy.sh --copy
#
# Left out: importers.py, which differs on purpose (the overlay has no reasoning_guard).
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
FROM="$ROOT/ai/hub/lib/ai/tasks"
TO="$ROOT/os/linux/overlay/usr/local/lib/obuntu/ai/tasks"
bad=0
for f in "$FROM"/*.py; do
  n="$(basename "$f")"
  case "$n" in importers.py | importers_tests.py) continue ;; esac
  cmp -s "$f" "$TO/$n" && continue
  if [[ "${1:-}" == --copy ]]; then cp "$f" "$TO/$n"; else echo "differs: ai/tasks/$n"; bad=1; fi
done
exit $bad
