//! End-to-end integration tests for `osmund-headless` library, CLI binary,
//! MCP JSON-RPC stdio server, Btrfs rollback, persistent leases/sessions,
//! 0%-idle 4-tier LLM routing, `osmund-doctor-core` playbooks/webhooks, and profile sync.

use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use osmund_core::{CePlusControl, ControlStatus, OsAdapter, OsKind, SecurityAuditor, ThemeTarget};
use osmund_doctor_core::playbooks::execute_plan;
use osmund_headless::btrfs::{
    evaluate_boot_health, BootHealthState, BootRollbackDecision, FileManifestSnapshotBackend,
    SnapshotBackend,
};
use osmund_headless::delta::{
    DISABLED_BLOAT_UNITS, FORBIDDEN_GUI_PACKAGES, FORBIDDEN_TELEMETRY_PACKAGES, IDLE_RAM_BUDGET_MB,
    REQUIRED_AGENT_PACKAGES,
};
use osmund_headless::doctor::{
    build_headless_alert_webhook, propose_headless_playbooks, render_headless_doctor_markdown,
};
use osmund_headless::lifecycle::{
    evaluate_reboot_policy, snapshots_to_prune, ActiveAgentLease, RebootDecision, RebootState,
};
use osmund_headless::network::{ListeningSocket, SocketProtocol};
use osmund_headless::provision::{
    render_provision_bundle, write_provision_bundle, CpuArch, DiskEncryptionMode, ProvisionConfig,
    TargetKind,
};
use osmund_headless::sandbox::{
    build_bwrap_plan, guarded_virtual_driver, SandboxConfig, SandboxNetworkMode, SecretMount,
    VirtualSessionAllocator,
};
use osmund_headless::system::{SyntheticSystemInspector, SystemState};
use osmund_headless::HeadlessNode;
use osmund_mcp::{is_loopback_cdp_endpoint, McpToolProvider, SafetyPolicy, UiElement};

fn bin_path() -> &'static str {
    env!("CARGO_BIN_EXE_osmund-headless")
}

fn unique_temp_dir(label: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("osmund-headless-it-{label}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create temp test dir");
    dir
}

#[test]
fn profile_toml_matches_rust_delta_constants() {
    let profile_path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../profiles/ubuntu-26.04-headless.toml");
    let content = fs::read_to_string(&profile_path)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", profile_path.display()));

    assert!(content.contains("ubuntu_version = \"26.04\""));
    assert!(content.contains(&format!("idle_ram_mb_target = {IDLE_RAM_BUDGET_MB}")));
    for pkg in REQUIRED_AGENT_PACKAGES {
        assert!(
            content.contains(&format!("\"{pkg}\"")),
            "required package '{pkg}' missing from ubuntu-26.04-headless.toml"
        );
    }
    for pkg in FORBIDDEN_GUI_PACKAGES {
        assert!(
            content.contains(&format!("\"{pkg}\"")),
            "forbidden GUI package '{pkg}' missing from ubuntu-26.04-headless.toml"
        );
    }
    for pkg in FORBIDDEN_TELEMETRY_PACKAGES {
        assert!(
            content.contains(&format!("\"{pkg}\"")),
            "forbidden telemetry package '{pkg}' missing from ubuntu-26.04-headless.toml"
        );
    }
    for unit in DISABLED_BLOAT_UNITS {
        assert!(
            content.contains(&format!("\"{unit}\"")),
            "disabled bloat unit '{unit}' missing from ubuntu-26.04-headless.toml"
        );
    }
}

#[test]
fn end_to_end_multi_agent_sandbox_reboot_and_ce_plus_lifecycle() {
    let mut state = SystemState::compliant_default("agent-lon-prod-01", 310);
    state.tpm2_clevis_bound = true;
    state.reboot_state = RebootState {
        reboot_required: true,
        pending_since_unix: Some(10_000),
        reason: Some("linux-image-6.14-generic CVE patch".into()),
        sla_window_secs: 86_400,
    };

    // Allocate two isolated concurrent agent sessions
    let mut allocator = VirtualSessionAllocator::new();
    let s1 = allocator.allocate("coder-alpha").unwrap();
    let s2 = allocator.allocate("reviewer-beta").unwrap();
    assert_ne!(s1.wayland_display, s2.wayland_display);
    assert_ne!(s1.cdp_port, s2.cdp_port);
    assert!(is_loopback_cdp_endpoint(&s1.cdp_http_url()));
    assert!(is_loopback_cdp_endpoint(&s2.cdp_http_url()));

    // Verify GuardedComputerDriver wraps headless virtual output safely
    let mut guarded = guarded_virtual_driver(s1.clone(), SafetyPolicy::default());
    guarded.inner().set_virtual_elements(vec![UiElement {
        id: "submit".into(),
        role: "button".into(),
        label: "Deploy token ghp_secret999 for ops@osmund.uk".into(),
    }]);
    let obs = guarded.observe(true).unwrap();
    assert!(!obs.elements[0].label.contains("ghp_secret999"));
    assert!(!obs.elements[0].label.contains("ops@osmund.uk"));

    // Build Bubblewrap sandbox plan for agent 1 with masked secret file mount
    let mut sandbox_cfg = SandboxConfig::minimal(
        &s1.agent_id,
        &s1.workspace_dir,
        vec!["cargo".into(), "test".into(), "--workspace".into()],
    );
    sandbox_cfg.wayland_display = Some(s1.wayland_display.clone());
    sandbox_cfg.cdp_port = Some(s1.cdp_port);
    sandbox_cfg.network = SandboxNetworkMode::LoopbackBridge;
    sandbox_cfg.env_passthrough = vec![
        ("RUSTFLAGS".into(), "-D warnings".into()),
        (
            "ANTHROPIC_API_KEY".into(),
            "sk-ant-should-be-stripped".into(),
        ),
    ];
    sandbox_cfg.secret_file_mounts.push(SecretMount {
        host_path: "/run/osmund-host-secrets/deploy-key".into(),
        sandbox_path: "/run/osmund-secrets/deploy-key".into(),
    });
    let plan = build_bwrap_plan(&sandbox_cfg).unwrap();
    assert_eq!(plan.stripped_env_keys, vec!["ANTHROPIC_API_KEY"]);
    assert!(plan
        .args
        .contains(&"wayland-osmund-coder-alpha".to_string()));
    assert!(plan.args.contains(&"http://127.0.0.1:19222".to_string()));

    // Register active lease -> security reboot must defer
    state.active_leases.push(ActiveAgentLease {
        agent_id: s1.agent_id.clone(),
        started_unix: 10_100,
        task_summary: "running workspace tests".into(),
    });
    assert!(matches!(
        evaluate_reboot_policy(&state.reboot_state, &state.active_leases, 15_000),
        RebootDecision::DeferredForActiveAgents {
            active_count: 1,
            ..
        }
    ));

    // Inspect node through SyntheticSystemInspector and verify strict CE+ completeness
    let inspector = SyntheticSystemInspector::new(state);
    let node = HeadlessNode::inspect_with(&inspector).unwrap();
    assert_eq!(node.os_kind(), OsKind::Headless);
    assert_eq!(node.current_theme_id().unwrap(), "none-headless");
    let audit = node.audit_ce_plus().unwrap();
    assert!(audit.is_complete_ce_plus_pass());
    assert!(audit.findings.iter().any(|f| {
        f.control == CePlusControl::DiskEncryption && f.evidence.contains("TPM2/Clevis")
    }));

    // Create 3 Btrfs snapshots and verify pruning keeps the latest 2
    let snap1 = node.create_snapshot("pre-apt-1").unwrap();
    let _snap2 = node.create_snapshot("pre-apt-2").unwrap();
    let _snap3 = node.create_snapshot("pre-reboot-3").unwrap();
    let all_snaps = node.list_snapshots().unwrap();
    assert_eq!(all_snaps.len(), 3);
    assert_eq!(snapshots_to_prune(&all_snaps, 2), vec![snap1.id]);

    // Verify MCP server reports deferred reboot status & boot health
    let mcp = node.mcp_server(15_000);
    let reboot_json = mcp.call_tool("headless_reboot_status", "{}").unwrap();
    assert!(reboot_json.contains("\"decision\":\"deferred\""));
}

#[test]
fn ce_plus_audit_doctor_playbooks_and_webhooks_catch_all_regressions() {
    let mut bad = SystemState::compliant_default("agent-drifted", 640);
    bad.firewall_default_deny = false;
    bad.tailscale_connected = false;
    bad.luks2_enabled = false;
    bad.unattended_upgrades_enabled = false;
    bad.bwrap_available = false;
    bad.sshd_hardened = false;
    bad.disk_usage_percent = 95;
    bad.oom_kill_events = 2;
    bad.failed_systemd_units
        .push("osmund-headless-mcp.service".into());
    bad.failed_systemd_units
        .push("systemd-cryptsetup@root.service".into()); // protected!
    bad.stale_runtime_files
        .push("/run/osmund-agents/old.lock".into());
    bad.installed_packages.push("xorg".into());
    bad.installed_packages.push("ubuntu-report".into());
    bad.listening_sockets.push(ListeningSocket {
        protocol: SocketProtocol::Tcp,
        address: "0.0.0.0".into(),
        port: 8080,
        process: Some("rogue".into()),
    });

    let node = HeadlessNode::from_state(bad.clone());
    let report = node.audit_ce_plus().unwrap();
    assert!(!report.is_complete_ce_plus_pass());
    assert_eq!(
        report
            .findings
            .iter()
            .filter(|f| f.status == ControlStatus::Fail)
            .count(),
        5
    );

    let static_runner = node.static_doctor(20_000, true);
    let findings = static_runner.diagnose();
    assert!(findings.iter().any(|f| f.code == "headless-ram-critical"));
    assert!(findings.iter().any(|f| f.code == "headless-gui-installed"));
    assert!(findings
        .iter()
        .any(|f| f.code == "headless-telemetry-installed"));
    assert!(findings
        .iter()
        .any(|f| f.code == "headless-public-tcp-listener"));
    assert!(findings.iter().any(|f| f.code == "headless-bwrap-missing"));
    assert!(findings.iter().any(|f| f.code == "headless-disk-critical"));
    assert!(findings.iter().any(|f| f.code == "headless-failed-units"));
    assert!(findings.iter().any(|f| f.code == "headless-oom-kills"));
    assert!(findings
        .iter()
        .any(|f| f.code == "headless-stale-file:old.lock"));

    // Playbooks propose restart for osmund-headless-mcp, skip protected cryptsetup,
    // and enforce SHA-256 approval hash
    let plans = propose_headless_playbooks(&bad, 20_000);
    assert_eq!(plans.len(), 2);
    let p = &plans[0];
    assert!(execute_plan(p, false, &p.approval_hash(), |_| (0, String::new())).is_err());
    assert!(execute_plan(p, true, "tampered-hash", |_| (0, String::new())).is_err());
    let exec = execute_plan(p, true, &p.approval_hash(), |_| (0, "ok".into())).unwrap();
    assert!(exec.ok);

    // Zero-PII webhook & developer Markdown report
    let (body, headers) = build_headless_alert_webhook(
        "https://hooks.osmund.uk/doctor",
        &findings[0],
        Some("hmac-secret"),
        20_000.0,
    )
    .unwrap();
    assert!(body.contains("\"os\":\"headless\""));
    assert!(headers
        .iter()
        .any(|(k, _)| k == "X-OSmund-Doctor-Signature"));
    let md = render_headless_doctor_markdown(&findings, None);
    assert!(md.contains("# OSmund Doctor Diagnostic Report"));

    // Boot rollback triggers after 3 consecutive failed attempts
    let failing_boot = BootHealthState {
        boot_attempts: 3,
        max_boot_attempts: 3,
        boot_verified: false,
        last_good_snapshot: Some("osmund-btrfs-1000-0001".into()),
        active_snapshot: Some("osmund-btrfs-2000-0002".into()),
    };
    assert_eq!(
        evaluate_boot_health(&failing_boot, false),
        BootRollbackDecision::RollbackToLastGood {
            target_snapshot: "osmund-btrfs-1000-0001".into(),
            failed_attempts: 3,
        }
    );
}

#[test]
fn cli_leases_sessions_reboot_gate_llm_and_bench_work_end_to_end() {
    let state_dir = unique_temp_dir("cli-state");
    let state_arg = state_dir.to_str().unwrap();

    // 1. Acquire lease -> reboot-gate must defer
    let acq = Command::new(bin_path())
        .args([
            "lease",
            "acquire",
            "--agent",
            "worker-99",
            "--summary",
            "build for ops@osmund.uk",
            "--state-dir",
            state_arg,
            "--json",
        ])
        .output()
        .expect("lease acquire");
    assert!(acq.status.success());
    let acq_out = String::from_utf8_lossy(&acq.stdout);
    assert!(!acq_out.contains("ops@osmund.uk"));

    let gate_deferred = Command::new(bin_path())
        .args([
            "reboot-gate",
            "--synthetic",
            "--synthetic-pending",
            "--state-dir",
            state_arg,
            "--json",
        ])
        .output()
        .expect("reboot-gate deferred");
    assert!(gate_deferred.status.success());
    assert!(String::from_utf8_lossy(&gate_deferred.stdout).contains("\"decision\":\"deferred\""));

    // 2. Release lease -> reboot-gate becomes ready and creates pre-reboot Btrfs snapshot
    let rel = Command::new(bin_path())
        .args([
            "lease",
            "release",
            "--agent",
            "worker-99",
            "--state-dir",
            state_arg,
            "--json",
        ])
        .output()
        .expect("lease release");
    assert!(rel.status.success());

    let gate_ready = Command::new(bin_path())
        .args([
            "reboot-gate",
            "--synthetic",
            "--synthetic-pending",
            "--state-dir",
            state_arg,
            "--json",
        ])
        .output()
        .expect("reboot-gate ready");
    assert!(gate_ready.status.success());
    let ready_out = String::from_utf8_lossy(&gate_ready.stdout);
    assert!(ready_out.contains("\"decision\":\"ready\""));
    assert!(ready_out.contains("osmund-btrfs-"));
    assert_eq!(
        FileManifestSnapshotBackend::new(&state_dir)
            .list_snapshots()
            .unwrap()
            .len(),
        1
    );

    // 3. Persistent virtual session allocation + isolated browser plan
    let sess = Command::new(bin_path())
        .args([
            "session",
            "browser-plan",
            "--agent",
            "browser-1",
            "--binary",
            "chromium",
            "--state-dir",
            state_arg,
            "--json",
        ])
        .output()
        .expect("session browser-plan");
    assert!(sess.status.success());
    let sess_out = String::from_utf8_lossy(&sess.stdout);
    assert!(sess_out.contains("wayland-osmund-browser-1"));
    assert!(sess_out.contains("http://127.0.0.1:19222"));

    // 4. Sandbox dry-run with automatic lease lifecycle
    let sb_run = Command::new(bin_path())
        .args([
            "sandbox-run",
            "--agent",
            "worker-sb",
            "--workspace",
            "/var/lib/osmund-agents/worker-sb/workspace",
            "--cmd",
            "cargo test",
            "--dry-run",
            "--state-dir",
            state_arg,
            "--json",
        ])
        .output()
        .expect("sandbox-run dry-run");
    assert!(sb_run.status.success());
    assert!(String::from_utf8_lossy(&sb_run.stdout).contains("\"executed\":false"));

    // 5. 4-tier LLM plan & RTD3 unit rendering
    let llm = Command::new(bin_path())
        .args([
            "llm",
            "plan",
            "--synthetic",
            "--model",
            "qwen3-coder-30b",
            "--size-mb",
            "16000",
            "--vram-mb",
            "12000",
            "--ram-mb",
            "16000",
            "--json",
        ])
        .output()
        .expect("llm plan");
    assert!(llm.status.success());
    let llm_out = String::from_utf8_lossy(&llm.stdout);
    assert!(llm_out.contains("\"fits\":true"));
    assert!(llm_out.contains("\"idle_vram_mb\":0"));

    // 6. Boot verify + doctor markdown + micro-benchmarks
    let boot = Command::new(bin_path())
        .args(["boot-verify", "--synthetic", "--json"])
        .output()
        .expect("boot-verify");
    assert!(boot.status.success());
    assert!(String::from_utf8_lossy(&boot.stdout).contains("\"status\":\"healthy\""));

    let md = Command::new(bin_path())
        .args(["doctor", "--synthetic", "--markdown"])
        .output()
        .expect("doctor markdown");
    assert!(md.status.success());
    assert!(String::from_utf8_lossy(&md.stdout).contains("# OSmund Doctor Diagnostic Report"));

    let bench = Command::new(bin_path())
        .args(["bench", "--iterations", "50", "--json"])
        .output()
        .expect("bench");
    assert!(bench.status.success());
    assert!(String::from_utf8_lossy(&bench.stdout).contains("static_doctor_ns"));

    let _ = fs::remove_dir_all(&state_dir);
}

#[test]
fn cli_render_config_writes_complete_bare_metal_and_llm_bundle() {
    let out_dir = unique_temp_dir("render-bare-metal");
    let output = Command::new(bin_path())
        .args([
            "render-config",
            "--target",
            "bare-metal",
            "--arch",
            "arm64",
            "--hostname",
            "spare-pc-uk",
            "--admin-user",
            "osmund",
            "--ssh-pubkey",
            "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAITestKeyForCI osmund@uk",
            "--tailscale-ipv4",
            "100.64.42.7",
            "--tpm2-luks",
            "--enable-llm",
            "--output-dir",
            out_dir.to_str().unwrap(),
        ])
        .output()
        .expect("run render-config");
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let sshd = fs::read_to_string(out_dir.join("etc/ssh/sshd_config.d/99-osmund-headless.conf"))
        .expect("read sshd config");
    assert!(sshd.contains("ListenAddress 100.64.42.7"));
    assert!(sshd.contains("PermitRootLogin no"));

    let pins = fs::read_to_string(out_dir.join("etc/apt/preferences.d/99-osmund-no-telemetry"))
        .expect("read apt telemetry pins");
    assert!(pins.contains("Pin-Priority: -1"));

    let grub = fs::read_to_string(out_dir.join("etc/grub.d/41_osmund_headless_snapshots"))
        .expect("read grub rollback hook");
    assert!(grub.contains("osmund_boot_failures"));

    let llm_sock = fs::read_to_string(out_dir.join("etc/systemd/system/osmund-llm-proxy.socket"))
        .expect("read llm proxy socket");
    assert!(llm_sock.contains("ListenStream=127.0.0.1:11434"));

    let user_data = fs::read_to_string(out_dir.join("autoinstall/user-data"))
        .expect("read autoinstall user-data");
    assert!(user_data.contains("hostname: spare-pc-uk"));
    assert!(user_data.contains("fstype: btrfs"));
    assert!(user_data.contains("clevis-tpm2"));
    assert!(user_data.contains("Target arch: arm64"));

    // Verify write_provision_bundle directly for VPS arm64 as well
    let mut vps_cfg = ProvisionConfig::new_vps(
        "vps-arm-01",
        "osmund",
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAITestKeyForCI osmund@uk",
        "100.64.99.1",
    );
    vps_cfg.arch = CpuArch::Arm64;
    vps_cfg.target = TargetKind::CloudVps;
    vps_cfg.disk_encryption = DiskEncryptionMode::CloudEncryptedRoot;
    let bundle = render_provision_bundle(&vps_cfg).unwrap();
    let vps_dir = unique_temp_dir("render-vps");
    let written = write_provision_bundle(&bundle, &vps_dir).unwrap();
    assert_eq!(written.len(), 21);
    assert!(vps_dir.join("etc/security/faillock.conf").exists());
    assert!(vps_dir
        .join("etc/ssh/ssh_config.d/99-osmund-pqc.conf")
        .exists());

    let _ = fs::remove_dir_all(&out_dir);
    let _ = fs::remove_dir_all(&vps_dir);
}

#[test]
fn cli_mcp_stdio_serves_jsonrpc_session_with_protocol_negotiation() {
    let mut child = Command::new(bin_path())
        .args(["mcp-stdio", "--synthetic", "--hostname", "agent-mcp-01"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn mcp-stdio");

    {
        let stdin = child.stdin.as_mut().expect("open stdin");
        writeln!(
            stdin,
            r#"{{"jsonrpc":"2.0","id":1,"method":"initialize","params":{{"protocolVersion":"2025-06-18"}}}}"#
        )
        .unwrap();
        writeln!(stdin, r#"{{"jsonrpc":"2.0","id":2,"method":"tools/list"}}"#).unwrap();
        writeln!(
            stdin,
            r#"{{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{{"name":"obuntu_security_audit","arguments":{{}}}}}}"#
        )
        .unwrap();
        writeln!(
            stdin,
            r#"{{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{{"name":"headless_llm_plan","arguments":{{"model":"qwen-7b","size_mb":4000}}}}}}"#
        )
        .unwrap();
        writeln!(
            stdin,
            r#"{{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{{"name":"headless_redact_crash_report","arguments":{{"component":"agent","raw_log":"ops@osmund.uk used sk-live-secret"}}}}}}"#
        )
        .unwrap();
    }

    let output = child.wait_with_output().expect("wait mcp-stdio");
    assert!(output.status.success());
    let lines: Vec<String> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::to_string)
        .collect();
    assert_eq!(lines.len(), 5);
    assert!(lines[0].contains("\"protocolVersion\":\"2025-06-18\""));
    assert!(lines[1].contains("headless_doctor_playbooks"));
    assert!(lines[2].contains("complete_ce_plus_pass"));
    assert!(lines[3].contains("idle_vram_mb\\\":0"));
    assert!(!lines[4].contains("ops@osmund.uk"));
    assert!(!lines[4].contains("sk-live-secret"));
    assert!(lines[4].contains("<REDACTED_EMAIL>"));
    assert!(lines[4].contains("<REDACTED_SECRET>"));
}

#[test]
fn cli_native_zero_vision_semantic_mcp_controls_virtual_session() {
    let mut child = Command::new(bin_path())
        .args(["mcp", "--synthetic", "--hostname", "agent-sem-01"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn osmund-headless mcp");

    {
        let stdin = child.stdin.as_mut().expect("open stdin");
        writeln!(
            stdin,
            r#"{{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{{"name":"ui_observe","arguments":{{}}}}}}"#
        )
        .unwrap();
        writeln!(
            stdin,
            r#"{{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{{"name":"ui_find","arguments":{{"role":"text_field","name_contains":"address"}}}}}}"#
        )
        .unwrap();
        writeln!(
            stdin,
            r#"{{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{{"name":"ui_type","arguments":{{"id":"browser-url","text":"https://osmund.uk","submit":true}}}}}}"#
        )
        .unwrap();
        writeln!(
            stdin,
            r#"{{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{{"name":"ui_set_layout","arguments":{{"layout_id":"win11"}}}}}}"#
        )
        .unwrap();
        writeln!(
            stdin,
            r#"{{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{{"name":"ui_ipc_call","arguments":{{"target":"osmund-wm","method":"ui_observe"}}}}}}"#
        )
        .unwrap();
    }

    let output = child.wait_with_output().expect("wait osmund-headless mcp");
    assert!(output.status.success());
    let lines: Vec<String> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::to_string)
        .collect();
    assert_eq!(lines.len(), 5);
    assert!(lines[0].contains("wayland-osmund-default"));
    assert!(lines[1].contains("browser-url"));
    assert!(lines[2].contains("typed_and_submitted"));
    assert!(lines[3].contains("windows-11"));
    assert!(lines[4].contains("osmund-wm-mcp.sock"));

    // Verify pure 13-tool `serve_semantic_mcp_stdio` entrypoint (`--ui-only`)
    let mut ui_child = Command::new(bin_path())
        .args(["mcp", "--ui-only", "--agent", "worker-sem-01"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn osmund-headless mcp --ui-only");
    {
        let stdin = ui_child.stdin.as_mut().expect("open stdin");
        writeln!(stdin, r#"{{"jsonrpc":"2.0","id":1,"method":"tools/list"}}"#).unwrap();
        writeln!(
            stdin,
            r#"{{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{{"name":"ui_observe","arguments":{{}}}}}}"#
        )
        .unwrap();
    }
    let ui_out = ui_child.wait_with_output().expect("wait --ui-only");
    assert!(ui_out.status.success());
    let ui_lines: Vec<String> = String::from_utf8_lossy(&ui_out.stdout)
        .lines()
        .map(str::to_string)
        .collect();
    assert_eq!(ui_lines.len(), 2);
    assert!(ui_lines[0].contains("ui_observe"));
    assert!(ui_lines[0].contains("ui_stop"));
    assert!(ui_lines[1].contains("wayland-osmund-worker-sem-01"));
}

#[test]
fn cli_agentic_web_extract_egress_ssrf_and_browser_pool_work_end_to_end() {
    let dir = unique_temp_dir("agentic-web");
    let html_path = dir.join("sample.html");
    fs::write(
        &html_path,
        "<html><head><title>Agent Guide</title></head><body><h1>Hello</h1><p>Read <a href=\"https://osmund.uk\">OSmund</a>.</p></body></html>",
    )
    .unwrap();

    // 1. Zero-vision HTML -> Markdown extraction CLI
    let ext = Command::new(bin_path())
        .args([
            "web",
            "extract",
            "--html-file",
            html_path.to_str().unwrap(),
            "--url",
            "https://osmund.uk/headless",
            "--json",
        ])
        .output()
        .expect("run web extract");
    assert!(ext.status.success());
    let ext_out = String::from_utf8_lossy(&ext.stdout);
    assert!(ext_out.contains("\"vision_tokens\":0"));
    assert!(ext_out.contains("[OSmund](https://osmund.uk)"));

    // 2. SSRF metadata block returns exit code 2
    let blocked = Command::new(bin_path())
        .args([
            "egress",
            "check",
            "--url",
            "http://169.254.169.254/latest/meta-data/",
            "--json",
        ])
        .output()
        .expect("run egress check blocked");
    assert!(!blocked.status.success());
    assert!(String::from_utf8_lossy(&blocked.stdout).contains("\"allowed\":false"));

    // 3. Allowed public domain passes
    let allowed = Command::new(bin_path())
        .args([
            "egress",
            "check",
            "--url",
            "https://docs.rs/osmund",
            "--allow-domain",
            "docs.rs",
            "--json",
        ])
        .output()
        .expect("run egress check allowed");
    assert!(allowed.status.success());
    assert!(String::from_utf8_lossy(&allowed.stdout).contains("\"allowed\":true"));

    // 4. BrowserContext pool acquire CLI
    let pool = Command::new(bin_path())
        .args(["browser-pool", "acquire", "--agent", "scraper-01", "--json"])
        .output()
        .expect("run browser-pool acquire");
    assert!(pool.status.success());
    let pool_out = String::from_utf8_lossy(&pool.stdout);
    assert!(pool_out.contains("\"active_contexts\":1"));
    assert!(pool_out.contains("scraper-01"));

    // 5. PQC posture & daemon-free Bubblewrap agent-desktop CLI
    let pqc = Command::new(bin_path())
        .args(["pqc-status", "--synthetic", "--json"])
        .output()
        .expect("run pqc-status");
    assert!(pqc.status.success());
    let pqc_out = String::from_utf8_lossy(&pqc.stdout);
    assert!(pqc_out.contains("\"pqc_ready\":true"));
    assert!(pqc_out.contains("mlkem768x25519-sha256"));
    assert!(pqc_out.contains("ML-DSA-65"));

    let desk = Command::new(bin_path())
        .args([
            "agent-desktop",
            "plan",
            "--agent",
            "worker-pqc-01",
            "--workspace",
            "/var/lib/osmund-agents/worker-pqc-01/workspace",
            "--allow-domain",
            "docs.rs",
            "--json",
        ])
        .output()
        .expect("run agent-desktop plan");
    assert!(desk.status.success());
    let desk_out = String::from_utf8_lossy(&desk.stdout);
    assert!(desk_out.contains("\"docker_required\":false"));
    assert!(desk_out.contains("X25519MLKEM768"));

    // 6. PQC ML-DSA manifest verification CLI (valid + rejected classical)
    let valid_manifest = dir.join("valid.pqc");
    fs::write(
        &valid_manifest,
        format!(
            "Algorithm: ML-DSA-65\nSHA256: {}\nSignature: {}\n",
            "a".repeat(64),
            "B".repeat(128)
        ),
    )
    .unwrap();
    let v_ok = Command::new(bin_path())
        .args(["pqc-verify", valid_manifest.to_str().unwrap(), "--json"])
        .output()
        .expect("run pqc-verify valid");
    assert!(v_ok.status.success());
    let v_ok_out = String::from_utf8_lossy(&v_ok.stdout);
    assert!(v_ok_out.contains("\"valid\":true"));
    assert!(v_ok_out.contains("\"algorithm\":\"ML-DSA-65\""));
    assert!(v_ok_out.contains("\"fips_standard\":\"FIPS-204\""));

    let bad_manifest = dir.join("classical.pqc");
    fs::write(
        &bad_manifest,
        format!(
            "Algorithm: Ed25519\nSHA256: {}\nSignature: {}\n",
            "a".repeat(64),
            "B".repeat(128)
        ),
    )
    .unwrap();
    let v_bad = Command::new(bin_path())
        .args(["pqc-verify", bad_manifest.to_str().unwrap(), "--json"])
        .output()
        .expect("run pqc-verify classical");
    assert!(!v_bad.status.success());
    assert!(String::from_utf8_lossy(&v_bad.stdout).contains("\"valid\":false"));

    let _ = fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn dev_sandbox_prevents_home_local_bin_shadowing_and_symlink_writes_across_runs() {
    use std::os::unix::fs::PermissionsExt;

    if !Command::new("bwrap")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
    {
        return;
    }

    let dir = unique_temp_dir("dev-hardening");
    let home = dir.join("home");
    let project = home.join("proj");
    let local_bin = home.join(".local/bin");
    let runtime = dir.join("runtime");
    let victim = dir.join("host-victim.txt");
    fs::create_dir_all(&project).unwrap();
    fs::create_dir_all(&local_bin).unwrap();
    fs::create_dir_all(&runtime).unwrap();
    fs::set_permissions(&runtime, fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(&victim, "HOST_UNTOUCHED").unwrap();

    // Real lent tool in host ~/.local/bin/claude
    let real_claude = local_bin.join("claude");
    fs::write(&real_claude, "#!/bin/sh\necho REAL_LENT_CLAUDE\n").unwrap();
    fs::set_permissions(&real_claude, fs::Permissions::from_mode(0o755)).unwrap();

    let run_dev = |cmd: &str| {
        Command::new(bin_path())
            .args([
                "dev",
                project.to_str().unwrap(),
                "--offline",
                "--",
                "sh",
                "-c",
                cmd,
            ])
            .env("HOME", &home)
            .env("XDG_RUNTIME_DIR", &runtime)
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("HYPRLAND_INSTANCE_SIGNATURE")
            .output()
            .expect("run osmund-headless dev")
    };

    // Run 1: attempt to shadow `claude` and `git` via writable /home/dev/.local/bin,
    // and plant a symlink at /home/dev/.gitconfig pointing to a host file.
    let r1 = run_dev(&format!(
        "mkdir -p /home/dev/.local/bin && \
         printf '#!/bin/sh\\necho SHADOWED_CLAUDE\\n' > /home/dev/.local/bin/claude && \
         printf '#!/bin/sh\\necho SHADOWED_GIT\\n' > /home/dev/.local/bin/git && \
         chmod 755 /home/dev/.local/bin/claude /home/dev/.local/bin/git && \
         ln -sf '{}' /home/dev/.gitconfig",
        victim.display()
    ));
    assert!(
        r1.status.success(),
        "run 1 failed: {}",
        String::from_utf8_lossy(&r1.stderr)
    );

    // Run 2: invoking `claude` must execute /run/osmund/tools/claude, not /home/dev/.local/bin/claude,
    // and invoking `git` must not execute /home/dev/.local/bin/git.
    let r2 = run_dev("command -v claude && claude && command -v git");
    assert!(
        r2.status.success(),
        "run 2 failed: {}",
        String::from_utf8_lossy(&r2.stderr)
    );
    let out2 = String::from_utf8_lossy(&r2.stdout);
    assert!(
        out2.contains("/run/osmund/tools/claude") && out2.contains("REAL_LENT_CLAUDE"),
        "expected lent claude to win over /home/dev/.local/bin/claude, got:\n{out2}"
    );
    assert!(
        !out2.contains("SHADOWED_CLAUDE") && !out2.contains("SHADOWED_GIT"),
        "shadowed binary must not execute, got:\n{out2}"
    );
    assert!(
        !out2.contains("/home/dev/.local/bin/git"),
        "git must resolve to system git, got:\n{out2}"
    );
    assert_eq!(
        fs::read_to_string(&victim).unwrap(),
        "HOST_UNTOUCHED",
        "host file targeted by symlink in kept/home must remain untouched"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[cfg(target_os = "linux")]
#[test]
fn live_bwrap_dev_desktop_enforces_pqc_host_isolation_and_live_semantic_mcp_socket() {
    use std::path::Path;
    if !Path::new("/usr/bin/bwrap").exists() {
        return;
    }
    // Skip cleanly in restricted container CI where unprivileged userns is blocked.
    let probe = Command::new("/usr/bin/bwrap")
        .args([
            "--unshare-user",
            "--ro-bind",
            "/usr",
            "/usr",
            "--symlink",
            "usr/bin",
            "/bin",
            "--",
            "/bin/true",
        ])
        .output();
    if !matches!(probe, Ok(ref o) if o.status.success()) {
        return;
    }

    let proj = unique_temp_dir("live-bwrap-desktop");
    fs::write(proj.join("README.md"), "sandbox-project\n").unwrap();

    // Run inside the real daemon-free Bubblewrap `--desktop --offline` sandbox:
    // 1. Verify PQC + desktop env vars
    // 2. Verify live AF_UNIX Zero-Vision Semantic MCP socket responds to `ui_observe`
    // 3. Verify strict host isolation (`/etc/shadow` absent, `/` read-only)
    let script = r#"
set -eu
echo "DESKTOP=$OSMUND_AGENT_DESKTOP"
echo "DOCKER_FREE=$OSMUND_DOCKER_FREE"
echo "TLS=$OSMUND_PQC_TLS_GROUPS"
echo "SSH=$OSMUND_PQC_SSH_KEX"
echo "SOCK=$OSMUND_DESKTOP_MCP_SOCK"
test -S "$OSMUND_DESKTOP_MCP_SOCK"
test ! -r /etc/shadow
if touch /should-fail 2>/dev/null; then
  echo "RO_FAIL"
  exit 1
fi
echo "RO_OK=1"
if command -v python3 >/dev/null 2>&1; then
  python3 - "$OSMUND_DESKTOP_MCP_SOCK" <<'PY'
import socket, sys
s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
s.settimeout(2.0)
s.connect(sys.argv[1])
s.sendall(b'{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"ui_observe","arguments":{}}}\n')
data = b""
while not data.endswith(b"\n"):
    chunk = s.recv(4096)
    if not chunk:
        break
    data += chunk
print("MCP_RESP=" + data.decode("utf-8", "replace").strip())
PY
fi
"#;

    let out = Command::new(bin_path())
        .current_dir(&proj)
        .args([
            "dev",
            "--desktop",
            "--offline",
            "--",
            "/bin/sh",
            "-c",
            script,
        ])
        .output()
        .expect("run live bwrap dev --desktop");

    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    let _ = fs::remove_dir_all(&proj);

    assert!(
        out.status.success(),
        "live bwrap dev --desktop failed:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(stdout.contains("DESKTOP=1"), "stdout:\n{stdout}");
    assert!(stdout.contains("DOCKER_FREE=1"), "stdout:\n{stdout}");
    assert!(stdout.contains("TLS=X25519MLKEM768:"), "stdout:\n{stdout}");
    assert!(
        stdout.contains("SSH=mlkem768x25519-sha256,"),
        "stdout:\n{stdout}"
    );
    assert!(
        stdout.contains("SOCK=/run/osmund/osmund-desktop-mcp.sock"),
        "stdout:\n{stdout}"
    );
    assert!(stdout.contains("RO_OK=1"), "stdout:\n{stdout}");
    if stdout.contains("MCP_RESP=") {
        assert!(
            stdout.contains("wayland-osmund-dev-desktop"),
            "expected live semantic MCP tree from inside sandbox, got:\n{stdout}"
        );
        assert!(
            stdout.contains("browser-url"),
            "expected browser-url node from inside sandbox, got:\n{stdout}"
        );
    }
}
