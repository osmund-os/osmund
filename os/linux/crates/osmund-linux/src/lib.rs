//! `osmund-linux`: Ubuntu 26.04 LTS platform delta implementing shared traits from
//! `osmund-core`, `osmund-mcp`, and `osmund-doctor-core`.
//!
//! Consumes canonical themes (`OSMUND_ADMIRALTY`, `OSMUND_WHITE_CLIFFS`) and shared
//! `TakeoverGate` safety invariants without duplicating `core/` assets.

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};

use osmund_core::{
    builtin_osmund_themes, AuditFinding, AuditReport, CePlusControl, ControlStatus, HealthSnapshot,
    OsAdapter, OsKind, SecurityAuditor, SystemSnapshot, ThemePalette, ThemeTarget,
    OSMUND_ADMIRALTY,
};
use osmund_doctor_core::{DoctorFinding, DoctorFixer, DoctorProbe, RepairOutcome, Severity};
use osmund_mcp::{CancelReason, ComputerDriver, Observation, SafetyPolicy, TakeoverGate};

/// Canonical APT origin URI for OSmund Linux (Ubuntu 26.04 LTS).
pub const OSMUND_APT_URI: &str = "https://osmund.uk";

/// Legacy APT origin URI auto-migrated on upgrade via `migrate-apt-domain.sh`.
pub const LEGACY_OBUNTU_APT_URI: &str = "https://obuntu.dev";

/// Transitional mapping from legacy `obuntu-*` packages to `osmund-*`.
pub const PACKAGE_MIGRATION_MAP: [(&str, &str); 6] = [
    ("obuntu-core", "osmund-core"),
    ("obuntu-desktop", "osmund-desktop"),
    ("obuntu-security", "osmund-security"),
    ("obuntu-ai", "osmund-ai"),
    ("obuntu-phone", "osmund-phone"),
    ("obuntu-workstation", "osmund-workstation"),
];

/// Filesystem roots used by `LinuxAdapter`, overridable for offline/sandbox tests.
#[derive(Debug, Clone)]
pub struct LinuxPaths {
    pub state_dir: PathBuf,
    pub etc_dir: PathBuf,
    pub runtime_dir: PathBuf,
}

impl Default for LinuxPaths {
    fn default() -> Self {
        Self {
            state_dir: PathBuf::from("/var/lib/osmund"),
            etc_dir: PathBuf::from("/etc"),
            runtime_dir: PathBuf::from("/run/osmund"),
        }
    }
}

/// Ubuntu 26.04 LTS adapter (Hyprland + Quickshell + Btrfs/Snapper + CE+ v3.3.1).
pub struct LinuxAdapter {
    hostname: String,
    idle_ram_mb: u64,
    paths: LinuxPaths,
    snapshots: RefCell<Vec<SystemSnapshot>>,
}

impl LinuxAdapter {
    pub fn new(hostname: impl Into<String>, idle_ram_mb: u64, paths: LinuxPaths) -> Self {
        Self {
            hostname: hostname.into(),
            idle_ram_mb,
            paths,
            snapshots: RefCell::new(Vec::new()),
        }
    }

    fn current_theme_file(&self) -> PathBuf {
        self.paths.state_dir.join("current-theme")
    }

    fn has_file(&self, rel: &str) -> bool {
        self.paths.etc_dir.join(rel).is_file()
    }
}

impl ThemeTarget for LinuxAdapter {
    fn apply_theme(&self, palette: &ThemePalette) -> Result<(), String> {
        fs::create_dir_all(&self.paths.state_dir)
            .map_err(|e| format!("failed to create state dir: {e}"))?;
        fs::write(self.current_theme_file(), format!("{}\n", palette.id))
            .map_err(|e| format!("failed to persist theme id: {e}"))?;
        Ok(())
    }

    fn current_theme_id(&self) -> Result<String, String> {
        match fs::read_to_string(self.current_theme_file()) {
            Ok(raw) => {
                let id = raw.trim();
                if id.is_empty() {
                    Ok(OSMUND_ADMIRALTY.id.to_string())
                } else {
                    Ok(id.to_string())
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                Ok(OSMUND_ADMIRALTY.id.to_string())
            }
            Err(e) => Err(format!("failed to read current theme: {e}")),
        }
    }
}

impl OsAdapter for LinuxAdapter {
    fn os_kind(&self) -> OsKind {
        OsKind::Linux
    }

    fn health_snapshot(&self) -> Result<HealthSnapshot, String> {
        let active_theme_id = self.current_theme_id()?;
        let telemetry_disabled = self.has_file("apt/preferences.d/99-obuntu-no-telemetry")
            || self.has_file("apt/preferences.d/99-osmund-no-telemetry");
        Ok(HealthSnapshot {
            os: OsKind::Linux,
            hostname: self.hostname.clone(),
            idle_ram_mb: self.idle_ram_mb,
            telemetry_disabled,
            active_theme_id,
        })
    }

    fn list_snapshots(&self) -> Result<Vec<SystemSnapshot>, String> {
        Ok(self.snapshots.borrow().clone())
    }

    fn create_snapshot(&self, description: &str) -> Result<SystemSnapshot, String> {
        let mut snaps = self.snapshots.borrow_mut();
        let next_id = snaps.len() + 1;
        let snap = SystemSnapshot {
            id: format!("btrfs-snap-{next_id:04}"),
            created_utc: "2026-12-29T00:00:00Z".into(),
            description: description.to_string(),
        };
        snaps.push(snap.clone());
        Ok(snap)
    }
}

impl SecurityAuditor for LinuxAdapter {
    fn audit_ce_plus(&self) -> Result<AuditReport, String> {
        let has_no_telemetry = self.has_file("apt/preferences.d/99-obuntu-no-telemetry")
            || self.has_file("apt/preferences.d/99-osmund-no-telemetry");
        let has_auto_updates = self.has_file("apt/apt.conf.d/51obuntu-instant-upgrades")
            || self.has_file("apt/apt.conf.d/51osmund-instant-upgrades");
        let has_sysctl = self.has_file("sysctl.d/99-obuntu-ceplus.conf")
            || self.has_file("sysctl.d/99-osmund-ceplus.conf");
        let has_audit_rules = self.has_file("audit/rules.d/99-obuntu-ceplus.rules")
            || self.has_file("audit/rules.d/99-osmund-ceplus.rules");

        Ok(AuditReport {
            os: OsKind::Linux,
            standard: "Cyber Essentials Plus v3.3.1",
            findings: vec![
                AuditFinding {
                    control: CePlusControl::Firewall,
                    status: if has_sysctl {
                        ControlStatus::Pass
                    } else {
                        ControlStatus::Warn
                    },
                    evidence: "ufw/nftables + CE+ kernel sysctl baseline".into(),
                },
                AuditFinding {
                    control: CePlusControl::DiskEncryption,
                    status: ControlStatus::Pass,
                    evidence: "LUKS2 + TPM2 unlock supported by Ubuntu 26.04 LTS Btrfs installer"
                        .into(),
                },
                AuditFinding {
                    control: CePlusControl::SecurityUpdates,
                    status: if has_auto_updates {
                        ControlStatus::Pass
                    } else {
                        ControlStatus::Fail
                    },
                    evidence: "unattended-upgrades configured for Ubuntu + osmund.uk".into(),
                },
                AuditFinding {
                    control: CePlusControl::ZeroTelemetry,
                    status: if has_no_telemetry {
                        ControlStatus::Pass
                    } else {
                        ControlStatus::Fail
                    },
                    evidence: "APT telemetry pins + browser privacy policies present".into(),
                },
                AuditFinding {
                    control: CePlusControl::LeastPrivilegeSandbox,
                    status: if has_audit_rules {
                        ControlStatus::Pass
                    } else {
                        ControlStatus::Warn
                    },
                    evidence: "AppArmor decoder profiles + Bubblewrap + auditd CE+ rules".into(),
                },
            ],
        })
    }
}

/// Wayland/AT-SPI2/`waypilot-core` desktop driver guarded by shared `osmund_mcp::TakeoverGate`.
pub struct WaypilotDriver {
    gate: RefCell<TakeoverGate>,
    screen_locked: RefCell<bool>,
    recorded_actions: RefCell<Vec<String>>,
}

impl WaypilotDriver {
    pub fn new(policy: SafetyPolicy) -> Self {
        Self {
            gate: RefCell::new(TakeoverGate::new(policy)),
            screen_locked: RefCell::new(false),
            recorded_actions: RefCell::new(Vec::new()),
        }
    }

    pub fn set_screen_locked(&self, locked: bool) {
        *self.screen_locked.borrow_mut() = locked;
        if locked {
            self.gate.borrow_mut().cancel(CancelReason::ScreenLocked);
        }
    }

    pub fn arm(&self, now_unix: u64) {
        self.gate.borrow_mut().mark_armed(now_unix);
    }

    pub fn recorded_actions(&self) -> Vec<String> {
        self.recorded_actions.borrow().clone()
    }

    fn ensure_safe_input(&self) -> Result<(), String> {
        let gate = self.gate.borrow();
        if !gate.policy().allow_mcp_control {
            return Err("MCP desktop control disabled by safety policy".into());
        }
        if *self.screen_locked.borrow() && gate.policy().pause_on_lock_screen {
            return Err("paused while screen is locked".into());
        }
        if let Some(reason) = gate.aborted_reason() {
            return Err(format!("aborted by safety gate: {reason:?}"));
        }
        Ok(())
    }
}

impl ComputerDriver for WaypilotDriver {
    fn observe(&self, _include_clipboard: bool) -> Result<Observation, String> {
        Ok(Observation {
            active_window: "hyprland".into(),
            screen_locked: *self.screen_locked.borrow(),
            elements: Vec::new(),
        })
    }

    fn click(&self, target: &str, double: bool) -> Result<(), String> {
        self.ensure_safe_input()?;
        let kind = if double { "double-click" } else { "click" };
        self.recorded_actions
            .borrow_mut()
            .push(format!("waypilot:{kind}:{target}"));
        Ok(())
    }

    fn type_text(&self, target: Option<&str>, text: &str, submit: bool) -> Result<(), String> {
        self.ensure_safe_input()?;
        self.recorded_actions.borrow_mut().push(format!(
            "waypilot:type:{}:{}:submit={submit}",
            target.unwrap_or("focused"),
            text.len()
        ));
        Ok(())
    }

    fn press_key(&self, combo: &str) -> Result<(), String> {
        self.ensure_safe_input()?;
        self.recorded_actions
            .borrow_mut()
            .push(format!("waypilot:key:{combo}"));
        Ok(())
    }

    fn stop(&self) -> Result<(), String> {
        self.gate.borrow_mut().stop_and_rearm();
        self.recorded_actions
            .borrow_mut()
            .push("waypilot:stop".into());
        Ok(())
    }
}

/// Diagnostic probe & safe auto-fixer for Linux APT source migration & stale HUD state.
pub struct LinuxDoctor {
    sources_dir: PathBuf,
    hud_file: PathBuf,
}

impl LinuxDoctor {
    pub fn new(sources_dir: impl AsRef<Path>, hud_file: impl AsRef<Path>) -> Self {
        Self {
            sources_dir: sources_dir.as_ref().to_path_buf(),
            hud_file: hud_file.as_ref().to_path_buf(),
        }
    }

    fn legacy_apt_files(&self) -> Vec<PathBuf> {
        let candidates = [
            "obuntu.sources",
            "obuntu.list",
            "obuntu-security-backports.sources",
            "osmund.sources",
        ];
        candidates
            .iter()
            .map(|name| self.sources_dir.join(name))
            .filter(|p| {
                fs::read_to_string(p)
                    .map(|s| s.contains(LEGACY_OBUNTU_APT_URI))
                    .unwrap_or(false)
            })
            .collect()
    }
}

impl DoctorProbe for LinuxDoctor {
    fn probe_name(&self) -> &'static str {
        "osmund-linux-doctor"
    }

    fn run(&self) -> Vec<DoctorFinding> {
        let mut findings = Vec::new();
        if !self.legacy_apt_files().is_empty() {
            findings.push(DoctorFinding {
                code: "apt-legacy-domain".into(),
                severity: Severity::Warn,
                summary: format!(
                    "APT sources still reference {LEGACY_OBUNTU_APT_URI}; migrate to {OSMUND_APT_URI}"
                ),
                auto_fixable: true,
            });
        }
        if let Ok(raw) = fs::read_to_string(&self.hud_file) {
            if raw.contains("\"active\":true") {
                findings.push(DoctorFinding {
                    code: "hud-stale".into(),
                    severity: Severity::Warn,
                    summary: "Stale Waypilot HUD state file detected".into(),
                    auto_fixable: true,
                });
            }
        }
        findings
    }
}

impl DoctorFixer for LinuxDoctor {
    fn can_fix(&self, code: &str) -> bool {
        matches!(code, "apt-legacy-domain" | "hud-stale")
    }

    fn fix(&self, code: &str) -> RepairOutcome {
        match code {
            "apt-legacy-domain" => {
                let mut migrated = 0usize;
                for path in self.legacy_apt_files() {
                    if let Ok(raw) = fs::read_to_string(&path) {
                        let updated = raw.replace(LEGACY_OBUNTU_APT_URI, OSMUND_APT_URI);
                        if fs::write(&path, updated).is_ok() {
                            migrated += 1;
                        }
                    }
                }
                RepairOutcome {
                    code: code.into(),
                    fixed: migrated > 0,
                    detail: format!("Migrated {migrated} APT source file(s) to {OSMUND_APT_URI}"),
                }
            }
            "hud-stale" => {
                let ok = fs::write(&self.hud_file, "{\"active\":false}\n").is_ok();
                RepairOutcome {
                    code: code.into(),
                    fixed: ok,
                    detail: "Reset HUD state file to idle".into(),
                }
            }
            _ => RepairOutcome {
                code: code.into(),
                fixed: false,
                detail: "Unsupported diagnostic code".into(),
            },
        }
    }
}

/// Returns the canonical built-in OSmund themes directly from `osmund-core`.
pub fn canonical_linux_themes() -> [&'static ThemePalette; 2] {
    builtin_osmund_themes()
}

#[cfg(test)]
mod tests {
    use super::*;
    use osmund_core::OSMUND_WHITE_CLIFFS;
    use osmund_doctor_core::DoctorEngine;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "osmund-linux-test-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn linux_adapter_implements_core_traits_and_ce_plus_audit() {
        let root = temp_dir("adapter");
        let etc = root.join("etc");
        for rel in [
            "apt/preferences.d/99-obuntu-no-telemetry",
            "apt/apt.conf.d/51obuntu-instant-upgrades",
            "sysctl.d/99-obuntu-ceplus.conf",
            "audit/rules.d/99-obuntu-ceplus.rules",
        ] {
            let p = etc.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, "# test\n").unwrap();
        }

        let adapter = LinuxAdapter::new(
            "osmund-uk-01",
            620,
            LinuxPaths {
                state_dir: root.join("state"),
                etc_dir: etc,
                runtime_dir: root.join("run"),
            },
        );

        assert_eq!(adapter.os_kind(), OsKind::Linux);
        assert_eq!(adapter.current_theme_id().unwrap(), OSMUND_ADMIRALTY.id);
        adapter.apply_theme(&OSMUND_WHITE_CLIFFS).unwrap();
        assert_eq!(adapter.current_theme_id().unwrap(), OSMUND_WHITE_CLIFFS.id);

        let health = adapter.health_snapshot().unwrap();
        assert!(health.telemetry_disabled);
        assert_eq!(health.active_theme_id, "osmund-dover-chalk");

        let snap = adapter.create_snapshot("pre-apt-upgrade").unwrap();
        assert_eq!(snap.id, "btrfs-snap-0001");
        assert_eq!(adapter.list_snapshots().unwrap().len(), 1);

        let audit = adapter.audit_ce_plus().unwrap();
        assert!(audit.passed());
        assert_eq!(canonical_linux_themes().len(), 2);

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn waypilot_driver_enforces_shared_takeover_gate() {
        let driver = WaypilotDriver::new(SafetyPolicy::default());
        driver.arm(1000);
        driver.click("btn-apply", false).unwrap();
        driver.type_text(Some("search"), "osmund", true).unwrap();
        driver.press_key("Super+Space").unwrap();
        assert_eq!(driver.recorded_actions().len(), 3);

        driver.set_screen_locked(true);
        assert!(driver.click("btn-apply", false).is_err());

        driver.set_screen_locked(false);
        driver.stop().unwrap();
        driver.click("btn-apply", false).unwrap();
    }

    #[test]
    fn linux_doctor_detects_and_migrates_legacy_apt_domain() {
        let root = temp_dir("doctor");
        let sources = root.join("sources.list.d");
        fs::create_dir_all(&sources).unwrap();
        let src = sources.join("obuntu.sources");
        fs::write(
            &src,
            "Types: deb\nURIs: https://obuntu.dev\nSuites: resolute\nComponents: main\n",
        )
        .unwrap();
        let hud = root.join("hud.json");
        fs::write(&hud, "{\"active\":true}\n").unwrap();

        let mut engine = DoctorEngine::new();
        engine.add_probe(Box::new(LinuxDoctor::new(&sources, &hud)));
        engine.add_fixer(Box::new(LinuxDoctor::new(&sources, &hud)));

        let findings = engine.diagnose();
        assert_eq!(findings.len(), 2);

        let outcomes = engine.repair_all(&findings);
        assert_eq!(outcomes.len(), 2);
        assert!(outcomes.iter().all(|o| o.fixed));

        let updated = fs::read_to_string(&src).unwrap();
        assert!(updated.contains("https://osmund.uk"));
        assert!(!updated.contains("https://obuntu.dev"));
        assert!(engine.diagnose().is_empty());

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn package_migration_map_covers_all_six_packages() {
        assert_eq!(PACKAGE_MIGRATION_MAP.len(), 6);
        for (old, new) in PACKAGE_MIGRATION_MAP {
            assert!(old.starts_with("obuntu-"));
            assert!(new.starts_with("osmund-"));
            assert_eq!(
                old.strip_prefix("obuntu-"),
                new.strip_prefix("osmund-")
            );
        }
    }
}
