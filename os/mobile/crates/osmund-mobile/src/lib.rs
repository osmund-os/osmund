#![forbid(unsafe_code)]
//! `osmund-mobile`: hardware-agnostic **Native Linux** OSmund Mobile pillar implementing
//! shared traits from `osmund-core`, `osmund-mcp`, `osmund-doctor-core`, and `osmund-abi-core`
//! for **any smartphone** — featuring zero-emulation Apple iOS (`.ipa` Mach-O) & Android
//! (`.apk` ART-AOT ELF64) per-app Bubblewrap/seccomp sandboxes, unified Apple `.pkpass` &
//! Google Wallet support, Apple-grade Liquid Glass QML UI, and `0 MiB` idle local AI.

pub mod app_runtime;
pub mod bench;
pub mod daemon;
pub mod device;
pub mod doctor;
pub mod good_part;
pub mod mcp;
pub mod mcp_server;
pub mod nfcd;
pub mod ota;
pub mod payments;
pub mod power;
pub mod privacy;
pub mod safe_area;
pub mod sandbox;
pub mod semantic_ui;
pub mod shell_wm;
pub mod wallet;
pub mod wifi_qr;

use std::cell::RefCell;

pub use osmund_core::biometrics::{
    biometric_capability_json, verify_biometric_user, BiometricCapability,
    BiometricKind as CoreBiometricKind, BiometricProvider, BiometricVerifyOutcome,
};
use osmund_core::{
    builtin_osmund_themes, resolve_theme, AuditFinding, AuditReport, CePlusControl, ControlStatus,
    HealthSnapshot, OsAdapter, OsKind, OsPaths, SecurityAuditor, SystemSnapshot, ThemePalette,
    ThemeTarget, CE_PLUS_STANDARD, OSMUND_ADMIRALTY,
};

use crate::app_runtime::{AppEcosystem, MobileNativeAotHost, PerAppSandboxSpec};
use crate::device::{DeviceProfile, MobileTrack};
use crate::payments::{
    evaluate_uk_payments, AvbBootState, PaymentSandboxPolicy, UkPaymentEvaluation,
};
use crate::power::{evaluate_power_budget, PowerBudgetReport, PowerTelemetry};
use crate::sandbox::{assess_android_sandbox, AndroidSandboxPolicy, SandboxCapabilityAssessment};
use crate::wallet::{evaluate_google_and_apple_wallet, GoogleWalletSupportReport};

/// Canonical OSmund Mobile device adapter implementing `OsAdapter`, `ThemeTarget`, and `SecurityAuditor`.
pub struct MobileAdapter {
    device: DeviceProfile,
    track: MobileTrack,
    boot_state: AvbBootState,
    current_date_iso: String,
    active_theme_id: RefCell<String>,
    liquid_glass_enabled: bool,
    telemetry_disabled: bool,
    firewall_enabled: bool,
    disk_encryption_active: bool,
    payment_policy: PaymentSandboxPolicy,
    android_sandbox_policy: AndroidSandboxPolicy,
    power_telemetry: PowerTelemetry,
    snapshots: RefCell<Vec<SystemSnapshot>>,
}

impl MobileAdapter {
    /// Creates a compliant OSmund Mobile adapter for any phone profile and deployment track.
    pub fn new(device: DeviceProfile, track: MobileTrack, boot_state: AvbBootState) -> Self {
        let power_telemetry = PowerTelemetry::compliant_for(&device);
        let default_theme = OSMUND_ADMIRALTY.id.to_string();
        Self {
            device,
            track,
            boot_state,
            current_date_iso: "2026-12-29".into(),
            active_theme_id: RefCell::new(default_theme),
            liquid_glass_enabled: true,
            telemetry_disabled: true,
            firewall_enabled: true,
            disk_encryption_active: true,
            payment_policy: PaymentSandboxPolicy::default(),
            android_sandbox_policy: AndroidSandboxPolicy::default(),
            power_telemetry,
            snapshots: RefCell::new(Vec::new()),
        }
    }

    pub fn with_date(mut self, iso_date: impl Into<String>) -> Self {
        self.current_date_iso = iso_date.into();
        self
    }

    pub fn with_liquid_glass(mut self, enabled: bool) -> Self {
        self.liquid_glass_enabled = enabled;
        self
    }

    pub fn with_payment_policy(mut self, policy: PaymentSandboxPolicy) -> Self {
        self.payment_policy = policy;
        self
    }

    pub fn with_android_sandbox_policy(mut self, policy: AndroidSandboxPolicy) -> Self {
        self.android_sandbox_policy = policy;
        self
    }

    pub fn with_power_telemetry(mut self, telemetry: PowerTelemetry) -> Self {
        self.power_telemetry = telemetry;
        self
    }

    pub fn with_telemetry_disabled(mut self, disabled: bool) -> Self {
        self.telemetry_disabled = disabled;
        self
    }

    pub fn device(&self) -> &DeviceProfile {
        &self.device
    }

    pub fn track(&self) -> MobileTrack {
        self.track
    }

    pub fn boot_state(&self) -> AvbBootState {
        self.boot_state
    }

    pub fn liquid_glass_enabled(&self) -> bool {
        self.liquid_glass_enabled
    }

    pub fn android_sandbox_policy(&self) -> &AndroidSandboxPolicy {
        &self.android_sandbox_policy
    }

    pub fn aot_host(&self) -> MobileNativeAotHost {
        MobileNativeAotHost::new()
    }

    pub fn default_app_sandbox(&self, ecosystem: AppEcosystem, app_id: &str) -> PerAppSandboxSpec {
        PerAppSandboxSpec::hardened_default(ecosystem, app_id)
    }

    pub fn evaluate_payments(&self) -> UkPaymentEvaluation {
        evaluate_uk_payments(&self.device, self.track, self.boot_state)
    }

    pub fn evaluate_wallet(&self) -> GoogleWalletSupportReport {
        evaluate_google_and_apple_wallet(&self.device, self.track, self.boot_state)
    }

    pub fn evaluate_android_sandbox(&self) -> SandboxCapabilityAssessment {
        assess_android_sandbox(&self.device, self.track, &self.android_sandbox_policy)
    }

    pub fn evaluate_power(&self) -> PowerBudgetReport {
        evaluate_power_budget(&self.device, &self.power_telemetry)
    }

    pub fn active_palette(&self) -> &'static ThemePalette {
        let id = self.active_theme_id.borrow();
        resolve_theme(&id).unwrap_or(&OSMUND_ADMIRALTY)
    }

    /// Resolves canonical OSmund Mobile config, runtime, and state paths via `osmund-core`.
    pub fn mobile_paths(&self, home: &str) -> OsPaths {
        OsPaths::resolve(OsKind::Linux, home, None, None, None)
    }
}

impl ThemeTarget for MobileAdapter {
    fn apply_theme(&self, palette: &ThemePalette) -> Result<(), String> {
        if !palette.has_valid_hex_tokens() {
            return Err(format!("invalid colour tokens in theme {}", palette.id));
        }
        *self.active_theme_id.borrow_mut() = palette.id.to_string();
        Ok(())
    }

    fn current_theme_id(&self) -> Result<String, String> {
        Ok(self.active_theme_id.borrow().clone())
    }
}

impl OsAdapter for MobileAdapter {
    fn os_kind(&self) -> OsKind {
        OsKind::Linux
    }

    fn health_snapshot(&self) -> Result<HealthSnapshot, String> {
        Ok(HealthSnapshot {
            os: OsKind::Linux,
            hostname: format!("osmund-mobile-{}", self.device.codename),
            idle_ram_mb: self.power_telemetry.osmund_idle_ram_mb,
            telemetry_disabled: self.telemetry_disabled,
            active_theme_id: self.current_theme_id()?,
        })
    }

    fn list_snapshots(&self) -> Result<Vec<SystemSnapshot>, String> {
        Ok(self.snapshots.borrow().clone())
    }

    fn create_snapshot(&self, description: &str) -> Result<SystemSnapshot, String> {
        let mut snaps = self.snapshots.borrow_mut();
        let next = snaps.len() + 1;
        let prefix = match self.track {
            MobileTrack::NativeMainline => "btrfs-native-mainline",
            MobileTrack::NativeHalium => "btrfs-native-halium",
            MobileTrack::TransitionalAvb | MobileTrack::CompanionLocked => "avf-rootfs",
        };
        let snap = SystemSnapshot {
            id: format!("{prefix}-{next:04}"),
            created_utc: format!("{}T00:00:00Z", self.current_date_iso),
            description: description.to_string(),
        };
        snaps.push(snap.clone());
        Ok(snap)
    }
}

impl SecurityAuditor for MobileAdapter {
    fn audit_ce_plus(&self) -> Result<AuditReport, String> {
        let fw_status = if self.firewall_enabled && self.android_sandbox_policy.isolated_netns {
            ControlStatus::Pass
        } else {
            ControlStatus::Fail
        };

        let enc_status =
            if self.disk_encryption_active && self.boot_state != AvbBootState::OrangeUnlocked {
                ControlStatus::Pass
            } else if self.disk_encryption_active {
                ControlStatus::Warn
            } else {
                ControlStatus::Fail
            };

        let updates_status = if self.device.is_vendor_eol(&self.current_date_iso) {
            ControlStatus::Warn
        } else {
            ControlStatus::Pass
        };

        let telemetry_status = if self.telemetry_disabled {
            ControlStatus::Pass
        } else {
            ControlStatus::Fail
        };

        let wx_ok = MobileNativeAotHost::verify_wx_policy();
        let sandbox_status = if !wx_ok
            || !self.payment_policy.forbid_integrity_spoofing
            || self.payment_policy.spoofing_modules_detected
            || !self.android_sandbox_policy.forbid_integrity_spoofing
            || self.android_sandbox_policy.mount_host_home
            || self.android_sandbox_policy.allow_privileged_gms
        {
            ControlStatus::Fail
        } else if self.payment_policy.is_strictly_compliant()
            && self.android_sandbox_policy.is_zero_trust_compliant()
        {
            ControlStatus::Pass
        } else {
            ControlStatus::Warn
        };

        Ok(AuditReport {
            os: OsKind::Linux,
            standard: CE_PLUS_STANDARD,
            findings: vec![
                AuditFinding {
                    control: CePlusControl::Firewall,
                    status: fw_status,
                    evidence: format!(
                        "Default-deny nftables firewall + isolated per-app netns + Tailscale-only MCP ({})",
                        self.track.as_str()
                    ),
                },
                AuditFinding {
                    control: CePlusControl::DiskEncryption,
                    status: enc_status,
                    evidence: format!(
                        "LUKS2/FBE active; boot={}, HSM={}",
                        self.boot_state.label(),
                        self.device.hardware_security_module
                    ),
                },
                AuditFinding {
                    control: CePlusControl::SecurityUpdates,
                    status: updates_status,
                    evidence: if self.device.is_vendor_eol(&self.current_date_iso) {
                        format!(
                            "Vendor firmware EOL passed ({}); {}",
                            self.device.vendor_eol_date, self.device.eol_advisory
                        )
                    } else {
                        format!(
                            "Active kernel & OSmund security update stream until {}",
                            self.device.vendor_eol_date
                        )
                    },
                },
                AuditFinding {
                    control: CePlusControl::ZeroTelemetry,
                    status: telemetry_status,
                    evidence: "Zero analytics, zero central account, local AI sleeping at 0 MiB idle"
                        .into(),
                },
                AuditFinding {
                    control: CePlusControl::LeastPrivilegeSandbox,
                    status: sandbox_status,
                    evidence: if self.payment_policy.spoofing_modules_detected {
                        "FAIL: Play Integrity spoofing / leaked keybox module detected (forbidden by TRUST.md)"
                            .into()
                    } else if self.android_sandbox_policy.mount_host_home {
                        "FAIL: App sandbox must never mount host /home directory".into()
                    } else {
                        format!(
                            "Native Linux host + zero-emulation Apple/Android AOT bwrap/seccomp W^X sandboxes (backend={}, freezer={}, host_home=false)",
                            self.android_sandbox_policy.backend.as_str(),
                            self.android_sandbox_policy.freeze_on_background
                        )
                    },
                },
            ],
        })
    }
}

/// Returns the canonical built-in OSmund themes directly from `osmund-core`.
pub fn canonical_mobile_themes() -> [&'static ThemePalette; 2] {
    builtin_osmund_themes()
}
