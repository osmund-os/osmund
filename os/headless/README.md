# OSmund Headless (`os/headless`)

Minimal agent-only **Ubuntu 26.04 LTS** delta implementing `osmund-core`, `osmund-doctor-core`, and `osmund-mcp` with zero GUI/compositor overhead (`<400 MB` idle RAM) and untouched **Cyber Essentials Plus v3.3.1** controls.

See [DESIGN.md](./DESIGN.md) for the full architectural blueprint and [profiles/ubuntu-26.04-headless.toml](./profiles/ubuntu-26.04-headless.toml) for the canonical package and tuning manifest.

## What Lives Here

| Path | Purpose |
| :--- | :--- |
| [`crates/osmund-headless`](./crates/osmund-headless) | `#![forbid(unsafe_code)]`, zero-external-dependency Rust library & `osmund-headless` CLI implementing `OsAdapter`, `SecurityAuditor`, `ThemeTarget`, `DoctorProbe`, `DoctorFixer`, `McpToolProvider`, Bubblewrap planner, Tailscale/SSH/nftables generators, deferred-restart scheduler, and Ubuntu 26.04 provisioner |
| [`profiles/ubuntu-26.04-headless.toml`](./profiles/ubuntu-26.04-headless.toml) | Canonical Ubuntu 26.04 LTS delta manifest (RAM budgets, required minimal packages, forbidden GUI/telemetry packages, sysctl/zswap/oomd tuning) |
| [`scripts/install-headless.sh`](./scripts/install-headless.sh) | Deterministic single-command Ubuntu 26.04 LTS provisioner for rented cloud VPS (`amd64`/`arm64`) and bare-metal nodes (supports `--dry-run`) |
| [`scripts/build-autoinstall-seed.sh`](./scripts/build-autoinstall-seed.sh) | Unattended bare-metal Ubuntu 26.04 LTS `NoCloud` autoinstall seed / `CIDATA` ISO generator with LUKS2 + optional TPM2/Clevis unlock |

## CLI Quick Start

```bash
# Run workspace tests with warnings denied
RUSTFLAGS="-D warnings" cargo test --workspace --all-targets

# Inspect node health, run CE+ v3.3.1 audit, and run osmund-doctor
cargo run -p osmund-headless -- status --synthetic
cargo run -p osmund-headless -- audit --synthetic --json
cargo run -p osmund-headless -- doctor --synthetic --fix

# Generate a shell-free Bubblewrap sandbox plan
cargo run -p osmund-headless -- sandbox-plan \
  --agent worker-01 \
  --workspace /var/lib/osmund-agents/worker-01/workspace \
  --cmd "cargo test"

# Render deterministic Ubuntu 26.04 LTS VPS or bare-metal configs
cargo run -p osmund-headless -- render-config \
  --target bare-metal \
  --hostname agent-uk-01 \
  --admin-user osmund \
  --ssh-pubkey "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIExampleKey osmund" \
  --tailscale-ipv4 100.64.10.2 \
  --tpm2-luks \
  --output-dir /tmp/osmund-headless-bundle

# Serve local MCP JSON-RPC 2.0 over stdio
cargo run -p osmund-headless -- mcp-stdio --synthetic
```

## Single-Command Provisioning

### Cloud VPS / GPU Node (`amd64` / `arm64`)

```bash
sudo ./os/headless/scripts/install-headless.sh \
  --target vps \
  --hostname agent-lon-01 \
  --admin-user osmund \
  --ssh-pubkey-file ~/.ssh/id_ed25519.pub \
  --tailscale-authkey-file /run/secrets/tailscale-authkey
```

### Bare-Metal Spare PC Autoinstall Seed

```bash
./os/headless/scripts/build-autoinstall-seed.sh \
  --hostname agent-spare-01 \
  --admin-user osmund \
  --ssh-pubkey-file ~/.ssh/id_ed25519.pub \
  --tpm2-luks \
  --output-dir ./dist/headless-seed
```
