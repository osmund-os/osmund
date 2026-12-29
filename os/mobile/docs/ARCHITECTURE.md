# OSmund Mobile Architecture (Native Linux First)

> **Design Principle:** **Native Linux is always the host OS** — never base Android. One hardware-agnostic `#![forbid(unsafe_code)]` Rust & QML mobile core (`os/mobile/`) supports **any smartphone** via pure mainline Linux (`native-mainline`) or a thin vendor-kernel Halium HAL bridge (`native-halium`), isolating legacy Android apps inside an inverted, frozen zero-trust sandbox (`osmund-android-sandbox`).

---

## 1. Monorepo Trait Integration (`#![forbid(unsafe_code)]`)

`os/mobile/crates/osmund-mobile` implements the exact shared traits from `core/crates/` used by `os/linux`, `os/windows`, and `os/headless`, with zero `unsafe` code and zero `dyn` dispatch on hot paths:

| Shared Crate | Trait / Contract | OSmund Mobile Implementation (`osmund-mobile`) |
| :--- | :--- | :--- |
| `osmund-core` | `OsAdapter` | `MobileAdapter` reports Native Linux host health, telemetry status (`telemetry_disabled = true`), idle RAM budget, and Btrfs / A-B slot snapshots (`btrfs-native-mainline-*`, `btrfs-native-halium-*`) |
| `osmund-core` | `ThemeTarget` | Applies canonical `OSMUND_ADMIRALTY` (`#040b1c`, OLED deep-navy power savings) and `OSMUND_WHITE_CLIFFS` (`#f7f5f0`) across `osmund-shell` QML and `osmund-wm` |
| `osmund-core` | `SecurityAuditor` | Audits all 5 **Cyber Essentials Plus v3.3.1** controls: default-deny `nftables` + isolated Android sandbox netns, LUKS2/FBE encryption, kernel/vendor EOL advisories, zero telemetry, and strict zero-trust sandbox enforcement (forbidding host `/home` mounts, privileged GMS, and Play Integrity spoofing) |
| `osmund-mcp` | `ComputerDriver` + `TakeoverGate` | `MobileTouchDriver` enforces `takeover_grace_ms = 2500`, physical **touch-yank override**, **lock-screen pause**, and **hard payment/banking UI isolation** |
| `osmund-doctor-core` | `DoctorProbe` + `DoctorFixer` | `MobileDoctor` detects and repairs stuck NFC while locked, idle local AI RAM leaks (`> 0 MiB`), stale HUD state, telemetry regressions, and vendor EOL advisories |

---

## 2. Native-Linux-First Stack + Inverted Android Sandbox

```mermaid
flowchart TD
    Profile["Declarative Device Profile TOML\n(google-raven, qualcomm-fairphone5,\nlinux-first-pinephonepro, google-pixel-modern,\nor generic-arm64-phone)"] --> Classifier["Universal Device Classifier\n(Native Linux Preferred)"]

    Classifier --> T1["Track 1 (Primary): native-mainline\nPure Mainline Linux ARM64 Kernel"]
    Classifier --> T2["Track 2 (Universal Bridge): native-halium\nNative Linux Userspace + Thin Halium HAL"]
    Classifier --> T3["Track 3 (Temporary Only): transitional-avb\nCustom-AVB Bridge while SoC drivers WIP"]
    Classifier --> T4["Track 4 (Locked OEM Only): companion-locked\nStock Locked + AVF Linux"]

    T1 --> Host["Native OSmund Mobile Linux Host\n• osmund-wm (Wayland 10-120Hz LTPO VRR)\n• osmund-shell (Qt6/QML Touch)\n• OSmund Local AI (0 MiB Idle)\n• Bubblewrap Native Apps & Bank Web PWAs"]
    T2 --> Host

    Host --> Sandbox["Inverted osmund-android-sandbox\n• Waydroid LXC (cgroup v2 freezer = 0% idle CPU)\n• OR KVM/crosvm ARM64 microVM\n• Isolated nftables netns + zero host /home mount"]
```

For the full sandbox, `cgroup v2` freezer, `nftables` netns, and NFC passthrough specification, see [`NATIVE-LINUX-ANDROID-SANDBOX.md`](./NATIVE-LINUX-ANDROID-SANDBOX.md).

---

## 3. OSmund Compositor (`osmund-wm`) & Shell (`osmund-shell` QML)

- **`osmund-wm` Mobile Mode ([`compositor/osmund-wm-mobile.conf`](../compositor/osmund-wm-mobile.conf)):** Full-bleed portrait monocle stack that automatically switches to 2-pane tiling on landscape/tablets/USB-C DisplayPort monitors; 10–120Hz LTPO VRR (`select_ltpo_refresh_hz` verified at ~2.3–3.5 ns/op); `noscreenshare` privacy rules on banking/payment/PIN windows.
- **`osmund-shell` QML Touch Profile ([`shell/MobileShell.qml`](../shell/MobileShell.qml)):** Consumes the 11 canonical tokens from [`core/themes/manifest.json`](../../core/themes/manifest.json), shows live **Native Linux Host + Frozen Android Sandbox (`0% CPU`) + `0 MiB` Local AI** posture, and enforces `48dp` minimum touch targets.

---

## 4. Zero-Bloat Power, RAM & Local AI Budgets

| Resource | Native Mainline / Halium Budget | Enforcement |
| :--- | :--- | :--- |
| **Native Linux Host Idle RAM** | `<= 320–360 MiB` | `zram`, `systemd-oomd`, zero Electron/GMS daemons |
| **Android Sandbox Idle CPU** | **`0%` CPU** (frozen) / `<= 220–340 MiB` active | `osmund-android-sandbox.slice` (`cgroup v2` freezer + `MemoryMax`) |
| **Local OSmund AI Idle RAM** | **`0 MiB`** | Socket-activated on-demand runner; unloads weights after `60s` idle |
| **Compositor Frame Budget** | `<= 8.33 ms` @ 120Hz / `<= 16.67 ms` @ 60Hz | Damage-tracked Wayland repaints, VFR enabled |
| **Alignment with `TRUST.md`** | Zero backdoors, zero telemetry, zero Play Integrity spoofing | Audited continuously by `SecurityAuditor` & CI |
