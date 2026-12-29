# OSmund for Windows (`os/windows`)

Explorer-free Windows 10/11 delta inside `osmund-os/osmund`, migrated directly from [`osmund-os/obuntu-windows`](https://github.com/osmund-os/obuntu-windows) (`master`) with zero duplicated QML, zero manual sync scripts, and zero `dyn` dispatch overhead.

## Shared Monorepo Wiring (Zero Sync Scripts, Zero `dyn`)

| Integration | Shared Source | How `os/windows` Consumes It |
| :--- | :--- | :--- |
| **Core Traits & Palettes** | [`core/crates/osmund-core`](../../core/crates/osmund-core) | `obuntu-win-core::osmund_adapter::WindowsOsAdapter` implements `OsAdapter`, `ThemeTarget`, `SecurityAuditor` with static dispatch (zero `dyn`), `health_snapshot_redacted`, `apply_builtin_theme` (`dark`/`light`), and 1:1 hex parity for `osmund-admiralty` & `osmund-dover-chalk`. |
| **MCP & Safety Gates** | [`core/crates/osmund-mcp`](../../core/crates/osmund-mcp) | `WindowsMcpProvider` (`osmund-local`/`obuntu-local` 9 tools + `osmund-computer`/`obuntu-computer` 23 tools), `WindowsComputerDriver`, `TakeoverGate` (`takeover_grace_ms = 2500`, clock-rollback safe), protocol negotiation (`2024-11-05`/`2025-03-26`/`2025-06-18`), loopback-only CDP guard, and atomic Windows HUD writes (`write_file_atomic_windows_safe`). |
| **Static Diagnostics & Repair** | [`core/crates/osmund-doctor-core`](../../core/crates/osmund-doctor-core) | Zero-`dyn` `StaticDoctorRunner` composing `WindowsDoctorProbe`, `WindowsEventLogProbe`, `WindowsDoctorFixer`, and PII-redacted `RedactedCrashReport` (`osmund-win doctor [--fix] [--crash-report <log>]`). |
| **Desktop Shell UI (72 QML files)** | [`core/ui/quickshell`](../../core/ui/quickshell) | Packaged 1:1 by [`packaging/inno/osmund-windows.iss`](./packaging/inno/osmund-windows.iss) and deployed directly by `osmund-win` — zero duplicate copies or sync scripts. |
| **Canonical Themes** | [`core/themes/windows/osmund-themes.json`](../../core/themes/windows/osmund-themes.json) | Verified 1:1 in Rust + Python CI against [`windows/themes/themes.json`](./windows/themes/themes.json) (all 33 themes including `osmund-admiralty`, `osmund-dover-chalk`, `osmund-liquid-glass` & `osmund-liquid-glass-light`, plus 4K wallpapers). |
| **Custom Login & Fast Boot** | [`docs/OBUNTU-LOGIN-GREETER.md`](./docs/OBUNTU-LOGIN-GREETER.md) | Native Win32/DWM `--greeter` / `--lock` surface (OSmund Ring + British Scarlet Arc emblem, multi-monitor primary centering), theme-synced zero-`sqrt` C++20 `ObuntuCredentialProvider.dll` (`theme.ini`), 11 safe Winlogon/zero-GPO policies, non-EcoQoS `ABOVE_NORMAL` supervisor handoff, and cached async WinRT lockscreen sync. |

## CLI & Backward-Compatible Aliases

- **Primary Binaries**: `osmund-win.exe` + native PE `osmund.exe` (matching `core/cli-spec/commands.json` and `osmund-doctor-core` Windows playbooks `osmund.exe shell restart` / `osmund.exe mcp register` with zero `cmd.exe` overhead) + `OSmund.OSmundForWindows` WinGet & Inno installer.
- **CLI Spec Commands**: `status [--json]`, `audit [--ce-plus] [--json]`, `theme list|current|dark|light|set <id>`, `login setup|status|optimize|preview|lock|enable-provider|disable-provider`, `lock`, `doctor [--fix] [--crash-report <log>] [--json]`, `shell status|replace|overlay|restart|restore`, `mcp`, `computer`, `ai`, `snapshot`.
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
