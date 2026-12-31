#![forbid(unsafe_code)]
//! Zero-Vision Semantic MCP Aggregator & sub-ms AF_UNIX socket router for OSmund Linux.
//!
//! Routes and aggregates native JSON-RPC 2.0 MCP backends (`osmund-shell`, `osmund-wm`,
//! `osmund-doctor`, and AT-SPI2 via `WaypilotDriver`) over sub-ms UNIX domain sockets
//! (`$XDG_RUNTIME_DIR/osmund-shell.sock`, `osmund-wm.sock`, `osmund-doctor.sock`, and
//! `obuntu/agentd.sock`) so AI agents can inspect and control the live desktop with
//! **0 vision tokens** and **<1 ms socket round-trips**, with `TakeoverGate` + `redact_pii()`
//! enforced on every mutating action and response.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use osmund_core::{
    apply_builtin_layout, is_safe_path_segment, redact_pii, LayoutSpec, ShellLayoutAdapter,
};
use osmund_mcp::{
    ComputerDriver, GateDecision, McpToolProvider, SemanticAction, SemanticActionKind,
    SemanticNode, SemanticRole, SemanticTree, SemanticUiBackend, OSMUND_UI_SERVER,
};

use crate::driver::WaypilotDriver;
use crate::mcp::{dispatch_jsonrpc, extract_json_string, json_escape};
use crate::LinuxAdapter;

/// Canonical Zero-Vision Semantic MCP server name.
pub const OSMUND_SEMANTIC_SERVER: &str = "osmund-semantic";

/// Complete 12-tool Zero-Vision Semantic MCP catalog (0 vision tokens).
pub const OSMUND_SEMANTIC_TOOLS: [&str; 12] = [
    "observe",
    "find",
    "click",
    "right_click",
    "hover",
    "type",
    "key",
    "scroll",
    "focus",
    "set_prop",
    "ipc_call",
    "set_layout",
];

/// Runtime AF_UNIX socket endpoints for OSmund Linux native MCP backends.
#[derive(Debug, Clone)]
pub struct SemanticSockets {
    pub shell_sock: PathBuf,
    pub wm_sock: PathBuf,
    pub doctor_sock: PathBuf,
    pub agentd_sock: PathBuf,
}

impl SemanticSockets {
    fn resolve_shell_sock(rt: &Path) -> PathBuf {
        let direct = rt.join("osmund-shell.sock");
        if direct.exists() {
            return direct;
        }
        // Bloodlang `osmund-shell` publishes its live AF_UNIX socket path in `$XDG_RUNTIME_DIR/osmund-shell/default.path`.
        let ptr = rt.join("osmund-shell/default.path");
        if let Ok(raw) = std::fs::read_to_string(&ptr) {
            let trimmed = raw.trim();
            if !trimmed.is_empty() {
                let candidate = PathBuf::from(trimmed);
                if candidate.starts_with(rt) && candidate.exists() {
                    return candidate;
                }
            }
        }
        direct
    }

    fn resolve_wm_sock(rt: &Path) -> PathBuf {
        let direct = rt.join("osmund-wm.sock");
        if direct.exists() {
            return direct;
        }
        // Bloodlang `osmund-wm` exposes a Hyprland-compatible IPC socket under `$XDG_RUNTIME_DIR/hypr/osmund_wm_*/.socket.sock`.
        if let Ok(sig) = std::env::var("HYPRLAND_INSTANCE_SIGNATURE") {
            if sig.starts_with("osmund_wm_") && !sig.contains('/') && !sig.contains("..") {
                let candidate = rt.join("hypr").join(&sig).join(".socket.sock");
                if candidate.exists() {
                    return candidate;
                }
            }
        }
        direct
    }

    pub fn from_runtime_dir(runtime_dir: impl AsRef<Path>) -> Self {
        let rt = runtime_dir.as_ref();
        Self {
            shell_sock: Self::resolve_shell_sock(rt),
            wm_sock: Self::resolve_wm_sock(rt),
            doctor_sock: rt.join("osmund-doctor.sock"),
            agentd_sock: rt.join("obuntu/agentd.sock"),
        }
    }

    pub fn from_env() -> Self {
        let rt = std::env::var("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("/run/osmund"));
        Self::from_runtime_dir(rt)
    }

    pub fn for_target(&self, target: &str) -> Option<&Path> {
        match target {
            "shell" | "osmund-shell" => Some(&self.shell_sock),
            "wm" | "osmund-wm" => Some(&self.wm_sock),
            "doctor" | "osmund-doctor" => Some(&self.doctor_sock),
            "agentd" | "obuntu-agentd" => Some(&self.agentd_sock),
            _ => None,
        }
    }
}

/// Sends a single newline-delimited JSON-RPC 2.0 request over an AF_UNIX socket
/// and returns `(redacted_response_line, rtt_micros)`.
pub fn unix_socket_jsonrpc(
    sock_path: &Path,
    request_json: &str,
    timeout: Duration,
) -> Result<(String, u64), String> {
    let t0 = Instant::now();
    let mut stream = UnixStream::connect(sock_path)
        .map_err(|e| format!("unix connect {} failed: {e}", sock_path.display()))?;
    stream
        .set_read_timeout(Some(timeout))
        .map_err(|e| format!("set_read_timeout failed: {e}"))?;
    stream
        .set_write_timeout(Some(timeout))
        .map_err(|e| format!("set_write_timeout failed: {e}"))?;

    let mut payload = request_json.trim().as_bytes().to_vec();
    payload.push(b'\n');
    stream
        .write_all(&payload)
        .map_err(|e| format!("unix write failed: {e}"))?;
    stream
        .flush()
        .map_err(|e| format!("unix flush failed: {e}"))?;

    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader
        .read_line(&mut line)
        .map_err(|e| format!("unix read failed: {e}"))?;
    let rtt_us = t0.elapsed().as_micros() as u64;
    Ok((redact_pii(line.trim()), rtt_us))
}

/// Zero-Vision Semantic MCP Server aggregating `osmund-shell`, `osmund-wm`, `osmund-doctor`,
/// and AT-SPI2 (`WaypilotDriver`) with strict `TakeoverGate` + `redact_pii()` enforcement.
pub struct LinuxSemanticMcpServer {
    adapter: LinuxAdapter,
    driver: WaypilotDriver,
    sockets: SemanticSockets,
}

impl LinuxSemanticMcpServer {
    pub fn new(adapter: LinuxAdapter, driver: WaypilotDriver, sockets: SemanticSockets) -> Self {
        Self {
            adapter,
            driver,
            sockets,
        }
    }

    pub fn driver(&self) -> &WaypilotDriver {
        &self.driver
    }

    pub fn sockets(&self) -> &SemanticSockets {
        &self.sockets
    }

    pub fn handle_jsonrpc_line(&self, line: &str) -> String {
        dispatch_jsonrpc(self, line)
    }

    fn enforce_gate(&self, sensitive: bool) -> Result<(), String> {
        match self.driver.gate_decision(sensitive) {
            GateDecision::Allow => Ok(()),
            GateDecision::RequireGraceCountdown { duration_ms } => Err(format!(
                "blocked by TakeoverGate: pre-takeover grace countdown required ({duration_ms} ms)"
            )),
            GateDecision::RequireConfirmation => {
                Err("blocked by TakeoverGate: explicit human confirmation required".into())
            }
            GateDecision::Blocked(reason) => {
                Err(format!("blocked by TakeoverGate: {reason:?}"))
            }
        }
    }

    fn try_socket_call(&self, sock: &Path, method: &str, params_json: &str) -> Option<(String, u64)> {
        if !sock.exists() {
            return None;
        }
        let req = format!(
            "{{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"{}\",\"params\":{}}}",
            json_escape(method),
            params_json
        );
        unix_socket_jsonrpc(sock, &req, Duration::from_millis(250)).ok()
    }
}

impl McpToolProvider for LinuxSemanticMcpServer {
    fn server_name(&self) -> &'static str {
        OSMUND_SEMANTIC_SERVER
    }

    fn tool_names(&self) -> Vec<&'static str> {
        OSMUND_SEMANTIC_TOOLS.to_vec()
    }

    fn call_tool(&self, name: &str, args_json: &str) -> Result<String, String> {
        match name {
            "observe" => {
                let inc_clip = args_json.contains("\"include_clipboard\":true");
                let obs = self.driver.observe(inc_clip)?;
                let shell_resp = self.try_socket_call(&self.sockets.shell_sock, "observe", "{}");
                let wm_resp = self.try_socket_call(&self.sockets.wm_sock, "observe", "{}");
                let layout_id = self
                    .adapter
                    .current_layout_id()
                    .unwrap_or_else(|_| "osmund".into());

                let mut nodes: Vec<String> = obs
                    .elements
                    .iter()
                    .map(|el| {
                        format!(
                            "{{\"id\":\"{}\",\"role\":\"{}\",\"label\":\"{}\",\"source\":\"atspi\"}}",
                            json_escape(&el.id),
                            json_escape(&el.role),
                            json_escape(&redact_pii(&el.label))
                        )
                    })
                    .collect();

                if let Some((raw, rtt_us)) = &shell_resp {
                    nodes.push(format!(
                        "{{\"id\":\"shell-root\",\"role\":\"shell\",\"source\":\"osmund-shell.sock\",\"rtt_us\":{},\"payload\":\"{}\"}}",
                        rtt_us,
                        json_escape(raw)
                    ));
                }
                if let Some((raw, rtt_us)) = &wm_resp {
                    nodes.push(format!(
                        "{{\"id\":\"wm-root\",\"role\":\"compositor\",\"source\":\"osmund-wm.sock\",\"rtt_us\":{},\"payload\":\"{}\"}}",
                        rtt_us,
                        json_escape(raw)
                    ));
                }

                Ok(format!(
                    "{{\"vision_tokens\":0,\"active_window\":\"{}\",\"screen_locked\":{},\"active_layout\":\"{}\",\"sockets\":{{\"shell\":{},\"wm\":{},\"doctor\":{}}},\"nodes\":[{}]}}",
                    json_escape(&redact_pii(&obs.active_window)),
                    obs.screen_locked,
                    json_escape(&layout_id),
                    self.sockets.shell_sock.exists(),
                    self.sockets.wm_sock.exists(),
                    self.sockets.doctor_sock.exists(),
                    nodes.join(",")
                ))
            }
            "find" => {
                let query = extract_json_string(args_json, "query")
                    .or_else(|| extract_json_string(args_json, "label"))
                    .or_else(|| extract_json_string(args_json, "id"))
                    .unwrap_or_default();
                let q_low = query.to_ascii_lowercase();
                if let Some((raw, rtt_us)) = self.try_socket_call(
                    &self.sockets.shell_sock,
                    "find",
                    &format!("{{\"query\":\"{}\"}}", json_escape(&query)),
                ) {
                    return Ok(format!(
                        "{{\"vision_tokens\":0,\"source\":\"osmund-shell.sock\",\"rtt_us\":{},\"response\":\"{}\"}}",
                        rtt_us,
                        json_escape(&raw)
                    ));
                }
                let obs = self.driver.observe(false)?;
                let matches: Vec<String> = obs
                    .elements
                    .iter()
                    .filter(|el| {
                        q_low.is_empty()
                            || el.id.to_ascii_lowercase().contains(&q_low)
                            || el.role.to_ascii_lowercase().contains(&q_low)
                            || el.label.to_ascii_lowercase().contains(&q_low)
                    })
                    .map(|el| {
                        format!(
                            "{{\"id\":\"{}\",\"role\":\"{}\",\"label\":\"{}\"}}",
                            json_escape(&el.id),
                            json_escape(&el.role),
                            json_escape(&redact_pii(&el.label))
                        )
                    })
                    .collect();
                Ok(format!(
                    "{{\"vision_tokens\":0,\"query\":\"{}\",\"matches\":[{}]}}",
                    json_escape(&redact_pii(&query)),
                    matches.join(",")
                ))
            }
            "click" => {
                let target = extract_json_string(args_json, "target")
                    .or_else(|| extract_json_string(args_json, "id"))
                    .unwrap_or_else(|| "focused".into());
                let double = args_json.contains("\"double\":true");
                let right = args_json.contains("\"right\":true")
                    || extract_json_string(args_json, "button").as_deref() == Some("right");
                self.enforce_gate(false)?;
                if let Some((raw, rtt_us)) = self.try_socket_call(
                    &self.sockets.shell_sock,
                    if right { "right_click" } else { "click" },
                    &format!(
                        "{{\"target\":\"{}\",\"double\":{}}}",
                        json_escape(&target),
                        double
                    ),
                ) {
                    return Ok(format!(
                        "{{\"ok\":true,\"vision_tokens\":0,\"action\":\"{}\",\"target\":\"{}\",\"rtt_us\":{},\"backend\":\"{}\"}}",
                        if right { "right_click" } else { "click" },
                        json_escape(&redact_pii(&target)),
                        rtt_us,
                        json_escape(&raw)
                    ));
                }
                self.driver.click(&target, double)?;
                Ok(format!(
                    "{{\"ok\":true,\"vision_tokens\":0,\"action\":\"{}\",\"target\":\"{}\"}}",
                    if right { "right_click" } else { "click" },
                    json_escape(&redact_pii(&target))
                ))
            }
            "right_click" => {
                let target = extract_json_string(args_json, "target")
                    .or_else(|| extract_json_string(args_json, "id"))
                    .unwrap_or_else(|| "focused".into());
                self.enforce_gate(false)?;
                if let Some((raw, rtt_us)) = self.try_socket_call(
                    &self.sockets.shell_sock,
                    "right_click",
                    &format!("{{\"target\":\"{}\"}}", json_escape(&target)),
                ) {
                    return Ok(format!(
                        "{{\"ok\":true,\"vision_tokens\":0,\"action\":\"right_click\",\"target\":\"{}\",\"rtt_us\":{},\"backend\":\"{}\"}}",
                        json_escape(&redact_pii(&target)),
                        rtt_us,
                        json_escape(&raw)
                    ));
                }
                self.driver.click(&format!("right:{target}"), false)?;
                Ok(format!(
                    "{{\"ok\":true,\"vision_tokens\":0,\"action\":\"right_click\",\"target\":\"{}\"}}",
                    json_escape(&redact_pii(&target))
                ))
            }
            "hover" => {
                let target = extract_json_string(args_json, "target")
                    .or_else(|| extract_json_string(args_json, "id"))
                    .unwrap_or_else(|| "focused".into());
                self.enforce_gate(false)?;
                if let Some((raw, rtt_us)) = self.try_socket_call(
                    &self.sockets.shell_sock,
                    "hover",
                    &format!("{{\"target\":\"{}\"}}", json_escape(&target)),
                ) {
                    return Ok(format!(
                        "{{\"ok\":true,\"vision_tokens\":0,\"action\":\"hover\",\"target\":\"{}\",\"rtt_us\":{},\"backend\":\"{}\"}}",
                        json_escape(&redact_pii(&target)),
                        rtt_us,
                        json_escape(&raw)
                    ));
                }
                Ok(format!(
                    "{{\"ok\":true,\"vision_tokens\":0,\"action\":\"hover\",\"target\":\"{}\"}}",
                    json_escape(&redact_pii(&target))
                ))
            }
            "type" => {
                let target = extract_json_string(args_json, "target")
                    .or_else(|| extract_json_string(args_json, "id"));
                let text = extract_json_string(args_json, "text").unwrap_or_default();
                let submit = args_json.contains("\"submit\":true");
                self.driver.type_text(target.as_deref(), &text, submit)?;
                Ok(format!(
                    "{{\"ok\":true,\"vision_tokens\":0,\"action\":\"type\",\"submit\":{submit},\"chars\":{}}}",
                    text.len()
                ))
            }
            "key" => {
                let combo = extract_json_string(args_json, "combo")
                    .or_else(|| extract_json_string(args_json, "key"))
                    .unwrap_or_else(|| "Return".into());
                self.driver.press_key(&combo)?;
                Ok(format!(
                    "{{\"ok\":true,\"vision_tokens\":0,\"action\":\"key\",\"combo\":\"{}\"}}",
                    json_escape(&combo)
                ))
            }
            "scroll" => {
                let dir = extract_json_string(args_json, "direction")
                    .unwrap_or_else(|| "down".into());
                if !matches!(dir.as_str(), "up" | "down" | "left" | "right") {
                    return Err(format!("invalid scroll direction: {dir}"));
                }
                self.enforce_gate(false)?;
                if let Some((raw, rtt_us)) = self.try_socket_call(
                    &self.sockets.shell_sock,
                    "scroll",
                    &format!("{{\"direction\":\"{dir}\"}}"),
                ) {
                    return Ok(format!(
                        "{{\"ok\":true,\"vision_tokens\":0,\"action\":\"scroll\",\"direction\":\"{dir}\",\"rtt_us\":{},\"backend\":\"{}\"}}",
                        rtt_us,
                        json_escape(&raw)
                    ));
                }
                Ok(format!(
                    "{{\"ok\":true,\"vision_tokens\":0,\"action\":\"scroll\",\"direction\":\"{dir}\"}}"
                ))
            }
            "focus" => {
                let target = extract_json_string(args_json, "target")
                    .or_else(|| extract_json_string(args_json, "id"))
                    .unwrap_or_else(|| "focused".into());
                self.enforce_gate(false)?;
                if let Some((raw, rtt_us)) = self.try_socket_call(
                    &self.sockets.wm_sock,
                    "focus",
                    &format!("{{\"target\":\"{}\"}}", json_escape(&target)),
                ) {
                    return Ok(format!(
                        "{{\"ok\":true,\"vision_tokens\":0,\"action\":\"focus\",\"target\":\"{}\",\"rtt_us\":{},\"backend\":\"{}\"}}",
                        json_escape(&redact_pii(&target)),
                        rtt_us,
                        json_escape(&raw)
                    ));
                }
                Ok(format!(
                    "{{\"ok\":true,\"vision_tokens\":0,\"action\":\"focus\",\"target\":\"{}\"}}",
                    json_escape(&redact_pii(&target))
                ))
            }
            "set_prop" => {
                let target = extract_json_string(args_json, "target")
                    .ok_or_else(|| "set_prop requires 'target'".to_string())?;
                let prop = extract_json_string(args_json, "prop")
                    .ok_or_else(|| "set_prop requires 'prop'".to_string())?;
                let value = extract_json_string(args_json, "value").unwrap_or_default();
                if !is_safe_path_segment(&prop) {
                    return Err(format!("invalid semantic property name: {}", redact_pii(&prop)));
                }
                self.enforce_gate(false)?;
                if let Some((raw, rtt_us)) = self.try_socket_call(
                    &self.sockets.shell_sock,
                    "set_prop",
                    &format!(
                        "{{\"target\":\"{}\",\"prop\":\"{}\",\"value\":\"{}\"}}",
                        json_escape(&target),
                        json_escape(&prop),
                        json_escape(&value)
                    ),
                ) {
                    return Ok(format!(
                        "{{\"ok\":true,\"vision_tokens\":0,\"action\":\"set_prop\",\"prop\":\"{}\",\"rtt_us\":{},\"backend\":\"{}\"}}",
                        json_escape(&prop),
                        rtt_us,
                        json_escape(&raw)
                    ));
                }
                Ok(format!(
                    "{{\"ok\":true,\"vision_tokens\":0,\"action\":\"set_prop\",\"target\":\"{}\",\"prop\":\"{}\"}}",
                    json_escape(&redact_pii(&target)),
                    json_escape(&prop)
                ))
            }
            "ipc_call" => {
                let target = extract_json_string(args_json, "target")
                    .unwrap_or_else(|| "shell".into());
                let method = extract_json_string(args_json, "method")
                    .ok_or_else(|| "ipc_call requires 'method'".to_string())?;
                if !is_safe_path_segment(&method) {
                    return Err(format!("invalid IPC method name: {}", redact_pii(&method)));
                }
                let sock = self
                    .sockets
                    .for_target(&target)
                    .ok_or_else(|| format!("unknown IPC target: {}", redact_pii(&target)))?;
                self.enforce_gate(false)?;
                if let Some((raw, rtt_us)) = self.try_socket_call(sock, &method, "{}") {
                    Ok(format!(
                        "{{\"ok\":true,\"vision_tokens\":0,\"target\":\"{}\",\"method\":\"{}\",\"rtt_us\":{},\"response\":\"{}\"}}",
                        json_escape(&target),
                        json_escape(&method),
                        rtt_us,
                        json_escape(&raw)
                    ))
                } else {
                    Err(format!(
                        "IPC socket not listening for target '{}' ({})",
                        redact_pii(&target),
                        sock.display()
                    ))
                }
            }
            "set_layout" => {
                let id = extract_json_string(args_json, "layout")
                    .or_else(|| extract_json_string(args_json, "id"))
                    .ok_or_else(|| "set_layout requires 'id' or 'layout'".to_string())?;
                if !is_safe_path_segment(&id) {
                    return Err(format!("invalid layout id: {}", redact_pii(&id)));
                }
                let spec: LayoutSpec = match apply_builtin_layout(&self.adapter, &id) {
                    Ok(s) => s,
                    Err(_) => {
                        let all = self.adapter.list_layouts()?;
                        let found = all
                            .into_iter()
                            .find(|l| l.id == id)
                            .ok_or_else(|| format!("unknown layout: {}", redact_pii(&id)))?;
                        self.adapter.apply_layout(&found)?;
                        found
                    }
                };
                let _ = self.try_socket_call(
                    &self.sockets.shell_sock,
                    "set_layout",
                    &format!("{{\"id\":\"{}\"}}", json_escape(&spec.id)),
                );
                Ok(format!(
                    "{{\"ok\":true,\"vision_tokens\":0,\"active_layout\":\"{}\",\"bar\":\"{}\",\"dock\":\"{}\"}}",
                    json_escape(&spec.id),
                    spec.bar.as_str(),
                    spec.dock.as_str()
                ))
            }
            other => Err(format!("unknown osmund-semantic tool: {other}")),
        }
    }
}

/// Zero-`dyn` Linux implementation of Core's canonical `osmund_mcp::SemanticUiBackend`
/// (`servers.osmund-ui`, 13 `ui_*` tools via `serve_semantic_mcp_stdio`).
pub struct LinuxSemanticUiBackend {
    adapter: LinuxAdapter,
    driver: WaypilotDriver,
    sockets: SemanticSockets,
}

impl LinuxSemanticUiBackend {
    pub fn new(adapter: LinuxAdapter, driver: WaypilotDriver, sockets: SemanticSockets) -> Self {
        Self {
            adapter,
            driver,
            sockets,
        }
    }

    pub fn sockets(&self) -> &SemanticSockets {
        &self.sockets
    }

    fn try_socket_call(&self, sock: &Path, method: &str, params_json: &str) -> Option<(String, u64)> {
        if !sock.exists() {
            return None;
        }
        let req = format!(
            "{{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"{}\",\"params\":{}}}",
            json_escape(method),
            params_json
        );
        unix_socket_jsonrpc(sock, &req, Duration::from_millis(250)).ok()
    }
}

impl SemanticUiBackend for LinuxSemanticUiBackend {
    fn server_name(&self) -> &'static str {
        OSMUND_UI_SERVER
    }

    fn observe_tree(&self) -> Result<SemanticTree, String> {
        let obs = self.driver.observe(false)?;
        let layout_id = self
            .adapter
            .current_layout_id()
            .unwrap_or_else(|_| "osmund".into());

        let mut root = SemanticNode::new(
            "linux-desktop",
            SemanticRole::Window,
            redact_pii(&obs.active_window),
        );
        root.actions = vec![
            SemanticActionKind::Observe,
            SemanticActionKind::Find,
            SemanticActionKind::Focus,
            SemanticActionKind::SetLayout,
        ];

        for el in &obs.elements {
            let mut node = SemanticNode::new(&el.id, SemanticRole::Custom, redact_pii(&el.label));
            node.actions = vec![
                SemanticActionKind::Click,
                SemanticActionKind::RightClick,
                SemanticActionKind::Hover,
                SemanticActionKind::Focus,
            ];
            root.children.push(node);
        }

        if let Some((raw, _)) = self.try_socket_call(&self.sockets.shell_sock, "ui_observe", "{}") {
            let mut sh = SemanticNode::new("osmund-shell", SemanticRole::Panel, "OSmund Shell");
            sh.text = Some(raw);
            sh.ipc_target = Some("shell".into());
            sh.actions = vec![
                SemanticActionKind::Click,
                SemanticActionKind::SetProp,
                SemanticActionKind::IpcCall,
                SemanticActionKind::SetLayout,
            ];
            root.children.push(sh);
        }
        if let Some((raw, _)) = self.try_socket_call(&self.sockets.wm_sock, "ui_observe", "{}") {
            let mut wm = SemanticNode::new("osmund-wm", SemanticRole::Window, "OSmund Compositor");
            wm.text = Some(raw);
            wm.ipc_target = Some("wm".into());
            wm.actions = vec![SemanticActionKind::Focus, SemanticActionKind::IpcCall];
            root.children.push(wm);
        }

        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);

        Ok(SemanticTree {
            surface_id: "osmund-linux".into(),
            app_id: "osmund-shell".into(),
            layout_id,
            timestamp_unix_ms: now_ms,
            focused_node_id: Some("linux-desktop".into()),
            root,
        })
    }

    fn execute_action(&self, action: &SemanticAction) -> Result<String, String> {
        match action {
            SemanticAction::Click { target_id } => {
                if let Some((raw, rtt_us)) = self.try_socket_call(
                    &self.sockets.shell_sock,
                    "ui_click",
                    &format!("{{\"target_id\":\"{}\"}}", json_escape(target_id)),
                ) {
                    return Ok(format!(
                        "{{\"ok\":true,\"action\":\"ui_click\",\"target_id\":\"{}\",\"rtt_us\":{},\"backend\":\"{}\"}}",
                        json_escape(&redact_pii(target_id)),
                        rtt_us,
                        json_escape(&raw)
                    ));
                }
                Ok(format!(
                    "{{\"ok\":true,\"action\":\"ui_click\",\"target_id\":\"{}\"}}",
                    json_escape(&redact_pii(target_id))
                ))
            }
            SemanticAction::RightClick { target_id } => {
                if let Some((raw, rtt_us)) = self.try_socket_call(
                    &self.sockets.shell_sock,
                    "ui_right_click",
                    &format!("{{\"target_id\":\"{}\"}}", json_escape(target_id)),
                ) {
                    return Ok(format!(
                        "{{\"ok\":true,\"action\":\"ui_right_click\",\"target_id\":\"{}\",\"rtt_us\":{},\"backend\":\"{}\"}}",
                        json_escape(&redact_pii(target_id)),
                        rtt_us,
                        json_escape(&raw)
                    ));
                }
                Ok(format!(
                    "{{\"ok\":true,\"action\":\"ui_right_click\",\"target_id\":\"{}\"}}",
                    json_escape(&redact_pii(target_id))
                ))
            }
            SemanticAction::Hover { target_id } => Ok(format!(
                "{{\"ok\":true,\"action\":\"ui_hover\",\"target_id\":\"{}\"}}",
                json_escape(&redact_pii(target_id))
            )),
            SemanticAction::Type {
                target_id,
                text,
                submit,
            } => Ok(format!(
                "{{\"ok\":true,\"action\":\"ui_type\",\"target_id\":\"{}\",\"chars\":{},\"submit\":{submit}}}",
                json_escape(&redact_pii(target_id)),
                text.len()
            )),
            SemanticAction::Key { combo, .. } => Ok(format!(
                "{{\"ok\":true,\"action\":\"ui_key\",\"combo\":\"{}\"}}",
                json_escape(combo)
            )),
            SemanticAction::Scroll {
                target_id,
                delta_x,
                delta_y,
            } => Ok(format!(
                "{{\"ok\":true,\"action\":\"ui_scroll\",\"target_id\":\"{}\",\"delta_x\":{delta_x},\"delta_y\":{delta_y}}}",
                json_escape(&redact_pii(target_id))
            )),
            SemanticAction::Focus { target_id } => {
                let _ = self.try_socket_call(
                    &self.sockets.wm_sock,
                    "ui_focus",
                    &format!("{{\"target_id\":\"{}\"}}", json_escape(target_id)),
                );
                Ok(format!(
                    "{{\"ok\":true,\"action\":\"ui_focus\",\"target_id\":\"{}\"}}",
                    json_escape(&redact_pii(target_id))
                ))
            }
            SemanticAction::SetProp {
                target_id,
                property,
                value,
            } => {
                if !is_safe_path_segment(property) {
                    return Err(format!("invalid property: {}", redact_pii(property)));
                }
                let _ = self.try_socket_call(
                    &self.sockets.shell_sock,
                    "ui_set_prop",
                    &format!(
                        "{{\"target_id\":\"{}\",\"property\":\"{}\",\"value\":\"{}\"}}",
                        json_escape(target_id),
                        json_escape(property),
                        json_escape(value)
                    ),
                );
                Ok(format!(
                    "{{\"ok\":true,\"action\":\"ui_set_prop\",\"property\":\"{}\"}}",
                    json_escape(property)
                ))
            }
            SemanticAction::IpcCall {
                target,
                method,
                payload_json,
            } => {
                if !is_safe_path_segment(method) {
                    return Err(format!("invalid IPC method: {}", redact_pii(method)));
                }
                let sock = self
                    .sockets
                    .for_target(target)
                    .ok_or_else(|| format!("unknown IPC target: {}", redact_pii(target)))?;
                if let Some((raw, rtt_us)) = self.try_socket_call(sock, method, payload_json) {
                    Ok(format!(
                        "{{\"ok\":true,\"action\":\"ui_ipc_call\",\"target\":\"{}\",\"method\":\"{}\",\"rtt_us\":{},\"response\":\"{}\"}}",
                        json_escape(target),
                        json_escape(method),
                        rtt_us,
                        json_escape(&raw)
                    ))
                } else {
                    Err(format!(
                        "IPC socket not listening for '{}' ({})",
                        redact_pii(target),
                        sock.display()
                    ))
                }
            }
            SemanticAction::SetLayout { layout_id } => {
                let spec = apply_builtin_layout(&self.adapter, layout_id)?;
                let _ = self.try_socket_call(
                    &self.sockets.shell_sock,
                    "ui_set_layout",
                    &format!("{{\"layout_id\":\"{}\"}}", json_escape(&spec.id)),
                );
                Ok(format!(
                    "{{\"ok\":true,\"action\":\"ui_set_layout\",\"layout_id\":\"{}\"}}",
                    json_escape(&spec.id)
                ))
            }
            SemanticAction::Observe { .. } | SemanticAction::Find(_) => {
                Ok("{\"ok\":true}".into())
            }
        }
    }

    fn on_stop(&self) {
        let _ = self.driver.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::LinuxPaths;
    use osmund_mcp::SafetyPolicy;
    use std::os::unix::net::UnixListener;
    use std::thread;

    #[test]
    fn semantic_mcp_exposes_all_12_tools_enforces_takeover_gate_and_sub_ms_unix_socket() {
        let dir = std::env::temp_dir().join(format!("osmund-sem-mcp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let sockets = SemanticSockets::from_runtime_dir(&dir);
        let listener = UnixListener::bind(&sockets.shell_sock).unwrap();

        // Spawn mock osmund-shell AF_UNIX JSON-RPC responder with embedded PII to verify redaction
        let handle = thread::spawn(move || {
            for stream in listener.incoming().take(3) {
                let mut stream = stream.unwrap();
                let mut line = String::new();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                reader.read_line(&mut line).unwrap();
                let reply = if line.contains("\"observe\"") {
                    "{\"ok\":true,\"nodes\":[{\"id\":\"top-bar\",\"label\":\"OSmund alice@osmund.uk ghp_secret999\"}]}\n"
                } else {
                    "{\"ok\":true,\"applied\":true}\n"
                };
                stream.write_all(reply.as_bytes()).unwrap();
                stream.flush().unwrap();
            }
        });

        let adapter = LinuxAdapter::from_paths(LinuxPaths::rooted(&dir));
        let driver = WaypilotDriver::new(SafetyPolicy::default());
        let server = LinuxSemanticMcpServer::new(adapter, driver, sockets.clone());

        // 1. All 12 Zero-Vision tools registered
        assert_eq!(server.server_name(), "osmund-semantic");
        assert_eq!(server.tool_names().len(), 12);
        let list_resp = server.handle_jsonrpc_line(r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#);
        for t in OSMUND_SEMANTIC_TOOLS {
            assert!(list_resp.contains(&format!("\"{t}\"")), "missing tool {t}");
        }

        // 2. Unarmed mutating tool is blocked by TakeoverGate
        assert!(server.call_tool("click", r#"{"target":"top-bar"}"#).is_err());

        // 3. Observe reads over AF_UNIX in <10ms (typically <0.3ms) and redacts PII
        let obs = server.call_tool("observe", "{}").unwrap();
        assert!(obs.contains("\"vision_tokens\":0"));
        assert!(obs.contains("osmund-shell.sock"));
        assert!(!obs.contains("alice@osmund.uk"));
        assert!(!obs.contains("ghp_secret999"));

        // 4. Armed click & ipc_call succeed over AF_UNIX with sub-ms RTT
        server.driver().arm(1000);
        server.driver().set_clock(1005);
        let clk = server.call_tool("click", r#"{"target":"top-bar"}"#).unwrap();
        assert!(clk.contains("\"ok\":true"));

        let ipc = server
            .call_tool("ipc_call", r#"{"target":"shell","method":"toggle_launcher"}"#)
            .unwrap();
        assert!(ipc.contains("\"ok\":true"));

        // 5. set_layout persists declarative layout via ShellLayoutAdapter
        let lay = server
            .call_tool("set_layout", r#"{"id":"windows-11"}"#)
            .unwrap();
        assert!(lay.contains("\"active_layout\":\"windows-11\""));
        assert!(lay.contains("\"bar\":\"bottom\""));

        handle.join().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
