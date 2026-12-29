# Zero-Emulation Apple iOS & Android AOT App Sandboxes + Unified Wallet (`osmund-wallet`)

> **Architectural Pillar:** Native ARM64 smartphones run **both** Apple iOS (`.ipa` Mach-O) and Android (`.apk` ART-AOT ELF64 `.oat` + native `.so`) machine code **directly on the ARM64 CPU with ZERO CPU emulation**. OSmund Mobile pairs that direct execution with per-app **Bubblewrap + seccomp-bpf + W^X + `cgroup v2` freezer** sandboxing and our Apple-grade **Liquid Glass** mobile UI (`core/ui/quickshell` + `core/brand/svg/`).

---

## 1. Zero-Emulation Dual-Ecosystem Execution (Wired to `runtimes/abi-core`)

`os/mobile/crates/osmund-mobile/src/app_runtime.rs` implements **`osmund_abi_core::{RuntimeHostAdapter, SurfaceBackend, AudioBackend}`** using zero-`dyn` static dispatch and strict `MemProt` W^X enforcement:

| App Ecosystem | Binary Format | CPU Emulation? | ABI / Graphics / Audio Bridge | Sandbox Isolation | Honest Boundaries |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **Native Linux ARM64** | `Elf64` | **No** | Direct Wayland + Vulkan 1.3 + PipeWire | `bwrap` + `seccomp` + `cgroup v2` | First-class native OSmund apps & Qt6/QML |
| **Apple iOS (`.ipa` AOT)** | `MachO` (ARM64) | **No** *(direct ARM64 execution extending `runtimes/mac-aot`)* | ObjC/Swift runtime ABI shim; Metal/UIKit/SwiftUI → static `MobileWaylandSurface` (Vulkan 1.3); CoreAudio → static `MobilePipeWireAudio` | Per-app `bwrap --unshare-all` + `seccomp` + strict W^X (`MemProt`) + `cgroup v2` freezer (`0%` idle CPU) + isolated netns | Unencrypted, open-source, developer-signed, or user-decrypted ARM64 `.ipa` bundles run via ABI translation. **App Store FairPlay DRM binaries are never bypassed** (requires user-owned decrypted bundle). |
| **Android (`.apk` ART-AOT)** | `Elf64` (install-time `dex2oat` `.oat` + ARM64 `.so`) | **No** *(direct ARM64 execution, zero nested VM/emulator)* | Bionic/JNI → Linux ABI translation (`android_translation_layer` model); SurfaceFlinger/GLES/Vulkan → `MobileWaylandSurface`; AAudio → `MobilePipeWireAudio` *(optional frozen Waydroid LXC fallback for full-framework APKs)* | Per-app `bwrap --unshare-all` + `seccomp` + `cgroup v2` freezer (`0%` idle CPU) + zero host `/home` mount + isolated `nftables` netns | Everyday APKs run directly with zero VM drag; proprietary Google Play Services (`GMS`) is excluded (`allow_privileged_gms = false`). |

Generate a reproducible per-app Bubblewrap + seccomp + systemd cgroup freezer profile for any Apple or Android app:
```bash
cargo run --manifest-path os/mobile/Cargo.toml -- app-sandbox --ecosystem apple --app uk.osmund.notes --device google-raven
cargo run --manifest-path os/mobile/Cargo.toml -- app-sandbox --ecosystem android --app org.signal.messenger --device qualcomm-fairphone5
```

---

## 2. Unified Wallet (`osmund-wallet`) & Google Wallet Support (100% Honest)

### 2.1 Digital Passes — 100% Native on Pure Linux Today
`osmund-wallet` renders **both** major pass formats natively in Liquid Glass `osmund-shell` with **zero telemetry** and **zero Play Integrity dependency**:
- **Apple Wallet (`.pkpass`)**: Boarding passes, event tickets, loyalty & membership cards (JSON + signature verification + QR/Aztec/PDF417/Code128 barcodes).
- **Google Wallet / Smart Tap Passes**: Flight boarding passes, event tickets, loyalty cards, and **UK National Rail / Trainline Aztec e-tickets**.
- Stored encrypted at rest on your LUKS2 partition (`noscreenshare` compositor rule + MCP AI hard-blocked when open).

### 2.2 Google Wallet Contactless EMV Tap-to-Pay — Exact Cryptographic Reality & Roadmap
| Mode | Google Wallet Passes | Google Wallet EMV Tap-to-Pay | Technical Reason |
| :--- | :--- | :--- | :--- |
| **Native Linux (`native-mainline` / `native-halium`)** | ✅ **100% Native** | ❌ **Blocked by Google's server-side `MEETS_STRONG_INTEGRITY`** | Google Wallet EMV Visa/Mastercard NFC requires hardware-signed OEM factory-locked Titan M2 / StrongBox attestation (`verifiedBootKey == Google-certified OEM key`). Zero-emulation Linux AOT/bwrap sandboxes cannot present an OEM factory Android boot chain, and OSmund **strictly forbids** leaked-keybox / `TrickyStore` spoofing (`TRUST.md`). |
| **Factory-Locked Companion (`companion-locked`)** | ✅ **Works** | ✅ **Works 100% Natively Today** | Untouched OEM factory-locked bootloader preserves genuine `MEETS_STRONG_INTEGRITY` alongside OSmund Linux. |
| **Native Linux UK EMV Today (Recommended)** | ✅ **100% Native** | ✅ **Garmin Pay** (direct UK banks: Starling, Monzo, Chase UK, Revolut, Santander) or **Fidesmo Pay** passive ring/strap (via Curve) | Decoupled hardware EMV Secure Element works on **every** Native Linux phone with phone NFC turned **OFF**. |

### 2.3 Official OSmund Mobile Hardware Certification Roadmap for Native EMV Tap-to-Pay
To ship **native on-phone EMV contactless tap-to-pay** on future OSmund Mobile hardware **without** violating `TRUST.md` or spoofing attestation:
1. **Path A — Certified Dual-Partition OEM Partnership:** Partner with an open-friendly OEM (e.g., Fairphone / SHIFT / custom OSmund hardware) to certify a hardware-isolated secure payment applet under **Google MADA/CTS** while keeping the main OS 100% Native OSmund Linux.
2. **Path B — Open EMVCo UK Wallet on Embedded Secure Element (eSE):** Partner with an EMVCo-certified Token Requestor (Visa VTS / Mastercard MDES) or UK Open Banking / Pay-by-Bank NFC rail anchored directly inside an on-device **eSE** (NXP SN220 / ST54K) — eliminating Google's Play Integrity gatekeeper completely.

---

## 3. Apple-Grade Liquid Glass & OSmund Brand Standard Alignment (PR #25)

OSmund Mobile follows the exact visual and accessibility standards established in [`core/ui/quickshell/theme/Theme.qml`](../../../core/ui/quickshell/theme/Theme.qml), [`core/ui/quickshell/controls/GlassRim.qml`](../../../core/ui/quickshell/controls/GlassRim.qml), and [`core/brand/svg/`](../../../core/brand/svg/):
- **Brand Identity:** Official `osmund-logo-dark.svg` / `osmund-logo-light.svg` and `osmund-wordmark-*.svg` (zero legacy `obuntu` marks).
- **Liquid Glass Optics:** `radius = 22`, `panel_opacity = 0.50`, `bar_opacity = 0.48`, `card_opacity = 0.22`, `edge = 0.80`, 1.0px optical specular `MobileGlassRim.qml`, and mobile-tuned 2-pass Kawase blur protecting the `<= 8.33 ms` @ 120Hz frame budget.
- **Power-Aware Solid Fallback:** Automatically disables glass blur (`liquid_glass = false`) at `<= 20%` battery or Power Saver mode, snapping cleanly to pure OLED **OSmund Admiralty** (`#040b1c`) / **OSmund White Cliffs** (`#f7f5f0`) with WCAG AA/AAA `>= 4.5:1` contrast.
