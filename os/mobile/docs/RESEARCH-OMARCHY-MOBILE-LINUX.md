# Research Report: Omarchy & Mobile Linux on Phones (Focus: Pixel 6 Pro `raven` & Universal Devices)

> **Audit Date:** December 2026  
> **Scope:** Technically honest assessment of how **Omarchy** mobile adaptations and real **Mobile Linux** distributions run on smartphones instead of Android, with deep focus on Jordan's **Google Pixel 6 Pro (`google-raven`, Tensor GS101)** and lessons for supporting **any phone** in OSmund Mobile.

---

## 1. Omarchy on Mobile & ARM64 Hardware

**Omarchy** (the opinionated Arch Linux + Hyprland developer environment) has inspired two distinct classes of mobile/ARM64 projects:

### 1.1 Native ARM64 / Bare-Metal Omarchy Mobile
- **Upstream AArch64 / ARM64 expansion:** Omarchy's package configs, themes, and Hyprland defaults have expanded to ARM64 (Apple Silicon/Asahi, Raspberry Pi 5, Snapdragon X laptops), proving the core Wayland/Hyprland/CLI developer stack builds and runs cleanly on `aarch64`.
- **Community Native Mobile Ports (`Omamobile` / Hyprland Mobile):** Community experiments run Arch Linux ARM + Hyprland with custom touch-shell overlays (lockscreen, notification shade, virtual keyboard, gesture bindings, terminal + coding agents) on devices that already have working mainline or Halium kernels (e.g., older Qualcomm Pixels like Pixel 4, tablets like Galaxy Tab S2, PinePhone with Sway/render patches, and experimental Pixel 8 builds).
- **Key Lesson for OSmund Mobile:** Hyprland/Wayland itself is **not** the bottleneck on phones — **kernel hardware enablement** (modem, GPU, Wi-Fi/BT, camera ISP, audio DSP, PMIC deep sleep, NFC) and **touch/power ergonomics** (VRR scaling, on-screen keyboard avoidance, zero idle wakeups) are 95% of the engineering problem.

### 1.2 Containerized / Android-Hosted Omarchy Bridges
Because bare-metal Linux driver coverage lags behind modern smartphone SoCs, several community projects run Omarchy/Arch ARM *on top of* Android:
- **`Omdroid`:** Open-source Android app bundling Arch Linux ARM inside `proot` (no root required), nesting Hyprland over an Android X11/Wayland bridge. *Trade-off:* `proot` ptrace/syscall translation adds noticeable CPU/I/O overhead compared to hardware virtualization (pKVM/AVF).
- **`Omalauncher`:** Android launcher replicating the Omarchy visual language and keyboard-driven aesthetic while optionally launching an Arch ARM userland alongside native Android apps.
- **`Portal`:** Rust-based Android app running upstream ARM64 Omarchy packages with direct Vulkan GPU acceleration via **Mesa Turnip** on **Qualcomm Adreno** GPUs. *Critical Pixel 6 Pro caveat:* Tensor GS101 uses **ARM Mali-G78 MP20**, NOT Qualcomm Adreno — so Adreno/Turnip-specific acceleration paths do not apply to Pixel 6 Pro (`raven`). On Tensor devices, hardware virtualization via **Android Virtualization Framework (AVF) + pKVM + VirtIO-GPU (Venus/virgl)** is dramatically cleaner, faster, and better isolated than `proot`.

---

## 2. Mobile Linux Distributions Evaluated on Pixel 6 Pro (`raven`) & Other Phones

| Project | Kernel / Driver Model | Pixel 6 Pro (`raven`, Tensor GS101) Status | Best Hardware Targets Today | Daily-Driver Verdict on `raven` |
| :--- | :--- | :--- | :--- | :--- |
| **postmarketOS** | Pure mainline / close-to-mainline Linux (`linux-postmarketos-gs101`, upstream work began in Linux 6.8 by Linaro/Peter Griffin, dev trees tracking 6.12–7.x-rc) | **Testing / Developer-only.** Boots to initramfs/SSH over USB gadget; SMP, CPUidle, UFS storage, UART, touchscreen, and partial display work. **Broken/missing:** Mali-G78 MP20 3D GPU, Samsung S5123 modem (calls/SMS/4G/5G), Broadcom BCM4389 Wi-Fi/BT, Cirrus CS35L41 audio, cameras, GPS, ST21NFC, PMIC battery/charging & deep sleep. | OnePlus 6/6T (`enchilada`/`fajita`), Fairphone 4/5, SHIFTphone 8, Poco F1, PinePhone/Pro, Librem 5 | ❌ **Developer lab only** (no calls, no Wi-Fi, no audio, no GPU, no camera) |
| **Ubuntu Touch (UBports) / Halium** | Android vendor kernel + `libhybris` container bridging Android HALs to Linux | **No official or stable port.** UBports focuses on mature Qualcomm/MediaTek Halium devices and select newer experimental trees (e.g., community Pixel 8 Halium 16 experiments); Tensor G1 (`raven`) lacks a stable daily-driver Halium tree. | Fairphone 4, Pixel 3a, Volla Phone, OnePlus Nord N100, Sony Xperia X | ❌ **Not viable on `raven`** |
| **Droidian** | Debian ARM64 on top of Halium + Phosh | **Experimental / unavailable.** Directly blocked by the lack of a stable Halium GS101 adaptation with telephony, GPU, and audio routing. | Devices with official Halium 11/12/13 ports (Pixel 3a, Volla, F(x)tec Pro1 X) | ❌ **Not viable on `raven`** |
| **Mobian** | Pure Debian ARM64 targeting mainline kernels | **Unsupported.** Targets mainline-first Linux phones and well-mainlined Qualcomm SoCs (SDM845/SM7225). | PinePhone/Pro, Librem 5, OnePlus 6/6T, Fairphone 4/5 | ❌ **Not viable on `raven`** |
| **Sailfish OS** | Proprietary Jolla UI + `libhybris` + optional Android AppSupport | **Unsupported.** Officially targets Sony Xperia 10 series (III/IV/V) and Jolla C2; closed licensing prevents broad Pixel ports. | Sony Xperia 10 III/IV/V, Jolla C2 | ❌ **Unsupported** |
| **GrapheneOS** *(Hardened AOSP)* | Hardened AOSP + Linux kernel + full custom-key **AVB relocked bootloader** (`avb_custom_key`) + Titan M2 Verified Boot | **Fully functional hardware** (120Hz OLED, Mali-G78, 5G/VoLTE, Wi-Fi 6E, cameras, GPS, ST21NFC, deep sleep). **Critical Dec 2026 lifecycle warning:** Pixel 6 Pro reached **Google vendor EOL in October 2026** (5-year window ended), so GrapheneOS moved `raven` to **extended legacy support** (OS patches continue briefly, but proprietary silicon/baseband firmware is no longer patched by Google). | Pixel 8 / 8a / 9 / 9a / 10 (full 7-year vendor + OS support) | ✅ **Best real-world base on `raven` today** (with honest EOL migration path to Pixel 8+/9+ or Fairphone/SHIFTphone) |

---

## 3. Mobile Shells & Compositors Compared

| Shell / Compositor | Rendering Stack | Idle RAM (Est.) | Strengths | Weaknesses on Modern Phones |
| :--- | :--- | :--- | :--- | :--- |
| **Phosh** (`phoc` / wlroots) | GTK / Libadwaita / Wayland | ~180–260 MiB | Most mature phone UX (calls, SMS, lockscreen, emergency dialer, OSK) | GTK stack differs from OSmund's shared Qt6/QML (`core/ui/quickshell`) |
| **Plasma Mobile** (`kwin_wayland`) | Qt6 / QML / Kirigami / Wayland | ~320–480 MiB | Shares Qt6/QML foundation; strong convergent desktop mode | Heavier background daemon footprint (KWin/KF6 services) |
| **Hyprland Mobile / `osmund-wm` + `osmund-shell`** | Wayland compositor + Qt6/QML (`quickshell`) | ~140–240 MiB (target) | **1:1 code & theme sharing with OSmund Linux & Windows** (`core/ui/quickshell` + `core/themes/manifest.json`), buttery 120Hz animations, keyboard+touch convergence | Requires explicit mobile touch-gesture physics, safe-area insets, and VRR 10–120Hz power policy (built in `os/mobile/shell/` & `os/mobile/compositor/`) |

---

## 4. Strategic Architectural Conclusion for OSmund Mobile

1. **Do not pretend pure mainline Linux on Pixel 6 Pro (`raven`) is a daily driver today.** Mainline `linux-postmarketos-gs101` is genuinely impressive upstream kernel engineering by Linaro and the community, and OSmund Mobile includes a reproducible **Track B developer bring-up target** for it — but without modem, Wi-Fi, GPU, audio, camera, PMIC sleep, or NFC, no human can daily-drive it as a phone.
2. **Support ANY phone honestly via Four Tracks (A / B / C / D):**
   - **Track A (OSmund Hybrid Pocket — Recommended Daily Driver for Pixel 6 Pro, Pixel 8/9/10, Fairphone 5, SHIFTphone 8):** Hardened relocked-bootloader AOSP base (`avb_custom_key` + hardware Verified Boot) gives 100% working hardware (120Hz LTPO OLED, cameras, 5G/VoLTE, deep sleep, ST21NFC, Titan M2) + **pKVM / AVF Native ARM64 OSmund Linux VM** running `osmund-mobile`, `osmund-shell` (QML over VirtIO-GPU Wayland), local AI (`0 MB` idle), and Tailscale-only MCP.
   - **Track B (Pure Mainline Linux — OSmund Native ARM64):** Full bare-metal OSmund on mainline-ready Qualcomm phones (Fairphone 4/5, OnePlus 6/6T, SHIFTphone 8) and open-hardware Linux phones (PinePhone Pro, Librem 5), plus developer lab builds for `google-raven`.
   - **Track C (Halium Bridge):** For devices with mature community Halium ports.
   - **Track D (Zero-Root Companion):** For *any* locked-bootloader Android ARM64 phone (Samsung, Motorola, Sony, Xiaomi) so users keep factory `STRONG_INTEGRITY` (Google Wallet + all UK banks) while gaining an isolated OSmund Linux environment via AVF/Linux Terminal or sandboxed userspace.
3. **Why AVF + pKVM Beats `proot` on Pixel 6 Pro and Modern Android Phones:**
   - Pixel 6 Pro (`raven`, Tensor GS101) introduced **pKVM (Protected KVM)** at EL2 in hardware.
   - Android 15/16's **Android Virtualization Framework (AVF) Linux Development Environment** boots a real, unrooted ARM64 Debian/OSmund Linux guest kernel with full `sudo` inside the VM, VirtIO-GPU graphical forwarding, and hardware hypervisor isolation — with near-native CPU performance and zero `proot` syscall drag.
