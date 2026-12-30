#![forbid(unsafe_code)]
//! `osmund-wallet`: Unified Native Linux Digital Wallet supporting:
//! 1. **Apple Wallet (`.pkpass`)** & **Google Wallet / Smart Tap Passes** (boarding passes, UK rail tickets,
//!    event QR/Aztec/PDF417 barcodes, loyalty cards) — **100% native on Linux, zero telemetry**.
//! 2. **Google Wallet Contactless EMV Tap-to-Pay** — honest cryptographic attestation verification,
//!    native support on factory-locked `companion-locked` devices, and the official OEM/eSE certification
//!    blueprint for future OSmund Mobile hardware (strictly zero Play Integrity spoofing).

use osmund_core::push_json_string;

use crate::device::{DeviceProfile, MobileTrack};
use crate::payments::{AvbBootState, PlayIntegrityLevel};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WalletAppKind {
    /// Built-in Native Linux digital pass wallet (Apple .pkpass, Google Wallet passes, UK Rail Aztec).
    NativeLinux,
    /// Decoupled hardware EMV wearable (Garmin watch / Fidesmo passive ring) — works 100% on pure Native Linux.
    HardwareWearableSe,
    /// Sandboxed Android APK (Waydroid VANILLA LXC) or Bubblewrap Web PWA.
    SandboxedApkOrPwa,
}

impl WalletAppKind {
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            WalletAppKind::NativeLinux => "native-linux",
            WalletAppKind::HardwareWearableSe => "hardware-wearable-se",
            WalletAppKind::SandboxedApkOrPwa => "sandboxed-apk-or-pwa",
        }
    }
}

/// Curated, user-installable UK Wallet & Tap-to-Pay option surfaced by OSmund Mobile Wallet UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WalletAppOption {
    pub id: &'static str,
    pub name: &'static str,
    pub kind: WalletAppKind,
    pub android_package: Option<&'static str>,
    pub web_pwa_url: Option<&'static str>,
    pub uk_contactless_on_native_linux: bool,
    pub summary: &'static str,
}

/// Canonical list of trusted UK Wallet, Wearable EMV & Banking apps users can install or pair
/// on OSmund Mobile without Play Integrity spoofing.
pub const INSTALLABLE_WALLET_APPS: [WalletAppOption; 10] = [
    WalletAppOption {
        id: "osmund-wallet",
        name: "OSmund Wallet (Built-in)",
        kind: WalletAppKind::NativeLinux,
        android_package: None,
        web_pwa_url: None,
        uk_contactless_on_native_linux: false,
        summary: "Native Apple .pkpass, Google Wallet passes, UK rail Aztec tickets & loyalty QR — zero Play Services.",
    },
    WalletAppOption {
        id: "garmin-pay",
        name: "Garmin Pay (Watch EMV SE)",
        kind: WalletAppKind::HardwareWearableSe,
        android_package: Some("com.garmin.android.apps.connectmobile"),
        web_pwa_url: Some("https://connect.garmin.com"),
        uk_contactless_on_native_linux: true,
        summary: "Direct UK contactless tap-to-pay with Starling, Monzo, Chase UK, Revolut & Santander via watch hardware SE — phone stays 100% Native Linux.",
    },
    WalletAppOption {
        id: "fidesmo-pay",
        name: "Fidesmo Pay (Ring / Strap SE)",
        kind: WalletAppKind::HardwareWearableSe,
        android_package: Some("com.fidesmo.sec.android"),
        web_pwa_url: Some("https://fidesmo.com/pay"),
        uk_contactless_on_native_linux: true,
        summary: "Passive battery-free EMV ring, watch strap or keyfob (pairs via Curve for all UK Visa/Mastercard banks) — works offline on pure Linux.",
    },
    WalletAppOption {
        id: "curve-pay",
        name: "Curve Pay (UK FCA Wallet)",
        kind: WalletAppKind::SandboxedApkOrPwa,
        android_package: Some("com.imaginecurve.curve.prd"),
        web_pwa_url: Some("https://www.curve.com"),
        uk_contactless_on_native_linux: false,
        summary: "Wraps UK Visa/Mastercard banks into one HCE wallet; works on relocked custom-AVB AOSP & pairs Fidesmo wearables (Waydroid NFC experimental).",
    },
    WalletAppOption {
        id: "starling-bank",
        name: "Starling Bank",
        kind: WalletAppKind::SandboxedApkOrPwa,
        android_package: Some("com.starlingbank.android"),
        web_pwa_url: Some("https://app.starlingbank.com"),
        uk_contactless_on_native_linux: false,
        summary: "UK banking via Bubblewrap Web PWA or isolated APK sandbox; supports Garmin Pay directly for tap-to-pay.",
    },
    WalletAppOption {
        id: "monzo",
        name: "Monzo",
        kind: WalletAppKind::SandboxedApkOrPwa,
        android_package: Some("co.uk.getmondo"),
        web_pwa_url: Some("https://web.monzo.com"),
        uk_contactless_on_native_linux: false,
        summary: "UK banking in isolated APK sandbox + emergency web portal; supports Garmin Pay & Curve/Fidesmo.",
    },
    WalletAppOption {
        id: "revolut",
        name: "Revolut",
        kind: WalletAppKind::SandboxedApkOrPwa,
        android_package: Some("com.revolut.revolut"),
        web_pwa_url: Some("https://app.revolut.com"),
        uk_contactless_on_native_linux: false,
        summary: "UK banking via Bubblewrap Web PWA or isolated APK sandbox; supports Garmin Pay directly.",
    },
    WalletAppOption {
        id: "barclays-uk",
        name: "Barclays UK",
        kind: WalletAppKind::SandboxedApkOrPwa,
        android_package: Some("com.barclays.android.barclaysmobilebanking"),
        web_pwa_url: Some("https://bank.barclays.co.uk"),
        uk_contactless_on_native_linux: false,
        summary: "Full UK online banking in Bubblewrap Web PWA; pair via Curve + Fidesmo for wearable tap-to-pay.",
    },
    WalletAppOption {
        id: "paypal",
        name: "PayPal",
        kind: WalletAppKind::SandboxedApkOrPwa,
        android_package: Some("com.paypal.android.p2pmobile"),
        web_pwa_url: Some("https://www.paypal.com"),
        uk_contactless_on_native_linux: false,
        summary: "Installable via isolated APK sandbox or Bubblewrap Web PWA for online & QR checkout.",
    },
    WalletAppOption {
        id: "google-wallet",
        name: "Google Wallet (Passes / OEM EMV)",
        kind: WalletAppKind::SandboxedApkOrPwa,
        android_package: Some("com.google.android.apps.walletnfcrel"),
        web_pwa_url: Some("https://wallet.google.com"),
        uk_contactless_on_native_linux: false,
        summary: "Passes & web management work natively; contactless EMV bank cards require OEM factory-locked STRONG_INTEGRITY (never spoofed).",
    },
];

/// Renders `INSTALLABLE_WALLET_APPS` as clean JSON for the OSmund Mobile Wallet UI & CLI.
pub fn render_wallet_apps_json() -> String {
    let mut out = String::with_capacity(2048);
    out.push_str("{\"spoofing_forbidden\":true,\"apps\":[");
    for (idx, app) in INSTALLABLE_WALLET_APPS.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        out.push_str("{\"id\":");
        push_json_string(&mut out, app.id);
        out.push_str(",\"name\":");
        push_json_string(&mut out, app.name);
        out.push_str(",\"kind\":");
        push_json_string(&mut out, app.kind.as_str());
        out.push_str(",\"android_package\":");
        match app.android_package {
            Some(pkg) => push_json_string(&mut out, pkg),
            None => out.push_str("null"),
        }
        out.push_str(",\"web_pwa_url\":");
        match app.web_pwa_url {
            Some(url) => push_json_string(&mut out, url),
            None => out.push_str("null"),
        }
        out.push_str(&format!(
            ",\"uk_contactless_on_native_linux\":{},\"summary\":",
            app.uk_contactless_on_native_linux
        ));
        push_json_string(&mut out, app.summary);
        out.push('}');
    }
    out.push_str("]}\n");
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WalletPassFormat {
    /// Apple Wallet `.pkpass` bundle (boarding passes, tickets, loyalty cards — native on Linux).
    ApplePkPass,
    /// Google Wallet / Smart Tap pass (JWT/JSON pass payload, QR/Aztec/PDF417 — native on Linux).
    GoogleWalletPass,
    /// Open W3C / Rail Delivery Group UK Aztec e-ticket.
    UkRailAztecTicket,
}

impl WalletPassFormat {
    pub const ALL: [WalletPassFormat; 3] = [
        WalletPassFormat::ApplePkPass,
        WalletPassFormat::GoogleWalletPass,
        WalletPassFormat::UkRailAztecTicket,
    ];

    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            WalletPassFormat::ApplePkPass => "apple-pkpass",
            WalletPassFormat::GoogleWalletPass => "google-wallet-pass",
            WalletPassFormat::UkRailAztecTicket => "uk-rail-aztec",
        }
    }

    /// Passes never require Google Play Integrity `STRONG_INTEGRITY` and run 100% natively on Linux.
    #[inline]
    pub const fn works_natively_on_linux(self) -> bool {
        true
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GoogleWalletEmvStatus {
    /// Factory-locked stock OEM attestation (`MEETS_STRONG_INTEGRITY`) — Google Wallet EMV works natively today.
    NativeStrongIntegrityActive,
    /// Blocked on uncertified Native Linux / AOT sandboxes because Google requires hardware OEM factory attestation.
    BlockedRequiresOemCertification,
}

impl GoogleWalletEmvStatus {
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            GoogleWalletEmvStatus::NativeStrongIntegrityActive => "active-factory-strong-integrity",
            GoogleWalletEmvStatus::BlockedRequiresOemCertification => {
                "blocked-requires-oem-certification"
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoogleWalletSupportReport {
    pub device_codename: String,
    pub track: MobileTrack,
    pub boot_state: AvbBootState,
    pub play_integrity: PlayIntegrityLevel,
    pub apple_pkpass_native: bool,
    pub google_wallet_passes_native: bool,
    pub google_wallet_emv_status: GoogleWalletEmvStatus,
    pub google_wallet_emv_works_today: bool,
    pub spoofing_strictly_forbidden: bool,
    pub native_linux_uk_emv_solution: &'static str,
    pub official_certification_roadmap: &'static str,
}

/// Evaluates `osmund-wallet` (Apple `.pkpass` + Google Wallet passes + Google Wallet EMV tap-to-pay)
/// with 100% cryptographic honesty for ANY phone and track.
pub fn evaluate_google_and_apple_wallet(
    device: &DeviceProfile,
    track: MobileTrack,
    boot_state: AvbBootState,
) -> GoogleWalletSupportReport {
    let integrity = boot_state.expected_play_integrity();
    let emv_works_today =
        track == MobileTrack::CompanionLocked && integrity == PlayIntegrityLevel::Strong;

    let emv_status = if emv_works_today {
        GoogleWalletEmvStatus::NativeStrongIntegrityActive
    } else {
        GoogleWalletEmvStatus::BlockedRequiresOemCertification
    };

    GoogleWalletSupportReport {
        device_codename: device.codename.clone(),
        track,
        boot_state,
        play_integrity: integrity,
        apple_pkpass_native: true,
        google_wallet_passes_native: true,
        google_wallet_emv_status: emv_status,
        google_wallet_emv_works_today: emv_works_today,
        spoofing_strictly_forbidden: true,
        native_linux_uk_emv_solution: "Garmin Pay (direct UK banks: Starling, Monzo, Chase UK, Revolut, Santander) or Fidesmo Pay passive EMV ring/strap (via Curve) — 100% native-Linux independent.",
        official_certification_roadmap: "Official EMV tap-to-pay on Native OSmund Mobile hardware requires either (A) Google MADA/CTS-certified hardware payment partition or (B) EMVCo-certified UK Wallet / Visa VTS + Mastercard MDES Token Requestor anchored in an on-device Embedded Secure Element (eSE such as NXP SN220 / ST54K) — zero spoofing.",
    }
}
