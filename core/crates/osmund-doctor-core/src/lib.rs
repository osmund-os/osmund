//! `osmund-doctor-core`: shared diagnostics, crash-report PII redaction, cross-OS probes
//! (Linux systemd/journald/coredump, Windows Event Log, Headless daemon health),
//! deterministic approval-gated auto-repair playbooks, zero-PII webhook/JSON formatting,
//! and lossless state migration from `obuntu-doctor` -> `osmund-doctor`.

pub mod crypto;
pub mod json;
pub mod migrate;
pub mod playbooks;
pub mod probes;
pub mod redact;
pub mod store;
pub mod webhook;

use osmund_core::OsKind;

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
        Self::from_raw_with_redactor(os, component, raw_log, &redact::Redactor::default())
    }

    pub fn from_raw_with_redactor(
        os: OsKind,
        component: impl Into<String>,
        raw_log: &str,
        redactor: &redact::Redactor,
    ) -> Self {
        let comp = component.into();
        Self {
            os,
            component: redactor.redact(&comp),
            sanitized_excerpt: redactor.redact(raw_log),
        }
    }
}

/// Implemented by OS-specific diagnostic probes (systemd/journald/coredump on Linux,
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

    pub fn probe_names(&self) -> Vec<&'static str> {
        self.probes.iter().map(|p| p.probe_name()).collect()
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
mod tests;
