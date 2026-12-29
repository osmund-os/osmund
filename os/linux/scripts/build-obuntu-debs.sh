#!/usr/bin/env bash
# Compatibility entrypoint: Obuntu packages migrated to OSmund (`osmund-*` + transitional `obuntu-*`).
set -euo pipefail
exec "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/build-osmund-debs.sh" "$@"
