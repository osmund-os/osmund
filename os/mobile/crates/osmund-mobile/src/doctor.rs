#![forbid(unsafe_code)]
//! Mobile diagnostics & safe deterministic auto-repair (`osmund-doctor-core`).

use std::cell::RefCell;

use osmund_doctor_core::{DoctorFinding, DoctorFixer, DoctorProbe, RepairOutcome, Severity};

use crate::device::DeviceProfile;
use crate::payments::{AvbBootState, PaymentSandboxPolicy};
use crate::power::PowerTelemetry;

/// Mutable observable mobile health snapshot probed & repaired by `MobileDoctor`.
#[derive(Debug, Clone)]
pub struct MobileRuntimeState {
    pub current_date_iso: String,
    pub boot_state: AvbBootState,
    pub screen_locked: bool,
    pub nfc_armed: bool,
    pub hud_stale: bool,
    pub telemetry_packages: Vec<String>,
    pub payment_policy: PaymentSandboxPolicy,
    pub power: PowerTelemetry,
}

impl MobileRuntimeState {
    pub fn compliant_for(device: &DeviceProfile, boot_state: AvbBootState) -> Self {
        Self {
            current_date_iso: "2026-12-29".into(),
            boot_state,
            screen_locked: true,
            nfc_armed: false,
            hud_stale: false,
            telemetry_packages: Vec::new(),
            payment_policy: PaymentSandboxPolicy::default(),
            power: PowerTelemetry::compliant_for(device),
        }
    }
}

/// Mobile diagnostic probe & deterministic fixer for NFC safety, AI idle RAM, EOL advisories, and telemetry.
pub struct MobileDoctor {
    device: DeviceProfile,
    state: RefCell<MobileRuntimeState>,
}

impl MobileDoctor {
    pub fn new(device: DeviceProfile, state: MobileRuntimeState) -> Self {
        Self {
            device,
            state: RefCell::new(state),
        }
    }

    pub fn snapshot_state(&self) -> MobileRuntimeState {
        self.state.borrow().clone()
    }
}

impl DoctorProbe for MobileDoctor {
    fn probe_name(&self) -> &'static str {
        "osmund-mobile-doctor"
    }

    fn run(&self) -> Vec<DoctorFinding> {
        let s = self.state.borrow();
        let mut findings = Vec::new();

        if s.screen_locked && s.nfc_armed {
            findings.push(DoctorFinding {
                code: "mobile-nfc-armed-locked".into(),
                severity: Severity::Critical,
                summary: "NFC payment radio remained armed while screen is locked; disarming immediately.".into(),
                auto_fixable: true,
            });
        }

        if s.payment_policy.spoofing_modules_detected || !s.payment_policy.forbid_integrity_spoofing
        {
            findings.push(DoctorFinding {
                code: "mobile-integrity-spoofing".into(),
                severity: Severity::Critical,
                summary: "Play Integrity spoofing / leaked keybox hooks violate TRUST.md and break verified boot.".into(),
                auto_fixable: false,
            });
        }

        if s.boot_state == AvbBootState::OrangeUnlocked {
            findings.push(DoctorFinding {
                code: "mobile-unlocked-bootloader".into(),
                severity: Severity::Error,
                summary: format!(
                    "{} has an unlocked bootloader (ORANGE); relock with avb_custom_key or use Track D stock locked.",
                    self.device.display_name
                ),
                auto_fixable: false,
            });
        }

        if self.device.is_vendor_eol(&s.current_date_iso) {
            findings.push(DoctorFinding {
                code: "mobile-vendor-eol".into(),
                severity: Severity::Warn,
                summary: format!(
                    "{} vendor firmware EOL passed on {} — {}",
                    self.device.display_name, self.device.vendor_eol_date, self.device.eol_advisory
                ),
                auto_fixable: false,
            });
        }

        if (s.power.ai_model_loaded && s.power.ai_idle_secs >= 60)
            || (!s.power.ai_model_loaded && s.power.ai_idle_ram_mb > 0)
        {
            findings.push(DoctorFinding {
                code: "mobile-ai-idle-ram".into(),
                severity: Severity::Warn,
                summary: format!(
                    "Local OSmund AI is holding {} MiB while idle (budget: 0 MiB).",
                    s.power.ai_idle_ram_mb
                ),
                auto_fixable: true,
            });
        }

        if !s.telemetry_packages.is_empty() {
            findings.push(DoctorFinding {
                code: "mobile-telemetry-detected".into(),
                severity: Severity::Error,
                summary: format!(
                    "Telemetry package(s) detected: {}",
                    s.telemetry_packages.join(", ")
                ),
                auto_fixable: true,
            });
        }

        if s.hud_stale {
            findings.push(DoctorFinding {
                code: "mobile-hud-stale".into(),
                severity: Severity::Warn,
                summary: "Stale OSmund Mobile HUD overlay state detected.".into(),
                auto_fixable: true,
            });
        }

        findings
    }
}

impl DoctorFixer for MobileDoctor {
    fn can_fix(&self, code: &str) -> bool {
        matches!(
            code,
            "mobile-nfc-armed-locked"
                | "mobile-ai-idle-ram"
                | "mobile-telemetry-detected"
                | "mobile-hud-stale"
        )
    }

    fn fix(&self, code: &str) -> RepairOutcome {
        let mut s = self.state.borrow_mut();
        match code {
            "mobile-nfc-armed-locked" => {
                s.nfc_armed = false;
                RepairOutcome {
                    code: code.into(),
                    fixed: true,
                    detail: "Disarmed NFC controller immediately while screen locked.".into(),
                }
            }
            "mobile-ai-idle-ram" => {
                s.power.ai_model_loaded = false;
                s.power.ai_idle_ram_mb = 0;
                s.power.ai_idle_secs = 0;
                RepairOutcome {
                    code: code.into(),
                    fixed: true,
                    detail: "Unloaded idle local AI weights back to 0 MiB.".into(),
                }
            }
            "mobile-telemetry-detected" => {
                let removed = s.telemetry_packages.len();
                s.telemetry_packages.clear();
                RepairOutcome {
                    code: code.into(),
                    fixed: removed > 0,
                    detail: format!("Removed {removed} forbidden telemetry package(s)."),
                }
            }
            "mobile-hud-stale" => {
                s.hud_stale = false;
                RepairOutcome {
                    code: code.into(),
                    fixed: true,
                    detail: "Reset mobile HUD overlay state to idle.".into(),
                }
            }
            _ => RepairOutcome {
                code: code.into(),
                fixed: false,
                detail: "Requires manual owner action (security/lifecycle boundary).".into(),
            },
        }
    }
}
