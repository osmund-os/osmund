#![forbid(unsafe_code)]
//! `osmund-doctor-core`: shared diagnostics, crash-report PII redaction, cross-OS probes
//! (Linux systemd/journald/coredump, Windows Event Log, Headless daemon health),
//! deterministic approval-gated auto-repair playbooks, zero-PII webhook/JSON formatting,
//! and lossless state migration from `obuntu-doctor` -> `osmund-doctor`.
//!
//! Hot paths provide zero-`dyn` static composition (`StaticDoctorRunner`, tuple probes/fixers,
//! and monomorphised helpers), while `DoctorEngine` remains available for dynamic plugin registries.

pub mod ai_fix;
pub mod cli;
pub mod context;
pub mod crypto;
pub mod ingest;
pub mod json;
pub mod mcp;
pub mod migrate;
pub mod playbooks;
pub mod probes;
pub mod redact;
pub mod report;
pub mod storage;
pub mod store;
pub mod webhook;

use osmund_core::OsKind;
use std::collections::HashSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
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

impl DoctorFinding {
    /// Returns a copy with PII & secrets redacted from the summary using the full cross-OS redactor.
    pub fn redacted(&self) -> Self {
        Self {
            code: self.code.clone(),
            severity: self.severity,
            summary: redact::redact_text(&self.summary),
            auto_fixable: self.auto_fixable,
        }
    }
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

    /// Redacts PII & secrets first (so credentials straddling the limit cannot partially leak)
    /// and then truncates `sanitized_excerpt` safely on a UTF-8 character boundary to at most
    /// `max_excerpt_bytes` bytes.
    pub fn from_raw_bounded(
        os: OsKind,
        component: impl Into<String>,
        raw_log: &str,
        max_excerpt_bytes: usize,
    ) -> Self {
        let mut report = Self::from_raw(os, component, raw_log);
        if report.sanitized_excerpt.len() > max_excerpt_bytes {
            let mut cutoff = max_excerpt_bytes;
            while cutoff > 0 && !report.sanitized_excerpt.is_char_boundary(cutoff) {
                cutoff -= 1;
            }
            report.sanitized_excerpt.truncate(cutoff);
        }
        report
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

/// Zero-size no-op fixer for read-only static diagnostic pipelines.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoopFixer;

impl DoctorFixer for NoopFixer {
    #[inline]
    fn can_fix(&self, _code: &str) -> bool {
        false
    }

    #[inline]
    fn fix(&self, code: &str) -> RepairOutcome {
        RepairOutcome {
            code: code.to_string(),
            fixed: false,
            detail: "no-op fixer".to_string(),
        }
    }
}

/// Zero-`dyn` static composition of two heterogeneous probes.
impl<A: DoctorProbe, B: DoctorProbe> DoctorProbe for (A, B) {
    #[inline]
    fn probe_name(&self) -> &'static str {
        "composite-probe"
    }

    #[inline]
    fn run(&self) -> Vec<DoctorFinding> {
        let mut findings = self.0.run();
        findings.extend(self.1.run());
        findings
    }
}

/// Zero-`dyn` static composition of two heterogeneous fixers (first matching fixer handles `code`).
impl<A: DoctorFixer, B: DoctorFixer> DoctorFixer for (A, B) {
    #[inline]
    fn can_fix(&self, code: &str) -> bool {
        self.0.can_fix(code) || self.1.can_fix(code)
    }

    #[inline]
    fn fix(&self, code: &str) -> RepairOutcome {
        if self.0.can_fix(code) {
            self.0.fix(code)
        } else {
            self.1.fix(code)
        }
    }
}

/// Zero-`dyn` statically monomorphised diagnostics & repair runner for hot paths.
#[derive(Debug, Clone)]
pub struct StaticDoctorRunner<P: DoctorProbe, F: DoctorFixer> {
    probe: P,
    fixer: F,
}

impl<P: DoctorProbe, F: DoctorFixer> StaticDoctorRunner<P, F> {
    #[inline]
    pub const fn new(probe: P, fixer: F) -> Self {
        Self { probe, fixer }
    }

    #[inline]
    pub fn probe(&self) -> &P {
        &self.probe
    }

    #[inline]
    pub fn fixer(&self) -> &F {
        &self.fixer
    }

    #[inline]
    pub fn diagnose(&self) -> Vec<DoctorFinding> {
        run_probe(&self.probe)
    }

    #[inline]
    pub fn repair_all(&self, findings: &[DoctorFinding]) -> Vec<RepairOutcome> {
        repair_with_fixer(findings, &self.fixer)
    }

    #[inline]
    pub fn diagnose_and_repair(&self) -> (Vec<DoctorFinding>, Vec<RepairOutcome>) {
        diagnose_and_repair(&self.probe, &self.fixer)
    }
}

/// Runs a single probe via static dispatch (zero `dyn`).
#[inline]
pub fn run_probe<P: DoctorProbe>(probe: &P) -> Vec<DoctorFinding> {
    probe.run()
}

/// Runs a homogeneous slice of probes via static dispatch (zero `dyn`).
#[inline]
pub fn run_probes<P: DoctorProbe>(probes: &[P]) -> Vec<DoctorFinding> {
    let mut all = Vec::new();
    for probe in probes {
        all.extend(probe.run());
    }
    all
}

/// Repairs all unique `auto_fixable` findings handled by `fixer` via static dispatch (zero `dyn`).
pub fn repair_with_fixer<F: DoctorFixer>(
    findings: &[DoctorFinding],
    fixer: &F,
) -> Vec<RepairOutcome> {
    let mut outcomes = Vec::new();
    let mut repaired_codes = HashSet::new();
    for finding in findings.iter().filter(|f| f.auto_fixable) {
        if repaired_codes.contains(finding.code.as_str()) {
            continue;
        }
        if fixer.can_fix(&finding.code) {
            repaired_codes.insert(finding.code.as_str());
            outcomes.push(fixer.fix(&finding.code));
        }
    }
    outcomes
}

/// Executes diagnosis followed by deduplicated auto-repair via static dispatch (zero `dyn`).
#[inline]
pub fn diagnose_and_repair<P: DoctorProbe, F: DoctorFixer>(
    probe: &P,
    fixer: &F,
) -> (Vec<DoctorFinding>, Vec<RepairOutcome>) {
    let findings = run_probe(probe);
    let outcomes = repair_with_fixer(&findings, fixer);
    (findings, outcomes)
}

/// Sorts findings in-place from highest severity (`Critical`) to lowest (`Info`),
/// preserving relative order for equal severities.
pub fn sort_by_severity_desc(findings: &mut [DoctorFinding]) {
    findings.sort_by_key(|a| std::cmp::Reverse(a.severity));
}

/// Returns the highest severity present in `findings`, or `None` when empty.
#[inline]
pub fn highest_severity(findings: &[DoctorFinding]) -> Option<Severity> {
    findings.iter().map(|f| f.severity).max()
}

/// Returns `true` when any finding is `Severity::Error` or `Severity::Critical`.
#[inline]
pub fn has_blocking_findings(findings: &[DoctorFinding]) -> bool {
    findings.iter().any(|f| f.severity >= Severity::Error)
}

/// Dynamic plugin registry for heterogeneous runtime-registered probes and fixers.
/// Prefer `StaticDoctorRunner` / `run_probe` / `repair_with_fixer` on hot paths.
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

    /// Repairs unique `auto_fixable` finding codes in first-seen order.
    pub fn repair_all(&self, findings: &[DoctorFinding]) -> Vec<RepairOutcome> {
        let mut outcomes = Vec::new();
        let mut repaired_codes = HashSet::new();
        for f in findings.iter().filter(|f| f.auto_fixable) {
            if repaired_codes.contains(f.code.as_str()) {
                continue;
            }
            if let Some(fixer) = self.fixers.iter().find(|fx| fx.can_fix(&f.code)) {
                repaired_codes.insert(f.code.as_str());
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
