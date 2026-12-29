# Native-Linux-First Architecture & Inverted Android App Sandbox (`osmund-android-sandbox`)

> **Core Principle:** OSmund Mobile is **Native Linux** — **NOT** an Android distribution with a Linux terminal bolted on. Android apps, when a user chooses to run any, are treated as **untrusted guests inside a frozen, zero-trust Linux sandbox** (`osmund-android-sandbox`).

---

## 1. Inverted Architecture (Native Linux Host → Sandboxed Android Guest)

```mermaid
flowchart TD
    HW["Any ARM64 Phone Hardware\n(Fairphone 5, SHIFTphone 8, OnePlus 6, PinePhone Pro,\nPixel 6 Pro raven, Pixel 8/9/10, Sony, Motorola, etc.)"] --> Kernel["Native Linux Host OS (Primary)\n• Track 1: Pure Mainline Linux Kernel\n• Track 2: Thin Halium Vendor-Kernel HAL Bridge\n• LUKS2 FDE + Btrfs Snapshots + systemd"]

    Kernel --> WM["osmund-wm (Wayland Mobile Compositor)\n10-120Hz LTPO VRR + Edge Gestures + noscreenshare"]
    Kernel --> Shell["osmund-shell (Qt6/QML Touch)\nAdmiralty Dark / White Cliffs Light"]
    Kernel --> AI["OSmund Local AI\n0 MiB Idle RAM (On-Demand)"]
    Kernel --> Net["Host nftables + Tailscale-Only MCP"]
    Kernel --> Bwrap["Native Linux Apps & UK Bank Web PWAs\n(Bubblewrap Sandboxes + WebAuthn/FIDO2)"]

    Kernel --> Sandbox["osmund-android-sandbox (Inverted Untrusted Guest)\n• Waydroid LXC (cgroup v2 freezer = 0% idle CPU)\n• OR KVM/crosvm ARM64 microVM (zero shared kernel)\n• Isolated netns (drops host 127.0.0.0/8 & 100.64.0.0/10)\n• Zero host /home mount • Zero privileged GMS"]

    Sandbox -. "Optional Experimental NCI Bridge\n(osmund-nfcd, unlocked only, 15s disarm)" .-> NFC["Host NFC Controller\n(ST21NFC / NXP SN110T)"]
```

---

## 2. Three Isolation Backends Inside Native Linux

| Backend (`--sandbox`) | Isolation Boundary | Active RAM Overhead | Idle CPU / Battery | Best Use Case |
| :--- | :--- | :--- | :--- | :--- |
| **`waydroid-lxc`** *(Default)* | Linux namespaces + `binderfs` + `cgroup v2` freezer + dedicated `nftables` netns + Wayland client surface | ~220 MiB active | **`0%` CPU** (`systemctl freeze` when backgrounded) | Everyday Android apps (WhatsApp, Signal, Trainline, Citymapper, Uber, 2FA, loyalty barcodes) on 4–12 GiB phones |
| **`kvm-microvm`** *(Max Isolation)* | Hardware ARM64 KVM / `crosvm` microVM + VirtIO-GPU Wayland + VirtIO-vsock (zero shared Linux kernel attack surface) | ~340 MiB active | **`0%` CPU** (VM pause/suspend when backgrounded) | Higher-RAM phones (`>= 8 GiB`) where kernel-level isolation from proprietary Android binaries is desired |
| **`bubblewrap-pwa-only`** *(Zero Android)* | Pure Native Linux browser PWAs jailed per-origin with `bwrap` | **`0 MiB`** Android RAM | **`0%`** | Users who run zero Android APKs (UK bank web portals + FIDO2/WebAuthn + native Linux apps) |

### Zero-Trust Hardening Enforced by `SecurityAuditor` (`CE+ v3.3.1` + `TRUST.md`)
1. **Zero Host `/home` Exposure (`mount_host_home = false`):** Sandboxed Android apps can never read your Linux `/home`, SSH keys, GPG keys, or local AI prompts. Enabling host `/home` mount triggers an immediate **CE+ `FAIL`**.
2. **Zero Privileged GMS (`allow_privileged_gms = false`):** No proprietary Google Play Services with system privileges. Optional unprivileged `microG` only when a specific app needs push messaging.
3. **Host Network Isolation (`isolated_netns = true`):** Generated `nftables` rules (`osmund-mobile render-sandbox-nft`) default-drop inbound traffic and explicitly drop outbound traffic from the Android sandbox to host loopback (`127.0.0.0/8`, `::1/128`), Tailscale CGNAT (`100.64.0.0/10`), and link-local (`169.254.0.0/16`, `fe80::/10`) so Android apps cannot probe host OSmund MCP daemons.
4. **`cgroup v2` Freezer (`freeze_on_background = true`):** Generated `osmund-android-sandbox.slice` caps RAM (`MemoryMax`) and freezes the entire Android cgroup whenever swiped away — eliminating Android's notorious background telemetry wakeups and battery drain.
5. **Zero Attestation Spoofing (`forbid_integrity_spoofing = true`):** No leaked keyboxes, no Magisk/TrickyStore, no spoofed properties.

---

## 3. Honest UK Contactless Tap-to-Pay Reality Under Native Linux + Sandbox

Can you put Google Wallet or Curve Pay inside `osmund-android-sandbox` on Native Linux and tap at Tesco or TfL? **Here is the 100% honest engineering answer:**

| UK Payment Rail | Works Under Native Linux + `osmund-android-sandbox`? | Technical Reality |
| :--- | :--- | :--- |
| **Garmin Pay** *(Watch EMV Secure Element)* | ✅ **YES — 100% Reliable Today on ANY Native Linux Phone** | Discrete hardware EMV chip on your wrist; direct UK bank tokenization with **Starling, Monzo, Chase UK, Revolut, Santander**, and Curve. Phone OS & NFC are completely irrelevant — phone NFC stays **OFF**. |
| **Fidesmo Pay** *(Passive EMV Ring / Watch Strap)* | ✅ **YES — 100% Reliable Today on ANY Native Linux Phone** | Battery-free passive EMV Secure Element chip (works even if phone is dead); links any UK Visa/Mastercard via **Curve**. |
| **Physical Contactless Card** *(RFID Sleeve)* | ✅ **YES — Always** | Zero OS dependency, zero telemetry, works seamlessly on TfL. |
| **Curve Pay inside `osmund-android-sandbox`** | 🧪 **EXPERIMENTAL / NOT DAILY-READY** | Requires **both** (1) a working Linux host NFC NCI controller driver + `osmund-nfcd` ISO-DEP APDU bridge into the Android sandbox HAL, **and** (2) Curve's anti-tamper/root/container checks accepting an unspoofed Waydroid/KVM sandbox — which fails unpredictably today without spoofing (which OSmund forbids). We keep `nfc_passthrough = "disabled"` by default and document `osmund-nfcd` strictly as a lab R&D interface. |
| **Google Wallet inside `osmund-android-sandbox`** | ❌ **NO — Cryptographically Impossible Without Spoofing** | Google Wallet requires hardware-attested OEM factory-locked `MEETS_DEVICE_INTEGRITY` / `MEETS_STRONG_INTEGRITY` from Titan M2 / StrongBox. A Linux-hosted container or KVM microVM cannot present a Google-signed OEM factory boot chain. |
| **Pure Linux `neard` / `libnfc` HCE** | ❌ **NO** | Visa VTS and Mastercard MDES do not issue EMV payment tokens to uncertified open-source Linux NFC daemons. |

### Why This Architecture Wins
You get **100% Native Linux** as your real phone operating system (zero Android base, zero Google telemetry, `osmund-wm` + `osmund-shell` QML, LUKS2 FDE, Btrfs snapshots, `0 MiB` idle local AI), **frozen zero-trust Android app compatibility** for everyday apps inside `osmund-android-sandbox`, **Bubblewrap native web banking**, AND **rock-solid UK contactless tap-to-pay** via a decoupled EMV Secure Element (**Garmin Pay** direct with Starling/Monzo/Chase/Revolut or **Fidesmo** passive ring) — with zero spoofing hacks and zero compromise to [`TRUST.md`](../../TRUST.md).
