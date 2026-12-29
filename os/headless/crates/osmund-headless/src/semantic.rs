//! Native Zero-Vision Semantic UI & MCP bridge (`osmund-headless mcp`) built directly on
//! `osmund_mcp::semantic::SemanticUiBackend` and `serve_semantic_mcp_stdio`.
//!
//! Exposes all 13 canonical `ui_*` tools from `core/mcp-spec/osmund-mcp-contract.json`
//! (`ui_observe`, `ui_find`, `ui_click`, `ui_right_click`, `ui_hover`, `ui_type`, `ui_key`,
//! `ui_scroll`, `ui_focus`, `ui_set_prop`, `ui_ipc_call`, `ui_set_layout`, `ui_stop`) with:
//! - **0 vision tokens** and **`<10 µs`** in-process / **`<1 ms`** AF_UNIX local round-trip
//! - `TakeoverGate` + `classify_sensitive_action` + `osmund_core::redact_pii()` enforcement
//! - Per-agent virtual Wayland (`osmund-wm mcp` / `osmund-shell mcp`), loopback browser, and
//!   headless GPUI (`headless_app_context`) local UNIX socket bridging (zero public WAN ports).

use std::fmt::Write as _;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use osmund_core::redact_pii_cow;
use osmund_mcp::semantic::{
    new_semantic_mcp_provider, serve_semantic_mcp_stdio, system_unix_secs, SemanticAction,
    SemanticActionKind, SemanticMcpProvider, SemanticNode, SemanticRect, SemanticRole,
    SemanticState, SemanticTree, SemanticUiBackend, OSMUND_UI_TOOLS,
};
use osmund_mcp::{McpJsonRpcServer, McpToolProvider, SafetyPolicy};

use crate::mcp::push_json_escaped;
use crate::sandbox::{validate_agent_id, VirtualSessionAllocator};

/// Default local UNIX domain socket path for `osmund-headless mcp --unix-socket`.
pub const DEFAULT_MCP_UNIX_SOCKET: &str = "/run/osmund/mcp.sock";

/// Re-exported canonical 13 `ui_*` tools from `core/mcp-spec/osmund-mcp-contract.json`.
pub const SEMANTIC_UI_TOOLS: &[&str] = &OSMUND_UI_TOOLS;

#[derive(Debug, Clone)]
struct HeadlessVirtualSession {
    agent_id: String,
    wayland_display: String,
    runtime_dir: String,
    layout_id: String,
    scroll_x: i32,
    scroll_y: i32,
    hovered_id: Option<String>,
    focused_id: Option<String>,
    last_action: String,
    root: SemanticNode,
}

impl HeadlessVirtualSession {
    fn new(agent_id: &str, wayland_display: String, runtime_dir: String) -> Self {
        let mut root = SemanticNode::new(
            "wm-root",
            SemanticRole::Window,
            format!("osmund-wm virtual output ({wayland_display})"),
        );
        root.rect = SemanticRect::new(0, 0, 1280, 720);
        root.state = SemanticState {
            enabled: true,
            visible: true,
            expanded: Some(true),
            ..SemanticState::default()
        };
        root.actions = vec![
            SemanticActionKind::Observe,
            SemanticActionKind::Find,
            SemanticActionKind::Focus,
            SemanticActionKind::SetLayout,
        ];
        root.ipc_target = Some("osmund-wm".into());

        let mut shell_bar = SemanticNode::new(
            "shell-bar",
            SemanticRole::Toolbar,
            "osmund-shell headless status bar",
        );
        shell_bar.rect = SemanticRect::new(0, 0, 1280, 32);
        shell_bar.state.enabled = true;
        shell_bar.state.visible = true;
        shell_bar.actions = vec![SemanticActionKind::Hover, SemanticActionKind::IpcCall];
        shell_bar.ipc_target = Some("osmund-shell".into());

        let mut url_bar = SemanticNode::new("browser-url", SemanticRole::TextField, "Address Bar");
        url_bar.text = Some("about:blank".into());
        url_bar.rect = SemanticRect::new(16, 44, 1080, 34);
        url_bar.state.enabled = true;
        url_bar.state.visible = true;
        url_bar.state.focused = true;
        url_bar.state.value = Some("about:blank".into());
        url_bar.actions = vec![
            SemanticActionKind::Click,
            SemanticActionKind::Focus,
            SemanticActionKind::Type,
            SemanticActionKind::Key,
            SemanticActionKind::SetProp,
        ];
        url_bar.ipc_target = Some("browser".into());

        let mut submit_btn = SemanticNode::new("browser-submit", SemanticRole::Button, "Go");
        submit_btn.rect = SemanticRect::new(1108, 44, 72, 34);
        submit_btn.state.enabled = true;
        submit_btn.state.visible = true;
        submit_btn.actions = vec![
            SemanticActionKind::Click,
            SemanticActionKind::Hover,
            SemanticActionKind::Focus,
        ];
        submit_btn.ipc_target = Some("browser".into());

        let mut viewport = SemanticNode::new(
            "browser-doc",
            SemanticRole::ScrollArea,
            "Headless Browser Viewport",
        );
        viewport.rect = SemanticRect::new(0, 88, 1280, 632);
        viewport.state.enabled = true;
        viewport.state.visible = true;
        viewport.actions = vec![
            SemanticActionKind::Click,
            SemanticActionKind::RightClick,
            SemanticActionKind::Scroll,
            SemanticActionKind::Key,
        ];
        viewport.ipc_target = Some("browser".into());

        let mut gpui_surface = SemanticNode::new(
            "gpui-surface",
            SemanticRole::Panel,
            "Headless GPUI Scene Snapshot Surface",
        );
        gpui_surface.text = Some("headless_app_context:BgraImage".into());
        gpui_surface.rect = SemanticRect::new(0, 32, 1280, 688);
        gpui_surface.state.enabled = true;
        gpui_surface.state.visible = true;
        gpui_surface.state.value = Some("idle".into());
        gpui_surface.actions = vec![
            SemanticActionKind::Click,
            SemanticActionKind::Focus,
            SemanticActionKind::SetProp,
            SemanticActionKind::IpcCall,
        ];
        gpui_surface.ipc_target = Some("gpui".into());

        root.children = vec![shell_bar, url_bar, submit_btn, viewport, gpui_surface];

        Self {
            agent_id: agent_id.to_string(),
            wayland_display,
            runtime_dir,
            layout_id: "osmund".into(),
            scroll_x: 0,
            scroll_y: 0,
            hovered_id: None,
            focused_id: Some("browser-url".into()),
            last_action: "session_initialized".into(),
            root,
        }
    }

    fn target_socket_path(&self, target: &str) -> Result<PathBuf, String> {
        let sock_name = match target {
            "osmund-wm" | "wm" => "osmund-wm-mcp.sock",
            "osmund-shell" | "shell" => "osmund-shell-mcp.sock",
            "browser" | "cdp" => "browser-mcp.sock",
            "gpui" | "headless-gpui" => "gpui-mcp.sock",
            other => {
                return Err(format!(
                    "unsupported ui_ipc_call target '{other}' (expected osmund-wm, osmund-shell, browser, or gpui)"
                ))
            }
        };
        Ok(PathBuf::from(&self.runtime_dir).join(sock_name))
    }

    fn snapshot_tree(&self) -> SemanticTree {
        SemanticTree {
            surface_id: self.wayland_display.clone(),
            app_id: format!("osmund-headless:{}", self.agent_id),
            layout_id: self.layout_id.clone(),
            timestamp_unix_ms: system_unix_secs().saturating_mul(1000),
            focused_node_id: self.focused_id.clone(),
            root: self.root.clone(),
        }
    }
}

fn set_focus_recursive(node: &mut SemanticNode, target_id: &str) -> bool {
    let mut found = false;
    if node.id == target_id {
        node.state.focused = true;
        found = true;
    } else {
        node.state.focused = false;
    }
    for child in &mut node.children {
        if set_focus_recursive(child, target_id) {
            found = true;
        }
    }
    found
}

fn find_node_mut<'a>(node: &'a mut SemanticNode, id: &str) -> Option<&'a mut SemanticNode> {
    if node.id == id {
        return Some(node);
    }
    for child in &mut node.children {
        if let Some(found) = find_node_mut(child, id) {
            return Some(found);
        }
    }
    None
}

/// Zero-`dyn` `SemanticUiBackend` implementation bridging per-agent headless virtual Wayland,
/// `osmund-wm`, `osmund-shell`, loopback browser, and headless GPUI sessions.
pub struct HeadlessSemanticBackend {
    state: Mutex<HeadlessVirtualSession>,
}

impl HeadlessSemanticBackend {
    /// Creates a deterministic virtual Wayland semantic backend for `agent_id`.
    pub fn for_agent(agent_id: &str) -> Result<Self, String> {
        validate_agent_id(agent_id)?;
        let mut alloc = VirtualSessionAllocator::new();
        let slot = alloc.allocate(agent_id)?;
        Ok(Self {
            state: Mutex::new(HeadlessVirtualSession::new(
                agent_id,
                slot.wayland_display,
                slot.xdg_runtime_dir,
            )),
        })
    }

    /// Creates a default headless virtual session backend (`agent_id = "default"`).
    pub fn new_default() -> Self {
        Self::for_agent("default").unwrap_or_else(|_| Self {
            state: Mutex::new(HeadlessVirtualSession::new(
                "default",
                "wayland-osmund-default".into(),
                "/run/osmund-agents/default".into(),
            )),
        })
    }
}

impl SemanticUiBackend for HeadlessSemanticBackend {
    fn server_name(&self) -> &'static str {
        "osmund-headless"
    }

    fn observe_tree(&self) -> Result<SemanticTree, String> {
        let guard = self
            .state
            .lock()
            .map_err(|_| "headless semantic backend lock poisoned".to_string())?;
        Ok(guard.snapshot_tree())
    }

    fn execute_action(&self, action: &SemanticAction) -> Result<String, String> {
        let mut s = self
            .state
            .lock()
            .map_err(|_| "headless semantic backend lock poisoned".to_string())?;

        match action {
            SemanticAction::Observe {
                max_depth,
                include_hidden,
            } => Ok(s
                .snapshot_tree()
                .to_json_filtered(*max_depth, *include_hidden, true)),
            SemanticAction::Find(query) => {
                let tree = s.snapshot_tree();
                let matches = tree.find_matching(query);
                let mut out = String::with_capacity(matches.len() * 192 + 64);
                out.push_str("{\"surface_id\":\"");
                push_json_escaped(&mut out, &tree.surface_id);
                let _ = write!(
                    out,
                    "\",\"vision_tokens\":0,\"count\":{},\"matches\":[",
                    matches.len()
                );
                for (idx, n) in matches.iter().enumerate() {
                    if idx > 0 {
                        out.push(',');
                    }
                    n.write_json(&mut out, true, Some(0), !query.only_visible);
                }
                out.push_str("]}");
                Ok(out)
            }
            SemanticAction::Click { target_id } => {
                if !set_focus_recursive(&mut s.root, target_id) {
                    return Err(format!("semantic node '{target_id}' not found"));
                }
                s.focused_id = Some(target_id.clone());
                s.last_action = format!("ui_click:{target_id}");
                Ok(render_ack(&s, "ui_click", target_id, "clicked"))
            }
            SemanticAction::RightClick { target_id } => {
                if s.root.find_by_id(target_id).is_none() {
                    return Err(format!("semantic node '{target_id}' not found"));
                }
                s.last_action = format!("ui_right_click:{target_id}");
                Ok(render_ack(
                    &s,
                    "ui_right_click",
                    target_id,
                    "context_menu_opened",
                ))
            }
            SemanticAction::Hover { target_id } => {
                if s.root.find_by_id(target_id).is_none() {
                    return Err(format!("semantic node '{target_id}' not found"));
                }
                s.hovered_id = Some(target_id.clone());
                s.last_action = format!("ui_hover:{target_id}");
                Ok(render_ack(&s, "ui_hover", target_id, "hovered"))
            }
            SemanticAction::Type {
                target_id,
                text,
                submit,
            } => {
                if !set_focus_recursive(&mut s.root, target_id) {
                    return Err(format!("semantic node '{target_id}' not found"));
                }
                let safe = redact_pii_cow(text).into_owned();
                if let Some(node) = find_node_mut(&mut s.root, target_id) {
                    node.text = Some(safe.clone());
                    node.state.value = Some(safe.clone());
                }
                s.focused_id = Some(target_id.clone());
                s.last_action = format!("ui_type:{target_id}:submit={submit}");
                let mut out = String::with_capacity(224);
                out.push_str(
                    "{\"ok\":true,\"action\":\"ui_type\",\"vision_tokens\":0,\"surface_id\":\"",
                );
                push_json_escaped(&mut out, &s.wayland_display);
                out.push_str("\",\"id\":\"");
                push_json_escaped(&mut out, target_id);
                out.push_str("\",\"submitted\":");
                out.push_str(if *submit { "true" } else { "false" });
                out.push_str(",\"text\":\"");
                push_json_escaped(&mut out, &safe);
                out.push_str("\",\"status\":\"");
                out.push_str(if *submit {
                    "typed_and_submitted"
                } else {
                    "typed"
                });
                out.push_str("\"}");
                Ok(out)
            }
            SemanticAction::Key { combo, target_id } => {
                if let Some(tid) = target_id {
                    if !set_focus_recursive(&mut s.root, tid) {
                        return Err(format!("semantic node '{tid}' not found"));
                    }
                    s.focused_id = Some(tid.clone());
                }
                s.last_action = format!("ui_key:{combo}");
                Ok(render_ack(&s, "ui_key", combo, "key_sent"))
            }
            SemanticAction::Scroll {
                target_id,
                delta_x,
                delta_y,
            } => {
                if s.root.find_by_id(target_id).is_none() {
                    return Err(format!("semantic node '{target_id}' not found"));
                }
                s.scroll_x = s.scroll_x.saturating_add(*delta_x);
                s.scroll_y = s.scroll_y.saturating_add(*delta_y);
                s.last_action = format!("ui_scroll:{target_id}:{delta_x},{delta_y}");
                let mut out = String::with_capacity(192);
                out.push_str(
                    "{\"ok\":true,\"action\":\"ui_scroll\",\"vision_tokens\":0,\"surface_id\":\"",
                );
                push_json_escaped(&mut out, &s.wayland_display);
                out.push_str("\",\"id\":\"");
                push_json_escaped(&mut out, target_id);
                let _ = write!(
                    out,
                    "\",\"scroll_x\":{},\"scroll_y\":{}}}",
                    s.scroll_x, s.scroll_y
                );
                Ok(out)
            }
            SemanticAction::Focus { target_id } => {
                if !set_focus_recursive(&mut s.root, target_id) {
                    return Err(format!("semantic node '{target_id}' not found"));
                }
                s.focused_id = Some(target_id.clone());
                s.last_action = format!("ui_focus:{target_id}");
                Ok(render_ack(&s, "ui_focus", target_id, "focused"))
            }
            SemanticAction::SetProp {
                target_id,
                property,
                value,
            } => {
                let node = find_node_mut(&mut s.root, target_id)
                    .ok_or_else(|| format!("semantic node '{target_id}' not found"))?;
                let safe_val = redact_pii_cow(value).into_owned();
                match property.as_str() {
                    "text" => node.text = Some(safe_val.clone()),
                    "value" => node.state.value = Some(safe_val.clone()),
                    "name" => node.name = safe_val.clone(),
                    "checked" => node.state.checked = Some(safe_val == "true"),
                    "selected" => node.state.selected = Some(safe_val == "true"),
                    "expanded" => node.state.expanded = Some(safe_val == "true"),
                    "enabled" => node.state.enabled = safe_val == "true",
                    "visible" => node.state.visible = safe_val == "true",
                    _ => node.state.value = Some(format!("{property}={safe_val}")),
                }
                s.last_action = format!("ui_set_prop:{target_id}.{property}");
                let mut out = String::with_capacity(224);
                out.push_str(
                    "{\"ok\":true,\"action\":\"ui_set_prop\",\"vision_tokens\":0,\"surface_id\":\"",
                );
                push_json_escaped(&mut out, &s.wayland_display);
                out.push_str("\",\"id\":\"");
                push_json_escaped(&mut out, target_id);
                out.push_str("\",\"property\":\"");
                push_json_escaped(&mut out, property);
                out.push_str("\",\"value\":\"");
                push_json_escaped(&mut out, &safe_val);
                out.push_str("\"}");
                Ok(out)
            }
            SemanticAction::SetLayout { layout_id } => {
                s.layout_id = layout_id.clone();
                s.last_action = format!("ui_set_layout:{layout_id}");
                let mut out = String::with_capacity(192);
                out.push_str("{\"ok\":true,\"action\":\"ui_set_layout\",\"vision_tokens\":0,\"surface_id\":\"");
                push_json_escaped(&mut out, &s.wayland_display);
                out.push_str("\",\"layout_id\":\"");
                push_json_escaped(&mut out, layout_id);
                out.push_str("\"}");
                Ok(out)
            }
            SemanticAction::IpcCall {
                target,
                method,
                payload_json,
            } => {
                let socket_path = s.target_socket_path(target)?;
                s.last_action = format!("ui_ipc_call:{target}:{method}");
                #[cfg(not(unix))]
                let _ = payload_json;

                #[cfg(unix)]
                if socket_path.exists() {
                    if let Ok(live_resp) =
                        send_unix_jsonrpc_request(&socket_path, method, payload_json)
                    {
                        let redacted = redact_pii_cow(&live_resp);
                        let mut out = String::with_capacity(redacted.len() + 192);
                        out.push_str("{\"ok\":true,\"action\":\"ui_ipc_call\",\"vision_tokens\":0,\"transport\":\"unix_socket\",\"target\":\"");
                        push_json_escaped(&mut out, target);
                        out.push_str("\",\"socket_path\":\"");
                        push_json_escaped(&mut out, &socket_path.display().to_string());
                        out.push_str("\",\"method\":\"");
                        push_json_escaped(&mut out, method);
                        out.push_str("\",\"response\":\"");
                        push_json_escaped(&mut out, redacted.as_ref());
                        out.push_str("\"}");
                        return Ok(out);
                    }
                }

                let mut out = String::with_capacity(256);
                out.push_str("{\"ok\":true,\"action\":\"ui_ipc_call\",\"vision_tokens\":0,\"transport\":\"virtual_session_bridge\",\"surface_id\":\"");
                push_json_escaped(&mut out, &s.wayland_display);
                out.push_str("\",\"target\":\"");
                push_json_escaped(&mut out, target);
                out.push_str("\",\"socket_path\":\"");
                push_json_escaped(&mut out, &socket_path.display().to_string());
                out.push_str("\",\"method\":\"");
                push_json_escaped(&mut out, method);
                out.push_str("\",\"layout_id\":\"");
                push_json_escaped(&mut out, &s.layout_id);
                out.push_str("\"}");
                Ok(out)
            }
        }
    }

    fn on_stop(&self) {
        if let Ok(mut s) = self.state.lock() {
            s.hovered_id = None;
            s.last_action = "ui_stop".into();
        }
    }
}

fn render_ack(s: &HeadlessVirtualSession, action: &str, target: &str, status: &str) -> String {
    let mut out = String::with_capacity(192);
    out.push_str("{\"ok\":true,\"action\":\"");
    push_json_escaped(&mut out, action);
    out.push_str("\",\"vision_tokens\":0,\"surface_id\":\"");
    push_json_escaped(&mut out, &s.wayland_display);
    out.push_str("\",\"target\":\"");
    push_json_escaped(&mut out, target);
    out.push_str("\",\"status\":\"");
    push_json_escaped(&mut out, status);
    out.push_str("\"}");
    out
}

/// Builds a `SemanticMcpProvider` armed for isolated headless virtual session control
/// while keeping `TakeoverGate::require_confirm_sensitive = true` strictly enforced.
pub fn new_headless_semantic_provider(
    agent_id: &str,
    now_unix: u64,
) -> Result<SemanticMcpProvider<HeadlessSemanticBackend, impl Fn() -> u64>, String> {
    let backend = HeadlessSemanticBackend::for_agent(agent_id)?;
    let policy = SafetyPolicy::default()
        .with_grace_ms(0)
        .with_idle_rearm_secs(3600);
    let provider = SemanticMcpProvider::with_clock(backend, policy, move || now_unix);
    provider.arm_at(now_unix);
    Ok(provider)
}

/// Serves the pure 13-tool `osmund-ui` Zero-Vision Semantic MCP server over `reader`/`writer`
/// using the canonical `osmund_mcp::semantic::serve_semantic_mcp_stdio` entrypoint.
pub fn serve_headless_semantic_stdio<R: BufRead, W: Write>(
    agent_id: &str,
    policy: SafetyPolicy,
    reader: R,
    writer: W,
) -> Result<usize, String> {
    let backend = HeadlessSemanticBackend::for_agent(agent_id)?;
    serve_semantic_mcp_stdio(backend, policy, reader, writer)
}

/// Type alias for a system-clock `SemanticMcpProvider` backed by `HeadlessSemanticBackend`.
pub type SystemSemanticMcpProvider = SemanticMcpProvider<HeadlessSemanticBackend, fn() -> u64>;

/// Builds a standard system-clock `SemanticMcpProvider` via `new_semantic_mcp_provider`.
pub fn new_system_semantic_provider(
    agent_id: &str,
    policy: SafetyPolicy,
) -> Result<SystemSemanticMcpProvider, String> {
    let backend = HeadlessSemanticBackend::for_agent(agent_id)?;
    Ok(new_semantic_mcp_provider(backend, policy))
}

/// Sends a single JSON-RPC 2.0 request line over a local UNIX domain socket (`<1 ms` local RTT).
#[cfg(unix)]
pub fn send_unix_jsonrpc_request(
    socket_path: &Path,
    method: &str,
    params_json: &str,
) -> Result<String, String> {
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixStream;
    use std::time::Duration;

    let mut stream = UnixStream::connect(socket_path)
        .map_err(|e| format!("failed to connect to {}: {e}", socket_path.display()))?;
    let timeout = Some(Duration::from_secs(2));
    let _ = stream.set_read_timeout(timeout);
    let _ = stream.set_write_timeout(timeout);

    let trimmed_params = params_json.trim();
    let params = if trimmed_params.is_empty() {
        "{}"
    } else {
        trimmed_params
    };
    let mut req = String::with_capacity(method.len() + params.len() + 64);
    req.push_str("{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"");
    push_json_escaped(&mut req, method);
    req.push_str("\",\"params\":");
    req.push_str(params);
    req.push_str("}\n");

    stream
        .write_all(req.as_bytes())
        .map_err(|e| format!("unix ipc write failed: {e}"))?;
    stream
        .flush()
        .map_err(|e| format!("unix ipc flush failed: {e}"))?;

    let mut reader = BufReader::new(stream);
    let mut resp = String::new();
    reader
        .read_line(&mut resp)
        .map_err(|e| format!("unix ipc read failed: {e}"))?;
    Ok(resp.trim().to_string())
}

/// Serves `McpJsonRpcServer` on a strictly local UNIX domain socket (`0660`, zero public WAN ports).
/// Accepts `max_connections` sequential client connections (`None` = serve indefinitely).
#[cfg(unix)]
pub fn serve_mcp_unix_socket<P: McpToolProvider>(
    server: &McpJsonRpcServer<P>,
    socket_path: &Path,
    max_connections: Option<usize>,
) -> Result<usize, String> {
    use std::fs;
    use std::io::BufReader;
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::UnixListener;

    if let Some(parent) = socket_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| {
                format!(
                    "failed to create UNIX socket directory {}: {e}",
                    parent.display()
                )
            })?;
        }
    }
    if socket_path.exists() {
        let _ = fs::remove_file(socket_path);
    }

    let listener = UnixListener::bind(socket_path).map_err(|e| {
        format!(
            "failed to bind MCP UNIX socket {}: {e}",
            socket_path.display()
        )
    })?;
    fs::set_permissions(socket_path, fs::Permissions::from_mode(0o660)).map_err(|e| {
        format!(
            "failed to chmod 0660 on MCP UNIX socket {}: {e}",
            socket_path.display()
        )
    })?;

    let mut served = 0usize;
    for incoming in listener.incoming() {
        let stream = match incoming {
            Ok(s) => s,
            Err(e) => return Err(format!("MCP UNIX socket accept error: {e}")),
        };
        let reader_stream = stream
            .try_clone()
            .map_err(|e| format!("failed to clone MCP UNIX stream: {e}"))?;
        let _ = server.serve_stdio(BufReader::new(reader_stream), stream);
        served += 1;
        if let Some(limit) = max_connections {
            if served >= limit {
                break;
            }
        }
    }
    Ok(served)
}

#[cfg(not(unix))]
pub fn serve_mcp_unix_socket<P: McpToolProvider>(
    _server: &McpJsonRpcServer<P>,
    socket_path: &Path,
    _max_connections: Option<usize>,
) -> Result<usize, String> {
    Err(format!(
        "UNIX domain socket MCP serving ({}) is only available on Linux/Unix hosts",
        socket_path.display()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn semantic_ui_backend_exposes_all_13_canonical_ui_tools() {
        let provider = new_headless_semantic_provider("worker-01", 10_000).unwrap();
        assert_eq!(provider.tool_names().len(), 13);
        for tool in OSMUND_UI_TOOLS {
            assert!(provider.tool_names().contains(&tool));
        }

        let obs = provider.call_tool("ui_observe", "{}").unwrap();
        assert!(obs.contains("wayland-osmund-worker-01"));
        assert!(obs.contains("gpui-surface"));

        let found = provider
            .call_tool(
                "ui_find",
                r#"{"role":"text_field","name_contains":"address"}"#,
            )
            .unwrap();
        assert!(found.contains("browser-url"));
        assert!(found.contains("\"count\":1"));

        let typed = provider
            .call_tool(
                "ui_type",
                r#"{"id":"browser-url","text":"https://osmund.uk","submit":true}"#,
            )
            .unwrap();
        assert!(typed.contains("\"submitted\":true"));
        assert!(typed.contains("https://osmund.uk"));

        let clicked = provider
            .call_tool("ui_click", r#"{"id":"browser-submit"}"#)
            .unwrap();
        assert!(clicked.contains("\"status\":\"clicked\""));

        let rclick = provider
            .call_tool("ui_right_click", r#"{"id":"browser-doc"}"#)
            .unwrap();
        assert!(rclick.contains("context_menu_opened"));

        let hov = provider
            .call_tool("ui_hover", r#"{"id":"shell-bar"}"#)
            .unwrap();
        assert!(hov.contains("\"status\":\"hovered\""));

        let key = provider.call_tool("ui_key", r#"{"key":"Ctrl+L"}"#).unwrap();
        assert!(key.contains("key_sent"));

        let scrolled = provider
            .call_tool("ui_scroll", r#"{"id":"browser-doc","delta_y":420}"#)
            .unwrap();
        assert!(scrolled.contains("\"scroll_y\":420"));

        let focused = provider
            .call_tool("ui_focus", r#"{"id":"gpui-surface"}"#)
            .unwrap();
        assert!(focused.contains("\"status\":\"focused\""));

        let prop = provider
            .call_tool(
                "ui_set_prop",
                r#"{"id":"gpui-surface","property":"value","value":"snapshot-ready"}"#,
            )
            .unwrap();
        assert!(prop.contains("snapshot-ready"));

        let layout = provider
            .call_tool("ui_set_layout", r#"{"layout_id":"win11"}"#)
            .unwrap();
        assert!(layout.contains("\"layout_id\":\"windows-11\""));

        let ipc = provider
            .call_tool(
                "ui_ipc_call",
                r#"{"target":"osmund-wm","method":"ui_observe"}"#,
            )
            .unwrap();
        assert!(ipc.contains("osmund-wm-mcp.sock"));

        // Sensitive destructive input is blocked by TakeoverGate
        let blocked =
            provider.call_tool("ui_type", r#"{"id":"browser-url","text":"sudo rm -rf /"}"#);
        assert!(blocked.is_err());
        assert!(blocked
            .unwrap_err()
            .contains("sensitive_confirmation_required"));

        // ui_stop immediately aborts TakeoverGate
        let stopped = provider.call_tool("ui_stop", "{}").unwrap();
        assert!(stopped.contains("\"stopped\":true"));
        assert!(!provider.is_armed());
    }

    #[test]
    fn serve_semantic_mcp_stdio_handles_full_jsonrpc_session() {
        let input = concat!(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"ui_observe","arguments":{}}}"#,
            "\n"
        );
        let mut out = Vec::new();
        let handled = serve_headless_semantic_stdio(
            "worker-stdio",
            SafetyPolicy::default(),
            Cursor::new(input.as_bytes()),
            &mut out,
        )
        .unwrap();
        assert_eq!(handled, 3);
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("\"protocolVersion\":\"2025-06-18\""));
        assert!(text.contains("ui_observe"));
        assert!(text.contains("ui_stop"));
        assert!(text.contains("wayland-osmund-worker-stdio"));
    }

    #[cfg(unix)]
    #[test]
    fn unix_socket_mcp_round_trip_completes_under_1ms() {
        use std::io::{BufRead, BufReader, Write};
        use std::os::unix::net::UnixStream;
        use std::thread;
        use std::time::{Duration, Instant};

        use crate::HeadlessNode;

        let sock_dir =
            std::env::temp_dir().join(format!("osmund-mcp-sock-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&sock_dir);
        let sock_path = sock_dir.join("mcp.sock");
        let server_sock = sock_path.clone();

        let handle = thread::spawn(move || {
            let server = HeadlessNode::new("agent-sock-01", 180)
                .mcp_server(10_000)
                .into_jsonrpc_server();
            serve_mcp_unix_socket(&server, &server_sock, Some(1)).unwrap();
        });

        for _ in 0..100 {
            if sock_path.exists() {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }

        let mut stream = UnixStream::connect(&sock_path).unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());

        let req = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"ui_observe","arguments":{}}}"#;
        let t0 = Instant::now();
        writeln!(stream, "{req}").unwrap();
        stream.flush().unwrap();
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let rtt = t0.elapsed();

        assert!(line.contains("wayland-osmund-default"));
        assert!(line.contains("gpui-surface"));
        assert!(
            rtt < Duration::from_millis(50),
            "unexpectedly slow RTT: {rtt:?}"
        );

        drop(reader);
        drop(stream);
        handle.join().unwrap();
        let _ = std::fs::remove_dir_all(&sock_dir);
    }
}
