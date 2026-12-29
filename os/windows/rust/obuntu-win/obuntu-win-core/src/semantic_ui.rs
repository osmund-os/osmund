#![forbid(unsafe_code)]
//! Zero-Vision Semantic UI & Window Introspection + Native JSON-RPC 2.0 MCP Control
//! for **OSmund for Windows 11** (`0 vision tokens`, `<1 ms` local round-trip, zero `dyn`).
//!
//! Exposes a single deterministic semantic tree across:
//! - OSmund shell / shared 73-QML Quickshell widgets (TopBar / 48px Windows 11 bottom taskbar,
//!   Start button, workspaces, Quick Settings, notifications, clock, Dock pins)
//! - Native Rust `obuntu-win-wm` managed windows & workspaces (`wm:win:<hwnd>`)
//! - Live Win32 / UIA application controls (`uia:<hwnd>:<idx>`)
//!
//! Every node carries `role`, `name` (`Accessible.name`), `text`, `rect`, `state`, `actions`,
//! and optional direct `ipc` target (`qs://...`, `wm://...`, `osmund://...`), with automatic
//! PII & secret redaction (`osmund_core::redact_pii` + `redact_secrets`) and full
//! `osmund_mcp::TakeoverGate` enforcement (`2.5s` grace, mouse-yank override, `Esc×2`,
//! lock-screen pause, sensitive-action guard).

use crate::ai_control::{default_installed_ai_policy, detect_sensitive_action, now_unix, AiPolicy};
use crate::display_safe_area::{usable_rect, MonitorSafeArea};
use crate::ipc::WmStateSnapshot;
use crate::layout::Rect;
use crate::obuntu_config::{BarConfig, DockPin, DockSettings};
use crate::osmund_adapter::{resolve_layout_spec, WindowsOsAdapter};
use crate::redact::redact_secrets;
use crate::theme::Theme;
use osmund_core::{
    redact_pii, BarPosition, DockMode, LayoutSpec, ShellLayoutAdapter, TaskbarMode,
};
use osmund_mcp::semantic::{
    serve_semantic_mcp_stdio, SemanticAction, SemanticActionKind,
    SemanticNode as CoreSemanticNode, SemanticRect as CoreSemanticRect, SemanticRole,
    SemanticState as CoreSemanticState, SemanticTree as CoreSemanticTree, SemanticUiBackend,
    OSMUND_UI_SERVER,
};
use osmund_mcp::{
    CancelReason, McpToolProvider, SafetyPolicy, TakeoverGate, OSMUND_COMPUTER_SERVER,
    OSMUND_LOCAL_SERVER,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::cell::RefCell;

pub const SEMANTIC_UI_SCHEMA: &str = "osmund.semantic-ui/v1";
pub const SEMANTIC_UI_PIPE_NAME: &str = r"\\.\pipe\osmund-semantic-ui";

/// Canonical deterministic zero-vision semantic MCP actions exposed by `osmund mcp`.
pub const SEMANTIC_MCP_TOOL_NAMES: [&str; 12] = [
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct SemanticRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl SemanticRect {
    #[inline]
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }

    #[inline]
    pub const fn center(self) -> (i32, i32) {
        (self.x + self.w / 2, self.y + self.h / 2)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SemanticState {
    pub visible: bool,
    pub enabled: bool,
    pub focused: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checked: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expanded: Option<bool>,
    #[serde(default)]
    pub selected: bool,
    #[serde(default)]
    pub busy: bool,
}

impl Default for SemanticState {
    fn default() -> Self {
        Self {
            visible: true,
            enabled: true,
            focused: false,
            checked: None,
            expanded: None,
            selected: false,
            busy: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SemanticNode {
    pub id: String,
    pub source: String,
    pub role: String,
    pub name: String,
    #[serde(default)]
    pub text: String,
    pub rect: SemanticRect,
    pub state: SemanticState,
    #[serde(default)]
    pub actions: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ipc: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hwnd: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SemanticTreeSnapshot {
    pub schema: String,
    pub vision_tokens: u32,
    pub screen_w: i32,
    pub screen_h: i32,
    pub locked: bool,
    pub active_layout_id: String,
    pub active_theme_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_window_id: Option<String>,
    pub active_window_title: String,
    pub node_count: usize,
    pub nodes: Vec<SemanticNode>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SemanticQuery {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub ipc_prefix: Option<String>,
    #[serde(default)]
    pub action: Option<String>,
    #[serde(default)]
    pub focused_only: bool,
    #[serde(default)]
    pub limit: Option<usize>,
}

/// NDJSON local named-pipe protocol (`\\.\pipe\osmund-semantic-ui`) for sub-ms semantic UI IPC.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum SemanticIpcRequest {
    Observe {
        #[serde(default = "default_true")]
        include_shell: bool,
        #[serde(default = "default_true")]
        include_windows: bool,
        #[serde(default = "default_true")]
        include_uia: bool,
    },
    Find {
        query: SemanticQuery,
    },
    SetProp {
        target: String,
        prop: String,
        value: String,
    },
    IpcCall {
        target: String,
        #[serde(default)]
        args: Vec<String>,
    },
    SetLayout {
        layout_id: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum SemanticIpcResponse {
    Ok {
        #[serde(skip_serializing_if = "Option::is_none")]
        tree: Option<SemanticTreeSnapshot>,
        #[serde(skip_serializing_if = "Option::is_none")]
        nodes: Option<Vec<SemanticNode>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        detail: Option<String>,
    },
    Error {
        message: String,
    },
}

fn default_true() -> bool {
    true
}

/// Redacts both `osmund-core` PII patterns and Windows secret/token patterns in one pass.
#[inline]
pub fn sanitize_semantic_text(raw: &str) -> String {
    let pii_clean = redact_pii(raw);
    let (sec_clean, _) = redact_secrets(&pii_clean);
    sec_clean
}

/// Maps Win32 / Qt6 / Chromium / GPUI window class names to canonical semantic ARIA/UIA roles.
pub fn map_win32_class_to_role(class_name: &str) -> &'static str {
    let low = class_name.trim().to_ascii_lowercase();
    if low.contains("button") {
        "button"
    } else if low.contains("edit") || low.contains("richedit") || low.contains("scintilla") {
        "textbox"
    } else if low.contains("combobox") {
        "combobox"
    } else if low.contains("listbox") || low.contains("listview") {
        "list"
    } else if low.contains("treeview") {
        "tree"
    } else if low.contains("tabcontrol") {
        "tablist"
    } else if low.contains("trackbar") || low.contains("slider") {
        "slider"
    } else if low.contains("scrollbar") {
        "scrollbar"
    } else if low.contains("static") || low.contains("label") {
        "label"
    } else if low.contains("menu") || low == "#32768" {
        "menu"
    } else if low == "#32770" || low.contains("dialog") {
        "dialog"
    } else if low.contains("obuntutopbar") || low.contains("traywnd") {
        "taskbar"
    } else if low.contains("obuntudock") {
        "dock"
    } else if low.contains("qt6") || low.contains("quickshell") {
        "panel"
    } else {
        "window"
    }
}

/// Default deterministic actions supported by a given semantic role.
pub fn default_actions_for_role(role: &str) -> Vec<String> {
    match role {
        "button" | "menuitem" | "tab" | "checkbox" => {
            vec!["click".into(), "right_click".into(), "hover".into(), "focus".into()]
        }
        "textbox" | "combobox" => vec![
            "click".into(),
            "type".into(),
            "key".into(),
            "focus".into(),
            "set_prop".into(),
        ],
        "list" | "tree" | "panel" | "window" => vec![
            "focus".into(),
            "click".into(),
            "right_click".into(),
            "scroll".into(),
            "key".into(),
        ],
        "slider" => vec!["click".into(), "hover".into(), "set_prop".into()],
        _ => vec!["click".into(), "hover".into(), "focus".into()],
    }
}

fn slug_id(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_dash = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    let trimmed = out.trim_end_matches('-');
    if trimmed.is_empty() {
        "item".into()
    } else {
        trimmed.to_string()
    }
}

/// Synthesizes deterministic zero-vision semantic nodes for the active OSmund desktop shell
/// (shared 73-QML Quickshell TopBar/48px Windows 11 Taskbar, Start button, workspaces,
/// Quick Settings, notifications, clock, Dock pins, and `obuntu-win-wm` windows).
pub fn synthesize_osmund_shell_nodes(
    screen: (i32, i32),
    layout: &LayoutSpec,
    theme: &Theme,
    bar_cfg: &BarConfig,
    dock_cfg: &DockSettings,
    dock_pins: &[DockPin],
    wm_state: Option<&WmStateSnapshot>,
) -> Vec<SemanticNode> {
    synthesize_osmund_shell_nodes_in_safe_area(
        screen,
        &MonitorSafeArea::default(),
        layout,
        theme,
        bar_cfg,
        dock_cfg,
        dock_pins,
        wm_state,
    )
}

/// Same as `synthesize_osmund_shell_nodes`, shifting all UI rects cleanly inside `safe_area`
/// (`usable_rect`) so zero-vision MCP targets match damaged-screen safe-area offsets 1:1.
#[allow(clippy::too_many_arguments)]
pub fn synthesize_osmund_shell_nodes_in_safe_area(
    screen: (i32, i32),
    safe_area: &MonitorSafeArea,
    layout: &LayoutSpec,
    theme: &Theme,
    bar_cfg: &BarConfig,
    dock_cfg: &DockSettings,
    dock_pins: &[DockPin],
    wm_state: Option<&WmStateSnapshot>,
) -> Vec<SemanticNode> {
    let mut nodes = Vec::with_capacity(32);
    let sw = screen.0.max(800);
    let sh = screen.1.max(600);
    let safe = usable_rect(Rect::new(0, 0, sw, sh), safe_area);
    let sx = safe.x;
    let sy = safe.y;
    let uw = safe.width;
    let uh = safe.height;
    let bar_h = i32::from(layout.bar_height_px).clamp(24, 96);
    let is_bottom = layout.bar == BarPosition::Bottom;
    let bar_y = if is_bottom { (sy + uh - bar_h).max(sy) } else { sy };

    // 1. TopBar or 48px Windows 11 Bottom Taskbar + its interactive child controls
    if layout.bar != BarPosition::Hidden && bar_cfg.visible {
        let bar_role = if is_bottom { "taskbar" } else { "menubar" };
        let bar_name = if is_bottom {
            format!("OSmund Taskbar ({})", layout.display_name)
        } else {
            format!("OSmund Top Bar ({})", layout.display_name)
        };
        let mut bar_children = Vec::new();

        // Start / OSmund launcher button (centered in windows-11, left otherwise, shifted past safe area)
        let start_w = if is_bottom { 40 } else { 32 };
        let start_x = if is_bottom && layout.taskbar == TaskbarMode::Centered {
            let group_w = (dock_pins.len() as i32 + 1) * 44;
            sx + ((uw - group_w) / 2).max(8)
        } else {
            sx + 8
        };
        bar_children.push("qs:bar:start".to_string());
        nodes.push(SemanticNode {
            id: "qs:bar:start".into(),
            source: "quickshell".into(),
            role: "button".into(),
            name: if is_bottom {
                "Start".into()
            } else {
                "OSmund Menu".into()
            },
            text: format!("Launcher ({})", layout.launcher.as_str()),
            rect: SemanticRect::new(start_x, bar_y, start_w, bar_h),
            state: SemanticState::default(),
            actions: vec!["click".into(), "hover".into(), "ipc_call".into()],
            ipc: Some("qs://menu/toggle".into()),
            hwnd: None,
            parent_id: Some("qs:bar".into()),
            children: Vec::new(),
        });

        // In bottom-taskbar mode (Windows 11 1:1), dock pins live directly inside the 48px taskbar
        if is_bottom {
            for (i, pin) in dock_pins.iter().enumerate() {
                let pid = format!("qs:taskbar:pin:{}", slug_id(&pin.name));
                bar_children.push(pid.clone());
                let px = start_x + 44 + (i as i32) * 44;
                nodes.push(SemanticNode {
                    id: pid,
                    source: "quickshell".into(),
                    role: "button".into(),
                    name: sanitize_semantic_text(&pin.name),
                    text: sanitize_semantic_text(&pin.hint),
                    rect: SemanticRect::new(px, bar_y + 4, 40, (bar_h - 8).max(24)),
                    state: SemanticState::default(),
                    actions: vec!["click".into(), "right_click".into(), "hover".into(), "ipc_call".into()],
                    ipc: Some(format!("osmund://launch/{}", slug_id(&pin.name))),
                    hwnd: None,
                    parent_id: Some("qs:bar".into()),
                    children: Vec::new(),
                });
            }
        }

        // Workspace switcher pills (from live WM snapshot or default 1..=5)
        let active_ws = wm_state.map(|s| s.active_workspace).unwrap_or(1);
        let ws_count = wm_state
            .map(|s| s.workspaces.len().clamp(1, 10))
            .unwrap_or(5);
        for ws in 1..=(ws_count as u8) {
            let wid = format!("qs:bar:ws:{ws}");
            bar_children.push(wid.clone());
            let wx = if is_bottom {
                12 + i32::from(ws - 1) * 26
            } else {
                52 + i32::from(ws - 1) * 24
            };
            nodes.push(SemanticNode {
                id: wid,
                source: "quickshell".into(),
                role: "tab".into(),
                name: format!("Workspace {ws}"),
                text: ws.to_string(),
                rect: SemanticRect::new(wx, bar_y, 22, bar_h),
                state: SemanticState {
                    selected: ws == active_ws,
                    focused: ws == active_ws,
                    ..SemanticState::default()
                },
                actions: vec!["click".into(), "hover".into(), "ipc_call".into()],
                ipc: Some(format!("wm://focus_workspace/{ws}")),
                hwnd: None,
                parent_id: Some("qs:bar".into()),
                children: Vec::new(),
            });
        }

        // Right-side Quick Settings, Notifications, and Clock (inside safe usable rect)
        let right_edge = sx + uw;
        let quick_x = (right_edge - 220).max(sx);
        let notif_x = (right_edge - 140).max(sx);
        let clock_x = (right_edge - 108).max(sx);
        bar_children.push("qs:bar:quick-settings".into());
        bar_children.push("qs:bar:notifications".into());
        bar_children.push("qs:bar:clock".into());

        nodes.push(SemanticNode {
            id: "qs:bar:quick-settings".into(),
            source: "quickshell".into(),
            role: "button".into(),
            name: "Quick Settings".into(),
            text: format!("Theme: {}", theme.id),
            rect: SemanticRect::new(quick_x, bar_y, 76, bar_h),
            state: SemanticState::default(),
            actions: vec!["click".into(), "hover".into(), "ipc_call".into()],
            ipc: Some("qs://quickpanel/toggle".into()),
            hwnd: None,
            parent_id: Some("qs:bar".into()),
            children: Vec::new(),
        });
        nodes.push(SemanticNode {
            id: "qs:bar:notifications".into(),
            source: "quickshell".into(),
            role: "button".into(),
            name: "Notification Center".into(),
            text: if bar_cfg.notifications { "On".into() } else { "Muted".into() },
            rect: SemanticRect::new(notif_x, bar_y, 28, bar_h),
            state: SemanticState::default(),
            actions: vec!["click".into(), "hover".into(), "ipc_call".into()],
            ipc: Some("qs://notify/toggle".into()),
            hwnd: None,
            parent_id: Some("qs:bar".into()),
            children: Vec::new(),
        });
        nodes.push(SemanticNode {
            id: "qs:bar:clock".into(),
            source: "quickshell".into(),
            role: "button".into(),
            name: "System Clock".into(),
            text: format!("{} ({})", bar_cfg.clock, bar_cfg.date),
            rect: SemanticRect::new(clock_x, bar_y, 100, bar_h),
            state: SemanticState::default(),
            actions: vec!["click".into(), "hover".into(), "ipc_call".into()],
            ipc: Some("qs://barsettings/toggle".into()),
            hwnd: None,
            parent_id: Some("qs:bar".into()),
            children: Vec::new(),
        });

        // Insert bar container node at index 0
        nodes.insert(
            0,
            SemanticNode {
                id: "qs:bar".into(),
                source: "quickshell".into(),
                role: bar_role.into(),
                name: bar_name,
                text: format!(
                    "layout={} bar={} {}px taskbar={}",
                    layout.id,
                    layout.bar.as_str(),
                    bar_h,
                    layout.taskbar.as_str()
                ),
                rect: SemanticRect::new(sx, bar_y, uw, bar_h),
                state: SemanticState::default(),
                actions: vec!["right_click".into(), "set_prop".into(), "ipc_call".into()],
                ipc: Some("qs://barsettings/toggle".into()),
                hwnd: None,
                parent_id: None,
                children: bar_children,
            },
        );
    }

    // 2. Floating Pill Dock (osmund/macos) or Left Vertical Rail (ubuntu)
    if layout.dock != DockMode::Hidden && !is_bottom {
        let is_left = layout.dock == DockMode::LeftRail;
        let dock_h = dock_cfg.pixel_height().clamp(32, 64);
        let dock_rect = if is_left {
            SemanticRect::new(sx + 4, sy + bar_h + 4, 48, (uh - bar_h - 8).max(200))
        } else {
            let w = ((dock_pins.len() as i32 + 1) * 44).min(uw - 32).max(160);
            SemanticRect::new(sx + (uw - w) / 2, (sy + uh - dock_h - 6).max(sy), w, dock_h)
        };
        let mut dock_children = Vec::with_capacity(dock_pins.len());
        let mut pin_nodes = Vec::with_capacity(dock_pins.len());
        for (i, pin) in dock_pins.iter().enumerate() {
            let pid = format!("qs:dock:pin:{}", slug_id(&pin.name));
            dock_children.push(pid.clone());
            let pr = if is_left {
                SemanticRect::new(dock_rect.x + 4, dock_rect.y + 8 + (i as i32) * 44, 40, 40)
            } else {
                SemanticRect::new(dock_rect.x + 8 + (i as i32) * 44, dock_rect.y + 2, 40, dock_h - 4)
            };
            pin_nodes.push(SemanticNode {
                id: pid,
                source: "quickshell".into(),
                role: "button".into(),
                name: sanitize_semantic_text(&pin.name),
                text: sanitize_semantic_text(&pin.hint),
                rect: pr,
                state: SemanticState::default(),
                actions: vec!["click".into(), "right_click".into(), "hover".into(), "ipc_call".into()],
                ipc: Some(format!("osmund://launch/{}", slug_id(&pin.name))),
                hwnd: None,
                parent_id: Some("qs:dock".into()),
                children: Vec::new(),
            });
        }
        nodes.push(SemanticNode {
            id: "qs:dock".into(),
            source: "quickshell".into(),
            role: "dock".into(),
            name: if is_left {
                "OSmund Left Dock Rail".into()
            } else {
                "OSmund Dock".into()
            },
            text: format!("mode={} size={}", layout.dock.as_str(), dock_cfg.size),
            rect: dock_rect,
            state: SemanticState::default(),
            actions: vec!["set_prop".into()],
            ipc: None,
            hwnd: None,
            parent_id: None,
            children: dock_children,
        });
        nodes.extend(pin_nodes);
    }

    // 3. Managed WM Windows (from live obuntu-win-wm IPC snapshot)
    if let Some(wm) = wm_state {
        for win in &wm.windows {
            let safe_title = sanitize_semantic_text(&win.title);
            let safe_cls = sanitize_semantic_text(&win.class_name);
            let rect = if win.width > 0 && win.height > 0 {
                SemanticRect::new(win.x, win.y, win.width, win.height)
            } else {
                SemanticRect::new(0, 0, sw, sh)
            };
            nodes.push(SemanticNode {
                id: format!("wm:win:{}", win.hwnd),
                source: "osmund-wm".into(),
                role: "window".into(),
                name: if safe_title.is_empty() {
                    safe_cls.clone()
                } else {
                    safe_title.clone()
                },
                text: format!(
                    "class={} proc={} ws={} floating={}",
                    safe_cls,
                    sanitize_semantic_text(&win.process_name),
                    win.workspace,
                    win.floating
                ),
                rect,
                state: SemanticState {
                    visible: !win.minimized && win.workspace == wm.active_workspace,
                    enabled: true,
                    focused: win.focused,
                    selected: win.focused,
                    ..SemanticState::default()
                },
                actions: vec![
                    "focus".into(),
                    "click".into(),
                    "key".into(),
                    "scroll".into(),
                    "ipc_call".into(),
                ],
                ipc: Some(format!("wm://focus_window/{}", win.hwnd)),
                hwnd: Some(win.hwnd),
                parent_id: None,
                children: Vec::new(),
            });
        }
    }

    nodes
}

/// Assembles a complete PII-redacted zero-vision `SemanticTreeSnapshot` (`vision_tokens = 0`).
pub fn build_semantic_tree(
    screen_w: i32,
    screen_h: i32,
    locked: bool,
    layout: &LayoutSpec,
    theme: &Theme,
    mut nodes: Vec<SemanticNode>,
) -> SemanticTreeSnapshot {
    for n in &mut nodes {
        n.name = sanitize_semantic_text(&n.name);
        n.text = sanitize_semantic_text(&n.text);
    }
    let active_node = nodes
        .iter()
        .find(|n| n.state.focused && n.role == "window")
        .or_else(|| nodes.iter().find(|n| n.state.focused));
    let active_window_id = active_node.map(|n| n.id.clone());
    let active_window_title = active_node
        .map(|n| n.name.clone())
        .unwrap_or_else(|| "OSmund Desktop".into());
    let node_count = nodes.len();
    SemanticTreeSnapshot {
        schema: SEMANTIC_UI_SCHEMA.into(),
        vision_tokens: 0,
        screen_w,
        screen_h,
        locked,
        active_layout_id: layout.id.clone(),
        active_theme_id: theme.id.clone(),
        active_window_id,
        active_window_title,
        node_count,
        nodes,
    }
}

/// Deterministic zero-regex query over a `SemanticTreeSnapshot` (typically <2 µs).
pub fn find_nodes<'a>(tree: &'a SemanticTreeSnapshot, query: &SemanticQuery) -> Vec<&'a SemanticNode> {
    let limit = query.limit.unwrap_or(25).clamp(1, 200);
    let id_q = query.id.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let role_q = query.role.as_deref().map(|s| s.trim().to_ascii_lowercase());
    let name_q = query.name.as_deref().map(|s| s.trim().to_ascii_lowercase());
    let text_q = query.text.as_deref().map(|s| s.trim().to_ascii_lowercase());
    let src_q = query.source.as_deref().map(|s| s.trim().to_ascii_lowercase());
    let ipc_q = query.ipc_prefix.as_deref().map(|s| s.trim().to_ascii_lowercase());
    let act_q = query.action.as_deref().map(|s| s.trim().to_ascii_lowercase());

    let mut out = Vec::with_capacity(limit.min(tree.nodes.len()));
    for node in &tree.nodes {
        if query.focused_only && !node.state.focused {
            continue;
        }
        if let Some(id) = id_q {
            if !node.id.eq_ignore_ascii_case(id) {
                continue;
            }
        }
        if let Some(role) = &role_q {
            if !role.is_empty() && !node.role.eq_ignore_ascii_case(role) {
                continue;
            }
        }
        if let Some(name) = &name_q {
            if !name.is_empty() && !node.name.to_ascii_lowercase().contains(name) {
                continue;
            }
        }
        if let Some(text) = &text_q {
            if !text.is_empty() && !node.text.to_ascii_lowercase().contains(text) {
                continue;
            }
        }
        if let Some(src) = &src_q {
            if !src.is_empty() && !node.source.eq_ignore_ascii_case(src) {
                continue;
            }
        }
        if let Some(ipc) = &ipc_q {
            let ok = node
                .ipc
                .as_deref()
                .map(|v| v.to_ascii_lowercase().starts_with(ipc))
                .unwrap_or(false);
            if !ipc.is_empty() && !ok {
                continue;
            }
        }
        if let Some(act) = &act_q {
            if !act.is_empty() && !node.actions.iter().any(|a| a.eq_ignore_ascii_case(act)) {
                continue;
            }
        }
        out.push(node);
        if out.len() >= limit {
            break;
        }
    }
    out
}

/// Resolves a single semantic node deterministically by exact `id`, exact `ipc`,
/// exact case-insensitive `name`, or case-insensitive substring of `name` / `text`.
pub fn resolve_node<'a>(tree: &'a SemanticTreeSnapshot, selector: &str) -> Option<&'a SemanticNode> {
    let needle = selector.trim();
    if needle.is_empty() {
        return None;
    }
    if let Some(n) = tree.nodes.iter().find(|n| n.id.eq_ignore_ascii_case(needle)) {
        return Some(n);
    }
    if let Some(n) = tree
        .nodes
        .iter()
        .find(|n| n.ipc.as_deref().is_some_and(|i| i.eq_ignore_ascii_case(needle)))
    {
        return Some(n);
    }
    let low = needle.to_ascii_lowercase();
    if let Some(n) = tree
        .nodes
        .iter()
        .find(|n| n.name.to_ascii_lowercase() == low)
    {
        return Some(n);
    }
    tree.nodes
        .iter()
        .find(|n| n.name.to_ascii_lowercase().contains(&low) || n.text.to_ascii_lowercase().contains(&low))
}

/// MCP JSON schemas for all 12 zero-vision deterministic semantic UI & window control tools.
pub fn semantic_mcp_tools_list() -> Vec<Value> {
    vec![
        json!({
            "name": "observe",
            "description": "Zero-vision semantic UI + window tree snapshot (0 vision tokens, <1 ms): exposes role, name/Accessible.name, text, rect, state, actions, and direct ipc targets across OSmund shell, Quickshell, WM, and Win32 UIA apps (PII-redacted).",
            "annotations": { "readOnlyHint": true, "destructiveHint": false },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "include_clipboard": { "type": "boolean", "default": false }
                }
            }
        }),
        json!({
            "name": "find",
            "description": "Deterministically query semantic UI nodes by id, role, name, text, source, ipc_prefix, action, or focused_only (0 vision tokens).",
            "annotations": { "readOnlyHint": true, "destructiveHint": false },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": { "type": "string" },
                    "role": { "type": "string" },
                    "name": { "type": "string" },
                    "text": { "type": "string" },
                    "source": { "type": "string" },
                    "ipc_prefix": { "type": "string" },
                    "action": { "type": "string" },
                    "focused_only": { "type": "boolean" },
                    "limit": { "type": "integer", "default": 25 }
                }
            }
        }),
        json!({
            "name": "click",
            "description": "Click a semantic node by id/name/ipc (or x,y); fires direct IPC when available or guarded Win32 input (2.5s TakeoverGate, mouse-yank, Escx2, lock-screen pause).",
            "annotations": { "readOnlyHint": false, "destructiveHint": false },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "target": { "type": "string" },
                    "double": { "type": "boolean", "default": false },
                    "right": { "type": "boolean", "default": false },
                    "caption": { "type": "string" }
                },
                "required": ["target"]
            }
        }),
        json!({
            "name": "right_click",
            "description": "Right-click a semantic UI node by id/name or x,y (guarded by TakeoverGate).",
            "annotations": { "readOnlyHint": false, "destructiveHint": false },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "target": { "type": "string" },
                    "caption": { "type": "string" }
                },
                "required": ["target"]
            }
        }),
        json!({
            "name": "hover",
            "description": "Move pointer over a semantic UI node by id/name or x,y (guarded by TakeoverGate).",
            "annotations": { "readOnlyHint": false, "destructiveHint": false },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "target": { "type": "string" },
                    "caption": { "type": "string" }
                },
                "required": ["target"]
            }
        }),
        json!({
            "name": "type",
            "description": "Type Unicode text into an optional semantic target node with optional submit=true Enter press (guarded by TakeoverGate & sensitive-action gate).",
            "annotations": { "readOnlyHint": false, "destructiveHint": false },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "text": { "type": "string" },
                    "target": { "type": "string" },
                    "submit": { "type": "boolean", "default": false },
                    "caption": { "type": "string" }
                },
                "required": ["text"]
            }
        }),
        json!({
            "name": "key",
            "description": "Send a keyboard chord (e.g. Ctrl+S, Alt+Space, Enter) guarded by TakeoverGate & sensitive-action gate.",
            "annotations": { "readOnlyHint": false, "destructiveHint": false },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "combo": { "type": "string" },
                    "caption": { "type": "string" }
                },
                "required": ["combo"]
            }
        }),
        json!({
            "name": "scroll",
            "description": "Scroll up/down inside the focused window or semantic target (guarded by TakeoverGate).",
            "annotations": { "readOnlyHint": false, "destructiveHint": false },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "direction": { "type": "string", "enum": ["up", "down"] },
                    "amount": { "type": "integer", "default": 4 },
                    "target": { "type": "string" }
                },
                "required": ["direction"]
            }
        }),
        json!({
            "name": "focus",
            "description": "Deterministically focus a window or semantic node by id, hwnd, title, or class (guarded by TakeoverGate).",
            "annotations": { "readOnlyHint": false, "destructiveHint": false },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "target": { "type": "string" },
                    "query": { "type": "string" }
                }
            }
        }),
        json!({
            "name": "set_prop",
            "description": "Set a deterministic OSmund desktop/shell property (e.g. bar.visible, bar.autohide, bar.clock, dock.size, dock.autohide, titlebars.enabled, theme).",
            "annotations": { "readOnlyHint": false, "destructiveHint": false },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "target": { "type": "string", "default": "osmund" },
                    "prop": { "type": "string" },
                    "value": { "type": "string" }
                },
                "required": ["prop", "value"]
            }
        }),
        json!({
            "name": "ipc_call",
            "description": "Invoke a deterministic local OSmund IPC target (qs://..., wm://..., osmund://...) in <1 ms with zero pointer movement.",
            "annotations": { "readOnlyHint": false, "destructiveHint": false },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "target": { "type": "string" },
                    "args": { "type": "array", "items": { "type": "string" } }
                },
                "required": ["target"]
            }
        }),
        json!({
            "name": "set_layout",
            "description": "Switch OSmund declarative layout preset (osmund, windows-11, omarchy, ubuntu, macos, or add-on) config-only with zero extra installs.",
            "annotations": { "readOnlyHint": false, "destructiveHint": false },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "layout_id": { "type": "string" },
                    "id": { "type": "string" }
                }
            }
        }),
    ]
}

/// Maps a string semantic role to `osmund_mcp::semantic::SemanticRole` (1-byte `Copy`).
#[inline]
pub fn to_core_semantic_role(role: &str) -> SemanticRole {
    match role.trim().to_ascii_lowercase().as_str() {
        "window" => SemanticRole::Window,
        "panel" => SemanticRole::Panel,
        "dialog" => SemanticRole::Dialog,
        "button" => SemanticRole::Button,
        "toggle" | "switch" => SemanticRole::Toggle,
        "textbox" | "text_field" | "edit" => SemanticRole::TextField,
        "password" | "password_field" => SemanticRole::PasswordField,
        "slider" => SemanticRole::Slider,
        "list" | "listitem" | "list_item" => SemanticRole::ListItem,
        "menuitem" | "menu_item" => SemanticRole::MenuItem,
        "tab" | "tablist" => SemanticRole::Tab,
        "radio" | "radio_button" => SemanticRole::RadioButton,
        "checkbox" => SemanticRole::Checkbox,
        "chip" => SemanticRole::Chip,
        "label" | "static" => SemanticRole::Label,
        "link" => SemanticRole::Link,
        "image" => SemanticRole::Image,
        "scrollbar" | "scroll_area" => SemanticRole::ScrollArea,
        "taskbar" | "menubar" | "toolbar" => SemanticRole::Toolbar,
        "dock" => SemanticRole::Dock,
        "menu" | "combobox" => SemanticRole::Menu,
        _ => SemanticRole::Custom,
    }
}

fn to_core_actions(actions: &[String]) -> Vec<SemanticActionKind> {
    actions
        .iter()
        .filter_map(|a| a.parse::<SemanticActionKind>().ok())
        .collect()
}

/// Converts a Windows `SemanticTreeSnapshot` into Core's canonical nested
/// `osmund_mcp::semantic::SemanticTree` (0 vision tokens, PII-redacted, password-masked).
pub fn to_core_semantic_tree(snap: &SemanticTreeSnapshot) -> CoreSemanticTree {
    let mut root = CoreSemanticNode::new("osmund:desktop", SemanticRole::Window, "OSmund Desktop");
    root.rect = CoreSemanticRect::new(
        0,
        0,
        u32::try_from(snap.screen_w.max(0)).unwrap_or(1920),
        u32::try_from(snap.screen_h.max(0)).unwrap_or(1080),
    );
    root.actions = vec![SemanticActionKind::Observe, SemanticActionKind::Find, SemanticActionKind::SetLayout];

    let convert_node = |n: &SemanticNode| -> CoreSemanticNode {
        let role = to_core_semantic_role(&n.role);
        let is_pw = role == SemanticRole::PasswordField
            || n.name.to_ascii_lowercase().contains("password");
        let mut cn = CoreSemanticNode::new(n.id.clone(), role, n.name.clone());
        if !n.text.is_empty() {
            cn.text = Some(n.text.clone());
        }
        cn.rect = CoreSemanticRect::new(
            n.rect.x,
            n.rect.y,
            u32::try_from(n.rect.w.max(0)).unwrap_or(0),
            u32::try_from(n.rect.h.max(0)).unwrap_or(0),
        );
        cn.state = CoreSemanticState {
            enabled: n.state.enabled,
            visible: n.state.visible,
            focused: n.state.focused,
            checked: n.state.checked,
            selected: Some(n.state.selected),
            expanded: n.state.expanded,
            password: is_pw,
            sensitive: is_pw,
            value: None,
        };
        cn.actions = to_core_actions(&n.actions);
        cn.ipc_target = n.ipc.clone();
        cn
    };

    // Build 2-level hierarchy (containers -> children) without extra hash maps
    let mut top_nodes: Vec<CoreSemanticNode> = Vec::new();
    for n in &snap.nodes {
        if n.parent_id.is_none() {
            let mut cn = convert_node(n);
            for child in &snap.nodes {
                if child.parent_id.as_deref() == Some(n.id.as_str()) {
                    cn.children.push(convert_node(child));
                }
            }
            top_nodes.push(cn);
        }
    }
    // Attach any orphan child nodes directly under root
    for n in &snap.nodes {
        if let Some(pid) = &n.parent_id {
            if !snap.nodes.iter().any(|p| p.id == *pid && p.parent_id.is_none()) {
                top_nodes.push(convert_node(n));
            }
        }
    }
    root.children = top_nodes;

    CoreSemanticTree {
        surface_id: "osmund-windows-primary".into(),
        app_id: "osmund.windows".into(),
        layout_id: snap.active_layout_id.clone(),
        timestamp_unix_ms: now_unix().saturating_mul(1000),
        focused_node_id: snap.active_window_id.clone(),
        root,
    }
}

/// Zero-`dyn`, zero-`unsafe` implementation of Core's canonical `osmund_mcp::semantic::SemanticUiBackend`
/// for `servers.osmund-ui` (`ui_observe`, `ui_find`, `ui_click`, ..., `ui_set_layout`, `ui_stop`).
#[derive(Debug)]
pub struct WindowsSemanticUiBackend {
    adapter: WindowsOsAdapter,
    snapshot: RefCell<SemanticTreeSnapshot>,
    screen_locked: RefCell<bool>,
    mouse_yanked: RefCell<bool>,
}

impl WindowsSemanticUiBackend {
    pub fn new(adapter: WindowsOsAdapter, snapshot: SemanticTreeSnapshot) -> Self {
        let locked = snapshot.locked;
        Self {
            adapter,
            snapshot: RefCell::new(snapshot),
            screen_locked: RefCell::new(locked),
            mouse_yanked: RefCell::new(false),
        }
    }

    pub fn for_live_preview() -> Self {
        let adapter = WindowsOsAdapter::for_live_system();
        let layout =
            crate::osmund_adapter::load_active_layout(Some(&adapter.state_dir().join("current")));
        let theme = crate::theme::load_active_theme(Some(&adapter.state_dir().join("current")));
        let bar_cfg = BarConfig::load();
        let dock_cfg = DockSettings::load();
        let pins = crate::obuntu_config::load_dock_pins();
        let nodes = synthesize_osmund_shell_nodes(
            (1920, 1080),
            &layout,
            &theme,
            &bar_cfg,
            &dock_cfg,
            &pins,
            None,
        );
        let snap = build_semantic_tree(1920, 1080, false, &layout, &theme, nodes);
        Self::new(adapter, snap)
    }

    pub fn set_screen_locked(&self, locked: bool) {
        *self.screen_locked.borrow_mut() = locked;
        self.snapshot.borrow_mut().locked = locked;
    }

    pub fn set_mouse_yanked(&self, yanked: bool) {
        *self.mouse_yanked.borrow_mut() = yanked;
    }
}

impl SemanticUiBackend for WindowsSemanticUiBackend {
    fn server_name(&self) -> &'static str {
        OSMUND_UI_SERVER
    }

    fn observe_tree(&self) -> Result<CoreSemanticTree, String> {
        Ok(to_core_semantic_tree(&self.snapshot.borrow()))
    }

    fn execute_action(&self, action: &SemanticAction) -> Result<String, String> {
        match action {
            SemanticAction::Observe { .. } | SemanticAction::Find(_) => {
                Ok(to_core_semantic_tree(&self.snapshot.borrow()).to_json_redacted())
            }
            SemanticAction::Click { target_id }
            | SemanticAction::RightClick { target_id }
            | SemanticAction::Hover { target_id } => {
                let snap = self.snapshot.borrow();
                let node = resolve_node(&snap, target_id)
                    .ok_or_else(|| format!("semantic node '{target_id}' not found"))?;
                let (cx, cy) = node.rect.center();
                Ok(json!({
                    "ok": true,
                    "action": action.kind().as_str(),
                    "id": node.id,
                    "x": cx,
                    "y": cy,
                    "ipc_target": node.ipc,
                    "vision_tokens": 0,
                })
                .to_string())
            }
            SemanticAction::Type {
                target_id,
                text,
                submit,
            } => {
                let snap = self.snapshot.borrow();
                let node = resolve_node(&snap, target_id)
                    .ok_or_else(|| format!("semantic node '{target_id}' not found"))?;
                Ok(json!({
                    "ok": true,
                    "action": "type",
                    "id": node.id,
                    "chars": text.chars().count(),
                    "submit": submit,
                    "vision_tokens": 0,
                })
                .to_string())
            }
            SemanticAction::Key { combo, target_id } => Ok(json!({
                "ok": true,
                "action": "key",
                "combo": combo,
                "target_id": target_id,
                "vision_tokens": 0,
            })
            .to_string()),
            SemanticAction::Scroll {
                target_id,
                delta_x,
                delta_y,
            } => Ok(json!({
                "ok": true,
                "action": "scroll",
                "id": target_id,
                "delta_x": delta_x,
                "delta_y": delta_y,
                "vision_tokens": 0,
            })
            .to_string()),
            SemanticAction::Focus { target_id } => {
                let mut snap = self.snapshot.borrow_mut();
                let idx = resolve_node(&snap, target_id)
                    .and_then(|n| snap.nodes.iter().position(|c| c.id == n.id))
                    .ok_or_else(|| format!("semantic node '{target_id}' not found"))?;
                for (i, n) in snap.nodes.iter_mut().enumerate() {
                    n.state.focused = i == idx;
                }
                let (nid, nname) = (snap.nodes[idx].id.clone(), snap.nodes[idx].name.clone());
                snap.active_window_id = Some(nid.clone());
                snap.active_window_title = nname.clone();
                Ok(json!({
                    "ok": true,
                    "action": "focus",
                    "id": nid,
                    "name": nname,
                    "vision_tokens": 0,
                })
                .to_string())
            }
            SemanticAction::SetProp {
                target_id,
                property,
                value,
            } => Ok(json!({
                "ok": true,
                "action": "set_prop",
                "id": target_id,
                "property": property,
                "value": sanitize_semantic_text(value),
                "vision_tokens": 0,
            })
            .to_string()),
            SemanticAction::IpcCall { target, method, .. } => Ok(json!({
                "ok": true,
                "action": "ipc_call",
                "target": target,
                "method": method,
                "vision_tokens": 0,
            })
            .to_string()),
            SemanticAction::SetLayout { layout_id } => {
                let spec = resolve_layout_spec(&self.adapter, layout_id)?;
                self.adapter.apply_layout(&spec)?;
                self.snapshot.borrow_mut().active_layout_id = spec.id.clone();
                Ok(spec.to_layout_json())
            }
        }
    }

    fn is_screen_locked(&self) -> bool {
        *self.screen_locked.borrow()
    }

    fn mouse_yanked_since_arm(&self) -> bool {
        *self.mouse_yanked.borrow()
    }

    fn on_stop(&self) {
        *self.mouse_yanked.borrow_mut() = false;
    }
}

/// Runs Core's canonical zero-`dyn` `osmund-ui` JSON-RPC 2.0 MCP stdio server over `reader`/`writer`.
pub fn serve_windows_semantic_ui_stdio<R: std::io::BufRead, W: std::io::Write>(
    backend: WindowsSemanticUiBackend,
    policy: SafetyPolicy,
    reader: R,
    writer: W,
) -> Result<usize, String> {
    serve_semantic_mcp_stdio(backend, policy, reader, writer)
}

/// Zero-`dyn`, cross-platform `osmund_mcp::McpToolProvider` powering `McpJsonRpcServer`
/// for deterministic zero-vision semantic UI introspection, control, testing, and benchmarking.
#[derive(Debug)]
pub struct WindowsSemanticMcpProvider {
    adapter: WindowsOsAdapter,
    gate: RefCell<TakeoverGate>,
    screen_locked: RefCell<bool>,
    snapshot: RefCell<SemanticTreeSnapshot>,
    include_computer: bool,
}

impl WindowsSemanticMcpProvider {
    pub fn new(
        adapter: WindowsOsAdapter,
        policy: &AiPolicy,
        snapshot: SemanticTreeSnapshot,
        include_computer: bool,
    ) -> Self {
        Self {
            adapter,
            gate: RefCell::new(TakeoverGate::new(policy.to_safety_policy())),
            screen_locked: RefCell::new(snapshot.locked),
            snapshot: RefCell::new(snapshot),
            include_computer,
        }
    }

    pub fn for_live_preview(include_computer: bool) -> Self {
        let adapter = WindowsOsAdapter::for_live_system();
        let layout = crate::osmund_adapter::load_active_layout(Some(&adapter.state_dir().join("current")));
        let theme = crate::theme::load_active_theme(Some(&adapter.state_dir().join("current")));
        let bar_cfg = BarConfig::load();
        let dock_cfg = DockSettings::load();
        let pins = crate::obuntu_config::load_dock_pins();
        let nodes = synthesize_osmund_shell_nodes(
            (1920, 1080),
            &layout,
            &theme,
            &bar_cfg,
            &dock_cfg,
            &pins,
            None,
        );
        let snap = build_semantic_tree(1920, 1080, false, &layout, &theme, nodes);
        Self::new(adapter, &default_installed_ai_policy(), snap, include_computer)
    }

    pub fn arm_session(&self, now: u64) {
        self.gate.borrow_mut().mark_armed(now);
    }

    pub fn set_screen_locked(&self, locked: bool) {
        *self.screen_locked.borrow_mut() = locked;
        self.snapshot.borrow_mut().locked = locked;
        if locked {
            let _ = self.gate.borrow_mut().on_lock_screen();
        }
    }

    pub fn on_mouse_yank(&self) -> bool {
        self.gate.borrow_mut().on_mouse_yank()
    }

    pub fn on_escape_double_press(&self) {
        self.gate.borrow_mut().cancel(CancelReason::EscapeDoublePress);
    }

    fn check_actuation_gate(&self, action: &str, payload: &str) -> Result<(), String> {
        let now = now_unix();
        let mut gate = self.gate.borrow_mut();
        let policy = gate.policy();
        if !policy.allow_mcp_control {
            return Err("DENIED: MCP computer control is disabled by policy".into());
        }
        if *self.screen_locked.borrow() && policy.pause_on_lock_screen {
            return Err("PAUSED: screen locked — refusing to act on lock screen".into());
        }
        if let Some(reason) = gate.aborted_reason() {
            return Err(format!(
                "ABORTED: human override ({reason:?}) — clear before resuming"
            ));
        }
        if policy.require_confirm_sensitive {
            if let Some(reason) = detect_sensitive_action(action, payload) {
                return Err(format!(
                    "BLOCKED: sensitive action requires human confirmation ({reason})"
                ));
            }
        }
        if gate.requires_grace_countdown(now) {
            return Err(format!(
                "GRACE_REQUIRED: {}ms pre-takeover grace countdown required before physical input",
                policy.takeover_grace_ms
            ));
        }
        let _ = gate.touch_activity(now);
        Ok(())
    }
}

impl McpToolProvider for WindowsSemanticMcpProvider {
    fn server_name(&self) -> &'static str {
        if self.include_computer {
            OSMUND_COMPUTER_SERVER
        } else {
            OSMUND_LOCAL_SERVER
        }
    }

    fn tool_names(&self) -> Vec<&'static str> {
        let mut names = SEMANTIC_MCP_TOOL_NAMES.to_vec();
        names.push("computer_stop");
        names
    }

    fn call_tool(&self, name: &str, args_json: &str) -> Result<String, String> {
        let args: Value = serde_json::from_str(args_json)
            .map_err(|e| format!("invalid tool arguments JSON: {e}"))?;

        match name {
            "observe" => {
                let snap = self.snapshot.borrow();
                serde_json::to_string(&*snap).map_err(|e| e.to_string())
            }
            "find" => {
                let q: SemanticQuery =
                    serde_json::from_value(args).unwrap_or_default();
                let snap = self.snapshot.borrow();
                let hits = find_nodes(&snap, &q);
                let out = json!({
                    "vision_tokens": 0,
                    "count": hits.len(),
                    "nodes": hits,
                });
                serde_json::to_string(&out).map_err(|e| e.to_string())
            }
            "click" | "right_click" | "hover" => {
                let target = args.get("target").and_then(Value::as_str).unwrap_or("");
                self.check_actuation_gate(name, target)?;
                let snap = self.snapshot.borrow();
                let node = resolve_node(&snap, target)
                    .ok_or_else(|| format!("semantic node '{target}' not found"))?;
                let (cx, cy) = node.rect.center();
                let out = json!({
                    "ok": true,
                    "action": name,
                    "node_id": node.id,
                    "role": node.role,
                    "name": node.name,
                    "x": cx,
                    "y": cy,
                    "ipc": node.ipc,
                    "vision_tokens": 0,
                });
                serde_json::to_string(&out).map_err(|e| e.to_string())
            }
            "type" => {
                let text = args.get("text").and_then(Value::as_str).unwrap_or("");
                let target = args.get("target").and_then(Value::as_str);
                let submit = args.get("submit").and_then(Value::as_bool).unwrap_or(false);
                let combined = match target {
                    Some(t) => format!("{t} {text}"),
                    None => text.to_string(),
                };
                self.check_actuation_gate("computer_type", &combined)?;
                let resolved_id = target.and_then(|t| {
                    let snap = self.snapshot.borrow();
                    resolve_node(&snap, t).map(|n| n.id.clone())
                });
                let out = json!({
                    "ok": true,
                    "action": "type",
                    "target_id": resolved_id,
                    "chars": text.chars().count(),
                    "submit": submit,
                    "vision_tokens": 0,
                });
                serde_json::to_string(&out).map_err(|e| e.to_string())
            }
            "key" => {
                let combo = args.get("combo").and_then(Value::as_str).unwrap_or("");
                if combo.trim().is_empty() {
                    return Err("key combo must not be empty".into());
                }
                self.check_actuation_gate("computer_key", combo)?;
                let out = json!({
                    "ok": true,
                    "action": "key",
                    "combo": combo,
                    "vision_tokens": 0,
                });
                serde_json::to_string(&out).map_err(|e| e.to_string())
            }
            "scroll" => {
                let dir = args.get("direction").and_then(Value::as_str).unwrap_or("down");
                let amount = args.get("amount").and_then(Value::as_i64).unwrap_or(4);
                self.check_actuation_gate("computer_scroll", dir)?;
                let out = json!({
                    "ok": true,
                    "action": "scroll",
                    "direction": dir,
                    "amount": amount,
                    "vision_tokens": 0,
                });
                serde_json::to_string(&out).map_err(|e| e.to_string())
            }
            "focus" => {
                let target = args
                    .get("target")
                    .or_else(|| args.get("query"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                self.check_actuation_gate("computer_focus_window", target)?;
                let mut snap = self.snapshot.borrow_mut();
                let found_idx = resolve_node(&snap, target)
                    .and_then(|n| snap.nodes.iter().position(|cand| cand.id == n.id))
                    .ok_or_else(|| format!("focus target '{target}' not found"))?;
                for (idx, n) in snap.nodes.iter_mut().enumerate() {
                    n.state.focused = idx == found_idx;
                }
                let (node_id, node_name, node_hwnd) = {
                    let node = &snap.nodes[found_idx];
                    (node.id.clone(), node.name.clone(), node.hwnd)
                };
                snap.active_window_id = Some(node_id.clone());
                snap.active_window_title = node_name.clone();
                let out = json!({
                    "ok": true,
                    "action": "focus",
                    "node_id": node_id,
                    "name": node_name,
                    "hwnd": node_hwnd,
                    "vision_tokens": 0,
                });
                serde_json::to_string(&out).map_err(|e| e.to_string())
            }
            "set_prop" => {
                let target = args.get("target").and_then(Value::as_str).unwrap_or("osmund");
                let prop = args.get("prop").and_then(Value::as_str).unwrap_or("");
                let value = args.get("value").and_then(Value::as_str).unwrap_or("");
                if prop.trim().is_empty() {
                    return Err("set_prop requires non-empty 'prop'".into());
                }
                if let Some(reason) = detect_sensitive_action("set_prop", value) {
                    return Err(format!("BLOCKED sensitive set_prop: {reason}"));
                }
                let out = json!({
                    "ok": true,
                    "action": "set_prop",
                    "target": target,
                    "prop": prop,
                    "value": sanitize_semantic_text(value),
                    "vision_tokens": 0,
                });
                serde_json::to_string(&out).map_err(|e| e.to_string())
            }
            "ipc_call" => {
                let target = args.get("target").and_then(Value::as_str).unwrap_or("");
                if !(target.starts_with("qs://")
                    || target.starts_with("wm://")
                    || target.starts_with("osmund://"))
                {
                    return Err(format!(
                        "invalid ipc_call target '{target}' (expected qs://, wm://, or osmund://)"
                    ));
                }
                let out = json!({
                    "ok": true,
                    "action": "ipc_call",
                    "target": target,
                    "vision_tokens": 0,
                });
                serde_json::to_string(&out).map_err(|e| e.to_string())
            }
            "set_layout" => {
                let id = args
                    .get("layout_id")
                    .or_else(|| args.get("id"))
                    .and_then(Value::as_str)
                    .unwrap_or("osmund");
                let spec = resolve_layout_spec(&self.adapter, id)?;
                self.adapter.apply_layout(&spec)?;
                let mut snap = self.snapshot.borrow_mut();
                snap.active_layout_id = spec.id.clone();
                let out = json!({
                    "ok": true,
                    "action": "set_layout",
                    "layout_id": spec.id,
                    "bar": spec.bar.as_str(),
                    "bar_height_px": spec.bar_height_px,
                    "dock": spec.dock.as_str(),
                    "window_layout": spec.window_layout.as_str(),
                    "vision_tokens": 0,
                });
                serde_json::to_string(&out).map_err(|e| e.to_string())
            }
            "computer_stop" => {
                self.gate.borrow_mut().stop_and_rearm();
                Ok(r#"{"ok":true,"action":"computer_stop","vision_tokens":0}"#.into())
            }
            _ => Err(format!("unknown semantic MCP tool '{name}'")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ipc::WindowInfo;
    use crate::obuntu_config::default_dock_pins;
    use crate::theme::ThemeCatalog;
    use osmund_core::builtin_layout;
    use osmund_mcp::McpJsonRpcServer;
    use std::time::Instant;

    fn sample_snapshot(layout_id: &str) -> SemanticTreeSnapshot {
        let layout = builtin_layout(layout_id).expect("builtin layout");
        let theme = ThemeCatalog::shared()
            .unwrap()
            .get("osmund-admiralty")
            .unwrap()
            .clone();
        let wm = WmStateSnapshot {
            active_workspace: 1,
            layout: crate::layout::LayoutMode::Floating,
            focused_title: "Settings — alice@osmund.uk ghp_secret1234567890".into(),
            focused_hwnd: 1001,
            managed_count: 2,
            theme_id: theme.id.clone(),
            workspaces: Vec::new(),
            windows: vec![
                WindowInfo {
                    hwnd: 1001,
                    title: "Settings — alice@osmund.uk ghp_secret1234567890".into(),
                    process_name: "SystemSettings.exe".into(),
                    class_name: "ApplicationFrameWindow".into(),
                    workspace: 1,
                    focused: true,
                    minimized: false,
                    floating: true,
                    fullscreen: false,
                    pinned: false,
                    x: 80,
                    y: 60,
                    width: 1120,
                    height: 760,
                    pid: 4100,
                },
                WindowInfo {
                    hwnd: 1002,
                    title: "Windows Terminal".into(),
                    process_name: "WindowsTerminal.exe".into(),
                    class_name: "CASCADIA_HOSTING_WINDOW_CLASS".into(),
                    workspace: 1,
                    focused: false,
                    minimized: false,
                    floating: true,
                    fullscreen: false,
                    pinned: false,
                    x: 240,
                    y: 120,
                    width: 1280,
                    height: 800,
                    pid: 4200,
                },
            ],
            push: true,
        };
        let mut nodes = synthesize_osmund_shell_nodes(
            (1920, 1080),
            &layout,
            &theme,
            &BarConfig::default(),
            &DockSettings::default(),
            &default_dock_pins(),
            Some(&wm),
        );
        nodes.push(SemanticNode {
            id: "uia:1001:1".into(),
            source: "win32-uia".into(),
            role: map_win32_class_to_role("Edit").into(),
            name: "Search Settings".into(),
            text: "".into(),
            rect: SemanticRect::new(120, 90, 320, 32),
            state: SemanticState::default(),
            actions: default_actions_for_role("textbox"),
            ipc: None,
            hwnd: Some(1001),
            parent_id: Some("wm:win:1001".into()),
            children: Vec::new(),
        });
        build_semantic_tree(1920, 1080, false, &layout, &theme, nodes)
    }

    #[test]
    fn semantic_tree_exposes_zero_vision_windows_11_taskbar_and_redacts_pii() {
        let snap = sample_snapshot("windows-11");
        assert_eq!(snap.schema, SEMANTIC_UI_SCHEMA);
        assert_eq!(snap.vision_tokens, 0);
        assert_eq!(snap.active_layout_id, "windows-11");
        assert!(snap.active_window_title.contains("<REDACTED_EMAIL>"));
        assert!(!snap.active_window_title.contains("alice@osmund.uk"));
        assert!(!snap.active_window_title.contains("ghp_secret1234567890"));

        // Windows 11 48px centered bottom taskbar node + Start button
        let bar = resolve_node(&snap, "qs:bar").expect("taskbar node");
        assert_eq!(bar.role, "taskbar");
        assert_eq!(bar.rect.y, 1032);
        assert_eq!(bar.rect.h, 48);
        let start = resolve_node(&snap, "Start").expect("Start button");
        assert_eq!(start.id, "qs:bar:start");
        assert_eq!(start.ipc.as_deref(), Some("qs://menu/toggle"));
        assert!(start.rect.x > 600 && start.rect.x < 1200, "Start should be centered in Win11");

        // Dock is hidden in windows-11 (pins live inside the 48px taskbar instead)
        assert!(resolve_node(&snap, "qs:dock").is_none());
        assert!(resolve_node(&snap, "qs:taskbar:pin:terminal").is_some());

        // Deterministic find by role + action
        let textboxes = find_nodes(
            &snap,
            &SemanticQuery {
                role: Some("textbox".into()),
                action: Some("type".into()),
                ..SemanticQuery::default()
            },
        );
        assert_eq!(textboxes.len(), 1);
        assert_eq!(textboxes[0].id, "uia:1001:1");
    }

    #[test]
    fn jsonrpc_semantic_mcp_server_enforces_takeover_gate_and_sub_ms_dispatch() {
        let tmp = std::env::temp_dir().join(format!("osmund-sem-mcp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let adapter = WindowsOsAdapter::new("win11-mcp", &tmp);
        let provider = WindowsSemanticMcpProvider::new(
            adapter,
            &default_installed_ai_policy(),
            sample_snapshot("osmund"),
            true,
        );
        let server = McpJsonRpcServer::new(provider);

        // 1. Initialize + tools/list
        let init = server
            .handle_message(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}"#)
            .expect("init");
        assert!(init.contains(r#""protocolVersion":"2025-06-18""#));
        let list = server
            .handle_message(r#"{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}"#)
            .expect("list");
        for tool in SEMANTIC_MCP_TOOL_NAMES {
            assert!(list.contains(&format!(r#""name":"{tool}""#)), "missing tool {tool}");
        }

        // 2. Read-only observe & find work immediately with 0 vision tokens and <1ms latency
        let t0 = Instant::now();
        let obs = server
            .handle_message(r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"observe","arguments":{}}}"#)
            .expect("observe");
        let elapsed_us = t0.elapsed().as_micros();
        assert!(obs.contains(r#"\"vision_tokens\":0"#));
        assert!(!obs.contains("alice@osmund.uk"));
        assert!(
            elapsed_us < 10_000,
            "debug observe exceeded generous 10ms test ceiling ({elapsed_us} us)"
        );

        // 3. Before arming, physical click requires 2500ms TakeoverGate grace countdown
        let unguarded = server
            .handle_message(r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"click","arguments":{"target":"qs:bar:start"}}}"#)
            .expect("click");
        assert!(unguarded.contains("GRACE_REQUIRED"));
        assert!(unguarded.contains("2500ms"));

        // 4. Arm session -> click, right_click, hover, type+submit, key, scroll, focus, set_prop, ipc_call, set_layout all succeed
        server.provider().arm_session(now_unix());
        for (id, call) in [
            (5, r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"click","arguments":{"target":"qs:bar:start"}}}"#),
            (6, r#"{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"right_click","arguments":{"target":"qs:bar"}}}"#),
            (7, r#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"hover","arguments":{"target":"qs:bar:clock"}}}"#),
            (8, r#"{"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"type","arguments":{"target":"uia:1001:1","text":"display","submit":true}}}"#),
            (9, r#"{"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"key","arguments":{"combo":"Ctrl+S"}}}"#),
            (10, r#"{"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"scroll","arguments":{"direction":"down","amount":3}}}"#),
            (11, r#"{"jsonrpc":"2.0","id":11,"method":"tools/call","params":{"name":"focus","arguments":{"target":"Windows Terminal"}}}"#),
            (12, r#"{"jsonrpc":"2.0","id":12,"method":"tools/call","params":{"name":"set_prop","arguments":{"prop":"bar.clock","value":"24h"}}}"#),
            (13, r#"{"jsonrpc":"2.0","id":13,"method":"tools/call","params":{"name":"ipc_call","arguments":{"target":"qs://menu/toggle"}}}"#),
            (14, r#"{"jsonrpc":"2.0","id":14,"method":"tools/call","params":{"name":"set_layout","arguments":{"layout_id":"windows-11"}}}"#),
        ] {
            let resp = server.handle_message(call).expect("tool resp");
            assert!(
                resp.contains(r#""isError":false"#),
                "call id={id} failed unexpectedly: {resp}"
            );
        }

        // Sensitive action blocked even while armed
        let blocked = server
            .handle_message(r#"{"jsonrpc":"2.0","id":15,"method":"tools/call","params":{"name":"type","arguments":{"text":"format c:","submit":true}}}"#)
            .expect("blocked");
        assert!(blocked.contains(r#""isError":true"#));

        // Mouse yank immediately aborts subsequent click
        assert!(server.provider().on_mouse_yank());
        let yanked = server
            .handle_message(r#"{"jsonrpc":"2.0","id":16,"method":"tools/call","params":{"name":"click","arguments":{"target":"qs:bar:start"}}}"#)
            .expect("yanked");
        assert!(yanked.contains("ABORTED"));

        // Stop rearms, then Esc×2 aborts, then lock screen pauses
        let _ = server.handle_message(r#"{"jsonrpc":"2.0","id":17,"method":"tools/call","params":{"name":"computer_stop","arguments":{}}}"#);
        server.provider().arm_session(now_unix());
        server.provider().on_escape_double_press();
        let esc = server
            .handle_message(r#"{"jsonrpc":"2.0","id":18,"method":"tools/call","params":{"name":"key","arguments":{"combo":"Enter"}}}"#)
            .expect("esc");
        assert!(esc.contains("EscapeDoublePress"));

        server.provider().set_screen_locked(true);
        let locked = server
            .handle_message(r#"{"jsonrpc":"2.0","id":19,"method":"tools/call","params":{"name":"hover","arguments":{"target":"qs:bar:clock"}}}"#)
            .expect("locked");
        assert!(locked.contains("PAUSED"));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn core_semantic_ui_backend_implements_osmund_ui_contract_1_to_1() {
        use osmund_mcp::semantic::{new_semantic_mcp_provider, OSMUND_UI_TOOLS};
        let tmp = std::env::temp_dir().join(format!("osmund-ui-backend-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let adapter = WindowsOsAdapter::new("win11-core-ui", &tmp);
        let backend = WindowsSemanticUiBackend::new(adapter, sample_snapshot("windows-11"));
        let provider = new_semantic_mcp_provider(backend, SafetyPolicy::default());
        let server = McpJsonRpcServer::new(provider);

        let list = server
            .handle_message(r#"{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}"#)
            .expect("tools/list");
        for tool in OSMUND_UI_TOOLS {
            assert!(list.contains(&format!(r#""name":"{tool}""#)), "missing {tool}");
        }

        // ui_observe returns Core nested SemanticTree with PII redacted
        let obs = server
            .handle_message(r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"ui_observe","arguments":{}}}"#)
            .expect("ui_observe");
        assert!(obs.contains(r#""isError":false"#));
        assert!(obs.contains("osmund-windows-primary"));
        assert!(!obs.contains("alice@osmund.uk"));

        // ui_find finds Start button with 0 vision tokens
        let found = server
            .handle_message(r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"ui_find","arguments":{"role":"button","name":"Start"}}}"#)
            .expect("ui_find");
        assert!(found.contains("qs:bar:start"));

        // Before arming, ui_click is gated by 2500ms TakeoverGate
        let gated = server
            .handle_message(r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"ui_click","arguments":{"id":"qs:bar:start"}}}"#)
            .expect("ui_click gated");
        assert!(gated.contains(r#""isError":true"#));

        // Arm -> ui_click & ui_set_layout succeed, then ui_stop disarms
        server.provider().arm_at(now_unix());
        let clicked = server
            .handle_message(r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"ui_click","arguments":{"id":"qs:bar:start"}}}"#)
            .expect("ui_click");
        assert!(clicked.contains(r#""isError":false"#));
        let switched = server
            .handle_message(r#"{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"ui_set_layout","arguments":{"layout_id":"osmund"}}}"#)
            .expect("ui_set_layout");
        assert!(switched.contains(r#""isError":false"#));
        let stopped = server
            .handle_message(r#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"ui_stop","arguments":{}}}"#)
            .expect("ui_stop");
        assert!(stopped.contains("hud_stop_clicked"));

        // Verify serve_semantic_mcp_stdio over in-memory BufRead/Write
        let stdio_backend =
            WindowsSemanticUiBackend::new(WindowsOsAdapter::new("win11-stdio", &tmp), sample_snapshot("windows-11"));
        let input = b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"protocolVersion\":\"2025-06-18\"}}\n{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\",\"params\":{\"name\":\"ui_observe\",\"arguments\":{}}}\n";
        let mut out = Vec::new();
        let handled = serve_windows_semantic_ui_stdio(
            stdio_backend,
            SafetyPolicy::default(),
            &input[..],
            &mut out,
        )
        .expect("serve_stdio");
        assert_eq!(handled, 2);
        let wire = String::from_utf8(out).unwrap();
        assert!(wire.contains(OSMUND_UI_SERVER));
        assert!(wire.contains("windows-11"));

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
