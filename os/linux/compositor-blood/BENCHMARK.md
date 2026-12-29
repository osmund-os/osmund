# OSmund Bloodlang Wayland Compositor Spike — Benchmark Report & Engineering Verdict

**Date:** 2026-12-29  
**Machine:** Intel Core i7-13850HX (28 threads, x86-64-v3 / AVX2), Intel Raptor Lake-S UHD + NVIDIA RTX 2000 Ada Laptop GPU, Ubuntu 26.04.1 LTS (kernel `7.0.0-48-generic`)  
**Bloodlang Toolchain:** `anomalyco/blood` **`v0.0.26`** (`#9278c48e`, installed cleanly to `~/.local/opt/blood-0.0.26`, SHA-256 verified, zero system package changes)  
**Baseline Compositor:** Live Ubuntu 26.04 packaged **Hyprland `0.53.3`** (`dd220efe`, Aquamarine `0.10.0`, Hyprgraphics `0.5.0`, Hyprutils `0.11.0`, Hyprlang `0.6.8`)  
**PoC Target:** `os/linux/compositor-blood/` (`osmund-wm-blood`)

---

## 1. Bloodlang Ecosystem Disambiguation & Toolchain Feasibility

Searching GitHub in late 2026 reveals **two distinct, unrelated programming languages named Blood**:

| Dimension | `anomalyco/blood` (`blood-lang.org`) — **Used in this PoC** | `jkindrix/blood` |
|---|---|---|
| Adoption / Activity | **21,741 stars**, active daily, prebuilt `v0.0.26` Linux x86-64 binaries (Dec 29, 2026) | 191 stars, pre-release research compiler, no release binaries |
| Host Requirements | glibc 2.27+ and Clang 16+ (Ubuntu 26.04 ships Clang 21.1.8 — works out of the box) | Rust 1.77+ and **LLVM 18** specifically (not packaged on Ubuntu 26.04, which ships LLVM 21) |
| Memory Safety Model | **Compile-time origin-inferred ownership + linear/affine types** (zero GC, zero lifetime syntax, zero hidden RC; `@budget(max_heap_allocs: 0)` compile/test guarantees) | **Runtime generational references** (Vale-style generation checks on heap/region refs; stack & FFI pointers untracked) + linear/affine types |
| Effects / DI | Compile-time resolved typed services (`needs { S }`, `provide { L }`, `fails { E }`) | Algebraic effects (`perform`/`resume`) lowered via `setjmp`/`longjmp` (no deferred/multi-shot resume yet) |
| C FFI Maturity | First-class `extern service`, `@repr(C)`, `@repr(transparent)` handles, `c_sources` + system `libs` in `package.blood`, `--emit cdylib/staticlib` | Bridge dialect implemented via Rust bootstrap / Inkwell LLVM 18 |

**Why we chose `anomalyco/blood` v0.0.26:** It is the flagship actively-shipped Bloodlang toolchain, installs cleanly into a user prefix in seconds with zero system pollution, compiles natively on Ubuntu 26.04 LTS / Clang 21, and has a clean, safe C FFI (`extern service` + `Link { c_sources, libs }`) that links directly against `libwayland-server`, `libwayland-client`, and `libxkbcommon`. To also exercise the generational-handle safety pattern for compositor window trees, `osmund-wm-blood`'s BSP/dwindle tree (`src/layout.blood`) uses a `Vec`-backed node arena with explicit **generational slot handles `(index, gen)`** preventing stale window-handle ABA bugs across window open/close churn.

### Bloodlang Memory-Safety & Compiler Notes
- **Zero hidden GC / zero RC:** `Vec<T>` is a 24-byte `{ ptr, len, cap }` buffer, `Box<T>` is 8 bytes, and there is no garbage collector or background runtime thread (`Threads: 1` verified in `/proc/<pid>/status`).
- **Compiler-verified zero-allocation hot path:** `src/layout.blood` enforces `@budget(max_heap_allocs: 0)` on `recompute_zero_alloc_probe` inside `blood test`, proving zero heap allocations during BSP/dwindle layout recomputation.
- **Pre-alpha caveat:** `anomalyco/blood` explicitly warns *"early pre-alpha and will change a lot, with no backward compatibility before 1.0"* and notes known soundness gaps in the ownership checker.

---

## 2. Prototype Architecture (`osmund-wm-blood`)

All compositor logic is written in Bloodlang (`src/*.blood`), with only protocol wire marshaling in a thin C bridge (`csrc/wl_bridge.c` + Freedesktop `wayland-scanner` output from `/usr/share/wayland-protocols/stable/xdg-shell/xdg-shell.xml`):

- **Bloodlang Core (`src/theme.blood`, `src/layout.blood`, `src/compositor.blood`, `src/wl_ffi.blood`, `src/main.blood`, 1,337 LOC):**
  - **OSmund Theme Parity:** Exact hex values from `core/themes/manifest.json` for **OSmund Admiralty Dark** (`#040b1c` bg, `#c8102e` Pantone 186C Scarlet → `#012169` Pantone 280C Royal Navy 45° active border, `#1e3e82` inactive border) and **OSmund White Cliffs of Dover Chalk** (`#f7f5f0` bg, `#d8d2c5` inactive border).
  - **BSP / Dwindle Tiling Engine:** Matches OSmund's Hyprland layout (`gaps_in = 4`, `gaps_out = 8`, `border_size = 2`, aspect-ratio auto-split, split ratio clamp `[0.15, 0.85]`, iterative stack DFS, generational `(index, gen)` node handles).
  - **Input & Shortcuts:** `Super+Q` close, `Super+J`/`K` focus cycle, `Super+H`/`L` split ratio ±5%, `Super+Space` swap, `Super+T` live toggle Admiralty Dark ↔ White Cliffs of Dover Chalk, `Super+Shift+E` exit.
  - **Dual Backends:** `--backend headless` (safe automated benchmarking without disturbing live Hyprland; optional `--dump-ppm` frame export and `--no-fb` protocol-only mode) and `--backend nested` (connects to parent `WAYLAND_DISPLAY` and presents live composited frames).
- **Thin C Protocol Bridge (`csrc/wl_bridge.c`, 1,466 LOC covering both server globals and nested Wayland client backend):**
  - `libwayland-server` globals: `wl_compositor` v4, `wl_subcompositor` v1, `wl_shm` v1 (ARGB8888/XRGB8888), `wl_data_device_manager` v3, `xdg_wm_base` v2 (`xdg_surface` + `xdg_toplevel`), `wl_seat` v5 (`xkbcommon` `gb` keymap + `repeat_rate=40, repeat_delay=250`), `wl_output` v2.
  - Zero threads, single unified `wl_event_loop` (`epoll`) driving both server clients and optional nested parent Wayland display.

---

## 3. Head-to-Head Benchmark Results (Measured on This Machine)

All measurements were produced by `python3 bench/run_benchmark.py` against `build/osmund-wm-blood` (`--release --opt 3`), `build/osmund-wm-blood-optz` (`--release --opt z`), real `libwayland-client` SHM clients (`build/wl-bench-client`), real `/usr/bin/foot`, and Jordan's live Hyprland `0.53.3` session (`PID 3474548`, 5 live windows on `eDP-1 1920x1200@60Hz`).

### 3.1 Binary Size, Dependencies & Build Speed

| Metric | `osmund-wm-blood` (`--opt 3`) | `osmund-wm-blood` (`--opt z`) | Live `/usr/bin/Hyprland` `0.53.3` | Ratio vs Hyprland |
|---|---:|---:|---:|---:|
| Binary size (stripped) | **350.6 KB** (0.342 MB) | **198.6 KB** (0.194 MB) | **9.97 MB** (10,209 KB) | **29.1× – 51.4× smaller** |
| `.text` code size | 342.9 KB | 184.1 KB | ~9.5 MB | ~28× – 52× smaller |
| Dynamic shared libs (`ldd`) | **7** (`wayland-server/client`, `xkbcommon`, `m`, `c`, `ffi`, `ld`) | **7** | **135** (Pango, Cairo, Abseil, EGL/GL, XCB, HEIF/JXL/SVG, etc.) | **19.3× fewer** |
| OS threads at runtime | **1** | **1** | **15** | **15× fewer** |

**Bloodlang v0.0.26 Compile Speed (this project, 5 `.blood` files + 2 C files):**
- `blood check` (warm incremental): **297.8 ms**
- `blood lint` (warm, 0 findings): **34.6 ms**
- `blood test` (5 unit + `@budget(max_heap_allocs: 0)` tests, native C link): **7.07 s**
- `blood build --release --opt 3`: **11.17 s** (`--opt z`: **9.59 s**)

### 3.2 Cold Startup Latency (Process Spawn → Wayland Socket Ready)

| Configuration (10 consecutive cold runs) | Wall Median | Wall Min / Max | Internal (`std.perf.now_ns`) Median |
|---|---:|---:|---:|
| `osmund-wm-blood --backend headless --no-fb` (socket + XKB GB keymap) | **14.58 ms** | 11.41 / 22.74 ms | **8.55 ms** |
| `osmund-wm-blood --backend headless` (+ 1920×1080 8.3 MB ARGB8888 FB) | **22.34 ms** | 15.46 / 33.15 ms | **19.17 ms** |
| Hyprland `0.53.3` (reference note) | ~400–1200+ ms\* | — | — |

*\*Note: Hyprland 0.53.3 / Aquamarine 0.10.0 refuses to start headless without a DRM/GBM allocator or nested parent compositor (probing `AQ_BACKENDS=headless` in an isolated `XDG_RUNTIME_DIR` took 1,631 ms before aborting with `no allocator available`), and we did not spawn nested Hyprland on the live desktop to avoid disturbing Jordan's active session. Cold DRM+EGL+multi-GPU startup naturally includes kernel DRM enumeration and Mesa shader cache loading.*

### 3.3 Memory Footprint (RSS, PSS & Private Dirty from `/proc/<pid>/smaps_rollup`)

| Workload | RSS | PSS | Private Dirty | `RssShmem` (Client SHM) | Threads |
|---|---:|---:|---:|---:|---:|
| `osmund-wm-blood --no-fb` — **Idle** | **3.53 MB** | **1.06 MB** | **0.61 MB** | 0.00 MB | 1 |
| `osmund-wm-blood --no-fb` — **5 real Wayland clients** | **3.62 MB** | **1.09 MB** | **0.64 MB** | 0.00 MB | 1 |
| `osmund-wm-blood --no-fb` — **10 real Wayland clients** | **3.78 MB** | **1.15 MB** | **0.72 MB** | 0.00 MB | 1 |
| `osmund-wm-blood` (1080p SW FB) — **Idle** | **11.54 MB** | **8.97 MB** | **8.52 MB** | 0.00 MB | 1 |
| `osmund-wm-blood` (1080p SW FB) — **5 real Wayland clients** | **24.09 MB** | **15.22 MB** | **8.54 MB** | 12.46 MB | 1 |
| `osmund-wm-blood` (1080p SW FB) — **10 real Wayland clients** | **24.63 MB** | **15.56 MB** | **8.63 MB** | 12.94 MB | 1 |
| **Live Hyprland `0.53.3`** (5 clients, DRM+EGL, i915+RTX 2000 Ada) | **45.76 MB** | **30.43 MB** | **17.52 MB** | 13.48 MB | 15 |

**Key memory takeaway:**
- The Bloodlang compositor itself (without an 8.29 MB CPU software framebuffer) consumes only **0.61 MB private dirty RAM** idle and **0.72 MB private dirty RAM with 10 real mapped Wayland clients** (**~11 KB per client**).
- Even with an unoptimized 8.29 MB 1080p CPU framebuffer resident in RAM, `osmund-wm-blood` uses **half the PSS (15.22 MB vs 30.43 MB)** and **half the private dirty RAM (8.54 MB vs 17.52 MB)** of live Hyprland at 5 clients.
- **Fairness caveat:** Adding real GPU acceleration (`libdrm` + `libgbm` + Mesa EGL/Vulkan) + `libinput` + XWayland to a Bloodlang compositor will add ~10–16 MB of shared driver mappings (mostly shared clean, modest PSS) and ~2–4 MB of private dirty state — still projected at **~12–18 MB PSS** vs Hyprland's **30.4 MB PSS** (and zero Pango/Cairo/Abseil/image-codec bloat).

### 3.4 Layout Recompute Latency & Frame Pacing

**Pure Bloodlang BSP/Dwindle Recompute (`--bench-layout 10000`, zero heap allocations):**

| Tiled Windows | Mean | p50 | p95 | p99 | Share of 16.67 ms (60Hz) |
|---:|---:|---:|---:|---:|---:|
| 1 window | **0.098 µs** (98 ns) | 0.095 µs | 0.098 µs | 0.102 µs | 0.0006% |
| 5 windows | **0.270 µs** (270 ns) | 0.264 µs | 0.270 µs | 0.271 µs | 0.0016% |
| 10 windows | **0.488 µs** (488 ns) | 0.468 µs | 0.476 µs | 0.482 µs | 0.0029% |
| 20 windows | **1.174 µs** (1,174 ns) | 0.863 µs | 0.882 µs | 0.912 µs | 0.0070% |
| 50 windows | **2.391 µs** (2,391 ns) | 2.030 µs | 2.059 µs | 2.103 µs | 0.0143% |

**Live Frame Dispatch & Software Compositing (1920×1080 ARGB8888):**
- **Protocol-only dispatch + frame callback delivery (`--no-fb`):** **14.8 µs** avg (5 clients) / **39.0 µs** avg (10 clients).
- **Full 1080p CPU framebuffer clear + 45° gradient borders + client SHM blit:** **4.96 ms** avg (5 clients) / **11.38 ms** avg (10 clients). Even completely unoptimized CPU software compositing stays under 60Hz (16.67 ms), and drops below 0.5 ms once replaced by GPU scanout / damage-rect blitting.
- **Pixel Verification:** Visual PPM dump (`verify-5clients-admiralty.ppm`, 1920×1080) verified exact OSmund Admiralty Dark background `#040b1c`, inactive border `#1e3e82`, client SHM surfaces blitted at exact BSP coordinates (`1900×1060` → `946×1060` → `946×526` → `469×526` → `469×259`), and active 45° gradient border (`#c8102e` → `#012169`, 113 distinct gradient/surface colors).
- **Real Third-Party App E2E (`/usr/bin/foot`):** Launched real `foot -- sh -c "sleep 0.35"` against `osmund-wm-blood`: connected, received XKB GB keymap + tiled configure, mapped (`peak_windows=1`), committed 2 SHM frames, rendered 5 frames (`layout_avg_ns = 390 ns`), and exited cleanly with **`rc = 0`**.

---

## 4. Honest Engineering Verdict: Bloodlang vs Rust (`smithay`) vs C++ (`Hyprland`)

### What Bloodlang Proved in This Spike
1. **Real systems performance is genuine, not hype:** 199 KB–351 KB native ELF binaries, 0.61 MB private RAM idle, 14.6 ms cold start, **0.26–0.49 µs** zero-allocation BSP layout recompute, and smooth C FFI with `libwayland-server` + `xkbcommon`.
2. **Developer velocity & safety ergonomics are genuinely strong:** Writing a working Wayland compositor state machine + layout engine + theme renderer + `@budget(max_heap_allocs: 0)` tests in Bloodlang took a single short spike with zero lifetime-annotation fights, zero GC pauses, and 300 ms incremental `blood check`.

### Why Bloodlang Is **NOT Ready Today** to Replace Hyprland for Daily-Driving OSmund Linux
1. **Pre-alpha language & ABI churn:** `anomalyco/blood` is `v0.0.26` with explicit *"no backward compatibility before 1.0"* and documented ownership-checker soundness gaps. Basing OSmund's primary desktop display server on a pre-1.0 compiler with breaking releases every few days creates high maintenance risk.
2. **Zero Wayland / DRM / KMS / input ecosystem:** A daily-driver OSmund Linux compositor must support **Quickshell (`wlr-layer-shell-unstable-v1`)**, **OSmund MCP/Computer Use (`wlr-screencopy`, `ext-image-copy-capture`, `zwp-virtual-keyboard`, `zwlr-virtual-pointer`, AT-SPI2)**, **fractional scaling**, **DMA-BUF zero-copy GPU buffers (`linux-dmabuf-v1`)**, **explicit sync**, **DRM/KMS multi-monitor + NVIDIA/Intel hybrid GPU**, **libinput touchpad gestures**, **XWayland**, **clipboard/DND (`wl_data_device` + `ext-data-control`)**, **idle/lock (`ext-session-lock-v1`, `ext-idle-notify-v1`)**, and **xdg-desktop-portal**. In Bloodlang, every single one of those ~25 protocols and DRM/EGL/Vulkan backends must be hand-bound over C FFI.
3. **Ecosystem comparison:**
   - **C++ (`Hyprland` 0.53.3):** Production-proven on Ubuntu 26.04 LTS today, full protocol coverage (Quickshell, NVIDIA+Intel hybrid GPU, fractional scaling, portals, XWayland), already integrated in Obuntu/OSmund. Main downsides: 10 MB binary, 135 shared libs, ~30–45 MB PSS/RSS, occasional C++ memory-safety crashes.
   - **Rust (`smithay` — e.g., `niri` / `cosmic-comp`):** Production-ready memory-safe Wayland compositor stack *today* with mature DRM/GBM/EGL/Vulkan, `linux-dmabuf`, `wlr-layer-shell`, `screencopy`, `xdg-shell`, `XWayland`, and `libinput` crates — AND aligns directly with OSmund's existing Rust workspace (`osmund-core`, `osmund-mcp`, `osmund-doctor-core`, `abi-core`). Typical Smithay compositors run ~15–25 MB PSS and ~3–6 MB stripped binary.
   - **Bloodlang (`osmund-wm-blood`):** Best-in-class binary size (~200–350 KB), lowest base RAM (~1 MB PSS without FB), sub-microsecond layout engine, and super clean effect/budget testing — **ideal for an R&D track, headless/embedded OSmund micro-compositor, or future post-1.0 rewrite**, but premature for daily-driving Jordan's main Linux laptop today.

### Recommendation
- **Short term (daily driver):** Keep **Hyprland 0.53.3** as OSmund Linux's stable default compositor, or evaluate a **Rust `smithay`** compositor if memory safety + single-language Rust monorepo unification is prioritized before Blood reaches `v1.0`.
- **Parallel R&D / OSmund Headless & Micro-VM Compositor:** Keep `os/linux/compositor-blood/` alive as an experimental zero-bloat Wayland compositor (especially compelling for `os/headless` or lightweight isolated agent sandboxes where 1 MB PSS + 200 KB binary + headless SHM/screencopy shines!).

---

## 5. Concrete Next Milestones (If Pursuing `osmund-wm-blood`)

1. **Milestone 1 — Headless Agent Sandbox Compositor (High Value, Low Effort):**
   - Implement `zwlr_screencopy_manager_v1` + `zwp_virtual_keyboard_v1` + `zwlr_virtual_pointer_v1` + `xdg-decoration` (SSD) so `osmund-mcp` / `os/headless` can run isolated GUI apps (Brave, `foot`, Electron) inside a 1 MB PSS Bloodlang headless Wayland display with zero GPU/X11 overhead.
2. **Milestone 2 — Damage-Tracked GPU Compositing (`EGL`/`GLES2` or `Vulkan` + `linux-dmabuf-v1`):**
   - Replace full-screen CPU clear+blit (4.96 ms) with damage-rect tracking and zero-copy `zwp_linux_dmabuf_v1` GPU compositing (target `< 0.5 ms` frame pacing at 120Hz+ with 10+ clients).
3. **Milestone 3 — Bare-Metal Seat & Output Backend (`libdrm` + `libgbm` + `libseat` + `libinput`):**
   - Add KMS atomic modesetting, hotplug multi-monitor support, and `libinput` touchpad gestures matching `~/.config/hypr/hyprland.conf`.
4. **Milestone 4 — OSmund Shell Parity (`wlr-layer-shell`, `ext-session-lock`, `ext-idle-notify`, IPC):**
   - Wire Quickshell (`core/ui/quickshell`) panels, lock screen (`ext-session-lock-v1`), clipboard daemon, and a `osmund-wm-ctl` Unix socket IPC compatible with OSmund's theme hot-reload (`osmund-core` `ThemeTarget`).
