#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# The phone's AI service against the desktop's real osmund-hub-link and AI Hub, both with made-up homes, accounts
# and AIs, on loopback. Nothing of yours is read or used.
set -euo pipefail
repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
at="$(mktemp -d /tmp/aihold.XXXXXX)"
trap 'rm -f "$at/pairing.json"; wait; rm -rf "${at:?}"' EXIT
cargo test -q --manifest-path "$repo/ai/crates/Cargo.toml" -p osmund-hub-link --no-run 2>/dev/null
cargo test -q --manifest-path "$repo/os/mobile/Cargo.toml" -p osmund-assistant --no-run 2>/dev/null
HOLD_AT="$at" cargo test -q --manifest-path "$repo/ai/crates/Cargo.toml" -p osmund-hub-link --test link hold_for_the_phone_app -- --ignored > "$at/log" 2>&1 &
for _ in $(seq 300); do [[ -s "$at/pairing.json" ]] && break; sleep 0.1; done
[[ -s "$at/pairing.json" ]] || { tail -n 20 "$at/log"; exit 1; }
OSMUND_REAL_LINK="$at" cargo test -q --manifest-path "$repo/os/mobile/Cargo.toml" -p osmund-assistant --test app with_the_real_service -- --ignored
