# OSmund Unified System Design & Platform Standard

OSmund is **one platform** across **Linux**, **Windows**, and **Mobile** (and **Headless** for agent/server workloads). A person moving between an OSmund laptop, an OSmund Windows desktop, and an OSmund phone should immediately recognise the same visual language, the same controls, the same interaction grammar, and the same underlying core packages—never three unrelated products sharing a logo.

---

## 1. One Core Stack Across Every OS

| Layer | Single source of truth | Linux (`#212`) | Windows (`#208`) | Mobile (`#220`) |
|---|---|---|---|---|
| **Window manager / compositor** | `osmund-wm` (`osmund-os/osmund-wm`) | `osmund-wm` (Wayland) | `osmund-wm-win.exe` | `osmund-wm` (Wayland, replacing `sway`) |
| **Shell & UI runtime** | `osmund-shell` (`osmund-os/osmund-shell`) | `osmund-shell` | `osmund-shell.exe` | `osmund-shell` (`OSMUND_FORM=phone`) |
| **Shared QML & tokens** | `core/ui/quickshell/` & `core/themes/manifest.json` | Desktop form | Desktop form | Phone form (`Theme.phone`) |
| **File manager** | `flea` (`osmund-os/flea`) | `flea` | `flea` | `/usr/lib/osmund/flea` + `osmund-files` |
| **Core Rust traits & paths** | `core/crates/osmund-core` | `~/.config/osmund` | `~/.config/osmund` | `~/.config/osmund` |
| **Remote dev & P2P sharing** | `osmund-headless dev` + Taildrop | Host & client | Host & client | Client & Taildrop |

No OS thread should introduce a parallel window manager, shell runtime, file manager, or config path outside this table.

---

## 2. One Visual Language & Token System

Every surface on Linux, Windows, Mobile, and Web draws from `core/themes/manifest.json` and `core/ui/quickshell/theme/Theme.qml`:

- **Default themes:** `osmund-admiralty` (dark — Abyssal Navy `#040b1c`, surface `#06132e`, St. George Scarlet `#c8102e`, Royal Navy `#012169`) and `osmund-dover-chalk` (light — warm chalk `#f7f5f0`, surface `#efece4`, Channel navy ink `#0d1b2a`). All shared themes hot-reload from `~/.config/osmund/current/shell.json`.
- **Surfaces & depth:** Frosted Liquid Glass (`GlassRim`, `Theme.panelBg`, `Theme.panelRadius(...)`) with crisp 1 px semantic borders (`Theme.c.border`), consistent corner radii, and `DisplaySafeArea` support for damaged or notched screens.
- **Typography & iconography:** Same primary sans and monospace font scales (`Theme.font`, `Theme.mono`, `Theme.textXs`–`Theme.textLg`) and `Glyph.qml` icons across every OS.
- **Accessibility & motion:** Shared `FocusRing`, screen-reader `Accessible.role` / `Accessible.name`, contrast-safe semantic colours (`Theme.greenText`, `Theme.yellowText`, `Theme.redText`), and `Theme.reduceMotion` honoured everywhere.
- **Form-factor adaptation, not redesign:** `OSMUND_FORM=phone` (`Theme.phone`) adapts spacing, hit targets (minimum 48 dp), and full-width sheets without changing colour semantics, typography hierarchy, or iconography.

---

## 3. One Shared Component Library (No Parallel Forks)

- Build UI from `core/ui/quickshell/controls/` (`ObButton`, `ObChip`, `ObField`, `ObRow`, `ObSection`, `ObSlider`, `ObState`, `ObToggle`, `GlassRim`, `RichMessage`, `FixFlow`, `PinPad`, `DisplaySafeArea`).
- **Consolidate duplicate phone widgets:** Where `Phone*` controls duplicate desktop `Ob*` controls (`PhoneSwitch` vs `ObToggle`, `PhoneSlider` vs `ObSlider`, `PhoneEntry` vs `ObField`, `PhoneRich` vs `RichMessage`, `PhoneRowList` vs `ObRow`), converge them into responsive shared controls driven by `Theme.phone` so visual fixes and accessibility improvements land on every OS at once.
- **Consistent interaction grammar & shared functionality:**
  - **Same functionality everywhere:** Choosing a different OS or layout mode never removes features. Every OS shares the same Settings capabilities, Quick Panel / Control Centre controls, AI consent & "Let AI fix it" flow (`FixFlow`), Flea file engine, and Tailscale P2P sharing / remote dev (`osmund-headless dev`).
  - **Layout Mode (including Flea):** Driven by `core/layouts/` and `core/crates/osmund-core/src/layout.rs` (`flea_layout` is now an active cross-platform contract, no longer a reserved no-op):
    - **Desktop layout modes:** `osmund` (default), `macos` (Apple — top menu bar, bottom dock, left traffic-light controls, Finder-style Flea), `windows-11` (Windows — bottom centred taskbar, Start menu, right window controls, Explorer-style Flea), plus `ubuntu` and `omarchy`.
    - **Mobile layout modes:** `osmund` (default), `ios` (Apple — bottom pill/gestures, iOS Control Centre & Files-style Flea), and `android` (Android — 3-button or gesture nav, Android shade & Files-style Flea).
    - **Flea (`osmund-os/flea` & Mobile Files):** Honours the active layout mode (`flea_layout`) across desktop and mobile — adapting toolbar, sidebar, breadcrumb/column view, window controls, and touch chrome for OSmund, Apple (Finder / iOS Files), Windows (Explorer), and Android while keeping the exact same Flea backend and full feature set.

---

## 4. OSmund Mobile: Taking On iOS & Android — Faster and Lighter

OSmund Mobile is not a demo shell. Its goal is to **match the everyday functionality of iOS and Android** while being **visibly faster, leaner, and free of bloat**, just as OSmund Linux and OSmund Windows strip away desktop overhead.

### Everyday feature parity
- **Core communications:** Reliable cellular calls, voicemail, SMS/MMS, Contacts, and clear loudspeaker/earpiece audio.
- **Camera & media:** Fast cold-start Camera with flagship full-bleed UI (clean viewfinder with opt-in grid/level, minimal translucent top-right status icons, floating frosted-glass `.5 / 1× / 2 / 4` zoom pill + 4-dot expandable quick-controls bar above the shutter, circular gallery thumbnail / solid white shutter / front-rear flip row, and `PORTRAIT | PHOTO | VIDEO | MORE` with a frosted-glass 4×3 mode grid & customisable pins) backed by full multi-sensor hardware (all front and rear cameras), Photos gallery, media controls, and Bluetooth audio/peripherals.
- **Daily essentials:** Files (powered live by `flea`), Browser, Clock/Alarms/Timers, Calendar, Notes, Weather, Calculator, Maps/Location.
- **System & security:** Fingerprint/biometric unlock, secure PAM lock screen, NFC & Tap-to-Pay, Wi-Fi/5G/Hotspot, rich Notifications & Quick Shade, Voice dictation & assistant, signed A/B OTA updates & encrypted backup.
- **App compatibility & continuity:** Sandboxed Android app support where needed for third-party apps, plus native continuity with OSmund Linux and Windows (Taildrop file sharing, remote sandboxed project development via `osmund-headless dev`, and AI Hub link).

### Speed & lightweight budgets (hard targets)
| Metric | Target |
|---|---|
| Cold boot to usable lock screen | **< 12 s** |
| Compositor + shell idle RAM (`osmund-wm` + `osmund-shell`) | **< 150 MB** |
| Native core app cold launch | **< 250 ms** |
| Touch, scroll & swipe frame pacing | **Locked 60 / 120 Hz** (hardware GPU accelerated, zero jank) |
| Standby battery drain (screen off) | **< 1% / hour** (`Theme.awake` zero-polling while asleep) |
| Background ad, tracking & telemetry daemons | **0** |

---

## 5. Verification & Enforcement

- Every platform tracks its convergence openly: Linux ([`#212`](https://github.com/osmund-os/osmund/issues/212)), Windows ([`#208`](https://github.com/osmund-os/osmund/issues/208)), and Mobile ([`#220`](https://github.com/osmund-os/osmund/issues/220)).
- Design token compliance (`os/linux/tests/test-qml-design-tokens.py`) and theme manifest checks (`theme-manifest-check`) apply across all shared QML.
- Visual parity is proven with side-by-side screenshots in dark (`osmund-admiralty`) and light (`osmund-dover-chalk`) themes at 100%, 125%, and 150% scaling on desktop, and real-screen/offscreen captures on Mobile.
