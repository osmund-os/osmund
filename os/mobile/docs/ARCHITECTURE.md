# OSmund Mobile Architecture

> **Design Principle:** One hardware-agnostic Rust & QML mobile core (`os/mobile/`) that runs cleanly on **any smartphone** — adapting automatically to the device's bootloader security model, SoC driver maturity, display physics, and payment attestation boundary without sacrificing [`TRUST.md`](../../TRUST.md) or user control.

---

## 1. Monorepo Trait Integration (`#![forbid(unsafe_code)]`)

`os/mobile/crates/osmund-mobile` implements the exact same shared traits from `core/crates/` used by `os/linux`, `os/windows`, and `os/headless`, with zero `unsafe` code and zero `dyn` dispatch on hot paths:

| Shared Crate | Trait / Contract | OSmund Mobile Implementation (`osmund-mobile`) |
| :--- | :--- | :--- |
| `osmund-core` | `OsAdapter` | `MobileAdapter` reports live device health, telemetry status (`telemetry_disabled = true`), idle RAM budget, and A/B slot / rootfs snapshots (`slot-a`, `slot-b`, `avf-rootfs`) |
| `osmund-core` | `ThemeTarget` | Applies canonical `OSMUND_ADMIRALTY` (`#040b1c`, OLED true-deep navy saving power on LTPO OLED panels) and `OSMUND_WHITE_CLIFFS` (`#f7f5f0`) across `osmund-shell` QML and `osmund-wm` |
| `osmund-core` | `SecurityAuditor` | Audits all 5 **Cyber Essentials Plus v3.3.1** controls adapted for mobile: default-deny VPN/nftables firewall, hardware FBE/LUKS2 disk encryption, vendor/OS security update status (including honest EOL advisories such as Pixel 6 Pro Oct 2026), zero telemetry, and isolated Payment/App sandboxes |
| `osmund-mcp` | `ComputerDriver` + `TakeoverGate` | `MobileTouchDriver` enforces `takeover_grace_ms = 2500`, instant physical **touch-yank override**, automatic **lock-screen pause**, and **hard NFC/payment screen block** (AI agents can never tap payment sheets or approve financial prompts) |
| `osmund-doctor-core` | `DoctorProbe` + `DoctorFixer` | `MobileDoctor` probes and auto-repairs stuck NFC polling while screen is locked, orphaned local AI weights consuming idle RAM, stale compositor HUD state, unlocked-bootloader/EOL advisories, and telemetry regressions |

---

## 2. Universal Device Abstraction Layer (Supporting Any Phone)

Hardcoding an OS to a single smartphone repeats the worst failure mode of mobile Linux. Instead, `os/mobile/` separates **device hardware truth** from **OS policy**:

```mermaid
flowchart TD
    Manifest["Device Profile TOML\n(google-raven, pixel-modern,\nqualcomm-fairphone5, pinephonepro,\nor generic-arm64-phone)"] --> Classifier["Device Classifier\n(osmund-mobile::device)"]
    Classifier --> TrackA["Track A: Hardened Relocked-AVB\n+ pKVM/AVF OSmund Linux"]
    Classifier --> TrackB["Track B: Pure Mainline Linux\n(osmund-wm + osmund-shell)"]
    Classifier --> TrackC["Track C: Halium / Treble Bridge\n(libhybris + Linux userspace)"]
    Classifier --> TrackD["Track D: Zero-Root Companion\n(Stock Locked + AVF/Sandboxed Linux)"]

    TrackA --> Core["Shared OSmund Mobile Core\n(osmund-core, osmund-mcp, osmund-doctor-core)"]
    TrackB --> Core
    TrackC --> Core
    TrackD --> Core

    Core --> Shell["osmund-shell (Qt6/QML Touch)\nAdmiralty / White Cliffs"]
    Core --> WM["osmund-wm (Mobile Compositor)\nLTPO VRR + Edge Gestures"]
    Core --> AI["OSmund Local AI\n0 MB Idle RAM / On-Demand NPU/CPU"]
    Core --> Pay["UK Payment Sandbox Policy\nZero Spoofing / NFC-on-Unlock"]
```

### Onboarding Any New Phone in 3 Minutes
1. Copy [`profiles/devices/generic-arm64-phone.toml`](../profiles/devices/generic-arm64-phone.toml) to `profiles/devices/<vendor>-<codename>.toml`.
2. Fill in the device's honest hardware facts: SoC family, RAM, display dimensions & VRR bounds, bootloader relock support (`avb_custom_key`), AVF/pKVM availability, mainline subsystem statuses, NFC controller, and vendor EOL date.
3. Run:
   ```bash
   cargo run --manifest-path os/mobile/Cargo.toml -- status --profile os/mobile/profiles/devices/<vendor>-<codename>.toml
   bash os/mobile/scripts/build-mobile-image.sh --profile os/mobile/profiles/devices/<vendor>-<codename>.toml --dry-run
   ```
   The classifier automatically selects the safest viable track (A/B/C/D), computes exact RAM/battery/AI budgets, generates tailored `osmund-wm` & `osmund-shell` configs, and outputs the exact UK contactless tap-to-pay options that work without spoofing.

---

## 3. OSmund Compositor (`osmund-wm` Mobile Mode) & Shell (`osmund-shell` QML Touch)

### `osmund-wm` Mobile Mode ([`compositor/osmund-wm-mobile.conf`](../compositor/osmund-wm-mobile.conf))
Inspired by the ergonomic clarity of Omarchy/Hyprland while engineered specifically for handheld touch physics and OLED power budgets:
- **Zero-Chrome Single-Pane & Split-Stack Tiling:** Apps default to full-bleed single-column stacks on portrait phones (`<= 600dp` logical width) and automatically unlock two-pane side-by-side tiling when rotated to landscape or plugged into an external USB-C DisplayPort monitor (**Convergent Desktop Mode**).
- **120Hz LTPO Dynamic VRR Policy:** Drops refresh rate to **10 Hz** on static reading/idle screens, ramps to **60 Hz** for video playback, and boosts to **120 Hz** only during active finger contact or inertial fling deceleration (modeled and unit-tested in [`shell/GesturePhysics.js`](../shell/GesturePhysics.js)).
- **Hardware-Agnostic Display Scaling:** Automatically computes integer/fractional Wayland scale (`3.0x` for 1440p like Pixel 6 Pro, `2.5x` for 1080p+, `2.0x` for 720p Linux-first phones) plus punch-hole/rounded-corner safe-area insets.
- **Deterministic Edge Gestures:**
  - Bottom-up short swipe → Home / App Dock
  - Bottom-up hold → Workspace Overview
  - Left/Right screen-edge inward swipe → Back
  - Top-right pull-down → Quick Privacy & Hardware Toggles (NFC, Mic, Camera, Tailscale, Theme)
  - Top-left pull-down → Calm Notification Shade

### `osmund-shell` QML Touch Profile ([`shell/MobileShell.qml`](../shell/MobileShell.qml))
- Consumes the exact 11 canonical tokens from [`core/themes/manifest.json`](../../core/themes/manifest.json) (`OSMUND_ADMIRALTY` dark navy `#040b1c` default for OLED power savings + `OSMUND_WHITE_CLIFFS` warm daylight `#f7f5f0` for outdoor readability).
- Reuses `core/ui/quickshell/` design language (`4px` spacing grid, `48dp` minimum WCAG/Apple/Android touch targets, Inter + JetBrains Mono typography).
- Includes [`PaymentSandboxCard.qml`](../shell/PaymentSandboxCard.qml) showing live NFC lock state (`Locked / Armed for 15s / Disabled`), active UK payment rail, and verified-boot posture with zero telemetry.

---

## 4. Zero-Bloat Power, RAM & Local AI Architecture

Mobile devices live or die on **idle RAM**, **wakeup rate**, and **deep-sleep (`s2idle` / `mem`) current draw**:

| Resource | Target Budget (Track A AVF VM) | Target Budget (Track B Native ARM64) | Enforcement Mechanism |
| :--- | :--- | :--- | :--- |
| **OSmund Linux Idle RAM** | `<= 260 MiB` (balloonable to `96 MiB` when backgrounded) | `<= 380 MiB` (full Wayland + QML shell + modem/network daemons) | `zram` (LZ4/zstd), `systemd-oomd`, zero Electron/Chromium background daemons |
| **Local OSmund AI Idle RAM** | **`0 MiB`** | **`0 MiB`** | Socket-activated on-demand runner (`osmund-ai-mobile`): unloads weights after `60s` idle timeout; runs quantized 1B–3B models (e.g. Q4_K_M) within thermal envelope (`<= 42°C` skin temp) |
| **Compositor Frame Budget** | `<= 8.33 ms` @ 120Hz (`<= 16.67 ms` @ 60Hz) | `<= 8.33 ms` @ 120Hz / `<= 16.67 ms` @ 60Hz | Damage-tracked repaints only; 0 FPS when screen static |
| **Cold Boot / Shell Ready** | `<= 1,800 ms` (AVF microVM warm resume `< 250 ms`) | `<= 6,500 ms` (systemd parallel boot to QML lockscreen) | Minimal initramfs, no bloated desktop services |
| **Overnight Deep Sleep** | `<= 0.7% / hour` (host AOSP Doze + suspended AVF VM) | `<= 1.2% / hour` (mainline `s2idle` / `mem`, target `<= 0.8%` on Qualcomm/optimized SoCs) | Zero polling timers; wake-on-interrupt only for modem/Tailscale |

---

## 5. Alignment with `TRUST.md` (Zero-Backdoor Charter)

1. **No Backdoors, No Play Integrity Spoofing:** We never inject leaked OEM keyboxes, Magisk hide layers, or attestation bypasses. Users get transparent, verifiable cryptography.
2. **Hardware-Backed Verified Boot Where Supported:** On `avb_custom_key` devices (Pixel 6–10, Fairphone, SHIFTphone), OSmund relocks the bootloader with the user's or project's audited AVB key so Titan M2 / StrongBox enforces tamper-evident boot.
3. **Zero Telemetry & Local-First AI:** No analytics, no mandatory cloud account, no background phoning home. Local AI wakes on demand and drops back to `0 MB` RAM when idle.
4. **Human-First MCP Guardrails:** `MobileTouchDriver` blocks AI input whenever the screen is locked, during NFC/payment flows, or immediately upon any physical touch gesture.
