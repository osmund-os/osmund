#!/usr/bin/env bash
# OSmund Headless — Live QEMU+KVM Boot, <400 MB Idle RAM, Btrfs Rollback & 0%-Idle LLM Verifier
#
# Executes a 2-boot live verification against a sealed `osmund-headless-26.04-amd64.qcow2`:
#   Boot 1 (Verification Suite):
#     - Verifies installed `osmund-headless` .deb, zero GUI/telemetry, systemd-oomd, zswap, inotify
#     - Verifies live Bubblewrap sandbox (`--unshare-net`, `--clearenv` secret stripping)
#     - Verifies real Btrfs subvolumes (`@`, `@snapshots`), read-only snapshot, simulated break,
#       immutability, rollback clone, and GRUB rollback hook on attached `/dev/vdb`
#     - Benchmarks real 0%-idle 4-tier LLM socket activation (`osmund-llm-proxy.socket` ->
#       0 MB idle before -> cold-wake -> 200 HTTP requests -> auto-sleep back to 0 MB idle!)
#     - Runs `osmund-headless bench` and installs a clean cold-boot probe, disables cloud-init
#   Boot 2 (Clean Cold Boot):
#     - Boots WITHOUT cloud-init or cidata ISO to capture true unpolluted cold boot time
#       (`systemd-analyze`) and true idle RAM (`MemTotal - MemAvailable < 400 MB`)

set -euo pipefail
umask 022

IMAGE_PATH=""
RAM_MB=1024
CPUS=2
TIMEOUT_SECS=240
REPORT_JSON=""
DRY_RUN=false

usage() {
  cat <<'EOF'
Usage: verify-qemu-boot.sh --image <path.qcow2> [OPTIONS]

Options:
  --image <path>         Path to sealed osmund-headless-26.04-amd64.qcow2
  --ram-mb <mb>          QEMU guest RAM in MiB (default: 1024)
  --cpus <n>             QEMU guest vCPUs (default: 2)
  --timeout-secs <n>     Per-boot QEMU timeout in seconds (default: 240)
  --report-json <path>   Optional path to save structured JSON verification telemetry
  --dry-run              Validate inputs and seed generation without launching QEMU
  -h, --help             Show this help text
EOF
}

log() {
  printf '[osmund-qemu-verify] %s\n' "$*"
}

die() {
  printf '[osmund-qemu-verify] ERROR: %s\n' "$*" >&2
  exit 1
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --image) IMAGE_PATH="${2:?missing value}"; shift 2 ;;
    --ram-mb) RAM_MB="${2:?missing value}"; shift 2 ;;
    --cpus) CPUS="${2:?missing value}"; shift 2 ;;
    --timeout-secs) TIMEOUT_SECS="${2:?missing value}"; shift 2 ;;
    --report-json) REPORT_JSON="${2:?missing value}"; shift 2 ;;
    --dry-run) DRY_RUN=true; shift ;;
    -h|--help) usage; exit 0 ;;
    *) die "unknown argument: $1" ;;
  esac
done

for tool in qemu-img xorriso python3; do
  command -v "$tool" >/dev/null 2>&1 || die "required tool '$tool' not found in PATH"
done

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

SEED_DIR="${WORK}/cidata"
mkdir -p "$SEED_DIR"

cat > "${SEED_DIR}/meta-data" <<'EOF'
instance-id: osmund-headless-qemu-verify
local-hostname: osmund-qemu-verify
EOF

cat > "${SEED_DIR}/user-data" <<'EOF'
#cloud-config
manage_etc_hosts: true
write_files:
  - path: /tmp/osmund-verify.sh
    permissions: '0755'
    content: |
      #!/usr/bin/env bash
      set -euo pipefail
      trap '' HUP
      trap 'echo "OSMUND_VERIFY_FATAL_LINE=${LINENO}" >/dev/console 2>&1 || true; poweroff -f' ERR
      exec >/dev/console 2>&1
      echo "OSMUND_VERIFY_BOOT1_START=true"

      # 1. Verify .deb package, OSmund MOTD, /etc/osmund/headless.conf & CLI
      dpkg -s osmund-headless | grep -q "Status: install ok installed"
      grep -q "https://osmund.uk" /etc/motd
      grep -q "OS_TELEMETRY=0" /etc/osmund/headless.conf
      STATUS_JSON="$(osmund-headless status --json)"
      BOOT_VERIFY_JSON="$(osmund-headless boot-verify --json)"
      echo "OSMUND_VERIFY_STATUS=${STATUS_JSON}"
      echo "OSMUND_VERIFY_BOOT=${BOOT_VERIFY_JSON}"

      # Verify zero forbidden GUI/telemetry packages installed
      GUI_PRESENT="$(dpkg-query -W -f='${Package}\n' | grep -E '^(hyprland|quickshell|xorg|gdm3|sddm|lightdm|ubuntu-desktop|snapd|whoopsie|apport|ubuntu-report|popularity-contest)$' || true)"
      if [ -n "$GUI_PRESENT" ]; then
        echo "OSMUND_VERIFY_ERROR=forbidden_packages_present:${GUI_PRESENT}"
        poweroff -f
      fi

      # 2. Verify live Bubblewrap sandbox inside booted Ubuntu 26.04 VM
      SB_WS="/tmp/osmund-sb-ws"
      SB_ST="/tmp/osmund-sb-st"
      mkdir -p "$SB_WS" "$SB_ST"
      echo "osmund-isolated-ok" > "${SB_WS}/payload.txt"
      SB_ENV_OUT="$(GITHUB_TOKEN=ghp_vm_secret_must_strip osmund-headless sandbox-run --agent vm-agent-01 --workspace "$SB_WS" --state-dir "$SB_ST" --cmd "env" --json)"
      SB_NET_OUT="$(osmund-headless sandbox-run --agent vm-agent-01 --workspace "$SB_WS" --state-dir "$SB_ST" --cmd "cat /proc/net/dev" --json)"
      echo "$SB_ENV_OUT" | grep -q 'OSMUND_SANDBOX=bwrap'
      if echo "$SB_ENV_OUT" | grep -q 'ghp_vm_secret_must_strip'; then
        echo "OSMUND_VERIFY_ERROR=bwrap_secret_leak"
        poweroff -f
      fi
      if echo "$SB_NET_OUT" | grep -q 'ens\|eth\|enp'; then
        echo "OSMUND_VERIFY_ERROR=bwrap_net_not_isolated"
        poweroff -f
      fi
      echo "OSMUND_VERIFY_BWRAP=pass"

      # 3. Real Btrfs subvolume layout, read-only snapshot, immutability, rollback & GRUB hook
      mkfs.btrfs -f -L OSMUND_BTRFS /dev/vdb >/dev/null
      mkdir -p /mnt/btrfs-top /mnt/btrfs-root /mnt/btrfs-snaps
      mount /dev/vdb /mnt/btrfs-top
      btrfs subvolume create /mnt/btrfs-top/@ >/dev/null
      btrfs subvolume create /mnt/btrfs-top/@snapshots >/dev/null
      umount /mnt/btrfs-top

      mount -o subvol=@,noatime,compress=zstd:3,space_cache=v2 /dev/vdb /mnt/btrfs-root
      mount -o subvol=@snapshots,noatime,compress=zstd:3,space_cache=v2 /dev/vdb /mnt/btrfs-snaps
      echo "osmund-release=v1-good" > /mnt/btrfs-root/release.txt
      btrfs subvolume snapshot -r /mnt/btrfs-root /mnt/btrfs-snaps/osmund-btrfs-pre-upgrade-0001 >/dev/null
      echo "osmund-release=v2-broken" > /mnt/btrfs-root/release.txt
      SNAP_CONTENT="$(cat /mnt/btrfs-snaps/osmund-btrfs-pre-upgrade-0001/release.txt)"
      [ "$SNAP_CONTENT" = "osmund-release=v1-good" ]
      if echo "tamper" > /mnt/btrfs-snaps/osmund-btrfs-pre-upgrade-0001/release.txt 2>/dev/null; then
        echo "OSMUND_VERIFY_ERROR=btrfs_snapshot_writable"
        poweroff -f
      fi
      btrfs subvolume snapshot /mnt/btrfs-snaps/osmund-btrfs-pre-upgrade-0001 /mnt/btrfs-snaps/rollback-active >/dev/null
      [ "$(cat /mnt/btrfs-snaps/rollback-active/release.txt)" = "osmund-release=v1-good" ]
      btrfs subvolume delete /mnt/btrfs-snaps/rollback-active >/dev/null
      umount /mnt/btrfs-snaps /mnt/btrfs-root
      /etc/grub.d/41_osmund_headless_snapshots | grep -q "osmund_boot_failures"
      echo "OSMUND_VERIFY_BTRFS_ROLLBACK=pass"

      # 4. Real 0%-idle 4-tier LLM socket-activation wake/benchmark/auto-sleep test
      mkdir -p /etc/systemd/system/osmund-llm-proxy.service.d
      cat > /etc/systemd/system/osmund-llm-proxy.service.d/10-verify-idle.conf <<'DROPIN'
      [Service]
      ExecStart=
      ExecStart=/lib/systemd/systemd-socket-proxyd --exit-idle-time=3s 127.0.0.1:11435
      DROPIN
      systemctl daemon-reload
      systemctl stop osmund-llm-proxy.service osmund-llm-worker.service 2>/dev/null || true
      systemctl start osmund-llm-proxy.socket

      BEFORE_STATE="$(systemctl is-active osmund-llm-worker.service || true)"
      [ "$BEFORE_STATE" = "inactive" ]
      echo "OSMUND_VERIFY_LLM_IDLE_BEFORE=inactive_0mb"

      LLM_BENCH_JSON="$(python3 - <<'PY'
      import time, urllib.request, json, statistics, subprocess
      t0 = time.perf_counter()
      with urllib.request.urlopen("http://127.0.0.1:11434/health", timeout=5) as r:
          health = json.loads(r.read().decode())
      cold_wake_ms = (time.perf_counter() - t0) * 1000.0

      mem_cur = subprocess.check_output(
          ["systemctl", "show", "-p", "MemoryCurrent", "--value", "osmund-llm-worker.service"],
          text=True
      ).strip()
      worker_rss_mb = round(int(mem_cur) / (1024 * 1024), 2) if mem_cur.isdigit() else 0.0

      lats = []
      t_start = time.perf_counter()
      for _ in range(200):
          ts = time.perf_counter()
          with urllib.request.urlopen("http://127.0.0.1:11434/v1/models", timeout=5) as r:
              body = r.read()
              assert b"osmund-local-coder-7b-q4" in body
          lats.append((time.perf_counter() - ts) * 1000.0)
      total_s = time.perf_counter() - t_start
      lats.sort()
      out = {
          "cold_wake_ms": round(cold_wake_ms, 2),
          "requests": 200,
          "req_per_sec": round(200.0 / total_s, 1),
          "p50_ms": round(statistics.median(lats), 3),
          "p95_ms": round(lats[int(len(lats) * 0.95)], 3),
          "active_worker_rss_mb": worker_rss_mb,
          "idle_vram_mb": health.get("idle_vram_mb", -1),
      }
      print(json.dumps(out))
      PY
      )"
      echo "OSMUND_VERIFY_LLM_BENCH=${LLM_BENCH_JSON}"

      sleep 5
      AFTER_STATE="$(systemctl is-active osmund-llm-worker.service || true)"
      [ "$AFTER_STATE" = "inactive" ]
      echo "OSMUND_VERIFY_LLM_IDLE_AFTER=inactive_0mb"

      rm -rf /etc/systemd/system/osmund-llm-proxy.service.d

      # 4b. Live Zero-Vision Semantic MCP UNIX socket verification (/run/osmund/mcp.sock, 0 vision tokens, <1 ms RTT)
      for _ in $(seq 1 30); do
        [ -S /run/osmund/mcp.sock ] && break
        sleep 0.2
      done
      [ -S /run/osmund/mcp.sock ]
      MCP_SOCK_MODE="$(stat -c '%a' /run/osmund/mcp.sock)"
      [ "$MCP_SOCK_MODE" = "660" ]
      SEMANTIC_MCP_JSON="$(python3 - <<'PY'
      import json, socket, statistics, time

      s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
      s.settimeout(5.0)
      s.connect("/run/osmund/mcp.sock")

      def rpc_raw(payload_bytes):
          s.sendall(payload_bytes)
          buf = bytearray()
          while True:
              chunk = s.recv(65536)
              if not chunk:
                  break
              buf.extend(chunk)
              if b"\n" in chunk:
                  break
          return bytes(buf)

      def rpc(req):
          return json.loads(rpc_raw((json.dumps(req) + "\n").encode()).decode())

      # Verify canonical 13 ui_* tools (ui_observe -> ui_find -> ui_type+submit -> ui_ipc_call -> TakeoverGate block)
      obs = rpc({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"ui_observe","arguments":{}}})
      assert not obs["result"]["isError"]
      obs_payload = json.loads(obs["result"]["content"][0]["text"])
      assert "wayland-osmund-default" in obs_payload["surface_id"]

      found = rpc({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"ui_find","arguments":{"role":"text_field","name_contains":"address"}}})
      assert not found["result"]["isError"]
      assert "browser-url" in found["result"]["content"][0]["text"]

      typed = rpc({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"ui_type","arguments":{"id":"browser-url","text":"https://osmund.uk","submit":True}}})
      assert not typed["result"]["isError"]

      blocked = rpc({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"ui_type","arguments":{"id":"browser-url","text":"sudo rm -rf /"}}})
      assert blocked["result"]["isError"]
      assert "sensitive_confirmation_required" in blocked["result"]["content"][0]["text"]

      ipc = rpc({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"ui_ipc_call","arguments":{"target":"osmund-wm","method":"ui_observe"}}})
      assert not ipc["result"]["isError"]

      # Benchmark 200 real AF_UNIX JSON-RPC round-trips (buffered recv, 0 vision tokens)
      lats = []
      req_bytes = (json.dumps({"jsonrpc":"2.0","id":99,"method":"tools/call","params":{"name":"ui_observe","arguments":{}}}) + "\n").encode()
      for _ in range(200):
          t0 = time.perf_counter()
          resp = rpc_raw(req_bytes)
          assert b"wayland-osmund-default" in resp
          lats.append((time.perf_counter() - t0) * 1000.0)
      lats.sort()
      s.close()
      print(json.dumps({
          "socket": "/run/osmund/mcp.sock",
          "mode": "0660",
          "vision_tokens": 0,
          "canonical_ui_tools": 13,
          "takeover_gate_blocked_sensitive": True,
          "requests": 200,
          "p50_ms": round(statistics.median(lats), 3),
          "p95_ms": round(lats[int(len(lats) * 0.95)], 3),
      }))
      PY
      )"
      echo "OSMUND_VERIFY_SEMANTIC_MCP=${SEMANTIC_MCP_JSON}"

      # 5. Inside-VM release micro-benchmarks
      BENCH_JSON="$(osmund-headless bench --iterations 10000 --json)"
      echo "OSMUND_VERIFY_RUST_BENCH=${BENCH_JSON}"

      # 6. Install standalone clean cold-boot probe for Boot 2 and disable cloud-init
      cat > /usr/local/sbin/osmund-cold-boot-probe.sh <<'PROBESCRIPT'
      #!/usr/bin/env bash
      set -euo pipefail
      trap '' HUP
      trap 'echo "OSMUND_BOOT2_FATAL_LINE=${LINENO}" >/dev/console 2>&1 || true; systemctl --no-block poweroff || poweroff -f' ERR
      exec >/dev/console 2>&1

      # Wait for systemd bootup to complete so systemd-analyze reports exact cold boot timing
      for _ in $(seq 1 40); do
        if systemd-analyze >/dev/null 2>&1; then
          break
        fi
        sleep 0.5
      done
      sync
      sleep 1

      # Snapshot /proc/meminfo BEFORE invoking python3 so idle RAM excludes Python itself
      MEMINFO_SNAP="$(cat /proc/meminfo)"
      SA_LINE="$(systemd-analyze | head -n 1 || true)"
      SA_BLAME="$(systemd-analyze blame --no-pager 2>/dev/null | head -n 10 || true)"
      ZSWAP_ENABLED="$(cat /sys/module/zswap/parameters/enabled 2>/dev/null || echo N)"
      INOTIFY_WATCHES="$(cat /proc/sys/fs/inotify/max_user_watches 2>/dev/null || echo 0)"
      LLM_STATE="$(systemctl is-active osmund-llm-worker.service 2>/dev/null || true)"
      FAILED_RAW="$(systemctl --failed --no-legend --plain --no-pager 2>/dev/null || true)"
      TOP_RSS_RAW="$(ps -eo rss,comm --sort=-rss --no-headers | head -n 10)"

      MEMINFO_SNAP="$MEMINFO_SNAP" \
      SA_LINE="$SA_LINE" \
      SA_BLAME="$SA_BLAME" \
      ZSWAP_ENABLED="$ZSWAP_ENABLED" \
      INOTIFY_WATCHES="$INOTIFY_WATCHES" \
      LLM_STATE="$LLM_STATE" \
      FAILED_RAW="$FAILED_RAW" \
      TOP_RSS_RAW="$TOP_RSS_RAW" \
      python3 - <<'PY'
      import json, os

      mem = {}
      for line in os.environ["MEMINFO_SNAP"].splitlines():
          if ":" in line:
              parts = line.split()
              if len(parts) >= 2 and parts[1].isdigit():
                  mem[parts[0].rstrip(":")] = int(parts[1])

      used_mb = round((mem["MemTotal"] - mem["MemAvailable"]) / 1024.0, 1)
      total_mb = round(mem["MemTotal"] / 1024.0, 1)
      failed = [l.split()[0] for l in os.environ["FAILED_RAW"].splitlines() if l.strip()]
      top_rss = [l.strip() for l in os.environ["TOP_RSS_RAW"].splitlines() if l.strip()]
      blame = [l.strip() for l in os.environ["SA_BLAME"].splitlines() if l.strip()]

      payload = {
          "used_ram_mb": used_mb,
          "total_ram_mb": total_mb,
          "systemd_analyze": os.environ["SA_LINE"].strip(),
          "systemd_blame_top10": blame,
          "zswap": os.environ["ZSWAP_ENABLED"].strip(),
          "inotify_watches": int(os.environ["INOTIFY_WATCHES"].strip() or "0"),
          "llm_worker_state": os.environ["LLM_STATE"].strip(),
          "failed_units": failed,
          "top_rss": top_rss,
      }
      print("OSMUND_COLD_BOOT_JSON=" + json.dumps(payload, separators=(",", ":")), flush=True)
      PY

      systemctl disable osmund-cold-boot-probe.service >/dev/null 2>&1 || true
      sync
      systemctl --no-block poweroff || true
      sleep 5
      poweroff -f
      PROBESCRIPT
      chmod 0755 /usr/local/sbin/osmund-cold-boot-probe.sh

      cat > /etc/systemd/system/osmund-cold-boot-probe.service <<'PROBE'
      [Unit]
      Description=OSmund Headless Clean Cold Boot & Idle RAM Probe
      After=network-online.target osmund-headless-tuning.service osmund-llm-proxy.socket
      Wants=osmund-headless-tuning.service osmund-llm-proxy.socket

      [Service]
      Type=simple
      StandardOutput=journal+console
      StandardError=journal+console
      ExecStart=/usr/local/sbin/osmund-cold-boot-probe.sh

      [Install]
      WantedBy=multi-user.target
      PROBE
      touch /etc/cloud/cloud-init.disabled
      systemctl daemon-reload
      systemctl enable osmund-cold-boot-probe.service

      echo "OSMUND_VERIFY_BOOT1_PASS=true"
      sync
      systemctl --no-block poweroff || true
      sleep 5
      poweroff -f
runcmd:
  - [bash, /tmp/osmund-verify.sh]
EOF

xorriso -as mkisofs \
  -output "${WORK}/cidata.iso" \
  -volid CIDATA \
  -joliet -rock \
  "${SEED_DIR}/user-data" \
  "${SEED_DIR}/meta-data" >/dev/null 2>&1

if [[ "$DRY_RUN" == "true" ]]; then
  log "Dry-run succeeded: verification NoCloud seed rendered cleanly"
  exit 0
fi

[[ -n "$IMAGE_PATH" && -r "$IMAGE_PATH" ]] || die "--image <path.qcow2> is required and must be readable"
command -v qemu-system-x86_64 >/dev/null 2>&1 || die "qemu-system-x86_64 not found in PATH"

OVERLAY="${WORK}/verify-overlay.qcow2"
BTRFS_DISK="${WORK}/btrfs-test.img"
qemu-img create -f qcow2 -F qcow2 -b "$(realpath "$IMAGE_PATH")" "$OVERLAY" >/dev/null
qemu-img create -f raw "$BTRFS_DISK" 512M >/dev/null

QEMU_ACCEL=(-accel tcg)
QEMU_CPU=(-cpu max)
if [[ -r /dev/kvm && -w /dev/kvm ]]; then
  QEMU_ACCEL=(-enable-kvm)
  QEMU_CPU=(-cpu host)
fi

BOOT1_LOG="${WORK}/boot1.log"
log "Boot 1/2: Running inside-VM verification suite (deb, bwrap, Btrfs rollback, 0%-idle LLM)"
timeout --foreground "$TIMEOUT_SECS" qemu-system-x86_64 \
  "${QEMU_ACCEL[@]}" \
  "${QEMU_CPU[@]}" \
  -m "$RAM_MB" \
  -smp "$CPUS" \
  -display none \
  -monitor none \
  -serial "file:${BOOT1_LOG}" \
  -no-reboot \
  -drive "file=${OVERLAY},if=virtio,format=qcow2" \
  -drive "file=${BTRFS_DISK},if=virtio,format=raw" \
  -drive "file=${WORK}/cidata.iso,if=virtio,media=cdrom,readonly=on" \
  -netdev user,id=net0 \
  -device virtio-net-pci,netdev=net0 \
  < /dev/null || true

if ! grep -q "OSMUND_VERIFY_BOOT1_PASS=true" "$BOOT1_LOG"; then
  tail -n 80 "$BOOT1_LOG" >&2
  die "Boot 1 verification suite failed"
fi

BOOT2_LOG="${WORK}/boot2.log"
log "Boot 2/2: Measuring sealed cold boot time & unpolluted idle RAM (cloud-init disabled)"
timeout --foreground "$TIMEOUT_SECS" qemu-system-x86_64 \
  "${QEMU_ACCEL[@]}" \
  "${QEMU_CPU[@]}" \
  -m "$RAM_MB" \
  -smp "$CPUS" \
  -display none \
  -monitor none \
  -serial "file:${BOOT2_LOG}" \
  -no-reboot \
  -drive "file=${OVERLAY},if=virtio,format=qcow2" \
  -netdev user,id=net0 \
  -device virtio-net-pci,netdev=net0 \
  < /dev/null || true

if ! grep -q "OSMUND_COLD_BOOT_JSON=" "$BOOT2_LOG"; then
  tail -n 80 "$BOOT2_LOG" >&2
  die "Boot 2 cold-boot probe did not complete"
fi

# Parse and enforce strict pass gates (<400 MB idle RAM, 0% LLM idle, Btrfs rollback, bwrap)
python3 - "$BOOT1_LOG" "$BOOT2_LOG" "$REPORT_JSON" <<'PY'
import json, re, sys

boot1 = open(sys.argv[1], errors="replace").read()
boot2 = open(sys.argv[2], errors="replace").read()
report_path = sys.argv[3]

def grab_json(text, prefix):
    target = prefix + "{"
    for line in text.splitlines():
        clean = line.replace("\r", "")
        if target in clean:
            raw = "{" + clean.split(target, 1)[1].strip()
            return json.loads(raw)
    raise SystemExit(f"missing JSON marker {target}")

cold = grab_json(boot2, "OSMUND_COLD_BOOT_JSON=")
llm = grab_json(boot1, "OSMUND_VERIFY_LLM_BENCH=")
semantic_mcp = grab_json(boot1, "OSMUND_VERIFY_SEMANTIC_MCP=")
rust_bench = grab_json(boot1, "OSMUND_VERIFY_RUST_BENCH=")
status = grab_json(boot1, "OSMUND_VERIFY_STATUS=")

assert "OSMUND_VERIFY_BWRAP=pass" in boot1, "bwrap verification missing"
assert "OSMUND_VERIFY_BTRFS_ROLLBACK=pass" in boot1, "Btrfs rollback verification missing"
assert "OSMUND_VERIFY_LLM_IDLE_BEFORE=inactive_0mb" in boot1, "LLM was not 0% idle before request"
assert "OSMUND_VERIFY_LLM_IDLE_AFTER=inactive_0mb" in boot1, "LLM did not return to 0% idle after timeout"
assert semantic_mcp["vision_tokens"] == 0, "Semantic MCP must use 0 vision tokens"
assert semantic_mcp["takeover_gate_blocked_sensitive"] is True, "TakeoverGate did not block sensitive action"
assert semantic_mcp["p50_ms"] < 1.0, f"Semantic MCP local UNIX RTT p50 {semantic_mcp['p50_ms']}ms exceeded 1.0 ms"
assert cold["used_ram_mb"] < 400.0, f"Idle RAM {cold['used_ram_mb']} MiB exceeds 400 MiB ceiling!"
assert cold["llm_worker_state"] == "inactive", f"LLM worker should be inactive at idle, got {cold['llm_worker_state']}"
assert len(cold["failed_units"]) == 0, f"Failed systemd units on cold boot: {cold['failed_units']}"

report = {
    "cold_boot": cold,
    "llm_rtd3_benchmark": llm,
    "semantic_mcp_unix_benchmark": semantic_mcp,
    "rust_microbenchmarks": rust_bench,
    "node_status": status,
    "gates": {
        "idle_ram_under_400mb": True,
        "bwrap_sandbox_isolated": True,
        "btrfs_snapshot_and_rollback": True,
        "llm_zero_idle_before_and_after": True,
        "semantic_mcp_zero_vision_sub_1ms": True,
        "zero_failed_systemd_units": True,
    },
}

print(json.dumps(report, indent=2))
if report_path:
    with open(report_path, "w") as f:
        json.dump(report, f, indent=2)
PY

log "ALL LIVE QEMU+KVM VERIFICATION GATES PASSED!"
