#!/usr/bin/env bash
# Run all OSmund AI CPU-only unit tests in isolated sandboxes (zero GPU/CUDA, zero display, zero network).
#
# Usage:
#   ai/scripts/run-ai-tests.sh              # run all suites (llm-tune, hub, tools)
#   ai/scripts/run-ai-tests.sh llm-tune     # filter by substring
#   ai/scripts/run-ai-tests.sh hub
#   ai/scripts/run-ai-tests.sh tools
set -uo pipefail

AI_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
HUB_LIB="$AI_ROOT/hub/lib"
FILTER="${1:-}"
fail=0
ran=0
declare -a FAILED=()

scratch() {
  local d
  d="$(mktemp -d)"
  chmod 700 "$d"
  echo "$d"
}

run_one() {
  local name="$1"; shift
  [[ -n "$FILTER" && "$name" != *"$FILTER"* ]] && return 0
  local h r out
  h="$(scratch)"
  r="$(scratch)"
  ran=$((ran + 1))
  if out="$(env \
      -u XDG_CONFIG_HOME -u XDG_DATA_HOME -u XDG_STATE_HOME -u XDG_CACHE_HOME \
      -u HYPRLAND_INSTANCE_SIGNATURE -u WAYLAND_DISPLAY -u DISPLAY \
      -u DBUS_SESSION_BUS_ADDRESS -u SWAYSOCK \
      CUDA_VISIBLE_DEVICES="" \
      OBUNTU_TESTING=1 \
      OSMUND_TESTING=1 \
      HOME="$h" \
      XDG_RUNTIME_DIR="$r" \
      PYTHONDONTWRITEBYTECODE=1 \
      PYTHONFAULTHANDLER=1 \
      timeout -s ABRT -k 10 300 "$@" 2>&1)"; then
    printf 'ok   %s\n' "$name"
  else
    printf 'FAIL %s\n' "$name"
    printf '%s\n' "$out" | tail -30 | sed 's/^/     /'
    fail=$((fail + 1))
    FAILED+=("$name")
  fi
  rm -rf "$h" "$r"
}

# 1. 4-tier LLM Hardware Tuner (osmund-llm-tune) + C++ native patch tests
for t in "$AI_ROOT"/llm-tune/tests/test_*.py; do
  [[ -f "$t" ]] || continue
  run_one "llm-tune/$(basename "$t")" python3 "$t"
done

# 2. Local AI Hub, S1/S2 Planner, OCR v2, Verifier, Perception & Voice Router unit tests
while IFS= read -r f; do
  mod="${f#./}"
  mod="${mod%.py}"
  mod="${mod//\//.}"
  if [[ "$mod" == "voice.voice_tests" ]]; then
    run_one "hub/$mod" bash -c "cd '$HUB_LIB' && PYTHONPATH=. python3 ../bin/obuntu-voice self-test"
  else
    run_one "hub/$mod" bash -c "cd '$HUB_LIB' && exec python3 -m unittest -q '$mod'"
  fi
done < <(cd "$HUB_LIB" && find . -name '*_tests.py' -not -path '*/__pycache__/*' | sort)

# The hub's thread code exists twice; the Linux packages ship the other copy
run_one "hub/same-as-linux-copy" bash "$AI_ROOT/scripts/check-hub-copy.sh"

# 3. Datasets, Gym, Benchmarks, OCR v2, S1/S2 Training, Router, Inferd, Longctx & Llama.cpp tools
for t in \
  "$AI_ROOT"/tools/datasets/tests/test_*.py \
  "$AI_ROOT"/tools/gym/tests/test_*.py \
  "$AI_ROOT"/tools/bench/tests/test_*.py \
  "$AI_ROOT"/tools/longctx/tests/test_*.py \
  "$AI_ROOT"/tools/training/ocr/tests/test_*.py \
  "$AI_ROOT"/tools/training/actor/tests/test_*.py \
  "$AI_ROOT"/tools/training/cortex/tests/test_*.py \
  "$AI_ROOT"/tools/training/scratch/tests/test_*.py \
  "$AI_ROOT"/tools/training/stt/tests/test_*.py \
  "$AI_ROOT"/tools/training/verifier/tests/test_*.py \
  "$AI_ROOT"/tools/training/tests/test_*.py \
  "$AI_ROOT"/tools/router/tests/test_*.py \
  "$AI_ROOT"/tools/kaggle/tests/test_*.py \
  "$AI_ROOT"/tools/inferd/tests/test_*.py \
  "$AI_ROOT"/tools/llamacpp/tests/test_*.py
do
  [[ -f "$t" ]] || continue
  rel="${t#"$AI_ROOT"/}"
  run_one "$rel" python3 "$t"
done

echo
if (( fail > 0 )); then
  echo "$fail of $ran OSmund AI CPU test suites failed: ${FAILED[*]}"
  exit 1
fi
echo "all $ran OSmund AI CPU test suites passed"
