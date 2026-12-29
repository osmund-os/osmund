//! Local `osmund-mcp` server (`HeadlessMcpServer`) and zero-dependency JSON-RPC 2.0 stdio bridge.
//!
//! Implements `osmund_mcp::McpToolProvider` with:
//! - Full MCP protocol negotiation across `osmund_mcp::SUPPORTED_PROTOCOL_VERSIONS`
//! - Native `headless_*` tools PLUS `osmund-local` / `obuntu-local` compatibility aliases
//! - PII redaction via `osmund_core::{AuditReport::redacted, HealthSnapshot::redacted}`
//! - 4-tier 0%-idle LLM planning, approval-hash-gated doctor playbooks, and virtual session browser plans

use std::borrow::Cow;
use std::fmt::Write as _;
use std::sync::Mutex;

use osmund_core::{
    AuditReport, CePlusControl, ControlStatus, OsAdapter, OsKind, SecurityAuditor, CE_PLUS_STANDARD,
};
use osmund_doctor_core::RedactedCrashReport;
use osmund_mcp::{is_supported_protocol_version, McpToolProvider, SUPPORTED_PROTOCOL_VERSIONS};

use crate::btrfs::{evaluate_boot_health, BootRollbackDecision};
use crate::doctor::propose_headless_playbooks;
use crate::lifecycle::{evaluate_reboot_policy, RebootDecision};
use crate::llm::compute_four_tier_plan;
use crate::sandbox::{
    build_bwrap_plan, build_isolated_browser_plan, build_virtual_wayland_plan, SandboxConfig,
    SandboxNetworkMode, VirtualSessionAllocator,
};
use crate::HeadlessNode;

/// Local MCP tool provider exposing OSmund Headless operations with zero external dependencies.
pub struct HeadlessMcpServer {
    node: HeadlessNode,
    sessions: Mutex<VirtualSessionAllocator>,
    now_unix: u64,
}

impl HeadlessMcpServer {
    pub fn new(node: HeadlessNode, now_unix: u64) -> Self {
        Self {
            node,
            sessions: Mutex::new(VirtualSessionAllocator::new()),
            now_unix,
        }
    }

    /// Processes a single JSON-RPC 2.0 request line (for `osmund-headless mcp-stdio`).
    pub fn handle_jsonrpc_line(&self, line: &str) -> String {
        let trimmed = line.trim();
        let id_raw = extract_json_id_cow(trimmed);
        let Some(method) = extract_json_str_cow(trimmed, "method") else {
            return format!(
                "{{\"jsonrpc\":\"2.0\",\"id\":{id_raw},\"error\":{{\"code\":-32600,\"message\":\"missing method\"}}}}"
            );
        };

        match method.as_ref() {
            "initialize" => {
                let negotiated = extract_json_str_cow(trimmed, "protocolVersion")
                    .filter(|v| is_supported_protocol_version(v))
                    .unwrap_or_else(|| {
                        Cow::Borrowed(
                            SUPPORTED_PROTOCOL_VERSIONS
                                .last()
                                .copied()
                                .unwrap_or("2024-11-05"),
                        )
                    });
                format!(
                    "{{\"jsonrpc\":\"2.0\",\"id\":{id_raw},\"result\":{{\"protocolVersion\":\"{}\",\"serverInfo\":{{\"name\":\"{}\",\"version\":\"{}\"}},\"capabilities\":{{\"tools\":{{}}}}}}}}",
                    json_escape(&negotiated),
                    json_escape(self.server_name()),
                    env!("CARGO_PKG_VERSION")
                )
            }
            "ping" => format!("{{\"jsonrpc\":\"2.0\",\"id\":{id_raw},\"result\":{{}}}}"),
            "tools/list" => {
                let mut out = String::with_capacity(2048);
                out.push_str("{\"jsonrpc\":\"2.0\",\"id\":");
                out.push_str(&id_raw);
                out.push_str(",\"result\":{\"tools\":[");
                for (idx, name) in self.tool_names().into_iter().enumerate() {
                    if idx > 0 {
                        out.push(',');
                    }
                    out.push_str("{\"name\":\"");
                    push_json_escaped(&mut out, name);
                    out.push_str("\",\"description\":\"");
                    push_json_escaped(&mut out, tool_description(name));
                    out.push_str("\"}");
                }
                out.push_str("]}}");
                out
            }
            "tools/call" => {
                let Some(tool_name) = extract_json_str_cow(trimmed, "name") else {
                    return format!(
                        "{{\"jsonrpc\":\"2.0\",\"id\":{id_raw},\"error\":{{\"code\":-32602,\"message\":\"missing tool name\"}}}}"
                    );
                };
                match self.call_tool(&tool_name, trimmed) {
                    Ok(payload) => {
                        let mut out =
                            String::with_capacity(payload.len() + (payload.len() >> 2) + 96);
                        out.push_str("{\"jsonrpc\":\"2.0\",\"id\":");
                        out.push_str(&id_raw);
                        out.push_str(",\"result\":{\"content\":[{\"type\":\"text\",\"text\":\"");
                        push_json_escaped(&mut out, &payload);
                        out.push_str("\"}],\"isError\":false}}");
                        out
                    }
                    Err(err) => {
                        let mut out = String::with_capacity(err.len() + (err.len() >> 2) + 96);
                        out.push_str("{\"jsonrpc\":\"2.0\",\"id\":");
                        out.push_str(&id_raw);
                        out.push_str(",\"result\":{\"content\":[{\"type\":\"text\",\"text\":\"");
                        push_json_escaped(&mut out, &err);
                        out.push_str("\"}],\"isError\":true}}");
                        out
                    }
                }
            }
            other => format!(
                "{{\"jsonrpc\":\"2.0\",\"id\":{id_raw},\"error\":{{\"code\":-32601,\"message\":\"unknown method: {}\"}}}}",
                json_escape(other)
            ),
        }
    }
}

impl McpToolProvider for HeadlessMcpServer {
    fn server_name(&self) -> &'static str {
        "osmund-headless"
    }

    fn tool_names(&self) -> Vec<&'static str> {
        vec![
            "headless_state",
            "headless_security_audit",
            "headless_doctor_diagnose",
            "headless_doctor_fix",
            "headless_doctor_playbooks",
            "headless_sandbox_plan",
            "headless_session_allocate",
            "headless_session_browser_plan",
            "headless_snapshots_list",
            "headless_snapshot_create",
            "headless_reboot_status",
            "headless_boot_verify",
            "headless_llm_plan",
            "headless_redact_crash_report",
            // Drop-in `osmund-local` / `obuntu-local` compatibility aliases
            "obuntu_state",
            "obuntu_system_health",
            "obuntu_security_audit",
            "obuntu_snapshots_list",
            "obuntu_llm_plan",
        ]
    }

    fn call_tool(&self, name: &str, args_json: &str) -> Result<String, String> {
        match name {
            "headless_state" | "obuntu_state" => {
                let snap = self.node.health_snapshot()?.redacted();
                let st = self.node.state();
                Ok(format!(
                    "{{\"os\":\"{}\",\"hostname\":\"{}\",\"os_version\":\"{}\",\"arch\":\"{}\",\"idle_ram_mb\":{},\"total_ram_mb\":{},\"disk_usage_percent\":{},\"telemetry_disabled\":{},\"tailscale_connected\":{},\"bwrap_available\":{},\"active_leases\":{}}}",
                    snap.os,
                    json_escape(&snap.hostname),
                    json_escape(&st.os_version),
                    json_escape(&st.arch),
                    snap.idle_ram_mb,
                    st.total_ram_mb,
                    st.disk_usage_percent,
                    snap.telemetry_disabled,
                    st.tailscale_connected,
                    st.bwrap_available,
                    st.active_leases.len(),
                ))
            }
            "headless_security_audit" | "obuntu_security_audit" => {
                let report = self.node.audit_ce_plus()?;
                let passed = report.passed();
                let complete = is_complete_ce_plus_pass_fast(&report);
                let mut out = String::with_capacity(896);
                out.push_str("{\"os\":\"");
                out.push_str(report.os.as_str());
                out.push_str("\",\"standard\":\"");
                push_json_escaped(&mut out, report.standard);
                out.push_str("\",\"passed\":");
                out.push_str(if passed { "true" } else { "false" });
                out.push_str(",\"complete_ce_plus_pass\":");
                out.push_str(if complete { "true" } else { "false" });
                out.push_str(",\"findings\":[");
                for (idx, f) in report.findings.iter().enumerate() {
                    if idx > 0 {
                        out.push(',');
                    }
                    out.push_str("{\"id\":\"");
                    out.push_str(f.control.id());
                    out.push_str("\",\"control\":\"");
                    out.push_str(control_name(f.control));
                    out.push_str("\",\"status\":\"");
                    out.push_str(status_name(f.status));
                    out.push_str("\",\"evidence\":\"");
                    if f.status == ControlStatus::Pass {
                        push_json_escaped(&mut out, &f.evidence);
                    } else {
                        let clean = osmund_core::redact_pii(&f.evidence);
                        push_json_escaped(&mut out, &clean);
                    }
                    out.push_str("\"}");
                }
                out.push_str("]}");
                Ok(out)
            }
            "headless_doctor_diagnose" | "obuntu_system_health" => {
                let engine = self.node.doctor_engine(self.now_unix, true);
                let findings = engine.diagnose();
                let items: Vec<String> = findings
                    .iter()
                    .map(|f| {
                        let rf = f.redacted();
                        format!(
                            "{{\"code\":\"{}\",\"severity\":\"{:?}\",\"summary\":\"{}\",\"auto_fixable\":{}}}",
                            json_escape(&rf.code),
                            rf.severity,
                            json_escape(&rf.summary),
                            rf.auto_fixable
                        )
                    })
                    .collect();
                Ok(format!(
                    "{{\"healthy\":{},\"count\":{},\"findings\":[{}]}}",
                    findings.is_empty(),
                    findings.len(),
                    items.join(",")
                ))
            }
            "headless_doctor_fix" => {
                let dry_run =
                    !args_json.contains("\"apply\":true") && !args_json.contains("\"apply\": true");
                let engine = self.node.doctor_engine(self.now_unix, dry_run);
                let findings = engine.diagnose();
                let outcomes = engine.repair_all(&findings);
                let items: Vec<String> = outcomes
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
                Ok(format!(
                    "{{\"dry_run\":{},\"repaired_count\":{},\"outcomes\":[{}]}}",
                    dry_run,
                    outcomes.len(),
                    items.join(",")
                ))
            }
            "headless_doctor_playbooks" => {
                let plans = propose_headless_playbooks(self.node.state(), self.now_unix as i64);
                let items: Vec<String> = plans
                    .iter()
                    .map(|p| p.to_json().to_compact_string())
                    .collect();
                Ok(format!(
                    "{{\"count\":{},\"playbooks\":[{}]}}",
                    plans.len(),
                    items.join(",")
                ))
            }
            "headless_sandbox_plan" => {
                let agent_id =
                    extract_json_string(args_json, "agent_id").unwrap_or_else(|| "agent-01".into());
                let workspace = extract_json_string(args_json, "workspace")
                    .unwrap_or_else(|| format!("/var/lib/osmund-agents/{agent_id}/workspace"));
                let cmd_str = extract_json_string(args_json, "command")
                    .unwrap_or_else(|| "sh -c true".into());
                let command: Vec<String> = cmd_str.split_whitespace().map(str::to_string).collect();

                let mut cfg = SandboxConfig::minimal(agent_id, workspace, command);
                if args_json.contains("\"allow_net\":true")
                    || args_json.contains("\"allow_net\": true")
                {
                    cfg.network = SandboxNetworkMode::AllowOutbound;
                }
                let plan = build_bwrap_plan(&cfg)?;
                let argv: Vec<String> = plan
                    .args
                    .iter()
                    .map(|a| format!("\"{}\"", json_escape(a)))
                    .collect();
                let guarantees: Vec<String> = plan
                    .guarantees
                    .iter()
                    .map(|g| format!("\"{}\"", json_escape(g)))
                    .collect();
                Ok(format!(
                    "{{\"program\":\"{}\",\"args\":[{}],\"guarantees\":[{}]}}",
                    json_escape(&plan.program),
                    argv.join(","),
                    guarantees.join(",")
                ))
            }
            "headless_session_allocate" => {
                let agent_id = extract_json_string(args_json, "agent_id")
                    .ok_or_else(|| "missing required string field 'agent_id'".to_string())?;
                let mut guard = self
                    .sessions
                    .lock()
                    .map_err(|_| "session allocator mutex poisoned".to_string())?;
                let session = guard.allocate(&agent_id)?;
                Ok(format!(
                    "{{\"agent_id\":\"{}\",\"wayland_display\":\"{}\",\"cdp_port\":{},\"cdp_bind_addr\":\"{}\",\"cdp_url\":\"{}\",\"xdg_runtime_dir\":\"{}\",\"workspace_dir\":\"{}\",\"browser_profile_dir\":\"{}\"}}",
                    json_escape(&session.agent_id),
                    json_escape(&session.wayland_display),
                    session.cdp_port,
                    json_escape(&session.cdp_bind_addr),
                    json_escape(&session.cdp_http_url()),
                    json_escape(&session.xdg_runtime_dir),
                    json_escape(&session.workspace_dir),
                    json_escape(&session.browser_profile_dir),
                ))
            }
            "headless_session_browser_plan" => {
                let agent_id = extract_json_string(args_json, "agent_id")
                    .ok_or_else(|| "missing required string field 'agent_id'".to_string())?;
                let binary =
                    extract_json_string(args_json, "binary").unwrap_or_else(|| "chromium".into());
                let mut guard = self
                    .sessions
                    .lock()
                    .map_err(|_| "session allocator mutex poisoned".to_string())?;
                let session = guard.allocate(&agent_id)?;
                let wl = build_virtual_wayland_plan(&session, 1920, 1080);
                let browser = build_isolated_browser_plan(&session, &binary)?;
                let args: Vec<String> = browser
                    .args
                    .iter()
                    .map(|a| format!("\"{}\"", json_escape(a)))
                    .collect();
                Ok(format!(
                    "{{\"agent_id\":\"{}\",\"wayland_display\":\"{}\",\"cdp_endpoint\":\"{}\",\"binary\":\"{}\",\"args\":[{}]}}",
                    json_escape(&session.agent_id),
                    json_escape(&wl.wayland_display),
                    json_escape(&browser.cdp_endpoint),
                    json_escape(&browser.binary),
                    args.join(","),
                ))
            }
            "headless_snapshots_list" | "obuntu_snapshots_list" => {
                let snaps = self.node.list_snapshots()?;
                let items: Vec<String> = snaps
                    .iter()
                    .map(|s| {
                        format!(
                            "{{\"id\":\"{}\",\"created_utc\":\"{}\",\"description\":\"{}\"}}",
                            json_escape(&s.id),
                            json_escape(&s.created_utc),
                            json_escape(&s.description)
                        )
                    })
                    .collect();
                Ok(format!("{{\"snapshots\":[{}]}}", items.join(",")))
            }
            "headless_snapshot_create" => {
                let desc = extract_json_string(args_json, "description")
                    .unwrap_or_else(|| "manual-mcp-snapshot".into());
                let snap = self.node.create_snapshot(&desc)?;
                Ok(format!(
                    "{{\"id\":\"{}\",\"created_utc\":\"{}\",\"description\":\"{}\"}}",
                    json_escape(&snap.id),
                    json_escape(&snap.created_utc),
                    json_escape(&snap.description)
                ))
            }
            "headless_reboot_status" => {
                let st = self.node.state();
                let decision =
                    evaluate_reboot_policy(&st.reboot_state, &st.active_leases, self.now_unix);
                let (status, detail) = match decision {
                    RebootDecision::NoRebootNeeded => ("none", "no reboot pending".to_string()),
                    RebootDecision::DeferredForActiveAgents {
                        active_count,
                        remaining_sla_secs,
                    } => (
                        "deferred",
                        format!(
                            "deferred for {active_count} active agent(s); {remaining_sla_secs}s left in SLA"
                        ),
                    ),
                    RebootDecision::ReadyForCleanReboot { reason, .. } => (
                        "ready",
                        format!("ready for snapshot-backed reboot: {reason}"),
                    ),
                    RebootDecision::SlaExpiredDrainRequired {
                        overdue_secs,
                        active_count,
                    } => (
                        "sla_expired",
                        format!(
                            "SLA overdue by {overdue_secs}s with {active_count} active agent(s)"
                        ),
                    ),
                };
                Ok(format!(
                    "{{\"reboot_required\":{},\"decision\":\"{}\",\"detail\":\"{}\"}}",
                    st.reboot_state.reboot_required,
                    status,
                    json_escape(&detail)
                ))
            }
            "headless_boot_verify" => {
                let st = self.node.state();
                let services_ok = st.failed_systemd_units.is_empty();
                let decision = evaluate_boot_health(&st.boot_health, services_ok);
                let (status, detail) = match decision {
                    BootRollbackDecision::Healthy => ("healthy", "boot verified clean".into()),
                    BootRollbackDecision::MarkBootVerified { promoted_snapshot } => (
                        "verified",
                        format!(
                            "promoted snapshot {}",
                            promoted_snapshot.unwrap_or_else(|| "current".into())
                        ),
                    ),
                    BootRollbackDecision::RollbackToLastGood {
                        target_snapshot,
                        failed_attempts,
                    } => (
                        "rollback_required",
                        format!(
                            "rolling back to {target_snapshot} after {failed_attempts} failed attempts"
                        ),
                    ),
                    BootRollbackDecision::DegradedNoRollbackAnchor { failed_attempts } => (
                        "degraded",
                        format!("{failed_attempts} failed boot attempt(s); no rollback anchor"),
                    ),
                };
                Ok(format!(
                    "{{\"status\":\"{}\",\"detail\":\"{}\"}}",
                    status,
                    json_escape(&detail)
                ))
            }
            "headless_llm_plan" | "obuntu_llm_plan" => {
                let model = extract_json_string(args_json, "model")
                    .unwrap_or_else(|| "osmund-local-coder-7b-q4".into());
                let size_mb = extract_json_u64(args_json, "size_mb").unwrap_or(4_500);
                let plan =
                    compute_four_tier_plan(&self.node.state().hardware_profile, model, size_mb)?;
                Ok(format!(
                    "{{\"model\":\"{}\",\"model_size_mb\":{},\"fits\":{},\"primary_tier\":\"{}\",\"tier0_vram_mb\":{},\"tier1_ram_mb\":{},\"tier2_nvme_mb\":{},\"tier3_rpc_mb\":{},\"unplaced_mb\":{},\"rtd3_idle_timeout_secs\":{},\"idle_vram_mb\":{}}}",
                    json_escape(&plan.model_name),
                    plan.model_size_mb,
                    plan.fits(),
                    plan.primary_tier.as_str(),
                    plan.tier0_vram_mb,
                    plan.tier1_ram_mb,
                    plan.tier2_nvme_mb,
                    plan.tier3_rpc_mb,
                    plan.unplaced_mb,
                    plan.rtd3_idle_timeout_secs,
                    plan.idle_vram_mb,
                ))
            }
            "headless_redact_crash_report" => {
                let component = extract_json_string(args_json, "component")
                    .unwrap_or_else(|| "osmund-headless".into());
                let raw_log = extract_json_string(args_json, "raw_log")
                    .ok_or_else(|| "missing required string field 'raw_log'".to_string())?;
                let report = RedactedCrashReport::from_raw(OsKind::Headless, component, &raw_log);
                Ok(format!(
                    "{{\"os\":\"{}\",\"component\":\"{}\",\"sanitized_excerpt\":\"{}\"}}",
                    report.os,
                    json_escape(&report.component),
                    json_escape(&report.sanitized_excerpt)
                ))
            }
            other => Err(format!("unknown headless MCP tool: '{other}'")),
        }
    }
}

fn tool_description(name: &str) -> &'static str {
    match name {
        "headless_state" | "obuntu_state" => {
            "Inspect OSmund Headless node health, RAM budget, Tailscale, and active leases."
        }
        "headless_security_audit" | "obuntu_security_audit" => {
            "Run Cyber Essentials Plus v3.3.1 audit across all 5 controls."
        }
        "headless_doctor_diagnose" | "obuntu_system_health" => {
            "Run osmund-doctor-core probes for RAM, GUI/telemetry, network, sandbox, and tuning."
        }
        "headless_doctor_fix" => {
            "Apply or dry-run safe auto-repairs for fixable headless doctor findings."
        }
        "headless_doctor_playbooks" => {
            "Propose deterministic approval-hash-gated repair playbooks for failed units or stale runtime files."
        }
        "headless_sandbox_plan" => "Generate a shell-free Bubblewrap (bwrap) sandbox command plan.",
        "headless_session_allocate" => {
            "Allocate an isolated per-agent Wayland display, CDP loopback port, and workspace."
        }
        "headless_session_browser_plan" => {
            "Generate headless Wayland virtual output and loopback-only Chromium/Brave CDP launch specs."
        }
        "headless_snapshots_list" | "obuntu_snapshots_list" => {
            "List Btrfs rollback snapshots on this headless node."
        }
        "headless_snapshot_create" => "Create a labelled Btrfs rollback snapshot.",
        "headless_reboot_status" => {
            "Evaluate deferred-restart self-healing policy against active agent leases."
        }
        "headless_boot_verify" => {
            "Evaluate GRUB boot-health rollback state and verify core headless services."
        }
        "headless_llm_plan" | "obuntu_llm_plan" => {
            "Compute a 4-tier VRAM/RAM/NVMe/Tailscale-RPC LLM split plan sleeping at 0% idle."
        }
        "headless_redact_crash_report" => {
            "Redact secrets and PII from raw crash logs before export."
        }
        _ => "OSmund Headless tool",
    }
}

/// Appends JSON-escaped text directly into `out` via single-pass ASCII byte scanning
/// (safe for UTF-8 because all JSON-escaped bytes are `< 0x80` and never appear inside
/// multi-byte UTF-8 continuation sequences).
#[inline]
pub fn push_json_escaped(out: &mut String, input: &str) {
    let bytes = input.as_bytes();
    let mut last = 0;
    for (idx, &b) in bytes.iter().enumerate() {
        let esc = match b {
            b'"' => Some("\\\""),
            b'\\' => Some("\\\\"),
            b'\n' => Some("\\n"),
            b'\r' => Some("\\r"),
            b'\t' => Some("\\t"),
            0x00..=0x1f => {
                if idx > last {
                    out.push_str(&input[last..idx]);
                }
                let _ = write!(out, "\\u{:04x}", b);
                last = idx + 1;
                continue;
            }
            _ => None,
        };
        if let Some(seq) = esc {
            if idx > last {
                out.push_str(&input[last..idx]);
            }
            out.push_str(seq);
            last = idx + 1;
        }
    }
    if last < bytes.len() {
        out.push_str(&input[last..]);
    }
}

/// Escapes a string safely for inclusion inside a JSON string literal.
pub fn json_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    push_json_escaped(&mut out, input);
    out
}

/// Zero-allocation scanner finding `"key"` followed by `:` and returning the slice after `:`.
#[inline]
fn find_json_field_value<'a>(json: &'a str, key: &str) -> Option<&'a str> {
    let bytes = json.as_bytes();
    let kbytes = key.as_bytes();
    let klen = kbytes.len();
    let mut i = 0;
    while i + klen + 2 < bytes.len() {
        if bytes[i] == b'"' && &bytes[i + 1..i + 1 + klen] == kbytes && bytes[i + 1 + klen] == b'"'
        {
            let rest = json[i + klen + 2..].trim_start();
            if let Some(after_colon) = rest.strip_prefix(':') {
                return Some(after_colon.trim_start());
            }
        }
        i += 1;
    }
    None
}

/// Lightweight, panic-free, zero-needle-allocation extractor for a JSON string value by key name.
pub fn extract_json_string(json: &str, key: &str) -> Option<String> {
    let val_part = find_json_field_value(json, key)?;
    let str_body = val_part.strip_prefix('"')?;
    parse_json_string_literal(str_body)
}

/// Lightweight, panic-free, zero-needle-allocation extractor for an unsigned integer JSON field.
pub fn extract_json_u64(json: &str, key: &str) -> Option<u64> {
    let val_part = find_json_field_value(json, key)?;
    let end = val_part.bytes().take_while(|b| b.is_ascii_digit()).count();
    if end == 0 {
        None
    } else {
        val_part[..end].parse::<u64>().ok()
    }
}

fn parse_json_string_literal(body: &str) -> Option<String> {
    let mut out = String::new();
    let mut chars = body.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '"' => return Some(out),
            '\\' => match chars.next()? {
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                '/' => out.push('/'),
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                other => out.push(other),
            },
            c => out.push(c),
        }
    }
    None
}

/// Zero-allocation bitmask check equivalent to `AuditReport::is_complete_ce_plus_pass`.
#[inline]
fn is_complete_ce_plus_pass_fast(report: &AuditReport) -> bool {
    if report.standard != CE_PLUS_STANDARD || report.findings.len() != 5 {
        return false;
    }
    let mut mask: u8 = 0;
    for f in &report.findings {
        if f.status != ControlStatus::Pass || f.evidence.trim().is_empty() {
            return false;
        }
        let bit = match f.control {
            CePlusControl::Firewall => 1u8 << 0,
            CePlusControl::DiskEncryption => 1u8 << 1,
            CePlusControl::SecurityUpdates => 1u8 << 2,
            CePlusControl::ZeroTelemetry => 1u8 << 3,
            CePlusControl::LeastPrivilegeSandbox => 1u8 << 4,
        };
        if (mask & bit) != 0 {
            return false;
        }
        mask |= bit;
    }
    mask == 0b1_1111
}

#[inline]
const fn control_name(c: CePlusControl) -> &'static str {
    match c {
        CePlusControl::Firewall => "Firewall",
        CePlusControl::DiskEncryption => "DiskEncryption",
        CePlusControl::SecurityUpdates => "SecurityUpdates",
        CePlusControl::ZeroTelemetry => "ZeroTelemetry",
        CePlusControl::LeastPrivilegeSandbox => "LeastPrivilegeSandbox",
    }
}

#[inline]
const fn status_name(s: ControlStatus) -> &'static str {
    match s {
        ControlStatus::Pass => "Pass",
        ControlStatus::Warn => "Warn",
        ControlStatus::Fail => "Fail",
    }
}

/// Zero-allocation borrowed extractor when the JSON string contains no backslash escapes.
#[inline]
fn extract_json_str_cow<'a>(json: &'a str, key: &str) -> Option<Cow<'a, str>> {
    let val_part = find_json_field_value(json, key)?;
    let body = val_part.strip_prefix('"')?;
    for (idx, b) in body.bytes().enumerate() {
        if b == b'"' {
            return Some(Cow::Borrowed(&body[..idx]));
        }
        if b == b'\\' {
            return parse_json_string_literal(body).map(Cow::Owned);
        }
    }
    None
}

#[inline]
fn extract_json_id_cow(json: &str) -> Cow<'_, str> {
    let Some(rest) = find_json_field_value(json, "id") else {
        return Cow::Borrowed("null");
    };
    if let Some(body) = rest.strip_prefix('"') {
        for (idx, b) in body.bytes().enumerate() {
            if b == b'"' {
                return Cow::Borrowed(&rest[..=idx + 1]);
            }
            if b == b'\\' {
                if let Some(val) = parse_json_string_literal(body) {
                    return Cow::Owned(format!("\"{}\"", json_escape(&val)));
                }
                return Cow::Borrowed("null");
            }
        }
        return Cow::Borrowed("null");
    }
    let end = rest
        .bytes()
        .take_while(|b| b.is_ascii_digit() || *b == b'-')
        .count();
    if end == 0 {
        Cow::Borrowed("null")
    } else {
        Cow::Borrowed(&rest[..end])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp_server_lists_and_invokes_headless_and_compat_tools() {
        let node = HeadlessNode::new("agent-lon-01", 275);
        let mcp = HeadlessMcpServer::new(node, 10_000);
        assert_eq!(mcp.server_name(), "osmund-headless");
        assert!(mcp.tool_names().contains(&"headless_security_audit"));
        assert!(mcp.tool_names().contains(&"obuntu_security_audit"));
        assert!(mcp.tool_names().contains(&"headless_llm_plan"));

        let state = mcp.call_tool("headless_state", "{}").unwrap();
        assert!(state.contains("\"hostname\":\"agent-lon-01\""));
        assert!(state.contains("\"idle_ram_mb\":275"));

        let audit = mcp.call_tool("obuntu_security_audit", "{}").unwrap();
        assert!(audit.contains("\"complete_ce_plus_pass\":true"));

        let llm = mcp
            .call_tool(
                "headless_llm_plan",
                "{\"model\":\"qwen-7b\",\"size_mb\":4000}",
            )
            .unwrap();
        assert!(llm.contains("\"fits\":true"));
        assert!(llm.contains("\"idle_vram_mb\":0"));

        let browser = mcp
            .call_tool(
                "headless_session_browser_plan",
                "{\"agent_id\":\"worker-7\",\"binary\":\"chromium\"}",
            )
            .unwrap();
        assert!(browser.contains("wayland-osmund-worker-7"));
        assert!(browser.contains("http://127.0.0.1:19222"));

        let redacted = mcp
            .call_tool(
                "headless_redact_crash_report",
                "{\"component\":\"worker\",\"raw_log\":\"alice@osmund.uk leaked ghp_123456\"}",
            )
            .unwrap();
        assert!(!redacted.contains("alice@osmund.uk"));
        assert!(!redacted.contains("ghp_123456"));
    }

    #[test]
    fn jsonrpc_stdio_negotiates_protocol_version_and_dispatches_calls() {
        let mcp = HeadlessMcpServer::new(HeadlessNode::new("agent-uk-02", 290), 10_000);

        let init = mcp.handle_jsonrpc_line(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}"#,
        );
        assert!(init.contains("\"protocolVersion\":\"2025-06-18\""));

        let list =
            mcp.handle_jsonrpc_line(r#"{"jsonrpc":"2.0","id":"req-2","method":"tools/list"}"#);
        assert!(list.contains("\"id\":\"req-2\""));
        assert!(list.contains("headless_doctor_playbooks"));

        let call = mcp.handle_jsonrpc_line(
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"headless_boot_verify","arguments":{}}}"#,
        );
        assert!(call.contains("\"isError\":false"));
        assert!(call.contains("healthy"));
    }
}
