//! `osmund-linux` CLI: native zero-unsafe Ubuntu 26.04 LTS status, CE+ v3.3.1 audit,
//! zero-`dyn` doctor/auto-repair, canonical theme switching, Btrfs/Snapper snapshots,
//! package migration status, and local/computer MCP JSON-RPC 2.0 stdio server.

use std::env;
use std::fs;
use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use osmund_core::{
    apply_builtin_layout, apply_builtin_theme, audit_pqc_posture, builtin_osmund_themes,
    enforce_app_policy, enforce_system_privacy_policy, health_snapshot_redacted, AppPermission,
    AppPermissionEnforcer, IdleRadioPolicy, LocationPrivacyMode, OsAdapter, ProfileKind,
    SecurityAuditor, ShellLayoutAdapter, SystemPrivacyEnforcer, ThemeTarget,
};
use osmund_linux::mcp::json_escape;
use osmund_linux::{
    LinuxAdapter, LinuxComputerMcpServer, LinuxDoctor, LinuxLocalMcpServer, LinuxPaths,
    LinuxSemanticMcpServer, LinuxSemanticUiBackend, SemanticSockets, WaypilotDriver,
    LEGACY_OBUNTU_APT_URI, OSMUND_APT_URI, PACKAGE_MIGRATION_MAP,
};
use osmund_mcp::{serve_semantic_mcp_stdio, McpToolProvider, SafetyPolicy};

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() || matches!(args[0].as_str(), "-h" | "--help" | "help") {
        print_usage();
        return ExitCode::SUCCESS;
    }
    if matches!(args[0].as_str(), "-V" | "--version" | "version") {
        println!("osmund-linux {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }

    match run_cli(&args) {
        Ok(code) => code,
        Err(err) => {
            eprintln!("osmund-linux error: {err}");
            ExitCode::FAILURE
        }
    }
}

fn synthetic_root() -> Result<PathBuf, String> {
    let dir = env::temp_dir().join(format!("osmund-linux-sim-{}", std::process::id()));
    let files = [
        ("etc/hostname", "osmund-linux-sim\n"),
        (
            "etc/os-release",
            "ID=ubuntu\nVERSION_ID=\"26.04\"\nPRETTY_NAME=\"Ubuntu 26.04.1 LTS\"\n",
        ),
        ("etc/ufw/ufw.conf", "ENABLED=yes\n"),
        ("etc/crypttab", "dm_crypt-0 UUID=0000-0000 none luks\n"),
        (
            "etc/apt/preferences.d/99-obuntu-no-telemetry",
            "Package: ubuntu-report\nPin-Priority: -1\n",
        ),
        (
            "etc/apt/apt.conf.d/51obuntu-instant-upgrades",
            "\"site=osmund.uk\";\n",
        ),
        ("etc/sysctl.d/99-obuntu-ceplus.conf", "kernel.kptr_restrict=2\n"),
        ("etc/audit/rules.d/99-obuntu-ceplus.rules", "-w /etc/passwd -p wa\n"),
        ("etc/grub.d/41_obuntu_snapshots", "#!/bin/sh\n"),
        (
            "proc/meminfo",
            "MemTotal: 16384000 kB\nMemAvailable: 15749120 kB\n",
        ),
        ("sys/module/apparmor/parameters/enabled", "Y\n"),
    ];
    for (rel, body) in files {
        let p = dir.join(rel);
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("mkdir failed: {e}"))?;
        }
        fs::write(&p, body).map_err(|e| format!("write failed: {e}"))?;
    }
    Ok(dir)
}

fn build_paths(args: &[String]) -> Result<(LinuxPaths, Option<PathBuf>), String> {
    if let Some(root) = get_opt(args, "--root") {
        return Ok((LinuxPaths::rooted(root), None));
    }
    if has_flag(args, "--synthetic") {
        let dir = synthetic_root()?;
        return Ok((LinuxPaths::rooted(&dir), Some(dir)));
    }
    Ok((LinuxPaths::system(), None))
}

fn run_cli(args: &[String]) -> Result<ExitCode, String> {
    let cmd = args[0].as_str();
    let rest = &args[1..];
    let as_json = has_flag(rest, "--json");
    let (paths, cleanup_dir) = build_paths(rest)?;
    let adapter = LinuxAdapter::from_paths(paths.clone());

    let result = match cmd {
        "status" => {
            if as_json {
                let server = LinuxLocalMcpServer::new(adapter);
                println!("{}", server.call_tool("obuntu_state", "{}")?);
            } else {
                let snap = health_snapshot_redacted(&adapter)?;
                let probe = adapter.host_probe();
                println!("OSmund Linux Workstation: {}", snap.hostname);
                println!(
                    "  Base OS:      {} (genuine_2604={})",
                    probe.os_release.pretty_name,
                    probe.os_release.is_genuine_ubuntu_2604()
                );
                println!(
                    "  RAM:          {} MB used / {} MB total",
                    snap.idle_ram_mb, probe.total_ram_mb
                );
                println!("  Theme:        {}", snap.active_theme_id);
                println!("  Telemetry:    disabled={}", snap.telemetry_disabled);
                println!("  APT Origin:   {}", OSMUND_APT_URI);
            }
            Ok(ExitCode::SUCCESS)
        }
        "audit" => {
            if has_flag(rest, "--pqc") {
                let posture = audit_pqc_posture(&adapter)?;
                if as_json {
                    println!("{}", posture.to_json());
                } else {
                    println!(
                        "OSmund Linux PQC Console Posture — ready={} (KEM={}, SIG={})",
                        posture.is_pqc_ready(),
                        posture.kem_algorithm,
                        posture.sig_algorithm
                    );
                    println!("  TLS ML-KEM:    {}", posture.tls_ml_kem_active);
                    println!("  SSH ML-KEM:    {}", posture.ssh_ml_kem_active);
                    println!("  Console KEX:   {}", posture.console_kex_enforced);
                    println!("  ML-DSA Update: {}", posture.update_ml_dsa_verified);
                }
                return if posture.is_pqc_ready() {
                    Ok(ExitCode::SUCCESS)
                } else {
                    Ok(ExitCode::from(2))
                };
            }
            let report = adapter.audit_ce_plus()?;
            if as_json {
                let server = LinuxLocalMcpServer::new(adapter);
                println!("{}", server.call_tool("obuntu_security_audit", "{}")?);
            } else {
                println!(
                    "OSmund Linux Security Audit ({}) — passed={}",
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
            let runner = LinuxDoctor::from_paths(paths, !apply).runner();
            let findings = runner.diagnose();
            let outcomes = if do_fix {
                runner.repair_all(&findings)
            } else {
                Vec::new()
            };
            if as_json {
                let f_json: Vec<String> = findings
                    .iter()
                    .map(|f| {
                        format!(
                            "{{\"code\":\"{}\",\"severity\":\"{:?}\",\"summary\":\"{}\",\"auto_fixable\":{}}}",
                            json_escape(&f.code),
                            f.severity,
                            json_escape(&f.summary),
                            f.auto_fixable
                        )
                    })
                    .collect();
                let o_json: Vec<String> = outcomes
                    .iter()
                    .map(|o| {
                        format!(
                            "{{\"code\":\"{}\",\"fixed\":{},\"detail\":\"{}\"}}",
                            json_escape(&o.code),
                            o.fixed,
                            json_escape(&o.detail)
                        )
                    })
                    .collect();
                println!(
                    "{{\"healthy\":{},\"findings\":[{}],\"outcomes\":[{}]}}",
                    findings.is_empty(),
                    f_json.join(","),
                    o_json.join(",")
                );
            } else if findings.is_empty() {
                println!("OSmund Linux Doctor: all checks healthy (0 findings)");
            } else {
                println!("OSmund Linux Doctor: {} finding(s)", findings.len());
                for f in &findings {
                    println!(
                        "  [{:?}] {} (auto_fixable={}): {}",
                        f.severity, f.code, f.auto_fixable, f.summary
                    );
                }
                for o in &outcomes {
                    println!("  [fixed={}] {}: {}", o.fixed, o.code, o.detail);
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        "theme" => {
            let sub = rest
                .iter()
                .find(|a| !a.starts_with("--"))
                .map(String::as_str)
                .unwrap_or("current");
            match sub {
                "list" => {
                    if as_json {
                        let items: Vec<String> = builtin_osmund_themes()
                            .iter()
                            .map(|t| {
                                format!(
                                    "{{\"id\":\"{}\",\"name\":\"{}\",\"appearance\":\"{}\"}}",
                                    t.id,
                                    json_escape(t.display_name),
                                    t.appearance.as_str()
                                )
                            })
                            .collect();
                        println!("{{\"themes\":[{}]}}", items.join(","));
                    } else {
                        for t in builtin_osmund_themes() {
                            println!("{} ({}, {})", t.id, t.display_name, t.appearance.as_str());
                        }
                    }
                    Ok(ExitCode::SUCCESS)
                }
                "current" => {
                    let cur = adapter.current_theme_id()?;
                    if as_json {
                        println!("{{\"active_theme_id\":\"{}\"}}", json_escape(&cur));
                    } else {
                        println!("{cur}");
                    }
                    Ok(ExitCode::SUCCESS)
                }
                other => {
                    let applied = apply_builtin_theme(&adapter, other)?;
                    if as_json {
                        println!("{{\"active_theme_id\":\"{}\"}}", applied.id);
                    } else {
                        println!("Applied theme: {} ({})", applied.id, applied.display_name);
                    }
                    Ok(ExitCode::SUCCESS)
                }
            }
        }
        "snapshot" => {
            let sub = rest
                .iter()
                .find(|a| !a.starts_with("--"))
                .map(String::as_str)
                .unwrap_or("list");
            match sub {
                "list" => {
                    if as_json {
                        let server = LinuxLocalMcpServer::new(adapter);
                        println!("{}", server.call_tool("obuntu_snapshots_list", "{}")?);
                    } else {
                        let snaps = adapter.list_snapshots()?;
                        println!("Btrfs/Snapper snapshots: {}", snaps.len());
                        for s in snaps {
                            println!("  {}  {}  {}", s.id, s.created_utc, s.description);
                        }
                    }
                    Ok(ExitCode::SUCCESS)
                }
                "create" => {
                    let desc = get_opt(rest, "--description").unwrap_or_else(|| "manual".into());
                    let snap = adapter.create_snapshot(&desc)?;
                    if as_json {
                        println!(
                            "{{\"id\":\"{}\",\"created_utc\":\"{}\",\"description\":\"{}\"}}",
                            json_escape(&snap.id),
                            json_escape(&snap.created_utc),
                            json_escape(&snap.description)
                        );
                    } else {
                        println!("Created snapshot {} ({})", snap.id, snap.description);
                    }
                    Ok(ExitCode::SUCCESS)
                }
                other => Err(format!("unknown snapshot subcommand '{other}' (use list|create)")),
            }
        }
        "package-migration" => {
            if as_json {
                let items: Vec<String> = PACKAGE_MIGRATION_MAP
                    .iter()
                    .map(|(old, new)| format!("{{\"from\":\"{old}\",\"to\":\"{new}\"}}"))
                    .collect();
                println!(
                    "{{\"old_uri\":\"{LEGACY_OBUNTU_APT_URI}\",\"new_uri\":\"{OSMUND_APT_URI}\",\"packages\":[{}]}}",
                    items.join(",")
                );
            } else {
                println!("OSmund APT migration ({LEGACY_OBUNTU_APT_URI} -> {OSMUND_APT_URI}):");
                for (old, new) in PACKAGE_MIGRATION_MAP {
                    println!("  {old} -> {new} (transitional oldlibs package)");
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        "layout" => {
            let sub = rest
                .iter()
                .find(|a| !a.starts_with("--"))
                .map(String::as_str)
                .unwrap_or("current");
            match sub {
                "list" => {
                    let all = adapter.list_layouts()?;
                    if as_json {
                        let items: Vec<String> = all.iter().map(|l| l.to_layout_json()).collect();
                        println!("{{\"layouts\":[{}]}}", items.join(","));
                    } else {
                        for l in all {
                            println!("{} ({}) — {}", l.id, l.display_name, l.description);
                        }
                    }
                    Ok(ExitCode::SUCCESS)
                }
                "current" => {
                    let cur = adapter.current_layout_id()?;
                    if as_json {
                        println!("{{\"active_layout\":\"{}\"}}", json_escape(&cur));
                    } else {
                        println!("{cur}");
                    }
                    Ok(ExitCode::SUCCESS)
                }
                "set" => {
                    let id = rest
                        .iter()
                        .filter(|a| !a.starts_with("--"))
                        .nth(1)
                        .ok_or_else(|| "layout set requires <id>".to_string())?;
                    let applied = apply_builtin_layout(&adapter, id)?;
                    if as_json {
                        println!("{}", applied.to_layout_json());
                    } else {
                        println!("Applied layout: {} ({})", applied.id, applied.display_name);
                    }
                    Ok(ExitCode::SUCCESS)
                }
                other => {
                    let applied = apply_builtin_layout(&adapter, other)?;
                    if as_json {
                        println!("{}", applied.to_layout_json());
                    } else {
                        println!("Applied layout: {} ({})", applied.id, applied.display_name);
                    }
                    Ok(ExitCode::SUCCESS)
                }
            }
        }
        "mcp-stdio" => {
            let ui_mode = has_flag(rest, "--ui");
            let semantic_mode = has_flag(rest, "--semantic");
            let computer_mode = has_flag(rest, "--computer");
            let stdin = io::stdin();
            let mut stdout = io::stdout();
            if ui_mode {
                let backend = LinuxSemanticUiBackend::new(
                    adapter,
                    WaypilotDriver::new(SafetyPolicy::default()),
                    SemanticSockets::from_env(),
                );
                serve_semantic_mcp_stdio(
                    backend,
                    SafetyPolicy::default(),
                    stdin.lock(),
                    stdout.lock(),
                )?;
            } else if semantic_mode {
                let server = LinuxSemanticMcpServer::new(
                    adapter,
                    WaypilotDriver::new(SafetyPolicy::default()),
                    SemanticSockets::from_env(),
                );
                for line in stdin.lock().lines() {
                    let line = line.map_err(|e| format!("stdin read failed: {e}"))?;
                    if line.trim().is_empty() {
                        continue;
                    }
                    writeln!(stdout, "{}", server.handle_jsonrpc_line(&line))
                        .map_err(|e| format!("stdout write failed: {e}"))?;
                    stdout.flush().map_err(|e| format!("stdout flush failed: {e}"))?;
                }
            } else if computer_mode {
                let server = LinuxComputerMcpServer::new(WaypilotDriver::new(SafetyPolicy::default()));
                for line in stdin.lock().lines() {
                    let line = line.map_err(|e| format!("stdin read failed: {e}"))?;
                    if line.trim().is_empty() {
                        continue;
                    }
                    writeln!(stdout, "{}", server.handle_jsonrpc_line(&line))
                        .map_err(|e| format!("stdout write failed: {e}"))?;
                    stdout.flush().map_err(|e| format!("stdout flush failed: {e}"))?;
                }
            } else {
                let server = LinuxLocalMcpServer::new(adapter);
                for line in stdin.lock().lines() {
                    let line = line.map_err(|e| format!("stdin read failed: {e}"))?;
                    if line.trim().is_empty() {
                        continue;
                    }
                    writeln!(stdout, "{}", server.handle_jsonrpc_line(&line))
                        .map_err(|e| format!("stdout write failed: {e}"))?;
                    stdout.flush().map_err(|e| format!("stdout flush failed: {e}"))?;
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        "screen-damage" => Ok(osmund_linux::screen_damage::run(rest)),
        "morphglass" => {
            let sub = rest.first().map(String::as_str).unwrap_or("status");
            let cfg_path = osmund_linux::morphglass::config_path();
            let mut cfg = osmund_linux::morphglass::load_config(&cfg_path);
            let mut mg_adapter = osmund_linux::morphglass::HyprlandMorphGlassAdapter::from_env();
            match sub {
                "status" | "config" => {
                    if let Some(en) = get_opt(rest, "--enabled") {
                        cfg.enabled = matches!(en.as_str(), "1" | "true" | "on" | "yes");
                        osmund_linux::morphglass::save_config(&cfg_path, cfg)?;
                    }
                    println!("{}", cfg.to_json());
                }
                "clear" => {
                    mg_adapter.clear_overlay()?;
                    if as_json {
                        println!("{{\"cleared\":true}}");
                    } else {
                        println!("MorphGlass overlay cleared.");
                    }
                }
                "serve" => {
                    let (stdin, stdout) = (std::io::stdin(), std::io::stdout());
                    osmund_linux::morphglass_serve::serve(stdin.lock(), stdout.lock(), cfg)?;
                }
                "preview-drag" | "commit-drop" => {
                    let wid = osmund_linux::morphglass::parse_window_id(
                        &get_opt(rest, "--id").ok_or("missing --id <window-id>")?,
                    )?;
                    let rect = osmund_linux::morphglass::parse_rect(
                        &get_opt(rest, "--rect").ok_or("missing --rect x,y,w,h")?,
                    )?;
                    let safe = osmund_linux::morphglass::parse_rect(
                        &get_opt(rest, "--safe").unwrap_or_else(|| "0,24,1920,1056".to_string()),
                    )?;
                    let wins = osmund_linux::morphglass::parse_windows_spec(
                        &get_opt(rest, "--windows").unwrap_or_default(),
                    )?;
                    if sub == "preview-drag" {
                        let (_, overlay_json) = osmund_linux::morphglass::run_preview_drag(
                            cfg,
                            &wins,
                            wid,
                            rect,
                            safe,
                            &mut mg_adapter,
                        )?;
                        println!("{overlay_json}");
                    } else {
                        let (_, overlay_json) = osmund_linux::morphglass::run_commit_drop(
                            cfg,
                            &wins,
                            wid,
                            rect,
                            safe,
                            &mut mg_adapter,
                        )?;
                        println!("{overlay_json}");
                    }
                }
                other => {
                    return Err(format!(
                        "unknown morphglass subcommand '{other}' (expected status|config|serve|preview-drag|commit-drop|clear)"
                    ));
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        "privacy" => {
            let sub = rest.first().map(String::as_str).unwrap_or("status");
            match sub {
                "status" => {
                    let sys = adapter.active_system_policy()?;
                    let apps = adapter.list_app_policy_ids();
                    if as_json {
                        let apps_json: Vec<String> = apps
                            .iter()
                            .filter_map(|id| adapter.active_policy(id).ok().map(|p| p.to_json()))
                            .collect();
                        println!(
                            "{{\"system\":{},\"apps\":[{}]}}",
                            sys.to_json(),
                            apps_json.join(",")
                        );
                    } else {
                        println!(
                            "System privacy: camera={} mic={} sensors={} location={} wifi_idle={}m bt_idle={}m mac_rand={}",
                            sys.camera_allowed,
                            sys.microphone_allowed,
                            sys.sensors_allowed,
                            sys.location_mode,
                            sys.idle_radio.wifi_idle_minutes(),
                            sys.idle_radio.bluetooth_idle_minutes(),
                            sys.mac_randomisation
                        );
                        println!("Configured app policies: {}", apps.len());
                    }
                    Ok(ExitCode::SUCCESS)
                }
                "system" => {
                    let mut sys = adapter.active_system_policy()?;
                    if let Some(v) = get_opt(rest, "--camera") {
                        sys.camera_allowed = matches!(v.as_str(), "1" | "true" | "on" | "allow");
                    }
                    if let Some(v) = get_opt(rest, "--mic") {
                        sys.microphone_allowed = matches!(v.as_str(), "1" | "true" | "on" | "allow");
                    }
                    if let Some(v) = get_opt(rest, "--sensors") {
                        sys.sensors_allowed = matches!(v.as_str(), "1" | "true" | "on" | "allow");
                    }
                    if let Some(v) = get_opt(rest, "--location") {
                        sys.location_mode = v.parse::<LocationPrivacyMode>()?;
                    }
                    if let Some(v) = get_opt(rest, "--wifi-idle") {
                        let mins: u32 = v.parse().map_err(|_| format!("invalid --wifi-idle: {v}"))?;
                        sys.idle_radio =
                            IdleRadioPolicy::from_minutes(mins, sys.idle_radio.bluetooth_idle_minutes());
                    }
                    if let Some(v) = get_opt(rest, "--bt-idle") {
                        let mins: u32 = v.parse().map_err(|_| format!("invalid --bt-idle: {v}"))?;
                        sys.idle_radio =
                            IdleRadioPolicy::from_minutes(sys.idle_radio.wifi_idle_minutes(), mins);
                    }
                    if let Some(v) = get_opt(rest, "--mac-rand") {
                        sys.mac_randomisation = matches!(v.as_str(), "1" | "true" | "on" | "allow");
                    }
                    enforce_system_privacy_policy(&adapter, &sys)?;
                    println!("{}", sys.to_json());
                    Ok(ExitCode::SUCCESS)
                }
                "app" => {
                    let action = rest.get(1).map(String::as_str).unwrap_or("list");
                    match action {
                        "list" => {
                            let apps = adapter.list_app_policy_ids();
                            if as_json {
                                let items: Vec<String> = apps
                                    .iter()
                                    .filter_map(|id| adapter.active_policy(id).ok().map(|p| p.to_json()))
                                    .collect();
                                println!("[{}]", items.join(","));
                            } else {
                                for id in apps {
                                    println!("{id}");
                                }
                            }
                            Ok(ExitCode::SUCCESS)
                        }
                        "get" => {
                            let app_id = rest
                                .get(2)
                                .ok_or_else(|| "privacy app get requires <app_id>".to_string())?;
                            let profile = get_opt(rest, "--profile")
                                .map(|s| osmund_linux::privacy::parse_profile_kind(&s))
                                .transpose()?
                                .unwrap_or(ProfileKind::Standard);
                            let eff = adapter.effective_app_policy(app_id, profile)?;
                            println!("{}", eff.to_json());
                            Ok(ExitCode::SUCCESS)
                        }
                        "set" => {
                            let app_id = rest
                                .get(2)
                                .ok_or_else(|| "privacy app set requires <app_id> <perm> <allow|deny>".to_string())?;
                            let perm: AppPermission = rest
                                .get(3)
                                .ok_or_else(|| "privacy app set requires <perm>".to_string())?
                                .parse()?;
                            let val_raw = rest
                                .get(4)
                                .ok_or_else(|| "privacy app set requires <allow|deny>".to_string())?;
                            let allowed = match val_raw.to_ascii_lowercase().as_str() {
                                "allow" | "on" | "true" | "1" => true,
                                "deny" | "off" | "false" | "0" => false,
                                other => return Err(format!("invalid decision '{other}' (expected allow|deny)")),
                            };
                            let mut pol = adapter.active_policy(app_id)?;
                            pol.set(perm, allowed);
                            enforce_app_policy(&adapter, &pol)?;
                            println!("{}", pol.to_json());
                            Ok(ExitCode::SUCCESS)
                        }
                        other => Err(format!(
                            "unknown privacy app subcommand '{other}' (expected list|get|set)"
                        )),
                    }
                }
                "bwrap-args" | "run" => {
                    let app_id = rest
                        .get(1)
                        .ok_or_else(|| format!("privacy {sub} requires <app_id> -- <cmd...>"))?;
                    let profile = get_opt(rest, "--profile")
                        .map(|s| osmund_linux::privacy::parse_profile_kind(&s))
                        .transpose()?
                        .unwrap_or(ProfileKind::Standard);
                    let sep = rest
                        .iter()
                        .position(|a| a == "--")
                        .ok_or_else(|| format!("privacy {sub} requires '-- <cmd...>'"))?;
                    let cmd_slice = &rest[sep + 1..];
                    let eff = adapter.effective_app_policy(app_id, profile)?;
                    let rt = env::var("XDG_RUNTIME_DIR").ok();
                    let home = env::var("HOME").ok();
                    if sub == "bwrap-args" {
                        let args = osmund_linux::privacy::build_bwrap_args(
                            &eff,
                            profile,
                            rt.as_deref(),
                            home.as_deref(),
                            cmd_slice,
                        )?;
                        println!("{}", args.join(" "));
                        Ok(ExitCode::SUCCESS)
                    } else {
                        let code = osmund_linux::privacy::exec_in_bwrap(
                            &eff,
                            profile,
                            rt.as_deref(),
                            home.as_deref(),
                            cmd_slice,
                        )?;
                        Ok(ExitCode::from(code as u8))
                    }
                }
                other => Err(format!(
                    "unknown privacy subcommand '{other}' (expected status|system|app|bwrap-args|run)"
                )),
            }
        }
        "profile" => {
            let sub = rest.first().map(String::as_str).unwrap_or("polkit-rules");
            match sub {
                "polkit-rules" => {
                    if has_flag(rest, "--apply") {
                        let path = adapter.write_profile_polkit_rules()?;
                        println!("Wrote Polkit profile boundaries: {}", path.display());
                    } else {
                        print!("{}", osmund_linux::privacy::render_polkit_profile_rules());
                    }
                    Ok(ExitCode::SUCCESS)
                }
                other => Err(format!(
                    "unknown profile subcommand '{other}' (expected polkit-rules)"
                )),
            }
        }
        "sched" => {
            let sub = rest.first().map(String::as_str).unwrap_or("apply");
            match sub {
                "apply" => {
                    let summary = osmund_linux::sched::apply_once(&paths.proc_dir);
                    if as_json {
                        println!("{}", summary.to_json());
                    } else {
                        println!(
                            "osmund-sched: elevated={} demoted={} cached={}",
                            summary.elevated, summary.demoted, summary.skipped_cached
                        );
                    }
                    Ok(ExitCode::SUCCESS)
                }
                "daemon" => {
                    let interval_ms = get_opt(rest, "--interval-ms")
                        .and_then(|v| v.parse::<u64>().ok())
                        .unwrap_or(2000);
                    osmund_linux::sched::run_daemon(&paths.proc_dir, interval_ms)?;
                    Ok(ExitCode::SUCCESS)
                }
                other => Err(format!(
                    "unknown sched subcommand '{other}' (expected apply|daemon)"
                )),
            }
        }
        other => Err(format!("unknown subcommand '{other}' (run with --help)")),
    };

    if let Some(dir) = cleanup_dir {
        let _ = fs::remove_dir_all(dir);
    }
    result
}

fn has_flag(args: &[String], flag: &str) -> bool {
    args.iter().any(|a| a == flag)
}

fn get_opt(args: &[String], flag: &str) -> Option<String> {
    args.windows(2).find(|w| w[0] == flag).map(|w| w[1].clone())
}

fn print_usage() {
    println!(
        "osmund-linux {}\n\
OSmund Linux (Ubuntu 26.04 LTS) workstation adapter, security checker, doctor & MCP server\n\n\
USAGE:\n\
  osmund-linux status [--json] [--synthetic | --root <dir>]\n\
  osmund-linux audit [--ce-plus] [--json] [--synthetic | --root <dir>]\n\
  osmund-linux doctor [--fix [--apply]] [--json] [--synthetic | --root <dir>]\n\
  osmund-linux theme [list | current | dark | light | <id>] [--json] [--root <dir>]\n\
  osmund-linux layout [list | current | set <id>] [--json] [--root <dir>]\n\
  osmund-linux morphglass [status | config [--enabled true|false] | serve | preview-drag | commit-drop | clear]\n\
  osmund-linux screen-damage try | keep | back | toggle | reset | show | part   (also: osmund-screen-damage --help)\n\
  osmund-linux snapshot [list | create --description <desc>] [--json] [--root <dir>]\n\
  osmund-linux package-migration [--json]\n\
  osmund-linux privacy [status | system [--camera on|off] [--location block|coarse|precise] | app list|get|set | bwrap-args|run <app_id> -- <cmd...>]
  osmund-linux profile polkit-rules [--apply] [--root <dir>]
  osmund-linux sched [apply | daemon [--interval-ms <ms>]] [--json]
  osmund-linux mcp-stdio [--ui | --semantic | --computer] [--synthetic | --root <dir>]",
        env!("CARGO_PKG_VERSION")
    );
}
