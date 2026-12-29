#![forbid(unsafe_code)]
//! Canonical Zero-Vision Semantic UI & Native MCP contract (`osmund-ui`).
//!
//! Enables AI agents to observe live UI trees and invoke deterministic widget/window/layout
//! actions across `osmund-shell`, Quickshell, Windows, Linux, and Mobile with **0 vision tokens**
//! and **`<1 ms` local JSON-RPC 2.0 round-trip** — always guarded by `TakeoverGate` (`2.5s` grace,
//! mouse-yank override, `Esc×2`, lock-screen pause) and `osmund_core::redact_pii()`.

use crate::protocol::{extract_single_field, parse_json_string_cow, McpJsonRpcServer};
use crate::{
    classify_sensitive_action, BlockReason, CancelReason, GateDecision, McpToolProvider,
    SafetyPolicy, TakeoverGate,
};
use osmund_core::{builtin_layout, is_safe_path_segment, push_json_string, redact_pii_cow};
use std::borrow::Cow;
use std::cell::RefCell;
use std::fmt::Write as _;
use std::io::{BufRead, Write};
use std::str::FromStr;
use std::time::{SystemTime, UNIX_EPOCH};

pub const OSMUND_UI_SERVER: &str = "osmund-ui";

pub const OSMUND_UI_TOOLS: [&str; 13] = [
    "ui_observe",
    "ui_find",
    "ui_click",
    "ui_right_click",
    "ui_hover",
    "ui_type",
    "ui_key",
    "ui_scroll",
    "ui_focus",
    "ui_set_prop",
    "ui_ipc_call",
    "ui_set_layout",
    "ui_stop",
];

/// Canonical zero-vision semantic role for any UI element across QML, Bloodlang, Win32/UIA,
/// AT-SPI2, and Mobile. Guaranteed 1-byte `Copy`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SemanticRole {
    Window,
    Panel,
    Dialog,
    Button,
    Toggle,
    TextField,
    PasswordField,
    Slider,
    ListItem,
    MenuItem,
    Tab,
    RadioButton,
    Checkbox,
    Chip,
    Label,
    Link,
    Image,
    ScrollArea,
    Toolbar,
    Dock,
    Menu,
    Custom,
}

impl SemanticRole {
    #[inline(always)]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Window => "window",
            Self::Panel => "panel",
            Self::Dialog => "dialog",
            Self::Button => "button",
            Self::Toggle => "toggle",
            Self::TextField => "text_field",
            Self::PasswordField => "password_field",
            Self::Slider => "slider",
            Self::ListItem => "list_item",
            Self::MenuItem => "menu_item",
            Self::Tab => "tab",
            Self::RadioButton => "radio_button",
            Self::Checkbox => "checkbox",
            Self::Chip => "chip",
            Self::Label => "label",
            Self::Link => "link",
            Self::Image => "image",
            Self::ScrollArea => "scroll_area",
            Self::Toolbar => "toolbar",
            Self::Dock => "dock",
            Self::Menu => "menu",
            Self::Custom => "custom",
        }
    }
}

impl FromStr for SemanticRole {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "window" => Ok(Self::Window),
            "panel" => Ok(Self::Panel),
            "dialog" => Ok(Self::Dialog),
            "button" | "pushbutton" => Ok(Self::Button),
            "toggle" | "switch" => Ok(Self::Toggle),
            "text_field" | "textfield" | "editabletext" | "entry" => Ok(Self::TextField),
            "password_field" | "passwordfield" | "passwordtext" => Ok(Self::PasswordField),
            "slider" => Ok(Self::Slider),
            "list_item" | "listitem" => Ok(Self::ListItem),
            "menu_item" | "menuitem" => Ok(Self::MenuItem),
            "tab" | "pagetab" => Ok(Self::Tab),
            "radio_button" | "radiobutton" => Ok(Self::RadioButton),
            "checkbox" | "check_box" => Ok(Self::Checkbox),
            "chip" => Ok(Self::Chip),
            "label" | "statictext" => Ok(Self::Label),
            "link" => Ok(Self::Link),
            "image" | "graphic" => Ok(Self::Image),
            "scroll_area" | "scrollarea" => Ok(Self::ScrollArea),
            "toolbar" => Ok(Self::Toolbar),
            "dock" => Ok(Self::Dock),
            "menu" | "popupmenu" => Ok(Self::Menu),
            "custom" => Ok(Self::Custom),
            other => Err(format!("unknown semantic role: {other}")),
        }
    }
}

/// Screen-space logical bounding rectangle for a semantic UI node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SemanticRect {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
}

impl SemanticRect {
    #[inline(always)]
    pub const fn new(x: i32, y: i32, w: u32, h: u32) -> Self {
        Self { x, y, w, h }
    }

    #[inline(always)]
    pub const fn is_empty(self) -> bool {
        self.w == 0 || self.h == 0
    }

    #[inline(always)]
    pub const fn center(self) -> (i32, i32) {
        (
            self.x.saturating_add((self.w / 2) as i32),
            self.y.saturating_add((self.h / 2) as i32),
        )
    }
}

/// Live interactive state of a semantic UI node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemanticState {
    pub enabled: bool,
    pub visible: bool,
    pub focused: bool,
    pub checked: Option<bool>,
    pub selected: Option<bool>,
    pub expanded: Option<bool>,
    pub password: bool,
    pub sensitive: bool,
    pub value: Option<String>,
}

impl Default for SemanticState {
    fn default() -> Self {
        Self {
            enabled: true,
            visible: true,
            focused: false,
            checked: None,
            selected: None,
            expanded: None,
            password: false,
            sensitive: false,
            value: None,
        }
    }
}

/// Canonical 1-byte `Copy` action kinds supported by every OSmund zero-vision semantic UI tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SemanticActionKind {
    Observe,
    Find,
    Click,
    RightClick,
    Hover,
    Type,
    Key,
    Scroll,
    Focus,
    SetProp,
    IpcCall,
    SetLayout,
}

impl SemanticActionKind {
    pub const ALL: [Self; 12] = [
        Self::Observe,
        Self::Find,
        Self::Click,
        Self::RightClick,
        Self::Hover,
        Self::Type,
        Self::Key,
        Self::Scroll,
        Self::Focus,
        Self::SetProp,
        Self::IpcCall,
        Self::SetLayout,
    ];

    #[inline(always)]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Observe => "observe",
            Self::Find => "find",
            Self::Click => "click",
            Self::RightClick => "right_click",
            Self::Hover => "hover",
            Self::Type => "type",
            Self::Key => "key",
            Self::Scroll => "scroll",
            Self::Focus => "focus",
            Self::SetProp => "set_prop",
            Self::IpcCall => "ipc_call",
            Self::SetLayout => "set_layout",
        }
    }

    #[inline(always)]
    pub const fn mcp_tool_name(self) -> &'static str {
        match self {
            Self::Observe => "ui_observe",
            Self::Find => "ui_find",
            Self::Click => "ui_click",
            Self::RightClick => "ui_right_click",
            Self::Hover => "ui_hover",
            Self::Type => "ui_type",
            Self::Key => "ui_key",
            Self::Scroll => "ui_scroll",
            Self::Focus => "ui_focus",
            Self::SetProp => "ui_set_prop",
            Self::IpcCall => "ui_ipc_call",
            Self::SetLayout => "ui_set_layout",
        }
    }

    #[inline(always)]
    pub const fn requires_takeover_gate(self) -> bool {
        !matches!(self, Self::Observe | Self::Find)
    }
}

impl FromStr for SemanticActionKind {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "observe" | "ui_observe" => Ok(Self::Observe),
            "find" | "ui_find" => Ok(Self::Find),
            "click" | "ui_click" => Ok(Self::Click),
            "right_click" | "ui_right_click" => Ok(Self::RightClick),
            "hover" | "ui_hover" => Ok(Self::Hover),
            "type" | "ui_type" => Ok(Self::Type),
            "key" | "ui_key" => Ok(Self::Key),
            "scroll" | "ui_scroll" => Ok(Self::Scroll),
            "focus" | "ui_focus" => Ok(Self::Focus),
            "set_prop" | "ui_set_prop" => Ok(Self::SetProp),
            "ipc_call" | "ui_ipc_call" => Ok(Self::IpcCall),
            "set_layout" | "ui_set_layout" => Ok(Self::SetLayout),
            other => Err(format!("unknown semantic action: {other}")),
        }
    }
}

/// Filter criteria for `ui_find` / `SemanticAction::Find`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemanticQuery {
    pub id: Option<String>,
    pub role: Option<SemanticRole>,
    pub name_contains: Option<String>,
    pub text_contains: Option<String>,
    pub action: Option<SemanticActionKind>,
    pub only_visible: bool,
    pub max_results: usize,
}

impl Default for SemanticQuery {
    fn default() -> Self {
        Self {
            id: None,
            role: None,
            name_contains: None,
            text_contains: None,
            action: None,
            only_visible: true,
            max_results: 32,
        }
    }
}

/// Typed zero-vision semantic UI action dispatched through `TakeoverGate`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SemanticAction {
    Observe {
        max_depth: Option<u8>,
        include_hidden: bool,
    },
    Find(SemanticQuery),
    Click {
        target_id: String,
    },
    RightClick {
        target_id: String,
    },
    Hover {
        target_id: String,
    },
    Type {
        target_id: String,
        text: String,
        submit: bool,
    },
    Key {
        combo: String,
        target_id: Option<String>,
    },
    Scroll {
        target_id: String,
        delta_x: i32,
        delta_y: i32,
    },
    Focus {
        target_id: String,
    },
    SetProp {
        target_id: String,
        property: String,
        value: String,
    },
    IpcCall {
        target: String,
        method: String,
        payload_json: String,
    },
    SetLayout {
        layout_id: String,
    },
}

impl SemanticAction {
    #[inline(always)]
    pub const fn kind(&self) -> SemanticActionKind {
        match self {
            Self::Observe { .. } => SemanticActionKind::Observe,
            Self::Find(_) => SemanticActionKind::Find,
            Self::Click { .. } => SemanticActionKind::Click,
            Self::RightClick { .. } => SemanticActionKind::RightClick,
            Self::Hover { .. } => SemanticActionKind::Hover,
            Self::Type { .. } => SemanticActionKind::Type,
            Self::Key { .. } => SemanticActionKind::Key,
            Self::Scroll { .. } => SemanticActionKind::Scroll,
            Self::Focus { .. } => SemanticActionKind::Focus,
            Self::SetProp { .. } => SemanticActionKind::SetProp,
            Self::IpcCall { .. } => SemanticActionKind::IpcCall,
            Self::SetLayout { .. } => SemanticActionKind::SetLayout,
        }
    }

    #[inline(always)]
    pub const fn requires_takeover_gate(&self) -> bool {
        self.kind().requires_takeover_gate()
    }

    /// Returns a human-readable summary string fed to `classify_sensitive_action`.
    pub fn sensitive_summary(&self) -> Cow<'_, str> {
        match self {
            Self::Observe { .. } | Self::Find(_) => Cow::Borrowed(""),
            Self::Click { target_id }
            | Self::RightClick { target_id }
            | Self::Hover { target_id }
            | Self::Focus { target_id } => Cow::Borrowed(target_id.as_str()),
            Self::Type {
                target_id, text, ..
            } => Cow::Owned(format!("{target_id} {text}")),
            Self::Key { combo, target_id } => match target_id {
                Some(t) => Cow::Owned(format!("{t} {combo}")),
                None => Cow::Borrowed(combo.as_str()),
            },
            Self::Scroll { target_id, .. } => Cow::Borrowed(target_id.as_str()),
            Self::SetProp {
                target_id,
                property,
                value,
            } => Cow::Owned(format!("{target_id}.{property}={value}")),
            Self::IpcCall {
                target,
                method,
                payload_json,
            } => Cow::Owned(format!("{target} {method} {payload_json}")),
            Self::SetLayout { layout_id } => Cow::Owned(format!("layout {layout_id}")),
        }
    }

    /// Zero-dependency parser converting an MCP `ui_*` tool invocation into a typed `SemanticAction`.
    pub fn from_tool_call(tool_name: &str, args_json: &str) -> Result<Self, String> {
        let kind = SemanticActionKind::from_str(tool_name)?;
        let req_str = |key: &str| -> Result<String, String> {
            extract_single_field(args_json, key)
                .and_then(parse_json_string_cow)
                .map(|c| c.into_owned())
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| format!("{tool_name}: missing required string argument '{key}'"))
        };
        let opt_str = |key: &str| -> Option<String> {
            extract_single_field(args_json, key)
                .and_then(parse_json_string_cow)
                .map(|c| c.into_owned())
                .filter(|s| !s.is_empty())
        };
        let opt_bool = |key: &str, default: bool| -> bool {
            match extract_single_field(args_json, key) {
                Some("true") => true,
                Some("false") => false,
                _ => default,
            }
        };
        let opt_i32 = |key: &str, default: i32| -> Result<i32, String> {
            match extract_single_field(args_json, key) {
                None => Ok(default),
                Some(raw) => raw
                    .parse::<i32>()
                    .map_err(|_| format!("{tool_name}: invalid integer for '{key}': {raw}")),
            }
        };
        let target_id_field = || -> Result<String, String> {
            if let Some(id) = opt_str("id").or_else(|| opt_str("target_id")) {
                Ok(id)
            } else {
                Err(format!(
                    "{tool_name}: missing required string argument 'id' (or 'target_id')"
                ))
            }
        };

        match kind {
            SemanticActionKind::Observe => {
                let max_depth = match extract_single_field(args_json, "max_depth") {
                    None => None,
                    Some(raw) => Some(raw.parse::<u8>().map_err(|_| {
                        format!("{tool_name}: invalid u8 for 'max_depth': {raw}")
                    })?),
                };
                Ok(Self::Observe {
                    max_depth,
                    include_hidden: opt_bool("include_hidden", false),
                })
            }
            SemanticActionKind::Find => {
                let role = match opt_str("role") {
                    Some(r) => Some(SemanticRole::from_str(&r)?),
                    None => None,
                };
                let action = match opt_str("action") {
                    Some(a) => Some(SemanticActionKind::from_str(&a)?),
                    None => None,
                };
                let max_results = opt_i32("max_results", 32)?.clamp(1, 256) as usize;
                Ok(Self::Find(SemanticQuery {
                    id: opt_str("id"),
                    role,
                    name_contains: opt_str("name").or_else(|| opt_str("name_contains")),
                    text_contains: opt_str("text").or_else(|| opt_str("text_contains")),
                    action,
                    only_visible: opt_bool("only_visible", true),
                    max_results,
                }))
            }
            SemanticActionKind::Click => Ok(Self::Click {
                target_id: target_id_field()?,
            }),
            SemanticActionKind::RightClick => Ok(Self::RightClick {
                target_id: target_id_field()?,
            }),
            SemanticActionKind::Hover => Ok(Self::Hover {
                target_id: target_id_field()?,
            }),
            SemanticActionKind::Type => {
                let target_id = target_id_field()?;
                let text = extract_single_field(args_json, "text")
                    .and_then(parse_json_string_cow)
                    .map(|c| c.into_owned())
                    .ok_or_else(|| format!("{tool_name}: missing required string argument 'text'"))?;
                Ok(Self::Type {
                    target_id,
                    text,
                    submit: opt_bool("submit", false),
                })
            }
            SemanticActionKind::Key => Ok(Self::Key {
                combo: opt_str("combo")
                    .or_else(|| opt_str("key"))
                    .ok_or_else(|| format!("{tool_name}: missing required string argument 'key'"))?,
                target_id: opt_str("id").or_else(|| opt_str("target_id")),
            }),
            SemanticActionKind::Scroll => Ok(Self::Scroll {
                target_id: target_id_field()?,
                delta_x: opt_i32("delta_x", 0)?,
                delta_y: opt_i32("delta_y", -120)?,
            }),
            SemanticActionKind::Focus => Ok(Self::Focus {
                target_id: target_id_field()?,
            }),
            SemanticActionKind::SetProp => Ok(Self::SetProp {
                target_id: target_id_field()?,
                property: req_str("property")?,
                value: extract_single_field(args_json, "value")
                    .map(|raw| {
                        parse_json_string_cow(raw)
                            .map(|c| c.into_owned())
                            .unwrap_or_else(|| raw.to_string())
                    })
                    .ok_or_else(|| format!("{tool_name}: missing required argument 'value'"))?,
            }),
            SemanticActionKind::IpcCall => {
                let target = req_str("target")?;
                let method = req_str("method")?;
                let payload_json = extract_single_field(args_json, "payload")
                    .unwrap_or("{}")
                    .to_string();
                Ok(Self::IpcCall {
                    target,
                    method,
                    payload_json,
                })
            }
            SemanticActionKind::SetLayout => {
                let raw_id = opt_str("layout_id")
                    .or_else(|| opt_str("id"))
                    .ok_or_else(|| {
                        format!("{tool_name}: missing required string argument 'layout_id'")
                    })?;
                let normalized = if let Some(preset) = builtin_layout(&raw_id) {
                    preset.id
                } else if is_safe_path_segment(&raw_id) {
                    raw_id
                } else {
                    return Err(format!(
                        "{tool_name}: invalid layout_id '{raw_id}' (must be a safe path segment)"
                    ));
                };
                Ok(Self::SetLayout {
                    layout_id: normalized,
                })
            }
        }
    }
}

/// Canonical Zero-Vision Semantic UI node shared across `osmund-shell`, Quickshell, Linux,
/// Windows, and Mobile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemanticNode {
    pub id: String,
    pub role: SemanticRole,
    pub name: String,
    pub text: Option<String>,
    pub rect: SemanticRect,
    pub state: SemanticState,
    pub actions: Vec<SemanticActionKind>,
    pub ipc_target: Option<String>,
    pub children: Vec<SemanticNode>,
}

impl SemanticNode {
    #[inline]
    pub fn new(id: impl Into<String>, role: SemanticRole, name: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            role,
            name: name.into(),
            text: None,
            rect: SemanticRect::default(),
            state: SemanticState::default(),
            actions: Vec::new(),
            ipc_target: None,
            children: Vec::new(),
        }
    }

    /// Recursively counts all nodes in this subtree (including `self`).
    pub fn node_count(&self) -> usize {
        1 + self.children.iter().map(Self::node_count).sum::<usize>()
    }

    /// Depth-first lookup by exact semantic `id`.
    pub fn find_by_id(&self, id: &str) -> Option<&Self> {
        if self.id == id {
            return Some(self);
        }
        for child in &self.children {
            if let Some(found) = child.find_by_id(id) {
                return Some(found);
            }
        }
        None
    }

    /// Collects matching nodes in pre-order traversal up to `query.max_results`.
    pub fn find_matching<'a>(&'a self, query: &SemanticQuery, out: &mut Vec<&'a Self>) {
        if out.len() >= query.max_results {
            return;
        }
        if query.only_visible && !self.state.visible {
            return;
        }
        if self.matches_query(query) {
            out.push(self);
            if out.len() >= query.max_results {
                return;
            }
        }
        for child in &self.children {
            child.find_matching(query, out);
            if out.len() >= query.max_results {
                return;
            }
        }
    }

    fn matches_query(&self, q: &SemanticQuery) -> bool {
        if let Some(id) = &q.id {
            if &self.id != id {
                return false;
            }
        }
        if let Some(role) = q.role {
            if self.role != role {
                return false;
            }
        }
        if let Some(needle) = &q.name_contains {
            if !contains_ascii_ignore_case(&self.name, needle) {
                return false;
            }
        }
        if let Some(needle) = &q.text_contains {
            // Password fields must never be queryable by secret contents.
            if self.role == SemanticRole::PasswordField || self.state.password {
                return false;
            }
            match &self.text {
                Some(t) if contains_ascii_ignore_case(t, needle) => {}
                _ => return false,
            }
        }
        if let Some(act) = q.action {
            if !self.actions.contains(&act) {
                return false;
            }
        }
        true
    }

    /// Streams canonical JSON into `out` in a single allocation pass, applying PII redaction and
    /// unconditionally masking password contents.
    pub fn write_json(
        &self,
        out: &mut String,
        redact: bool,
        max_depth: Option<u8>,
        include_hidden: bool,
    ) {
        self.write_json_inner(out, redact, 0, max_depth, include_hidden);
    }

    fn write_json_inner(
        &self,
        out: &mut String,
        redact: bool,
        depth: u8,
        max_depth: Option<u8>,
        include_hidden: bool,
    ) {
        let is_secret = self.role == SemanticRole::PasswordField || self.state.password;
        out.push_str("{\"id\":");
        push_json_string(out, &self.id);
        out.push_str(",\"role\":");
        push_json_string(out, self.role.as_str());
        out.push_str(",\"name\":");
        write_maybe_redacted(out, &self.name, redact);

        if let Some(text) = &self.text {
            out.push_str(",\"text\":");
            if is_secret {
                out.push_str("\"<REDACTED_SECRET>\"");
            } else {
                write_maybe_redacted(out, text, redact);
            }
        }

        let _ = write!(
            out,
            ",\"rect\":{{\"x\":{},\"y\":{},\"w\":{},\"h\":{}}}",
            self.rect.x, self.rect.y, self.rect.w, self.rect.h
        );

        out.push_str(",\"state\":{\"enabled\":");
        out.push_str(if self.state.enabled { "true" } else { "false" });
        out.push_str(",\"visible\":");
        out.push_str(if self.state.visible { "true" } else { "false" });
        out.push_str(",\"focused\":");
        out.push_str(if self.state.focused { "true" } else { "false" });
        if let Some(checked) = self.state.checked {
            out.push_str(",\"checked\":");
            out.push_str(if checked { "true" } else { "false" });
        }
        if let Some(selected) = self.state.selected {
            out.push_str(",\"selected\":");
            out.push_str(if selected { "true" } else { "false" });
        }
        if let Some(expanded) = self.state.expanded {
            out.push_str(",\"expanded\":");
            out.push_str(if expanded { "true" } else { "false" });
        }
        if is_secret {
            out.push_str(",\"password\":true");
        }
        if self.state.sensitive {
            out.push_str(",\"sensitive\":true");
        }
        if let Some(val) = &self.state.value {
            out.push_str(",\"value\":");
            if is_secret {
                out.push_str("\"<REDACTED_SECRET>\"");
            } else {
                write_maybe_redacted(out, val, redact);
            }
        }
        out.push('}');

        out.push_str(",\"actions\":[");
        for (idx, act) in self.actions.iter().enumerate() {
            if idx > 0 {
                out.push(',');
            }
            push_json_string(out, act.as_str());
        }
        out.push(']');

        if let Some(ipc) = &self.ipc_target {
            out.push_str(",\"ipc_target\":");
            push_json_string(out, ipc);
        }

        out.push_str(",\"children\":[");
        let allow_children = max_depth.is_none_or(|m| depth < m);
        if allow_children {
            let mut emitted = 0usize;
            for child in &self.children {
                if !include_hidden && !child.state.visible {
                    continue;
                }
                if emitted > 0 {
                    out.push(',');
                }
                child.write_json_inner(out, redact, depth.saturating_add(1), max_depth, include_hidden);
                emitted += 1;
            }
        }
        out.push_str("]}");
    }
}

/// Complete live semantic UI snapshot returned by `ui_observe` (0 vision tokens).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemanticTree {
    pub surface_id: String,
    pub app_id: String,
    pub layout_id: String,
    pub timestamp_unix_ms: u64,
    pub focused_node_id: Option<String>,
    pub root: SemanticNode,
}

impl SemanticTree {
    #[inline]
    pub fn find_by_id(&self, id: &str) -> Option<&SemanticNode> {
        self.root.find_by_id(id)
    }

    pub fn find_matching(&self, query: &SemanticQuery) -> Vec<&SemanticNode> {
        let mut out = Vec::with_capacity(query.max_results.min(16));
        self.root.find_matching(query, &mut out);
        out
    }

    /// Serializes the full semantic UI tree with PII redaction and password masking.
    pub fn to_json_redacted(&self) -> String {
        self.to_json_filtered(None, false, true)
    }

    /// Serializes the semantic UI tree with optional depth cap, hidden-node toggle, and redaction.
    pub fn to_json_filtered(
        &self,
        max_depth: Option<u8>,
        include_hidden: bool,
        redact: bool,
    ) -> String {
        let est_nodes = self.root.node_count().min(1024);
        let mut out = String::with_capacity(est_nodes * 180 + 192);
        out.push_str("{\"surface_id\":");
        push_json_string(&mut out, &self.surface_id);
        out.push_str(",\"app_id\":");
        push_json_string(&mut out, &self.app_id);
        out.push_str(",\"layout_id\":");
        push_json_string(&mut out, &self.layout_id);
        let _ = write!(out, ",\"timestamp_unix_ms\":{}", self.timestamp_unix_ms);
        if let Some(focused) = &self.focused_node_id {
            out.push_str(",\"focused_node_id\":");
            push_json_string(&mut out, focused);
        }
        out.push_str(",\"root\":");
        self.root
            .write_json(&mut out, redact, max_depth, include_hidden);
        out.push('}');
        out
    }
}

/// Zero-`dyn` native UI backend trait implemented by `osmund-shell`, Quickshell bridges,
/// `osmund-win`, `osmund-linux`, and `osmund-mobile`.
pub trait SemanticUiBackend {
    fn server_name(&self) -> &'static str {
        OSMUND_UI_SERVER
    }
    fn observe_tree(&self) -> Result<SemanticTree, String>;
    fn execute_action(&self, action: &SemanticAction) -> Result<String, String>;
    fn is_screen_locked(&self) -> bool {
        false
    }
    fn mouse_yanked_since_arm(&self) -> bool {
        false
    }
    fn on_stop(&self) {}
}

/// Reusable zero-`dyn` native `<bin> mcp` provider wiring `SemanticUiBackend` through
/// `TakeoverGate` (`2.5s` grace, mouse-yank override, `Esc×2`, lock-screen pause),
/// `classify_sensitive_action`, and `osmund_core::redact_pii()`.
pub struct SemanticMcpProvider<B: SemanticUiBackend, C: Fn() -> u64> {
    backend: B,
    gate: RefCell<TakeoverGate>,
    clock: C,
}

impl<B: SemanticUiBackend, C: Fn() -> u64> SemanticMcpProvider<B, C> {
    #[inline]
    pub fn with_clock(backend: B, policy: SafetyPolicy, clock: C) -> Self {
        Self {
            backend,
            gate: RefCell::new(TakeoverGate::new(policy)),
            clock,
        }
    }

    #[inline]
    pub fn backend(&self) -> &B {
        &self.backend
    }

    /// Arms the takeover gate after the mandatory `2.5s` grace countdown completes cleanly.
    #[inline]
    pub fn arm_at(&self, now_unix: u64) {
        self.gate.borrow_mut().mark_armed(now_unix);
    }

    /// Immediately aborts automation (e.g. `Esc×2`, mouse yank, or HUD Stop click).
    #[inline]
    pub fn cancel(&self, reason: CancelReason) {
        self.gate.borrow_mut().cancel(reason);
        self.backend.on_stop();
    }

    /// Clears a prior abort flag once the human resumes automation (still requires grace re-arm).
    #[inline]
    pub fn resume(&self) {
        self.gate.borrow_mut().stop_and_rearm();
    }

    #[inline]
    pub fn is_armed(&self) -> bool {
        self.gate.borrow().is_armed((self.clock)())
    }
}

/// System-clock helper for production `<bin> mcp` stdio servers.
#[inline]
pub fn system_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Constructs a `SemanticMcpProvider` using the monotonic wall Unix clock.
#[inline]
pub fn new_semantic_mcp_provider<B: SemanticUiBackend>(
    backend: B,
    policy: SafetyPolicy,
) -> SemanticMcpProvider<B, fn() -> u64> {
    SemanticMcpProvider::with_clock(backend, policy, system_unix_secs)
}

/// One-line zero-`dyn` native `<bin> mcp` JSON-RPC 2.0 stdio server entrypoint.
pub fn serve_semantic_mcp_stdio<B, R, W>(
    backend: B,
    policy: SafetyPolicy,
    reader: R,
    writer: W,
) -> Result<usize, String>
where
    B: SemanticUiBackend,
    R: BufRead,
    W: Write,
{
    let server = McpJsonRpcServer::new(new_semantic_mcp_provider(backend, policy));
    server.serve_stdio(reader, writer)
}

impl<B: SemanticUiBackend, C: Fn() -> u64> McpToolProvider for SemanticMcpProvider<B, C> {
    fn server_name(&self) -> &'static str {
        self.backend.server_name()
    }

    fn tool_names(&self) -> Vec<&'static str> {
        OSMUND_UI_TOOLS.to_vec()
    }

    fn call_tool(&self, tool: &str, args_json: &str) -> Result<String, String> {
        if tool == "ui_stop" {
            self.cancel(CancelReason::HudStopClicked);
            return Ok("{\"stopped\":true,\"reason\":\"hud_stop_clicked\"}".into());
        }

        let action = SemanticAction::from_tool_call(tool, args_json)?;
        match &action {
            SemanticAction::Observe {
                max_depth,
                include_hidden,
            } => {
                let tree = self.backend.observe_tree()?;
                return Ok(tree.to_json_filtered(*max_depth, *include_hidden, true));
            }
            SemanticAction::Find(query) => {
                let tree = self.backend.observe_tree()?;
                let matches = tree.find_matching(query);
                let mut out = String::with_capacity(matches.len() * 192 + 64);
                out.push_str("{\"surface_id\":");
                push_json_string(&mut out, &tree.surface_id);
                let _ = write!(out, ",\"count\":{},\"matches\":[", matches.len());
                for (idx, node) in matches.iter().enumerate() {
                    if idx > 0 {
                        out.push(',');
                    }
                    // Emit shallow node summaries (depth 0) for ultra-low token usage.
                    node.write_json(&mut out, true, Some(0), !query.only_visible);
                }
                out.push_str("]}");
                return Ok(out);
            }
            _ => {}
        }

        // All mutating UI actions pass through TakeoverGate (2.5s grace, mouse-yank, lock-screen,
        // sensitive-action check) before reaching the backend.
        let now = (self.clock)();
        let summary = action.sensitive_summary();
        let is_sensitive = classify_sensitive_action(tool, args_json).is_some()
            || classify_sensitive_action(tool, summary.as_ref()).is_some();
        if self.backend.mouse_yanked_since_arm() {
            self.gate.borrow_mut().on_mouse_yank();
        }
        let decision = self
            .gate
            .borrow()
            .evaluate(now, self.backend.is_screen_locked(), is_sensitive);

        match decision {
            GateDecision::Allow => {
                let raw_result = self.backend.execute_action(&action)?;
                self.gate.borrow_mut().touch_activity(now);
                Ok(redact_pii_cow(&raw_result).into_owned())
            }
            GateDecision::RequireGraceCountdown { duration_ms } => Err(format!(
                "{{\"blocked\":true,\"reason\":\"grace_countdown_required\",\"grace_ms\":{duration_ms}}}"
            )),
            GateDecision::RequireConfirmation => Err(
                "{\"blocked\":true,\"reason\":\"sensitive_confirmation_required\"}".into(),
            ),
            GateDecision::Blocked(reason) => Err(format_block_reason(reason)),
        }
    }
}

fn format_block_reason(reason: BlockReason) -> String {
    let tag = match reason {
        BlockReason::McpControlDisabled => "mcp_control_disabled",
        BlockReason::ScreenLocked => "screen_locked",
        BlockReason::Aborted(CancelReason::MouseMoved) => "mouse_yank_override",
        BlockReason::Aborted(CancelReason::EscapeDoublePress) => "escape_double_press",
        BlockReason::Aborted(CancelReason::HudStopClicked) => "hud_stop_clicked",
        BlockReason::Aborted(CancelReason::ScreenLocked) => "screen_locked",
        BlockReason::GraceCountdownRequired { duration_ms } => {
            return format!(
                "{{\"blocked\":true,\"reason\":\"grace_countdown_required\",\"grace_ms\":{duration_ms}}}"
            );
        }
        BlockReason::SensitiveConfirmationRequired => "sensitive_confirmation_required",
    };
    format!("{{\"blocked\":true,\"reason\":\"{tag}\"}}")
}

#[inline]
fn write_maybe_redacted(out: &mut String, text: &str, redact: bool) {
    if redact {
        let safe = redact_pii_cow(text);
        push_json_string(out, safe.as_ref());
    } else {
        push_json_string(out, text);
    }
}

/// ASCII case-insensitive substring check with zero heap allocation.
#[inline]
fn contains_ascii_ignore_case(haystack: &str, needle: &str) -> bool {
    let h = haystack.as_bytes();
    let n = needle.as_bytes();
    if n.is_empty() {
        return true;
    }
    if n.len() > h.len() {
        return false;
    }
    h.windows(n.len())
        .any(|win| win.eq_ignore_ascii_case(n))
}
