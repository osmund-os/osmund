# OSmund Mobile (`os/mobile/`)

**No ads. No telemetry. Local AI. Any phone — built for privacy, engineered for real daily use.**

`os/mobile/` is the mobile pillar of the [OSmund](../../README.md) monorepo. It brings the same shared `#![forbid(unsafe_code)]` Rust trait architecture (`osmund-core`, `osmund-mcp`, `osmund-doctor-core`), canonical British themes (`OSmund Admiralty` & `OSmund White Cliffs`), calm zero-backdoor privacy charter ([`TRUST.md`](../../TRUST.md)), and `0 MB` idle local AI runtime to **any smartphone or tablet** — with **Google Pixel 6 Pro (`google-raven`, Tensor GS101)** as Reference Device #1 alongside universal support for Pixel 8/9/10, Qualcomm mainline devices (Fairphone 4/5, OnePlus 6/6T, SHIFTphone 8), Linux-first phones (PinePhone Pro, Librem 5, FuriPhone), and any unlockable or stock ARM64 Android phone.

---

## Four-Track Universal Device Architecture

No single OS layer fits every phone's bootloader, drivers, and banking requirements honestly. OSmund Mobile classifies **any phone** into the highest-privacy, highest-reliability track its hardware genuinely supports:

| Track | Name | Target Phones | Base Layer | OSmund Layer | UK Contactless Tap-to-Pay |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **Track A** *(Recommended Daily Driver)* | **OSmund Hybrid Pocket** | Custom-AVB relockable phones: **Pixel 6 Pro (`raven`)**, Pixel 8/9/10, Fairphone 4/5, SHIFTphone 8 | Hardened relocked-bootloader AOSP (`avb_custom_key` + Titan M2 / StrongBox Verified Boot) | Native ARM64 OSmund Linux inside **pKVM/AVF VM** (`osmund-mobile`, `osmund-shell` QML over VirtIO-GPU Wayland, local AI `0 MB` idle, Tailscale-only MCP) | ✅ **Curve Pay** (native Android HCE in isolated payment profile, NFC-on-unlock) or decoupled EMV wearable (Garmin Pay / Fidesmo) |
| **Track B** *(Pure Mainline Linux)* | **OSmund Native ARM64** | Mainline-capable phones: Fairphone 4/5, OnePlus 6/6T, PinePhone Pro, Librem 5; **lab bring-up** on Pixel 6 Pro (`linux-postmarketos-gs101`) | Pure upstream / close-to-mainline Linux ARM64 kernel (zero Android userland) | Bare-metal **`osmund-wm`** (Wayland/Hyprland mobile mode) + **`osmund-shell`** (Qt6/QML touch) + `osmund-mobile` + local AI | ⚠️ No phone EMV HCE (`neard`/`libnfc` cannot obtain Visa VTS / Mastercard MDES tokens) → ✅ Decoupled EMV wearable (**Garmin Pay** direct with Starling/Monzo/Chase/Revolut, or **Fidesmo** via Curve) / physical card |
| **Track C** *(Halium / Treble Hybrid)* | **OSmund Halium Bridge** | Phones with mature Halium/libhybris ports (e.g., Pixel 3a, Pixel 8 community Halium, Sony Xperia 10, Volla) | Vendor Android kernel + `libhybris` container | Native ARM64 Linux userspace + `osmund-wm` + `osmund-shell` | ⚠️ Same EMV HCE boundary as Track B → ✅ Decoupled EMV wearable / physical card |
| **Track D** *(Zero-Root Companion)* | **OSmund Pocket Companion** | **Any ARM64 Android phone** whose bootloader cannot be relocked/unlocked (Samsung, Motorola, Xiaomi, Sony, corporate devices) or users who strictly require Google Wallet | Stock factory-locked Android (`MEETS_STRONG_INTEGRITY` intact) | Sandboxed OSmund ARM64 Linux via **AVF Linux Terminal** (Android 15/16+) or unprivileged Linux userland + hardened DNS/WireGuard/Tailscale + local AI | ✅ **Google Wallet** + all UK bank apps work natively (factory attestation untouched) |

> **Zero Hand-Waving Guarantee:** OSmund **never** uses stolen OEM keyboxes, Magisk/TrickyStore/PlayIntegrityFix spoofing, or unlocked-bootloader hacks to fake Google Play Integrity. Those hacks break verified boot, violate [`TRUST.md`](../../TRUST.md), and fail unpredictably at UK checkout terminals. Read [`docs/UK-TAP-TO-PAY-PRIVACY-SPEC.md`](./docs/UK-TAP-TO-PAY-PRIVACY-SPEC.md) for the full cryptographic analysis.

---

## Documentation & Research Index

| Document | Contents |
| :--- | :--- |
| [`docs/ARCHITECTURE.md`](./docs/ARCHITECTURE.md) | Universal phone abstraction, shared `osmund-core` traits, `osmund-shell` QML touch UI, `osmund-wm` mobile compositor, local AI (`0 MB` idle), and `TRUST.md` privacy alignment |
| [`docs/RESEARCH-OMARCHY-MOBILE-LINUX.md`](./docs/RESEARCH-OMARCHY-MOBILE-LINUX.md) | Deep research on Omarchy Mobile (`Omamobile`, `Omdroid`, `Omalauncher`, `Portal`), postmarketOS, Ubuntu Touch/Halium, Droidian, Mobian, Sailfish OS, Phosh/Plasma Mobile/Hyprland Mobile, and GrapheneOS |
| [`docs/PIXEL6PRO-HARDWARE-MATRIX.md`](./docs/PIXEL6PRO-HARDWARE-MATRIX.md) | Subsystem-by-subsystem hardware support matrix for **Pixel 6 Pro (`raven` / Tensor GS101)** + cross-family comparison across Pixel 8/9, Fairphone 5, OnePlus 6, PinePhone Pro, and generic ARM64 phones |
| [`docs/UK-TAP-TO-PAY-PRIVACY-SPEC.md`](./docs/UK-TAP-TO-PAY-PRIVACY-SPEC.md) | Cryptographic reality of Play Integrity (`BASIC`/`DEVICE`/`STRONG`), Titan M2 `avb_custom_key`, UK banking apps (Monzo, Starling, Nationwide, Barclays, NatWest, HSBC, Chase, Revolut, Lloyds), Curve Pay HCE, Garmin/Fidesmo wearables, and Linux `neard`/`libnfc` EMV limits |

---

## Repository Layout

```text
os/mobile/
├── Cargo.toml                           # Standalone Rust workspace (#![forbid(unsafe_code)])
├── crates/osmund-mobile/                # Core library + `osmund-mobile` CLI + unit/integration tests + micro-benchmarks
├── profiles/
│   ├── devices/                         # Declarative hardware manifests for ANY phone
│   │   ├── google-raven.toml            # Reference #1: Google Pixel 6 Pro (Tensor GS101)
│   │   ├── google-pixel-modern.toml     # Pixel 8 / 9 / 10 (Tensor G3/G4/G5 — long-term Track A)
│   │   ├── qualcomm-fairphone5.toml     # Fairphone 5 / SHIFTphone 8 / OnePlus 6 (Mainline Adreno/Turnip)
│   │   ├── linux-first-pinephonepro.toml# PinePhone Pro / Librem 5 / FuriPhone (Pure Track B)
│   │   └── generic-arm64-phone.toml     # Universal template for any ARM64 smartphone
│   └── uk-payment-sandbox.toml          # Least-privilege UK tap-to-pay & NFC-on-unlock privacy policy
├── compositor/
│   └── osmund-wm-mobile.conf            # OSmund Compositor mobile mode (touch gestures, OLED safe areas, LTPO VRR)
├── shell/
│   ├── MobileShell.qml                  # OSmund Shell Qt6/QML touch & gesture interface (canonical themes)
│   ├── GesturePhysics.js                # Pure JS swipe/edge-gesture & 10-120Hz LTPO refresh-rate controller
│   └── PaymentSandboxCard.qml           # Calm NFC-on-unlock UK payment status & privacy shield card
├── scripts/
│   ├── build-mobile-image.sh            # Universal Track A/B/C/D rootfs & profile builder (--device, --dry-run)
│   ├── flash-mobile-device.sh           # Safe fastboot / custom-AVB relock flasher (--device, --dry-run)
│   └── bench-mobile.sh                  # Reproducible RAM, startup, compositor & deep-sleep benchmark runner
└── tests/
    ├── test-mobile-profiles.py          # Manifest, theme parity, QML token & TRUST.md invariant validator
    └── test-gesture-physics.mjs         # Node.js unit tests for touch gestures & LTPO VRR scaling
```

---

## Quick Verification

```bash
# 1. Build & test zero-unsafe Rust crate (workspace lints forbid unsafe)
cargo test --manifest-path os/mobile/Cargo.toml --all-targets

# 2. Inspect Pixel 6 Pro (or any supported / custom phone) via CLI
cargo run --manifest-path os/mobile/Cargo.toml -- devices
cargo run --manifest-path os/mobile/Cargo.toml -- status --device google-raven
cargo run --manifest-path os/mobile/Cargo.toml -- payments --device google-raven
cargo run --manifest-path os/mobile/Cargo.toml -- hardware-matrix --device google-raven
cargo run --manifest-path os/mobile/Cargo.toml -- classify --soc qualcomm --relockable-avb --mainline-gpu --avf

# 3. Run deterministic RAM, startup, compositor & deep-sleep benchmarks
bash os/mobile/scripts/bench-mobile.sh --device google-raven

# 4. Dry-run build & flash pipelines for any device
bash os/mobile/scripts/build-mobile-image.sh --device google-raven --track a --dry-run
bash os/mobile/scripts/flash-mobile-device.sh --device google-raven --dry-run

# 5. Validate all device manifests, canonical theme parity, QML tokens & gesture physics
python3 os/mobile/tests/test-mobile-profiles.py
node os/mobile/tests/test-gesture-physics.mjs
```
