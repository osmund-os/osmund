# OSmund Headless (`os/headless`)

Minimal agent-only **Ubuntu 26.04 LTS** delta implementing `osmund-core`, `osmund-doctor-core`, and `osmund-mcp` with zero GUI/compositor overhead (`<400 MB` idle RAM, `<5s` fast-boot tuning), untouched **Cyber Essentials Plus v3.3.1** controls, **Btrfs GRUB boot auto-rollback**, **Bubblewrap sandboxing**, **Tailscale-only SSH/firewall**, and a **0%-idle 4-tier `osmund-llm` router**.

See [DESIGN.md](./DESIGN.md) for the architectural blueprint, [TRUST.md](../../TRUST.md) for the Zero-Backdoor Charter, and [profiles/ubuntu-26.04-headless.toml](./profiles/ubuntu-26.04-headless.toml) for the canonical package and budget manifest.

## Layout

| Path | Purpose |
| :--- | :--- |
| [`crates/osmund-headless`](./crates/osmund-headless) | `#![forbid(unsafe_code)]`, zero-external-dependency Rust library & `osmund-headless` CLI (`btrfs`, `delta`, `doctor`, `lifecycle`, `llm`, `mcp`, `network`, `provision`, `sandbox`, `system`) |
| [`profiles/ubuntu-26.04-headless.toml`](./profiles/ubuntu-26.04-headless.toml) | Canonical Ubuntu 26.04 LTS delta manifest (RAM/boot/journald budgets, required minimal packages, forbidden GUI/telemetry packages, masked bloat units) |
| [`scripts/install-headless.sh`](./scripts/install-headless.sh) | Deterministic single-command Ubuntu 26.04 LTS provisioner for cloud VPS (`amd64`/`arm64`) and bare-metal nodes (`--dry-run`, `--enable-llm`, `--tpm2-luks`) |
| [`scripts/build-autoinstall-seed.sh`](./scripts/build-autoinstall-seed.sh) | Unattended bare-metal Ubuntu 26.04 LTS `NoCloud` autoinstall seed / `CIDATA` ISO generator (LUKS2 + Btrfs subvolumes + optional TPM2/Clevis unlock) |
| [`scripts/build-headless-deb.sh`](./scripts/build-headless-deb.sh) | Native Debian `.deb` builder (`osmund-headless_<ver>_<arch>.deb` + `SHA256SUMS`) with zero-telemetry APT pins, slim APT config, bounded journald, systemd units, and GRUB rollback hook |

## CLI Reference

```bash
# Workspace verification (-D warnings, zero unsafe)
RUSTFLAGS="-D warnings" cargo test --workspace --all-targets

# Health, CE+ v3.3.1 audit, static Doctor diagnostics/playbooks/Markdown
osmund-headless status --synthetic
osmund-headless audit --synthetic --json
osmund-headless doctor --synthetic --fix
osmund-headless doctor --synthetic --playbooks
osmund-headless doctor --synthetic --markdown

# Bubblewrap sandboxing & isolated per-agent Wayland/CDP sessions
osmund-headless sandbox-plan --agent worker-01 --workspace /var/lib/osmund-agents/worker-01/workspace --cmd "cargo test"
osmund-headless sandbox-run --agent worker-01 --workspace /var/lib/osmund-agents/worker-01/workspace --cmd "cargo test" --dry-run
osmund-headless session browser-plan --agent worker-01 --binary chromium --json

# Active-agent leases, deferred-restart reboot gate & GRUB boot health
osmund-headless lease acquire --agent worker-01 --summary "running test suite"
osmund-headless reboot-gate --json
osmund-headless boot-verify --json

# 0%-idle 4-tier local LLM routing & RTD3 systemd socket activation
osmund-headless llm plan --model qwen3-coder-30b --size-mb 16000 --vram-mb 12000 --ram-mb 16000
osmund-headless llm render-units --tailscale-ipv4 100.64.0.10 --output-dir ./dist/llm-units

# Local MCP JSON-RPC 2.0 server (headless_* + osmund-local compatibility aliases)
osmund-headless mcp-stdio --synthetic

# Release micro-benchmarks
osmund-headless bench --iterations 20000
```

## Single-Command Provisioning & `.deb` Packaging

```bash
# Cloud VPS / GPU node (amd64 or arm64)
sudo ./os/headless/scripts/install-headless.sh \
  --target vps \
  --hostname agent-lon-01 \
  --admin-user osmund \
  --ssh-pubkey-file ~/.ssh/id_ed25519.pub \
  --tailscale-authkey-file /run/secrets/tailscale-authkey \
  --enable-llm

# Bare-metal spare PC autoinstall seed (LUKS2 + Btrfs + TPM2)
./os/headless/scripts/build-autoinstall-seed.sh \
  --hostname agent-spare-01 \
  --admin-user osmund \
  --ssh-pubkey-file ~/.ssh/id_ed25519.pub \
  --tpm2-luks \
  --output-dir ./dist/headless-seed

# Build native Ubuntu 26.04 LTS .deb package
CARGO_PROFILE_RELEASE_LTO=thin CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1 CARGO_PROFILE_RELEASE_STRIP=symbols cargo build --release -p osmund-headless
./os/headless/scripts/build-headless-deb.sh --bin target/release/osmund-headless --out-dir ./dist/deb
```
