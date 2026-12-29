# OSmund Linux (`os/linux`)

Ubuntu 26.04 LTS desktop & workstation delta implementing `osmund-core` (`OsAdapter`, `ThemeTarget`, `SecurityAuditor`), `osmund-mcp` (`ComputerDriver` & `McpToolProvider` for `osmund-local` and `osmund-computer`), and `osmund-doctor-core` (zero-`dyn` `StaticDoctorRunner`, probes, safe auto-fixers, and bounded PII-redacted crash reports).

Migrated directly from `osmund-os/obuntu` while consuming the monorepo's single canonical copies of [`core/ui/quickshell/`](../../core/ui/quickshell) and [`core/themes/manifest.json`](../../core/themes/manifest.json) with zero duplication.

## Layout

| Path | Purpose |
| :--- | :--- |
| `crates/osmund-linux/` | Zero-unsafe Rust crate & `osmund-linux` CLI binary (`status`, `audit`, `doctor`, `theme`, `snapshot`, `package-migration`, `mcp-stdio`) with live Linux `/proc`/`/etc`/Snapper/UFW/LUKS2/AppArmor introspection and full JSON-RPC 2.0 MCP servers (`osmund-local` 10 tools + `osmund-computer` 21 tools) |
| `rust/waypilot-core/` | Zero-unsafe native Rust Wayland (`zwlr_virtual_pointer_v1`), pipelined AT-SPI2, single-pass SIMD-friendly PNG dHash, fast slice-fill/Sub-PNG sensitive blackout, and Double-Escape emergency-stop accelerator |
| `overlay/` | Ubuntu 26.04 LTS system overlay: unified `osmund` CLI (+ `obuntu` legacy alias), Hyprland configs, Btrfs/Snapper GRUB rollback (`41_obuntu_snapshots`), CE+ v3.3.1 hardening (AppArmor, `auditd`, sysctl, PQC, zero-telemetry APT pins), `NetworkManager-wait-online` fast-boot drop-in (`30s → 5s`), `migrate-apt-domain.sh`, community themes, CLI tools |
| `iso/` | Autoinstall, GRUB configs, Btrfs rollback layout (`btrfs-layout.sh`), and guided TUI/Wayland installer |
| `scripts/` | Parallel zstd Debian package builder (`build-osmund-debs.sh`), signed multi-arch APT repo builder (`build-apt-repo.sh`), ISO builder (`build-iso.sh`), offline pool, overlay provisioner (`install-osmund-overlay.sh`), WSL2/repair scripts, security backports pipeline, and reproducible benchmark harness (`bench-linux.py`) |
| `docker/` | Reproducible Ubuntu 26.04 LTS container builders (`Dockerfile.waypilot-core`, `Dockerfile.quickshell`, `Dockerfile.gliff`) |
| `tests/` | Packaging & extracted-`.deb` verification (`test-osmund-packaging.py`), unified `osmund` CLI tests (`test-osmund-cli.sh`), APT domain migration, QML design-token/WCAG theme contrast, installer, and full Linux unit test suites |

## APT Package Migration (`obuntu-*` -> `osmund-*`)

`os/linux/scripts/build-osmund-debs.sh` builds 6 primary `osmund-*` packages plus 6 empty transitional `obuntu-*` packages (`Section: oldlibs`) concurrently with fast `zstd -z3` compression and dev-only unit test stripping:

| Primary Package | Transitional Package | Upgrade Contract |
| :--- | :--- | :--- |
| `osmund-core` | `obuntu-core` | `Depends: osmund-core (= <ver>)`; primary declares `Provides:`/`Breaks:`/`Replaces:`; ships `/usr/local/bin/osmund` + `obuntu` alias; `postinst` runs `migrate-apt-domain.sh` (`https://obuntu.dev` -> `https://osmund.uk`) |
| `osmund-desktop` | `obuntu-desktop` | Packages `core/ui/quickshell/` + `core/themes/manifest.json` (`osmund-admiralty`, `osmund-dover-chalk`) directly with zero duplication, plus `NetworkManager-wait-online` fast-boot cap |
| `osmund-security` | `obuntu-security` | CE+ v3.3.1 hardening, AppArmor profiles, zero-telemetry pins, unattended-upgrades for `OSmund`/`Obuntu` & `osmund.uk`/`obuntu.dev` |
| `osmund-ai` | `obuntu-ai` | Local AI hub, 4-tier GGUF splitter, MCP server, `waypilot-core` dependency |
| `osmund-phone` | `obuntu-phone` | Optional opt-in phone companion (`Suggests` only on `osmund-workstation`) |
| `osmund-workstation` | `obuntu-workstation` | Full workstation metapackage (`core`, `desktop`, `security`, `ai`) |

## Verified Benchmarks (`scripts/bench-linux.py`)

| Metric | Before | After | Improvement |
| :--- | :---: | :---: | :---: |
| `waypilot-core` 1080p `dhash` (avg / min) | `237.5 ms` | `41.1 ms` / `32.0 ms` | **5.8×–7.4× faster** |
| `waypilot-core` 1080p `blackout` (avg / min) | `335.8 ms` | `75.8 ms` / `60.3 ms` | **4.4×–5.6× faster** |
| 12-package `.deb` build (`build-osmund-debs.sh`) | `33.05 s` | `5.06 s` | **6.5× faster** |
| APT unpack (`dpkg-deb -x` all 12 packages) | `6.49 s` | `0.34 s` | **19.1× faster** |
| Dev-only `*_tests.py` bloat in production `.deb`s | `112 files` (`2,042 KiB`) | `5 self-tests` (`152 KiB`) | **-92.5% bloat** |
| Offline `NetworkManager-wait-online` stall cap | `30 s` | `5 s` (`TimeoutStartSec=8s`) | **-25 s worst-case boot** |
| `osmund-linux` native Rust CLI cold-start | — | `3.7–5.0 ms` min | Sub-5ms JSON telemetry |

## Local Verification

```bash
RUSTFLAGS="-D warnings" cargo test --manifest-path os/linux/Cargo.toml --all-targets
RUSTFLAGS="-D warnings" cargo test --manifest-path os/linux/rust/waypilot-core/Cargo.toml --locked
cargo run --manifest-path os/linux/rust/waypilot-core/Cargo.toml --locked -- self-test
python3 core/scripts/generate-themes.py --check
python3 os/linux/tests/test-osmund-packaging.py -v
bash os/linux/tests/test-osmund-cli.sh
bash os/linux/tests/test-domain-migration.sh
python3 os/linux/tests/test-qml-design-tokens.py
bash os/linux/tests/run-unit-tests.sh
python3 os/linux/scripts/bench-linux.py
```
