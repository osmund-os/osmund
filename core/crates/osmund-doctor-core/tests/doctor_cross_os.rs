#![forbid(unsafe_code)]

use osmund_core::OsKind;
use osmund_doctor_core::{
    has_blocking_findings, highest_severity, repair_with_fixer, run_probes,
    sort_by_severity_desc, DoctorEngine, DoctorFinding, DoctorFixer, DoctorProbe, NoopFixer,
    RedactedCrashReport, RepairOutcome, Severity, StaticDoctorRunner,
};
use std::cell::Cell;

struct OsProbe {
    name: &'static str,
    findings: Vec<DoctorFinding>,
}

impl DoctorProbe for OsProbe {
    fn probe_name(&self) -> &'static str {
        self.name
    }
    fn run(&self) -> Vec<DoctorFinding> {
        self.findings.clone()
    }
}

struct CodeFixer {
    target: &'static str,
    invocations: Cell<u32>,
}

impl CodeFixer {
    fn new(target: &'static str) -> Self {
        Self {
            target,
            invocations: Cell::new(0),
        }
    }
}

impl DoctorFixer for CodeFixer {
    fn can_fix(&self, code: &str) -> bool {
        code == self.target
    }
    fn fix(&self, code: &str) -> RepairOutcome {
        self.invocations.set(self.invocations.get() + 1);
        RepairOutcome {
            code: code.to_string(),
            fixed: true,
            detail: format!("fixed {code}"),
        }
    }
}

#[test]
fn static_and_dynamic_doctor_engines_have_identical_deduplication_and_filtering() {
    let findings = vec![
        DoctorFinding {
            code: "mcp-unregistered".into(),
            severity: Severity::Error,
            summary: "MCP missing in /home/jordan/.config".into(),
            auto_fixable: true,
        },
        DoctorFinding {
            code: "mcp-unregistered".into(),
            severity: Severity::Error,
            summary: "Duplicate finding from second probe".into(),
            auto_fixable: true,
        },
        DoctorFinding {
            code: "disk-unencrypted".into(),
            severity: Severity::Critical,
            summary: "Root volume unencrypted".into(),
            auto_fixable: false,
        },
        DoctorFinding {
            code: "theme-sync".into(),
            severity: Severity::Info,
            summary: "Theme checked".into(),
            auto_fixable: true,
        },
    ];

    // Static zero-dyn pipeline
    let static_runner = StaticDoctorRunner::new(
        OsProbe {
            name: "cross-os-probe",
            findings: findings.clone(),
        },
        (CodeFixer::new("mcp-unregistered"), NoopFixer),
    );
    let (static_findings, static_outcomes) = static_runner.diagnose_and_repair();

    // Dynamic registry pipeline
    let mut dynamic_engine = DoctorEngine::new();
    dynamic_engine.add_probe(Box::new(OsProbe {
        name: "cross-os-probe",
        findings,
    }));
    dynamic_engine.add_fixer(Box::new(CodeFixer::new("mcp-unregistered")));
    let dynamic_findings = dynamic_engine.diagnose();
    let dynamic_outcomes = dynamic_engine.repair_all(&dynamic_findings);

    assert_eq!(static_findings, dynamic_findings);
    assert_eq!(static_outcomes, dynamic_outcomes);
    assert_eq!(static_outcomes.len(), 1);
    assert_eq!(static_outcomes[0].code, "mcp-unregistered");
    assert_eq!(static_runner.fixer().0.invocations.get(), 1);
}

#[test]
fn run_probes_slice_and_severity_helpers_work_cleanly() {
    let probes = [
        OsProbe {
            name: "p1",
            findings: vec![DoctorFinding {
                code: "info-only".into(),
                severity: Severity::Info,
                summary: "ok".into(),
                auto_fixable: false,
            }],
        },
        OsProbe {
            name: "p2",
            findings: vec![DoctorFinding {
                code: "warn-only".into(),
                severity: Severity::Warn,
                summary: "minor".into(),
                auto_fixable: true,
            }],
        },
    ];

    let mut all = run_probes(&probes);
    assert_eq!(all.len(), 2);
    assert_eq!(highest_severity(&all), Some(Severity::Warn));
    assert!(!has_blocking_findings(&all));
    sort_by_severity_desc(&mut all);
    assert_eq!(all[0].code, "warn-only");
    assert_eq!(all[1].code, "info-only");

    // NoopFixer produces zero repair outcomes
    assert!(repair_with_fixer(&all, &NoopFixer).is_empty());
    assert_eq!(highest_severity(&[]), None);
}

#[test]
fn bounded_crash_report_never_leaks_secrets_at_truncation_boundary() {
    let raw = "ok ghp_1234567890abcdef secret";
    let report = RedactedCrashReport::from_raw_bounded(OsKind::Windows, "osmund-win", raw, 8);
    assert!(report.sanitized_excerpt.len() <= 8);
    assert!(!report.sanitized_excerpt.contains("ghp"));
    assert!(!report.sanitized_excerpt.contains("12345"));

    let empty_bound = RedactedCrashReport::from_raw_bounded(OsKind::Headless, "agent", raw, 0);
    assert!(empty_bound.sanitized_excerpt.is_empty());
}

#[test]
#[ignore = "run with `cargo test --release -- --ignored --nocapture` to compare zero-dyn vs dyn"]
fn bench_static_doctor_runner_vs_dynamic_engine() {
    use std::hint::black_box;
    use std::time::Instant;

    struct FastProbe;
    impl DoctorProbe for FastProbe {
        fn probe_name(&self) -> &'static str {
            "fast"
        }
        fn run(&self) -> Vec<DoctorFinding> {
            Vec::new()
        }
    }

    let iters: u64 = 5_000_000;

    let static_runner = StaticDoctorRunner::new((FastProbe, FastProbe), NoopFixer);
    let start_static = Instant::now();
    let mut static_count = 0usize;
    for _ in 0..iters {
        static_count += black_box(static_runner.diagnose().len());
    }
    let static_elapsed = start_static.elapsed();

    let mut dyn_engine = DoctorEngine::new();
    dyn_engine.add_probe(Box::new(FastProbe));
    dyn_engine.add_probe(Box::new(FastProbe));
    let start_dyn = Instant::now();
    let mut dyn_count = 0usize;
    for _ in 0..iters {
        dyn_count += black_box(dyn_engine.diagnose().len());
    }
    let dyn_elapsed = start_dyn.elapsed();

    assert_eq!(static_count, 0);
    assert_eq!(dyn_count, 0);
    let static_ns = static_elapsed.as_nanos() as f64 / iters as f64;
    let dyn_ns = dyn_elapsed.as_nanos() as f64 / iters as f64;
    let speedup = dyn_elapsed.as_secs_f64() / static_elapsed.as_secs_f64().max(1e-12);
    eprintln!(
        "[bench osmund-doctor-core] diagnose ({iters} iters): StaticDoctorRunner(zero-dyn)={static_ns:.2} ns/op ({:?}) vs DoctorEngine(Box<dyn>)={dyn_ns:.2} ns/op ({:?}) => {speedup:.2}x speedup",
        static_elapsed, dyn_elapsed
    );
}
