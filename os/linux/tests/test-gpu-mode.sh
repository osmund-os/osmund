#!/usr/bin/env bash
# Offline unit tests for `obuntu-gpu-mode` across simulated hybrid Intel+NVIDIA,
# hybrid AMD+NVIDIA, single-GPU x86_64, and native ARM64 (Apple Silicon,
# Qualcomm Snapdragon, generic ARM64) hosts.
set -euo pipefail

LINUX_DIR="$(cd "$(dirname "$0")/.." && pwd)"
GPU_MODE="$LINUX_DIR/overlay/usr/local/bin/obuntu-gpu-mode"
COMMON_SH="$LINUX_DIR/overlay/usr/local/lib/obuntu/sh/common.sh"

bash -n "$GPU_MODE"

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

run_case() {
  local case_dir="$1"
  shift
  local bin_dir="$case_dir/bin"
  local sys_root="$case_dir/root"
  local state_dir="$case_dir/state"
  local prime_bin="prime-select-absent"
  if [[ -x "$bin_dir/prime-select" ]]; then
    prime_bin="$bin_dir/prime-select"
  fi
  mkdir -p "$state_dir"
  PATH="$bin_dir:/usr/bin:/bin" \
    OSMUND_COMMON_SH="$COMMON_SH" \
    OBUNTU_GPU_ROOT="$sys_root" \
    OBUNTU_GPU_PRIME_BIN="$prime_bin" \
    OBUNTU_USER_STATE="$state_dir" \
    HOME="$case_dir/home" \
    XDG_STATE_HOME="$state_dir" \
    WAYLAND_DISPLAY="" \
    "$GPU_MODE" "$@"
}

make_env() {
  local name="$1" arch="$2" lspci_out="$3" prime_mode="${4:-}" modules_out="${5:-}" dt_compat="${6:-}"
  local d="$TMP/$name"
  mkdir -p "$d/bin" "$d/root/proc/sys/kernel/random" "$d/home" "$d/state"
  printf '%s\n' "00000000-1111-2222-3333-444444444444" > "$d/root/proc/sys/kernel/random/boot_id"
  printf '%s\n' "$modules_out" > "$d/root/proc/modules"

  if [[ -n "$dt_compat" ]]; then
    mkdir -p "$d/root/proc/device-tree"
    printf '%b' "$dt_compat" > "$d/root/proc/device-tree/compatible"
  fi

  cat > "$d/bin/uname" <<EOF
#!/usr/bin/env bash
if [[ "\${1:-}" == "-m" ]]; then
  echo "$arch"
else
  /bin/uname "\$@"
fi
EOF
  chmod +x "$d/bin/uname"

  cat > "$d/bin/lspci" <<EOF
#!/usr/bin/env bash
cat <<'LSPCI_EOF'
$lspci_out
LSPCI_EOF
EOF
  chmod +x "$d/bin/lspci"

  if [[ -n "$prime_mode" ]]; then
    cat > "$d/bin/prime-select" <<EOF
#!/usr/bin/env bash
if [[ "\${1:-}" == "query" ]]; then
  echo "$prime_mode"
  exit 0
fi
echo "unexpected prime-select call: \$*" >&2
exit 99
EOF
    chmod +x "$d/bin/prime-select"
  fi

  echo "$d"
}

# 1. Hybrid Intel + NVIDIA laptop (currently in nvidia mode, driver loaded)
E_INTEL_NV="$(make_env "hybrid-intel-nvidia" "x86_64" \
  $'00:02.0 0300: 8086:a7a0 (rev 04)\n01:00.0 0302: 10de:28a0 (rev a1)' \
  "nvidia" \
  "nvidia 61234567 12 - Live 0xffffffffc0000000")"

out="$(run_case "$E_INTEL_NV" status)"
grep -Fq "GPU mode: nvidia (NVIDIA always on)" <<<"$out"
grep -Fq "NVIDIA driver loaded now: yes" <<<"$out"

js="$(run_case "$E_INTEL_NV" status --json)"
python3 - "$js" <<'PY'
import json, sys
d = json.loads(sys.argv[1])
assert d["mode"] == "nvidia", d
assert d["arch"] == "x86_64", d
assert d["topology"] == "hybrid-intel-nvidia", d
assert d["switchable"] is True, d
assert d["recommended"] == "hybrid", d
assert d["vendors"] == {"nvidia": True, "intel": True, "amd": False}, d
assert d["prime_select_available"] is True, d
assert d["nvidia_driver_loaded"] is True, d
assert d["restart_pending"] is False, d
assert d["pending_mode"] is None, d
PY

out="$(run_case "$E_INTEL_NV" auto --dry-run)"
grep -Fq "Plan: GPU mode nvidia -> hybrid" <<<"$out"
grep -Fq "pkexec prime-select on-demand" <<<"$out"
grep -Fq "(dry run: nothing changed)" <<<"$out"

out="$(run_case "$E_INTEL_NV" hybrid --dry-run)"
grep -Fq "Plan: GPU mode nvidia -> hybrid" <<<"$out"
grep -Fq "pkexec prime-select on-demand" <<<"$out"

out="$(run_case "$E_INTEL_NV" intel --dry-run)"
grep -Fq "Plan: GPU mode nvidia -> intel" <<<"$out"
grep -Fq "pkexec prime-select intel" <<<"$out"

# Pending restart marker matching boot_id surfaces in status and status --json
mkdir -p "$E_INTEL_NV/state/obuntu"
printf '00000000-1111-2222-3333-444444444444 hybrid\n' > "$E_INTEL_NV/state/obuntu/gpu-mode-pending"
out="$(run_case "$E_INTEL_NV" status)"
grep -Fq "Restart required: switched to hybrid this session." <<<"$out"
js="$(run_case "$E_INTEL_NV" status --json)"
python3 - "$js" <<'PY'
import json, sys
d = json.loads(sys.argv[1])
assert d["restart_pending"] is True, d
assert d["pending_mode"] == "hybrid", d
PY

# Already in hybrid (on-demand) -> auto --dry-run reports nothing to do
E_INTEL_NV_HYB="$(make_env "hybrid-intel-already" "x86_64" \
  $'00:02.0 0300: 8086:a7a0 (rev 04)\n01:00.0 0302: 10de:28a0 (rev a1)' \
  "on-demand" \
  "")"
out="$(run_case "$E_INTEL_NV_HYB" auto --dry-run)"
grep -Fq "Plan: GPU mode hybrid -> hybrid" <<<"$out"
grep -Fq "already in this mode; nothing to do" <<<"$out"

# 2. Hybrid AMD + NVIDIA laptop (currently in intel/integrated mode)
E_AMD_NV="$(make_env "hybrid-amd-nvidia" "x86_64" \
  $'05:00.0 0300: 1002:15bf (rev c5)\n01:00.0 0300: 10de:25a0 (rev a1)' \
  "intel" \
  "")"

out="$(run_case "$E_AMD_NV" status)"
grep -Fq "GPU mode: intel (Integrated only (NVIDIA off))" <<<"$out"
grep -Fq "NVIDIA driver loaded now: no" <<<"$out"

js="$(run_case "$E_AMD_NV" status --json)"
python3 - "$js" <<'PY'
import json, sys
d = json.loads(sys.argv[1])
assert d["mode"] == "intel", d
assert d["topology"] == "hybrid-amd-nvidia", d
assert d["switchable"] is True, d
assert d["recommended"] == "hybrid", d
assert d["vendors"] == {"nvidia": True, "intel": False, "amd": True}, d
assert d["nvidia_driver_loaded"] is False, d
PY

out="$(run_case "$E_AMD_NV" auto --dry-run)"
grep -Fq "Plan: GPU mode intel -> hybrid" <<<"$out"
grep -Fq "pkexec prime-select on-demand" <<<"$out"

out="$(run_case "$E_AMD_NV" hybrid --dry-run)"
grep -Fq "Plan: GPU mode intel -> hybrid" <<<"$out"

out="$(run_case "$E_AMD_NV" intel --dry-run)"
grep -Fq "already in this mode; nothing to do" <<<"$out"

# 3. Single-GPU x86_64 host (Intel integrated only, no prime-select)
E_SINGLE="$(make_env "single-gpu-intel" "x86_64" \
  "00:02.0 0300: 8086:9a49 (rev 01)" \
  "" \
  "")"

out="$(run_case "$E_SINGLE" status)"
grep -Fq "GPU mode: integrated" <<<"$out"

js="$(run_case "$E_SINGLE" status --json)"
python3 - "$js" <<'PY'
import json, sys
d = json.loads(sys.argv[1])
assert d["mode"] == "integrated", d
assert d["arch"] == "x86_64", d
assert d["topology"] == "single-integrated", d
assert d["switchable"] is False, d
assert d["recommended"] == "integrated", d
assert d["vendors"] == {"nvidia": False, "intel": True, "amd": False}, d
assert d["prime_select_available"] is False, d
PY

out="$(run_case "$E_SINGLE" auto --dry-run)"
grep -Fq "integrated" <<<"$out"
grep -Fq "(dry run: nothing changed)" <<<"$out"

# auto without --dry-run also succeeds cleanly without failing
out="$(run_case "$E_SINGLE" auto)"
grep -Fq "GPU mode: integrated" <<<"$out"

out="$(run_case "$E_SINGLE" hybrid --dry-run)"
grep -Fq "Plan: none." <<<"$out"
out="$(run_case "$E_SINGLE" intel --dry-run)"
grep -Fq "Plan: none." <<<"$out"

# 4a. ARM64 Apple Silicon host
E_APPLE="$(make_env "arm64-apple" "aarch64" "" "" "" "apple,j414s\0apple,t6020\0apple,arm-platform\0")"

out="$(run_case "$E_APPLE" status)"
grep -Fq "GPU mode: integrated" <<<"$out"
grep -Fq "Apple Silicon" <<<"$out"

js="$(run_case "$E_APPLE" status --json)"
python3 - "$js" <<'PY'
import json, sys
d = json.loads(sys.argv[1])
assert d["mode"] == "integrated", d
assert d["arch"] == "aarch64", d
assert d["platform"] == "apple-silicon", d
assert d["topology"] == "arm64-integrated", d
assert d["switchable"] is False, d
assert d["recommended"] == "integrated", d
PY

out="$(run_case "$E_APPLE" auto --dry-run)"
grep -Fq "integrated" <<<"$out"
grep -Fq "Apple Silicon" <<<"$out"

out="$(run_case "$E_APPLE" auto)"
grep -Fq "GPU mode: integrated" <<<"$out"
grep -Fq "Apple Silicon" <<<"$out"

out="$(run_case "$E_APPLE" hybrid --dry-run)"
grep -Fq "Plan: none." <<<"$out"
out="$(run_case "$E_APPLE" intel --dry-run)"
grep -Fq "Plan: none." <<<"$out"

# 4b. ARM64 Qualcomm Snapdragon host
E_SNAP="$(make_env "arm64-snapdragon" "aarch64" "" "" "" "qcom,x1e80100-crd\0qcom,x1e80100\0")"

js="$(run_case "$E_SNAP" status --json)"
python3 - "$js" <<'PY'
import json, sys
d = json.loads(sys.argv[1])
assert d["mode"] == "integrated", d
assert d["arch"] == "aarch64", d
assert d["platform"] == "snapdragon", d
assert d["topology"] == "arm64-integrated", d
assert d["switchable"] is False, d
assert d["recommended"] == "integrated", d
PY

out="$(run_case "$E_SNAP" auto --dry-run)"
grep -Fq "Qualcomm Snapdragon" <<<"$out"
out="$(run_case "$E_SNAP" auto)"
grep -Fq "GPU mode: integrated" <<<"$out"

# 4c. Generic ARM64 host
E_ARM="$(make_env "arm64-generic" "aarch64" "" "" "" "")"
js="$(run_case "$E_ARM" status --json)"
python3 - "$js" <<'PY'
import json, sys
d = json.loads(sys.argv[1])
assert d["mode"] == "integrated", d
assert d["arch"] == "aarch64", d
assert d["platform"] == "arm64", d
assert d["topology"] == "arm64-integrated", d
assert d["switchable"] is False, d
PY
run_case "$E_ARM" auto --dry-run >/dev/null
run_case "$E_ARM" auto >/dev/null

# 5. Invalid subcommands/flags fail closed with exit 2
for bad in "bogus" "status --bogus" "auto --bogus"; do
  set +e
  # shellcheck disable=SC2086
  run_case "$E_SINGLE" $bad >/dev/null 2>&1
  rc=$?
  set -e
  [[ "$rc" -eq 2 ]] || { echo "FAIL: expected exit 2 for '$bad', got $rc" >&2; exit 1; }
done

echo "PASS: test-gpu-mode.sh"
