# `osmund-wm-blood` — OSmund Wayland Compositor Prototype in Bloodlang

Experimental zero-GC, minimal tiling Wayland compositor prototype written in **Bloodlang** (`anomalyco/blood` v0.0.26) for Ubuntu 26.04 LTS, matching OSmund's Hyprland feel (**BSP/dwindle** tiling, **OSmund Admiralty Dark** & **White Cliffs of Dover Chalk** 45° active gradient borders, XKB `gb` keymap, and Hyprland-style `Super` keybindings).

See **[BENCHMARK.md](BENCHMARK.md)** for full head-to-head benchmark data against live Hyprland 0.53.3, Bloodlang ecosystem disambiguation (`anomalyco/blood` vs `jkindrix/blood`), and the engineering verdict.

## Headline Numbers (Ubuntu 26.04 LTS, i7-13850HX)

| Metric | `osmund-wm-blood` | Live Hyprland `0.53.3` |
|---|---:|---:|
| Stripped binary size (`--opt z` / `--opt 3`) | **198.6 KB** / **350.6 KB** | 9.97 MB |
| Shared library deps (`ldd`) | **7** | 135 |
| Cold startup to Wayland socket (`--no-fb` / 1080p FB) | **14.58 ms** / **22.34 ms** | ~400–1200+ ms |
| Idle memory (`--no-fb` / 1080p SW FB) | **1.06 MB** / **8.97 MB** PSS (0.61 / 8.52 MB private dirty) | 30.43 MB PSS (17.52 MB private dirty, 5 clients) |
| 10 real Wayland clients (`--no-fb` / 1080p SW FB) | **1.15 MB** / **15.56 MB** PSS (0.72 / 8.63 MB private dirty) | — |
| BSP/dwindle layout recompute (5 / 10 windows, zero-alloc) | **0.264 µs** / **0.468 µs** (p50) | — |
| Real `/usr/bin/foot` terminal E2E | **Pass (`rc = 0`, 0.39 µs layout)** | Pass |

## Layout

```text
os/linux/compositor-blood/
├── package.blood           # Bloodlang manifest + Linux FFI link to libwayland/xkbcommon
├── Makefile                # Protocol codegen (wayland-scanner), check, lint, test, build, bench
├── BENCHMARK.md            # Full benchmark report, caveats, and engineering verdict
├── csrc/
│   ├── wl_bridge.h         # Flat C ABI between libwayland-server/client and Bloodlang
│   └── wl_bridge.c         # Wire-only Wayland protocol bridge (headless + nested backends)
├── src/
│   ├── theme.blood         # Admiralty Dark & Dover Chalk palettes + integer 45-deg gradient
│   ├── layout.blood        # BSP/dwindle tree (generational slot handles, zero-alloc recompute)
│   ├── compositor.blood    # State machine, Super keybinds, ARGB8888 border/surface compositor
│   ├── wl_ffi.blood        # Bloodlang extern service WaylandBridge bindings
│   └── main.blood          # CLI, epoll event loop, layout microbench, JSON telemetry
└── bench/
    ├── wl_bench_client.c   # Real libwayland-client + xdg_shell + wl_shm benchmark client
    └── run_benchmark.py    # Head-to-head benchmark suite (isolated temp XDG_RUNTIME_DIR)
```

## Prerequisites

- Ubuntu 26.04 LTS packages (already installed on OSmund dev hosts): `clang`, `wayland-scanner`, `wayland-protocols`, `libwayland-dev`, `libxkbcommon-dev`
- Bloodlang `v0.0.26` (`anomalyco/blood`, installed into a clean user prefix such as `~/.local/opt/blood-0.0.26` or `~/.blood/bin`)

## Build, Test & Run

```bash
cd os/linux/compositor-blood

# Generate xdg-shell C protocol headers, typecheck, lint, unit-test (incl. @budget zero-alloc), and build
make check lint test build build-optz client

# Run the reproducible head-to-head benchmark suite (safe: uses isolated temp XDG_RUNTIME_DIR)
make bench

# Run pure Bloodlang BSP/dwindle layout microbenchmark (10,000 iterations)
./build/osmund-wm-blood --bench-layout 10000

# Run safely in headless mode (does not touch your live Hyprland desktop)
./build/osmund-wm-blood --backend headless --theme admiralty --stats-json

# Run interactively nested inside an existing Wayland desktop (e.g., Hyprland)
./build/osmund-wm-blood --backend nested --width 1280 --height 800 --theme admiralty
# Then point any Wayland client at the printed socket, e.g.:
# WAYLAND_DISPLAY=wayland-1 foot
```

## Keybindings (Nested / Seat Mode)

| Shortcut | Action |
|---|---|
| `Super + Q` | Close focused tiled window (`xdg_toplevel_send_close`) |
| `Super + J` / `Super + K` | Cycle focus next / previous in BSP tree |
| `Super + H` / `Super + L` | Shrink / grow split ratio by 5% (clamped `[15%, 85%]`) |
| `Super + Space` | Swap focused window with next tiled slot |
| `Super + T` | Live-toggle **OSmund Admiralty Dark** ↔ **White Cliffs of Dover Chalk** |
| `Super + Shift + E` | Exit compositor cleanly |
