# OSmund Headless (`os/headless`)

Minimal agent-only **Ubuntu 26.04 LTS** delta implementing `osmund-core`, `osmund-doctor-core`, and `osmund-mcp` (`SemanticUiBackend` + `serve_semantic_mcp_stdio`) with zero GUI/compositor overhead (**`138.7 MiB` verified live QEMU+KVM idle RAM**, **`3.389 s` userspace cold boot**), a **default-deny firewall with automatic security updates**, **Btrfs GRUB boot auto-rollback**, **Bubblewrap sandboxing**, **zero-display Headless GPUI** support, **Tailscale-only SSH/AF_UNIX MCP**, **native Zero-Vision Semantic MCP (`0.053 ms` p50 AF_UNIX RTT, `0` vision tokens)**, and a **0%-idle 4-tier `osmund-llm` router**.

See [DESIGN.md](./DESIGN.md) for the architectural blueprint, [BENCHMARKS.md](./BENCHMARKS.md) for live QEMU+KVM cold-boot/RAM/LLM/MCP telemetry, [TRUST.md](../../TRUST.md) for the Zero-Backdoor Charter, and [profiles/ubuntu-26.04-headless.toml](./profiles/ubuntu-26.04-headless.toml) for the canonical package and budget manifest.

## Layout

| Path | Purpose |
| :--- | :--- |
| [`crates/osmund-headless`](./crates/osmund-headless) | `#![forbid(unsafe_code)]`, zero-external-dependency Rust library & `osmund-headless` CLI (`btrfs`, `delta`, `doctor`, `lifecycle`, `llm`, `mcp`, `network`, `provision`, `sandbox`, `semantic`, `system`) |
| [`profiles/ubuntu-26.04-headless.toml`](./profiles/ubuntu-26.04-headless.toml) | Canonical Ubuntu 26.04 LTS delta manifest (RAM/boot/journald budgets, required minimal packages, forbidden GUI/telemetry packages, masked bloat units) |
| [`scripts/install-headless.sh`](./scripts/install-headless.sh) | Deterministic single-command Ubuntu 26.04 LTS provisioner for cloud VPS (`amd64`/`arm64`) and bare-metal nodes (`--dry-run`, `--enable-llm`, `--tpm2-luks`) |
| [`scripts/build-autoinstall-seed.sh`](./scripts/build-autoinstall-seed.sh) | Unattended bare-metal Ubuntu 26.04 LTS `NoCloud` autoinstall seed / `CIDATA` ISO generator (LUKS2 + Btrfs subvolumes + optional TPM2/Clevis unlock) |
| [`scripts/build-headless-deb.sh`](./scripts/build-headless-deb.sh) | Native Debian `.deb` builder (`osmund-headless_<ver>_<arch>.deb` + `SHA256SUMS`) with OSmund `/etc/motd`, `/etc/osmund/headless.conf`, zero-telemetry APT pins, slim APT config, bounded journald, AF_UNIX MCP daemon, RTD3 LLM units, and GRUB rollback hook |
| [`scripts/build-headless-image.sh`](./scripts/build-headless-image.sh) | Rootless QEMU+KVM builder producing sealed, `zstd`-compressed bootable Ubuntu 26.04 LTS QCOW2 images (`osmund-headless-26.04-<arch>.qcow2` + `SHA256SUMS`) from SHA256-verified official Ubuntu 26.04 LTS cloud images |
| [`scripts/verify-qemu-boot.sh`](./scripts/verify-qemu-boot.sh) | 2-boot live QEMU+KVM verifier enforcing `<400 MiB` idle RAM, live Bubblewrap secret/network isolation, live Btrfs RO-snapshot rollback, live 0%-idle LLM wake/auto-sleep, live `/run/osmund/mcp.sock` Zero-Vision Semantic MCP (`<1 ms` RTT, `TakeoverGate`), and `0` failed units |
| [`BENCHMARKS.md`](./BENCHMARKS.md) | Live QEMU+KVM cold-boot, idle RAM, Btrfs rollback, 0%-idle LLM, AF_UNIX Semantic MCP, and Rust hot-path benchmark results |

## CLI Reference

```bash
# Workspace verification (-D warnings, zero unsafe)
RUSTFLAGS="-D warnings" cargo test --workspace --all-targets

# Health, security check, static Doctor diagnostics/playbooks/Markdown
osmund-headless status --synthetic
osmund-headless audit --synthetic --json
osmund-headless doctor --synthetic --fix
osmund-headless doctor --synthetic --playbooks
osmund-headless doctor --synthetic --markdown

# One project in a sandbox, for you or an agent: no Docker, no daemon (docs/DEV-SANDBOX.md)
osmund-headless dev ~/code/shop -- claude

# Bubblewrap sandboxing & isolated per-agent Wayland/CDP/Headless-GPUI sessions
osmund-headless sandbox-plan --agent worker-01 --workspace /var/lib/osmund-agents/worker-01/workspace --cmd "cargo test"
osmund-headless sandbox-run --agent worker-01 --workspace /var/lib/osmund-agents/worker-01/workspace --cmd "cargo test" --dry-run
osmund-headless session browser-plan --agent worker-01 --binary chromium --json

# Native Zero-Vision Semantic MCP (13 canonical ui_* tools + headless_* OS tools, 0 vision tokens, <1 ms AF_UNIX)
osmund-headless mcp --synthetic
osmund-headless mcp --unix-socket /run/osmund/mcp.sock
osmund-headless mcp --ui-only --agent worker-01

# Active-agent leases, deferred-restart reboot gate & GRUB boot health
osmund-headless lease acquire --agent worker-01 --summary "running test suite"
osmund-headless reboot-gate --json
osmund-headless boot-verify --json

# 0%-idle 4-tier local LLM routing & RTD3 systemd socket activation
osmund-headless llm plan --model qwen3-coder-30b --size-mb 16000 --vram-mb 12000 --ram-mb 16000
osmund-headless llm render-units --tailscale-ipv4 100.64.0.10 --output-dir ./dist/llm-units
osmund-headless llm serve-router --port 11435

# Release micro-benchmarks
osmund-headless bench --iterations 20000
```

## Bootable QCOW2 Image, Live QEMU Verification & `.deb` Packaging

```bash
# 1. Build optimized LTO+stripped release binary & native Debian .deb
CARGO_PROFILE_RELEASE_LTO=thin CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1 CARGO_PROFILE_RELEASE_STRIP=symbols \
  cargo build --release -p osmund-headless
./os/headless/scripts/build-headless-deb.sh --bin target/release/osmund-headless --out-dir ./dist/deb

# 2. Build sealed zstd-compressed bootable Ubuntu 26.04 LTS QCOW2 image (rootless QEMU+KVM)
./os/headless/scripts/build-headless-image.sh \
  --deb ./dist/deb/osmund-headless_0.1.0_amd64.deb \
  --out-dir ./dist/images

# 3. Run 2-boot live QEMU+KVM verification suite (<400 MiB RAM, bwrap, Btrfs rollback, 0%-idle LLM, AF_UNIX Semantic MCP)
./os/headless/scripts/verify-qemu-boot.sh \
  --image ./dist/images/osmund-headless-26.04-amd64.qcow2 \
  --report-json ./dist/images/qemu-verify-report.json

# 4. Provision an existing Ubuntu 26.04 LTS cloud VPS or bare-metal node in one command
sudo ./os/headless/scripts/install-headless.sh \
  --target vps \
  --hostname agent-lon-01 \
  --admin-user osmund \
  --ssh-pubkey-file ~/.ssh/id_ed25519.pub \
  --tailscale-authkey-file /run/secrets/tailscale-authkey \
  --enable-llm
```
