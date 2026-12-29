#![forbid(unsafe_code)]

use osmund_core::{
    apply_builtin_theme, audit_ce_plus_redacted, builtin_osmund_themes, health_snapshot_redacted,
    redact_pii, wcag_contrast_ratio, AuditFinding, AuditReport, CePlusControl, ControlStatus,
    HealthSnapshot, OsAdapter, OsKind, SecurityAuditor, SystemSnapshot, ThemePalette, ThemeTarget,
    CE_PLUS_STANDARD, DEFAULT_DARK_THEME_ID, DEFAULT_LIGHT_THEME_ID, OSMUND_ADMIRALTY,
    OSMUND_WHITE_CLIFFS,
};
use std::cell::RefCell;
use std::path::Path;

fn count_qml_files(dir: &Path) -> usize {
    let mut count = 0;
    let entries = std::fs::read_dir(dir).expect("failed to read quickshell directory");
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            count += count_qml_files(&path);
        } else if path.extension().and_then(|s| s.to_str()) == Some("qml") {
            count += 1;
        }
    }
    count
}

#[test]
fn shared_quickshell_contains_expected_72_qml_files_and_admiralty_fallback() {
    let core_dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    let quickshell_dir = core_dir.join("ui").join("quickshell");
    assert_eq!(count_qml_files(&quickshell_dir), 72);

    let theme_qml = std::fs::read_to_string(quickshell_dir.join("theme").join("Theme.qml"))
        .expect("Theme.qml must exist");
    for (key, hex) in OSMUND_ADMIRALTY.tokens() {
        assert!(
            theme_qml.contains(&format!("{key}: \"{hex}\"")),
            "Theme.qml missing Admiralty fallback token {key}={hex}"
        );
    }

    let rich_text_js =
        std::fs::read_to_string(quickshell_dir.join("controls").join("RichTextRender.js"))
            .expect("RichTextRender.js must exist");
    for key in ["bg", "surface", "fg", "muted", "accent", "border"] {
        let hex = OSMUND_ADMIRALTY
            .tokens()
            .into_iter()
            .find(|(k, _)| *k == key)
            .unwrap()
            .1;
        assert!(
            rich_text_js.contains(hex),
            "RichTextRender.js missing Admiralty fallback {key}={hex}"
        );
    }
}

#[test]
fn cli_spec_documents_canonical_osmund_commands_and_aliases() {
    let core_dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    let cli_spec = std::fs::read_to_string(core_dir.join("cli-spec").join("commands.json"))
        .expect("commands.json must exist");
    assert!(cli_spec.contains("\"cli\": \"osmund\""));
    assert!(cli_spec.contains("\"obuntu\""));
    assert!(cli_spec.contains("\"obuntu-win\""));
    for cmd in [
        "status", "doctor", "audit", "theme", "mcp", "computer", "ai", "snapshot",
    ] {
        assert!(
            cli_spec.contains(&format!("\"{cmd}\"")),
            "commands.json missing subcommand {cmd}"
        );
    }
}

#[test]
fn pii_redaction_is_idempotent_and_preserves_multiline_crlf_and_lf() {
    let samples = [
        "",
        "   \t\r\n  ",
        "user jordan@example.com used gho_1234567890abcdef and sk-live-secret safely",
        "Authorization: Bearer eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjMifQ.sig12345\r\nGITHUB_TOKEN=\"ghp_abc123\"",
        "password=hunter2 token:hf_secret123 email=alice@osmund.uk",
        "https://bob:s3cr3t@git.osmund.uk/osmund-os/osmund\n/home/jordan/.ssh/id_ed25519\nC:\\Users\\Jordan\\AppData\\Local",
        "-----BEGIN PRIVATE KEY-----\nMIIEvAIBADANBgkq\n-----END PRIVATE KEY-----\nafter",
        "mailto:security@osmund.uk (ops@osmund.uk), [AKIAIOSFODNN7EXAMPLE]",
        r#"{"note":"alice@osmund.uk","token":"ghp_secret123","password":"hunter2","path":"/home/jordan/.ssh"}"#,
    ];

    for sample in samples {
        let once = redact_pii(sample);
        let twice = redact_pii(&once);
        assert_eq!(once, twice, "redact_pii must be idempotent for: {sample:?}");
        assert!(!once.contains("<<REDACTED"), "double-wrapped marker in: {once:?}");
    }

    assert_eq!(
        redact_pii(r#"{"note":"alice@osmund.uk","token":"ghp_secret123","path":"/home/jordan/.ssh"}"#),
        r#"{"note":"<REDACTED_EMAIL>","token":"<REDACTED_SECRET>","path":"/home/<REDACTED_USER>/.ssh"}"#
    );

    let crlf = "line1 alice@osmund.uk\r\nline2 ghp_abc123\r\n";
    assert_eq!(
        redact_pii(crlf),
        "line1 <REDACTED_EMAIL>\r\nline2 <REDACTED_SECRET>\r\n"
    );
}

#[test]
fn cross_os_linux_windows_headless_full_ce_plus_and_theme_lifecycle() {
    struct SimulatedOs {
        kind: OsKind,
        theme_id: RefCell<String>,
        snapshots: RefCell<Vec<SystemSnapshot>>,
    }

    impl SimulatedOs {
        fn new(kind: OsKind) -> Self {
            Self {
                kind,
                theme_id: RefCell::new(if kind.has_gui() {
                    DEFAULT_DARK_THEME_ID.into()
                } else {
                    "none-headless".into()
                }),
                snapshots: RefCell::new(Vec::new()),
            }
        }
    }

    impl ThemeTarget for SimulatedOs {
        fn apply_theme(&self, palette: &ThemePalette) -> Result<(), String> {
            if !self.kind.has_gui() {
                return Err("headless node has no GUI theme target".into());
            }
            *self.theme_id.borrow_mut() = palette.id.into();
            Ok(())
        }
        fn current_theme_id(&self) -> Result<String, String> {
            Ok(self.theme_id.borrow().clone())
        }
    }

    impl OsAdapter for SimulatedOs {
        fn os_kind(&self) -> OsKind {
            self.kind
        }
        fn health_snapshot(&self) -> Result<HealthSnapshot, String> {
            Ok(HealthSnapshot {
                os: self.kind,
                hostname: format!("osmund-{}", self.kind),
                idle_ram_mb: if self.kind.has_gui() { 700 } else { 240 },
                telemetry_disabled: true,
                active_theme_id: self.theme_id.borrow().clone(),
            })
        }
        fn list_snapshots(&self) -> Result<Vec<SystemSnapshot>, String> {
            Ok(self.snapshots.borrow().clone())
        }
        fn create_snapshot(&self, description: &str) -> Result<SystemSnapshot, String> {
            let snap = SystemSnapshot {
                id: format!("snap-{}", self.snapshots.borrow().len() + 1),
                created_utc: "2026-12-29T15:00:00Z".into(),
                description: description.into(),
            };
            self.snapshots.borrow_mut().push(snap.clone());
            Ok(snap)
        }
    }

    impl SecurityAuditor for SimulatedOs {
        fn audit_ce_plus(&self) -> Result<AuditReport, String> {
            Ok(AuditReport {
                os: self.kind,
                standard: CE_PLUS_STANDARD,
                findings: CePlusControl::ALL
                    .into_iter()
                    .map(|control| AuditFinding {
                        control,
                        status: ControlStatus::Pass,
                        evidence: format!(
                            "{}: {} verified on /home/jordan/audit",
                            self.kind,
                            control.title()
                        ),
                    })
                    .collect(),
            })
        }
    }

    for kind in OsKind::ALL {
        let node = SimulatedOs::new(kind);
        assert_eq!(node.os_kind(), kind);

        let snap = node.create_snapshot("pre-upgrade").unwrap();
        assert_eq!(snap.id, "snap-1");
        assert_eq!(node.list_snapshots().unwrap().len(), 1);

        if kind.has_gui() {
            assert_eq!(
                apply_builtin_theme(&node, "light").unwrap(),
                &OSMUND_WHITE_CLIFFS
            );
            assert_eq!(node.current_theme_id().unwrap(), DEFAULT_LIGHT_THEME_ID);
            assert_eq!(
                apply_builtin_theme(&node, "dark").unwrap(),
                &OSMUND_ADMIRALTY
            );
            assert_eq!(node.current_theme_id().unwrap(), DEFAULT_DARK_THEME_ID);
        } else {
            assert!(apply_builtin_theme(&node, "light").is_err());
        }

        let health = health_snapshot_redacted(&node).unwrap();
        assert!(health.telemetry_disabled);

        let audit = audit_ce_plus_redacted(&node).unwrap();
        assert!(audit.is_complete_ce_plus_pass());
        for f in &audit.findings {
            assert!(!f.evidence.contains("/home/jordan"));
            assert!(f.evidence.contains("/home/<REDACTED_USER>"));
        }
    }

    // Both built-in palettes share Pantone 186C Scarlet & Royal Navy brand accents
    for palette in builtin_osmund_themes() {
        assert_eq!(palette.accent, "#c8102e");
        assert_eq!(palette.accent2, "#012169");
        assert!(wcag_contrast_ratio(palette.fg, palette.bg).unwrap() >= 7.0);
    }
}

#[test]
#[ignore = "run with `cargo test --release -- --ignored --nocapture` to print hot-path throughput"]
fn bench_redact_pii_throughput() {
    use std::hint::black_box;
    use std::time::Instant;

    let sample = "2026-12-29T15:00:00Z WARN osmund-mcp user=jordan@osmund.uk Authorization: Bearer eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjMifQ.sig12345 path=/home/jordan/.config/osmund token=ghp_1234567890abcdef\n";
    let iters: u64 = 50_000;
    let start = Instant::now();
    let mut bytes_processed = 0usize;
    for _ in 0..iters {
        let out = redact_pii(black_box(sample));
        bytes_processed += black_box(out.len());
    }
    let elapsed = start.elapsed();
    let mb_per_sec = ((sample.len() as u64 * iters) as f64 / (1024.0 * 1024.0)) / elapsed.as_secs_f64();
    let ns_per_op = elapsed.as_nanos() as f64 / iters as f64;
    eprintln!(
        "[bench osmund-core] redact_pii: {iters} iters in {:?} ({ns_per_op:.1} ns/call, {mb_per_sec:.1} MiB/s, out_bytes={bytes_processed})",
        elapsed
    );
}
