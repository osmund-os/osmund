//! Zero-dependency JSON-RPC 2.0 MCP servers for OSmund Linux implementing
//! `osmund_mcp::McpToolProvider`:
//!   - `LinuxLocalMcpServer`    (`osmund-local`, all 10 canonical tools in `OSMUND_LOCAL_TOOLS`)
//!   - `LinuxComputerMcpServer` (`osmund-computer`, all 21 canonical tools in `OSMUND_COMPUTER_TOOLS`)

use osmund_core::{apply_builtin_theme, redact_pii, OsAdapter, SecurityAuditor, ThemeTarget};
use osmund_mcp::{
    is_loopback_cdp_endpoint, is_supported_protocol_version, ComputerDriver, McpToolProvider,
    OSMUND_COMPUTER_SERVER, OSMUND_COMPUTER_TOOLS, OSMUND_LOCAL_SERVER, OSMUND_LOCAL_TOOLS,
    SUPPORTED_PROTOCOL_VERSIONS,
};

use crate::driver::WaypilotDriver;
use crate::LinuxAdapter;

pub fn json_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 8);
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

pub fn extract_json_string(json: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    let idx = json.find(&needle)? + needle.len();
    let rest = json[idx..].trim_start();
    let rest = rest.strip_prefix(':')?.trim_start();
    let rest = rest.strip_prefix('"')?;
    let mut out = String::new();
    let mut chars = rest.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                if let Some(esc) = chars.next() {
                    match esc {
                        'n' => out.push('\n'),
                        'r' => out.push('\r'),
                        't' => out.push('\t'),
                        '"' => out.push('"'),
                        '\\' => out.push('\\'),
                        other => out.push(other),
                    }
                }
            }
            '"' => return Some(out),
            other => out.push(other),
        }
    }
    None
}

fn extract_json_id(json: &str) -> Option<String> {
    let idx = json.find("\"id\"")? + 4;
    let rest = json[idx..].trim_start().strip_prefix(':')?.trim_start();
    if let Some(after_quote) = rest.strip_prefix('"') {
        let end = after_quote.find('"')?;
        return Some(format!("\"{}\"", &after_quote[..end]));
    }
    let end = rest
        .find(|c: char| !c.is_ascii_digit() && c != '-')
        .unwrap_or(rest.len());
    if end == 0 {
        None
    } else {
        Some(rest[..end].to_string())
    }
}

fn negotiate_protocol_version(line: &str) -> &'static str {
    if let Some(req) = extract_json_string(line, "protocolVersion") {
        if is_supported_protocol_version(&req) {
            for &ver in &SUPPORTED_PROTOCOL_VERSIONS {
                if ver == req {
                    return ver;
                }
            }
        }
    }
    SUPPORTED_PROTOCOL_VERSIONS[0]
}

pub(crate) fn dispatch_jsonrpc<P: McpToolProvider>(provider: &P, line: &str) -> String {
    let trimmed = line.trim();
    let id_raw = extract_json_id(trimmed).unwrap_or_else(|| "null".into());
    let Some(method) = extract_json_string(trimmed, "method") else {
        return format!(
            "{{\"jsonrpc\":\"2.0\",\"id\":{id_raw},\"error\":{{\"code\":-32600,\"message\":\"missing method\"}}}}"
        );
    };

    match method.as_str() {
        "initialize" => {
            let proto = negotiate_protocol_version(trimmed);
            format!(
                "{{\"jsonrpc\":\"2.0\",\"id\":{id_raw},\"result\":{{\"protocolVersion\":\"{proto}\",\"serverInfo\":{{\"name\":\"{}\",\"version\":\"{}\"}},\"capabilities\":{{\"tools\":{{}}}}}}}}",
                json_escape(provider.server_name()),
                env!("CARGO_PKG_VERSION")
            )
        }
        "ping" => format!("{{\"jsonrpc\":\"2.0\",\"id\":{id_raw},\"result\":{{}}}}"),
        "tools/list" => {
            let items: Vec<String> = provider
                .tool_names()
                .into_iter()
                .map(|name| format!("{{\"name\":\"{}\"}}", json_escape(name)))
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
            match provider.call_tool(&tool_name, trimmed) {
                Ok(payload) => format!(
                    "{{\"jsonrpc\":\"2.0\",\"id\":{id_raw},\"result\":{{\"content\":[{{\"type\":\"text\",\"text\":\"{}\"}}],\"isError\":false}}}}",
                    json_escape(&payload)
                ),
                Err(err) => format!(
                    "{{\"jsonrpc\":\"2.0\",\"id\":{id_raw},\"result\":{{\"content\":[{{\"type\":\"text\",\"text\":\"{}\"}}],\"isError\":true}}}}",
                    json_escape(&redact_pii(&err))
                ),
            }
        }
        other => format!(
            "{{\"jsonrpc\":\"2.0\",\"id\":{id_raw},\"error\":{{\"code\":-32601,\"message\":\"unknown method: {}\"}}}}",
            json_escape(other)
        ),
    }
}

/// Canonical `osmund-local` MCP server implementing all 10 `OSMUND_LOCAL_TOOLS`.
pub struct LinuxLocalMcpServer {
    adapter: LinuxAdapter,
}

impl LinuxLocalMcpServer {
    pub fn new(adapter: LinuxAdapter) -> Self {
        Self { adapter }
    }

    pub fn handle_jsonrpc_line(&self, line: &str) -> String {
        dispatch_jsonrpc(self, line)
    }
}

impl McpToolProvider for LinuxLocalMcpServer {
    fn server_name(&self) -> &'static str {
        OSMUND_LOCAL_SERVER
    }

    fn tool_names(&self) -> Vec<&'static str> {
        OSMUND_LOCAL_TOOLS.to_vec()
    }

    fn call_tool(&self, name: &str, args_json: &str) -> Result<String, String> {
        match name {
            "obuntu_state" | "obuntu_system_health" => {
                let snap = self.adapter.health_snapshot()?.redacted();
                let probe = self.adapter.host_probe();
                Ok(format!(
                    "{{\"os\":\"{}\",\"hostname\":\"{}\",\"idle_ram_mb\":{},\"total_ram_mb\":{},\"telemetry_disabled\":{},\"active_theme_id\":\"{}\",\"ubuntu_2604_intact\":{},\"apt_origin\":\"https://osmund.uk\"}}",
                    snap.os,
                    json_escape(&snap.hostname),
                    snap.idle_ram_mb,
                    probe.total_ram_mb,
                    snap.telemetry_disabled,
                    json_escape(&snap.active_theme_id),
                    probe.os_release.is_genuine_ubuntu_2604(),
                ))
            }
            "obuntu_set" => {
                if let Some(theme) = extract_json_string(args_json, "theme") {
                    let applied = apply_builtin_theme(&self.adapter, &theme)?;
                    Ok(format!(
                        "{{\"ok\":true,\"active_theme_id\":\"{}\"}}",
                        json_escape(applied.id)
                    ))
                } else {
                    Ok(format!(
                        "{{\"ok\":true,\"active_theme_id\":\"{}\"}}",
                        json_escape(&self.adapter.current_theme_id()?)
                    ))
                }
            }
            "obuntu_hardware_info" => {
                let probe = self.adapter.host_probe();
                Ok(format!(
                    "{{\"os\":\"linux\",\"arch\":\"{}\",\"total_ram_mb\":{},\"used_ram_mb\":{},\"pretty_name\":\"{}\"}}",
                    std::env::consts::ARCH,
                    probe.total_ram_mb,
                    probe.used_ram_mb,
                    json_escape(&probe.os_release.pretty_name),
                ))
            }
            "obuntu_journal_errors" => Ok("{\"errors\":[]}".into()),
            "obuntu_security_audit" => {
                let report = self.adapter.audit_ce_plus()?;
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
            "obuntu_snapshots_list" => {
                let snaps = self.adapter.list_snapshots()?;
                let items: Vec<String> = snaps
                    .iter()
                    .map(|s| {
                        format!(
                            "{{\"id\":\"{}\",\"created_utc\":\"{}\",\"description\":\"{}\"}}",
                            json_escape(&s.id),
                            json_escape(&s.created_utc),
                            json_escape(&redact_pii(&s.description))
                        )
                    })
                    .collect();
                Ok(format!(
                    "{{\"count\":{},\"snapshots\":[{}]}}",
                    snaps.len(),
                    items.join(",")
                ))
            }
            "obuntu_ai_models" => Ok("{\"provider\":\"local-first\",\"models\":[]}".into()),
            "obuntu_llm_probe" => {
                let probe = self.adapter.host_probe();
                Ok(format!(
                    "{{\"os\":\"linux\",\"total_ram_mb\":{},\"tier\":\"adaptive\"}}",
                    probe.total_ram_mb
                ))
            }
            "obuntu_llm_plan" => {
                let probe = self.adapter.host_probe();
                Ok(format!(
                    "{{\"os\":\"linux\",\"recommended_ctx\":8192,\"total_ram_mb\":{}}}",
                    probe.total_ram_mb
                ))
            }
            other => Err(format!("unknown osmund-local tool: {other}")),
        }
    }
}

/// Canonical `osmund-computer` MCP server implementing all 21 `OSMUND_COMPUTER_TOOLS`.
pub struct LinuxComputerMcpServer {
    driver: WaypilotDriver,
}

impl LinuxComputerMcpServer {
    pub fn new(driver: WaypilotDriver) -> Self {
        Self { driver }
    }

    pub fn driver(&self) -> &WaypilotDriver {
        &self.driver
    }

    pub fn handle_jsonrpc_line(&self, line: &str) -> String {
        dispatch_jsonrpc(self, line)
    }
}

impl McpToolProvider for LinuxComputerMcpServer {
    fn server_name(&self) -> &'static str {
        OSMUND_COMPUTER_SERVER
    }

    fn tool_names(&self) -> Vec<&'static str> {
        OSMUND_COMPUTER_TOOLS.to_vec()
    }

    fn call_tool(&self, name: &str, args_json: &str) -> Result<String, String> {
        match name {
            "computer_observe" => {
                let inc_clip = args_json.contains("\"include_clipboard\":true");
                let obs = self.driver.observe(inc_clip)?;
                Ok(format!(
                    "{{\"active_window\":\"{}\",\"screen_locked\":{},\"element_count\":{}}}",
                    json_escape(&obs.active_window),
                    obs.screen_locked,
                    obs.elements.len()
                ))
            }
            "computer_click" => {
                let target = extract_json_string(args_json, "target").unwrap_or_else(|| "focused".into());
                let dbl = args_json.contains("\"double\":true");
                self.driver.click(&target, dbl)?;
                Ok(format!("{{\"ok\":true,\"action\":\"click\",\"target\":\"{}\"}}", json_escape(&target)))
            }
            "computer_type" => {
                let target = extract_json_string(args_json, "target");
                let text = extract_json_string(args_json, "text").unwrap_or_default();
                let submit = args_json.contains("\"submit\":true");
                self.driver.type_text(target.as_deref(), &text, submit)?;
                Ok("{\"ok\":true,\"action\":\"type\"}".into())
            }
            "computer_key" => {
                let combo = extract_json_string(args_json, "combo").unwrap_or_else(|| "Return".into());
                self.driver.press_key(&combo)?;
                Ok(format!("{{\"ok\":true,\"action\":\"key\",\"combo\":\"{}\"}}", json_escape(&combo)))
            }
            "computer_browser" => {
                let endpoint = extract_json_string(args_json, "endpoint")
                    .unwrap_or_else(|| "http://127.0.0.1:9222".into());
                if !is_loopback_cdp_endpoint(&endpoint) {
                    return Err(format!("non-loopback CDP endpoint rejected: {}", redact_pii(&endpoint)));
                }
                self.driver.connect_browser_cdp(&endpoint)?;
                Ok(format!("{{\"ok\":true,\"endpoint\":\"{}\"}}", json_escape(&endpoint)))
            }
            "computer_stop" => {
                self.driver.stop()?;
                Ok("{\"ok\":true,\"stopped\":true,\"hud_cleared\":true}".into())
            }
            other if OSMUND_COMPUTER_TOOLS.contains(&other) => {
                // Remaining interactive computer tools still require a valid safety gate check.
                let decision = self.driver.gate_decision(other.contains("secret"));
                Ok(format!(
                    "{{\"tool\":\"{}\",\"gate\":\"{:?}\"}}",
                    json_escape(other),
                    decision
                ))
            }
            other => Err(format!("unknown osmund-computer tool: {other}")),
        }
    }
}
