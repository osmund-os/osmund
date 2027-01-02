//! `osmund-headless` CLI: inspect node health, run Cyber Essentials Plus v3.3.1 audits,
//! execute `osmund-doctor` diagnostics/playbooks/repairs, manage persistent agent leases &
//! isolated virtual sessions, run Bubblewrap sandboxes, evaluate deferred-restart & GRUB boot
//! verification, plan 0%-idle 4-tier local LLMs, render Ubuntu 26.04 LTS configs, serve local
//! MCP JSON-RPC 2.0 over stdio, and run micro-benchmarks.

use std::env;
use std::io;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use osmund_core::{audit_pqc_posture, OsAdapter, SecurityAuditor};
use osmund_headless::agent_desktop::{build_dev_desktop_plan, DevDesktopConfig, DevDesktopStore};
use osmund_headless::browser::{
    extract_web_page, BrowserContextPool, DEFAULT_BROWSER_POOL_CAPACITY,
};
use osmund_headless::btrfs::{
    evaluate_boot_health, BootRollbackDecision, FileManifestSnapshotBackend,
};
use osmund_headless::doctor::{
    propose_headless_playbooks, render_headless_doctor_json, render_headless_doctor_markdown,
};
use osmund_headless::egress::{serve_egress_proxy, validate_egress_static, EgressPolicy};
use osmund_headless::lifecycle::{
    run_reboot_gate, LeaseStore, RebootDecision, DEFAULT_LEASE_TTL_SECS,
};
use osmund_headless::llm::{
    compute_four_tier_plan, render_llm_rtd3_units, serve_loopback_router, wait_loopback_ready,
    LlmServiceConfig, DEFAULT_LLM_BACKEND_PORT,
};
use osmund_headless::mcp::json_escape;
use osmund_headless::provision::{
    render_provision_bundle, write_provision_bundle, CpuArch, DiskEncryptionMode, ProvisionConfig,
    TargetKind,
};
use osmund_headless::sandbox::{
    build_bwrap_plan, build_isolated_browser_plan, build_virtual_wayland_plan, execute_bwrap_plan,
    SandboxConfig, SandboxNetworkMode, SessionStore,
};
use osmund_headless::semantic::{serve_headless_semantic_stdio, serve_mcp_unix_socket};
use osmund_headless::{current_unix_secs, HeadlessNode};
use osmund_mcp::{McpToolProvider, SafetyPolicy};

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

fn default_state_dir(rest: &[String]) -> PathBuf {
    get_opt(rest, "--state-dir")
        .or_else(|| env::var("OSMUND_HEADLESS_STATE_DIR").ok())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/var/lib/osmund-headless"))
}

fn run_cli(args: &[String]) -> Result<ExitCode, String> {
    let cmd = args[0].as_str();
    let rest = &args[1..];
    // These two pass the user's own words on, so nothing else may read them first
    #[cfg(target_os = "linux")]
    match cmd {
        "dev" => return osmund_headless::dev::run(rest),
        "dev-inside" => return osmund_headless::dev::run_inside(rest),
        _ => {}
    }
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
                println!("  Disk usage:   {}%", st.disk_usage_percent);
                println!("  Telemetry:    disabled={}", snap.telemetry_disabled);
                println!("  Tailscale:    connected={}", st.tailscale_connected);
                println!("  Bubblewrap:   available={}", st.bwrap_available);
                println!(
                    "  CPU governor: {}",
                    st.cpu_governor.as_deref().unwrap_or("unknown")
                );
                println!("  Leases:       {}", st.active_leases.len());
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
                    "Security Audit ({}) — passed={} (complete_ce_plus_pass={})",
                    report.standard,
                    report.passed(),
                    report.is_complete_ce_plus_pass()
                );
                for f in &report.findings {
                    println!(
                        "  [{:?}] {} ({:?}): {}",
                        f.status,
                        f.control.id(),
                        f.control,
                        f.evidence
                    );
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
            let as_markdown = has_flag(rest, "--markdown");
            let show_playbooks = has_flag(rest, "--playbooks");

            if show_playbooks {
                let plans = propose_headless_playbooks(node.state(), now as i64);
                if as_json {
                    let mcp = node.mcp_server(now);
                    println!("{}", mcp.call_tool("headless_doctor_playbooks", "{}")?);
                } else if plans.is_empty() {
                    println!("No repair playbooks proposed.");
                } else {
                    for p in &plans {
                        println!(
                            "[{}] {} (risk={}, hash={})\n  {}",
                            p.id,
                            p.title,
                            p.risk.as_str(),
                            p.approval_hash(),
                            p.describe_commands()
                        );
                    }
                }
                return Ok(ExitCode::SUCCESS);
            }

            let runner = node.static_doctor(now, !apply);
            let findings = runner.diagnose();
            let outcomes = if do_fix {
                runner.repair_all(&findings)
            } else {
                Vec::new()
            };

            if as_markdown {
                println!("{}", render_headless_doctor_markdown(&findings, None));
            } else if as_json {
                println!("{}", render_headless_doctor_json(&findings, &outcomes));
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
                    json_escape(&cfg.agent_id),
                    json_escape(&cfg.workspace_dir),
                    json_escape(&cmd_str),
                    cfg.network != SandboxNetworkMode::Isolated
                );
                println!("{}", mcp.call_tool("headless_sandbox_plan", &args_json)?);
            } else {
                println!("{} {}", plan.program, plan.args.join(" "));
            }
            Ok(ExitCode::SUCCESS)
        }
        "sandbox-run" => {
            let agent_id = get_opt(rest, "--agent")
                .ok_or_else(|| "missing required --agent <id>".to_string())?;
            let workspace = get_opt(rest, "--workspace")
                .ok_or_else(|| "missing required --workspace <abs-path>".to_string())?;
            let cmd_str = get_opt(rest, "--cmd")
                .ok_or_else(|| "missing required --cmd <command>".to_string())?;
            let dry_run = has_flag(rest, "--dry-run");
            let state_dir = default_state_dir(rest);

            let command: Vec<String> = cmd_str.split_whitespace().map(str::to_string).collect();
            let mut cfg = SandboxConfig::minimal(&agent_id, workspace, command);
            if has_flag(rest, "--allow-net") {
                cfg.network = SandboxNetworkMode::AllowOutbound;
            }
            let plan = build_bwrap_plan(&cfg)?;

            let lease_store = LeaseStore::new(&state_dir);
            let _ = lease_store.acquire(
                &agent_id,
                std::process::id(),
                now,
                DEFAULT_LEASE_TTL_SECS,
                &format!("sandbox-run: {cmd_str}"),
            );
            let res = execute_bwrap_plan(&plan, dry_run);
            let _ = lease_store.release(&agent_id);
            let exec = res?;

            if as_json {
                println!(
                    "{{\"executed\":{},\"exit_code\":{},\"stdout\":\"{}\",\"stderr\":\"{}\"}}",
                    exec.executed,
                    exec.exit_code,
                    json_escape(&exec.stdout),
                    json_escape(&exec.stderr)
                );
            } else {
                if !exec.stdout.is_empty() {
                    println!("{}", exec.stdout);
                }
                if !exec.stderr.is_empty() {
                    eprintln!("{}", exec.stderr);
                }
            }
            if exec.exit_code == 0 {
                Ok(ExitCode::SUCCESS)
            } else {
                Ok(ExitCode::from(exec.exit_code.clamp(1, 255) as u8))
            }
        }
        "session" => {
            let sub = rest.first().map(String::as_str).ok_or_else(|| {
                "usage: osmund-headless session <allocate|release|list|browser-plan>".to_string()
            })?;
            let sub_rest = &rest[1..];
            let store = SessionStore::new(default_state_dir(sub_rest));

            match sub {
                "allocate" => {
                    let agent_id = get_opt(sub_rest, "--agent")
                        .ok_or_else(|| "missing --agent <id>".to_string())?;
                    let s = store.allocate(&agent_id)?;
                    if as_json {
                        println!(
                            "{{\"agent_id\":\"{}\",\"wayland_display\":\"{}\",\"cdp_port\":{},\"cdp_url\":\"{}\",\"workspace_dir\":\"{}\"}}",
                            json_escape(&s.agent_id),
                            json_escape(&s.wayland_display),
                            s.cdp_port,
                            json_escape(&s.cdp_http_url()),
                            json_escape(&s.workspace_dir)
                        );
                    } else {
                        println!(
                            "Allocated session '{}': display={} cdp={} workspace={}",
                            s.agent_id,
                            s.wayland_display,
                            s.cdp_http_url(),
                            s.workspace_dir
                        );
                    }
                }
                "release" => {
                    let agent_id = get_opt(sub_rest, "--agent")
                        .ok_or_else(|| "missing --agent <id>".to_string())?;
                    let released = store.release(&agent_id)?.is_some();
                    if as_json {
                        println!(
                            "{{\"agent_id\":\"{}\",\"released\":{}}}",
                            json_escape(&agent_id),
                            released
                        );
                    } else {
                        println!("Session '{agent_id}' released={released}");
                    }
                }
                "list" => {
                    let list = store.list()?;
                    if as_json {
                        let items: Vec<String> = list
                            .iter()
                            .map(|s| {
                                format!(
                                    "{{\"agent_id\":\"{}\",\"wayland_display\":\"{}\",\"cdp_port\":{}}}",
                                    json_escape(&s.agent_id),
                                    json_escape(&s.wayland_display),
                                    s.cdp_port
                                )
                            })
                            .collect();
                        println!("{{\"sessions\":[{}]}}", items.join(","));
                    } else {
                        println!("Active virtual sessions: {}", list.len());
                        for s in list {
                            println!(
                                "  {} -> {} ({})",
                                s.agent_id,
                                s.wayland_display,
                                s.cdp_http_url()
                            );
                        }
                    }
                }
                "browser-plan" => {
                    let agent_id = get_opt(sub_rest, "--agent")
                        .ok_or_else(|| "missing --agent <id>".to_string())?;
                    let binary = get_opt(sub_rest, "--binary").unwrap_or_else(|| "chromium".into());
                    let s = store.allocate(&agent_id)?;
                    let wl = build_virtual_wayland_plan(&s, 1920, 1080);
                    let browser = build_isolated_browser_plan(&s, &binary)?;
                    if as_json {
                        let args_j: Vec<String> = browser
                            .args
                            .iter()
                            .map(|a| format!("\"{}\"", json_escape(a)))
                            .collect();
                        println!(
                            "{{\"wayland_display\":\"{}\",\"cdp_endpoint\":\"{}\",\"binary\":\"{}\",\"args\":[{}]}}",
                            json_escape(&wl.wayland_display),
                            json_escape(&browser.cdp_endpoint),
                            json_escape(&browser.binary),
                            args_j.join(",")
                        );
                    } else {
                        println!(
                            "WAYLAND_DISPLAY={} {} {}",
                            wl.wayland_display,
                            browser.binary,
                            browser.args.join(" ")
                        );
                    }
                }
                other => return Err(format!("unknown session subcommand '{other}'")),
            }
            Ok(ExitCode::SUCCESS)
        }
        "lease" => {
            let sub = rest.first().map(String::as_str).ok_or_else(|| {
                "usage: osmund-headless lease <acquire|release|list|reap>".to_string()
            })?;
            let sub_rest = &rest[1..];
            let store = LeaseStore::new(default_state_dir(sub_rest));

            match sub {
                "acquire" => {
                    let agent_id = get_opt(sub_rest, "--agent")
                        .ok_or_else(|| "missing --agent <id>".to_string())?;
                    let summary =
                        get_opt(sub_rest, "--summary").unwrap_or_else(|| "agent-run".into());
                    let ttl = get_opt(sub_rest, "--ttl-secs")
                        .and_then(|v| v.parse::<u64>().ok())
                        .unwrap_or(DEFAULT_LEASE_TTL_SECS);
                    let rec = store.acquire(&agent_id, std::process::id(), now, ttl, &summary)?;
                    if as_json {
                        println!(
                            "{{\"agent_id\":\"{}\",\"started_unix\":{},\"ttl_secs\":{},\"task_summary\":\"{}\"}}",
                            json_escape(&rec.lease.agent_id),
                            rec.lease.started_unix,
                            rec.ttl_secs,
                            json_escape(&rec.lease.task_summary)
                        );
                    } else {
                        println!(
                            "Acquired lease '{}' (ttl={}s)",
                            rec.lease.agent_id, rec.ttl_secs
                        );
                    }
                }
                "release" => {
                    let agent_id = get_opt(sub_rest, "--agent")
                        .ok_or_else(|| "missing --agent <id>".to_string())?;
                    let released = store.release(&agent_id)?;
                    if as_json {
                        println!(
                            "{{\"agent_id\":\"{}\",\"released\":{}}}",
                            json_escape(&agent_id),
                            released
                        );
                    } else {
                        println!("Released lease '{agent_id}': {released}");
                    }
                }
                "list" => {
                    let leases = store.list_active(now)?;
                    if as_json {
                        let items: Vec<String> = leases
                            .iter()
                            .map(|l| {
                                format!(
                                    "{{\"agent_id\":\"{}\",\"started_unix\":{},\"task_summary\":\"{}\"}}",
                                    json_escape(&l.agent_id),
                                    l.started_unix,
                                    json_escape(&l.task_summary)
                                )
                            })
                            .collect();
                        println!("{{\"leases\":[{}]}}", items.join(","));
                    } else {
                        println!("Active agent leases: {}", leases.len());
                        for l in leases {
                            println!(
                                "  {} (since {}): {}",
                                l.agent_id, l.started_unix, l.task_summary
                            );
                        }
                    }
                }
                "reap" => {
                    let reaped = store.reap_expired(now)?;
                    if as_json {
                        let items: Vec<String> = reaped
                            .iter()
                            .map(|id| format!("\"{}\"", json_escape(id)))
                            .collect();
                        println!("{{\"reaped\":[{}]}}", items.join(","));
                    } else {
                        println!("Reaped {} expired lease(s)", reaped.len());
                    }
                }
                other => return Err(format!("unknown lease subcommand '{other}'")),
            }
            Ok(ExitCode::SUCCESS)
        }
        "reboot-gate" => {
            let state_dir = default_state_dir(rest);
            let execute = has_flag(rest, "--execute");
            let sla_hours = get_opt(rest, "--sla-hours")
                .or_else(|| env::var("OSMUND_REBOOT_SLA_HOURS").ok())
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(24);
            let mut rb_state = node.state().reboot_state.clone();
            rb_state.sla_window_secs = sla_hours.saturating_mul(3_600);
            if has_flag(rest, "--synthetic-pending") {
                rb_state.reboot_required = true;
                rb_state.pending_since_unix = Some(now.saturating_sub(60));
                rb_state.reason = Some("synthetic security kernel update".into());
            }

            let lease_store = LeaseStore::new(&state_dir);
            let snap_backend = FileManifestSnapshotBackend::new(&state_dir);
            let report = run_reboot_gate(&rb_state, &lease_store, &snap_backend, now, execute)?;

            let decision_str = match &report.decision {
                RebootDecision::NoRebootNeeded => "none",
                RebootDecision::DeferredForActiveAgents { .. } => "deferred",
                RebootDecision::ReadyForCleanReboot { .. } => "ready",
                RebootDecision::SlaExpiredDrainRequired { .. } => "sla_expired",
            };
            if as_json {
                let snap_id = report
                    .pre_reboot_snapshot
                    .as_ref()
                    .map(|s| format!("\"{}\"", json_escape(&s.id)))
                    .unwrap_or_else(|| "null".into());
                println!(
                    "{{\"decision\":\"{}\",\"active_leases\":{},\"reaped_leases\":{},\"pre_reboot_snapshot\":{},\"reboot_dispatched\":{}}}",
                    decision_str,
                    report.active_leases.len(),
                    report.reaped_expired_leases.len(),
                    snap_id,
                    report.reboot_dispatched
                );
            } else {
                println!(
                    "Reboot Gate: decision={} active_leases={} reaped={} dispatched={}",
                    decision_str,
                    report.active_leases.len(),
                    report.reaped_expired_leases.len(),
                    report.reboot_dispatched
                );
                if let Some(snap) = &report.pre_reboot_snapshot {
                    println!("  Pre-reboot snapshot created: {}", snap.id);
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        "boot-verify" => {
            let st = node.state();
            let healthy = st.failed_systemd_units.is_empty();
            let decision = evaluate_boot_health(&st.boot_health, healthy);
            if as_json {
                let mcp = node.mcp_server(now);
                println!("{}", mcp.call_tool("headless_boot_verify", "{}")?);
            } else {
                println!("Boot Health Decision: {decision:?}");
            }
            if matches!(
                decision,
                BootRollbackDecision::Healthy | BootRollbackDecision::MarkBootVerified { .. }
            ) {
                Ok(ExitCode::SUCCESS)
            } else {
                Ok(ExitCode::from(3))
            }
        }
        "llm" => {
            let sub = rest
                .first()
                .map(String::as_str)
                .ok_or_else(|| "usage: osmund-headless llm <plan|render-units>".to_string())?;
            let sub_rest = &rest[1..];
            match sub {
                "plan" => {
                    let model = get_opt(sub_rest, "--model")
                        .unwrap_or_else(|| "osmund-local-coder-7b-q4".into());
                    let size_mb = get_opt(sub_rest, "--size-mb")
                        .and_then(|v| v.parse::<u64>().ok())
                        .unwrap_or(4_500);
                    let mut hw = node.state().hardware_profile.clone();
                    if let Some(v) = get_opt(sub_rest, "--vram-mb").and_then(|s| s.parse().ok()) {
                        hw.vram_mb = v;
                    }
                    if let Some(r) = get_opt(sub_rest, "--ram-mb").and_then(|s| s.parse().ok()) {
                        hw.total_ram_mb = r;
                    }
                    let plan = compute_four_tier_plan(&hw, model, size_mb)?;
                    if as_json {
                        println!(
                            "{{\"model\":\"{}\",\"fits\":{},\"primary_tier\":\"{}\",\"tier0_vram_mb\":{},\"tier1_ram_mb\":{},\"tier2_nvme_mb\":{},\"tier3_rpc_mb\":{},\"idle_vram_mb\":{}}}",
                            json_escape(&plan.model_name),
                            plan.fits(),
                            plan.primary_tier.as_str(),
                            plan.tier0_vram_mb,
                            plan.tier1_ram_mb,
                            plan.tier2_nvme_mb,
                            plan.tier3_rpc_mb,
                            plan.idle_vram_mb
                        );
                    } else {
                        println!(
                            "4-Tier LLM Plan '{}' ({} MB): fits={} primary={} [VRAM={}MB RAM={}MB NVMe={}MB RPC={}MB] idle=0MB",
                            plan.model_name,
                            plan.model_size_mb,
                            plan.fits(),
                            plan.primary_tier.as_str(),
                            plan.tier0_vram_mb,
                            plan.tier1_ram_mb,
                            plan.tier2_nvme_mb,
                            plan.tier3_rpc_mb
                        );
                    }
                }
                "render-units" => {
                    let cfg = LlmServiceConfig {
                        rpc_worker_tailscale_ip: get_opt(sub_rest, "--tailscale-ipv4"),
                        ..LlmServiceConfig::default()
                    };
                    let units = render_llm_rtd3_units(&cfg)?;
                    if let Some(out) = get_opt(sub_rest, "--output-dir") {
                        let out_path = PathBuf::from(&out);
                        for u in &units {
                            let dest = out_path.join(&u.relative_path);
                            if let Some(p) = dest.parent() {
                                std::fs::create_dir_all(p)
                                    .map_err(|e| format!("create dir failed: {e}"))?;
                            }
                            std::fs::write(&dest, &u.content)
                                .map_err(|e| format!("write failed: {e}"))?;
                        }
                        println!(
                            "Rendered {} RTD3 0%-idle LLM unit(s) into {}",
                            units.len(),
                            out
                        );
                    } else {
                        for u in &units {
                            println!("--- {} ---\n{}", u.relative_path, u.content);
                        }
                    }
                }
                "serve-router" => {
                    let port = get_opt(sub_rest, "--port")
                        .and_then(|v| v.parse::<u16>().ok())
                        .unwrap_or(DEFAULT_LLM_BACKEND_PORT);
                    let max_requests =
                        get_opt(sub_rest, "--max-requests").and_then(|v| v.parse::<u32>().ok());
                    let hw = node.state().hardware_profile.clone();
                    serve_loopback_router(port, &hw, max_requests)?;
                }
                "wait-ready" => {
                    let port = get_opt(sub_rest, "--port")
                        .and_then(|v| v.parse::<u16>().ok())
                        .unwrap_or(DEFAULT_LLM_BACKEND_PORT);
                    let timeout_ms = get_opt(sub_rest, "--timeout-ms")
                        .and_then(|v| v.parse::<u64>().ok())
                        .unwrap_or(5_000);
                    let ms = wait_loopback_ready(port, timeout_ms)?;
                    if as_json {
                        println!("{{\"ready\":true,\"port\":{port},\"waited_ms\":{ms}}}");
                    }
                }
                other => return Err(format!("unknown llm subcommand '{other}'")),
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
            cfg.enable_local_llm_router = has_flag(rest, "--enable-llm");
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
        "mcp" | "mcp-stdio" => {
            if has_flag(rest, "--ui-only") {
                let agent = get_opt(rest, "--agent").unwrap_or_else(|| "default".into());
                let stdin = io::stdin();
                let stdout = io::stdout();
                serve_headless_semantic_stdio(
                    &agent,
                    SafetyPolicy::default(),
                    stdin.lock(),
                    stdout.lock(),
                )?;
            } else {
                let server = node.mcp_server(now).into_jsonrpc_server();
                if let Some(sock_path) = get_opt(rest, "--unix-socket") {
                    let max_conns =
                        get_opt(rest, "--max-connections").and_then(|v| v.parse::<usize>().ok());
                    serve_mcp_unix_socket(&server, &PathBuf::from(sock_path), max_conns)?;
                } else {
                    let stdin = io::stdin();
                    let stdout = io::stdout();
                    server.serve_stdio(stdin.lock(), stdout.lock())?;
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        "web" => {
            let sub = rest.first().map(String::as_str).ok_or_else(|| {
                "usage: osmund-headless web extract --html-file <path> [--url <url>] [--json]"
                    .to_string()
            })?;
            let sub_rest = &rest[1..];
            match sub {
                "extract" => {
                    let html_file = get_opt(sub_rest, "--html-file")
                        .ok_or_else(|| "missing required --html-file <path>".to_string())?;
                    let url = get_opt(sub_rest, "--url").unwrap_or_else(|| "about:blank".into());
                    let html = std::fs::read_to_string(&html_file)
                        .map_err(|e| format!("failed to read '{html_file}': {e}"))?;
                    let page = extract_web_page(&url, &html);
                    if as_json {
                        println!("{}", page.to_json());
                    } else {
                        println!("# {}\n\n{}", page.title, page.markdown);
                    }
                }
                other => return Err(format!("unknown web subcommand '{other}'")),
            }
            Ok(ExitCode::SUCCESS)
        }
        "egress" => {
            let sub = rest
                .first()
                .map(String::as_str)
                .ok_or_else(|| "usage: osmund-headless egress <check|serve> ...".to_string())?;
            let sub_rest = &rest[1..];
            let mut policy = EgressPolicy::default();
            for w in sub_rest.windows(2) {
                if w[0] == "--allow-domain" {
                    policy.allowed_domains.push(w[1].clone());
                }
            }
            match sub {
                "check" => {
                    let url = get_opt(sub_rest, "--url")
                        .ok_or_else(|| "missing required --url <url>".to_string())?;
                    let dec = validate_egress_static(&url, &policy);
                    if as_json {
                        println!("{}", dec.to_json());
                    } else {
                        println!(
                            "Egress {}: {}:{} ({})",
                            if dec.allowed { "ALLOWED" } else { "BLOCKED" },
                            dec.host,
                            dec.port,
                            dec.reason
                        );
                    }
                    if dec.allowed {
                        return Ok(ExitCode::SUCCESS);
                    }
                    return Ok(ExitCode::from(2));
                }
                "serve" => {
                    let port = get_opt(sub_rest, "--port")
                        .and_then(|v| v.parse::<u16>().ok())
                        .unwrap_or(18080);
                    let max_requests =
                        get_opt(sub_rest, "--max-requests").and_then(|v| v.parse::<u32>().ok());
                    serve_egress_proxy(port, &policy, max_requests)?;
                }
                other => return Err(format!("unknown egress subcommand '{other}'")),
            }
            Ok(ExitCode::SUCCESS)
        }
        "browser-pool" => {
            let sub = rest.first().map(String::as_str).unwrap_or("status");
            let sub_rest = if rest.is_empty() { rest } else { &rest[1..] };
            let cdp = get_opt(sub_rest, "--cdp-endpoint")
                .unwrap_or_else(|| "http://127.0.0.1:19222".into());
            let mut pool = BrowserContextPool::new(cdp, DEFAULT_BROWSER_POOL_CAPACITY)?;
            match sub {
                "acquire" => {
                    let agent = get_opt(sub_rest, "--agent").unwrap_or_else(|| "agent-01".into());
                    let ctx = pool.acquire(&agent, now)?;
                    if as_json {
                        println!("{}", pool.to_status_json());
                    } else {
                        println!(
                            "Acquired incognito BrowserContext {} for {} (est {} MiB)",
                            ctx.context_id, ctx.agent_id, ctx.est_ram_mb
                        );
                    }
                }
                _ => {
                    println!("{}", pool.to_status_json());
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        "pqc-status" => {
            let posture = audit_pqc_posture(&node)?;
            if as_json {
                println!("{}", posture.to_json());
            } else {
                println!(
                    "OSmund Headless PQC Posture (ready={}):",
                    posture.is_pqc_ready()
                );
                println!(
                    "  SSH KEX:      {} (active={})",
                    posture.kem_algorithm.ssh_kex_name(),
                    posture.ssh_ml_kem_active
                );
                println!(
                    "  TLS Group:    {} (active={})",
                    posture.kem_algorithm.tls_group_name(),
                    posture.tls_ml_kem_active
                );
                println!(
                    "  Artifact Sig: {} (verified={})",
                    posture.sig_algorithm.as_str(),
                    posture.update_ml_dsa_verified
                );
                println!("  Console KEX:  enforced={}", posture.console_kex_enforced);
            }
            if posture.is_pqc_ready() {
                Ok(ExitCode::SUCCESS)
            } else {
                Ok(ExitCode::from(2))
            }
        }
        "pqc-verify" => {
            let manifest_path = rest.iter().find(|a| !a.starts_with('-')).ok_or_else(|| {
                "usage: osmund-headless pqc-verify <manifest-file> [--json]".to_string()
            })?;
            let content = std::fs::read_to_string(manifest_path)
                .map_err(|e| format!("failed to read '{manifest_path}': {e}"))?;
            match osmund_core::validate_pqc_update_manifest(&content) {
                Ok(alg) => {
                    if as_json {
                        println!(
                            "{{\"valid\":true,\"algorithm\":\"{}\",\"fips_standard\":\"{}\"}}",
                            alg.as_str(),
                            alg.fips_standard()
                        );
                    } else {
                        println!(
                            "VALID PQC manifest: algorithm={} ({})",
                            alg.as_str(),
                            alg.fips_standard()
                        );
                    }
                    Ok(ExitCode::SUCCESS)
                }
                Err(reason) => {
                    if as_json {
                        println!("{{\"valid\":false,\"error\":\"{}\"}}", json_escape(&reason));
                    } else {
                        eprintln!("INVALID PQC manifest: {reason}");
                    }
                    Ok(ExitCode::from(2))
                }
            }
        }
        "agent-desktop" => {
            let sub = rest.first().map(String::as_str).unwrap_or("plan");
            let sub_rest = if rest.is_empty() { rest } else { &rest[1..] };
            let state_dir = default_state_dir(sub_rest);
            let store = DevDesktopStore::new(&state_dir);
            match sub {
                "list" => {
                    let list = store.list()?;
                    println!("Active isolated agent desktops: {}", list.len());
                    for r in &list {
                        println!(
                            "  {}  workspace={}  wayland={}  mcp={}",
                            r.agent_id, r.workspace_dir, r.wayland_display, r.mcp_unix_socket
                        );
                    }
                }
                "stop" => {
                    let agent = get_opt(sub_rest, "--agent")
                        .ok_or_else(|| "missing required --agent <id>".to_string())?;
                    let removed = store.remove(&agent)?;
                    println!(
                        "{{\"agent_id\":\"{}\",\"removed\":{removed}}}",
                        json_escape(&agent)
                    );
                }
                _ => {
                    let agent =
                        get_opt(sub_rest, "--agent").unwrap_or_else(|| "agent-dev-01".into());
                    let workspace = get_opt(sub_rest, "--workspace")
                        .unwrap_or_else(|| format!("/var/lib/osmund-agents/{agent}/workspace"));
                    let cmd_str = get_opt(sub_rest, "--cmd").unwrap_or_else(|| "bash -l".into());
                    let cmd: Vec<String> = cmd_str.split_whitespace().map(str::to_string).collect();
                    let mut cfg = DevDesktopConfig::minimal(agent, workspace, cmd);
                    cfg.base_template_dir = get_opt(sub_rest, "--base-dir");
                    for w in sub_rest.windows(2) {
                        if w[0] == "--allow-domain" {
                            cfg.allow_domains.push(w[1].clone());
                        }
                    }
                    let plan = build_dev_desktop_plan(&cfg)?;
                    if sub == "register" {
                        let _ = store.register(&plan, now)?;
                    }
                    if as_json {
                        println!("{}", plan.to_json());
                    } else {
                        println!(
                            "Daemon-free Bubblewrap Agent Desktop '{}' (zero Docker, PQC ML-KEM):",
                            plan.agent_id
                        );
                        println!("  Workspace:  {}", plan.workspace_dir);
                        println!("  Wayland:    {}", plan.wayland.wayland_display);
                        println!("  MCP Socket: {}", plan.mcp_unix_socket);
                        println!(
                            "  Command:    {} {}",
                            plan.scoped_sandbox.program,
                            plan.scoped_sandbox.args.join(" ")
                        );
                    }
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        "bench" => {
            let iters = get_opt(rest, "--iterations")
                .and_then(|v| v.parse::<u32>().ok())
                .unwrap_or(5_000)
                .max(1);
            run_benchmarks(iters, as_json)?;
            Ok(ExitCode::SUCCESS)
        }
        other => Err(format!("unknown subcommand '{other}' (run with --help)")),
    }
}

fn run_benchmarks(iters: u32, as_json: bool) -> Result<(), String> {
    let sim = HeadlessNode::new("agent-bench-01", 260);
    let mcp_rpc = sim.mcp_server(10_000).into_jsonrpc_server();
    let static_doc = sim.static_doctor(10_000, true);
    let dyn_doc = sim.doctor_engine(10_000, true);
    let sandbox_cfg = SandboxConfig::minimal(
        "bench-worker",
        "/var/lib/osmund-agents/bench-worker/workspace",
        vec!["cargo".into(), "test".into()],
    );
    let provision_cfg = ProvisionConfig::new_vps(
        "agent-bench-01",
        "osmund",
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIBenchmarkKey osmund",
        "100.64.0.10",
    );
    let rpc_req = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"headless_security_audit","arguments":{}}}"#;
    let semantic_obs_req = r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"ui_observe","arguments":{}}}"#;
    let semantic_find_req = r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"ui_find","arguments":{"role":"text_field","name_contains":"address"}}}"#;

    let mut sink: usize = 0;

    let t0 = Instant::now();
    for _ in 0..iters {
        sink ^= sim.audit_ce_plus()?.findings.len();
    }
    let audit_ns = t0.elapsed().as_nanos() / u128::from(iters);

    let t1 = Instant::now();
    for _ in 0..iters {
        sink ^= static_doc.diagnose().len();
    }
    let static_doc_ns = t1.elapsed().as_nanos() / u128::from(iters);

    let t2 = Instant::now();
    for _ in 0..iters {
        sink ^= dyn_doc.diagnose().len();
    }
    let dyn_doc_ns = t2.elapsed().as_nanos() / u128::from(iters);

    let t3 = Instant::now();
    for _ in 0..iters {
        sink ^= build_bwrap_plan(&sandbox_cfg)?.args.len();
    }
    let bwrap_ns = t3.elapsed().as_nanos() / u128::from(iters);

    let t4 = Instant::now();
    for _ in 0..iters {
        sink ^= mcp_rpc.handle_message(rpc_req).map_or(0, |s| s.len());
    }
    let mcp_ns = t4.elapsed().as_nanos() / u128::from(iters);

    let t5 = Instant::now();
    for _ in 0..iters {
        sink ^= render_provision_bundle(&provision_cfg)
            .map_err(|e| e.join("; "))?
            .files
            .len();
    }
    let prov_ns = t5.elapsed().as_nanos() / u128::from(iters);

    let t6 = Instant::now();
    for _ in 0..iters {
        sink ^= mcp_rpc
            .handle_message(semantic_obs_req)
            .map_or(0, |s| s.len());
    }
    let sem_obs_ns = t6.elapsed().as_nanos() / u128::from(iters);

    let t7 = Instant::now();
    for _ in 0..iters {
        sink ^= mcp_rpc
            .handle_message(semantic_find_req)
            .map_or(0, |s| s.len());
    }
    let sem_find_ns = t7.elapsed().as_nanos() / u128::from(iters);

    let sample_html = "<html><head><title>OSmund Agent Docs</title><meta property=\"og:title\" content=\"OSmund\"><script>noise()</script></head><body><h1>Agentic Scraping</h1><p>Zero-vision <a href=\"https://osmund.uk\">OSmund</a> extraction.</p><ul><li>138 MiB RAM</li><li>0 vision tokens</li></ul></body></html>";
    let t8 = Instant::now();
    for _ in 0..iters {
        sink ^= extract_web_page("https://osmund.uk/headless", sample_html)
            .markdown
            .len();
    }
    let html_md_ns = t8.elapsed().as_nanos() / u128::from(iters);

    let egress_policy = EgressPolicy {
        allowed_domains: vec!["docs.rs".into(), "*.github.com".into()],
        ..EgressPolicy::default()
    };
    let t9 = Instant::now();
    for _ in 0..iters {
        sink ^= usize::from(
            validate_egress_static(
                "https://api.github.com/repos/osmund-os/osmund",
                &egress_policy,
            )
            .allowed,
        );
    }
    let egress_ns = t9.elapsed().as_nanos() / u128::from(iters);

    if as_json {
        println!(
            "{{\"iterations\":{iters},\"audit_ce_plus_ns\":{audit_ns},\"static_doctor_ns\":{static_doc_ns},\"dyn_doctor_ns\":{dyn_doc_ns},\"bwrap_plan_ns\":{bwrap_ns},\"mcp_jsonrpc_audit_ns\":{mcp_ns},\"render_provision_ns\":{prov_ns},\"semantic_observe_ns\":{sem_obs_ns},\"semantic_find_ns\":{sem_find_ns},\"html_to_markdown_ns\":{html_md_ns},\"egress_ssrf_check_ns\":{egress_ns},\"sink\":{sink}}}"
        );
    } else {
        println!("OSmund Headless Micro-Benchmarks ({iters} iterations, sink={sink}):");
        println!("  audit_ce_plus:         {:>8} ns/op", audit_ns);
        println!("  static_doctor:         {:>8} ns/op", static_doc_ns);
        println!("  dyn_doctor_engine:     {:>8} ns/op", dyn_doc_ns);
        println!("  build_bwrap_plan:      {:>8} ns/op", bwrap_ns);
        println!("  mcp_jsonrpc_audit:     {:>8} ns/op", mcp_ns);
        println!("  render_provision:      {:>8} ns/op", prov_ns);
        println!(
            "  semantic_observe:      {:>8} ns/op (0 vision tokens)",
            sem_obs_ns
        );
        println!(
            "  semantic_find:         {:>8} ns/op (0 vision tokens)",
            sem_find_ns
        );
        println!(
            "  html_to_markdown:      {:>8} ns/op (0 vision tokens)",
            html_md_ns
        );
        println!("  egress_ssrf_check:     {:>8} ns/op", egress_ns);
    }
    Ok(())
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
Minimal agent-only Ubuntu 26.04 LTS OS manager (<400 MB idle RAM, default-deny firewall, Bubblewrap, Tailscale, Btrfs rollback, 0%-idle LLM)\n\n\
USAGE:\n\
  osmund-headless status [--json] [--synthetic]\n\
  osmund-headless audit [--json] [--synthetic]\n\
  osmund-headless doctor [--fix [--apply]] [--playbooks] [--json | --markdown] [--synthetic]\n\
  osmund-headless sandbox-plan --agent <id> --workspace <abs-path> [--cmd <cmd>] [--allow-net] [--json]\n\
  osmund-headless dev <folder> [--allow <site>]... [--only <site>]... [--offline] [-- <command>...]\n\
  osmund-headless sandbox-run --agent <id> --workspace <abs-path> --cmd <cmd> [--allow-net] [--dry-run] [--state-dir <dir>] [--json]\n\
  osmund-headless session <allocate|release|list|browser-plan> [--agent <id>] [--binary <bin>] [--state-dir <dir>] [--json]\n\
  osmund-headless lease <acquire|release|list|reap> [--agent <id>] [--summary <text>] [--ttl-secs <n>] [--state-dir <dir>] [--json]\n\
  osmund-headless reboot-gate [--execute] [--sla-hours <h>] [--state-dir <dir>] [--synthetic-pending] [--json]\n\
  osmund-headless boot-verify [--synthetic] [--json]\n\
  osmund-headless llm <plan|render-units|serve-router> [--model <name>] [--size-mb <n>] [--vram-mb <n>] [--ram-mb <n>] [--port <p>] [--tailscale-ipv4 <ip>] [--output-dir <dir>] [--json]\n\
  osmund-headless render-config --hostname <name> --admin-user <user> --ssh-pubkey <key> --tailscale-ipv4 <100.x.y.z> [--target vps|bare-metal] [--arch amd64|arm64] [--tpm2-luks] [--enable-llm] [--output-dir <dir>]\n\
  osmund-headless web extract --html-file <path> [--url <url>] [--json]\n\
  osmund-headless egress <check|serve> [--url <url>] [--port <p>] [--allow-domain <d>] [--json]\n\
  osmund-headless browser-pool <status|acquire> [--agent <id>] [--cdp-endpoint <url>] [--json]\n\
  osmund-headless pqc-status [--json] [--synthetic]\n\
  osmund-headless agent-desktop <plan|register|list|stop> [--agent <id>] [--workspace <abs-path>] [--base-dir <abs-path>] [--allow-domain <d>] [--json]\n\
  osmund-headless mcp [--unix-socket <path>] [--ui-only --agent <id>] [--max-connections <n>] [--synthetic]\n\
  osmund-headless mcp-stdio [--synthetic]\n\
  osmund-headless bench [--iterations <n>] [--json]",
        env!("CARGO_PKG_VERSION")
    );
}
