#![forbid(unsafe_code)]
//! `osmund-mobile`: hardware-agnostic OSmund Mobile pillar implementing shared traits from
//! `osmund-core`, `osmund-mcp`, and `osmund-doctor-core` for **any smartphone** — with
//! Google Pixel 6 Pro (`google-raven`, Tensor GS101) as Reference Device #1 alongside
//! Pixel 8/9/10, Qualcomm mainline devices (Fairphone 5 / SHIFTphone 8 / OnePlus 6),
//! open-hardware Linux phones (PinePhone Pro / Librem 5), and universal ARM64 onboarding.

pub mod bench;
pub mod device;
pub mod doctor;
pub mod mcp;
pub mod payments;
pub mod power;
pub mod shell_wm;

use std::cell::RefCell;

use osmund_core::{
    builtin_osmund_themes, resolve_theme, AuditFinding, AuditReport, CePlusControl, ControlStatus,
    HealthSnapshot, OsAdapter, OsKind, SecurityAuditor, SystemSnapshot, ThemePalette, ThemeTarget,
    CE_PLUS_STANDARD, OSMUND_ADMIRALTY,
};

use crate::device::{DeviceProfile, MobileTrack};
use crate::payments::{
    evaluate_uk_payments, AvbBootState, PaymentSandboxPolicy, UkPaymentEvaluation,
};
use crate::power::{evaluate_power_budget, PowerBudgetReport, PowerTelemetry};

/// Canonical OSmund Mobile device adapter implementing `OsAdapter`, `ThemeTarget`, and `SecurityAuditor`.
pub struct MobileAdapter {
    device: DeviceProfile,
    track: MobileTrack,
    boot_state: AvbBootState,
    current_date_iso: String,
    active_theme_id: RefCell<String>,
    telemetry_disabled: bool,
    firewall_enabled: bool,
    disk_encryption_active: bool,
    payment_policy: PaymentSandboxPolicy,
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
            telemetry_disabled: true,
            firewall_enabled: true,
            disk_encryption_active: true,
            payment_policy: PaymentSandboxPolicy::default(),
            power_telemetry,
            snapshots: RefCell::new(Vec::new()),
        }
    }

    pub fn with_date(mut self, iso_date: impl Into<String>) -> Self {
        self.current_date_iso = iso_date.into();
        self
    }

    pub fn with_payment_policy(mut self, policy: PaymentSandboxPolicy) -> Self {
        self.payment_policy = policy;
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

    pub fn evaluate_payments(&self) -> UkPaymentEvaluation {
        evaluate_uk_payments(&self.device, self.track, self.boot_state)
    }

    pub fn evaluate_power(&self) -> PowerBudgetReport {
        evaluate_power_budget(&self.device, &self.power_telemetry)
    }

    pub fn active_palette(&self) -> &'static ThemePalette {
        let id = self.active_theme_id.borrow();
        resolve_theme(&id).unwrap_or(&OSMUND_ADMIRALTY)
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
        // OSmund Mobile runs a Linux kernel across all tracks (AVF ARM64 VM or bare-metal mainline).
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
            MobileTrack::TrackA | MobileTrack::TrackD => "avf-rootfs",
            MobileTrack::TrackB => "ab-slot-btrfs",
            MobileTrack::TrackC => "halium-rootfs",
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
        let fw_status = if self.firewall_enabled {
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

        let sandbox_status = if !self.payment_policy.forbid_integrity_spoofing
            || self.payment_policy.spoofing_modules_detected
        {
            ControlStatus::Fail
        } else if self.payment_policy.is_strictly_compliant() {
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
                        "Default-deny mobile firewall + Tailscale-only MCP ({})",
                        self.track.as_str()
                    ),
                },
                AuditFinding {
                    control: CePlusControl::DiskEncryption,
                    status: enc_status,
                    evidence: format!(
                        "FBE/LUKS2 active; boot={}, HSM={}",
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
                            "Active vendor & OSmund security update stream until {}",
                            self.device.vendor_eol_date
                        )
                    },
                },
                AuditFinding {
                    control: CePlusControl::ZeroTelemetry,
                    status: telemetry_status,
                    evidence:
                        "Zero analytics, zero central account, local AI sleeping at 0 MiB idle"
                            .into(),
                },
                AuditFinding {
                    control: CePlusControl::LeastPrivilegeSandbox,
                    status: sandbox_status,
                    evidence: if self.payment_policy.spoofing_modules_detected {
                        "FAIL: Play Integrity spoofing / leaked keybox module detected (forbidden by TRUST.md)"
                            .into()
                    } else {
                        format!(
                            "Isolated payment profile (NFC-on-unlock={}, auto-disarm={}s, MCP blocked on payment UI)",
                            self.payment_policy.require_device_unlock_for_nfc,
                            self.payment_policy.auto_disarm_after_secs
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
