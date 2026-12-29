#!/usr/bin/env bash
# Backward-compatible wrapper for build-osmund-windows.sh
set -euo pipefail
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
exec "${SCRIPT_DIR}/build-osmund-windows.sh" "$@"
