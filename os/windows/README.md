# OSmund for Windows (`os/windows`)

Explorer-free Windows 10/11 delta inside `osmund-os/osmund`, migrated directly from [`osmund-os/obuntu-windows`](https://github.com/osmund-os/obuntu-windows) (`master`) with zero duplicated QML or manual sync scripts.

## Shared Monorepo Wiring (Zero Sync Scripts, Zero `dyn`)

| Integration | Shared Source | How `os/windows` Consumes It |
| :--- | :--- | :--- |
| **Core Traits & Palettes** | [`core/crates/osmund-core`](../../core/crates/osmund-core) | `obuntu-win-core::osmund_adapter::WindowsOsAdapter` implements `OsAdapter`, `ThemeTarget`, `SecurityAuditor` with static dispatch (zero `dyn`) and verifies 1:1 hex parity for `osmund-admiralty` & `osmund-dover-chalk`. |
| **MCP & Safety Gates** | [`core/crates/osmund-mcp`](../../core/crates/osmund-mcp) | `WindowsMcpProvider` (`osmund-local`/`obuntu-local` 9 tools + `osmund-computer`/`obuntu-computer` 23 tools) & `WindowsComputerDriver` enforce `takeover_grace_ms = 2500`, mouse-yank override, lock-screen pause, and atomic Windows HUD writes (`write_file_atomic_windows_safe`). |
| **Desktop Shell UI (72 QML files)** | [`core/ui/quickshell`](../../core/ui/quickshell) | Packaged 1:1 by [`packaging/inno/osmund-windows.iss`](./packaging/inno/osmund-windows.iss) and deployed directly by `osmund-win` — zero duplicate copies or sync scripts. |
| **Canonical Themes** | [`core/themes/windows/osmund-themes.json`](../../core/themes/windows/osmund-themes.json) | Verified 1:1 in Rust + Python CI against [`windows/themes/themes.json`](./windows/themes/themes.json) (all 29 themes including `osmund-admiralty` & `osmund-dover-chalk`). |

## CLI & Backward-Compatible Aliases

- **Primary CLI**: `osmund-win.exe` (plus `osmund.cmd` shim and `OSmund.OSmundForWindows` WinGet / Inno installer)
- **Backward-Compatible Aliases**: `obuntu-win.exe` (native exec forwarder to sibling `osmund-win.exe`), `obuntu-win.cmd`, `packaging/inno/obuntu-windows.iss`, and legacy `Obuntu.ObuntuWindows` WinGet manifests keep existing Obuntu for Windows installs, scheduled tasks, and MCP configs working seamlessly.

## Verification

```bash
# Python manifest, safety guard, QML 1:1 & zero-dyn tests (+ Rust -D warnings)
python3 os/windows/tests/test-osmund-windows.py

# Rust workspace tests directly
(cd os/windows/rust/obuntu-win && RUSTFLAGS="-D warnings" cargo test --workspace --all-targets)
```
