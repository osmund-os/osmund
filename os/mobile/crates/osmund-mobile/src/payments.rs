#![forbid(unsafe_code)]
//! Cryptographically honest UK contactless tap-to-pay & attestation evaluation engine
//! for **Native Linux phones** (with inverted `osmund-android-sandbox`) and transitional modes.
//!
//! Enforces OSmund's zero-spoofing charter (`TRUST.md`): never fakes Google Play Integrity
//! via leaked OEM keyboxes or unlocked-bootloader root hooks.

use crate::device::{DeviceProfile, MobileTrack};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PlayIntegrityLevel {
    None,
    Basic,
    Device,
    Strong,
}

impl PlayIntegrityLevel {
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            PlayIntegrityLevel::None => "NONE",
            PlayIntegrityLevel::Basic => "MEETS_BASIC_INTEGRITY",
            PlayIntegrityLevel::Device => "MEETS_DEVICE_INTEGRITY",
            PlayIntegrityLevel::Strong => "MEETS_STRONG_INTEGRITY",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AvbBootState {
    /// Open/signed Native Linux boot (U-Boot / Tow-Boot / systemd-boot + LUKS2 FDE).
    LinuxNativeLuks2,
    /// Relocked with user/OSmund custom AVB key (`avb_custom_key` + Titan M2 / StrongBox).
    YellowCustomAvbRelocked,
    /// Factory locked with OEM key (Companion locked-bootloader mode only).
    GreenFactoryLocked,
    /// Unlocked Android bootloader without LUKS2/Linux ownership — flagged by SecurityAuditor.
    OrangeUnlocked,
}

impl AvbBootState {
    #[inline]
    pub const fn label(self) -> &'static str {
        match self {
            AvbBootState::LinuxNativeLuks2 => "NATIVE-LINUX (Signed Linux Boot + LUKS2 FDE)",
            AvbBootState::YellowCustomAvbRelocked => {
                "YELLOW (Custom AVB Relocked + Hardware Root of Trust)"
            }
            AvbBootState::GreenFactoryLocked => "GREEN (OEM Factory Verified Boot)",
            AvbBootState::OrangeUnlocked => "ORANGE (Unlocked Bootloader — Unverified)",
        }
    }

    #[inline]
    pub const fn verified_for_on_phone_hce(self) -> bool {
        matches!(
            self,
            AvbBootState::GreenFactoryLocked | AvbBootState::YellowCustomAvbRelocked
        )
    }

    #[inline]
    pub const fn expected_play_integrity(self) -> PlayIntegrityLevel {
        match self {
            AvbBootState::GreenFactoryLocked => PlayIntegrityLevel::Strong,
            AvbBootState::YellowCustomAvbRelocked => PlayIntegrityLevel::Basic,
            AvbBootState::LinuxNativeLuks2 | AvbBootState::OrangeUnlocked => {
                PlayIntegrityLevel::None
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UkPaymentRail {
    GarminPayDirect,
    FidesmoPayCurve,
    SandboxCurveHceExperimental,
    CurvePayHostHce,
    GoogleWalletStock,
    BarclaysContactlessMobile,
    DirectUkBankHce,
    LinuxNeardLibnfcHce,
    PhysicalContactlessCard,
}

impl UkPaymentRail {
    pub const ALL: [UkPaymentRail; 9] = [
        UkPaymentRail::GarminPayDirect,
        UkPaymentRail::FidesmoPayCurve,
        UkPaymentRail::SandboxCurveHceExperimental,
        UkPaymentRail::CurvePayHostHce,
        UkPaymentRail::GoogleWalletStock,
        UkPaymentRail::BarclaysContactlessMobile,
        UkPaymentRail::DirectUkBankHce,
        UkPaymentRail::LinuxNeardLibnfcHce,
        UkPaymentRail::PhysicalContactlessCard,
    ];

    #[inline]
    pub const fn id(self) -> &'static str {
        match self {
            UkPaymentRail::GarminPayDirect => "garmin-pay-direct",
            UkPaymentRail::FidesmoPayCurve => "fidesmo-pay-curve",
            UkPaymentRail::SandboxCurveHceExperimental => "sandbox-curve-hce-experimental",
            UkPaymentRail::CurvePayHostHce => "curve-pay-host-hce",
            UkPaymentRail::GoogleWalletStock => "google-wallet-stock",
            UkPaymentRail::BarclaysContactlessMobile => "barclays-contactless-mobile",
            UkPaymentRail::DirectUkBankHce => "direct-uk-bank-hce",
            UkPaymentRail::LinuxNeardLibnfcHce => "linux-neard-libnfc-hce",
            UkPaymentRail::PhysicalContactlessCard => "physical-contactless-card",
        }
    }

    #[inline]
    pub const fn display_name(self) -> &'static str {
        match self {
            UkPaymentRail::GarminPayDirect => {
                "Garmin Pay (Decoupled Watch EMV SE — 100% Native Linux Ready)"
            }
            UkPaymentRail::FidesmoPayCurve => {
                "Fidesmo Pay Passive Wearable (Ring/Strap via Curve — 100% Native Linux Ready)"
            }
            UkPaymentRail::SandboxCurveHceExperimental => {
                "Curve Pay inside Native-Linux Android Sandbox (Experimental NCI Bridge)"
            }
            UkPaymentRail::CurvePayHostHce => {
                "Curve Pay (Host Android HCE — Transitional AVB Only)"
            }
            UkPaymentRail::GoogleWalletStock => {
                "Google Wallet (Requires OEM STRONG_INTEGRITY — Locked Stock Only)"
            }
            UkPaymentRail::BarclaysContactlessMobile => {
                "Barclays Contactless Mobile (Discontinued)"
            }
            UkPaymentRail::DirectUkBankHce => {
                "Direct UK Bank Android HCE (Monzo/Starling/Nationwide/etc.)"
            }
            UkPaymentRail::LinuxNeardLibnfcHce => "Pure Linux NFC HCE (neard / libnfc)",
            UkPaymentRail::PhysicalContactlessCard => {
                "Physical Contactless Card (RFID Shield Sleeve)"
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaymentSandboxPolicy {
    pub forbid_integrity_spoofing: bool,
    pub require_device_unlock_for_nfc: bool,
    pub auto_disarm_after_secs: u32,
    pub block_background_nfc_polling: bool,
    pub block_mcp_on_payment_ui: bool,
    pub isolate_payment_profile: bool,
    pub allow_contacts_in_payment_profile: bool,
    pub allow_location_in_payment_profile: bool,
    pub spoofing_modules_detected: bool,
}

impl Default for PaymentSandboxPolicy {
    fn default() -> Self {
        Self {
            forbid_integrity_spoofing: true,
            require_device_unlock_for_nfc: true,
            auto_disarm_after_secs: 15,
            block_background_nfc_polling: true,
            block_mcp_on_payment_ui: true,
            isolate_payment_profile: true,
            allow_contacts_in_payment_profile: false,
            allow_location_in_payment_profile: false,
            spoofing_modules_detected: false,
        }
    }
}

impl PaymentSandboxPolicy {
    pub fn is_strictly_compliant(&self) -> bool {
        self.forbid_integrity_spoofing
            && !self.spoofing_modules_detected
            && self.require_device_unlock_for_nfc
            && self.auto_disarm_after_secs > 0
            && self.auto_disarm_after_secs <= 30
            && self.block_background_nfc_polling
            && self.block_mcp_on_payment_ui
            && self.isolate_payment_profile
            && !self.allow_contacts_in_payment_profile
            && !self.allow_location_in_payment_profile
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaymentRailAssessment {
    pub rail: UkPaymentRail,
    pub works: bool,
    pub recommended: bool,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UkPaymentEvaluation {
    pub device_codename: String,
    pub track: MobileTrack,
    pub boot_state: AvbBootState,
    pub play_integrity: PlayIntegrityLevel,
    pub primary_recommendation: UkPaymentRail,
    pub privacy_max_recommendation: UkPaymentRail,
    pub assessments: Vec<PaymentRailAssessment>,
}

/// Evaluates every UK contactless payment rail honestly for ANY phone & track.
pub fn evaluate_uk_payments(
    device: &DeviceProfile,
    track: MobileTrack,
    boot_state: AvbBootState,
) -> UkPaymentEvaluation {
    let integrity = boot_state.expected_play_integrity();
    let has_host_hce = match track {
        MobileTrack::TransitionalAvb => {
            device.hce_capable_track_a && boot_state.verified_for_on_phone_hce()
        }
        MobileTrack::CompanionLocked => boot_state == AvbBootState::GreenFactoryLocked,
        MobileTrack::NativeMainline | MobileTrack::NativeHalium => false,
    };

    let mut assessments = Vec::with_capacity(UkPaymentRail::ALL.len());
    for rail in UkPaymentRail::ALL {
        let (works, reason) = match rail {
            UkPaymentRail::GarminPayDirect => (
                true,
                "WORKS 100% ON NATIVE LINUX (ANY PHONE): discrete watch EMV Secure Element; direct UK banks include Starling, Monzo, Chase UK, Revolut, Santander & Curve (phone NFC stays OFF).".into(),
            ),
            UkPaymentRail::FidesmoPayCurve => (
                true,
                "WORKS 100% ON NATIVE LINUX (ANY PHONE): battery-free passive EMV ring/watch-strap; pairs via Curve in the UK today.".into(),
            ),
            UkPaymentRail::SandboxCurveHceExperimental => (
                false,
                "EXPERIMENTAL / NOT DAILY-READY: even with Waydroid/KVM + osmund-nfcd NCI ISO-DEP passthrough inside Native Linux, Curve's anti-tamper/container checks reject unspoofed sandboxes unpredictably, and OSmund forbids spoofing.".into(),
            ),
            UkPaymentRail::CurvePayHostHce => {
                if has_host_hce {
                    (
                        true,
                        "Works in UK via host Android HCE (Transitional AVB / Companion modes only); isolate inside osmund-payments profile with NFC-on-unlock.".into(),
                    )
                } else {
                    (
                        false,
                        "Requires host Android HCE runtime; on Native Linux host use decoupled Garmin Pay / Fidesmo wearable instead.".into(),
                    )
                }
            }
            UkPaymentRail::GoogleWalletStock => {
                if track == MobileTrack::CompanionLocked && integrity == PlayIntegrityLevel::Strong {
                    (
                        true,
                        "Works only on untouched stock factory-locked Companion mode (Google telemetry trade-off).".into(),
                    )
                } else {
                    (
                        false,
                        format!(
                            "Blocked: Google Wallet demands OEM-certified DEVICE/STRONG_INTEGRITY, whereas {} produces {}. Never works inside Waydroid/KVM or Native Linux; OSmund forbids spoofing.",
                            boot_state.label(),
                            integrity.as_str()
                        ),
                    )
                }
            }
            UkPaymentRail::BarclaysContactlessMobile => (
                false,
                "Discontinued by Barclays (migrated to Google Pay).".into(),
            ),
            UkPaymentRail::DirectUkBankHce => (
                false,
                "No major UK bank (Monzo, Starling, Nationwide, NatWest, Lloyds, HSBC, Chase) ships standalone HCE tap-to-pay today.".into(),
            ),
            UkPaymentRail::LinuxNeardLibnfcHce => (
                false,
                "Cryptographically blocked: Visa VTS & Mastercard MDES will not provision EMV SUK/LUK payment tokens to uncertified open-source neard/libnfc daemons.".into(),
            ),
            UkPaymentRail::PhysicalContactlessCard => (
                true,
                "Always works with zero OS dependency, zero phone telemetry, and zero battery risk.".into(),
            ),
        };

        assessments.push(PaymentRailAssessment {
            rail,
            works,
            recommended: false,
            reason,
        });
    }

    let primary_recommendation = match track {
        MobileTrack::NativeMainline | MobileTrack::NativeHalium => UkPaymentRail::GarminPayDirect,
        MobileTrack::TransitionalAvb if has_host_hce => UkPaymentRail::CurvePayHostHce,
        MobileTrack::CompanionLocked if integrity == PlayIntegrityLevel::Strong => {
            UkPaymentRail::GoogleWalletStock
        }
        _ => UkPaymentRail::GarminPayDirect,
    };
    let privacy_max_recommendation = UkPaymentRail::GarminPayDirect;

    for item in &mut assessments {
        if item.rail == primary_recommendation || item.rail == privacy_max_recommendation {
            item.recommended = item.works;
        }
    }

    UkPaymentEvaluation {
        device_codename: device.codename.clone(),
        track,
        boot_state,
        play_integrity: integrity,
        primary_recommendation,
        privacy_max_recommendation,
        assessments,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UkBankAppStatus {
    pub bank: &'static str,
    pub linux_web_pwa_works: bool,
    pub sandbox_app_viability: &'static str,
    pub direct_garmin_pay: bool,
    pub notes: &'static str,
}

/// Verified 2026 UK banking compatibility on Native OSmund Mobile Linux (+ Bubblewrap Web PWA / Android Sandbox).
pub const UK_BANK_COMPATIBILITY: [UkBankAppStatus; 9] = [
    UkBankAppStatus {
        bank: "Monzo",
        linux_web_pwa_works: true,
        sandbox_app_viability: "partial (microG)",
        direct_garmin_pay: true,
        notes: "Direct Garmin Pay works 100% independently of phone OS; emergency web access & sandboxed app.",
    },
    UkBankAppStatus {
        bank: "Starling Bank",
        linux_web_pwa_works: true,
        sandbox_app_viability: "partial (microG)",
        direct_garmin_pay: true,
        notes: "Direct Garmin Pay works 100% independently of phone OS; full online banking via Bubblewrap browser.",
    },
    UkBankAppStatus {
        bank: "Nationwide",
        linux_web_pwa_works: true,
        sandbox_app_viability: "partial (microG)",
        direct_garmin_pay: false,
        notes: "Full web banking in Bubblewrap browser (card reader); use Fidesmo/Garmin via Curve for contactless.",
    },
    UkBankAppStatus {
        bank: "NatWest / RBS",
        linux_web_pwa_works: true,
        sandbox_app_viability: "partial (microG)",
        direct_garmin_pay: false,
        notes: "Full web banking in Bubblewrap browser; use Fidesmo/Garmin via Curve for contactless.",
    },
    UkBankAppStatus {
        bank: "Chase UK",
        linux_web_pwa_works: false,
        sandbox_app_viability: "app-only (check microG)",
        direct_garmin_pay: true,
        notes: "App-only bank, but supports direct Garmin Pay once provisioned.",
    },
    UkBankAppStatus {
        bank: "Revolut",
        linux_web_pwa_works: true,
        sandbox_app_viability: "partial (microG)",
        direct_garmin_pay: true,
        notes: "Web portal + direct Garmin Pay support.",
    },
    UkBankAppStatus {
        bank: "Barclays",
        linux_web_pwa_works: true,
        sandbox_app_viability: "blocked in container",
        direct_garmin_pay: false,
        notes: "Use Barclays web banking in Bubblewrap browser (PINsentry); Contactless Mobile discontinued.",
    },
    UkBankAppStatus {
        bank: "HSBC UK",
        linux_web_pwa_works: true,
        sandbox_app_viability: "blocked in container",
        direct_garmin_pay: false,
        notes: "Use HSBC web banking in Bubblewrap browser (physical Digital Secure Key).",
    },
    UkBankAppStatus {
        bank: "Lloyds / Halifax / Bank of Scotland",
        linux_web_pwa_works: true,
        sandbox_app_viability: "blocked in container",
        direct_garmin_pay: false,
        notes: "Strict anti-tamper blocks Linux containers; full web banking works cleanly in Bubblewrap browser.",
    },
];
