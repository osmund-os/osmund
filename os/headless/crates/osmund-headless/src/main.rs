//! `osmund-headless` CLI: inspect node health, run Cyber Essentials Plus v3.3.1 audits,
//! execute `osmund-doctor` diagnostics/repairs, generate Bubblewrap sandbox plans,
//! render deterministic Ubuntu 26.04 LTS provisioning bundles, and serve local MCP over stdio.

use std::env;
use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use osmund_core::{OsAdapter, SecurityAuditor};
use osmund_headless::provision::{
    render_provision_bundle, write_provision_bundle, CpuArch, DiskEncryptionMode, ProvisionConfig,
    TargetKind,
};
use osmund_headless::sandbox::{build_bwrap_plan, SandboxConfig, SandboxNetworkMode};
use osmund_headless::{current_unix_secs, HeadlessNode};
use osmund_mcp::McpToolProvider;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() || matches!(args[0].as_str(), "-h" | "--help" | "help") {
        print_usage();
        return ExitCode::SUCCESS;
    }

    match run_cli(&args) {
        Ok(code) => code,
        Err(err) => {
            eprintln!("osmund-headless error: {err}");
            ExitCode::FAILURE
        }
    }
}

fn run_cli(args: &[String]) -> Result<ExitCode, String> {
    let cmd = args[0].as_str();
    let rest = &args[1..];
    let use_synthetic = has_flag(rest, "--synthetic");
    let as_json = has_flag(rest, "--json");

    let node = if use_synthetic {
        let host = get_opt(rest, "--hostname").unwrap_or_else(|| "osmund-headless-sim".into());
        let ram = get_opt(rest, "--idle-ram-mb")
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(280);
        HeadlessNode::new(host, ram)
    } else {
        HeadlessNode::from_linux_host()
    };

    let now = current_unix_secs();

    match cmd {
        "status" => {
            if as_json {
                let mcp = node.mcp_server(now);
                println!("{}", mcp.call_tool("headless_state", "{}")?);
            } else {
                let snap = node.health_snapshot()?;
                let st = node.state();
                println!("OSmund Headless Node: {}", snap.hostname);
                println!("  OS:           Ubuntu {} ({})", st.os_version, st.arch);
                println!(
                    "  Idle RAM:     {} MB / {} MB (budget <= 400 MB)",
                    snap.idle_ram_mb, st.total_ram_mb
                );
                println!("  Telemetry:    disabled={}", snap.telemetry_disabled);
                println!("  Tailscale:    connected={}", st.tailscale_connected);
                println!("  Bubblewrap:   available={}", st.bwrap_available);
            }
            Ok(ExitCode::SUCCESS)
        }
        "audit" => {
            let report = node.audit_ce_plus()?;
            if as_json {
                let mcp = node.mcp_server(now);
                println!("{}", mcp.call_tool("headless_security_audit", "{}")?);
            } else {
                println!(
                    "Security Audit ({}) — passed={}",
                    report.standard,
                    report.passed()
                );
                for f in &report.findings {
                    println!("  [{:?}] {:?}: {}", f.status, f.control, f.evidence);
                }
            }
            if report.passed() {
                Ok(ExitCode::SUCCESS)
            } else {
                Ok(ExitCode::from(2))
            }
        }
        "doctor" => {
            let do_fix = has_flag(rest, "--fix");
            let apply = has_flag(rest, "--apply");
            let engine = node.doctor_engine(now, !apply);
            let findings = engine.diagnose();

            if as_json {
                let mcp = node.mcp_server(now);
                if do_fix {
                    let arg = if apply { "{\"apply\":true}" } else { "{}" };
                    println!("{}", mcp.call_tool("headless_doctor_fix", arg)?);
                } else {
                    println!("{}", mcp.call_tool("headless_doctor_diagnose", "{}")?);
                }
            } else if findings.is_empty() {
                println!("OSmund Headless Doctor: all checks healthy (0 findings)");
            } else {
                println!("OSmund Headless Doctor: {} finding(s)", findings.len());
                for f in &findings {
                    println!(
                        "  [{:?}] {} (auto_fixable={}): {}",
                        f.severity, f.code, f.auto_fixable, f.summary
                    );
                }
                if do_fix {
                    let outcomes = engine.repair_all(&findings);
                    println!("Repairs ({} outcome(s)):", outcomes.len());
                    for o in &outcomes {
                        println!("  [fixed={}] {}: {}", o.fixed, o.code, o.detail);
                    }
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        "sandbox-plan" => {
            let agent_id = get_opt(rest, "--agent").unwrap_or_else(|| "agent-01".into());
            let workspace = get_opt(rest, "--workspace")
                .unwrap_or_else(|| format!("/var/lib/osmund-agents/{agent_id}/workspace"));
            let cmd_str = get_opt(rest, "--cmd").unwrap_or_else(|| "sh -c true".into());
            let command: Vec<String> = cmd_str.split_whitespace().map(str::to_string).collect();

            let mut cfg = SandboxConfig::minimal(agent_id, workspace, command);
            if has_flag(rest, "--allow-net") {
                cfg.network = SandboxNetworkMode::AllowOutbound;
            }
            let plan = build_bwrap_plan(&cfg)?;
            if as_json {
                let mcp = node.mcp_server(now);
                let args_json = format!(
                    "{{\"agent_id\":\"{}\",\"workspace\":\"{}\",\"command\":\"{}\",\"allow_net\":{}}}",
                    osmund_headless::mcp::json_escape(&cfg.agent_id),
                    osmund_headless::mcp::json_escape(&cfg.workspace_dir),
                    osmund_headless::mcp::json_escape(&cmd_str),
                    cfg.network != SandboxNetworkMode::Isolated
                );
                println!("{}", mcp.call_tool("headless_sandbox_plan", &args_json)?);
            } else {
                println!("{} {}", plan.program, plan.args.join(" "));
            }
            Ok(ExitCode::SUCCESS)
        }
        "render-config" => {
            let target = match get_opt(rest, "--target").as_deref() {
                Some("bare-metal") => TargetKind::BareMetal,
                Some("vps") | None => TargetKind::CloudVps,
                Some(other) => {
                    return Err(format!("invalid --target '{other}' (use vps|bare-metal)"))
                }
            };
            let arch = match get_opt(rest, "--arch").as_deref() {
                Some("arm64") => CpuArch::Arm64,
                Some("amd64") | None => CpuArch::Amd64,
                Some(other) => return Err(format!("invalid --arch '{other}' (use amd64|arm64)")),
            };
            let hostname = get_opt(rest, "--hostname")
                .ok_or_else(|| "missing required --hostname <name>".to_string())?;
            let admin_user = get_opt(rest, "--admin-user")
                .ok_or_else(|| "missing required --admin-user <user>".to_string())?;
            let ssh_pubkey = get_opt(rest, "--ssh-pubkey")
                .ok_or_else(|| "missing required --ssh-pubkey <key>".to_string())?;
            let ts_ipv4 = get_opt(rest, "--tailscale-ipv4")
                .ok_or_else(|| "missing required --tailscale-ipv4 <100.x.y.z>".to_string())?;

            let mut cfg = ProvisionConfig::new_vps(hostname, admin_user, ssh_pubkey, ts_ipv4);
            cfg.target = target;
            cfg.arch = arch;
            if has_flag(rest, "--tpm2-luks") {
                cfg.disk_encryption = DiskEncryptionMode::Luks2Tpm2Clevis;
            } else if target == TargetKind::BareMetal {
                cfg.disk_encryption = DiskEncryptionMode::Luks2Passphrase;
            }

            let bundle = render_provision_bundle(&cfg).map_err(|errs| errs.join("; "))?;
            if let Some(dir) = get_opt(rest, "--output-dir") {
                let paths = write_provision_bundle(&bundle, &PathBuf::from(&dir))?;
                println!(
                    "Rendered {} OSmund Headless provisioning file(s) into {}",
                    paths.len(),
                    dir
                );
            } else {
                for f in &bundle.files {
                    println!(
                        "--- {} (mode {:o}) ---\n{}",
                        f.relative_path, f.mode, f.content
                    );
                }
                if let Some(yaml) = &bundle.autoinstall_user_data {
                    println!("--- autoinstall/user-data ---\n{yaml}");
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        "mcp-stdio" => {
            let mcp = node.mcp_server(now);
            let stdin = io::stdin();
            let mut stdout = io::stdout();
            for line in stdin.lock().lines() {
                let line = line.map_err(|e| format!("stdin read failed: {e}"))?;
                if line.trim().is_empty() {
                    continue;
                }
                let resp = mcp.handle_jsonrpc_line(&line);
                writeln!(stdout, "{resp}").map_err(|e| format!("stdout write failed: {e}"))?;
                stdout
                    .flush()
                    .map_err(|e| format!("stdout flush failed: {e}"))?;
            }
            Ok(ExitCode::SUCCESS)
        }
        other => Err(format!("unknown subcommand '{other}' (run with --help)")),
    }
}

fn has_flag(args: &[String], flag: &str) -> bool {
    args.iter().any(|a| a == flag)
}

fn get_opt(args: &[String], flag: &str) -> Option<String> {
    args.windows(2).find(|w| w[0] == flag).map(|w| w[1].clone())
}

fn print_usage() {
    println!(
        "osmund-headless {}\n\
Minimal agent-only Ubuntu 26.04 LTS OS manager (<400 MB idle RAM, CE+ v3.3.1, Bubblewrap, Tailscale)\n\n\
USAGE:\n\
  osmund-headless status [--json] [--synthetic]\n\
  osmund-headless audit [--json] [--synthetic]\n\
  osmund-headless doctor [--fix [--apply]] [--json] [--synthetic]\n\
  osmund-headless sandbox-plan --agent <id> --workspace <abs-path> [--cmd <cmd>] [--allow-net] [--json]\n\
  osmund-headless render-config --hostname <name> --admin-user <user> --ssh-pubkey <key> --tailscale-ipv4 <100.x.y.z> [--target vps|bare-metal] [--arch amd64|arm64] [--tpm2-luks] [--output-dir <dir>]\n\
  osmund-headless mcp-stdio [--synthetic]",
        env!("CARGO_PKG_VERSION")
    );
}
