//! End-to-end integration tests for `osmund-headless` library, CLI binary,
//! MCP JSON-RPC stdio server, provisioning bundle renderer, and profile sync.

use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use osmund_core::{CePlusControl, ControlStatus, OsAdapter, OsKind, SecurityAuditor, ThemeTarget};
use osmund_headless::delta::{
    FORBIDDEN_GUI_PACKAGES, FORBIDDEN_TELEMETRY_PACKAGES, IDLE_RAM_BUDGET_MB,
    REQUIRED_AGENT_PACKAGES,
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
    build_bwrap_plan, SandboxConfig, SandboxNetworkMode, SecretMount, VirtualSessionAllocator,
};
use osmund_headless::system::{SyntheticSystemInspector, SystemState};
use osmund_headless::HeadlessNode;
use osmund_mcp::McpToolProvider;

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

    // Inspect node through SyntheticSystemInspector and verify all core traits
    let inspector = SyntheticSystemInspector::new(state);
    let node = HeadlessNode::inspect_with(&inspector).unwrap();
    assert_eq!(node.os_kind(), OsKind::Headless);
    assert_eq!(node.current_theme_id().unwrap(), "none-headless");
    let audit = node.audit_ce_plus().unwrap();
    assert!(audit.passed());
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

    // Verify MCP server reports deferred reboot status
    let mcp = node.mcp_server(15_000);
    let reboot_json = mcp.call_tool("headless_reboot_status", "{}").unwrap();
    assert!(reboot_json.contains("\"decision\":\"deferred\""));
}

#[test]
fn ce_plus_audit_and_doctor_catch_all_policy_regressions() {
    let mut bad = SystemState::compliant_default("agent-drifted", 640);
    bad.firewall_default_deny = false;
    bad.tailscale_connected = false;
    bad.luks2_enabled = false;
    bad.unattended_upgrades_enabled = false;
    bad.bwrap_available = false;
    bad.sshd_hardened = false;
    bad.disk_usage_percent = 95;
    bad.oom_kill_events = 2;
    bad.failed_systemd_units.push("tailscaled.service".into());
    bad.installed_packages.push("xorg".into());
    bad.installed_packages.push("ubuntu-report".into());
    bad.listening_sockets.push(ListeningSocket {
        protocol: SocketProtocol::Tcp,
        address: "0.0.0.0".into(),
        port: 8080,
        process: Some("rogue".into()),
    });

    let node = HeadlessNode::from_state(bad);
    let report = node.audit_ce_plus().unwrap();
    assert!(!report.passed());
    assert_eq!(
        report
            .findings
            .iter()
            .filter(|f| f.status == ControlStatus::Fail)
            .count(),
        5
    );

    let engine = node.doctor_engine(20_000, true);
    let findings = engine.diagnose();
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
}

#[test]
fn cli_status_audit_doctor_and_sandbox_plan_work_end_to_end() {
    let status = Command::new(bin_path())
        .args([
            "status",
            "--synthetic",
            "--hostname",
            "agent-ci-01",
            "--json",
        ])
        .output()
        .expect("run status");
    assert!(status.status.success());
    let stdout = String::from_utf8_lossy(&status.stdout);
    assert!(stdout.contains("\"hostname\":\"agent-ci-01\""));
    assert!(stdout.contains("\"os\":\"headless\""));

    let audit = Command::new(bin_path())
        .args(["audit", "--synthetic", "--json"])
        .output()
        .expect("run audit");
    assert!(audit.status.success());
    let audit_out = String::from_utf8_lossy(&audit.stdout);
    assert!(audit_out.contains("\"passed\":true"));
    assert!(audit_out.contains("Cyber Essentials Plus v3.3.1"));

    let doctor = Command::new(bin_path())
        .args(["doctor", "--synthetic", "--json"])
        .output()
        .expect("run doctor");
    assert!(doctor.status.success());
    assert!(String::from_utf8_lossy(&doctor.stdout).contains("\"healthy\":true"));

    let sandbox = Command::new(bin_path())
        .args([
            "sandbox-plan",
            "--agent",
            "worker-ci",
            "--workspace",
            "/var/lib/osmund-agents/worker-ci/workspace",
            "--cmd",
            "cargo test",
            "--json",
        ])
        .output()
        .expect("run sandbox-plan");
    assert!(sandbox.status.success());
    let sb_out = String::from_utf8_lossy(&sandbox.stdout);
    assert!(sb_out.contains("\"program\":\"bwrap\""));
    assert!(sb_out.contains("--unshare-net"));
}

#[test]
fn cli_render_config_writes_complete_bare_metal_bundle() {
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

    let nft = fs::read_to_string(out_dir.join("etc/nftables.d/99-osmund-headless.nft"))
        .expect("read nft rules");
    assert!(nft.contains("policy drop;"));

    let slice = fs::read_to_string(out_dir.join("etc/systemd/system/osmund-agent.slice"))
        .expect("read agent slice");
    assert!(slice.contains("MemoryLow=512M"));

    let user_data = fs::read_to_string(out_dir.join("autoinstall/user-data"))
        .expect("read autoinstall user-data");
    assert!(user_data.contains("hostname: spare-pc-uk"));
    assert!(user_data.contains("clevis-tpm2"));
    assert!(user_data.contains("Target arch: arm64"));

    let meta_data = fs::read_to_string(out_dir.join("autoinstall/meta-data"))
        .expect("read autoinstall meta-data");
    assert!(meta_data.contains("instance-id: osmund-headless-baremetal"));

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
    assert_eq!(written.len(), 8);

    let _ = fs::remove_dir_all(&out_dir);
    let _ = fs::remove_dir_all(&vps_dir);
}

#[test]
fn cli_mcp_stdio_serves_jsonrpc_session() {
    let mut child = Command::new(bin_path())
        .args(["mcp-stdio", "--synthetic", "--hostname", "agent-mcp-01"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn mcp-stdio");

    {
        let stdin = child.stdin.as_mut().expect("open stdin");
        writeln!(stdin, r#"{{"jsonrpc":"2.0","id":1,"method":"initialize"}}"#).unwrap();
        writeln!(stdin, r#"{{"jsonrpc":"2.0","id":2,"method":"tools/list"}}"#).unwrap();
        writeln!(
            stdin,
            r#"{{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{{"name":"headless_state","arguments":{{}}}}}}"#
        )
        .unwrap();
        writeln!(
            stdin,
            r#"{{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{{"name":"headless_redact_crash_report","arguments":{{"component":"agent","raw_log":"ops@osmund.uk used sk-live-secret"}}}}}}"#
        )
        .unwrap();
    }

    let output = child.wait_with_output().expect("wait mcp-stdio");
    assert!(output.status.success());
    let lines: Vec<String> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::to_string)
        .collect();
    assert_eq!(lines.len(), 4);
    assert!(lines[0].contains("osmund-headless"));
    assert!(lines[1].contains("headless_security_audit"));
    assert!(lines[2].contains("agent-mcp-01"));
    assert!(!lines[3].contains("ops@osmund.uk"));
    assert!(!lines[3].contains("sk-live-secret"));
    assert!(lines[3].contains("<REDACTED_EMAIL>"));
    assert!(lines[3].contains("<REDACTED_SECRET>"));
}
