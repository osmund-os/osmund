# OSmund Linux (`os/linux`)

Ubuntu 26.04 LTS desktop & workstation delta implementing `osmund-core` (`OsAdapter`, `ThemeTarget`, `SecurityAuditor`), `osmund-mcp` (`ComputerDriver` via Wayland/AT-SPI2/`waypilot-core`), and `osmund-doctor-core` (`DoctorProbe`, `DoctorFixer`).

Migrated directly from `osmund-os/obuntu` while consuming the monorepo's single canonical copies of [`core/ui/quickshell/`](../../core/ui/quickshell) and [`core/themes/manifest.json`](../../core/themes/manifest.json) with zero duplication.

## Layout

| Path | Purpose |
| :--- | :--- |
| `crates/osmund-linux/` | Zero-unsafe Rust crate implementing shared `osmund-core`, `osmund-mcp`, and `osmund-doctor-core` traits for Ubuntu 26.04 LTS |
| `rust/waypilot-core/` | Zero-unsafe native Rust Wayland (`zwlr_virtual_pointer_v1`), pipelined AT-SPI2, PNG dHash/blackout, and Double-Escape emergency-stop accelerator |
| `overlay/` | Ubuntu 26.04 LTS system overlay: Hyprland configs, Btrfs/Snapper GRUB rollback (`41_obuntu_snapshots`), CE+ v3.3.1 hardening (AppArmor, auditd, sysctl, PQC, zero-telemetry APT pins), `migrate-apt-domain.sh`, community themes, CLI tools |
| `iso/` | Autoinstall, GRUB configs, Btrfs rollback layout (`btrfs-layout.sh`), and guided TUI/Wayland installer |
| `scripts/` | Debian package builder (`build-osmund-debs.sh`), signed multi-arch APT repo builder (`build-apt-repo.sh`), ISO builder (`build-iso.sh`), offline pool, overlay provisioner (`install-osmund-overlay.sh`), and security backports pipeline |
| `docker/` | Reproducible Ubuntu 26.04 LTS container builders (`Dockerfile.waypilot-core`, `Dockerfile.quickshell`) |
| `tests/` | Packaging, transitional-upgrade, APT domain migration, QML design-token/WCAG theme contrast, installer, and unit test suites |

## APT Package Migration (`obuntu-*` -> `osmund-*`)

`os/linux/scripts/build-osmund-debs.sh` produces 6 primary `osmund-*` packages plus 6 empty transitional `obuntu-*` packages (`Section: oldlibs`):

| Primary Package | Transitional Package | Upgrade Contract |
| :--- | :--- | :--- |
| `osmund-core` | `obuntu-core` | `Depends: osmund-core (= <ver>)`; primary declares `Provides:`/`Breaks:`/`Replaces:`; `postinst` runs `migrate-apt-domain.sh` (`https://obuntu.dev` -> `https://osmund.uk`) |
| `osmund-desktop` | `obuntu-desktop` | Packages `core/ui/quickshell/` + `core/themes/manifest.json` (`osmund-admiralty`, `osmund-dover-chalk`) directly with zero duplication |
| `osmund-security` | `obuntu-security` | CE+ v3.3.1 hardening, AppArmor profiles, zero-telemetry pins, unattended-upgrades for `osmund.uk` & `obuntu.dev` |
| `osmund-ai` | `obuntu-ai` | Local AI hub, 4-tier GGUF splitter, MCP server, `waypilot-core` dependency |
| `osmund-phone` | `obuntu-phone` | Optional opt-in phone companion (`Suggests` only on `osmund-workstation`) |
| `osmund-workstation` | `obuntu-workstation` | Full workstation metapackage (`core`, `desktop`, `security`, `ai`) |

## Local Verification

```bash
cargo test --manifest-path os/linux/Cargo.toml --all-targets
cargo run --manifest-path os/linux/rust/waypilot-core/Cargo.toml --locked -- self-test
python3 core/scripts/generate-themes.py --check
python3 os/linux/tests/test-osmund-packaging.py -v
bash os/linux/tests/test-domain-migration.sh
python3 os/linux/tests/test-qml-design-tokens.py
bash os/linux/tests/run-unit-tests.sh
```
