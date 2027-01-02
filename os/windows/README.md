# OSmund for Windows (`os/windows`)

Bloodlang-first, Explorer-free Windows 10/11 desktop inside `osmund-os/osmund`, with zero duplicated QML, zero manual sync scripts, and zero `dyn` dispatch overhead.

## Bloodlang-First Architecture

OSmund for Windows installs into `C:\Program Files\OSmund\bin\` (Admin-owned ACL) and launches via the native supervisor (`osmund-win-shell.exe --supervisor`), with Bloodlang as the primary WM and Shell stack:

| Component | Primary Binary | Fallback / Compat | Role |
| :--- | :--- | :--- | :--- |
| **Window Manager** | `osmund-wm-win.exe` (Bloodlang) | `osmund-win-wm.exe` (legacy Rust) | Tiling/MorphGlass/Freedom WM, Aero Snap, global keybindings, `#32770` Flea dialog interception, and loopback TCP IPC (`127.0.0.1:49200`). |
| **Desktop Shell** | `osmund-shell.exe` (Bloodlang) | `quickshell.exe` (Qt6/QML), native GDI TopBar + Dock | TopBar, Dock, QuickPanel, Launcher, Security Center, and overlays (configured via `~/.config/osmund/engine.json` / `osmund engine set --wm blood|legacy --shell blood|quickshell|gdi`). |
| **Session Supervisor** | `osmund-win-shell.exe --supervisor` | `explorer.exe` (automatic crash fallback) | Manages WM, shell host, wallpaper, `#32770` Flea redirector, hot-reload/hot-swap, and crash-to-Explorer recovery. |
| **CLI** | `osmund-win.exe` / `osmund.exe` | `obuntu-win.exe`, `osmund.cmd`, `obuntu-win.cmd` | Primary cross-OS CLI matching `core/cli-spec/commands.json` and `osmund-doctor-core` Windows playbooks. |
| **File Manager (Flea)** | `flea-gui.exe` (GPUI) | `osmund-win-files.exe` | Native file manager and zero-injection `#32770` file picker, synchronized with active desktop presets via `flea-layout.json`. |

### Per-User `--ipc-token` WM ACL

When the supervisor launches `osmund-wm-win.exe`, it generates a fresh 256-bit (64-hex-character) session secret backed by the OS CSPRNG (`BCryptGenRandom`) and writes it inside the user's private profile directory at:

- `%LOCALAPPDATA%\OSmund\current\wm-ipc.token`

The supervisor passes `--ipc-token <token>` to `osmund-wm-win.exe` alongside `--config auto --port 49200 --shell-pipe obuntu-win-wm --overlay-pipe obuntu-qs-ipc --keys <file>`. All loopback TCP control commands on `127.0.0.1:49200` must present this per-user token, preventing other local users or unprivileged processes outside the user's profile ACL from injecting WM commands.

### Supervisor Crash-to-Explorer Fallback Policy

`osmund-win-shell.exe --supervisor` enforces a tiered, non-looping recovery policy so a user is never stranded at a black screen:

1. **Shell Crash Ladder (3 crashes in 20 s)**:
   - If the active shell host (`osmund-shell.exe` or `quickshell.exe`) exits 3 times within 20 seconds, the supervisor automatically promotes to the next configured shell candidate (e.g. `osmund-shell.exe` -> `quickshell.exe`).
   - If all configured shell hosts fail, the supervisor drops seamlessly to the built-in ultra-lightweight native GDI TopBar + Dock (~3 MB RAM, 0% GPU).
2. **WM Crash Ladder (3 crashes in 30 s)**:
   - If Bloodlang `osmund-wm-win.exe` crashes 3 times within 30 seconds (or fails to spawn), the supervisor automatically promotes to the legacy fallback (`osmund-win-wm.exe`).
   - If all configured WMs crash 3 times within 30 seconds (or fail to spawn), the supervisor terminates child surfaces and launches `explorer.exe`.
3. **Intentional Exit & Hot-Reload**:
   - Intentional WM exit (`Alt+Shift+Q`) stops OSmund child surfaces and launches `explorer.exe` cleanly.
   - Exit code `43` (`WmCommand::HotReload`) bypasses crash accounting, cleans stale `.old.*` binaries, reloads `engine.json`, and respawns immediately.
   - Exit code `42` (singleton mutex already held) pauses cleanly without triggering crash-loop recovery.

## PQC, Security Audits, Privacy & Flea Layout Propagation

- **Post-Quantum Cryptography (`osmund pqc apply|status`)**:
  - `osmund pqc apply [--json]` provisions Windows PQC console/transport policy (`ML-KEM-768` / `ML-DSA-65`) via `WindowsOsAdapter::apply_pqc_policy()`.
  - `osmund pqc status [--json]` inspects live TLS ML-KEM, SSH ML-KEM, Console KEX, and ML-DSA update verification posture (exits `0` when ready, `2` when not PQC-ready).
- **Security & PQC Audits (`osmund audit --pqc|--ce-plus`)**:
  - `osmund audit --pqc [--json]` runs read-only post-quantum readiness verification via `osmund-core::PostQuantumAuditor` on `WindowsOsAdapter`.
  - `osmund audit --ce-plus [--json]` runs Cyber Essentials Plus compliance checks via `osmund-core::SecurityAuditor` (Defender, Firewall, UAC, BitLocker, Secure Boot, SMBv1, AutoRun, Windows Update).
- **Zero-Telemetry Privacy & Hardening (`osmund privacy`)**:
  - `osmund privacy [--dry-run]` (alias `osmund harden`) applies zero-telemetry policies, 17+ CLI telemetry opt-outs, and CE+ registry hardening while keeping Windows Defender, Firewall, UAC, BitLocker, Secure Boot, Windows Hello, and Windows Update 100% intact.
- **Flea Layout Propagation (`flea-layout.json`)**:
  - Switching layouts (`osmund layout set <id>`) atomically writes `current/flea-layout.json` (`schema: "osmund.flea-layout/v1"`, `layout_id`, `flea_layout`: `osmund` / `finder` / `explorer` / `files` / `commander`) using `write_file_atomic_windows_safe` so Flea automatically adopts the matching file manager chrome and layout preset.

## Installer, WinGet & Clean Rollback Procedure

### Install

```powershell
# WinGet (canonical package)
winget install --id OSmund.OSmund --exact

# Or build/run the Inno Setup 6 installer directly:
# os/windows/dist/installer/OSmund-Windows-Setup-v<version>-x64.exe
```

Both the Inno Setup installer ([`packaging/inno/osmund-windows.iss`](./packaging/inno/osmund-windows.iss)) and WinGet manifests ([`packaging/winget/`](./packaging/winget/)) install `osmund-wm-win.exe`, `osmund-shell.exe`, `osmund-win-shell.exe`, `osmund-win.exe`, `osmund.exe`, `obuntu-win.exe`, `osmund-win-wm.exe`, `flea-gui.exe`, `osmund-win-files.exe`, and `scripts\rollback-osmund-windows.ps1` without silently replacing `explorer.exe` during `/VERYSILENT` installs (Microsoft Store Win32 compliant).

### Clean Rollback (No UAC Failure, Safe `Winlogon\Shell`)

Rollback works for both standard users and administrators without failing on UAC or leaving an empty/dangling `HKCU\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon\Shell` registry value:

```powershell
# 1. Instant rollback to stock Windows Explorer (no UAC required for HKCU Winlogon\Shell):
osmund shell restore
# or using the standalone rollback script (even if osmund.exe is unavailable):
.\os\windows\scripts\rollback-osmund-windows.ps1
# Preview first without modifying anything:
.\os\windows\scripts\rollback-osmund-windows.ps1 -DryRun

# 2. Roll back from Bloodlang WM/Shell to legacy Rust WM + Qt6 Quickshell fallback
#    (automatically falls back to explorer.exe if legacy binaries are absent):
.\os\windows\scripts\rollback-osmund-windows.ps1 -Mode legacy

# 3. Restore a full pre-change snapshot (validates Winlogon\Shell target before restoring):
.\os\windows\scripts\rollback-osmund-windows.ps1 -Snapshot latest
# or via CLI:
osmund snapshot restore latest
```

Uninstalling OSmund for Windows runs `greeter uninstall`, `linux undo`, `shell restore`, and an Inno Setup `[Code]` safety pass (`RestoreWinlogonShellSafe`) that removes any OSmund/Obuntu `HKCU\...\Winlogon\Shell` override and restores `HKLM\...\Winlogon\AutoRestartShell = 1` before binaries are removed.

## Shared Monorepo Wiring (Zero Sync Scripts, Zero `dyn`)

| Integration | Shared Source | How `os/windows` Consumes It |
| :--- | :--- | :--- |
| **Core Traits & Palettes** | [`core/crates/osmund-core`](../../core/crates/osmund-core) | `obuntu-win-core::osmund_adapter::WindowsOsAdapter` implements `OsAdapter`, `ThemeTarget`, `SecurityAuditor`, `PostQuantumAuditor`, and `ShellLayoutAdapter` with static dispatch (zero `dyn`), `health_snapshot_redacted`, `apply_builtin_theme` (`dark`/`light`), and 1:1 hex parity for `osmund-admiralty` & `osmund-dover-chalk`. |
| **MCP & Safety Gates** | [`core/crates/osmund-mcp`](../../core/crates/osmund-mcp) | `WindowsMcpProvider` (`osmund-local`/`obuntu-local` 9 tools + `osmund-computer`/`obuntu-computer` 23 tools), `WindowsComputerDriver`, `TakeoverGate` (`takeover_grace_ms = 2500`, clock-rollback safe), protocol negotiation (`2024-11-05`/`2025-03-26`/`2025-06-18`), loopback-only CDP guard, and atomic Windows HUD writes (`write_file_atomic_windows_safe`). |
| **Static Diagnostics & Repair** | [`core/crates/osmund-doctor-core`](../../core/crates/osmund-doctor-core) | Zero-`dyn` `StaticDoctorRunner` composing `WindowsDoctorProbe`, `WindowsEventLogProbe`, `WindowsDoctorFixer`, and PII-redacted `RedactedCrashReport` (`osmund-win doctor [--fix] [--crash-report <log>]`). |
| **Desktop Shell UI (72 QML files)** | [`core/ui/quickshell`](../../core/ui/quickshell) | Packaged 1:1 by [`packaging/inno/osmund-windows.iss`](./packaging/inno/osmund-windows.iss) and deployed directly by `osmund-win` — zero duplicate copies or sync scripts. |
| **Canonical Themes** | [`core/themes/windows/osmund-themes.json`](../../core/themes/windows/osmund-themes.json) | Verified 1:1 in Rust + Python CI against [`windows/themes/themes.json`](./windows/themes/themes.json) (all 33 themes including `osmund-admiralty`, `osmund-dover-chalk`, `osmund-liquid-glass` & `osmund-liquid-glass-light`, plus 4K wallpapers). |
| **Custom Login & Fast Boot** | [`docs/OBUNTU-LOGIN-GREETER.md`](./docs/OBUNTU-LOGIN-GREETER.md) | Native Win32/DWM `--greeter` / `--lock` surface (OSmund Ring + British Scarlet Arc emblem, multi-monitor primary centering), theme-synced zero-`sqrt` C++20 `OSmundCredentialProvider.dll` (`theme.ini`), 11 safe Winlogon/zero-GPO policies, non-EcoQoS `ABOVE_NORMAL` supervisor handoff, and cached async WinRT lockscreen sync. |

## CLI & Backward-Compatible Aliases

- **Primary Binaries**: `osmund-wm-win.exe` + `osmund-shell.exe` (Bloodlang WM/Shell), `osmund-win-shell.exe` (supervisor), `osmund-win.exe` + native PE `osmund.exe` (CLI), and `flea-gui.exe` / `osmund-win-files.exe` (Flea), packaged via `OSmund.OSmund` / `OSmund.OSmundForWindows` WinGet & Inno Setup.
- **CLI Spec Commands**: `status [--json]`, `pqc apply|status [--json]`, `audit [--pqc] [--ce-plus] [--json]`, `privacy [--dry-run]`, `layout list|current|set <id>`, `theme list|current|dark|light|set <id>`, `login setup|status|optimize|preview|lock|enable-provider|disable-provider`, `lock`, `doctor [--fix] [--crash-report <log>] [--json]`, `shell status|replace|overlay|restart|restore`, `mcp`, `computer`, `ai`, `snapshot`.
- **Backward-Compatible Aliases**: `obuntu-win.exe` (native PE exec forwarder), `osmund.cmd` / `obuntu-win.cmd`, `osmund-mcp.cmd` / `obuntu-mcp.cmd`, `packaging/inno/obuntu-windows.iss`, and legacy `Obuntu.ObuntuWindows` WinGet manifests keep existing installs, scheduled tasks, and MCP configs working seamlessly.

## Hot-Path Performance (Release, AVX2+SSE4.2, Zero `dyn`)

Measured via `cargo run --release -p obuntu-win-core --example bench_hotpaths`:

| Workload | Before | After | Speedup |
| :--- | ---: | ---: | ---: |
| `ThemeCatalog::shared()` (vs JSON re-parse) | 154.3 µs | **2.6 ns** | **59,343x** |
| `WindowsOsAdapter::audit_ce_plus()` | 407.7 µs | **0.81 µs** | **505x** |
| `FlatFileIndex::search` (100k filenames, AVX2 arena) | 28.92 ms | **0.55 ms** | **52.5x** |
| `diagnose_windows_static` (clean state) | 750.1 µs | **14.8 µs** | **50.8x** |
| `FlatFileIndex::search` (100k path query, AVX2 CI arena) | 50.73 ms | **1.43 ms** | **35.5x** |
| `ServicesManifest::tunable_services()` (`OnceLock<HashSet>`) | 300.8 µs | **13.9 µs** | **21.7x** |
| `redact_secrets` (clean MCP JSON payload) | 9.40 µs | **0.66 µs** | **14.3x** |
| `search_palette("admiralty", 10)` | 77.4 µs | **23.1 µs** | **3.4x** |
| `solve_dwindle` / `solve_master` (16 windows, 4K) | 0.16 µs | **0.16–0.19 µs** | sub-µs |
| `darken_bgra32_scale_simd` (4K 33 MB) | 6.96 ms | **1.53 ms** | ~21.6 GB/s |
| `parse_boot_event100_xml()` (single-pass zero-alloc) | 5.20 µs | **0.88 µs** | **5.9x** |
| `render_greeter_theme_ini()` / `analyze_login_speed()` | — | **209 ns / 7.4 ns** | sub-µs |

## Verification

```bash
# Python manifest, safety guard, QML 1:1, zero-dyn & Rust (-D warnings) tests
python3 os/windows/tests/test-osmund-windows.py

# Clippy + Rust workspace tests (-D warnings)
(cd os/windows/rust/obuntu-win && cargo clippy --workspace --all-targets -- -D warnings && RUSTFLAGS="-D warnings" cargo test --workspace --all-targets)

# Release hot-path microbenchmarks
(cd os/windows/rust/obuntu-win && cargo run --release -p obuntu-win-core --example bench_hotpaths)
```
