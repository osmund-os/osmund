# OSmund Linux (`os/linux`)
Ubuntu 26.04 LTS delta implementing `osmund-core` (`OsAdapter`, `ThemeTarget`, `SecurityAuditor`), `osmund-mcp` (`ComputerDriver` via Wayland/AT-SPI2/`waypilot-core`), and `osmund-doctor-core`.
Migrates `osmund-os/obuntu` packages (`obuntu-*` -> `osmund-*`) with Debian transitional packages (`Provides:/Replaces:/Breaks:` + dummy `obuntu-*`) for zero-breakage upgrades.

## Experimental Subprojects
- [`compositor-blood/`](compositor-blood/README.md) — Bloodlang (`v0.0.26`) Wayland compositor PoC (`osmund-wm-blood`) & head-to-head benchmark vs Hyprland 0.53.3 ([`BENCHMARK.md`](compositor-blood/BENCHMARK.md)).
