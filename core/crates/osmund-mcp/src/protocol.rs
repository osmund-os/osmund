#![forbid(unsafe_code)]
//! Zero-`dyn`, zero-dependency JSON-RPC 2.0 MCP protocol server and stdio transport shared
//! across OSmund Linux, Windows, and Headless nodes.
//!
//! Uses a single-pass zero-allocation JSON object scanner for request routing, supports both
//! newline-delimited JSON (NDJSON) and LSP-style `Content-Length` framing, negotiates protocol
//! versions from `SUPPORTED_PROTOCOL_VERSIONS`, enforces a strict 4 MiB message size cap,
//! validates tool registration before dispatch, and optionally redacts PII from tool outputs.

use crate::{
    is_supported_protocol_version, McpToolProvider, MCP_SCHEMA_VERSION,
    SUPPORTED_PROTOCOL_VERSIONS,
};
use osmund_core::{push_json_string, redact_pii_cow};
use std::borrow::Cow;
use std::io::{BufRead, Write};

/// Maximum accepted JSON-RPC payload size (4 MiB) to guard against OOM DoS.
pub const MAX_MCP_MESSAGE_BYTES: usize = 4 * 1024 * 1024;

pub const JSONRPC_PARSE_ERROR: i32 = -32700;
pub const JSONRPC_INVALID_REQUEST: i32 = -32600;
pub const JSONRPC_METHOD_NOT_FOUND: i32 = -32601;
pub const JSONRPC_INVALID_PARAMS: i32 = -32602;
pub const JSONRPC_INTERNAL_ERROR: i32 = -32603;

/// Canonical MCP 2025-06-18 tool metadata descriptor emitted in `tools/list`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct McpToolDescriptor {
    pub name: &'static str,
    pub description: &'static str,
    pub read_only: bool,
    pub destructive: bool,
    pub requires_takeover_gate: bool,
}

/// Looks up canonical MCP 2025-06-18 metadata for any registered OSmund tool.
pub fn tool_descriptor(name: &str) -> Option<McpToolDescriptor> {
    let (description, read_only, destructive, requires_takeover_gate) = match name {
        // osmund-local (10 tools)
        "obuntu_state" => ("Read current OSmund configuration and state.", true, false, false),
        "obuntu_set" => ("Update an OSmund desktop or system setting.", false, false, false),
        "obuntu_system_health" => ("Inspect RAM, CPU, thermal, and service health.", true, false, false),
        "obuntu_hardware_info" => ("Inspect CPU, GPU, NPU, RAM, and storage hardware.", true, false, false),
        "obuntu_journal_errors" => ("Read recent PII-redacted system journal errors.", true, false, false),
        "obuntu_security_audit" => ("Check security settings against the Cyber Essentials controls. Not a certification.", true, false, false),
        "obuntu_snapshots_list" => ("List whole-OS rollback snapshots.", true, false, false),
        "obuntu_ai_models" => ("List installed local AI models and VRAM footprint.", true, false, false),
        "obuntu_llm_probe" => ("Probe hardware acceleration capabilities for local LLMs.", true, false, false),
        "obuntu_llm_plan" => ("Compute 4-tier VRAM/RAM/NVMe split plan for a GGUF model.", true, false, false),
        // osmund-computer (21 tools)
        "computer_observe" => ("Observe active window and semantic UI accessibility tree.", true, false, false),
        "computer_click" => ("Click a semantic UI target (guarded by 2.5s TakeoverGate).", false, false, true),
        "computer_hover" => ("Hover pointer over a UI target (guarded by TakeoverGate).", false, false, true),
        "computer_drag" => ("Drag between UI coordinates (guarded by TakeoverGate).", false, false, true),
        "computer_scroll" => ("Scroll a UI viewport (guarded by TakeoverGate).", false, false, true),
        "computer_type" => ("Type text into a UI field (guarded by TakeoverGate).", false, false, true),
        "computer_type_secret" => ("Inject a human-submitted secret directly without LLM exposure.", false, false, true),
        "computer_key" => ("Send a keyboard shortcut or key press (guarded by TakeoverGate).", false, false, true),
        "computer_extract_text" => ("Extract on-screen text via accessibility tree or local OCR.", true, false, false),
        "computer_locate_visual" => ("Locate an element visually using local Set-of-Mark grounding.", true, false, false),
        "computer_annotate" => ("Render non-intrusive visual annotations on the HUD overlay.", true, false, false),
        "computer_focus_window" => ("Bring a desktop window to the foreground.", false, false, true),
        "computer_open_app" => ("Launch a local desktop application.", false, false, true),
        "computer_open_url" => ("Open a URL in the default browser.", false, false, true),
        "computer_browser" => ("Automate browser tabs over loopback-only 127.0.0.1 CDP.", false, false, true),
        "computer_macro" => ("Execute a deterministic multi-step desktop macro.", false, true, true),
        "computer_recipe" => ("Run a saved desktop automation recipe.", false, true, true),
        "computer_request_access" => ("Request human approval for scoped automation permissions.", false, false, false),
        "computer_request_secret" => ("Prompt the human owner to provide an opaque secret handle.", false, false, false),
        "computer_run_with_secret" => ("Run a scoped command using an opaque human-approved secret.", false, true, false),
        "computer_stop" => ("Immediately abort automation, disarm TakeoverGate, and clear HUD.", false, false, false),
        // osmund-ui (13 zero-vision semantic UI tools)
        "ui_observe" => ("Observe the live PII-redacted zero-vision semantic UI tree (0 vision tokens).", true, false, false),
        "ui_find" => ("Find semantic UI widgets by id, role, name, text, or supported action.", true, false, false),
        "ui_click" => ("Click a semantic UI widget deterministically by id (guarded by TakeoverGate).", false, false, true),
        "ui_right_click" => ("Right-click a semantic UI widget by id to open its context menu.", false, false, true),
        "ui_hover" => ("Hover a semantic UI widget by id (guarded by TakeoverGate).", false, false, true),
        "ui_type" => ("Type text into a semantic UI input by id with optional submit.", false, false, true),
        "ui_key" => ("Send a deterministic keyboard shortcut or key press to a semantic target.", false, false, true),
        "ui_scroll" => ("Scroll a semantic UI container by delta_x/delta_y.", false, false, true),
        "ui_focus" => ("Move keyboard focus to a semantic UI widget or window by id.", false, false, true),
        "ui_set_prop" => ("Set a safe semantic widget property (e.g. checked, value, expanded).", false, false, true),
        "ui_ipc_call" => ("Invoke a declared semantic IPC action on a shell or app target.", false, true, true),
        "ui_set_layout" => ("Switch active declarative desktop layout (osmund, windows-11, omarchy, ubuntu, macos).", false, false, true),
        "ui_stop" => ("Immediately abort semantic UI automation and disarm TakeoverGate.", false, false, false),
        _ => return None,
    };
    Some(McpToolDescriptor {
        name: crate::OSMUND_LOCAL_TOOLS
            .iter()
            .chain(crate::OSMUND_COMPUTER_TOOLS.iter())
            .chain(crate::OSMUND_UI_TOOLS.iter())
            .copied()
            .find(|t| *t == name)
            .unwrap_or(""),
        description,
        read_only,
        destructive,
        requires_takeover_gate,
    })
}

/// Zero-`dyn` JSON-RPC 2.0 MCP server wrapping any static `McpToolProvider`.
#[derive(Debug, Clone)]
pub struct McpJsonRpcServer<P: McpToolProvider> {
    provider: P,
    registered_tools: Vec<&'static str>,
    server_version: &'static str,
    redact_outputs: bool,
}

impl<P: McpToolProvider> McpJsonRpcServer<P> {
    #[inline]
    pub fn new(provider: P) -> Self {
        let registered_tools = provider.tool_names();
        Self {
            provider,
            registered_tools,
            server_version: MCP_SCHEMA_VERSION,
            redact_outputs: true,
        }
    }

    #[inline]
    pub fn with_server_version(mut self, version: &'static str) -> Self {
        self.server_version = version;
        self
    }

    #[inline]
    pub fn with_pii_redaction(mut self, enabled: bool) -> Self {
        self.redact_outputs = enabled;
        self
    }

    #[inline]
    pub fn provider(&self) -> &P {
        &self.provider
    }

    /// Processes a single JSON-RPC 2.0 message and returns an optional JSON response.
    /// Notifications (no `id` field, or `notifications/*`) return `None` per JSON-RPC 2.0.
    pub fn handle_message(&self, raw_json: &str) -> Option<String> {
        let trimmed = raw_json.trim();
        if trimmed.is_empty() {
            return None;
        }
        if trimmed.len() > MAX_MCP_MESSAGE_BYTES {
            return Some(jsonrpc_error(
                "null",
                JSONRPC_INVALID_REQUEST,
                "message exceeds 4 MiB limit",
            ));
        }
        if !trimmed.starts_with('{') || !trimmed.ends_with('}') {
            return Some(jsonrpc_error(
                "null",
                JSONRPC_PARSE_ERROR,
                "expected JSON object",
            ));
        }

        let (id_raw, method_raw, params_raw) = extract_request_fields(trimmed);
        let Some(method_raw) = method_raw else {
            let id = id_raw.unwrap_or("null");
            return Some(jsonrpc_error(id, JSONRPC_INVALID_REQUEST, "missing method"));
        };
        let Some(method) = parse_json_string_cow(method_raw) else {
            let id = id_raw.unwrap_or("null");
            return Some(jsonrpc_error(
                id,
                JSONRPC_INVALID_REQUEST,
                "method must be a string",
            ));
        };

        // Notifications must not receive a response.
        if id_raw.is_none() || method.starts_with("notifications/") {
            return None;
        }
        let id = id_raw.unwrap_or("null");

        match method.as_ref() {
            "initialize" => {
                let requested_ver = params_raw
                    .and_then(|p| extract_single_field(p, "protocolVersion"))
                    .and_then(parse_json_string_cow);
                let negotiated = match requested_ver.as_deref() {
                    Some(v) if is_supported_protocol_version(v) => v,
                    _ => SUPPORTED_PROTOCOL_VERSIONS[SUPPORTED_PROTOCOL_VERSIONS.len() - 1],
                };
                let mut out = String::with_capacity(224);
                push_result_prefix(&mut out, id);
                out.push_str("{\"protocolVersion\":");
                push_json_string(&mut out, negotiated);
                out.push_str(",\"capabilities\":{\"tools\":{}},\"serverInfo\":{\"name\":");
                push_json_string(&mut out, self.provider.server_name());
                out.push_str(",\"version\":");
                push_json_string(&mut out, self.server_version);
                out.push_str("}}}");
                Some(out)
            }
            "ping" => {
                let mut out = String::with_capacity(48 + id.len());
                push_result_prefix(&mut out, id);
                out.push_str("{}}");
                Some(out)
            }
            "tools/list" => {
                let mut out = String::with_capacity(self.registered_tools.len() * 192 + 64);
                push_result_prefix(&mut out, id);
                out.push_str("{\"tools\":[");
                for (idx, name) in self.registered_tools.iter().enumerate() {
                    if idx > 0 {
                        out.push(',');
                    }
                    out.push_str("{\"name\":");
                    push_json_string(&mut out, name);
                    if let Some(desc) = tool_descriptor(name) {
                        out.push_str(",\"description\":");
                        push_json_string(&mut out, desc.description);
                        out.push_str(&format!(
                            ",\"annotations\":{{\"readOnlyHint\":{},\"destructiveHint\":{}}}",
                            desc.read_only, desc.destructive
                        ));
                    }
                    out.push_str(",\"inputSchema\":{\"type\":\"object\",\"properties\":{}}}");
                }
                out.push_str("]}}");
                Some(out)
            }
            "tools/call" => {
                let Some(params) = params_raw else {
                    return Some(jsonrpc_error(id, JSONRPC_INVALID_PARAMS, "missing params"));
                };
                let (name_raw, args_raw) = extract_tool_call_fields(params);
                let Some(tool_name) = name_raw.and_then(parse_json_string_cow) else {
                    return Some(jsonrpc_error(
                        id,
                        JSONRPC_INVALID_PARAMS,
                        "missing tool name",
                    ));
                };
                if !self.registered_tools.contains(&tool_name.as_ref()) {
                    return Some(jsonrpc_error(
                        id,
                        JSONRPC_METHOD_NOT_FOUND,
                        &format!(
                            "unknown MCP tool '{tool_name}' on server '{}'",
                            self.provider.server_name()
                        ),
                    ));
                }
                let args_json = args_raw.unwrap_or("{}");
                let (text, is_error) = match self.provider.call_tool(tool_name.as_ref(), args_json) {
                    Ok(output) => (output, false),
                    Err(err) => (err, true),
                };
                let safe_text: Cow<'_, str> = if self.redact_outputs {
                    redact_pii_cow(&text)
                } else {
                    Cow::Borrowed(&text)
                };
                let mut out = String::with_capacity(safe_text.len() + id.len() + 96);
                push_result_prefix(&mut out, id);
                out.push_str("{\"content\":[{\"type\":\"text\",\"text\":");
                push_json_string(&mut out, safe_text.as_ref());
                out.push_str(if is_error {
                    "}],\"isError\":true}}"
                } else {
                    "}],\"isError\":false}}"
                });
                Some(out)
            }
            _ => Some(jsonrpc_error(
                id,
                JSONRPC_METHOD_NOT_FOUND,
                &format!("method not found: {method}"),
            )),
        }
    }

    /// Serves JSON-RPC 2.0 MCP messages from `reader` to `writer` until EOF.
    /// Automatically handles both NDJSON and `Content-Length` framed streams.
    pub fn serve_stdio<R: BufRead, W: Write>(
        &self,
        mut reader: R,
        mut writer: W,
    ) -> Result<usize, String> {
        let mut handled = 0usize;
        let mut line = String::new();

        loop {
            line.clear();
            let read_n = reader
                .read_line(&mut line)
                .map_err(|e| format!("stdio read failed: {e}"))?;
            if read_n == 0 {
                break;
            }
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }

            if trimmed.len() >= 15
                && trimmed.as_bytes()[..15].eq_ignore_ascii_case(b"content-length:")
            {
                let len_str = trimmed[15..].trim();
                let content_len = len_str
                    .parse::<usize>()
                    .map_err(|_| format!("invalid Content-Length header: {len_str}"))?;
                if content_len > MAX_MCP_MESSAGE_BYTES {
                    return Err(format!(
                        "Content-Length {content_len} exceeds max {MAX_MCP_MESSAGE_BYTES}"
                    ));
                }
                loop {
                    line.clear();
                    let hdr_n = reader
                        .read_line(&mut line)
                        .map_err(|e| format!("stdio header read failed: {e}"))?;
                    if hdr_n == 0 || line.trim().is_empty() {
                        break;
                    }
                }
                let mut body = vec![0u8; content_len];
                reader
                    .read_exact(&mut body)
                    .map_err(|e| format!("stdio body read failed: {e}"))?;
                let payload = String::from_utf8(body)
                    .map_err(|_| "MCP message body is not valid UTF-8".to_string())?;
                handled += 1;
                if let Some(resp) = self.handle_message(&payload) {
                    write!(writer, "Content-Length: {}\r\n\r\n{}", resp.len(), resp)
                        .map_err(|e| format!("stdio write failed: {e}"))?;
                    writer
                        .flush()
                        .map_err(|e| format!("stdio flush failed: {e}"))?;
                }
            } else {
                handled += 1;
                if let Some(resp) = self.handle_message(trimmed) {
                    writeln!(writer, "{resp}").map_err(|e| format!("stdio write failed: {e}"))?;
                    writer
                        .flush()
                        .map_err(|e| format!("stdio flush failed: {e}"))?;
                }
            }
        }

        Ok(handled)
    }
}

/// Renders a canonical MCP client registration JSON entry (`mcpServers` snippet)
/// compatible with Claude Desktop, Cursor, Windsurf, Codex, and Antigravity.
pub fn render_mcp_server_entry_json(server_name: &str, command: &str, args: &[&str]) -> String {
    let mut out = String::with_capacity(160);
    out.push('{');
    push_json_string(&mut out, server_name);
    out.push_str(":{\"command\":");
    push_json_string(&mut out, command);
    out.push_str(",\"args\":[");
    for (idx, arg) in args.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        push_json_string(&mut out, arg);
    }
    out.push_str("]}}");
    out
}

#[inline(always)]
fn push_result_prefix(out: &mut String, id_raw: &str) {
    out.push_str("{\"jsonrpc\":\"2.0\",\"id\":");
    out.push_str(id_raw);
    out.push_str(",\"result\":");
}

fn jsonrpc_error(id_raw: &str, code: i32, message: &str) -> String {
    let mut out = String::with_capacity(message.len() + id_raw.len() + 64);
    out.push_str("{\"jsonrpc\":\"2.0\",\"id\":");
    out.push_str(id_raw);
    out.push_str(&format!(",\"error\":{{\"code\":{code},\"message\":"));
    push_json_string(&mut out, message);
    out.push_str("}}");
    out
}

/// Single-pass zero-allocation extraction of `(id, method, params)` from a top-level JSON object.
fn extract_request_fields(obj: &str) -> (Option<&str>, Option<&str>, Option<&str>) {
    let mut id = None;
    let mut method = None;
    let mut params = None;

    let bytes = obj.as_bytes();
    let mut i = skip_ws(bytes, 0);
    if bytes.get(i).copied() != Some(b'{') {
        return (None, None, None);
    }
    i += 1;

    loop {
        i = skip_ws(bytes, i);
        if i >= bytes.len() || bytes[i] == b'}' {
            break;
        }
        if bytes[i] == b',' {
            i += 1;
            continue;
        }
        if bytes[i] != b'"' {
            break;
        }
        let Some(key_end) = scan_json_string_end(bytes, i) else {
            break;
        };
        let raw_key = &obj[i + 1..key_end - 1];
        i = skip_ws(bytes, key_end);
        if bytes.get(i).copied() != Some(b':') {
            break;
        }
        i = skip_ws(bytes, i + 1);
        let val_start = i;
        let Some(val_end) = scan_json_value_end(bytes, val_start) else {
            break;
        };
        let val = &obj[val_start..val_end];
        match raw_key {
            "id" => id = Some(val),
            "method" => method = Some(val),
            "params" => params = Some(val),
            _ => {}
        }
        i = val_end;
    }

    (id, method, params)
}

/// Single-pass zero-allocation extraction of `(name, arguments)` from `tools/call` params.
fn extract_tool_call_fields(obj: &str) -> (Option<&str>, Option<&str>) {
    let mut name = None;
    let mut arguments = None;

    let bytes = obj.as_bytes();
    let mut i = skip_ws(bytes, 0);
    if bytes.get(i).copied() != Some(b'{') {
        return (None, None);
    }
    i += 1;

    loop {
        i = skip_ws(bytes, i);
        if i >= bytes.len() || bytes[i] == b'}' {
            break;
        }
        if bytes[i] == b',' {
            i += 1;
            continue;
        }
        if bytes[i] != b'"' {
            break;
        }
        let Some(key_end) = scan_json_string_end(bytes, i) else {
            break;
        };
        let raw_key = &obj[i + 1..key_end - 1];
        i = skip_ws(bytes, key_end);
        if bytes.get(i).copied() != Some(b':') {
            break;
        }
        i = skip_ws(bytes, i + 1);
        let val_start = i;
        let Some(val_end) = scan_json_value_end(bytes, val_start) else {
            break;
        };
        let val = &obj[val_start..val_end];
        match raw_key {
            "name" => name = Some(val),
            "arguments" => arguments = Some(val),
            _ => {}
        }
        i = val_end;
    }

    (name, arguments)
}

pub(crate) fn extract_single_field<'a>(obj: &'a str, key: &str) -> Option<&'a str> {
    let bytes = obj.as_bytes();
    let mut i = skip_ws(bytes, 0);
    if bytes.get(i).copied() != Some(b'{') {
        return None;
    }
    i += 1;

    loop {
        i = skip_ws(bytes, i);
        if i >= bytes.len() || bytes[i] == b'}' {
            return None;
        }
        if bytes[i] == b',' {
            i += 1;
            continue;
        }
        if bytes[i] != b'"' {
            return None;
        }
        let key_end = scan_json_string_end(bytes, i)?;
        let raw_key = &obj[i + 1..key_end - 1];
        i = skip_ws(bytes, key_end);
        if bytes.get(i).copied() != Some(b':') {
            return None;
        }
        i = skip_ws(bytes, i + 1);
        let val_start = i;
        let val_end = scan_json_value_end(bytes, val_start)?;
        if raw_key == key {
            return Some(&obj[val_start..val_end]);
        }
        i = val_end;
    }
}

#[inline(always)]
fn skip_ws(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    i
}

#[inline]
fn scan_json_string_end(bytes: &[u8], start: usize) -> Option<usize> {
    if bytes.get(start).copied() != Some(b'"') {
        return None;
    }
    let mut i = start + 1;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'"' => return Some(i + 1),
            _ => i += 1,
        }
    }
    None
}

#[inline]
fn scan_json_value_end(bytes: &[u8], start: usize) -> Option<usize> {
    let first = *bytes.get(start)?;
    match first {
        b'"' => scan_json_string_end(bytes, start),
        b'{' | b'[' => {
            let mut depth = 0usize;
            let mut i = start;
            while i < bytes.len() {
                match bytes[i] {
                    b'"' => {
                        i = scan_json_string_end(bytes, i)?;
                        continue;
                    }
                    b'{' | b'[' => depth += 1,
                    b'}' | b']' => {
                        depth = depth.checked_sub(1)?;
                        if depth == 0 {
                            return Some(i + 1);
                        }
                    }
                    _ => {}
                }
                i += 1;
            }
            None
        }
        _ => {
            let mut i = start;
            while i < bytes.len()
                && !bytes[i].is_ascii_whitespace()
                && !matches!(bytes[i], b',' | b'}' | b']')
            {
                i += 1;
            }
            if i > start {
                Some(i)
            } else {
                None
            }
        }
    }
}

/// Zero-allocation fast path when a JSON string literal contains no escape sequences.
#[inline]
pub(crate) fn parse_json_string_cow(raw: &str) -> Option<Cow<'_, str>> {
    if !raw.starts_with('"') || !raw.ends_with('"') || raw.len() < 2 {
        return None;
    }
    let inner = &raw[1..raw.len() - 1];
    if !inner.as_bytes().contains(&b'\\') {
        return Some(Cow::Borrowed(inner));
    }
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next()? {
            '"' => out.push('"'),
            '\\' => out.push('\\'),
            '/' => out.push('/'),
            'b' => out.push('\x08'),
            'f' => out.push('\x0c'),
            'n' => out.push('\n'),
            'r' => out.push('\r'),
            't' => out.push('\t'),
            'u' => {
                let mut hex = String::with_capacity(4);
                for _ in 0..4 {
                    hex.push(chars.next()?);
                }
                let code = u32::from_str_radix(&hex, 16).ok()?;
                out.push(char::from_u32(code)?);
            }
            _ => return None,
        }
    }
    Some(Cow::Owned(out))
}
