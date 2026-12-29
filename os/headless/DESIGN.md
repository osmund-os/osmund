# OSmund Headless — Agent-First Server & Spare-PC OS Blueprint

> **Design Principle:** Built for autonomous AI agents AND approved for real work. Inspired by the practical ergonomics of dedicated agent-worker OSes (like `t3os` for bare-metal spare PCs and `senorvps` for Tailscale-only rented VPS nodes), engineered from first principles on **untouched Ubuntu 26.04 LTS + `osmund-core` Rust traits** with **Cyber Essentials Plus v3.3.1** intact.

## Why OSmund Headless Exists (and How It Differs)

| Capability | Typical Agent Worker (`t3os` style) | Declarative VPS (`senorvps` style) | **OSmund Headless** |
| :--- | :--- | :--- | :--- |
| **Base OS** | Ubuntu 26.04 Server | NixOS (replaces distro) | **Untouched Ubuntu 26.04 LTS** (`osmund-*` APT, Qualys/CE+ native) |
| **Targets** | Spare local PC only | Rented VPS only | **Both** spare bare-metal PCs & cloud VPS/GPU nodes (`amd64` + `arm64`) |
| **Security & Encryption** | Unencrypted disk, passwordless full `root` | Tailscale-only, non-root agents | **Zero public TCP ports (Tailscale-only)** + **Non-root Bubblewrap sandboxes** + **LUKS2 (with optional TPM2/Clevis unattended unlock)** |
| **Parallel Agent Displays** | Per-agent X11 + VNC | Virtual screens + Playwright | **Per-agent headless Wayland virtual outputs** sharing `osmund-mcp` + `waypilot-core` semantic engine |
| **System Health & Rollback** | Manual reinstall on break | Auto boot rollback + `senormcp` alerts | **Btrfs GRUB/boot auto-rollback** + **deferred restarts until active agent runs finish** + **OSmund Doctor MCP crash/OOM/disk alerts** |
| **Local AI** | External APIs | External APIs | **Built-in `osmund-llm` 4-tier GPU/RAM/NVMe router** sleeping at **0% idle** |

## Core Pillars (Implementing `osmund-core` Traits)
1. **Zero Public Attack Surface:** `ufw`/`nftables` default-deny inbound; SSH and T3 Code HTTPS bind exclusively to the Tailscale interface (`tailscale0`).
2. **Zero Agent Friction Without Root:** High `inotify` watcher limits, disabled sleep/suspend, performance CPU governor, `zswap` + `systemd-oomd` (`MemoryLow=512M` protecting the agent daemon), rootless Podman, and fast CLI tools (`fd`, `rg`, `jq`, `bat`) — while agents execute unprivileged inside Bubblewrap/namespace sandboxes with masked `request_secret` flows.
3. **Per-Agent Private Virtual Sessions:** Each concurrent agent gets its own isolated headless Wayland surface, isolated Chromium/Brave CDP loopback port, and private workspace — zero cursor fights, zero shared browser state.
4. **Deferred-Restart Self-Healing:** 4-hourly security updates apply cleanly and defer kernel reboots until active T3/agent runs complete (or SLA window expires); `osmund-doctor-core` surfaces OOM kills, failed systemd units, disk pressure, and rollback events directly over `osmund-local` MCP.
5. **Single-Command Provisioning:**
   - Rented VPS (`amd64` / `arm64`): `curl -fsSL https://osmund.uk/headless | sudo bash`
   - Spare bare-metal PC: unattended autoinstall USB generated with your SSH key & Tailscale auth key.
