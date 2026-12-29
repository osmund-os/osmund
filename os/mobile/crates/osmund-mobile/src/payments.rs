#![forbid(unsafe_code)]
//! Cryptographically honest UK contactless tap-to-pay & attestation evaluation engine.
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
    /// Factory locked with OEM key (Stock OS / Track D).
    GreenFactoryLocked,
    /// Relocked with user/OSmund custom AVB key (`avb_custom_key` + Titan M2 / StrongBox).
    YellowCustomAvbRelocked,
    /// Open bootloader (U-Boot / Tow-Boot + LUKS2 on Linux-first hardware).
    LinuxOpenBootLuks2,
    /// Unlocked Android bootloader — weak physical integrity, rejected for on-phone payments.
    OrangeUnlocked,
}

impl AvbBootState {
    #[inline]
    pub const fn label(self) -> &'static str {
        match self {
            AvbBootState::GreenFactoryLocked => "GREEN (OEM Factory Verified Boot)",
            AvbBootState::YellowCustomAvbRelocked => {
                "YELLOW (Custom AVB Relocked + Hardware Root of Trust)"
            }
            AvbBootState::LinuxOpenBootLuks2 => "LINUX-OPEN (U-Boot/Tow-Boot + LUKS2 FDE)",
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
            // Custom AVB relocked passes BASIC with Sandboxed Google Play, NEVER DEVICE/STRONG.
            AvbBootState::YellowCustomAvbRelocked => PlayIntegrityLevel::Basic,
            AvbBootState::LinuxOpenBootLuks2 | AvbBootState::OrangeUnlocked => {
                PlayIntegrityLevel::None
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UkPaymentRail {
    CurvePayHce,
    GarminPayDirect,
    FidesmoPayCurve,
    GoogleWalletStock,
    BarclaysContactlessMobile,
    DirectUkBankHce,
    LinuxNeardLibnfcHce,
    PhysicalContactlessCard,
}

impl UkPaymentRail {
    pub const ALL: [UkPaymentRail; 8] = [
        UkPaymentRail::CurvePayHce,
        UkPaymentRail::GarminPayDirect,
        UkPaymentRail::FidesmoPayCurve,
        UkPaymentRail::GoogleWalletStock,
        UkPaymentRail::BarclaysContactlessMobile,
        UkPaymentRail::DirectUkBankHce,
        UkPaymentRail::LinuxNeardLibnfcHce,
        UkPaymentRail::PhysicalContactlessCard,
    ];

    #[inline]
    pub const fn id(self) -> &'static str {
        match self {
            UkPaymentRail::CurvePayHce => "curve-pay-hce",
            UkPaymentRail::GarminPayDirect => "garmin-pay-direct",
            UkPaymentRail::FidesmoPayCurve => "fidesmo-pay-curve",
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
            UkPaymentRail::CurvePayHce => "Curve Pay (UK Android HCE)",
            UkPaymentRail::GarminPayDirect => "Garmin Pay (Decoupled Watch EMV SE)",
            UkPaymentRail::FidesmoPayCurve => "Fidesmo Pay Passive Wearable (Ring/Strap via Curve)",
            UkPaymentRail::GoogleWalletStock => "Google Wallet (Requires OEM STRONG_INTEGRITY)",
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
    let has_on_phone_hce = match track {
        MobileTrack::TrackA => device.hce_capable_track_a && boot_state.verified_for_on_phone_hce(),
        MobileTrack::TrackD => boot_state == AvbBootState::GreenFactoryLocked,
        MobileTrack::TrackB | MobileTrack::TrackC => false,
    };

    let mut assessments = Vec::with_capacity(UkPaymentRail::ALL.len());
    for rail in UkPaymentRail::ALL {
        let (works, reason) = match rail {
            UkPaymentRail::CurvePayHce => {
                if has_on_phone_hce {
                    (
                        true,
                        "Works reliably in UK via Android HCE without Google Wallet or STRONG_INTEGRITY; isolate inside osmund-payments profile with NFC-on-unlock (Curve KYC intermediary trade-off).".into(),
                    )
                } else if !track.has_android_hce_runtime() {
                    (
                        false,
                        "Requires Android HCE runtime (unavailable on pure mainline Linux / Halium).".into(),
                    )
                } else {
                    (
                        false,
                        "Blocked by unlocked bootloader or missing on-phone HCE NFC support.".into(),
                    )
                }
            }
            UkPaymentRail::GarminPayDirect => (
                true,
                "Works reliably on ANY phone OS via discrete watch Secure Element; direct UK issuers include Starling, Monzo, Chase UK, Revolut, Santander & Curve (phone NFC stays OFF).".into(),
            ),
            UkPaymentRail::FidesmoPayCurve => (
                true,
                "Works reliably on ANY phone OS via battery-free passive EMV ring/strap; requires Curve bridge in the UK today.".into(),
            ),
            UkPaymentRail::GoogleWalletStock => {
                if track == MobileTrack::TrackD && integrity == PlayIntegrityLevel::Strong {
                    (
                        true,
                        "Works natively on Track D because OEM factory-locked STRONG_INTEGRITY is preserved (Google telemetry trade-off).".into(),
                    )
                } else {
                    (
                        false,
                        format!(
                            "Blocked: Google Wallet demands OEM-certified DEVICE/STRONG_INTEGRITY, whereas {} produces {}. OSmund forbids spoofing.",
                            boot_state.label(),
                            integrity.as_str()
                        ),
                    )
                }
            }
            UkPaymentRail::BarclaysContactlessMobile => (
                false,
                "Discontinued by Barclays (migrated to Google Pay; Barclays banking app still works in Track A Owner profile).".into(),
            ),
            UkPaymentRail::DirectUkBankHce => (
                false,
                "No major UK bank (Monzo, Starling, Nationwide, NatWest, Lloyds, HSBC, Chase) ships standalone Android HCE tap-to-pay today.".into(),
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
        MobileTrack::TrackA if has_on_phone_hce => UkPaymentRail::CurvePayHce,
        MobileTrack::TrackD if integrity == PlayIntegrityLevel::Strong => {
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
    pub track_a_works: bool,
    pub owner_profile_required: bool,
    pub direct_garmin_pay: bool,
    pub notes: &'static str,
}

/// Verified 2026 UK banking app compatibility table for Track A (Hardened Relocked-AVB + Sandboxed Play).
pub const UK_BANK_COMPATIBILITY: [UkBankAppStatus; 9] = [
    UkBankAppStatus {
        bank: "Monzo",
        track_a_works: true,
        owner_profile_required: false,
        direct_garmin_pay: true,
        notes: "Works with Sandboxed Google Play; supports direct Garmin Pay & Curve Pay.",
    },
    UkBankAppStatus {
        bank: "Starling Bank",
        track_a_works: true,
        owner_profile_required: false,
        direct_garmin_pay: true,
        notes: "Works with Sandboxed Google Play; supports direct Garmin Pay & Curve Pay.",
    },
    UkBankAppStatus {
        bank: "Nationwide",
        track_a_works: true,
        owner_profile_required: false,
        direct_garmin_pay: false,
        notes: "Works with Sandboxed Google Play; use Curve Pay for on-phone contactless.",
    },
    UkBankAppStatus {
        bank: "NatWest / RBS",
        track_a_works: true,
        owner_profile_required: false,
        direct_garmin_pay: false,
        notes: "Works with Sandboxed Google Play; use Curve Pay for on-phone contactless.",
    },
    UkBankAppStatus {
        bank: "Chase UK",
        track_a_works: true,
        owner_profile_required: false,
        direct_garmin_pay: true,
        notes: "Works with Sandboxed Google Play; supports direct Garmin Pay & Curve Pay.",
    },
    UkBankAppStatus {
        bank: "Revolut",
        track_a_works: true,
        owner_profile_required: false,
        direct_garmin_pay: true,
        notes: "Works with Sandboxed Google Play; supports direct Garmin Pay & Curve Pay.",
    },
    UkBankAppStatus {
        bank: "Barclays",
        track_a_works: true,
        owner_profile_required: true,
        direct_garmin_pay: false,
        notes:
            "Requires Owner Profile + Sandboxed Google Play; Contactless Mobile was discontinued.",
    },
    UkBankAppStatus {
        bank: "HSBC UK",
        track_a_works: true,
        owner_profile_required: true,
        direct_garmin_pay: false,
        notes: "Requires Owner Profile + default system keyboard during login.",
    },
    UkBankAppStatus {
        bank: "Lloyds / Halifax / Bank of Scotland",
        track_a_works: false,
        owner_profile_required: true,
        direct_garmin_pay: false,
        notes:
            "Frequently blocked on non-Google-certified OSes; use hardened mobile web or Track D.",
    },
];
