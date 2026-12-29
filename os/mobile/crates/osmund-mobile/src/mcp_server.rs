#![forbid(unsafe_code)]
//! Native JSON-RPC 2.0 MCP stdio & sub-millisecond local Unix IPC server for OSmund Mobile
//! (`osmund-mobile mcp`), aligned with `osmund-shell mcp` and `core/crates/osmund-mcp`.
//!
//! Exposes deterministic, zero-vision-token semantic introspection and control over every
//! OSmund Mobile shell widget, compositor layout, quick-settings switch, and app window:
//! `observe`, `find`, `click`, `tap`, `right_click`, `long_press`, `hover`, `type`, `key`,
//! `scroll`, `swipe`, `focus`, `set_prop`, `ipc_call`, `set_layout`, `status`, `stop`.
//!
//! Guarded unconditionally by `osmund_mcp::TakeoverGate`, lock-screen pause, physical
//! touch-yank abort, payment/banking/NFC hard blocks, and automatic PII redaction.

use std::cell::RefCell;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::str::FromStr;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use osmund_core::{push_json_string, redact_pii};
use osmund_mcp::{
    classify_sensitive_action, BlockReason, CancelReason, GateDecision, McpJsonRpcServer,
    McpToolProvider, SafetyPolicy, TakeoverGate, MAX_MCP_MESSAGE_BYTES,
};

use crate::device::DeviceProfile;
use crate::mcp::is_payment_or_banking_surface;
use crate::semantic_ui::{FindQuery, MobileLayoutMode, MobileUiScene};

pub const OSMUND_MOBILE_MCP_SERVER: &str = "osmund-mobile";
pub const OSMUND_MOBILE_MCP_VERSION: &str = "1.0.0";

/// Canonical tool list exposed by `osmund-mobile mcp`.
pub const MOBILE_MCP_TOOLS: [&str; 17] = [
    "observe",
    "find",
    "click",
    "tap",
    "right_click",
    "long_press",
    "hover",
    "type",
    "key",
    "scroll",
    "swipe",
    "focus",
    "set_prop",
    "ipc_call",
    "set_layout",
    "status",
    "stop",
];

struct MobileToolMeta {
    name: &'static str,
    description: &'static str,
    read_only: bool,
    destructive: bool,
    schema_json: &'static str,
}

const MOBILE_TOOL_META: [MobileToolMeta; 17] = [
    MobileToolMeta {
        name: "observe",
        description: "Inspect the live semantic mobile UI tree (0 vision tokens, <1 ms local round-trip, PII/PIN/payment redacted).",
        read_only: true,
        destructive: false,
        schema_json: "{\"type\":\"object\",\"properties\":{}}",
    },
    MobileToolMeta {
        name: "find",
        description: "Query live semantic UI nodes deterministically by id, role, name, text, ipc target, or visibility.",
        read_only: true,
        destructive: false,
        schema_json: "{\"type\":\"object\",\"properties\":{\"id\":{\"type\":\"string\"},\"role\":{\"type\":\"string\"},\"name\":{\"type\":\"string\"},\"text\":{\"type\":\"string\"},\"ipc\":{\"type\":\"string\"},\"visible_only\":{\"type\":\"boolean\"}}}",
    },
    MobileToolMeta {
        name: "click",
        description: "Click a semantic UI target by id or Accessible.name (guarded by TakeoverGate, lock-screen pause & payment block).",
        read_only: false,
        destructive: false,
        schema_json: "{\"type\":\"object\",\"required\":[\"target\"],\"properties\":{\"target\":{\"type\":\"string\"},\"double\":{\"type\":\"boolean\"}}}",
    },
    MobileToolMeta {
        name: "tap",
        description: "Touch-native tap on a semantic UI target (guarded by TakeoverGate, lock-screen pause & payment block).",
        read_only: false,
        destructive: false,
        schema_json: "{\"type\":\"object\",\"required\":[\"target\"],\"properties\":{\"target\":{\"type\":\"string\"},\"double\":{\"type\":\"boolean\"}}}",
    },
    MobileToolMeta {
        name: "right_click",
        description: "Invoke secondary/context menu on a semantic UI target (guarded by TakeoverGate).",
        read_only: false,
        destructive: false,
        schema_json: "{\"type\":\"object\",\"required\":[\"target\"],\"properties\":{\"target\":{\"type\":\"string\"}}}",
    },
    MobileToolMeta {
        name: "long_press",
        description: "Touch-native long press on a semantic UI target to open its context menu (guarded by TakeoverGate).",
        read_only: false,
        destructive: false,
        schema_json: "{\"type\":\"object\",\"required\":[\"target\"],\"properties\":{\"target\":{\"type\":\"string\"},\"duration_ms\":{\"type\":\"integer\"}}}",
    },
    MobileToolMeta {
        name: "hover",
        description: "Hover pointer/stylus over a semantic UI target (guarded by TakeoverGate).",
        read_only: false,
        destructive: false,
        schema_json: "{\"type\":\"object\",\"required\":[\"target\"],\"properties\":{\"target\":{\"type\":\"string\"}}}",
    },
    MobileToolMeta {
        name: "type",
        description: "Type text into a focused or named text field with optional submit=true (blocked on PIN/payment/locked surfaces).",
        read_only: false,
        destructive: false,
        schema_json: "{\"type\":\"object\",\"required\":[\"text\"],\"properties\":{\"target\":{\"type\":\"string\"},\"text\":{\"type\":\"string\"},\"submit\":{\"type\":\"boolean\"}}}",
    },
    MobileToolMeta {
        name: "key",
        description: "Send a deterministic key or shortcut combo (e.g. Return, Escape, BackSpace, Super+L).",
        read_only: false,
        destructive: false,
        schema_json: "{\"type\":\"object\",\"required\":[\"combo\"],\"properties\":{\"combo\":{\"type\":\"string\"}}}",
    },
    MobileToolMeta {
        name: "scroll",
        description: "Scroll a mobile viewport or container deterministically (direction: up|down|left|right, distance_dp).",
        read_only: false,
        destructive: false,
        schema_json: "{\"type\":\"object\",\"required\":[\"direction\"],\"properties\":{\"target\":{\"type\":\"string\"},\"direction\":{\"type\":\"string\"},\"distance_dp\":{\"type\":\"integer\"}}}",
    },
    MobileToolMeta {
        name: "swipe",
        description: "Perform a touch swipe gesture (direction: up|down|left|right, optional edge: top|bottom|left|right).",
        read_only: false,
        destructive: false,
        schema_json: "{\"type\":\"object\",\"required\":[\"direction\"],\"properties\":{\"target\":{\"type\":\"string\"},\"direction\":{\"type\":\"string\"},\"edge\":{\"type\":\"string\"},\"distance_dp\":{\"type\":\"integer\"}}}",
    },
    MobileToolMeta {
        name: "focus",
        description: "Move accessibility/keyboard focus to a semantic UI node.",
        read_only: false,
        destructive: false,
        schema_json: "{\"type\":\"object\",\"required\":[\"target\"],\"properties\":{\"target\":{\"type\":\"string\"}}}",
    },
    MobileToolMeta {
        name: "set_prop",
        description: "Set a safe shell/compositor property (e.g. wifiEnabled, micKillEnabled, liquidGlass, brightness, theme). Rejects lock/NFC/spoofing overrides.",
        read_only: false,
        destructive: false,
        schema_json: "{\"type\":\"object\",\"required\":[\"prop\",\"value\"],\"properties\":{\"prop\":{\"type\":\"string\"},\"value\":{\"type\":\"string\"}}}",
    },
    MobileToolMeta {
        name: "ipc_call",
        description: "Invoke a deterministic OSmund Mobile shell/daemon IPC target (e.g. quickSettings.toggle, appLauncher.launch, sandbox.freeze).",
        read_only: false,
        destructive: false,
        schema_json: "{\"type\":\"object\",\"required\":[\"target\"],\"properties\":{\"target\":{\"type\":\"string\"},\"payload\":{\"type\":\"string\"}}}",
    },
    MobileToolMeta {
        name: "set_layout",
        description: "Switch mobile/convergent Wayland layout mode (portrait-monocle, landscape-split, desktop-tiling).",
        read_only: false,
        destructive: false,
        schema_json: "{\"type\":\"object\",\"required\":[\"mode\"],\"properties\":{\"mode\":{\"type\":\"string\"}}}",
    },
    MobileToolMeta {
        name: "status",
        description: "Read live OSmund Mobile safety gate, layout, theme, and zero-vision IPC status.",
        read_only: true,
        destructive: false,
        schema_json: "{\"type\":\"object\",\"properties\":{}}",
    },
    MobileToolMeta {
        name: "stop",
        description: "Immediately abort mobile automation, disarm TakeoverGate, clear hover/menus, and disarm NFC.",
        read_only: false,
        destructive: false,
        schema_json: "{\"type\":\"object\",\"properties\":{}}",
    },
];

struct MobileMcpInner {
    scene: MobileUiScene,
    gate: TakeoverGate,
    clock_override_unix: Option<u64>,
    action_count: u64,
}

impl MobileMcpInner {
    fn now_unix(&self) -> u64 {
        self.clock_override_unix.unwrap_or_else(|| {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(1_767_000_000)
        })
    }

    fn authorize_mutation(
        &mut self,
        tool_name: &str,
        target_hint: &str,
        args_json: &str,
    ) -> Result<(), String> {
        let now = self.now_unix();
        if self.scene.screen_locked && self.gate.policy().pause_on_lock_screen {
            self.gate.on_lock_screen();
            return Err("paused while phone screen is locked".into());
        }
        if self.scene.active_window_is_sensitive() {
            return Err(
                "hard-blocked: MCP automation is forbidden while a payment/banking/wallet window is active"
                    .into(),
            );
        }
        if is_protected_mobile_target(target_hint) {
            return Err(format!(
                "hard-blocked: target '{target_hint}' touches protected payment/PIN/NFC/attestation controls"
            ));
        }
        let classifier_tool = if tool_name == "type" {
            "computer_type"
        } else {
            tool_name
        };
        let sensitive_class = classify_sensitive_action(classifier_tool, args_json);
        match self
            .gate
            .evaluate(now, self.scene.screen_locked, sensitive_class.is_some())
        {
            GateDecision::Allow => {
                self.gate.touch_activity(now);
                self.action_count += 1;
                Ok(())
            }
            GateDecision::RequireGraceCountdown { duration_ms } => Err(format!(
                "blocked by TakeoverGate: {duration_ms}ms human takeover grace countdown required (arm gate first)"
            )),
            GateDecision::RequireConfirmation => Err(format!(
                "blocked by TakeoverGate: explicit human confirmation required for sensitive target '{target_hint}'"
            )),
            GateDecision::Blocked(BlockReason::ScreenLocked) => {
                Err("paused while phone screen is locked".into())
            }
            GateDecision::Blocked(BlockReason::Aborted(reason)) => {
                Err(format!("aborted by human override ({reason:?})"))
            }
            GateDecision::Blocked(BlockReason::McpControlDisabled) => {
                Err("MCP mobile control disabled by safety policy".into())
            }
            GateDecision::Blocked(other) => {
                Err(format!("blocked by TakeoverGate: {other:?}"))
            }
        }
    }
}

/// Zero-`dyn` `McpToolProvider` driving `MobileUiScene` behind `TakeoverGate`.
pub struct MobileMcpProvider {
    inner: RefCell<MobileMcpInner>,
}

impl MobileMcpProvider {
    pub fn new(scene: MobileUiScene, policy: SafetyPolicy) -> Self {
        Self {
            inner: RefCell::new(MobileMcpInner {
                scene,
                gate: TakeoverGate::new(policy),
                clock_override_unix: None,
                action_count: 0,
            }),
        }
    }

    /// Sets deterministic clock for reproducible tests/benchmarks.
    pub fn set_clock_unix(&self, now_unix: u64) {
        self.inner.borrow_mut().clock_override_unix = Some(now_unix);
    }

    /// Arms the `TakeoverGate` after human consent / completed grace countdown.
    pub fn arm(&self, now_unix: u64) {
        self.inner.borrow_mut().gate.mark_armed(now_unix);
    }

    /// Arms using current system clock (for interactive `--arm-now` CLI sessions).
    pub fn arm_now(&self) {
        let now = self.inner.borrow().now_unix();
        self.inner.borrow_mut().gate.mark_armed(now);
    }

    /// Physical human PIN unlock (never exposed as an MCP tool).
    pub fn unlock_with_physical_pin(&self) {
        let mut inner = self.inner.borrow_mut();
        inner.scene.unlock_with_physical_pin();
        inner.gate.stop_and_rearm();
    }

    /// Locks the phone and cancels any active automation immediately.
    pub fn lock_screen(&self) {
        let mut inner = self.inner.borrow_mut();
        inner.scene.lock_screen();
        inner.gate.on_lock_screen();
    }

    /// Physical human finger touch immediately aborts AI automation (touch-yank override).
    pub fn on_physical_touch_interrupt(&self) {
        let mut inner = self.inner.borrow_mut();
        inner.gate.cancel(CancelReason::MouseMoved);
        inner.scene.hovered_node_id = None;
    }

    /// Opens an application window (e.g., to test banking surface hard-block or text entry).
    pub fn open_app(&self, app_id: &str, title: &str, ecosystem: &str, sandboxed: bool) {
        self.inner
            .borrow_mut()
            .scene
            .open_app(app_id, title, ecosystem, sandboxed);
    }

    /// Returns a cloned snapshot of the current `MobileUiScene`.
    pub fn scene_snapshot(&self) -> MobileUiScene {
        self.inner.borrow().scene.clone()
    }
}

impl McpToolProvider for MobileMcpProvider {
    fn server_name(&self) -> &'static str {
        OSMUND_MOBILE_MCP_SERVER
    }

    fn tool_names(&self) -> Vec<&'static str> {
        MOBILE_MCP_TOOLS.to_vec()
    }

    fn call_tool(&self, name: &str, args_json: &str) -> Result<String, String> {
        match name {
            "observe" => {
                let inner = self.inner.borrow();
                let tree = inner.scene.render_tree_json();
                inner.scene.sync_tree_snapshot(&tree);
                Ok(tree)
            }
            "find" => {
                let query = FindQuery {
                    id: json_str_field(args_json, "id"),
                    role: json_str_field(args_json, "role"),
                    name: json_str_field(args_json, "name"),
                    text: json_str_field(args_json, "text"),
                    ipc: json_str_field(args_json, "ipc"),
                    visible_only: json_bool_field(args_json, "visible_only").unwrap_or(false),
                };
                let matches = self.inner.borrow().scene.find_nodes(&query);
                let mut out = String::with_capacity(matches.len() * 192 + 48);
                out.push_str(&format!("{{\"count\":{},\"matches\":[", matches.len()));
                for (idx, node) in matches.iter().enumerate() {
                    if idx > 0 {
                        out.push(',');
                    }
                    node.push_json(&mut out);
                }
                out.push_str("]}");
                Ok(out)
            }
            "status" => {
                let inner = self.inner.borrow();
                let now = inner.now_unix();
                let mut out = String::with_capacity(256);
                out.push_str("{\"server\":\"osmund-mobile\",\"device\":");
                push_json_string(&mut out, &inner.scene.device_codename);
                out.push_str(&format!(
                    ",\"screen_locked\":{},\"gate_armed\":{},\"aborted\":{},\"layout\":\"{}\",\"theme\":",
                    inner.scene.screen_locked,
                    inner.gate.is_armed(now),
                    inner.gate.aborted_reason().is_some(),
                    inner.scene.layout_mode.as_str(),
                ));
                push_json_string(&mut out, &inner.scene.theme_id);
                out.push_str(&format!(
                    ",\"liquid_glass\":{},\"actions_executed\":{},\"zero_vision_tokens\":true}}",
                    inner.scene.effective_glass(),
                    inner.action_count
                ));
                Ok(out)
            }
            "stop" => {
                let mut inner = self.inner.borrow_mut();
                inner.gate.stop_and_rearm();
                inner.scene.hovered_node_id = None;
                inner.scene.context_menu_target = None;
                inner.scene.nfc_armed = false;
                Ok("{\"ok\":true,\"action\":\"stop\",\"gate_disarmed\":true}".into())
            }
            "click" | "tap" => {
                let target = json_str_field(args_json, "target")
                    .ok_or_else(|| format!("'{name}' requires string argument 'target'"))?;
                let double = json_bool_field(args_json, "double").unwrap_or(false);
                let mut inner = self.inner.borrow_mut();
                inner.authorize_mutation(name, &target, args_json)?;
                inner.scene.click_or_tap(&target, double, false)
            }
            "right_click" | "long_press" => {
                let target = json_str_field(args_json, "target")
                    .ok_or_else(|| format!("'{name}' requires string argument 'target'"))?;
                let mut inner = self.inner.borrow_mut();
                inner.authorize_mutation(name, &target, args_json)?;
                inner.scene.click_or_tap(&target, false, true)
            }
            "hover" => {
                let target = json_str_field(args_json, "target")
                    .ok_or_else(|| "'hover' requires string argument 'target'".to_string())?;
                let mut inner = self.inner.borrow_mut();
                inner.authorize_mutation(name, &target, args_json)?;
                inner.scene.hover(&target)
            }
            "focus" => {
                let target = json_str_field(args_json, "target")
                    .ok_or_else(|| "'focus' requires string argument 'target'".to_string())?;
                let mut inner = self.inner.borrow_mut();
                inner.authorize_mutation(name, &target, args_json)?;
                inner.scene.focus(&target)
            }
            "type" => {
                let text = json_str_field(args_json, "text")
                    .ok_or_else(|| "'type' requires string argument 'text'".to_string())?;
                let target = json_str_field(args_json, "target");
                let submit = json_bool_field(args_json, "submit").unwrap_or(false);
                let mut inner = self.inner.borrow_mut();
                inner.authorize_mutation(
                    name,
                    target.as_deref().unwrap_or("focused"),
                    args_json,
                )?;
                inner.scene.type_text(target.as_deref(), &text, submit)
            }
            "key" => {
                let combo = json_str_field(args_json, "combo")
                    .ok_or_else(|| "'key' requires string argument 'combo'".to_string())?;
                let mut inner = self.inner.borrow_mut();
                inner.authorize_mutation(name, &combo, args_json)?;
                let res = inner.scene.press_key(&combo)?;
                if inner.scene.screen_locked {
                    inner.gate.on_lock_screen();
                }
                Ok(res)
            }
            "scroll" | "swipe" => {
                let direction = json_str_field(args_json, "direction")
                    .ok_or_else(|| format!("'{name}' requires string argument 'direction'"))?;
                let target = json_str_field(args_json, "target");
                let edge = json_str_field(args_json, "edge");
                let distance_dp = json_i32_field(args_json, "distance_dp").unwrap_or(240);
                let mut inner = self.inner.borrow_mut();
                inner.authorize_mutation(
                    name,
                    target.as_deref().unwrap_or("viewport"),
                    args_json,
                )?;
                inner.scene.scroll_or_swipe(
                    target.as_deref(),
                    &direction,
                    distance_dp,
                    edge.as_deref(),
                )
            }
            "set_prop" => {
                let prop = json_str_field(args_json, "prop")
                    .ok_or_else(|| "'set_prop' requires string argument 'prop'".to_string())?;
                let value = json_scalar_field(args_json, "value")
                    .ok_or_else(|| "'set_prop' requires argument 'value'".to_string())?;
                let mut inner = self.inner.borrow_mut();
                inner.authorize_mutation(name, &prop, args_json)?;
                inner.scene.set_prop(&prop, &value)
            }
            "ipc_call" => {
                let target = json_str_field(args_json, "target")
                    .ok_or_else(|| "'ipc_call' requires string argument 'target'".to_string())?;
                let payload = json_str_field(args_json, "payload").unwrap_or_default();
                let mut inner = self.inner.borrow_mut();
                inner.authorize_mutation(name, &target, args_json)?;
                if !payload.is_empty() && is_protected_mobile_target(&payload) {
                    return Err(format!(
                        "hard-blocked: IPC payload '{payload}' references a protected payment/banking surface"
                    ));
                }
                let res = inner.scene.ipc_call(&target, &payload)?;
                if inner.scene.screen_locked {
                    inner.gate.on_lock_screen();
                }
                Ok(res)
            }
            "set_layout" => {
                let mode_str = json_str_field(args_json, "mode")
                    .ok_or_else(|| "'set_layout' requires string argument 'mode'".to_string())?;
                let mode = MobileLayoutMode::from_str(&mode_str)?;
                let mut inner = self.inner.borrow_mut();
                inner.authorize_mutation(name, "compositor.setLayout", args_json)?;
                inner.scene.set_layout(mode)
            }
            other => Err(format!("unknown mobile MCP tool '{other}'")),
        }
    }
}

/// Full JSON-RPC 2.0 MCP server for OSmund Mobile built on `osmund_mcp::McpJsonRpcServer`,
/// emitting rich `tools/list` schemas & annotations while enforcing 4 MiB DoS caps and PII redaction.
pub struct MobileMcpServer {
    core: McpJsonRpcServer<MobileMcpProvider>,
}

impl MobileMcpServer {
    pub fn new(scene: MobileUiScene, policy: SafetyPolicy) -> Self {
        let provider = MobileMcpProvider::new(scene, policy);
        let core = McpJsonRpcServer::new(provider)
            .with_server_version(OSMUND_MOBILE_MCP_VERSION)
            .with_pii_redaction(true);
        Self { core }
    }

    #[inline]
    pub fn provider(&self) -> &MobileMcpProvider {
        self.core.provider()
    }

    /// Processes a single JSON-RPC 2.0 request (zero-vision, < 1 ms local round-trip).
    pub fn handle_message(&self, raw_json: &str) -> Option<String> {
        let trimmed = raw_json.trim();
        if trimmed.is_empty() {
            return None;
        }
        // Enrich `tools/list` with full descriptions, annotations & JSON Schema properties
        if trimmed.contains("\"tools/list\"") {
            if let Some(method) = json_str_field(trimmed, "method") {
                if method == "tools/list" {
                    let id_raw = json_raw_field(trimmed, "id")?;
                    return Some(render_mobile_tools_list(id_raw));
                }
            }
        }
        self.core.handle_message(trimmed)
    }

    /// Serves JSON-RPC 2.0 MCP requests over stdio (both NDJSON and `Content-Length` framing).
    pub fn serve_stdio<R: BufRead, W: Write>(
        &self,
        mut reader: R,
        mut writer: W,
    ) -> Result<usize, String> {
        let mut handled = 0usize;
        let mut line = String::new();

        loop {
            line.clear();
            let n = reader
                .read_line(&mut line)
                .map_err(|e| format!("stdio read failed: {e}"))?;
            if n == 0 {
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
                    .map_err(|_| format!("invalid Content-Length: {len_str}"))?;
                if content_len > MAX_MCP_MESSAGE_BYTES {
                    return Err(format!(
                        "Content-Length {content_len} exceeds {MAX_MCP_MESSAGE_BYTES}"
                    ));
                }
                loop {
                    line.clear();
                    let hdr = reader
                        .read_line(&mut line)
                        .map_err(|e| format!("header read failed: {e}"))?;
                    if hdr == 0 || line.trim().is_empty() {
                        break;
                    }
                }
                let mut body = vec![0u8; content_len];
                reader
                    .read_exact(&mut body)
                    .map_err(|e| format!("body read failed: {e}"))?;
                let payload = String::from_utf8(body)
                    .map_err(|_| "MCP body is not valid UTF-8".to_string())?;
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

    /// Serves a single local Unix domain socket connection (sub-ms IPC for shell/agents).
    #[cfg(unix)]
    pub fn serve_unix_socket(
        &self,
        socket_path: impl AsRef<Path>,
        max_connections: Option<usize>,
    ) -> Result<usize, String> {
        use std::os::unix::net::UnixListener;

        let path = socket_path.as_ref();
        if path.exists() {
            let _ = std::fs::remove_file(path);
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("failed to create socket dir: {e}"))?;
        }
        let listener =
            UnixListener::bind(path).map_err(|e| format!("unix socket bind failed: {e}"))?;
        let mut total = 0usize;
        let mut conns = 0usize;
        for stream in listener.incoming() {
            let stream = stream.map_err(|e| format!("socket accept failed: {e}"))?;
            let read_stream = stream
                .try_clone()
                .map_err(|e| format!("socket clone failed: {e}"))?;
            let reader = BufReader::new(read_stream);
            total += self.serve_stdio(reader, stream)?;
            conns += 1;
            if let Some(limit) = max_connections {
                if conns >= limit {
                    break;
                }
            }
        }
        Ok(total)
    }
}

/// Runs a comprehensive end-to-end JSON-RPC 2.0 MCP & semantic UI self-test (also executed
/// inside the booted QEMU ARM64 OSmund Mobile VM) verifying all tools, lock-screen & payment
/// hard blocks, PII redaction, and `< 1 ms` local round-trip latency.
pub fn run_mcp_selftest(device: &DeviceProfile) -> Result<String, String> {
    let scene = MobileUiScene::for_device(device);
    let server = MobileMcpServer::new(scene, SafetyPolicy::default());
    server.provider().set_clock_unix(1_767_000_000);

    // 1. Initialize & tools/list
    let init = server
        .handle_message(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}"#,
        )
        .ok_or("missing initialize response")?;
    if !init.contains("\"osmund-mobile\"") || !init.contains("\"2025-06-18\"") {
        return Err(format!("unexpected initialize response: {init}"));
    }

    let list = server
        .handle_message(r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#)
        .ok_or("missing tools/list response")?;
    for tool in MOBILE_MCP_TOOLS {
        if !list.contains(&format!("\"{tool}\"")) {
            return Err(format!("tools/list missing '{tool}'"));
        }
    }

    // 2. While locked: observe works (PIN redacted), mutating tap MUST be blocked!
    let obs_locked = server
        .handle_message(r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"observe","arguments":{}}}"#)
        .ok_or("missing locked observe response")?;
    if !obs_locked.contains("REDACTED_PIN_SURFACE") {
        return Err("locked observe must redact PIN surface".into());
    }
    let blocked_tap = server
        .handle_message(r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"tap","arguments":{"target":"dock-privacy"}}}"#)
        .ok_or("missing blocked tap response")?;
    if !blocked_tap.contains("\"isError\":true") {
        return Err("tap must be blocked while phone screen is locked".into());
    }

    // 3. Physical human unlock + arm TakeoverGate -> verify deterministic actions & < 1 ms latency
    server.provider().unlock_with_physical_pin();
    server.provider().arm(1_767_000_000);

    let t0 = Instant::now();
    let calls = [
        r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"observe","arguments":{}}}"#,
        r#"{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"find","arguments":{"role":"toggle","ipc":"quickSettings.wifi"}}}"#,
        r#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"tap","arguments":{"target":"dock-privacy"}}}"#,
        r#"{"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"set_prop","arguments":{"prop":"micKillEnabled","value":"true"}}}"#,
        r#"{"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"ipc_call","arguments":{"target":"appLauncher.launch","payload":"uk.osmund.terminal"}}}"#,
        r#"{"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"type","arguments":{"target":"active-app-input","text":"uname -a","submit":true}}}"#,
        r#"{"jsonrpc":"2.0","id":11,"method":"tools/call","params":{"name":"swipe","arguments":{"direction":"up","distance_dp":220}}}"#,
        r#"{"jsonrpc":"2.0","id":12,"method":"tools/call","params":{"name":"set_layout","arguments":{"mode":"landscape-split"}}}"#,
    ];
    for req in calls {
        let resp = server
            .handle_message(req)
            .ok_or("missing MCP tool response")?;
        if resp.contains("\"isError\":true") {
            return Err(format!("unexpected tool error for {req}: {resp}"));
        }
    }
    let elapsed_us = t0.elapsed().as_micros();
    let avg_us = (elapsed_us as f64) / (calls.len() as f64);

    // 4. Verify NFC payment arming & lock-bypass remain unconditionally hard-blocked
    let nfc_block = server
        .handle_message(r#"{"jsonrpc":"2.0","id":13,"method":"tools/call","params":{"name":"ipc_call","arguments":{"target":"wallet.armNfc"}}}"#)
        .ok_or("missing nfc block response")?;
    if !nfc_block.contains("\"isError\":true") {
        return Err("wallet.armNfc must be unconditionally hard-blocked".into());
    }

    // 5. Verify physical touch-yank immediately aborts automation
    server.provider().on_physical_touch_interrupt();
    let yank_block = server
        .handle_message(r#"{"jsonrpc":"2.0","id":14,"method":"tools/call","params":{"name":"tap","arguments":{"target":"dock-apps"}}}"#)
        .ok_or("missing touch-yank response")?;
    if !yank_block.contains("\"isError\":true") {
        return Err("physical touch-yank must immediately abort MCP automation".into());
    }

    // Clean stop
    let _ = server.handle_message(
        r#"{"jsonrpc":"2.0","id":15,"method":"tools/call","params":{"name":"stop","arguments":{}}}"#,
    );

    if avg_us >= 1000.0 {
        return Err(format!(
            "MCP local round-trip {avg_us:.1} us exceeded 1000 us (<1 ms) budget"
        ));
    }

    Ok(format!(
        "MCP_SELFTEST_OK: device={} tools={} avg_roundtrip_us={avg_us:.1} (<1000us) zero_vision_tokens=true lock_pause=enforced payment_block=enforced pii_redacted=true",
        device.codename,
        MOBILE_MCP_TOOLS.len()
    ))
}

fn render_mobile_tools_list(id_raw: &str) -> String {
    let mut out = String::with_capacity(MOBILE_TOOL_META.len() * 240 + 64);
    out.push_str("{\"jsonrpc\":\"2.0\",\"id\":");
    out.push_str(id_raw);
    out.push_str(",\"result\":{\"tools\":[");
    for (idx, meta) in MOBILE_TOOL_META.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        out.push_str("{\"name\":");
        push_json_string(&mut out, meta.name);
        out.push_str(",\"description\":");
        push_json_string(&mut out, meta.description);
        out.push_str(&format!(
            ",\"annotations\":{{\"readOnlyHint\":{},\"destructiveHint\":{}}},\"inputSchema\":{}",
            meta.read_only, meta.destructive, meta.schema_json
        ));
        out.push('}');
    }
    out.push_str("]}}");
    out
}

fn is_protected_mobile_target(target: &str) -> bool {
    let lower = target.to_ascii_lowercase();
    if is_payment_or_banking_surface(&lower)
        && lower != "wallet-passes"
        && lower != "wallet.openpasses"
    {
        return true;
    }
    const BLOCKED_TARGETS: [&str; 12] = [
        "nfc-arm",
        "nfc.arm",
        "wallet.armnfc",
        "quicksettings.nfc",
        "qs-nfc-toggle",
        "lock-pin",
        "lockscreen.unlock",
        "screenlocked",
        "screen_locked",
        "enteredpin",
        "forbid_integrity_spoofing",
        "spoofing",
    ];
    BLOCKED_TARGETS.iter().any(|m| lower.contains(m))
}

/// Renders the redacted summary of a tool call for diagnostics.
pub fn redact_diagnostic(msg: &str) -> String {
    redact_pii(msg)
}

// --- Zero-dependency JSON field extractors (matching osmund-mcp zero-dep architecture) ---

fn json_raw_field<'a>(obj: &'a str, key: &str) -> Option<&'a str> {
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
        let key_end = scan_string_end(bytes, i)?;
        let raw_key = &obj[i + 1..key_end - 1];
        i = skip_ws(bytes, key_end);
        if bytes.get(i).copied() != Some(b':') {
            return None;
        }
        i = skip_ws(bytes, i + 1);
        let val_start = i;
        let val_end = scan_value_end(bytes, val_start)?;
        if raw_key == key {
            return Some(&obj[val_start..val_end]);
        }
        i = val_end;
    }
}

fn json_str_field(obj: &str, key: &str) -> Option<String> {
    let raw = json_raw_field(obj, key)?;
    parse_json_string(raw)
}

fn json_scalar_field(obj: &str, key: &str) -> Option<String> {
    let raw = json_raw_field(obj, key)?;
    if raw.starts_with('"') {
        parse_json_string(raw)
    } else {
        Some(raw.to_string())
    }
}

fn json_bool_field(obj: &str, key: &str) -> Option<bool> {
    match json_raw_field(obj, key)? {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

fn json_i32_field(obj: &str, key: &str) -> Option<i32> {
    json_raw_field(obj, key)?.parse::<i32>().ok()
}

fn skip_ws(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    i
}

fn scan_string_end(bytes: &[u8], start: usize) -> Option<usize> {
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

fn scan_value_end(bytes: &[u8], start: usize) -> Option<usize> {
    let first = *bytes.get(start)?;
    match first {
        b'"' => scan_string_end(bytes, start),
        b'{' | b'[' => {
            let mut depth = 0usize;
            let mut i = start;
            while i < bytes.len() {
                match bytes[i] {
                    b'"' => {
                        i = scan_string_end(bytes, i)?;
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

fn parse_json_string(raw: &str) -> Option<String> {
    if !raw.starts_with('"') || !raw.ends_with('"') || raw.len() < 2 {
        return None;
    }
    let inner = &raw[1..raw.len() - 1];
    if !inner.as_bytes().contains(&b'\\') {
        return Some(inner.to_string());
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
    Some(out)
}
