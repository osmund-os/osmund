//! Diagnostic probes & safe auto-fixers for OSmund Linux (`osmund-doctor-core`).
//!
//! Uses zero-`dyn` static composition (`StaticDoctorRunner`) for fast, predictable checks:
//!   - `apt-legacy-domain`          (auto-fixable: `https://obuntu.dev` -> `https://osmund.uk`)
//!   - `hud-stale`                  (auto-fixable: resets stale Waypilot HUD state to idle)
//!   - `os-release-modified`        (verifies untouched genuine Ubuntu 26.04 LTS `/etc/os-release`)
//!   - `btrfs-snapper-hook`         (verifies Btrfs/Snapper GRUB rollback hook presence)
//!   - `telemetry-pin-missing`      (verifies APT zero-telemetry pin)
//!   - `unattended-upgrades-osmund` (verifies `osmund.uk` allowed in unattended-upgrades)

use std::fs;
use std::path::{Path, PathBuf};

use osmund_core::OsKind;
use osmund_doctor_core::{
    DoctorFinding, DoctorFixer, DoctorProbe, RedactedCrashReport, RepairOutcome, Severity,
    StaticDoctorRunner,
};

use crate::system::{HostProbe, LinuxPaths};
use crate::{LEGACY_OBUNTU_APT_URI, OSMUND_APT_URI};

/// Linux diagnostic probe & safe auto-fixer.
#[derive(Debug, Clone)]
pub struct LinuxDoctor {
    sources_dir: PathBuf,
    hud_file: PathBuf,
    paths: Option<LinuxPaths>,
    dry_run: bool,
}

impl LinuxDoctor {
    /// Minimal constructor (APT domain migration + stale HUD state checks).
    pub fn new(sources_dir: impl AsRef<Path>, hud_file: impl AsRef<Path>) -> Self {
        Self {
            sources_dir: sources_dir.as_ref().to_path_buf(),
            hud_file: hud_file.as_ref().to_path_buf(),
            paths: None,
            dry_run: false,
        }
    }

    /// Full workstation doctor inspecting APT sources, HUD state, `/etc/os-release`,
    /// Btrfs/Snapper hooks, zero-telemetry pins, and unattended-upgrades.
    pub fn from_paths(paths: LinuxPaths, dry_run: bool) -> Self {
        let sources_dir = paths.etc_dir.join("apt/sources.list.d");
        let hud_file = paths.runtime_dir.join("computer/hud.json");
        Self {
            sources_dir,
            hud_file,
            paths: Some(paths),
            dry_run,
        }
    }

    pub fn runner(self) -> StaticDoctorRunner<Self, Self> {
        StaticDoctorRunner::new(self.clone(), self)
    }

    /// Produces a bounded, PII-redacted crash report suitable for local logs or support export.
    pub fn redact_crash_report(component: &str, raw_log: &str, max_bytes: usize) -> RedactedCrashReport {
        RedactedCrashReport::from_raw_bounded(OsKind::Linux, component, raw_log, max_bytes)
    }

    fn legacy_apt_files(&self) -> Vec<PathBuf> {
        let candidates = [
            "obuntu.sources",
            "obuntu.list",
            "obuntu-security-backports.sources",
            "osmund.sources",
            "osmund-security-backports.sources",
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
            if raw.contains("\"active\":true") || raw.contains("\"active\": true") {
                findings.push(DoctorFinding {
                    code: "hud-stale".into(),
                    severity: Severity::Warn,
                    summary: "Stale Waypilot HUD state file detected".into(),
                    auto_fixable: true,
                });
            }
        }
        if let Some(paths) = &self.paths {
            let probe = HostProbe::inspect(paths);
            if !probe.os_release.is_genuine_ubuntu_2604() {
                findings.push(DoctorFinding {
                    code: "os-release-modified".into(),
                    severity: Severity::Error,
                    summary: format!(
                        "Expected genuine Ubuntu 26.04 LTS /etc/os-release (found {} {})",
                        probe.os_release.id, probe.os_release.version_id
                    ),
                    auto_fixable: false,
                });
            }
            if !probe.telemetry_pinned_out {
                findings.push(DoctorFinding {
                    code: "telemetry-pin-missing".into(),
                    severity: Severity::Error,
                    summary: "Zero-telemetry APT preference pin (99-obuntu-no-telemetry) is missing".into(),
                    auto_fixable: false,
                });
            }
            if !probe.unattended_upgrades_osmund {
                findings.push(DoctorFinding {
                    code: "unattended-upgrades-osmund".into(),
                    severity: Severity::Warn,
                    summary: "Unattended-upgrades config does not allow osmund.uk origin".into(),
                    auto_fixable: false,
                });
            }
            if !probe.btrfs_snapper_hook_present {
                findings.push(DoctorFinding {
                    code: "btrfs-snapper-hook".into(),
                    severity: Severity::Info,
                    summary: "Btrfs/Snapper GRUB rollback hook (41_obuntu_snapshots) not present".into(),
                    auto_fixable: false,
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
                let files = self.legacy_apt_files();
                if self.dry_run {
                    return RepairOutcome {
                        code: code.into(),
                        fixed: true,
                        detail: format!(
                            "[dry-run] would migrate {} APT source file(s) to {OSMUND_APT_URI}",
                            files.len()
                        ),
                    };
                }
                let mut migrated = 0usize;
                for path in files {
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
                if self.dry_run {
                    return RepairOutcome {
                        code: code.into(),
                        fixed: true,
                        detail: "[dry-run] would reset HUD state file to idle".into(),
                    };
                }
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
