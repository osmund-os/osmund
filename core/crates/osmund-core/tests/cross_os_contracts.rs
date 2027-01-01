#![forbid(unsafe_code)]

use osmund_core::{
    apply_builtin_theme, audit_ce_plus_redacted, builtin_osmund_themes, encode_json_string,
    health_snapshot_redacted, is_canonical_or_legacy_cli, is_safe_path_segment,
    parse_cli_invocation, redact_pii, redact_pii_with_stats, sha256_hex, wcag_contrast_ratio,
    AuditFinding, AuditReport, CePlusControl, CliCommand, ControlStatus, HealthSnapshot, OsAdapter,
    OsKind, OsPaths, RedactionStats, SecurityAuditor, SystemSnapshot, ThemeAppearance,
    ThemePalette, ThemeTarget, TrustPosture, CANONICAL_CLI_NAME, CE_PLUS_STANDARD,
    DEFAULT_DARK_THEME_ID, DEFAULT_LIGHT_THEME_ID, LEGACY_CLI_ALIASES, OSMUND_ADMIRALTY,
    OSMUND_WHITE_CLIFFS,
};
use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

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
fn shared_quickshell_contains_expected_qml_files_and_admiralty_fallback() {
    let core_dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    let quickshell_dir = core_dir.join("ui").join("quickshell");
<<<<<<< HEAD
    assert_eq!(count_qml_files(&quickshell_dir), 164);
=======
    // At least: see LEAST_QML_FILES in core/scripts/validate-core.py
    assert!(count_qml_files(&quickshell_dir) >= 160);
>>>>>>> origin/main

    let menu_qml = std::fs::read_to_string(quickshell_dir.join("overlays").join("MenuOverlay.qml"))
        .expect("MenuOverlay.qml must exist");
    assert!(
        !menu_qml.contains("color: Theme.scrim"),
        "MenuOverlay.qml must not paint a full-screen Theme.scrim backdrop"
    );
    assert!(
        !quickshell_dir.join("theme").join("SafeArea.qml").exists(),
        "theme/SafeArea.qml collides with Qt 6.9+ QtQuick.SafeArea"
    );
    assert!(quickshell_dir.join("theme").join("DisplaySafeArea.qml").is_file());
    assert!(menu_qml.contains("DisplaySafeArea.insetsFor"));

    let topbar_qml = std::fs::read_to_string(quickshell_dir.join("panels").join("TopBar.qml"))
        .expect("TopBar.qml must exist");
    assert!(topbar_qml.contains("showWorkspaces"));
    assert!(topbar_qml.contains("show_workspaces"));
    assert!(topbar_qml.contains("!Theme.isBottomTaskbar"));
    let barpanel_qml = std::fs::read_to_string(quickshell_dir.join("panels").join("BarPanel.qml"))
        .expect("BarPanel.qml must exist");
    assert!(barpanel_qml.contains("show_workspaces"));
    let dock_qml = std::fs::read_to_string(quickshell_dir.join("panels").join("Dock.qml"))
        .expect("Dock.qml must exist");
    assert!(!dock_qml.contains("Workspace "));

    let paths = OsPaths::resolve(OsKind::Linux, "/home/alice", None, None, None);
    assert!(paths
        .display_safe_areas_json()
        .ends_with("osmund/display-safe-areas.json"));
    assert!(paths
        .legacy_display_safe_areas_json()
        .ends_with("obuntu/display-safe-areas.json"));
    assert!(quickshell_dir
        .join("overlays")
        .join("MorphGlassOverlay.qml")
        .is_file());
    assert!(paths.morphglass_json().ends_with("osmund/morphglass.json"));
    assert_eq!(
        osmund_core::WindowLayoutMode::MorphGlass.as_str(),
        "morphglass"
    );
    assert!(osmund_core::WindowLayoutMode::Freedom.supports_morphglass());
    assert!(osmund_core::WindowLayoutMode::MorphGlass.supports_morphglass());
    assert!(!osmund_core::WindowLayoutMode::Dwindle.supports_morphglass());
    assert_eq!(std::mem::size_of::<osmund_core::EdgeInsets>(), 8);
    assert_eq!(std::mem::size_of::<osmund_core::DeadZoneRect>(), 16);
    assert_eq!(std::mem::size_of::<osmund_core::ScreenRect>(), 16);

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
        "C:\\£££££££ /home/£££ £££,£££",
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
fn sha256_matches_nist_fips_180_4_test_vectors() {
    assert_eq!(
        sha256_hex(b""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        sha256_hex(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    // Exact 56-byte message boundary (forces two 64-byte compression blocks)
    assert_eq!(
        sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
        "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
    );
    assert_eq!(
        sha256_hex(b"abcdefghbcdefghicdefghijdefghijkefghijklfghijklmghijklmnhijklmnoijklmnopjklmnopqklmnopqrlmnopqrsmnopqrstnopqrstu"),
        "cf5b16a778af8380036ce59e7b0492370b249b11e8f07a51afac45037afee9d1"
    );
}

#[test]
fn theme_serializers_match_generated_linux_toml_byte_for_byte_and_emit_valid_shell_json() {
    let core_dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap();

    for palette in builtin_osmund_themes() {
        let linux_dir = core_dir.join("themes").join("linux").join(palette.id);
        let expected_theme = std::fs::read_to_string(linux_dir.join("theme.toml")).unwrap();
        let expected_colors = std::fs::read_to_string(linux_dir.join("colors.toml")).unwrap();
        assert_eq!(
            palette.to_linux_theme_toml(),
            expected_theme.replace("\r\n", "\n")
        );
        assert_eq!(
            palette.to_linux_colors_toml(),
            expected_colors.replace("\r\n", "\n")
        );

        let shell_json = palette.to_shell_json();
        assert!(shell_json.contains(&format!("\"id\":\"{}\"", palette.id)));
        assert!(shell_json.contains(&format!("\"appearance\":\"{}\"", palette.appearance.as_str())));
        for (key, hex) in palette.tokens() {
            assert!(shell_json.contains(&format!("\"{key}\":\"{hex}\"")));
        }
    }
}

#[test]
fn cli_contract_matches_commands_json_and_handles_legacy_unix_and_windows_aliases() {
    let core_dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    let cli_spec = std::fs::read_to_string(core_dir.join("cli-spec").join("commands.json"))
        .expect("commands.json must exist");
    assert!(cli_spec.contains(&format!("\"cli\": \"{CANONICAL_CLI_NAME}\"")));
    for alias in LEGACY_CLI_ALIASES {
        assert!(cli_spec.contains(&format!("\"{alias}\"")));
    }
    for cmd in CliCommand::ALL {
        assert!(cli_spec.contains(&format!("\"{}\"", cmd.as_str())));
        assert!(cli_spec.contains(cmd.description()));
        assert_eq!(cmd.to_string().parse::<CliCommand>().unwrap(), cmd);
    }

    assert!(is_canonical_or_legacy_cli("/usr/bin/osmund"));
    assert!(is_canonical_or_legacy_cli(r"C:\Program Files\OSmund\obuntu-win.exe"));
    assert!(is_canonical_or_legacy_cli("obuntu"));
    assert!(!is_canonical_or_legacy_cli("/bin/bash"));

    let inv = parse_cli_invocation(["/usr/bin/obuntu", "audit", "--ce-plus", "--json"]).unwrap();
    assert!(inv.invoked_as_legacy_alias);
    assert_eq!(inv.command, CliCommand::Audit);
    assert_eq!(inv.args, vec!["--ce-plus", "--json"]);

    let native = parse_cli_invocation([r"C:\OSmund\osmund.exe", "theme", "light"]).unwrap();
    assert!(!native.invoked_as_legacy_alias);
    assert_eq!(native.command, CliCommand::Theme);
    assert_eq!(native.args, vec!["light"]);
    assert!(parse_cli_invocation(["osmund", "nonexistent"]).is_err());
}

#[test]
fn audit_and_health_json_exports_are_redacted_deterministic_and_sha256_attested() {
    let snap = HealthSnapshot {
        os: OsKind::Linux,
        hostname: "dev-alice@osmund.uk".into(),
        idle_ram_mb: 640,
        telemetry_disabled: true,
        active_theme_id: DEFAULT_DARK_THEME_ID.into(),
    };
    let snap_json = snap.to_json();
    assert!(snap_json.contains("\"os\":\"linux\""));
    assert!(snap_json.contains("<REDACTED_EMAIL>"));
    assert!(!snap_json.contains("alice@osmund.uk"));

    let sys_snap = SystemSnapshot {
        id: "snap-42".into(),
        created_utc: "2026-12-29T16:00:00Z".into(),
        description: "pre-patch /home/jordan/cfg \"quoted\"\nline2".into(),
    };
    let sys_json = sys_snap.to_json();
    assert!(sys_json.contains("/home/<REDACTED_USER>/cfg"));
    assert!(sys_json.contains("\\\"quoted\\\"\\nline2"));
    assert_eq!(encode_json_string("a\x07b\\c"), "\"a\\u0007b\\\\c\"");

    let report = AuditReport {
        os: OsKind::Windows,
        standard: CE_PLUS_STANDARD,
        findings: CePlusControl::ALL
            .into_iter()
            .map(|control| AuditFinding {
                control,
                status: ControlStatus::Pass,
                evidence: format!("verified {} with ghp_secret999", control.id()),
            })
            .collect(),
    };
    let d1 = report.sha256_evidence_digest();
    let d2 = report.redacted().sha256_evidence_digest();
    assert_eq!(d1.len(), 64);
    assert_eq!(d1, d2);

    let json = report.to_json();
    assert!(json.contains("\"passed\":true"));
    assert!(json.contains("\"complete_ce_plus_pass\":true"));
    assert!(json.contains(&format!("\"evidence_sha256\":\"{d1}\"")));
    assert!(!json.contains("ghp_secret999"));
    assert!(json.contains("<REDACTED_SECRET>"));
}

#[test]
fn luhn_payment_card_redaction_and_stats_avoid_false_positives() {
    let raw = "paid with 4111-1111-1111-1111 and {\"card\":\"5500000000000004\"} for ops@osmund.uk via ghp_tok123 at /home/alice/receipt invalid_luhn=4111-1111-1111-1112 order_id=1234567890123456";
    let (clean, stats) = redact_pii_with_stats(raw);
    assert!(!clean.contains("4111-1111-1111-1111"));
    assert!(!clean.contains("5500000000000004"));
    assert!(clean.contains("4111-1111-1111-1112"));
    assert!(clean.contains("order_id=1234567890123456"));
    assert_eq!(
        stats,
        RedactionStats {
            secrets: 1,
            emails: 1,
            users: 1,
            cards: 2,
        }
    );
    assert_eq!(stats.total(), 5);
    assert_eq!(redact_pii(&clean), clean);
}

#[test]
fn cross_os_paths_safe_segments_trust_posture_and_compact_struct_sizes() {
    let linux = OsPaths::resolve(
        OsKind::Linux,
        "/home/alice",
        None,
        Some("/run/user/1000"),
        None,
    );
    assert!(linux.shell_theme_json().ends_with("osmund/current/shell.json"));
    assert!(linux
        .legacy_shell_theme_json()
        .ends_with("obuntu/current/shell.json"));
    assert!(linux
        .computer_hud_json()
        .ends_with("osmund/computer/hud.json"));
    assert!(linux
        .legacy_computer_hud_json()
        .ends_with("obuntu/computer/hud.json"));
    assert!(linux
        .ce_plus_report_json()
        .ends_with("osmund/audit/ce-plus-v3.3.1.json"));
    assert_eq!(linux.system_share_dir(), std::path::Path::new("/usr/share/osmund"));
    assert_eq!(linux.legacy_system_share_dir(), std::path::Path::new("/usr/share/obuntu"));
    assert_eq!(linux.system_run_dir(), std::path::Path::new("/run/osmund"));
    assert_eq!(linux.legacy_system_run_dir(), std::path::Path::new("/run/obuntu"));
    assert_eq!(linux.diagnostics_json(), std::path::Path::new("/run/osmund/diagnostics.json"));
    assert_eq!(linux.monitor_json(), std::path::Path::new("/run/osmund/monitor.json"));
    assert_eq!(linux.trivy_json(), std::path::Path::new("/run/osmund/trivy.json"));

    let win = OsPaths::resolve(OsKind::Windows, r"C:\Users\Alice", None, None, None);
    // Same settings folders as Linux: the shared QML and the Windows apps read ~/.config, not %APPDATA%.
    let win_home = std::path::Path::new(r"C:\Users\Alice");
    assert_eq!(win.config_dir, win_home.join(".config").join("osmund"));
    assert_eq!(win.legacy_config_dir, win_home.join(".config").join("obuntu"));
    assert_eq!(win.layout_json(), win.config_dir.join("current").join("layout.json"));
    assert_eq!(win.appearance_json(), win.config_dir.join("appearance.json"));
    let win_xdg = OsPaths::resolve(OsKind::Windows, r"C:\Users\Alice", Some(r"D:\cfg"), None, None);
    assert_eq!(win_xdg.config_dir, std::path::Path::new(r"D:\cfg").join("osmund"));
    assert_eq!(win.system_share_dir(), std::path::Path::new(r"C:\Program Files\OSmund"));

    let headless = OsPaths::resolve(OsKind::Headless, "/var/lib/osmund-agent", Some("/etc"), None, None);
    assert!(headless.config_dir.ends_with("osmund"));

    assert!(is_safe_path_segment("osmund-admiralty"));
    assert!(is_safe_path_segment("snap_0001.json"));
    assert!(!is_safe_path_segment(""));
    assert!(!is_safe_path_segment("."));
    assert!(!is_safe_path_segment(".."));
    assert!(!is_safe_path_segment("../etc/passwd"));
    assert!(!is_safe_path_segment("foo/bar"));
    assert!(!is_safe_path_segment("foo\\bar"));

    let good_posture = TrustPosture {
        telemetry_disabled: true,
        local_first_no_cloud_account: true,
        loopback_only_cdp: true,
        pii_redaction_enabled: true,
        human_takeover_gate_enabled: true,
        ce_plus_complete_pass: true,
    };
    assert!(good_posture.is_charter_compliant());

    let bad_posture = TrustPosture {
        loopback_only_cdp: false,
        ..good_posture
    };
    assert!(!bad_posture.is_charter_compliant());

    // Zero-bloat stack layout assertions
    assert_eq!(std::mem::size_of::<OsKind>(), 1);
    assert_eq!(std::mem::size_of::<ThemeAppearance>(), 1);
    assert_eq!(std::mem::size_of::<CePlusControl>(), 1);
    assert_eq!(std::mem::size_of::<ControlStatus>(), 1);
    assert_eq!(std::mem::size_of::<CliCommand>(), 1);
    assert_eq!(std::mem::size_of::<osmund_core::CompanionCardKind>(), 1);
}

#[test]
fn liquid_glass_contracts_match_linux_theme_packs_and_wcag_aa() {
    let root = repo_root();
    let pairs = [
        (
            &osmund_core::OSMUND_LIQUID_GLASS_DARK_PALETTE,
            &osmund_core::OSMUND_LIQUID_GLASS_DARK,
            "osmund-liquid-glass",
        ),
        (
            &osmund_core::OSMUND_LIQUID_GLASS_LIGHT_PALETTE,
            &osmund_core::OSMUND_LIQUID_GLASS_LIGHT,
            "osmund-liquid-glass-light",
        ),
    ];

    for (palette, glass, id) in pairs {
        assert_eq!(osmund_core::theme_by_id(id), Some(palette));
        assert_eq!(osmund_core::resolve_theme(id), Some(palette));
        assert_eq!(osmund_core::glass_spec_for_theme(id), Some(glass));
        assert!(glass.is_halo_safe());
        assert!(glass.meets_wcag_aa(palette));

        let linux_dir = root
            .join("os/linux/overlay/usr/share/obuntu/themes")
            .join(id);
        let theme_toml = fs::read_to_string(linux_dir.join("theme.toml"))
            .expect("read liquid glass theme.toml")
            .replace("\r\n", "\n");
        let colors_toml = fs::read_to_string(linux_dir.join("colors.toml"))
            .expect("read liquid glass colors.toml")
            .replace("\r\n", "\n");

        assert!(theme_toml.contains(&palette.to_linux_theme_toml()));
        assert!(theme_toml.contains(&glass.to_linux_glass_toml()));
        assert_eq!(colors_toml, palette.to_linux_colors_toml());

        let shell_json = palette.to_shell_json_with_glass(Some(glass));
        assert!(shell_json.contains(&format!("\"id\":\"{id}\"")));
        assert!(shell_json.contains("\"glass\":{"));
    }
}

#[test]
fn companion_protocol_parser_matches_shared_mobile_test_vectors() {
    let vec_path = repo_root().join("mobile/osmund-companion/test-vectors.json");
    let raw = fs::read_to_string(&vec_path).expect("read mobile/osmund-companion/test-vectors.json");

    // Extract deterministic QR vector lines from test-vectors.json without external JSON deps
    let extract_str = |key: &str| -> String {
        let needle = format!("\"{key}\": \"");
        let start = raw.find(&needle).unwrap_or_else(|| panic!("missing {key}")) + needle.len();
        let end = raw[start..].find('"').expect("closing quote") + start;
        raw[start..end].to_string()
    };

    let https_pwa = extract_str("https_pwa");
    let obp1_native = extract_str("obp1_native");
    let expected_base = extract_str("base_url");
    let expected_token = extract_str("token");
    let expected_k = extract_str("k");
    let expected_pin = extract_str("pin_b64u");

    let pwa = osmund_core::parse_pairing_uri(&https_pwa).expect("parse https_pwa vector");
    assert_eq!(pwa.base_url, expected_base);
    assert_eq!(pwa.token, expected_token);
    assert_eq!(pwa.identity_fingerprint, expected_k);

    let obp = osmund_core::parse_pairing_uri(&obp1_native).expect("parse obp1_native vector");
    assert_eq!(obp.base_url, expected_base);
    assert_eq!(obp.token, expected_token);
    assert_eq!(obp.identity_fingerprint, expected_k);
    assert_eq!(obp.spki_pin_b64u.as_deref(), Some(expected_pin.as_str()));

    let osm_uri = obp1_native.replacen("obp1://", "osm1://", 1);
    let osm = osmund_core::parse_pairing_uri(&osm_uri).expect("parse osm1 equivalent");
    assert_eq!(osm, obp);

    assert!(raw.contains(osmund_core::PW_HKDF_INFO_V1));
    assert!(raw.contains(osmund_core::PW_HKDF_INFO_V2_PQ));
    let protocol_md = fs::read_to_string(repo_root().join("mobile/osmund-companion/PROTOCOL.md"))
        .expect("read mobile/osmund-companion/PROTOCOL.md");
    assert!(protocol_md.contains(osmund_core::VIEW_HKDF_INFO_V1));
    assert!(protocol_md.contains(osmund_core::VIEW_HANDSHAKE_BODY));
}

#[test]
fn declarative_layout_manifests_match_rust_presets_and_paths() {
    let layouts_dir = repo_root().join("core").join("layouts");
    for id in osmund_core::BUILTIN_LAYOUT_IDS {
        let raw = fs::read_to_string(layouts_dir.join(format!("{id}.json")))
            .unwrap_or_else(|e| panic!("missing core/layouts/{id}.json: {e}"))
            .replace("\r\n", "\n");
        let parsed = osmund_core::LayoutSpec::from_layout_json(&raw)
            .unwrap_or_else(|e| panic!("failed parsing core/layouts/{id}.json: {e}"));
        let expected = osmund_core::builtin_layout(id).expect("builtin layout preset");
        assert_eq!(parsed, expected, "core/layouts/{id}.json drifted from Rust preset");
    }

    let inv = parse_cli_invocation(["osmund", "layout", "set", "windows-11"]).unwrap();
    assert_eq!(inv.command, CliCommand::Layout);
    assert_eq!(inv.args, vec!["set", "windows-11"]);

    let paths = OsPaths::resolve(OsKind::Linux, "/home/alice", None, None, None);
    assert!(paths.layout_json().ends_with("osmund/current/layout.json"));
    assert!(paths.legacy_layout_json().ends_with("obuntu/current/layout.json"));
    assert!(paths.addon_layouts_dir().ends_with("osmund/layouts"));

    // Zero-bloat enum size checks
    assert_eq!(std::mem::size_of::<osmund_core::BarPosition>(), 1);
    assert_eq!(std::mem::size_of::<osmund_core::TaskbarMode>(), 1);
    assert_eq!(std::mem::size_of::<osmund_core::DockMode>(), 1);
    assert_eq!(std::mem::size_of::<osmund_core::LauncherStyle>(), 1);
    assert_eq!(std::mem::size_of::<osmund_core::WindowLayoutMode>(), 1);
    assert_eq!(std::mem::size_of::<osmund_core::TitlebarButtons>(), 1);
}

#[test]
#[ignore = "run with `cargo test --release -- --ignored --nocapture` to print hot-path throughput"]
fn bench_redact_pii_throughput() {
    use std::hint::black_box;
    use std::time::Instant;

    let secret_sample = "2026-12-29T15:00:00Z WARN osmund-mcp user=jordan@osmund.uk Authorization: Bearer eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjMifQ.sig12345 path=/home/jordan/.config/osmund token=ghp_1234567890abcdef\n";
    let clean_sample = "2026-12-29T15:00:00Z INFO osmund-core health check passed hostname=osmund-workstation idle_ram_mb=620 active_theme=osmund-admiralty telemetry_disabled=true ce_plus=pass\n";
    let iters: u64 = 100_000;

    let start_secret = Instant::now();
    let mut secret_bytes = 0usize;
    for _ in 0..iters {
        let out = redact_pii(black_box(secret_sample));
        secret_bytes += black_box(out.len());
    }
    let elapsed_secret = start_secret.elapsed();
    let secret_mibs =
        ((secret_sample.len() as u64 * iters) as f64 / (1024.0 * 1024.0)) / elapsed_secret.as_secs_f64();

    let start_clean = Instant::now();
    let mut clean_bytes = 0usize;
    for _ in 0..iters {
        let out = osmund_core::redact_pii_cow(black_box(clean_sample));
        assert!(matches!(out, std::borrow::Cow::Borrowed(_)));
        clean_bytes += black_box(out.len());
    }
    let elapsed_clean = start_clean.elapsed();
    let clean_mibs =
        ((clean_sample.len() as u64 * iters) as f64 / (1024.0 * 1024.0)) / elapsed_clean.as_secs_f64();

    let payload = vec![0x5au8; 64 * 1024];
    let sha_iters: u64 = 1_000;
    let start_sha = Instant::now();
    let mut sha_acc = 0u8;
    for _ in 0..sha_iters {
        let d = osmund_core::sha256(black_box(&payload));
        sha_acc ^= black_box(d[0]);
    }
    let elapsed_sha = start_sha.elapsed();
    let sha_mibs =
        ((payload.len() as u64 * sha_iters) as f64 / (1024.0 * 1024.0)) / elapsed_sha.as_secs_f64();

    eprintln!(
        "[bench osmund-core] redact_pii(secret): {:.1} ns/call ({secret_mibs:.1} MiB/s, bytes={secret_bytes}); redact_pii(clean): {:.1} ns/call ({clean_mibs:.1} MiB/s, bytes={clean_bytes}); sha256(64KiB): {sha_mibs:.1} MiB/s (acc={sha_acc})",
        elapsed_secret.as_nanos() as f64 / iters as f64,
        elapsed_clean.as_nanos() as f64 / iters as f64,
    );
}
