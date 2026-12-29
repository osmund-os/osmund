<picture>
  <source media="(prefers-color-scheme: dark)" srcset="./core/brand/svg/osmund-wordmark-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="./core/brand/svg/osmund-wordmark-light.svg">
  <img src="./core/brand/svg/osmund-wordmark-light.svg" alt="OSmund" height="64">
</picture>

### No ads. No telemetry. Local AI.
**Built for you. Approved for work.** — Proudly British shared-core monorepo for **Ubuntu 26.04 LTS**, **Explorer-free Windows 11**, **Headless AI nodes**, and **zero-Wine native macOS/Windows app runtimes**.

<img src="./core/brand/social/og-card-1280x640.png" alt="OSmund — Built for you. Approved for work." width="100%">

**[osmund.uk](https://osmund.uk)** · **[osmund.dev](https://osmund.dev)** · **[@OSmundDev](https://x.com/OSmundDev)** · **[github.com/osmund-os](https://github.com/osmund-os)** · **[Privacy & Zero-Backdoor Charter](./TRUST.md)**

---

## Privacy, Security & Zero-Backdoor Foundation

Privacy, security, and user freedom are the foundation of OSmund. Every line we ship is open-source and auditable, runs locally with zero telemetry and no central account, and **we will reject any request to weaken security or insert backdoors** — by principle and by architecture. Read [TRUST.md](./TRUST.md) for the full charter.

---

## Architecture: Shared Rust Traits + Per-OS Optimised Deltas

All cross-OS contracts live once in `core/` (`#![forbid(unsafe_code)]` Rust trait crates + canonical brand/themes + shared 72 QML components), while each OS delta implements those traits natively for maximum speed and zero bloat:

| Directory | Pillar Owner | What Lives Here |
| :--- | :--- | :--- |
| [`core/crates/osmund-core`](./core/crates/osmund-core) | Core | Shared traits (`OsAdapter`, `ThemeTarget`, `SecurityAuditor`), Admiralty Dark & White Cliffs Light palettes, CE+ v3.3.1 types, PII redactor |
| [`core/crates/osmund-mcp`](./core/crates/osmund-mcp) | Core | Shared `ComputerDriver` & `McpToolProvider` traits + `TakeoverGate` (`takeover_grace_ms = 2500`, mouse-yank override, lock-screen pause) |
| [`core/crates/osmund-doctor-core`](./core/crates/osmund-doctor-core) | **Doctor** | Shared `DoctorProbe`, `DoctorFixer`, `DoctorEngine`, and PII-redacted crash reports across Linux, Windows & Headless |
| [`core/ui/quickshell`](./core/ui/quickshell) | Core | Single shared 72-file Qt6/QML desktop shell consumed 1:1 by Linux & Windows (zero manual sync scripts) |
| [`os/linux`](./os/linux) | Linux | Ubuntu 26.04 LTS delta: Hyprland, `waypilot-core`, Btrfs rollback, `osmund-*` APT packages (with `obuntu-*` transitional packages), ISO builder |
| [`os/windows`](./os/windows) | Windows | Explorer-free Windows 11 delta: native Rust WM/shell/Win32 Computer Use (`osmund-win`), Inno/WinGet packaging |
| [`os/headless`](./os/headless) | Headless | Minimal agent-only Linux delta (`<400 MB` idle RAM, zero GUI, Bubblewrap + local MCP + Tailscale/SSH) |
| [`os/mobile`](./os/mobile) | Mobile | **Native Linux** hardware-agnostic mobile pillar for any ARM64 phone (inverted frozen Android app sandbox inside Linux, Pixel 6 Pro `raven` + Fairphone 5 / PinePhone Pro / universal profiles, UK contactless privacy spec, `osmund-shell` QML touch UI, `0 MB` idle local AI) |
| [`mobile/osmund-companion`](./mobile/osmund-companion) | Mobile | **OSmund Companion** native Android (Kotlin/Compose) & iOS (SwiftUI) apps — Admiralty Dark + White Cliffs Light, direct TLS pinning, ML-KEM-768 + P-256 post-quantum approvals, biometric auth & remote screen |
| [`runtimes/`](./runtimes/) | **Runtimes** | Zero-Wine native app execution: [`abi-core`](./runtimes/abi-core) (`RuntimeHostAdapter`, `SurfaceBackend`, `AudioBackend`) + `mac-aot` + `win-aot` |
| [`ai/`](./ai/) | **AI** | Local AI hub, S1/S2 planner, grounder, OCR v2, 4-tier LLM hardware tuner (multi-GB weights stay on `huggingface.co/osmund-os`) |
| [`cloud/`](./cloud/) & [`site/`](./site/) | **Site & Social** | `osmund.uk` / `osmund.dev`, Cloudflare fleet compliance sync, and social/launch assets (`core/brand/social/`) |

### External Upstream Forks (Pinned by Release Tag)
- `osmund-os/quickshell`, `osmund-os/flea`, `osmund-os/homebrew-osmund`

---

## Quick Verification

```bash
cargo test --workspace
python3 core/scripts/generate-themes.py --check
```
