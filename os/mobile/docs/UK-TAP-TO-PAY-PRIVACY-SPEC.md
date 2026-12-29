# UK Contactless Tap-to-Pay & Privacy Specification (Zero Hand-Waving)

> **Core Engineering Commitment:** This document is 100% technically honest about cryptography, EMV payment networks, Google Play Integrity attestation, and UK banking realities. OSmund will **never** promise broken "Linux Google Pay" or ship fragile root/keybox spoofing hacks that violate [`TRUST.md`](../../TRUST.md) and leave you stranded at a Tesco or TfL Oyster/contactless gate.

---

## 1. The Cryptographic Reality: Why Google Wallet Rejects Custom OSes

### 1.1 Play Integrity API Verdict Tiers
When Google Wallet (or a strict banking app) calls Google's **Play Integrity API** on Android 13+, Google evaluates cryptographic hardware attestation signed by the device's hardware security module (**Titan M2** on Pixel 6–10, **StrongBox / TEE** on other ARM64 phones):

| Play Integrity Verdict | What Google's Servers Verify | Stock Locked Android (Track D) | GrapheneOS / Custom-AVB Relocked (Track A) | Unlocked Bootloader / Rooted Custom ROM | Pure Mainline Linux / Waydroid (Track B/C) |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **`MEETS_BASIC_INTEGRITY`** | Basic software environment check (no obvious root/emulator tampering) | ✅ Pass | ✅ Pass (via Sandboxed Google Play) | ❌ Fail (unless spoofed) | ❌ Not applicable |
| **`MEETS_DEVICE_INTEGRITY`** | Bootloader locked + **Google-certified OEM factory signing key** (hardware-backed on Android 13+) | ✅ Pass | ❌ **FAIL** (custom AVB key is not Google's OEM key) | ❌ Fail | ❌ Not applicable |
| **`MEETS_STRONG_INTEGRITY`** | Hardware-backed Titan M2 / StrongBox Key Attestation proving `deviceLocked = true`, `verifiedBootState = VERIFIED` with **OEM factory root key**, and recent security patch level (`< 1 year`) | ✅ Pass *(Note: Pixel 6 Pro security patch ages past 1 yr after Oct 2027)* | ❌ **FAIL** | ❌ Fail | ❌ Not applicable |

### 1.2 The `avb_custom_key` Truth on Pixel 6 Pro (`raven`) & Fairphone/SHIFTphone
- Pixel 6 Pro supports flashing a custom Android Verified Boot public key (`fastboot flash avb_custom_key pkmd.bin`) and **relocking the bootloader** (`fastboot flashing lock`).
- **What `avb_custom_key` DOES achieve:** True, tamper-evident, hardware-enforced Verified Boot anchored in **Titan M2** (yellow boot state). No attacker with physical access or malware can silently modify your boot/system partitions.
- **What `avb_custom_key` DOES NOT achieve:** It does **not** grant `MEETS_DEVICE_INTEGRITY` or `MEETS_STRONG_INTEGRITY` from Google. Titan M2 honestly reports the hash of your custom `verifiedBootKey` inside the hardware-signed attestation certificate, and Google's server rejects any hash that isn't a Google-licensed OEM factory key.
- **Google Wallet verdict:** ❌ **Google Wallet NFC tap-to-pay does NOT work on GrapheneOS, custom-AVB AOSP, Waydroid, or Linux.**

### 1.3 Why OSmund Strictly Forbids Spoofing (`PIF` / `TrickyStore` / Leaked Keyboxes)
Cat-and-mouse bypasses (`Magisk`/`KernelSU` + `Zygisk` + `PlayIntegrityFix` + `TrickyStore` with leaked OEM keyboxes):
1. Require unlocking the bootloader or injecting kernel hooks — **destroying Verified Boot and Titan M2 hardware guarantees**.
2. Rely on **stolen/leaked OEM private attestation keys** that Google revokes continuously in CRL sweeps.
3. Fail unpredictably right when you tap at a TfL Underground barrier or supermarket checkout.
4. Violate OSmund's [`TRUST.md`](../../TRUST.md) zero-backdoor & cryptographic honesty charter.

**OSmund policy (`osmund-mobile::payments`):** Any detected attestation spoofing module triggers a **Cyber Essentials Plus `FAIL`** in `SecurityAuditor`.

---

## 2. Why Pure Mainline Linux NFC (`neard` / `libnfc`) Cannot Do UK Visa/Mastercard Tap-to-Pay

Even on a phone with a 100% working mainline Linux NFC controller driver (such as NXP PN5xx or ST21NFC), **pure Linux cannot emulate a UK contactless Visa or Mastercard today**. The blocker is **cryptographic & regulatory**, not merely a missing kernel driver:

1. **No Raw PAN Over NFC:** Modern mobile contactless uses **EMV Tokenization** — **Visa Token Service (VTS)** or **Mastercard Digital Enablement Service (MDES)**. Real card numbers are never stored on the phone; instead, the Token Service Provider issues short-lived **Limited-Use Keys (LUK)** or **Single-Use Keys (SUK)** to generate dynamic EMV Application Cryptograms (`ARQC`) during `SELECT PPSE` → `SELECT AID` → `GPO` → `GENERATE AC`.
2. **Closed Certified EMV Kernels:** Neither Linux `neard` nor `libnfc` implements an EMVCo-certified Cloud-Based Payment (MCBP / VCP) kernel, nor can an open-source Linux daemon pass EMVCo Security Evaluation without hardware TEE/SE attestation and a licensed Token Requestor contract with Visa/Mastercard.
3. **Issuer Approval Required:** UK banks (Monzo, Starling, Barclays, Nationwide, NatWest, Lloyds, HSBC, Chase) only approve VTS/MDES token provisioning requests originating from certified wallet providers (Apple Pay, Google Wallet, Samsung Pay, Garmin Pay, Curve Pay, Fidesmo).

---

## 3. Complete UK Tap-to-Pay & Banking Feasibility Matrix (Verified 2026)

### 3.1 UK Contactless Payment Rails Compared

| Payment Method | Works on Track A (Hardened Relocked-AVB / GrapheneOS)? | Works on Track B/C (Pure Linux / Halium)? | Works on Track D (Stock Locked + OSmund AVF)? | Privacy & Trade-Off Assessment |
| :--- | :--- | :--- | :--- | :--- |
| **Curve Pay** *(Native Android HCE in UK & EEA)* | ✅ **WORKS RELIABLY** (set as default NFC payment app in Android Settings; uses local HCE without Google Wallet or `STRONG_INTEGRITY`) | ❌ No (requires Android HCE runtime) | ✅ Works | **Best on-phone Track A option.** Links existing UK Visa/Mastercard debit & credit cards (Monzo, Starling, Nationwide, Barclays, Chase, etc.). *Honest trade-off:* Curve is an FCA-regulated intermediary (KYC required; Lloyds Banking Group acquisition context) that sees transaction metadata. OSmund mitigates exposure via a dedicated isolated Payment Profile + NFC-on-unlock. |
| **Garmin Pay** *(Decoupled Watch EMV Secure Element)* | ✅ **WORKS RELIABLY** (independent of phone OS!) | ✅ **WORKS RELIABLY** (phone OS completely irrelevant!) | ✅ Works | **Best zero-intermediary privacy option for UK users on Starling, Monzo, Chase UK, Revolut, Santander, or Curve** — Starling & Monzo issue tokens directly to Garmin's discrete Secure Element without Curve! Zero phone Play Integrity dependency. |
| **Fidesmo Pay Wearables** *(Tapster Ring, PAGOPACE, Invis Strap)* | ✅ **WORKS RELIABLY** | ✅ **WORKS RELIABLY** | ✅ Works | Passive battery-free EMV Secure Element chip (works even if phone battery dies!). *UK caveat:* No major UK high-street bank partners directly with Fidesmo yet — requires routing through **Curve** once during provisioning. |
| **Google Wallet** | ❌ **BROKEN** (requires Google-certified OEM `DEVICE`/`STRONG_INTEGRITY`) | ❌ **BROKEN** | ✅ **WORKS NATIVELY** | Highest convenience on Track D, lowest privacy (Google receives merchant, amount, location, and device graph). |
| **Barclays Contactless Mobile** | ❌ **DISCONTINUED** (Barclays retired its proprietary Android HCE wallet and moved to Google Pay) | ❌ Discontinued | ❌ Discontinued | Barclays *banking app* still works on Track A (Owner profile), but contactless payments require Curve Pay, Garmin/Fidesmo, or physical card. |
| **Direct UK Bank HCE Apps** *(Monzo, Starling, Nationwide, NatWest, Lloyds, HSBC, Chase)* | ❌ **NONE EXIST** in the UK today (all delegate Android NFC to Google Wallet) | ❌ None | ❌ Delegates to Google Wallet | Banking *management* apps work well on Track A (see table 3.2), but tap-to-pay itself is not built into UK bank apps. |
| **PayPal UK Contactless** | ❌ No standalone Play-Integrity-free UK HCE wallet | ❌ No | 🟡 Via host wallet / PayPal debit card | PayPal UK debit cards can be added to standard wallets, not custom-OS HCE. |
| **Physical Contactless Card** *(in RFID/Faraday slim case)* | ✅ Always works | ✅ Always works | ✅ Always works | Zero OS dependency, zero phone telemetry, zero battery failure risk; works seamlessly on TfL. |

### 3.2 UK Banking App Compatibility on Track A (Hardened Relocked-AVB + Sandboxed Google Play)

| UK Bank | App Status on Track A | Placement & Hardening Notes |
| :--- | :--- | :--- |
| **Monzo** | ✅ Works | Requires Sandboxed Google Play (unprivileged). Supports direct Garmin Pay & Curve Pay. |
| **Starling Bank** | ✅ Works | Requires Sandboxed Google Play. Supports direct Garmin Pay & Curve Pay. |
| **Nationwide** | ✅ Works | Requires Sandboxed Google Play. Works with Curve Pay. |
| **NatWest / RBS** | ✅ Works | Requires Sandboxed Google Play. Works with Curve Pay. |
| **Chase UK** | ✅ Works | Requires Sandboxed Google Play. Supports direct Garmin Pay & Curve Pay. |
| **Revolut** | ✅ Works | Requires Sandboxed Google Play. Supports direct Garmin Pay & Curve Pay. |
| **Barclays** | 🟡 Works with caveats | Must be installed in **Owner Profile** with Sandboxed Google Play; disable incompatible exploit protections only if app crashes. |
| **HSBC UK** | 🟡 Works with caveats | Must be installed in **Owner Profile**; expects default system keyboard during login. |
| **Lloyds / Halifax / Bank of Scotland** | ❌ Frequently blocked / fragile | Enforces strict integrity / anti-tamper checks; fallback to hardened mobile web browser (Vanadium) or Track D if Lloyds app is non-negotiable. |

---

## 4. OSmund Mobile Isolated Payment Sandbox Architecture

To deliver **real UK tap-to-pay with maximum privacy** on Track A (and universal guidance across Tracks B–D), OSmund defines a verifiable **Payment Sandbox Policy** ([`profiles/uk-payment-sandbox.toml`](../profiles/uk-payment-sandbox.toml)) enforced in `osmund-mobile::payments`:

1. **Strict NFC-on-Unlock (`require_device_unlock = true`):** The `ST21NFC` (or device NFC) radio refuses all HCE APDU exchanges while the screen is off or locked, neutralizing pocket-skimming and relay attacks.
2. **Scoped Payment Permissions:** The payment wallet app (e.g., Curve Pay) receives **only** Network + NFC HCE permissions — **zero** access to Contacts, Photos/Files, Microphone, Background Location, Call Logs, or Accessibility services.
3. **AI & MCP Hard Isolation (`block_mcp_on_payment_ui = true`):** `osmund-mcp`'s `MobileTouchDriver` immediately blocks all programmatic clicks/typing whenever the NFC payment sheet or any banking app is in the foreground.
4. **Zero Attestation Spoofing (`forbid_integrity_spoofing = true`):** Enforced by `SecurityAuditor`; relocked hardware Verified Boot stays intact.
5. **Dual-Boot & Waydroid Verdict (Evaluated & Rejected for Payments):**
   - **Dual-booting** Android + mainline Linux on Pixel 6 Pro requires keeping the bootloader **unlocked** (or breaking A/B verified boot), which immediately destroys Titan M2 security and fails bank/Play Integrity checks.
   - **Waydroid** on mainline Linux cannot pass hardware key attestation and has no access to Titan M2 or working `ST21NFC` on `raven`.

---

## 5. Best Real-World Daily-Driver Recommendation (Native Linux First!)

### Primary OSmund Mobile Path (100% Native Linux on ANY Phone — Zero Android Base):
1. **Host OS:** Boot **Native OSmund Mobile Linux** (`native-mainline` on Fairphone 5 / SHIFTphone 8 / OnePlus 6 / PinePhone Pro / Pixel 6 Pro GS101 lab, or `native-halium` on phones whose mainline drivers are still WIP).
2. **Everyday Android Apps:** Run inside the inverted, frozen **`osmund-android-sandbox`** (`Waydroid LXC` with `cgroup v2` freezer = `0%` idle CPU, or `KVM microVM`, zero host `/home` access, isolated `nftables` netns).
3. **UK Contactless Tap-to-Pay (100% Reliable Today, Zero Android Base Required):**
   - **Recommended (Zero Intermediary):** Pair **Starling, Monzo, Chase UK, Revolut, or Santander** directly to a **Garmin Pay** watch (discrete hardware EMV Secure Element — works on **every** Native Linux phone with phone NFC turned **OFF**).
   - **Alternative (Battery-Free Ring / Strap):** Pair a **Fidesmo Pay** passive wearable (Tapster ring, PAGOPACE, Invis strap) via **Curve**, or carry a physical contactless card in an RFID sleeve.
   - **Why NOT Google Wallet / Curve Pay inside Waydroid?** Google Wallet cryptographically rejects Linux containers/VMs (`MEETS_STRONG_INTEGRITY` failure), and Curve Pay inside an unspoofed Linux Android sandbox is experimental/unreliable due to anti-tamper & host NCI NFC passthrough limits (detailed in [`NATIVE-LINUX-ANDROID-SANDBOX.md`](./NATIVE-LINUX-ANDROID-SANDBOX.md)).
4. **Honest Transitional Option for Pixel 6 Pro (`raven`) Only While GS101 Drivers Finish:**
   - Because mainline `linux-postmarketos-gs101` lacks working modem/GPU/Wi-Fi/audio today, Jordan can run `native-mainline` for GS101 lab bring-up (or use a **Fairphone 5 / SHIFTphone 8 / OnePlus 6** for immediate daily-driver Native Mainline Linux), and optionally use `transitional-avb` (relocked custom AVB + Curve Pay host HCE) *only* as a temporary bridge if `raven` must serve as an immediate daily SIM before native GS101 drivers mature.
