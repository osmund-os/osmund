//! Local `osmund-mcp` server (`HeadlessMcpServer`) and zero-dependency JSON-RPC 2.0 stdio bridge.
//!
//! Implements `osmund_mcp::McpToolProvider` so autonomous agents can query headless health,
//! CE+ v3.3.1 security audits, `osmund-doctor` diagnostics/repairs, Bubblewrap sandbox plans,
//! isolated per-agent virtual sessions, Btrfs snapshots, deferred-reboot status, and PII-redacted
//! crash reports directly over local MCP.

use std::sync::Mutex;

use osmund_core::{OsAdapter, OsKind, SecurityAuditor};
use osmund_doctor_core::RedactedCrashReport;
use osmund_mcp::McpToolProvider;

use crate::lifecycle::{evaluate_reboot_policy, RebootDecision};
use crate::sandbox::{
    build_bwrap_plan, SandboxConfig, SandboxNetworkMode, VirtualSessionAllocator,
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
        let id_raw = extract_json_id(trimmed).unwrap_or_else(|| "null".into());
        let Some(method) = extract_json_string(trimmed, "method") else {
            return format!(
                "{{\"jsonrpc\":\"2.0\",\"id\":{id_raw},\"error\":{{\"code\":-32600,\"message\":\"missing method\"}}}}"
            );
        };

        match method.as_str() {
            "initialize" => format!(
                "{{\"jsonrpc\":\"2.0\",\"id\":{id_raw},\"result\":{{\"protocolVersion\":\"2024-11-05\",\"serverInfo\":{{\"name\":\"{}\",\"version\":\"{}\"}},\"capabilities\":{{\"tools\":{{}}}}}}}}",
                json_escape(self.server_name()),
                env!("CARGO_PKG_VERSION")
            ),
            "ping" => format!("{{\"jsonrpc\":\"2.0\",\"id\":{id_raw},\"result\":{{}}}}"),
            "tools/list" => {
                let items: Vec<String> = self
                    .tool_names()
                    .into_iter()
                    .map(|name| {
                        format!(
                            "{{\"name\":\"{}\",\"description\":\"{}\"}}",
                            json_escape(name),
                            json_escape(tool_description(name))
                        )
                    })
                    .collect();
                format!(
                    "{{\"jsonrpc\":\"2.0\",\"id\":{id_raw},\"result\":{{\"tools\":[{}]}}}}",
                    items.join(",")
                )
            }
            "tools/call" => {
                let Some(tool_name) = extract_json_string(trimmed, "name") else {
                    return format!(
                        "{{\"jsonrpc\":\"2.0\",\"id\":{id_raw},\"error\":{{\"code\":-32602,\"message\":\"missing tool name\"}}}}"
                    );
                };
                match self.call_tool(&tool_name, trimmed) {
                    Ok(payload) => format!(
                        "{{\"jsonrpc\":\"2.0\",\"id\":{id_raw},\"result\":{{\"content\":[{{\"type\":\"text\",\"text\":\"{}\"}}],\"isError\":false}}}}",
                        json_escape(&payload)
                    ),
                    Err(err) => format!(
                        "{{\"jsonrpc\":\"2.0\",\"id\":{id_raw},\"result\":{{\"content\":[{{\"type\":\"text\",\"text\":\"{}\"}}],\"isError\":true}}}}",
                        json_escape(&err)
                    ),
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
            "headless_sandbox_plan",
            "headless_session_allocate",
            "headless_snapshots_list",
            "headless_snapshot_create",
            "headless_reboot_status",
            "headless_redact_crash_report",
        ]
    }

    fn call_tool(&self, name: &str, args_json: &str) -> Result<String, String> {
        match name {
            "headless_state" => {
                let snap = self.node.health_snapshot()?;
                let st = self.node.state();
                Ok(format!(
                    "{{\"os\":\"{}\",\"hostname\":\"{}\",\"os_version\":\"{}\",\"arch\":\"{}\",\"idle_ram_mb\":{},\"total_ram_mb\":{},\"telemetry_disabled\":{},\"tailscale_connected\":{},\"bwrap_available\":{},\"active_leases\":{}}}",
                    snap.os,
                    json_escape(&snap.hostname),
                    json_escape(&st.os_version),
                    json_escape(&st.arch),
                    snap.idle_ram_mb,
                    st.total_ram_mb,
                    snap.telemetry_disabled,
                    st.tailscale_connected,
                    st.bwrap_available,
                    st.active_leases.len(),
                ))
            }
            "headless_security_audit" => {
                let report = self.node.audit_ce_plus()?;
                let findings: Vec<String> = report
                    .findings
                    .iter()
                    .map(|f| {
                        format!(
                            "{{\"control\":\"{:?}\",\"status\":\"{:?}\",\"evidence\":\"{}\"}}",
                            f.control,
                            f.status,
                            json_escape(&f.evidence)
                        )
                    })
                    .collect();
                Ok(format!(
                    "{{\"os\":\"{}\",\"standard\":\"{}\",\"passed\":{},\"findings\":[{}]}}",
                    report.os,
                    json_escape(report.standard),
                    report.passed(),
                    findings.join(",")
                ))
            }
            "headless_doctor_diagnose" => {
                let engine = self.node.doctor_engine(self.now_unix, true);
                let findings = engine.diagnose();
                let items: Vec<String> = findings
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
            "headless_sandbox_plan" => {
                let agent_id =
                    extract_json_string(args_json, "agent_id").unwrap_or_else(|| "agent-01".into());
                let workspace = extract_json_string(args_json, "workspace")
                    .unwrap_or_else(|| format!("/var/lib/osmund-agents/{agent_id}/workspace"));
                let cmd_str = extract_json_string(args_json, "command")
                    .unwrap_or_else(|| "sh -c true".into());
                let command: Vec<String> =
                    cmd_str.split_whitespace().map(|s| s.to_string()).collect();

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
                    "{{\"agent_id\":\"{}\",\"wayland_display\":\"{}\",\"cdp_port\":{},\"cdp_bind_addr\":\"{}\",\"xdg_runtime_dir\":\"{}\",\"workspace_dir\":\"{}\",\"browser_profile_dir\":\"{}\"}}",
                    json_escape(&session.agent_id),
                    json_escape(&session.wayland_display),
                    session.cdp_port,
                    json_escape(&session.cdp_bind_addr),
                    json_escape(&session.xdg_runtime_dir),
                    json_escape(&session.workspace_dir),
                    json_escape(&session.browser_profile_dir),
                ))
            }
            "headless_snapshots_list" => {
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
        "headless_state" => {
            "Inspect OSmund Headless node health, RAM budget, Tailscale, and active leases."
        }
        "headless_security_audit" => {
            "Run Cyber Essentials Plus v3.3.1 audit across all 5 controls."
        }
        "headless_doctor_diagnose" => {
            "Run osmund-doctor-core probes for RAM, GUI/telemetry, network, sandbox, and tuning."
        }
        "headless_doctor_fix" => {
            "Apply or dry-run safe auto-repairs for fixable headless doctor findings."
        }
        "headless_sandbox_plan" => "Generate a shell-free Bubblewrap (bwrap) sandbox command plan.",
        "headless_session_allocate" => {
            "Allocate an isolated per-agent Wayland display, CDP loopback port, and workspace."
        }
        "headless_snapshots_list" => "List Btrfs rollback snapshots on this headless node.",
        "headless_snapshot_create" => "Create a labelled Btrfs rollback snapshot.",
        "headless_reboot_status" => {
            "Evaluate deferred-restart self-healing policy against active agent leases."
        }
        "headless_redact_crash_report" => {
            "Redact secrets and PII from raw crash logs before export."
        }
        _ => "OSmund Headless tool",
    }
}

/// Escapes a string safely for inclusion inside a JSON string literal.
pub fn json_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

/// Lightweight, panic-free extractor for a JSON string value by key name.
pub fn extract_json_string(json: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    let mut search_from = 0;
    while let Some(rel) = json[search_from..].find(&needle) {
        let after_key = search_from + rel + needle.len();
        let rest = json[after_key..].trim_start();
        if let Some(after_colon) = rest.strip_prefix(':') {
            let val_part = after_colon.trim_start();
            if let Some(str_body) = val_part.strip_prefix('"') {
                return parse_json_string_literal(str_body);
            }
        }
        search_from = after_key;
    }
    None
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

fn extract_json_id(json: &str) -> Option<String> {
    let needle = "\"id\"";
    let pos = json.find(needle)?;
    let rest = json[pos + needle.len()..]
        .trim_start()
        .strip_prefix(':')?
        .trim_start();
    if let Some(s) = rest.strip_prefix('"') {
        let val = parse_json_string_literal(s)?;
        return Some(format!("\"{}\"", json_escape(&val)));
    }
    let token: String = rest
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '-')
        .collect();
    if token.is_empty() {
        None
    } else {
        Some(token)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp_server_lists_and_invokes_headless_tools() {
        let node = HeadlessNode::new("agent-lon-01", 275);
        let mcp = HeadlessMcpServer::new(node, 10_000);
        assert_eq!(mcp.server_name(), "osmund-headless");
        assert!(mcp.tool_names().contains(&"headless_security_audit"));

        let state = mcp.call_tool("headless_state", "{}").unwrap();
        assert!(state.contains("\"hostname\":\"agent-lon-01\""));
        assert!(state.contains("\"idle_ram_mb\":275"));

        let audit = mcp.call_tool("headless_security_audit", "{}").unwrap();
        assert!(audit.contains("\"passed\":true"));

        let session = mcp
            .call_tool("headless_session_allocate", "{\"agent_id\":\"worker-7\"}")
            .unwrap();
        assert!(session.contains("wayland-osmund-worker-7"));
        assert!(session.contains("127.0.0.1:19222"));

        let redacted = mcp
            .call_tool(
                "headless_redact_crash_report",
                "{\"component\":\"worker\",\"raw_log\":\"alice@osmund.uk leaked ghp_123456\"}",
            )
            .unwrap();
        assert!(!redacted.contains("alice@osmund.uk"));
        assert!(!redacted.contains("ghp_123456"));
        assert!(redacted.contains("<REDACTED_EMAIL>"));
        assert!(redacted.contains("<REDACTED_SECRET>"));
    }

    #[test]
    fn jsonrpc_stdio_handles_initialize_list_and_call() {
        let mcp = HeadlessMcpServer::new(HeadlessNode::new("agent-uk-02", 290), 10_000);

        let init = mcp.handle_jsonrpc_line(r#"{"jsonrpc":"2.0","id":1,"method":"initialize"}"#);
        assert!(init.contains("\"id\":1"));
        assert!(init.contains("osmund-headless"));

        let list =
            mcp.handle_jsonrpc_line(r#"{"jsonrpc":"2.0","id":"req-2","method":"tools/list"}"#);
        assert!(list.contains("\"id\":\"req-2\""));
        assert!(list.contains("headless_doctor_diagnose"));

        let call = mcp.handle_jsonrpc_line(
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"headless_reboot_status","arguments":{}}}"#,
        );
        assert!(call.contains("\"isError\":false"));
        assert!(call.contains("no reboot pending"));
    }
}
