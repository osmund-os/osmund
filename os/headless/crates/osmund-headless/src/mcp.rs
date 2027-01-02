//! Local `osmund-mcp` server (`HeadlessMcpServer`) and zero-dependency JSON-RPC 2.0 stdio bridge.
//!
//! Implements `osmund_mcp::McpToolProvider` with:
//! - Strict RFC-8259 JSON parsing via `osmund_doctor_core::json::parse_json` (immune to string-smuggling)
//! - Full MCP protocol negotiation across `osmund_mcp::SUPPORTED_PROTOCOL_VERSIONS`
//! - Native `headless_*` tools PLUS `osmund-local` / `obuntu-local` compatibility aliases
//! - PII redaction via `osmund_core::{redact_pii, HealthSnapshot::redacted}`
//! - 4-tier 0%-idle LLM planning, approval-hash-gated doctor playbooks, and virtual session browser plans

use std::fmt::Write as _;
use std::sync::Mutex;

use osmund_core::{
    audit_pqc_posture, AuditReport, CePlusControl, ControlStatus, OsAdapter, OsKind,
    SecurityAuditor, CE_PLUS_STANDARD,
};
use osmund_doctor_core::json::{parse_json, JsonObject, JsonValue};
use osmund_doctor_core::RedactedCrashReport;
use osmund_mcp::semantic::OSMUND_UI_TOOLS;
use osmund_mcp::{
    is_supported_protocol_version, McpJsonRpcServer, McpToolProvider, SafetyPolicy,
    SUPPORTED_PROTOCOL_VERSIONS,
};

use crate::agent_desktop::{build_dev_desktop_plan, DevDesktopConfig};
use crate::browser::{extract_web_page, BrowserContextPool, DEFAULT_BROWSER_POOL_CAPACITY};
use crate::btrfs::{evaluate_boot_health, BootRollbackDecision};
use crate::doctor::propose_headless_playbooks;
use crate::egress::{validate_egress_static, EgressPolicy};
use crate::lifecycle::{evaluate_reboot_policy, RebootDecision};
use crate::llm::compute_four_tier_plan;
use crate::sandbox::{
    build_bwrap_plan, build_isolated_browser_plan, build_virtual_wayland_plan, SandboxConfig,
    SandboxNetworkMode, VirtualSessionAllocator,
};
use crate::semantic::{
    new_system_semantic_provider, HeadlessSemanticBackend, SystemSemanticMcpProvider,
};
use crate::HeadlessNode;

/// Local MCP tool provider exposing OSmund Headless OS tools + all 13 canonical Zero-Vision
/// Semantic UI `ui_*` tools (`osmund_mcp::semantic::SemanticUiBackend`) with zero external deps.
pub struct HeadlessMcpServer {
    node: HeadlessNode,
    sessions: Mutex<VirtualSessionAllocator>,
    browser_pool: Mutex<BrowserContextPool>,
    semantic: Mutex<SystemSemanticMcpProvider>,
    now_unix: u64,
}

impl HeadlessMcpServer {
    pub fn new(node: HeadlessNode, now_unix: u64) -> Self {
        let policy = SafetyPolicy::default()
            .with_grace_ms(0)
            .with_idle_rearm_secs(3600);
        let provider =
            new_system_semantic_provider("default", policy.clone()).unwrap_or_else(|_| {
                osmund_mcp::semantic::new_semantic_mcp_provider(
                    HeadlessSemanticBackend::new_default(),
                    policy,
                )
            });
        provider.arm_at(osmund_mcp::semantic::system_unix_secs());
        let browser_pool =
            BrowserContextPool::new("http://127.0.0.1:19222", DEFAULT_BROWSER_POOL_CAPACITY)
                .unwrap_or_else(|_| unreachable!());
        Self {
            node,
            sessions: Mutex::new(VirtualSessionAllocator::new()),
            browser_pool: Mutex::new(browser_pool),
            semantic: Mutex::new(provider),
            now_unix,
        }
    }

    /// Wraps this provider in the shared zero-`dyn` `osmund_mcp::McpJsonRpcServer`
    /// supporting both NDJSON and LSP `Content-Length` framing, 4 MiB DoS cap, and
    /// MCP 2025-06-18 tool annotations.
    pub fn into_jsonrpc_server(self) -> McpJsonRpcServer<Self> {
        McpJsonRpcServer::new(self).with_server_version(env!("CARGO_PKG_VERSION"))
    }

    /// Processes a single JSON-RPC 2.0 request line (for `osmund-headless mcp-stdio`)
    /// using the strict RFC-8259 parser from `osmund-doctor-core`.
    pub fn handle_jsonrpc_line(&self, line: &str) -> String {
        let trimmed = line.trim();
        let Ok(JsonValue::Object(req)) = parse_json(trimmed) else {
            return "{\"jsonrpc\":\"2.0\",\"id\":null,\"error\":{\"code\":-32700,\"message\":\"parse error: expected JSON object\"}}".into();
        };

        let id_raw = format_json_id(req.get("id"));
        let Some(method) = req.get_str("method") else {
            return format!(
                "{{\"jsonrpc\":\"2.0\",\"id\":{id_raw},\"error\":{{\"code\":-32600,\"message\":\"missing method\"}}}}"
            );
        };

        let params = req.get_object("params");

        match method {
            "initialize" => {
                let negotiated = params
                    .and_then(|p| p.get_str("protocolVersion"))
                    .filter(|v| is_supported_protocol_version(v))
                    .unwrap_or_else(|| {
                        SUPPORTED_PROTOCOL_VERSIONS
                            .last()
                            .copied()
                            .unwrap_or("2024-11-05")
                    });
                format!(
                    "{{\"jsonrpc\":\"2.0\",\"id\":{id_raw},\"result\":{{\"protocolVersion\":\"{}\",\"serverInfo\":{{\"name\":\"{}\",\"version\":\"{}\"}},\"capabilities\":{{\"tools\":{{}}}}}}}}",
                    json_escape(negotiated),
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
                let Some(tool_name) = params.and_then(|p| p.get_str("name")) else {
                    return format!(
                        "{{\"jsonrpc\":\"2.0\",\"id\":{id_raw},\"error\":{{\"code\":-32602,\"message\":\"missing params.name\"}}}}"
                    );
                };
                let empty_args = JsonObject::new();
                let args_obj = params
                    .and_then(|p| p.get_object("arguments"))
                    .unwrap_or(&empty_args);
                match self.call_tool_object(tool_name, args_obj) {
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

    fn call_tool_object(&self, name: &str, args: &JsonObject) -> Result<String, String> {
        match name {
            "headless_state" | "obuntu_state" => {
                let snap = self.node.health_snapshot()?.redacted();
                let st = self.node.state();
                let charter_ok = self.node.trust_posture().is_charter_compliant();
                Ok(format!(
                    "{{\"os\":\"{}\",\"hostname\":\"{}\",\"os_version\":\"{}\",\"arch\":\"{}\",\"idle_ram_mb\":{},\"total_ram_mb\":{},\"disk_usage_percent\":{},\"telemetry_disabled\":{},\"tailscale_connected\":{},\"bwrap_available\":{},\"charter_compliant\":{},\"active_leases\":{}}}",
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
                    charter_ok,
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
                let runner = self.node.static_doctor(self.now_unix, true);
                let findings = runner.diagnose();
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
                let dry_run = !args.get_bool("apply").unwrap_or(false);
                let runner = self.node.static_doctor(self.now_unix, dry_run);
                let findings = runner.diagnose();
                let outcomes = runner.repair_all(&findings);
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
                let agent_id = args.get_str("agent_id").unwrap_or("agent-01").to_string();
                let workspace = args
                    .get_str("workspace")
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("/var/lib/osmund-agents/{agent_id}/workspace"));
                let cmd_str = args.get_str("command").unwrap_or("sh -c true");
                let command: Vec<String> = cmd_str.split_whitespace().map(str::to_string).collect();

                let mut cfg = SandboxConfig::minimal(agent_id, workspace, command);
                if args.get_bool("allow_net").unwrap_or(false) {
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
                let agent_id = args
                    .get_str("agent_id")
                    .ok_or_else(|| "missing required string field 'agent_id'".to_string())?;
                let mut guard = self
                    .sessions
                    .lock()
                    .map_err(|_| "session allocator mutex poisoned".to_string())?;
                let session = guard.allocate(agent_id)?;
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
                let agent_id = args
                    .get_str("agent_id")
                    .ok_or_else(|| "missing required string field 'agent_id'".to_string())?;
                let binary = args.get_str("binary").unwrap_or("chromium");
                let mut guard = self
                    .sessions
                    .lock()
                    .map_err(|_| "session allocator mutex poisoned".to_string())?;
                let session = guard.allocate(agent_id)?;
                let wl = build_virtual_wayland_plan(&session, 1920, 1080);
                let browser = build_isolated_browser_plan(&session, binary)?;
                let args_vec: Vec<String> = browser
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
                    args_vec.join(","),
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
                let desc = args.get_str("description").unwrap_or("manual-mcp-snapshot");
                let snap = self.node.create_snapshot(desc)?;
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
                let model = args.get_str("model").unwrap_or("osmund-local-coder-7b-q4");
                let size_mb = args
                    .get("size_mb")
                    .and_then(JsonValue::as_u64)
                    .unwrap_or(4_500);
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
                let component = args.get_str("component").unwrap_or("osmund-headless");
                let raw_log = args
                    .get_str("raw_log")
                    .ok_or_else(|| "missing required string field 'raw_log'".to_string())?;
                let report = RedactedCrashReport::from_raw(OsKind::Headless, component, raw_log);
                Ok(format!(
                    "{{\"os\":\"{}\",\"component\":\"{}\",\"sanitized_excerpt\":\"{}\"}}",
                    report.os,
                    json_escape(&report.component),
                    json_escape(&report.sanitized_excerpt)
                ))
            }
            "headless_web_extract" => {
                let url = args.get_str("url").unwrap_or("about:blank");
                let html = args
                    .get_str("html")
                    .ok_or_else(|| "missing required 'html' argument".to_string())?;
                Ok(extract_web_page(url, html).to_json())
            }
            "headless_egress_check" => {
                let url = args
                    .get_str("url")
                    .ok_or_else(|| "missing required 'url' argument".to_string())?;
                let mut policy = EgressPolicy::default();
                if let Some(allow) = args.get_str("allow_domain") {
                    policy.allowed_domains.push(allow.to_string());
                }
                Ok(validate_egress_static(url, &policy).to_json())
            }
            "headless_browser_pool" => {
                let action = args.get_str("action").unwrap_or("status");
                let mut pool = self
                    .browser_pool
                    .lock()
                    .map_err(|_| "browser context pool lock poisoned".to_string())?;
                match action {
                    "acquire" => {
                        let agent_id = args.get_str("agent_id").unwrap_or("agent-01");
                        let ctx = pool.acquire(agent_id, self.now_unix)?;
                        Ok(format!(
                            "{{\"agent_id\":\"{}\",\"context_id\":\"{}\",\"cdp_endpoint\":\"{}\",\"incognito\":{},\"est_ram_mb\":{}}}",
                            json_escape(&ctx.agent_id),
                            json_escape(&ctx.context_id),
                            json_escape(&ctx.cdp_endpoint),
                            ctx.incognito,
                            ctx.est_ram_mb
                        ))
                    }
                    "release" => {
                        let agent_id = args.get_str("agent_id").unwrap_or("agent-01");
                        let released = pool.release(agent_id).is_some();
                        Ok(format!(
                            "{{\"agent_id\":\"{}\",\"released\":{},\"active_contexts\":{}}}",
                            json_escape(agent_id),
                            released,
                            pool.active_count()
                        ))
                    }
                    _ => Ok(pool.to_status_json()),
                }
            }
            "headless_pqc_posture" => Ok(audit_pqc_posture(&self.node)?.to_json()),
            "headless_pqc_verify_manifest" => {
                let manifest = args
                    .get_str("manifest")
                    .ok_or_else(|| "missing required string field 'manifest'".to_string())?;
                match osmund_core::validate_pqc_update_manifest(manifest) {
                    Ok(alg) => Ok(format!(
                        "{{\"valid\":true,\"algorithm\":\"{}\",\"fips_standard\":\"{}\"}}",
                        alg.as_str(),
                        alg.fips_standard()
                    )),
                    Err(reason) => Ok(format!(
                        "{{\"valid\":false,\"error\":\"{}\"}}",
                        json_escape(&reason)
                    )),
                }
            }
            "headless_dev_desktop" => {
                let agent_id = args.get_str("agent_id").unwrap_or("agent-dev-01");
                let workspace = args
                    .get_str("workspace_dir")
                    .unwrap_or("/var/lib/osmund-agents/agent-dev-01/workspace");
                let cmd_str = args.get_str("command").unwrap_or("bash -l");
                let cmd: Vec<String> = cmd_str.split_whitespace().map(str::to_string).collect();
                let mut cfg = DevDesktopConfig::minimal(agent_id, workspace, cmd);
                if let Some(domain) = args.get_str("allow_domain") {
                    cfg.allow_domains.push(domain.to_string());
                }
                Ok(build_dev_desktop_plan(&cfg)?.to_json())
            }
            other => Err(format!("unknown headless MCP tool: '{other}'")),
        }
    }
}

impl McpToolProvider for HeadlessMcpServer {
    fn server_name(&self) -> &'static str {
        "osmund-headless"
    }

    fn tool_names(&self) -> Vec<&'static str> {
        let mut names = vec![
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
            "headless_web_extract",
            "headless_egress_check",
            "headless_browser_pool",
            "headless_pqc_posture",
            "headless_pqc_verify_manifest",
            "headless_dev_desktop",
            // Drop-in `osmund-local` / `obuntu-local` compatibility aliases
            "obuntu_state",
            "obuntu_system_health",
            "obuntu_security_audit",
            "obuntu_snapshots_list",
            "obuntu_llm_plan",
        ];
        names.extend_from_slice(&OSMUND_UI_TOOLS);
        names
    }

    fn call_tool(&self, name: &str, args_json: &str) -> Result<String, String> {
        if OSMUND_UI_TOOLS.contains(&name) {
            let provider = self
                .semantic
                .lock()
                .map_err(|_| "semantic MCP provider lock poisoned".to_string())?;
            return provider.call_tool(name, args_json);
        }
        let trimmed = args_json.trim();
        let parsed_obj = if trimmed.is_empty() {
            JsonObject::new()
        } else {
            match parse_json(trimmed) {
                Ok(JsonValue::Object(obj)) => obj,
                Ok(_) => return Err("tool arguments must be a JSON object".into()),
                Err(e) => return Err(format!("invalid tool arguments JSON: {e}")),
            }
        };
        self.call_tool_object(name, &parsed_obj)
    }
}

fn format_json_id(id: Option<&JsonValue>) -> String {
    match id {
        Some(JsonValue::Int(n)) => n.to_string(),
        Some(JsonValue::Str(s)) => format!("\"{}\"", json_escape(s)),
        _ => "null".into(),
    }
}

fn tool_description(name: &str) -> &'static str {
    match name {
        "headless_state" | "obuntu_state" => {
            "Inspect OSmund Headless node health, RAM budget, Tailscale, and active leases."
        }
        "headless_security_audit" | "obuntu_security_audit" => {
            "Check this node against the five Cyber Essentials controls. Not a certification."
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
        "headless_web_extract" => {
            "Extract clean Markdown, OpenGraph, JSON-LD, and SPA JS-escalation signal from raw HTML (0 vision tokens)."
        }
        "headless_egress_check" => {
            "Evaluate zero-trust SSRF & domain-allowlist policy against a target URL."
        }
        "headless_browser_pool" => {
            "Inspect, acquire, or release isolated incognito BrowserContext leases inside the shared headless browser pool."
        }
        "headless_pqc_posture" => {
            "Report ML-KEM SSH/TLS 1.3, ML-DSA artifact signing, and base console hardening posture."
        }
        "headless_pqc_verify_manifest" => {
            "Validate a FIPS-204/205 (ML-DSA / SLH-DSA) signed update manifest via osmund-core."
        }
        "headless_dev_desktop" => {
            "Render a daemon-free Bubblewrap, zero-Docker, PQC-secured isolated agent desktop workspace plan."
        }
        "ui_observe" => {
            "Observe per-agent headless virtual Wayland/GPUI/browser semantic tree (0 vision tokens, PII-redacted)."
        }
        "ui_find" => "Find semantic UI nodes by id, role, or text substring with 0 vision tokens.",
        "ui_click" => "Click/activate a semantic UI node (guarded by TakeoverGate).",
        "ui_right_click" => "Context-click a semantic UI node (guarded by TakeoverGate).",
        "ui_hover" => "Move virtual pointer over a semantic UI node (guarded by TakeoverGate).",
        "ui_type" => {
            "Type text into a semantic UI node with optional submit=true (TakeoverGate + PII redaction)."
        }
        "ui_key" => "Send a key or chord to the active virtual session (guarded by TakeoverGate).",
        "ui_scroll" => "Scroll a semantic viewport in the virtual session (guarded by TakeoverGate).",
        "ui_focus" => "Focus a semantic UI node or surface in the virtual session.",
        "ui_set_prop" => "Set a structured property on a semantic UI node (PII-redacted).",
        "ui_ipc_call" => {
            "Bridge a deterministic local UNIX-socket JSON-RPC call to osmund-wm, osmund-shell, browser, or headless GPUI."
        }
        "ui_set_layout" => {
            "Switch headless virtual session declarative layout preset (osmund-default, mac-liquid, win11, etc.)."
        }
        "ui_stop" => "Immediately abort automation and disarm TakeoverGate.",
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

/// Parses `json` as a JSON object and returns the string value for top-level `key`.
pub fn extract_json_string(json: &str, key: &str) -> Option<String> {
    let JsonValue::Object(obj) = parse_json(json).ok()? else {
        return None;
    };
    obj.get_str(key).map(str::to_string)
}

/// Parses `json` as a JSON object and returns the unsigned integer value for top-level `key`.
pub fn extract_json_u64(json: &str, key: &str) -> Option<u64> {
    let JsonValue::Object(obj) = parse_json(json).ok()? else {
        return None;
    };
    obj.get(key).and_then(JsonValue::as_u64)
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
    fn jsonrpc_stdio_negotiates_protocol_and_resists_string_smuggling() {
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

        // Malformed JSON returns JSON-RPC -32700 parse error
        let bad = mcp.handle_jsonrpc_line("{not valid json");
        assert!(bad.contains("-32700"));

        // String-smuggling resistance: "allow_net":true inside command text MUST NOT disable --unshare-net,
        // and nested "name" inside arguments MUST NOT hijack params.name.
        let smuggle = mcp.handle_jsonrpc_line(
            r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"arguments":{"command":"echo \"allow_net\":true","name":"fake-tool"},"name":"headless_sandbox_plan"}}"#,
        );
        assert!(smuggle.contains("\"isError\":false"));
        assert!(smuggle.contains("--unshare-net"));
    }
}
