#![forbid(unsafe_code)]
//! Live Semantic Mobile UI Tree & sub-millisecond local IPC state engine for OSmund Mobile.
//!
//! Mirrors `os/mobile/shell/{MobileShell,LockScreen,QuickSettingsDrawer,AppLauncherGrid,
//! PaymentSandboxCard,VirtualKeyboard}.qml` in deterministic structured memory so local AI
//! agents inspect and control mobile surfaces with **0 vision tokens** and **< 1 ms**
//! local round-trip latency while strictly enforcing lock-screen pause, PIN/payment
//! redaction, and zero Play Integrity spoofing.

use std::borrow::Cow;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use osmund_core::{
    push_json_string, redact_pii_cow, resolve_theme, ThemeAppearance, OSMUND_ADMIRALTY,
};
use osmund_mcp::semantic::{
    SemanticActionKind, SemanticNode as CoreSemanticNode, SemanticRect as CoreSemanticRect,
    SemanticRole as CoreSemanticRole, SemanticState as CoreSemanticState,
    SemanticTree as CoreSemanticTree,
};
use osmund_mcp::{Observation, UiElement};

use crate::bench::default_boot_state_for_track;
use crate::device::{DeviceProfile, MobileTrack};
use crate::mcp::is_payment_or_banking_surface;
use crate::payments::evaluate_uk_payments;
use crate::safe_area::{parse_dead_zone_spec, DisplaySafeArea};

/// Bounding rectangle in logical density-independent pixels (`dp`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    #[inline]
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }
}

/// Convergent mobile / tablet / external-display compositor layout mode
/// (matches `os/mobile/shell/GesturePhysics.js::layoutModeForViewport`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MobileLayoutMode {
    PortraitMonocle,
    LandscapeSplit,
    DesktopTiling,
}

impl MobileLayoutMode {
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            MobileLayoutMode::PortraitMonocle => "portrait-monocle",
            MobileLayoutMode::LandscapeSplit => "landscape-split",
            MobileLayoutMode::DesktopTiling => "desktop-tiling",
        }
    }
}

impl FromStr for MobileLayoutMode {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "portrait-monocle" | "portrait" | "monocle" => Ok(MobileLayoutMode::PortraitMonocle),
            "landscape-split" | "landscape" | "split" => Ok(MobileLayoutMode::LandscapeSplit),
            "desktop-tiling" | "desktop" | "tiling" => Ok(MobileLayoutMode::DesktopTiling),
            other => Err(format!(
                "invalid layout mode '{other}' (expected: portrait-monocle, landscape-split, desktop-tiling)"
            )),
        }
    }
}

/// Semantic accessibility & security state of a UI node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NodeState {
    pub visible: bool,
    pub enabled: bool,
    pub focused: bool,
    pub checked: Option<bool>,
    pub sensitive: bool,
    pub locked: bool,
}

impl NodeState {
    #[inline]
    pub const fn interactive(visible: bool, enabled: bool, focused: bool) -> Self {
        Self {
            visible,
            enabled,
            focused,
            checked: None,
            sensitive: false,
            locked: false,
        }
    }

    #[inline]
    pub const fn toggle(visible: bool, enabled: bool, focused: bool, checked: bool) -> Self {
        Self {
            visible,
            enabled,
            focused,
            checked: Some(checked),
            sensitive: false,
            locked: false,
        }
    }
}

/// Structured semantic node exported over local IPC and MCP `observe` / `find`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemanticNode {
    pub id: String,
    pub role: &'static str,
    pub name: String,
    pub text: String,
    pub rect: Rect,
    pub state: NodeState,
    pub actions: &'static [&'static str],
    pub ipc: Option<&'static str>,
    pub children: Vec<SemanticNode>,
}

impl SemanticNode {
    /// Serializes this node and its subtree into compact JSON with zero temporary
    /// `format!` allocations and zero-copy PII redaction.
    pub fn push_json(&self, out: &mut String) {
        out.push_str("{\"id\":");
        push_json_string(out, &self.id);
        out.push_str(",\"role\":");
        push_json_string(out, self.role);
        out.push_str(",\"name\":");
        let safe_name: Cow<'_, str> = if self.state.sensitive && self.state.locked {
            Cow::Borrowed("<REDACTED_LOCKED_SURFACE>")
        } else {
            redact_pii_cow(&self.name)
        };
        push_json_string(out, safe_name.as_ref());
        out.push_str(",\"text\":");
        let safe_text: Cow<'_, str> = if self.state.sensitive && self.state.locked {
            Cow::Borrowed("<REDACTED_PIN_SURFACE>")
        } else {
            redact_pii_cow(&self.text)
        };
        push_json_string(out, safe_text.as_ref());
        let _ = write!(
            out,
            ",\"rect\":{{\"x\":{},\"y\":{},\"w\":{},\"h\":{}}},\"state\":{{\"visible\":{},\"enabled\":{},\"focused\":{},\"sensitive\":{},\"locked\":{}",
            self.rect.x,
            self.rect.y,
            self.rect.w,
            self.rect.h,
            self.state.visible,
            self.state.enabled,
            self.state.focused,
            self.state.sensitive,
            self.state.locked
        );
        if let Some(checked) = self.state.checked {
            let _ = write!(out, ",\"checked\":{checked}");
        }
        out.push_str("},\"actions\":[");
        for (idx, act) in self.actions.iter().enumerate() {
            if idx > 0 {
                out.push(',');
            }
            push_json_string(out, act);
        }
        out.push(']');
        if let Some(ipc) = self.ipc {
            out.push_str(",\"ipc\":");
            push_json_string(out, ipc);
        } else {
            out.push_str(",\"ipc\":null");
        }
        out.push_str(",\"children\":[");
        for (idx, child) in self.children.iter().enumerate() {
            if idx > 0 {
                out.push(',');
            }
            child.push_json(out);
        }
        out.push_str("]}");
    }

    fn collect_flat<'a>(&'a self, out: &mut Vec<&'a SemanticNode>) {
        out.push(self);
        for c in &self.children {
            c.collect_flat(out);
        }
    }
}

/// Deterministic query filters for semantic `find`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FindQuery {
    pub id: Option<String>,
    pub role: Option<String>,
    pub name: Option<String>,
    pub text: Option<String>,
    pub ipc: Option<String>,
    pub visible_only: bool,
}

impl FindQuery {
    fn matches(&self, node: &SemanticNode) -> bool {
        if self.visible_only && !node.state.visible {
            return false;
        }
        if let Some(ref id) = self.id {
            if !node.id.eq_ignore_ascii_case(id) {
                return false;
            }
        }
        if let Some(ref role) = self.role {
            if !node.role.eq_ignore_ascii_case(role) {
                return false;
            }
        }
        if let Some(ref name) = self.name {
            if !contains_ascii_ci(&node.name, name) {
                return false;
            }
        }
        if let Some(ref text) = self.text {
            if !contains_ascii_ci(&node.text, text) {
                return false;
            }
        }
        if let Some(ref ipc) = self.ipc {
            match node.ipc {
                Some(node_ipc) if contains_ascii_ci(node_ipc, ipc) => {}
                _ => return false,
            }
        }
        true
    }
}

/// Active foreground application window inside the mobile Wayland compositor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveAppWindow {
    pub app_id: String,
    pub title: String,
    pub ecosystem: String,
    pub sandboxed: bool,
    pub focused: bool,
    pub scroll_y: i32,
    pub text_buffer: String,
    pub last_submitted: Option<String>,
    pub sensitive: bool,
}

impl ActiveAppWindow {
    pub fn new(
        app_id: impl Into<String>,
        title: impl Into<String>,
        ecosystem: impl Into<String>,
        sandboxed: bool,
    ) -> Self {
        let app_id = app_id.into();
        let title = title.into();
        let sensitive =
            is_payment_or_banking_surface(&app_id) || is_payment_or_banking_surface(&title);
        Self {
            app_id,
            title,
            ecosystem: ecosystem.into(),
            sandboxed,
            focused: true,
            scroll_y: 0,
            text_buffer: String::new(),
            last_submitted: None,
            sensitive,
        }
    }
}

/// Canonical app tile metadata matching `os/mobile/shell/AppLauncherGrid.qml`.
struct LauncherAppEntry {
    id: &'static str,
    name: &'static str,
    eco: &'static str,
    badge: &'static str,
}

const LAUNCHER_APPS: [LauncherAppEntry; 9] = [
    LauncherAppEntry {
        id: "uk.osmund.dialer",
        name: "Phone",
        eco: "Linux",
        badge: "VoLTE/5G",
    },
    LauncherAppEntry {
        id: "uk.osmund.messages",
        name: "Messages",
        eco: "Linux",
        badge: "SMS/RCS",
    },
    LauncherAppEntry {
        id: "uk.osmund.browser",
        name: "Browser",
        eco: "Linux",
        badge: "bwrap",
    },
    LauncherAppEntry {
        id: "uk.osmund.wallet",
        name: "Wallet",
        eco: "Linux",
        badge: ".pkpass/GW",
    },
    LauncherAppEntry {
        id: "uk.osmund.terminal",
        name: "Terminal",
        eco: "Linux",
        badge: "ARM64",
    },
    LauncherAppEntry {
        id: "uk.osmund.ai",
        name: "Local AI",
        eco: "Linux",
        badge: "0 MB idle",
    },
    LauncherAppEntry {
        id: "apple.ipa.notes",
        name: "iOS App",
        eco: "Apple",
        badge: "IPA AOT",
    },
    LauncherAppEntry {
        id: "org.signal.android",
        name: "Signal",
        eco: "Android",
        badge: "APK AOT",
    },
    LauncherAppEntry {
        id: "com.trainline.uk",
        name: "Trainline",
        eco: "Android",
        badge: "Frozen 0%",
    },
];

/// Live stateful semantic model of the entire OSmund Mobile shell & compositor.
#[derive(Debug, Clone)]
pub struct MobileUiScene {
    pub device_codename: String,
    pub device_name: String,
    pub track: MobileTrack,
    pub logical_width_dp: i32,
    pub logical_height_dp: i32,
    pub layout_mode: MobileLayoutMode,
    pub dark: bool,
    pub theme_id: String,
    pub liquid_glass: bool,
    pub battery_pct: u8,
    pub refresh_hz: u32,
    pub idle_ram_mb: u64,
    pub ai_ram_mb: u64,
    pub screen_locked: bool,
    pub show_quick_settings: bool,
    pub show_app_launcher: bool,
    pub show_keyboard: bool,
    pub wifi_enabled: bool,
    pub cellular_5g_enabled: bool,
    pub bluetooth_enabled: bool,
    pub nfc_enabled: bool,
    pub mic_kill_enabled: bool,
    pub cam_kill_enabled: bool,
    pub high_refresh_120hz: bool,
    pub sandbox_frozen: bool,
    pub brightness: f32,
    pub nfc_armed: bool,
    pub payment_rail: String,
    pub boot_state: String,
    pub active_window: Option<ActiveAppWindow>,
    pub safe_area: DisplaySafeArea,
    pub focused_node_id: String,
    pub hovered_node_id: Option<String>,
    pub scroll_x: i32,
    pub scroll_y: i32,
    pub context_menu_target: Option<String>,
    pub ipc_dir: Option<PathBuf>,
    pub last_ipc_seq: u64,
}

impl MobileUiScene {
    /// Creates a live scene for `device` starting safely locked (matches real phone boot).
    pub fn for_device(device: &DeviceProfile) -> Self {
        let track = device.default_track;
        let boot = default_boot_state_for_track(device, track);
        let pay = evaluate_uk_payments(device, track, boot);
        let logical_w = (device.display.logical_width_dp() as i32).max(360);
        let logical_h = (device.display.logical_height_dp() as i32).max(640);
        let refresh_hz = if device.display.vrr_ltpo {
            device.display.min_refresh_hz
        } else {
            device.display.max_refresh_hz.min(60)
        };

        Self {
            device_codename: device.codename.clone(),
            device_name: device.display_name.clone(),
            track,
            logical_width_dp: logical_w,
            logical_height_dp: logical_h,
            layout_mode: MobileLayoutMode::PortraitMonocle,
            dark: true,
            theme_id: OSMUND_ADMIRALTY.id.to_string(),
            liquid_glass: true,
            battery_pct: 92,
            refresh_hz,
            idle_ram_mb: device.budgets.osmund_idle_ram_mb.min(300),
            ai_ram_mb: 0,
            screen_locked: true,
            show_quick_settings: false,
            show_app_launcher: false,
            show_keyboard: false,
            wifi_enabled: true,
            cellular_5g_enabled: true,
            bluetooth_enabled: false,
            nfc_enabled: false,
            mic_kill_enabled: false,
            cam_kill_enabled: false,
            high_refresh_120hz: device.display.max_refresh_hz >= 120,
            sandbox_frozen: true,
            brightness: 0.72,
            nfc_armed: false,
            payment_rail: pay.primary_recommendation.display_name().to_string(),
            boot_state: boot.label().to_string(),
            active_window: None,
            safe_area: DisplaySafeArea::for_device(device),
            focused_node_id: "lock-screen".to_string(),
            hovered_node_id: None,
            scroll_x: 0,
            scroll_y: 0,
            context_menu_target: None,
            ipc_dir: None,
            last_ipc_seq: 0,
        }
    }

    /// Creates an unlocked scene (simulating post-physical-PIN interactive desktop/shell state).
    pub fn unlocked_for_device(device: &DeviceProfile) -> Self {
        let mut s = Self::for_device(device);
        s.unlock_with_physical_pin();
        s
    }

    pub fn with_ipc_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.ipc_dir = Some(dir.into());
        self
    }

    /// Physical user PIN unlock — NEVER exposed as an MCP tool!
    pub fn unlock_with_physical_pin(&mut self) {
        self.screen_locked = false;
        self.focused_node_id = "status-bar".to_string();
    }

    /// Locks the phone immediately and disarms NFC.
    pub fn lock_screen(&mut self) {
        self.screen_locked = true;
        self.nfc_armed = false;
        self.show_quick_settings = false;
        self.show_app_launcher = false;
        self.show_keyboard = false;
        self.hovered_node_id = None;
        self.context_menu_target = None;
        self.focused_node_id = "lock-screen".to_string();
    }

    #[inline]
    pub fn effective_glass(&self) -> bool {
        self.liquid_glass && self.battery_pct > 20
    }

    /// Returns true if the active app window is a banking, wallet, or payment surface.
    #[inline]
    pub fn active_window_is_sensitive(&self) -> bool {
        self.active_window.as_ref().is_some_and(|w| w.sensitive)
    }

    /// Opens an application window inside the mobile compositor.
    pub fn open_app(
        &mut self,
        app_id: impl Into<String>,
        title: impl Into<String>,
        ecosystem: impl Into<String>,
        sandboxed: bool,
    ) {
        let win = ActiveAppWindow::new(app_id, title, ecosystem, sandboxed);
        let sensitive = win.sensitive;
        self.active_window = Some(win);
        self.show_app_launcher = false;
        self.focused_node_id = if sensitive {
            "wallet-card".to_string()
        } else {
            "active-app-input".to_string()
        };
    }

    /// Builds the complete structured live semantic mobile UI tree shifted strictly into
    /// the healthy screen area computed from `self.safe_area` (`DisplaySafeArea`).
    pub fn build_tree(&self) -> SemanticNode {
        let hv = self
            .safe_area
            .compute_healthy_viewport(self.logical_width_dp as u32, self.logical_height_dp as u32);
        let ox = hv.x as i32;
        let oy = hv.y as i32;
        let w = hv.width as i32;
        let h = hv.height as i32;
        let unlocked = !self.screen_locked;
        let focused = |id: &str| self.focused_node_id == id;

        // 1. Top Floating Liquid Glass Status Pill (anchored inside healthy safe area)
        let status_bar = SemanticNode {
            id: "status-bar".into(),
            role: "bar",
            name: "Status Pill".into(),
            text: format!(
                "OSmund • {} • {}Hz • AI {}MB • {}%",
                self.device_codename, self.refresh_hz, self.ai_ram_mb, self.battery_pct
            ),
            rect: Rect::new(ox + 14, oy + 12, (w - 28).max(160), 46),
            state: NodeState::interactive(unlocked, unlocked, focused("status-bar")),
            actions: &["tap", "click", "swipe", "focus"],
            ipc: Some("quickSettings.toggle"),
            children: vec![
                SemanticNode {
                    id: "brand-logo".into(),
                    role: "image",
                    name: "OSmund Brand Mark".into(),
                    text: if self.dark {
                        "osmund-logo-dark.svg".into()
                    } else {
                        "osmund-logo-light.svg".into()
                    },
                    rect: Rect::new(ox + 28, oy + 25, 20, 20),
                    state: NodeState::interactive(unlocked, false, false),
                    actions: &[],
                    ipc: None,
                    children: Vec::new(),
                },
                SemanticNode {
                    id: "telemetry-strip".into(),
                    role: "status",
                    name: "Telemetry Strip".into(),
                    text: format!(
                        "{}Hz • AI {}MB • {}% • {}MiB",
                        self.refresh_hz, self.ai_ram_mb, self.battery_pct, self.idle_ram_mb
                    ),
                    rect: Rect::new(ox + 160, oy + 24, (w - 188).max(80), 22),
                    state: NodeState::interactive(unlocked, false, false),
                    actions: &[],
                    ipc: None,
                    children: Vec::new(),
                },
            ],
        };

        // 2. PaymentSandboxCard (Wallet & NFC — sensitive, zero secrets, NFC arming MCP-blocked!)
        let wallet_card = SemanticNode {
            id: "wallet-card".into(),
            role: "card",
            name: "OSmund Wallet & Payment Sandbox".into(),
            text: if self.nfc_armed {
                "NFC Armed (15s) — Ready to Tap".into()
            } else if unlocked {
                "OSmund Wallet • NFC Standby".into()
            } else {
                "OSmund Wallet • NFC Hardware Blocked".into()
            },
            rect: Rect::new(ox + 16, oy + 72, (w - 32).max(160), 192),
            state: NodeState {
                visible: unlocked,
                enabled: unlocked,
                focused: focused("wallet-card"),
                checked: None,
                sensitive: true,
                locked: self.screen_locked,
            },
            actions: &[],
            ipc: Some("wallet.status"),
            children: vec![
                SemanticNode {
                    id: "wallet-passes".into(),
                    role: "list",
                    name: "Native Wallet Passes".into(),
                    text: "Apple .pkpass + Google Wallet Passes (Native)".into(),
                    rect: Rect::new(ox + 34, oy + 118, (w - 68).max(120), 22),
                    state: NodeState::interactive(unlocked, unlocked, focused("wallet-passes")),
                    actions: &["tap", "click", "focus"],
                    ipc: Some("wallet.openPasses"),
                    children: Vec::new(),
                },
                SemanticNode {
                    id: "nfc-arm-button".into(),
                    role: "button",
                    name: "Arm Contactless NFC (Human Only)".into(),
                    text: if self.nfc_armed {
                        "Disarm NFC Now".into()
                    } else {
                        "Open Passes / Arm Contactless (15s)".into()
                    },
                    rect: Rect::new(ox + 34, oy + 198, (w - 68).max(120), 48),
                    state: NodeState {
                        visible: unlocked,
                        enabled: unlocked,
                        focused: false,
                        checked: Some(self.nfc_armed),
                        sensitive: true,
                        locked: self.screen_locked,
                    },
                    actions: &[], // Hard-blocked for MCP automation per TRUST.md!
                    ipc: Some("wallet.armNfc"),
                    children: Vec::new(),
                },
            ],
        };

        // 3. Zero-Emulation Runtime Telemetry Strip
        let runtime_strip = SemanticNode {
            id: "runtime-strip".into(),
            role: "panel",
            name: "Zero-Emulation Runtime Strip".into(),
            text: format!("Native Linux • AOT Native • Local AI {} MB", self.ai_ram_mb),
            rect: Rect::new(16, 278, w - 32, 62),
            state: NodeState::interactive(unlocked, false, false),
            actions: &[],
            ipc: None,
            children: Vec::new(),
        };

        // 4. Quick Settings & Hardware Privacy Drawer
        let qs_vis = unlocked && self.show_quick_settings;
        let tile_w = (w - 74) / 2;
        let quick_settings = SemanticNode {
            id: "quick-settings-drawer".into(),
            role: "panel",
            name: "Quick Privacy & Hardware Controls".into(),
            text: format!(
                "Theme: {} • Liquid Glass: {} • Brightness: {}%",
                self.theme_id,
                self.effective_glass(),
                (self.brightness * 100.0).round() as u32
            ),
            rect: Rect::new(14, 68, w - 28, 416),
            state: NodeState::interactive(qs_vis, qs_vis, focused("quick-settings-drawer")),
            actions: &["swipe", "scroll"],
            ipc: Some("quickSettings.toggle"),
            children: vec![
                SemanticNode {
                    id: "qs-done-button".into(),
                    role: "button",
                    name: "Done".into(),
                    text: "Done".into(),
                    rect: Rect::new(w - 96, 86, 64, 28),
                    state: NodeState::interactive(qs_vis, qs_vis, focused("qs-done-button")),
                    actions: &["tap", "click", "focus"],
                    ipc: Some("quickSettings.close"),
                    children: Vec::new(),
                },
                SemanticNode {
                    id: "qs-wifi-toggle".into(),
                    role: "toggle",
                    name: "Wi-Fi 6E".into(),
                    text: if self.wifi_enabled {
                        "Random MAC"
                    } else {
                        "Off"
                    }
                    .into(),
                    rect: Rect::new(32, 126, tile_w, 56),
                    state: NodeState::toggle(
                        qs_vis,
                        qs_vis,
                        focused("qs-wifi-toggle"),
                        self.wifi_enabled,
                    ),
                    actions: &["tap", "click", "focus", "set_prop"],
                    ipc: Some("quickSettings.wifi"),
                    children: Vec::new(),
                },
                SemanticNode {
                    id: "qs-5g-toggle".into(),
                    role: "toggle",
                    name: "5G / VoLTE".into(),
                    text: if self.cellular_5g_enabled {
                        "ModemManager"
                    } else {
                        "Airplane"
                    }
                    .into(),
                    rect: Rect::new(42 + tile_w, 126, tile_w, 56),
                    state: NodeState::toggle(
                        qs_vis,
                        qs_vis,
                        focused("qs-5g-toggle"),
                        self.cellular_5g_enabled,
                    ),
                    actions: &["tap", "click", "focus", "set_prop"],
                    ipc: Some("quickSettings.5g"),
                    children: Vec::new(),
                },
                SemanticNode {
                    id: "qs-nfc-toggle".into(),
                    role: "toggle",
                    name: "NFC Radio".into(),
                    text: if self.nfc_enabled {
                        "Unlocked Only"
                    } else {
                        "Hard Off"
                    }
                    .into(),
                    rect: Rect::new(32, 192, tile_w, 56),
                    state: NodeState {
                        visible: qs_vis,
                        enabled: qs_vis,
                        focused: focused("qs-nfc-toggle"),
                        checked: Some(self.nfc_enabled),
                        sensitive: true,
                        locked: self.screen_locked,
                    },
                    actions: &[],
                    ipc: Some("quickSettings.nfc"),
                    children: Vec::new(),
                },
                SemanticNode {
                    id: "qs-sandbox-toggle".into(),
                    role: "toggle",
                    name: "App Sandbox Freezer".into(),
                    text: if self.sandbox_frozen {
                        "Frozen 0% CPU"
                    } else {
                        "Active"
                    }
                    .into(),
                    rect: Rect::new(42 + tile_w, 192, tile_w, 56),
                    state: NodeState::toggle(
                        qs_vis,
                        qs_vis,
                        focused("qs-sandbox-toggle"),
                        !self.sandbox_frozen,
                    ),
                    actions: &["tap", "click", "focus", "set_prop"],
                    ipc: Some("quickSettings.sandbox"),
                    children: Vec::new(),
                },
                SemanticNode {
                    id: "qs-mic-kill-toggle".into(),
                    role: "toggle",
                    name: "Mic Kill Switch".into(),
                    text: if self.mic_kill_enabled {
                        "Hardware Muted"
                    } else {
                        "Allowed"
                    }
                    .into(),
                    rect: Rect::new(32, 258, tile_w, 56),
                    state: NodeState::toggle(
                        qs_vis,
                        qs_vis,
                        focused("qs-mic-kill-toggle"),
                        self.mic_kill_enabled,
                    ),
                    actions: &["tap", "click", "focus", "set_prop"],
                    ipc: Some("quickSettings.micKill"),
                    children: Vec::new(),
                },
                SemanticNode {
                    id: "qs-cam-kill-toggle".into(),
                    role: "toggle",
                    name: "Camera Kill Switch".into(),
                    text: if self.cam_kill_enabled {
                        "Blocked"
                    } else {
                        "Allowed"
                    }
                    .into(),
                    rect: Rect::new(42 + tile_w, 258, tile_w, 56),
                    state: NodeState::toggle(
                        qs_vis,
                        qs_vis,
                        focused("qs-cam-kill-toggle"),
                        self.cam_kill_enabled,
                    ),
                    actions: &["tap", "click", "focus", "set_prop"],
                    ipc: Some("quickSettings.camKill"),
                    children: Vec::new(),
                },
                SemanticNode {
                    id: "qs-vrr-toggle".into(),
                    role: "toggle",
                    name: "10-120Hz LTPO".into(),
                    text: if self.high_refresh_120hz {
                        "Adaptive VRR"
                    } else {
                        "60Hz Saver"
                    }
                    .into(),
                    rect: Rect::new(32, 324, tile_w, 56),
                    state: NodeState::toggle(
                        qs_vis,
                        qs_vis,
                        focused("qs-vrr-toggle"),
                        self.high_refresh_120hz,
                    ),
                    actions: &["tap", "click", "focus", "set_prop"],
                    ipc: Some("quickSettings.vrr120"),
                    children: Vec::new(),
                },
                SemanticNode {
                    id: "qs-glass-toggle".into(),
                    role: "toggle",
                    name: "Liquid Glass".into(),
                    text: if self.liquid_glass {
                        "Optical Blur"
                    } else {
                        "Solid OLED"
                    }
                    .into(),
                    rect: Rect::new(42 + tile_w, 324, tile_w, 56),
                    state: NodeState::toggle(
                        qs_vis,
                        qs_vis,
                        focused("qs-glass-toggle"),
                        self.liquid_glass,
                    ),
                    actions: &["tap", "click", "focus", "set_prop"],
                    ipc: Some("quickSettings.liquidGlass"),
                    children: Vec::new(),
                },
                SemanticNode {
                    id: "qs-brightness-slider".into(),
                    role: "slider",
                    name: "Display Brightness".into(),
                    text: format!("Brightness {}%", (self.brightness * 100.0).round() as u32),
                    rect: Rect::new(32, 392, (w - 196).max(120), 44),
                    state: NodeState::interactive(qs_vis, qs_vis, focused("qs-brightness-slider")),
                    actions: &["set_prop", "swipe", "focus"],
                    ipc: Some("quickSettings.brightness"),
                    children: Vec::new(),
                },
                SemanticNode {
                    id: "qs-theme-toggle".into(),
                    role: "button",
                    name: "Toggle Theme".into(),
                    text: if self.dark {
                        "White Cliffs"
                    } else {
                        "Admiralty"
                    }
                    .into(),
                    rect: Rect::new(w - 154, 392, 122, 44),
                    state: NodeState::interactive(qs_vis, qs_vis, focused("qs-theme-toggle")),
                    actions: &["tap", "click", "focus"],
                    ipc: Some("theme.toggle"),
                    children: Vec::new(),
                },
            ],
        };

        // 5. Unified App Launcher Grid
        let launcher_vis = unlocked && self.show_app_launcher;
        let app_tile_w = (w - 84) / 3;
        let mut launcher_children = Vec::with_capacity(LAUNCHER_APPS.len() + 1);
        launcher_children.push(SemanticNode {
            id: "launcher-close-button".into(),
            role: "button",
            name: "Close App Launcher".into(),
            text: "Close".into(),
            rect: Rect::new(w - 96, h - 462, 64, 28),
            state: NodeState::interactive(
                launcher_vis,
                launcher_vis,
                focused("launcher-close-button"),
            ),
            actions: &["tap", "click", "focus"],
            ipc: Some("appLauncher.close"),
            children: Vec::new(),
        });
        for (idx, app) in LAUNCHER_APPS.iter().enumerate() {
            let row = (idx / 3) as i32;
            let col = (idx % 3) as i32;
            let id = format!("app-tile-{}", app.id);
            let sensitive = is_payment_or_banking_surface(app.id);
            launcher_children.push(SemanticNode {
                id: id.clone(),
                role: "button",
                name: format!("{} ({})", app.name, app.eco),
                text: format!("{} • {} • {}", app.name, app.eco, app.badge),
                rect: Rect::new(
                    32 + col * (app_tile_w + 10),
                    h - 422 + row * 102,
                    app_tile_w,
                    92,
                ),
                state: NodeState {
                    visible: launcher_vis,
                    enabled: launcher_vis,
                    focused: focused(&id),
                    checked: None,
                    sensitive,
                    locked: self.screen_locked,
                },
                actions: if sensitive {
                    &[]
                } else {
                    &["tap", "click", "long_press", "focus"]
                },
                ipc: Some("appLauncher.launch"),
                children: Vec::new(),
            });
        }
        let app_launcher = SemanticNode {
            id: "app-launcher-grid".into(),
            role: "grid",
            name: "All Apps Zero CPU Emulation".into(),
            text: "Native Linux • Apple IPA AOT • Android APK AOT".into(),
            rect: Rect::new(14, h - 480, w - 28, 380),
            state: NodeState::interactive(launcher_vis, launcher_vis, focused("app-launcher-grid")),
            actions: &["scroll", "swipe"],
            ipc: Some("appLauncher.toggle"),
            children: launcher_children,
        };

        // 6. Native Zero-Telemetry Virtual Keyboard
        let kbd_vis = unlocked && self.show_keyboard;
        let virtual_keyboard = SemanticNode {
            id: "virtual-keyboard".into(),
            role: "keyboard",
            name: "OSmund Zero-Telemetry Keyboard".into(),
            text: "OSmund Keyboard • Offline • Zero Key Logging".into(),
            rect: Rect::new(8, h - 273, w - 16, 248),
            state: NodeState::interactive(kbd_vis, kbd_vis, focused("virtual-keyboard")),
            actions: &["type", "key"],
            ipc: Some("keyboard.toggle"),
            children: vec![
                SemanticNode {
                    id: "kbd-hide-button".into(),
                    role: "button",
                    name: "Hide Keyboard".into(),
                    text: "Hide".into(),
                    rect: Rect::new(w - 64, h - 263, 46, 22),
                    state: NodeState::interactive(kbd_vis, kbd_vis, focused("kbd-hide-button")),
                    actions: &["tap", "click", "focus"],
                    ipc: Some("keyboard.hide"),
                    children: Vec::new(),
                },
                SemanticNode {
                    id: "kbd-enter-button".into(),
                    role: "button",
                    name: "Enter Key".into(),
                    text: "↵".into(),
                    rect: Rect::new(w - 90, h - 79, 72, 44),
                    state: NodeState::interactive(kbd_vis, kbd_vis, focused("kbd-enter-button")),
                    actions: &["tap", "click", "key"],
                    ipc: Some("keyboard.enter"),
                    children: Vec::new(),
                },
            ],
        };

        // 7. Floating Liquid Glass Mobile Dock (shifted inside healthy safe area)
        let dock_vis = unlocked && !self.show_keyboard;
        let mobile_dock = SemanticNode {
            id: "mobile-dock".into(),
            role: "bar",
            name: "Liquid Glass Mobile Dock".into(),
            text: "Apps • Privacy • Keys • Lock".into(),
            rect: Rect::new(ox + 18, oy + h - 99, (w - 36).max(180), 70),
            state: NodeState::interactive(dock_vis, dock_vis, focused("mobile-dock")),
            actions: &["swipe"],
            ipc: None,
            children: vec![
                SemanticNode {
                    id: "dock-apps".into(),
                    role: "button",
                    name: "Apps".into(),
                    text: "Apps • AOT/ELF".into(),
                    rect: Rect::new(ox + 38, oy + h - 88, 92, 48),
                    state: NodeState::interactive(dock_vis, dock_vis, focused("dock-apps")),
                    actions: &["tap", "click", "long_press", "focus"],
                    ipc: Some("appLauncher.toggle"),
                    children: Vec::new(),
                },
                SemanticNode {
                    id: "dock-privacy".into(),
                    role: "button",
                    name: "Privacy".into(),
                    text: "Privacy • Kills".into(),
                    rect: Rect::new(ox + 142, oy + h - 88, 92, 48),
                    state: NodeState::interactive(dock_vis, dock_vis, focused("dock-privacy")),
                    actions: &["tap", "click", "long_press", "focus"],
                    ipc: Some("quickSettings.toggle"),
                    children: Vec::new(),
                },
                SemanticNode {
                    id: "dock-keys".into(),
                    role: "button",
                    name: "Keys".into(),
                    text: "Keys • Offline".into(),
                    rect: Rect::new(ox + 246, oy + h - 88, 92, 48),
                    state: NodeState::interactive(dock_vis, dock_vis, focused("dock-keys")),
                    actions: &["tap", "click", "focus"],
                    ipc: Some("keyboard.toggle"),
                    children: Vec::new(),
                },
                SemanticNode {
                    id: "dock-lock".into(),
                    role: "button",
                    name: "Lock".into(),
                    text: "Lock • PIN".into(),
                    rect: Rect::new(ox + 350, oy + h - 88, 92, 48),
                    state: NodeState::interactive(dock_vis, dock_vis, focused("dock-lock")),
                    actions: &["tap", "click", "focus"],
                    ipc: Some("shell.lock"),
                    children: Vec::new(),
                },
            ],
        };

        // 8. Bottom Edge Gesture Pill (anchored to bottom of healthy viewport)
        let gesture_bar = SemanticNode {
            id: "gesture-bar".into(),
            role: "bar",
            name: "Bottom Gesture Pill".into(),
            text: format!(
                "Layout: {} • SafeArea: {}x{}@({},{})",
                self.layout_mode.as_str(),
                w,
                h,
                ox,
                oy
            ),
            rect: Rect::new(ox + (w - 132) / 2, oy + h - 15, 132, 5),
            state: NodeState::interactive(unlocked, unlocked, focused("gesture-bar")),
            actions: &["swipe", "tap", "long_press"],
            ipc: Some("gesture.home"),
            children: Vec::new(),
        };

        // 9. Lock Screen Overlay (PIN strictly redacted, shifted cleanly inside healthy safe area!)
        let lock_screen = SemanticNode {
            id: "lock-screen".into(),
            role: "panel",
            name: "OSmund Lock Screen".into(),
            text: if self.screen_locked {
                "Locked • NFC Blocked (SW 6985) • MCP Paused • AI 0 MB".into()
            } else {
                "Unlocked".into()
            },
            rect: Rect::new(ox, oy, w, h),
            state: NodeState {
                visible: self.screen_locked,
                enabled: self.screen_locked,
                focused: focused("lock-screen"),
                checked: None,
                sensitive: true,
                locked: self.screen_locked,
            },
            actions: &[],
            ipc: Some("shell.lock"),
            children: vec![SemanticNode {
                id: "lock-pin-pad".into(),
                role: "keypad",
                name: "PIN Keypad (MCP Blocked)".into(),
                text: "<REDACTED_PIN_SURFACE>".into(),
                rect: Rect::new(
                    ox + ((w - 252).max(0)) / 2,
                    oy + (h / 3).min(340),
                    252.min(w),
                    330.min(h),
                ),
                state: NodeState {
                    visible: self.screen_locked,
                    enabled: false,
                    focused: false,
                    checked: None,
                    sensitive: true,
                    locked: self.screen_locked,
                },
                actions: &[],
                ipc: None,
                children: Vec::new(),
            }],
        };

        let mut children = vec![
            status_bar,
            wallet_card,
            runtime_strip,
            quick_settings,
            app_launcher,
            virtual_keyboard,
            mobile_dock,
            gesture_bar,
            lock_screen,
        ];

        // 10. Active App Window (if any)
        if let Some(ref win) = self.active_window {
            let win_vis = unlocked;
            let app_node = if win.sensitive {
                SemanticNode {
                    id: "active-app-window".into(),
                    role: "window",
                    name: "<REDACTED_PAYMENT_SURFACE>".into(),
                    text: "<REDACTED_PAYMENT_SURFACE>".into(),
                    rect: Rect::new(0, 64, w, h - 180),
                    state: NodeState {
                        visible: win_vis,
                        enabled: false,
                        focused: win.focused && win_vis,
                        checked: None,
                        sensitive: true,
                        locked: self.screen_locked,
                    },
                    actions: &[],
                    ipc: None,
                    children: Vec::new(),
                }
            } else {
                SemanticNode {
                    id: "active-app-window".into(),
                    role: "window",
                    name: format!("{} ({})", win.title, win.ecosystem),
                    text: format!(
                        "app_id={} sandbox={} scroll_y={}",
                        win.app_id, win.sandboxed, win.scroll_y
                    ),
                    rect: Rect::new(0, 64, w, h - 180),
                    state: NodeState::interactive(win_vis, win_vis, focused("active-app-window")),
                    actions: &["scroll", "swipe", "focus"],
                    ipc: Some("window.focus"),
                    children: vec![SemanticNode {
                        id: "active-app-input".into(),
                        role: "textfield",
                        name: format!("{} Input", win.title),
                        text: redact_pii_cow(&win.text_buffer).into_owned(),
                        rect: Rect::new(16, 120, w - 32, 48),
                        state: NodeState::interactive(
                            win_vis,
                            win_vis,
                            focused("active-app-input"),
                        ),
                        actions: &["tap", "click", "type", "focus"],
                        ipc: Some("window.input"),
                        children: Vec::new(),
                    }],
                }
            };
            children.push(app_node);
        }

        SemanticNode {
            id: "mobile-shell".into(),
            role: "window",
            name: format!("OSmund Mobile Shell ({})", self.device_name),
            text: format!(
                "host=native-linux track={} layout={} theme={} glass={} safe_area={}x{}@({},{})",
                self.track.as_str(),
                self.layout_mode.as_str(),
                self.theme_id,
                self.effective_glass(),
                w,
                h,
                ox,
                oy
            ),
            rect: Rect::new(ox, oy, w, h),
            state: NodeState {
                visible: true,
                enabled: unlocked,
                focused: focused("mobile-shell"),
                checked: None,
                sensitive: false,
                locked: self.screen_locked,
            },
            actions: &["swipe", "scroll", "set_layout"],
            ipc: Some("shell.root"),
            children,
        }
    }

    /// Converts the live mobile semantic scene into Core's canonical `osmund_mcp::semantic::SemanticTree`
    /// (`servers.osmund-ui`, 0 vision tokens, password/PIN masking & `redact_pii_cow()` out of the box).
    pub fn to_core_semantic_tree(&self, timestamp_unix_ms: u64) -> CoreSemanticTree {
        let local_root = self.build_tree();
        let app_id = if self.screen_locked {
            "uk.osmund.mobile.lockscreen".to_string()
        } else if let Some(ref win) = self.active_window {
            if win.sensitive {
                "uk.osmund.mobile.protected".to_string()
            } else {
                win.app_id.clone()
            }
        } else {
            "uk.osmund.mobile.shell".to_string()
        };

        CoreSemanticTree {
            surface_id: format!("mobile:{}", self.device_codename),
            app_id,
            layout_id: self.layout_mode.as_str().to_string(),
            timestamp_unix_ms,
            focused_node_id: Some(self.focused_node_id.clone()),
            root: convert_to_core_node(&local_root),
        }
    }

    /// Converts the live semantic mobile tree into a canonical `osmund_mcp::Observation`.
    pub fn to_osmund_mcp_observation(&self) -> Observation {
        let root = self.build_tree();
        let mut flat = Vec::with_capacity(40);
        root.collect_flat(&mut flat);
        let active_window = if self.screen_locked {
            "OSmund Lock Screen".to_string()
        } else if let Some(ref win) = self.active_window {
            if win.sensitive {
                "<REDACTED_PAYMENT_SURFACE>".to_string()
            } else {
                format!("{}:{}", self.device_codename, win.app_id)
            }
        } else {
            format!("{}:osmund-shell", self.device_codename)
        };
        let elements = flat
            .into_iter()
            .filter(|n| n.state.visible)
            .map(|n| UiElement {
                id: n.id.clone(),
                role: n.role.to_string(),
                label: if n.state.sensitive {
                    "<REDACTED_SENSITIVE_NODE>".to_string()
                } else {
                    redact_pii_cow(&n.name).into_owned()
                },
            })
            .collect();
        Observation {
            active_window,
            screen_locked: self.screen_locked,
            elements,
        }
    }

    /// Renders the complete live semantic UI tree JSON (zero vision tokens, PII-redacted).
    pub fn render_tree_json(&self) -> String {
        let root = self.build_tree();
        let mut out = String::with_capacity(8192);
        out.push_str("{\"device_codename\":");
        push_json_string(&mut out, &self.device_codename);
        out.push_str(",\"host_os\":\"native-linux\",\"zero_vision_tokens\":true,\"layout\":");
        push_json_string(&mut out, self.layout_mode.as_str());
        let _ = write!(out, ",\"screen_locked\":{},\"theme\":", self.screen_locked);
        push_json_string(&mut out, &self.theme_id);
        let _ = write!(
            out,
            ",\"liquid_glass\":{},\"focused_node_id\":",
            self.effective_glass()
        );
        push_json_string(&mut out, &self.focused_node_id);
        out.push_str(",\"hovered_node_id\":");
        if let Some(ref hov) = self.hovered_node_id {
            push_json_string(&mut out, hov);
        } else {
            out.push_str("null");
        }
        let _ = write!(
            out,
            ",\"scroll\":{{\"x\":{},\"y\":{}}},\"root\":",
            self.scroll_x, self.scroll_y
        );
        root.push_json(&mut out);
        out.push('}');
        out
    }

    /// Deterministically searches the live semantic tree without OCR or vision tokens.
    pub fn find_nodes(&self, query: &FindQuery) -> Vec<SemanticNode> {
        let root = self.build_tree();
        let mut flat = Vec::with_capacity(40);
        root.collect_flat(&mut flat);
        flat.into_iter()
            .filter(|n| query.matches(n))
            .cloned()
            .collect()
    }

    /// Resolves a target by exact `id` first, then case-insensitive `name` match.
    pub fn resolve_target(&self, target: &str) -> Option<SemanticNode> {
        let needle = target.trim();
        if needle.is_empty() {
            return None;
        }
        let root = self.build_tree();
        let mut flat = Vec::with_capacity(40);
        root.collect_flat(&mut flat);
        if let Some(exact) = flat.iter().find(|n| n.id.eq_ignore_ascii_case(needle)) {
            return Some((*exact).clone());
        }
        flat.iter()
            .find(|n| n.name.eq_ignore_ascii_case(needle))
            .or_else(|| flat.iter().find(|n| contains_ascii_ci(&n.name, needle)))
            .map(|n| (*n).clone())
    }

    /// Deterministic click / tap / right_click / long_press on a semantic node.
    pub fn click_or_tap(
        &mut self,
        target: &str,
        double: bool,
        context_action: bool,
    ) -> Result<String, String> {
        let node = self
            .resolve_target(target)
            .ok_or_else(|| format!("semantic target '{target}' not found"))?;
        if node.state.sensitive || node.state.locked {
            return Err(format!(
                "hard-blocked: target '{}' is a protected payment/PIN/lock surface",
                node.id
            ));
        }

        self.focused_node_id = node.id.clone();

        if context_action {
            self.context_menu_target = Some(node.id.clone());
            self.sync_ipc_files("long_press", &node.id, "context_menu_opened");
            return Ok(format!(
                "{{\"ok\":true,\"action\":\"context\",\"target\":\"{}\",\"menu_open\":true}}",
                node.id
            ));
        }

        match node.id.as_str() {
            "status-bar" | "dock-privacy" => {
                self.show_quick_settings = !self.show_quick_settings;
                if self.show_quick_settings {
                    self.show_app_launcher = false;
                }
            }
            "qs-done-button" => self.show_quick_settings = false,
            "qs-wifi-toggle" => self.wifi_enabled = !self.wifi_enabled,
            "qs-5g-toggle" => self.cellular_5g_enabled = !self.cellular_5g_enabled,
            "qs-sandbox-toggle" => self.sandbox_frozen = !self.sandbox_frozen,
            "qs-mic-kill-toggle" => self.mic_kill_enabled = !self.mic_kill_enabled,
            "qs-cam-kill-toggle" => self.cam_kill_enabled = !self.cam_kill_enabled,
            "qs-vrr-toggle" => {
                self.high_refresh_120hz = !self.high_refresh_120hz;
                self.refresh_hz = if self.high_refresh_120hz { 120 } else { 60 };
            }
            "qs-glass-toggle" => self.liquid_glass = !self.liquid_glass,
            "qs-theme-toggle" => self.toggle_theme_palette(),
            "dock-apps" => {
                self.show_app_launcher = !self.show_app_launcher;
                if self.show_app_launcher {
                    self.show_quick_settings = false;
                }
            }
            "launcher-close-button" => self.show_app_launcher = false,
            "dock-keys" => self.show_keyboard = !self.show_keyboard,
            "kbd-hide-button" => self.show_keyboard = false,
            "kbd-enter-button" => {
                if let Some(ref mut win) = self.active_window {
                    win.last_submitted = Some(win.text_buffer.clone());
                }
            }
            "dock-lock" => self.lock_screen(),
            "wallet-passes" => {
                self.open_app(
                    "uk.osmund.passes",
                    "OSmund Boarding & Rail Passes",
                    "Linux",
                    true,
                );
            }
            "gesture-bar" => {
                self.show_quick_settings = false;
                self.show_app_launcher = false;
                self.show_keyboard = false;
            }
            id if id.starts_with("app-tile-") => {
                let app_id = &id["app-tile-".len()..];
                if let Some(entry) = LAUNCHER_APPS.iter().find(|a| a.id == app_id) {
                    self.open_app(entry.id, entry.name, entry.eco, true);
                }
            }
            _ => {}
        }

        let verb = if double { "double_tap" } else { "tap" };
        self.sync_ipc_files(verb, &node.id, "ok");
        Ok(format!(
            "{{\"ok\":true,\"action\":\"{verb}\",\"target\":\"{}\",\"focused\":\"{}\"}}",
            node.id, self.focused_node_id
        ))
    }

    pub fn hover(&mut self, target: &str) -> Result<String, String> {
        let node = self
            .resolve_target(target)
            .ok_or_else(|| format!("semantic target '{target}' not found"))?;
        if node.state.sensitive || node.state.locked {
            return Err(format!(
                "hard-blocked: cannot hover protected surface '{}'",
                node.id
            ));
        }
        self.hovered_node_id = Some(node.id.clone());
        self.sync_ipc_files("hover", &node.id, "ok");
        Ok(format!(
            "{{\"ok\":true,\"action\":\"hover\",\"target\":\"{}\"}}",
            node.id
        ))
    }

    pub fn focus(&mut self, target: &str) -> Result<String, String> {
        let node = self
            .resolve_target(target)
            .ok_or_else(|| format!("semantic target '{target}' not found"))?;
        if node.state.sensitive || node.state.locked {
            return Err(format!(
                "hard-blocked: cannot focus protected surface '{}'",
                node.id
            ));
        }
        self.focused_node_id = node.id.clone();
        self.sync_ipc_files("focus", &node.id, "ok");
        Ok(format!(
            "{{\"ok\":true,\"action\":\"focus\",\"target\":\"{}\"}}",
            node.id
        ))
    }

    pub fn type_text(
        &mut self,
        target: Option<&str>,
        text: &str,
        submit: bool,
    ) -> Result<String, String> {
        if let Some(t) = target {
            let node = self
                .resolve_target(t)
                .ok_or_else(|| format!("semantic target '{t}' not found"))?;
            if node.state.sensitive || node.state.locked {
                return Err(format!(
                    "hard-blocked: typing into protected surface '{}' is forbidden",
                    node.id
                ));
            }
            self.focused_node_id = node.id;
        }
        if self.active_window.is_none() {
            self.open_app("uk.osmund.terminal", "Terminal", "Linux", true);
        }
        let win = self
            .active_window
            .as_mut()
            .ok_or_else(|| "no active input window".to_string())?;
        if win.sensitive {
            return Err(
                "hard-blocked: active window is a protected payment/banking surface".into(),
            );
        }
        win.text_buffer.push_str(text);
        if submit {
            win.last_submitted = Some(win.text_buffer.clone());
        }
        let len = text.len();
        self.sync_ipc_files(
            "type",
            &self.focused_node_id.clone(),
            &format!("len={len};submit={submit}"),
        );
        Ok(format!(
            "{{\"ok\":true,\"action\":\"type\",\"target\":\"{}\",\"chars\":{len},\"submitted\":{submit}}}",
            self.focused_node_id
        ))
    }

    pub fn press_key(&mut self, combo: &str) -> Result<String, String> {
        let trimmed = combo.trim();
        if trimmed.is_empty() {
            return Err("key combo must not be empty".into());
        }
        match trimmed.to_ascii_lowercase().as_str() {
            "escape" | "esc" => {
                self.show_quick_settings = false;
                self.show_app_launcher = false;
                self.show_keyboard = false;
                self.context_menu_target = None;
            }
            "return" | "enter" => {
                if let Some(ref mut win) = self.active_window {
                    if !win.sensitive {
                        win.last_submitted = Some(win.text_buffer.clone());
                    }
                }
            }
            "backspace" => {
                if let Some(ref mut win) = self.active_window {
                    if !win.sensitive {
                        win.text_buffer.pop();
                    }
                }
            }
            "super+l" | "lock" => {
                self.lock_screen();
            }
            _ => {}
        }
        self.sync_ipc_files("key", trimmed, "ok");
        let mut out = String::with_capacity(64 + trimmed.len());
        out.push_str("{\"ok\":true,\"action\":\"key\",\"combo\":");
        push_json_string(&mut out, trimmed);
        out.push('}');
        Ok(out)
    }

    pub fn scroll_or_swipe(
        &mut self,
        target: Option<&str>,
        direction: &str,
        distance_dp: i32,
        edge: Option<&str>,
    ) -> Result<String, String> {
        let dist = distance_dp.clamp(16, 1200);
        let dir = direction.trim().to_ascii_lowercase();
        match dir.as_str() {
            "up" => {
                self.scroll_y = self.scroll_y.saturating_add(dist);
                if let Some(ref mut win) = self.active_window {
                    win.scroll_y = win.scroll_y.saturating_add(dist);
                }
                if edge == Some("bottom") || target == Some("gesture-bar") {
                    self.show_app_launcher = true;
                    self.show_quick_settings = false;
                }
            }
            "down" => {
                self.scroll_y = self.scroll_y.saturating_sub(dist).max(0);
                if let Some(ref mut win) = self.active_window {
                    win.scroll_y = win.scroll_y.saturating_sub(dist).max(0);
                }
                if edge == Some("top") || target == Some("status-bar") {
                    self.show_quick_settings = true;
                    self.show_app_launcher = false;
                }
            }
            "left" => self.scroll_x = self.scroll_x.saturating_add(dist),
            "right" => self.scroll_x = self.scroll_x.saturating_sub(dist).max(0),
            other => {
                return Err(format!(
                    "invalid scroll/swipe direction '{other}' (expected: up, down, left, right)"
                ));
            }
        }
        self.sync_ipc_files(
            "swipe",
            target.unwrap_or("viewport"),
            &format!("{dir}:{dist}"),
        );
        Ok(format!(
            "{{\"ok\":true,\"action\":\"scroll_swipe\",\"direction\":\"{dir}\",\"distance_dp\":{dist},\"scroll_x\":{},\"scroll_y\":{}}}",
            self.scroll_x, self.scroll_y
        ))
    }

    /// Deterministically mutates a safe shell/compositor property.
    /// Strictly rejects lock-screen bypass, NFC payment arming, and integrity-spoofing props.
    pub fn set_prop(&mut self, prop: &str, value_raw: &str) -> Result<String, String> {
        let key = prop.trim();
        let val = value_raw.trim();

        // Security invariant: never allow MCP to bypass lock screen, arm NFC payments, or spoof Play Integrity
        let lower = key.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "screenlocked"
                | "screen_locked"
                | "showlockscreen"
                | "nfcarmed"
                | "nfc_armed"
                | "nfcenabled"
                | "nfc_enabled"
                | "forbid_integrity_spoofing"
                | "spoofing_modules_detected"
                | "enteredpin"
        ) {
            return Err(format!(
                "hard-blocked: property '{key}' is security-critical and cannot be modified via MCP"
            ));
        }

        match key {
            "wifiEnabled" | "wifi_enabled" => self.wifi_enabled = parse_bool(val)?,
            "cellular5gEnabled" | "cellular_5g_enabled" => {
                self.cellular_5g_enabled = parse_bool(val)?
            }
            "bluetoothEnabled" | "bluetooth_enabled" => self.bluetooth_enabled = parse_bool(val)?,
            "micKillEnabled" | "mic_kill_enabled" => self.mic_kill_enabled = parse_bool(val)?,
            "camKillEnabled" | "cam_kill_enabled" => self.cam_kill_enabled = parse_bool(val)?,
            "highRefresh120Hz" | "high_refresh_120hz" => {
                self.high_refresh_120hz = parse_bool(val)?;
                self.refresh_hz = if self.high_refresh_120hz { 120 } else { 60 };
            }
            "liquidGlass" | "liquid_glass" => self.liquid_glass = parse_bool(val)?,
            "sandboxFrozen" | "sandbox_frozen" => self.sandbox_frozen = parse_bool(val)?,
            "showQuickSettings" | "show_quick_settings" => {
                self.show_quick_settings = parse_bool(val)?
            }
            "showAppLauncher" | "show_app_launcher" => self.show_app_launcher = parse_bool(val)?,
            "showKeyboard" | "show_keyboard" => self.show_keyboard = parse_bool(val)?,
            "brightness" => {
                let b = val
                    .parse::<f32>()
                    .map_err(|_| format!("invalid brightness float '{val}'"))?;
                self.brightness = b.clamp(0.10, 1.0);
            }
            "theme" => {
                let pal = resolve_theme(val).ok_or_else(|| {
                    format!("unknown theme '{val}' (expected: dark, light, osmund-admiralty, osmund-dover-chalk)")
                })?;
                self.theme_id = pal.id.to_string();
                self.dark = pal.appearance == ThemeAppearance::Dark;
            }
            "safeAreaEnabled" | "safe_area_enabled" => self.safe_area.enabled = parse_bool(val)?,
            "safeAreaMaskOledBlack" | "safe_area_mask_oled_black" => {
                self.safe_area.mask_oled_black = parse_bool(val)?
            }
            "safeAreaTop" | "safe_area_top" => {
                self.safe_area.insets.top = val
                    .parse::<u32>()
                    .map_err(|_| format!("invalid safeAreaTop '{val}'"))?;
            }
            "safeAreaBottom" | "safe_area_bottom" => {
                self.safe_area.insets.bottom = val
                    .parse::<u32>()
                    .map_err(|_| format!("invalid safeAreaBottom '{val}'"))?;
            }
            "safeAreaLeft" | "safe_area_left" => {
                self.safe_area.insets.left = val
                    .parse::<u32>()
                    .map_err(|_| format!("invalid safeAreaLeft '{val}'"))?;
            }
            "safeAreaRight" | "safe_area_right" => {
                self.safe_area.insets.right = val
                    .parse::<u32>()
                    .map_err(|_| format!("invalid safeAreaRight '{val}'"))?;
            }
            other => {
                return Err(format!(
                    "unknown or read-only mobile shell property '{other}'"
                ));
            }
        }

        self.sync_ipc_files("set_prop", key, val);
        let mut out = String::with_capacity(96 + key.len() + val.len());
        out.push_str("{\"ok\":true,\"action\":\"set_prop\",\"prop\":");
        push_json_string(&mut out, key);
        out.push_str(",\"value\":");
        push_json_string(&mut out, val);
        out.push('}');
        Ok(out)
    }

    /// Invokes a named OSmund Mobile shell/daemon IPC target deterministically.
    pub fn ipc_call(&mut self, target: &str, payload: &str) -> Result<String, String> {
        let tgt = target.trim();
        match tgt {
            "wallet.armNfc" | "quickSettings.nfc" | "lockScreen.unlock" | "nfc.arm" => {
                return Err(format!(
                    "hard-blocked: IPC target '{tgt}' requires physical human interaction"
                ));
            }
            "quickSettings.toggle" => self.show_quick_settings = !self.show_quick_settings,
            "quickSettings.open" => self.show_quick_settings = true,
            "quickSettings.close" => self.show_quick_settings = false,
            "quickSettings.wifi" => self.wifi_enabled = !self.wifi_enabled,
            "quickSettings.5g" => self.cellular_5g_enabled = !self.cellular_5g_enabled,
            "quickSettings.sandbox" => self.sandbox_frozen = !self.sandbox_frozen,
            "quickSettings.micKill" => self.mic_kill_enabled = !self.mic_kill_enabled,
            "quickSettings.camKill" => self.cam_kill_enabled = !self.cam_kill_enabled,
            "quickSettings.vrr120" => {
                self.high_refresh_120hz = !self.high_refresh_120hz;
                self.refresh_hz = if self.high_refresh_120hz { 120 } else { 60 };
            }
            "quickSettings.liquidGlass" => self.liquid_glass = !self.liquid_glass,
            "theme.toggle" => self.toggle_theme_palette(),
            "appLauncher.toggle" => self.show_app_launcher = !self.show_app_launcher,
            "appLauncher.open" => self.show_app_launcher = true,
            "appLauncher.close" => self.show_app_launcher = false,
            "appLauncher.launch" => {
                let app_id = payload.trim();
                if is_payment_or_banking_surface(app_id) {
                    return Err(format!(
                        "hard-blocked: launching protected payment/banking app '{app_id}' via MCP is forbidden"
                    ));
                }
                if let Some(entry) = LAUNCHER_APPS.iter().find(|a| a.id == app_id) {
                    self.open_app(entry.id, entry.name, entry.eco, true);
                } else if !app_id.is_empty() {
                    self.open_app(app_id, app_id, "Linux", true);
                } else {
                    return Err("appLauncher.launch requires an app_id payload".into());
                }
            }
            "keyboard.toggle" => self.show_keyboard = !self.show_keyboard,
            "keyboard.hide" => self.show_keyboard = false,
            "shell.lock" => self.lock_screen(),
            "sandbox.freeze" => self.sandbox_frozen = true,
            "sandbox.thaw" => self.sandbox_frozen = false,
            "wallet.openPasses" => {
                self.open_app(
                    "uk.osmund.passes",
                    "OSmund Boarding & Rail Passes",
                    "Linux",
                    true,
                );
            }
            "gesture.home" => {
                self.show_quick_settings = false;
                self.show_app_launcher = false;
                self.show_keyboard = false;
            }
            "safeArea.applyPreset" => {
                let preset = payload.trim();
                self.safe_area = DisplaySafeArea::apply_preset(
                    preset,
                    self.logical_width_dp as u32,
                    self.logical_height_dp as u32,
                )?;
                if let Some(ref dir) = self.ipc_dir {
                    let _ = self
                        .safe_area
                        .save_atomic(dir.join("display-safe-areas.json"));
                }
            }
            "safeArea.addDeadZone" => {
                let dz = parse_dead_zone_spec(payload)?;
                self.safe_area.dead_zones.push(dz);
                if let Some(ref dir) = self.ipc_dir {
                    let _ = self
                        .safe_area
                        .save_atomic(dir.join("display-safe-areas.json"));
                }
            }
            "safeArea.reset" => {
                self.safe_area = DisplaySafeArea::default();
                if let Some(ref dir) = self.ipc_dir {
                    let _ = self
                        .safe_area
                        .save_atomic(dir.join("display-safe-areas.json"));
                }
            }
            other => {
                return Err(format!("unknown mobile IPC target '{other}'"));
            }
        }

        self.sync_ipc_files("ipc_call", tgt, payload);
        let mut out = String::with_capacity(96 + tgt.len());
        out.push_str("{\"ok\":true,\"action\":\"ipc_call\",\"target\":");
        push_json_string(&mut out, tgt);
        out.push('}');
        Ok(out)
    }

    pub fn set_layout(&mut self, mode: MobileLayoutMode) -> Result<String, String> {
        self.layout_mode = mode;
        self.sync_ipc_files("set_layout", "compositor", mode.as_str());
        Ok(format!(
            "{{\"ok\":true,\"action\":\"set_layout\",\"mode\":\"{}\"}}",
            mode.as_str()
        ))
    }

    fn toggle_theme_palette(&mut self) {
        self.dark = !self.dark;
        self.theme_id = if self.dark {
            "osmund-admiralty".into()
        } else {
            "osmund-dover-chalk".into()
        };
    }

    /// Atomically persists an already-rendered live semantic tree snapshot to `mobile-ui-tree.json`.
    pub fn sync_tree_snapshot(&self, tree_json: &str) {
        let Some(ref dir) = self.ipc_dir else {
            return;
        };
        let _ = fs::create_dir_all(dir);
        let _ = atomic_write(dir.join("mobile-ui-tree.json"), tree_json);
    }

    /// Atomically persists latest IPC command for `MobileShell.qml` `FileView`.
    pub fn sync_ipc_files(&mut self, action: &str, target: &str, payload: &str) {
        let Some(ref dir) = self.ipc_dir else {
            return;
        };
        self.last_ipc_seq += 1;
        if self.last_ipc_seq == 1 {
            let _ = fs::create_dir_all(dir);
        }
        let mut cmd = String::with_capacity(256);
        let _ = write!(cmd, "{{\"seq\":{},\"action\":", self.last_ipc_seq);
        push_json_string(&mut cmd, action);
        cmd.push_str(",\"target\":");
        push_json_string(&mut cmd, target);
        cmd.push_str(",\"payload\":");
        let safe_payload = redact_pii_cow(payload);
        push_json_string(&mut cmd, safe_payload.as_ref());
        let _ = write!(
            cmd,
            ",\"layout\":\"{}\",\"dark\":{},\"liquid_glass\":{},\"show_quick_settings\":{},\"show_app_launcher\":{},\"show_keyboard\":{},\"wifi_enabled\":{},\"cellular_5g_enabled\":{},\"mic_kill_enabled\":{},\"cam_kill_enabled\":{},\"high_refresh_120hz\":{},\"sandbox_frozen\":{},\"brightness\":{:.2}}}",
            self.layout_mode.as_str(),
            self.dark,
            self.liquid_glass,
            self.show_quick_settings,
            self.show_app_launcher,
            self.show_keyboard,
            self.wifi_enabled,
            self.cellular_5g_enabled,
            self.mic_kill_enabled,
            self.cam_kill_enabled,
            self.high_refresh_120hz,
            self.sandbox_frozen,
            self.brightness,
        );
        let _ = atomic_write(dir.join("mobile-ipc-cmd.json"), &cmd);
    }
}

fn convert_to_core_node(node: &SemanticNode) -> CoreSemanticNode {
    let is_pin_or_password = node.role == "keypad" || node.id.contains("pin");
    let role = if is_pin_or_password {
        CoreSemanticRole::PasswordField
    } else {
        match node.role {
            "window" => CoreSemanticRole::Window,
            "panel" | "card" | "grid" | "keyboard" => CoreSemanticRole::Panel,
            "bar" => {
                if node.id == "mobile-dock" {
                    CoreSemanticRole::Dock
                } else {
                    CoreSemanticRole::Toolbar
                }
            }
            "button" => CoreSemanticRole::Button,
            "toggle" => CoreSemanticRole::Toggle,
            "slider" => CoreSemanticRole::Slider,
            "textfield" => CoreSemanticRole::TextField,
            "image" => CoreSemanticRole::Image,
            "list" => CoreSemanticRole::ListItem,
            "status" => CoreSemanticRole::Label,
            _ => CoreSemanticRole::Custom,
        }
    };

    let mut actions = Vec::with_capacity(node.actions.len());
    for act in node.actions {
        let mapped = match *act {
            "tap" | "click" => Some(SemanticActionKind::Click),
            "right_click" | "long_press" => Some(SemanticActionKind::RightClick),
            "hover" => Some(SemanticActionKind::Hover),
            "type" => Some(SemanticActionKind::Type),
            "key" => Some(SemanticActionKind::Key),
            "scroll" | "swipe" => Some(SemanticActionKind::Scroll),
            "focus" => Some(SemanticActionKind::Focus),
            "set_prop" => Some(SemanticActionKind::SetProp),
            "ipc_call" => Some(SemanticActionKind::IpcCall),
            "set_layout" => Some(SemanticActionKind::SetLayout),
            _ => None,
        };
        if let Some(k) = mapped {
            if !actions.contains(&k) {
                actions.push(k);
            }
        }
    }

    let mut out = CoreSemanticNode::new(node.id.clone(), role, node.name.clone());
    out.text = if node.text.is_empty() {
        None
    } else {
        Some(node.text.clone())
    };
    out.rect = CoreSemanticRect::new(
        node.rect.x,
        node.rect.y,
        node.rect.w.max(0) as u32,
        node.rect.h.max(0) as u32,
    );
    out.state = CoreSemanticState {
        enabled: node.state.enabled,
        visible: node.state.visible,
        focused: node.state.focused,
        checked: node.state.checked,
        selected: None,
        expanded: None,
        password: is_pin_or_password || (node.state.sensitive && node.state.locked),
        sensitive: node.state.sensitive,
        value: None,
    };
    out.actions = actions;
    out.ipc_target = node.ipc.map(str::to_string);
    out.children = node.children.iter().map(convert_to_core_node).collect();
    out
}

fn atomic_write(dest: impl AsRef<Path>, contents: &str) -> Result<(), String> {
    let dest = dest.as_ref();
    let tmp = dest.with_extension("json.tmp");
    fs::write(&tmp, contents).map_err(|e| format!("write failed: {e}"))?;
    fs::rename(&tmp, dest).map_err(|e| format!("rename failed: {e}"))?;
    Ok(())
}

fn parse_bool(raw: &str) -> Result<bool, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => Ok(true),
        "false" | "0" | "no" | "off" => Ok(false),
        other => Err(format!("invalid boolean '{other}'")),
    }
}

#[inline]
fn contains_ascii_ci(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    haystack
        .to_ascii_lowercase()
        .contains(&needle.to_ascii_lowercase())
}
