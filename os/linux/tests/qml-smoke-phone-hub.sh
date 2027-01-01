#!/usr/bin/env bash
# Offscreen smoke test of "AI Hub on your phone" in the Phone companion panel: off by default, and off for each phone; what a
# phone may do; and that every change goes through osmund-hub-link, here a stand-in (fakebin/osmund-hub-link).
#   tests/qml-smoke-phone-hub.sh [--shots DIR]
set -uo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
export QML_SMOKE_TESTING=1
export QML_SMOKE_EXTRA="$ROOT/tests/qml-smoke/phone-hub.checks.sh"
exec bash "$ROOT/tests/qml-smoke.sh" --steps "$ROOT/tests/qml-smoke/phone-hub.steps" "$@"
