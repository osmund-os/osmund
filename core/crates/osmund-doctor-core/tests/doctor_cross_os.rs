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

#[test]
#[ignore = "run with `cargo test --release -p osmund-doctor-core -- --ignored --nocapture` to profile hot paths"]
fn bench_redaction_json_fingerprint_and_journal_pipeline() {
    use osmund_doctor_core::crypto::hmac_sha256_hex;
    use osmund_doctor_core::json::{parse_json, JsonObject, JsonValue};
    use osmund_doctor_core::probes::{
        parse_journal_json_line, LinuxProbeInput, LinuxSystemdProbe, MSG_COREDUMP,
    };
    use osmund_doctor_core::redact::Redactor;
    use osmund_doctor_core::store::fingerprint;
    use std::hint::black_box;
    use std::time::Instant;

    let redactor = Redactor::default();
    let clean_line = "Dec 29 16:40:01 osmund-node osmund-mcp[4122]: health check OK in 2ms (active_sessions=4)";
    let secret_line = "10:00:35 WARN alice@osmund.uk ghp_1234567890abcdef /home/alice/.config 192.168.1.44 C:\\Users\\Alice\\AppData Authorization: Bearer eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTYifQ.sig_val_123";

    let iters = 50_000u64;
    let t0 = Instant::now();
    let mut bytes_clean = 0usize;
    for _ in 0..iters {
        bytes_clean += black_box(redactor.redact(black_box(clean_line))).len();
    }
    let clean_el = t0.elapsed();

    let t1 = Instant::now();
    let mut bytes_secret = 0usize;
    for _ in 0..iters {
        bytes_secret += black_box(redactor.redact(black_box(secret_line))).len();
    }
    let secret_el = t1.elapsed();

    // Journald NDJSON coredump -> parse + classify + fingerprint + redact
    let mut obj = JsonObject::new();
    obj.insert("MESSAGE_ID", JsonValue::from(MSG_COREDUMP));
    obj.insert("COREDUMP_SIGNAL_NAME", JsonValue::from("SIGSEGV"));
    obj.insert("COREDUMP_UID", JsonValue::from("1000"));
    obj.insert("COREDUMP_COMM", JsonValue::from("CrBrowserMain"));
    obj.insert("COREDUMP_EXE", JsonValue::from("/usr/bin/chromium"));
    obj.insert("COREDUMP_CMDLINE", JsonValue::from("/usr/bin/chromium --profile=/home/alice"));
    obj.insert("COREDUMP_USER_UNIT", JsonValue::from("osmund-browser.service"));
    obj.insert(
        "MESSAGE",
        JsonValue::from("Stack trace of thread 1:\n#0 0x10 abort (libc.so.6 + 0x1)\n#1 0x20 Render::Draw (chromium + 0x4)"),
    );
    let journal_line = JsonValue::Object(obj).to_compact_string();
    let probe = LinuxSystemdProbe::new(LinuxProbeInput {
        self_uid: 1000,
        coredump_available: true,
        redactor: Redactor::default(),
        ..Default::default()
    });

    let j_iters = 10_000u64;
    let t2 = Instant::now();
    let mut j_ok = 0usize;
    for _ in 0..j_iters {
        if let Some(m) = parse_journal_json_line(black_box(&journal_line)) {
            if let Some(ev) = probe.event_from_journal_entry(&m) {
                j_ok += black_box(ev.fp.len());
            }
        }
    }
    let j_el = t2.elapsed();

    // 200-problem JSON store parse + serialize
    let mut probs = JsonObject::new();
    for i in 0..200 {
        let mut p = JsonObject::new();
        let id = fingerprint("unit", &format!("svc-{i}.service"), "exit-code");
        p.insert("id", JsonValue::from(id.as_str()));
        p.insert("kind", JsonValue::from("unit"));
        p.insert("count", JsonValue::Int(i + 1));
        p.insert("status", JsonValue::from("new"));
        p.insert("title", JsonValue::from(format!("svc-{i} failed")));
        p.insert("last_seen", JsonValue::Float(1_798_550_000.0 + i as f64));
        probs.insert(id, JsonValue::Object(p));
    }
    let mut doc = JsonObject::new();
    doc.insert("version", JsonValue::Int(1));
    doc.insert("problems", JsonValue::Object(probs));
    doc.insert("meta", JsonValue::Object(JsonObject::new()));
    let big_json = JsonValue::Object(doc).to_compact_string();

    let json_iters = 500u64;
    let t3 = Instant::now();
    let mut json_bytes = 0usize;
    for _ in 0..json_iters {
        let parsed = parse_json(black_box(&big_json)).unwrap();
        json_bytes += black_box(parsed.to_compact_string()).len();
    }
    let json_el = t3.elapsed();

    // Fingerprint + HMAC-SHA256
    let c_iters = 50_000u64;
    let t4 = Instant::now();
    let mut c_sum = 0usize;
    for _ in 0..c_iters {
        let fp = fingerprint("crash", "osmund-mcp", "SIGSEGV at 0xdeadbeef pid 42");
        let sig = hmac_sha256_hex(b"webhook-secret-key", fp.as_bytes());
        c_sum += black_box(sig.len());
    }
    let c_el = t4.elapsed();

    assert!(bytes_clean > 0 && bytes_secret > 0 && j_ok > 0 && json_bytes > 0 && c_sum > 0);
    let clean_mb_s = (clean_line.len() as f64 * iters as f64) / clean_el.as_secs_f64() / 1_048_576.0;
    let secret_mb_s = (secret_line.len() as f64 * iters as f64) / secret_el.as_secs_f64() / 1_048_576.0;
    eprintln!(
        "[bench redact clean]   {:.2} ns/op ({:.1} MB/s)",
        clean_el.as_nanos() as f64 / iters as f64,
        clean_mb_s
    );
    eprintln!(
        "[bench redact secret]  {:.2} ns/op ({:.1} MB/s)",
        secret_el.as_nanos() as f64 / iters as f64,
        secret_mb_s
    );
    eprintln!(
        "[bench journal ingest] {:.2} us/event",
        j_el.as_micros() as f64 / j_iters as f64
    );
    eprintln!(
        "[bench 200-prob json]  {:.2} us/roundtrip ({:.1} MB/s, payload={} B)",
        json_el.as_micros() as f64 / json_iters as f64,
        (big_json.len() as f64 * json_iters as f64) / json_el.as_secs_f64() / 1_048_576.0,
        big_json.len()
    );
    eprintln!(
        "[bench fp+hmac256]     {:.2} ns/op",
        c_el.as_nanos() as f64 / c_iters as f64
    );

    // Storage PSI + NVMe + df + probe evaluation
    use osmund_doctor_core::storage::{
        parse_block_scheduler, parse_df_posix_bytes, DiskWriterProcess, IoPressure,
        LinuxStorageIoInput, LinuxStorageIoProbe,
    };
    let psi_sample = "some avg10=94.53 avg60=94.23 avg300=90.47 total=2475837968\nfull avg10=72.84 avg60=81.56 avg300=76.62 total=1729372460\n";
    let df_sample = "Filesystem 1-blocks Used Available Capacity Mounted on\n/dev/nvme0n1p2 1965155901440 1454197587968 429964148736 78% /\n";
    let sched_sample = "[none] mq-deadline \n";
    let s_iters = 50_000u64;
    let t5 = Instant::now();
    let mut s_ev = 0usize;
    for _ in 0..s_iters {
        let p = IoPressure::parse_proc_pressure_io(black_box(psi_sample));
        let m = parse_df_posix_bytes(black_box(df_sample));
        let sc = parse_block_scheduler("nvme0n1", black_box(sched_sample)).unwrap();
        let probe = LinuxStorageIoProbe::new(LinuxStorageIoInput {
            pressure: p,
            d_state_processes: 56,
            top_writers: vec![DiskWriterProcess {
                pid: 4242,
                comm: "rustc".into(),
                state: 'D',
                write_bytes: 512 * 1024 * 1024,
                read_bytes: 0,
                cmdline: "rustc".into(),
            }],
            root_usage: m.into_iter().next(),
            tmp_on_tmpfs: Some(false),
            nvme_schedulers: vec![sc],
            fstrim_timer_enabled: Some(true),
            fstrim_timer_active: Some(true),
            journal_bytes: Some(200 * 1024 * 1024),
            redactor: Redactor::default(),
        });
        s_ev += black_box(probe.collect_events().len());
    }
    let s_el = t5.elapsed();
    assert!(s_ev > 0);
    eprintln!(
        "[bench storage-io]    {:.2} us/probe",
        s_el.as_micros() as f64 / s_iters as f64
    );

    // Zero-Vision MCP JSON-RPC 2.0 roundtrip (`observe` + `audit_ce_plus`)
    use osmund_doctor_core::mcp::{build_ce_plus_audit, DoctorMcpContext, DoctorMcpServer};
    use osmund_doctor_core::store::{DoctorPaths, ProblemStore};
    let mcp_tmp = std::env::temp_dir().join(format!("osmund-doctor-mcp-bench-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&mcp_tmp);
    let store = ProblemStore::new(DoctorPaths::under(&mcp_tmp));
    let red = Redactor::default();
    let mut exec = |_: &[String]| (0, "ok".to_string());
    let verify = |_: &[&str]| "active".to_string();
    let mut mcp = DoctorMcpServer::new(DoctorMcpContext {
        os: OsKind::Linux,
        store: &store,
        redactor: &red,
        home_dir: mcp_tmp.clone(),
        cleanup_options: None,
        open_paths: None,
        storage_probe: None,
        mcp_probe: None,
        ce_plus_audit: Some(build_ce_plus_audit(OsKind::Linux, true, true, true, true)),
        exec_step: &mut exec,
        verify_cmd: &verify,
    });
    let m_iters = 5_000u64;
    let t6 = Instant::now();
    let mut m_bytes = 0usize;
    for _ in 0..m_iters {
        let r1 = mcp
            .handle_message(black_box(
                r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"observe","arguments":{"limit":5}}}"#,
            ))
            .unwrap();
        let r2 = mcp
            .handle_message(black_box(
                r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"audit_ce_plus","arguments":{}}}"#,
            ))
            .unwrap();
        m_bytes += black_box(r1.len() + r2.len());
    }
    let m_el = t6.elapsed();
    let _ = std::fs::remove_dir_all(&mcp_tmp);
    assert!(m_bytes > 0);
    eprintln!(
        "[bench mcp-rpc]       {:.2} us/call (observe+audit_ce_plus pair = {:.2} us)",
        m_el.as_micros() as f64 / (m_iters as f64 * 2.0),
        m_el.as_micros() as f64 / m_iters as f64
    );

    #[cfg(unix)]
    {
        use osmund_doctor_core::mcp::{probe_unix_socket_endpoint, serve_unix_socket};
        use std::thread;
        use std::time::Duration;
        let sock_root = std::env::temp_dir().join(format!("osmund-doctor-sock-bench-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&sock_root);
        let sock = sock_root.join("osmund-doctor.sock");
        let s_paths = DoctorPaths::under(&sock_root);
        let sock_srv = sock.clone();
        let home_srv = sock_root.clone();
        let n_conns = 200usize;
        let h = thread::spawn(move || {
            let _ = serve_unix_socket(&sock_srv, OsKind::Linux, s_paths, Redactor::default(), home_srv, Some(n_conns));
        });
        for _ in 0..50 {
            if sock.exists() {
                break;
            }
            thread::sleep(Duration::from_millis(2));
        }
        let t_u = Instant::now();
        let mut ok_cnt = 0usize;
        for _ in 0..n_conns {
            if let Some(r) = probe_unix_socket_endpoint("osmund-doctor", &sock) {
                if r.responsive {
                    ok_cnt += 1;
                }
            }
        }
        let u_el = t_u.elapsed();
        let _ = h.join();
        let _ = std::fs::remove_dir_all(&sock_root);
        assert_eq!(ok_cnt, n_conns);
        eprintln!(
            "[bench mcp-unix-rtt]  {:.2} us/conn ({} live AF_UNIX ping roundtrips)",
            u_el.as_micros() as f64 / n_conns as f64,
            n_conns
        );
    }
}
