//! `osmund-doctor-core`: shared diagnostics, crash-report PII redaction, and safe auto-repair
//! engine implemented once and consumed by Linux, Windows, and Headless OSmund nodes.

use osmund_core::{redact_pii, OsKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Info,
    Warn,
    Error,
    Critical,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DoctorFinding {
    pub code: String,
    pub severity: Severity,
    pub summary: String,
    pub auto_fixable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepairOutcome {
    pub code: String,
    pub fixed: bool,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RedactedCrashReport {
    pub os: OsKind,
    pub component: String,
    pub sanitized_excerpt: String,
}

impl RedactedCrashReport {
    pub fn from_raw(os: OsKind, component: impl Into<String>, raw_log: &str) -> Self {
        Self {
            os,
            component: component.into(),
            sanitized_excerpt: redact_pii(raw_log),
        }
    }
}

/// Implemented by OS-specific diagnostic probes (systemd/journald/APT on Linux,
/// EventLog/Explorer-free shell/MCP on Windows, headless daemon/sandbox checks on Headless).
pub trait DoctorProbe {
    fn probe_name(&self) -> &'static str;
    fn run(&self) -> Vec<DoctorFinding>;
}

/// Implemented by OS-specific safe auto-repair handlers (`osmund doctor --fix`).
pub trait DoctorFixer {
    fn can_fix(&self, code: &str) -> bool;
    fn fix(&self, code: &str) -> RepairOutcome;
}

pub struct DoctorEngine {
    probes: Vec<Box<dyn DoctorProbe>>,
    fixers: Vec<Box<dyn DoctorFixer>>,
}

impl DoctorEngine {
    pub fn new() -> Self {
        Self {
            probes: Vec::new(),
            fixers: Vec::new(),
        }
    }

    pub fn add_probe(&mut self, probe: Box<dyn DoctorProbe>) {
        self.probes.push(probe);
    }

    pub fn add_fixer(&mut self, fixer: Box<dyn DoctorFixer>) {
        self.fixers.push(fixer);
    }

    pub fn diagnose(&self) -> Vec<DoctorFinding> {
        let mut all = Vec::new();
        for p in &self.probes {
            all.extend(p.run());
        }
        all
    }

    pub fn repair_all(&self, findings: &[DoctorFinding]) -> Vec<RepairOutcome> {
        let mut outcomes = Vec::new();
        for f in findings.iter().filter(|f| f.auto_fixable) {
            if let Some(fixer) = self.fixers.iter().find(|fx| fx.can_fix(&f.code)) {
                outcomes.push(fixer.fix(&f.code));
            }
        }
        outcomes
    }
}

impl Default for DoctorEngine {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct MockProbe;
    impl DoctorProbe for MockProbe {
        fn probe_name(&self) -> &'static str {
            "mock"
        }
        fn run(&self) -> Vec<DoctorFinding> {
            vec![DoctorFinding {
                code: "hud-stale".into(),
                severity: Severity::Warn,
                summary: "Stale HUD overlay file".into(),
                auto_fixable: true,
            }]
        }
    }

    struct MockFixer;
    impl DoctorFixer for MockFixer {
        fn can_fix(&self, code: &str) -> bool {
            code == "hud-stale"
        }
        fn fix(&self, code: &str) -> RepairOutcome {
            RepairOutcome {
                code: code.into(),
                fixed: true,
                detail: "Reset hud.json to idle".into(),
            }
        }
    }

    #[test]
    fn engine_diagnoses_and_repairs_fixable_findings() {
        let mut engine = DoctorEngine::new();
        engine.add_probe(Box::new(MockProbe));
        engine.add_fixer(Box::new(MockFixer));

        let findings = engine.diagnose();
        assert_eq!(findings.len(), 1);
        let outcomes = engine.repair_all(&findings);
        assert_eq!(outcomes.len(), 1);
        assert!(outcomes[0].fixed);
    }

    #[test]
    fn crash_report_redacts_secrets_before_export() {
        let r = RedactedCrashReport::from_raw(
            OsKind::Linux,
            "osmund-mcp",
            "panic for alice@osmund.uk token ghp_secret123",
        );
        assert!(!r.sanitized_excerpt.contains("alice@osmund.uk"));
        assert!(!r.sanitized_excerpt.contains("ghp_secret123"));
    }
}
