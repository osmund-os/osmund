#!/usr/bin/env bash
# OSmund Linux unified provisioner entrypoint (Ubuntu 26.04 LTS).
set -euo pipefail
exec "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/install-obuntu-overlay.sh" "$@"
