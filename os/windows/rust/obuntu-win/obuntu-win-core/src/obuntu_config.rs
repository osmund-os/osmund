//! Canonical Obuntu Linux configuration paths & schemas (`~/.config/obuntu/`,
//! `~/.config/hypr/`, `~/.config/flea/`, `~/.config/quickshell/obuntu/plugins/`).
//!
//! Uses the exact same customization files and JSON/TOML/Hyprland formats on
//! Windows as Obuntu Linux so users can copy or edit `~/.config/obuntu/bar.json`,
//! `dock.json`, `dock-settings.json`, `appearance.json`, `current/shell.json`,
//! `~/.config/hypr/hyprland.conf`, `~/.config/hypr/user.conf`, and
//! `~/.config/flea/{colors,config,keys}.toml` identically on both OSes.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Resolves the user's home directory across Windows (`USERPROFILE`) and Unix (`HOME`).
pub fn user_home_dir() -> PathBuf {
    if let Ok(up) = std::env::var("USERPROFILE") {
        if !up.trim().is_empty() {
            return PathBuf::from(up);
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        if !home.trim().is_empty() {
            return PathBuf::from(home);
        }
    }
    PathBuf::from(".")
}

/// Canonical XDG-style `~/.config` root (`%USERPROFILE%\.config` on Windows,
/// `$XDG_CONFIG_HOME` or `$HOME/.config` on Linux).
pub fn xdg_config_root() -> PathBuf {
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        if !xdg.trim().is_empty() {
            return PathBuf::from(xdg);
        }
    }
    user_home_dir().join(".config")
}

/// Canonical `~/.config/osmund`
pub fn osmund_config_dir() -> PathBuf {
    xdg_config_root().join("osmund")
}

/// Canonical `~/.config/osmund/current`
pub fn osmund_current_dir() -> PathBuf {
    osmund_config_dir().join("current")
}

/// Legacy compat `~/.config/obuntu`
pub fn obuntu_config_dir() -> PathBuf {
    xdg_config_root().join("obuntu")
}

/// Legacy compat `~/.config/obuntu/current`
pub fn obuntu_current_dir() -> PathBuf {
    obuntu_config_dir().join("current")
}

/// `~/.config/hypr`
pub fn hypr_config_dir() -> PathBuf {
    xdg_config_root().join("hypr")
}

/// `~/.config/quickshell/obuntu/plugins`
pub fn quickshell_plugins_dir() -> PathBuf {
    xdg_config_root().join("quickshell").join("obuntu").join("plugins")
}

/// `~/.config/flea`
pub fn flea_config_dir() -> PathBuf {
    xdg_config_root().join("flea")
}

/// Exact schema of OSmund / Obuntu `~/.config/osmund/bar.json` (`TopBar.qml` & `win_shell.rs`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BarConfig {
    #[serde(default = "default_true")]
    pub visible: bool,
    #[serde(default)]
    pub autohide: bool,
    /// Show the active window layout indicator chip in the bar (`tiling`/`master`/`floating`).
    #[serde(default = "default_true")]
    pub show_layout: bool,
    /// Show desktop/workspace numbers (`1..5`) in the bar:
    /// `None` (`"auto"`) hides them in Windows 11 bottom-taskbar layout and shows them in top bars;
    /// `Some(true)` / `Some(false)` explicitly forces them on or off.
    #[serde(default)]
    pub show_workspaces: Option<bool>,
    /// `"24h"` or `"12h"`
    #[serde(default = "default_clock")]
    pub clock: String,
    #[serde(default)]
    pub seconds: bool,
    /// `"long"` (`ddd dd MMM`), `"short"` (`ddd d`), or `"off"`
    #[serde(default = "default_date")]
    pub date: String,
    #[serde(default = "default_true")]
    pub battery_pct: bool,
    #[serde(default)]
    pub world_tz: String,
    #[serde(default)]
    pub world_label: String,
    #[serde(default = "default_true")]
    pub notifications: bool,
}

fn default_true() -> bool {
    true
}
fn default_clock() -> String {
    "24h".into()
}
fn default_date() -> String {
    "long".into()
}

impl Default for BarConfig {
    fn default() -> Self {
        Self {
            visible: true,
            autohide: false,
            show_layout: true,
            show_workspaces: None,
            clock: default_clock(),
            seconds: false,
            date: default_date(),
            battery_pct: true,
            world_tz: String::new(),
            world_label: String::new(),
            notifications: true,
        }
    }
}

impl BarConfig {
    /// Resolves whether workspace/desktop numbers should be rendered in the bar,
    /// matching Core's `TopBar.qml` / `BarPanel.qml` (`auto` = hidden on bottom taskbars).
    pub fn effective_show_workspaces(&self, is_bottom_taskbar: bool) -> bool {
        self.show_workspaces.unwrap_or(!is_bottom_taskbar)
    }

    pub fn load_from(dir: &Path) -> Self {
        let path = dir.join("bar.json");
        if let Ok(raw) = std::fs::read_to_string(&path) {
            if let Ok(cfg) = serde_json::from_str::<Self>(&raw) {
                return cfg;
            }
        }
        Self::default()
    }

    pub fn load() -> Self {
        for dir in [
            osmund_config_dir(),
            obuntu_config_dir(),
            crate::theme::default_state_root(),
        ] {
            if dir.join("bar.json").is_file() {
                return Self::load_from(&dir);
            }
        }
        Self::default()
    }

    /// Saves `bar.json` atomically to `~/.config/osmund/bar.json`, `~/.config/obuntu/bar.json`,
    /// and the Windows state root so both QML and native shell hot-reload immediately.
    pub fn save_all(&self) -> Result<(), String> {
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        for dir in [
            osmund_config_dir(),
            obuntu_config_dir(),
            crate::theme::default_state_root(),
        ] {
            let _ = std::fs::create_dir_all(&dir);
            let target = dir.join("bar.json");
            let tmp = dir.join("bar.json.tmp");
            std::fs::write(&tmp, &json).map_err(|e| e.to_string())?;
            let _ = std::fs::rename(&tmp, &target).or_else(|_| std::fs::write(&target, &json));
        }
        Ok(())
    }
}

/// Canonical `~/.config/osmund/window-gestures.json` (1:1 with Linux `obuntu-window-gestures`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WindowGesturesConfig {
    #[serde(default = "default_true")]
    pub shake_minimize: bool,
    #[serde(default = "default_true")]
    pub edge_snap: bool,
}

impl Default for WindowGesturesConfig {
    fn default() -> Self {
        Self {
            shake_minimize: true,
            edge_snap: true,
        }
    }
}

impl WindowGesturesConfig {
    pub fn load_from(dir: &Path) -> Self {
        let path = dir.join("window-gestures.json");
        std::fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn load() -> Self {
        for dir in [
            osmund_config_dir(),
            obuntu_config_dir(),
            crate::theme::default_state_root(),
        ] {
            if dir.join("window-gestures.json").is_file() {
                return Self::load_from(&dir);
            }
        }
        Self::default()
    }

    pub fn save_all(&self) -> Result<(), String> {
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        for dir in [
            osmund_config_dir(),
            obuntu_config_dir(),
            crate::theme::default_state_root(),
        ] {
            let _ = std::fs::create_dir_all(&dir);
            let target = dir.join("window-gestures.json");
            let tmp = dir.join("window-gestures.json.tmp");
            std::fs::write(&tmp, &json).map_err(|e| e.to_string())?;
            let _ = std::fs::rename(&tmp, &target).or_else(|_| std::fs::write(&target, &json));
        }
        Ok(())
    }
}

/// Canonical `~/.config/osmund/titlebars.json` toggle state.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TitlebarUiConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_titlebar_buttons")]
    pub buttons: String,
}

fn default_titlebar_buttons() -> String {
    "right-icons".into()
}

impl Default for TitlebarUiConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            buttons: default_titlebar_buttons(),
        }
    }
}

impl TitlebarUiConfig {
    pub fn load_from(dir: &Path) -> Self {
        let path = dir.join("titlebars.json");
        std::fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn load() -> Self {
        for dir in [
            osmund_config_dir(),
            obuntu_config_dir(),
            crate::theme::default_state_root(),
        ] {
            if dir.join("titlebars.json").is_file() {
                return Self::load_from(&dir);
            }
        }
        Self::default()
    }

    pub fn save_all(&self) -> Result<(), String> {
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        for dir in [
            osmund_config_dir(),
            obuntu_config_dir(),
            crate::theme::default_state_root(),
        ] {
            let _ = std::fs::create_dir_all(&dir);
            let target = dir.join("titlebars.json");
            let tmp = dir.join("titlebars.json.tmp");
            std::fs::write(&tmp, &json).map_err(|e| e.to_string())?;
            let _ = std::fs::rename(&tmp, &target).or_else(|_| std::fs::write(&target, &json));
        }
        Ok(())
    }
}

/// Pure-Rust zero-allocation Aero Shake direction-reversal state machine.
/// Fires after `>= 3` rapid horizontal direction reversals (`>= 40 px` each within `800 ms`),
/// matching Linux `obuntu-window-gestures` 1:1.
#[derive(Debug, Clone, Default)]
pub struct AeroShakeDetector {
    drag_hwnd: u64,
    anchor_x: i32,
    last_dir: i8,
    reversal_times_ms: [u64; 8],
    reversal_len: usize,
    last_trigger_ms: u64,
    pub shaken_hwnd: Option<u64>,
    pub minimized_by_shake: Vec<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShakeAction {
    MinimizeOthers(Vec<u64>),
    RestoreMinimized(Vec<u64>),
    None,
}

impl AeroShakeDetector {
    pub const MIN_SWING_PX: i32 = 40;
    pub const WINDOW_MS: u64 = 800;
    pub const REQUIRED_REVERSALS: usize = 3;
    pub const COOLDOWN_MS: u64 = 650;

    pub fn begin_drag(&mut self, hwnd: u64, start_x: i32) {
        self.drag_hwnd = hwnd;
        self.anchor_x = start_x;
        self.last_dir = 0;
        self.reversal_len = 0;
    }

    pub fn end_drag(&mut self) {
        self.drag_hwnd = 0;
        self.last_dir = 0;
        self.reversal_len = 0;
    }

    pub fn on_move(&mut self, hwnd: u64, x: i32, now_ms: u64) -> bool {
        if hwnd == 0 || hwnd != self.drag_hwnd {
            return false;
        }
        if now_ms.saturating_sub(self.last_trigger_ms) < Self::COOLDOWN_MS {
            self.anchor_x = x;
            return false;
        }
        let dx = x - self.anchor_x;
        let cur_dir: i8 = if dx >= Self::MIN_SWING_PX {
            1
        } else if dx <= -Self::MIN_SWING_PX {
            -1
        } else {
            return false;
        };

        if self.last_dir == 0 {
            self.last_dir = cur_dir;
            self.anchor_x = x;
            return false;
        }
        if cur_dir == self.last_dir {
            self.anchor_x = x;
            return false;
        }

        self.last_dir = cur_dir;
        self.anchor_x = x;

        let cutoff = now_ms.saturating_sub(Self::WINDOW_MS);
        let mut kept = 0usize;
        for i in 0..self.reversal_len {
            let t = self.reversal_times_ms[i];
            if t >= cutoff {
                self.reversal_times_ms[kept] = t;
                kept += 1;
            }
        }
        if kept < self.reversal_times_ms.len() {
            self.reversal_times_ms[kept] = now_ms;
            kept += 1;
        } else {
            self.reversal_times_ms.rotate_left(1);
            self.reversal_times_ms[self.reversal_times_ms.len() - 1] = now_ms;
            kept = self.reversal_times_ms.len();
        }
        self.reversal_len = kept;

        if self.reversal_len >= Self::REQUIRED_REVERSALS {
            self.reversal_len = 0;
            self.last_trigger_ms = now_ms;
            return true;
        }
        false
    }

    pub fn toggle_shake(&mut self, target_hwnd: u64, other_visible_hwnds: &[u64]) -> ShakeAction {
        if self.shaken_hwnd == Some(target_hwnd) && !self.minimized_by_shake.is_empty() {
            let restore = std::mem::take(&mut self.minimized_by_shake);
            self.shaken_hwnd = None;
            return ShakeAction::RestoreMinimized(restore);
        }
        let others: Vec<u64> = other_visible_hwnds
            .iter()
            .copied()
            .filter(|&h| h != 0 && h != target_hwnd)
            .collect();
        if others.is_empty() {
            return ShakeAction::None;
        }
        self.shaken_hwnd = Some(target_hwnd);
        self.minimized_by_shake = others.clone();
        ShakeAction::MinimizeOthers(others)
    }
}

/// Exact schema of Obuntu Linux `~/.config/obuntu/dock-settings.json` (`Dock.qml`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DockSettings {
    /// `"small"` (36px) | `"medium"` (45px) | `"large"` (56px)
    #[serde(default = "default_dock_size")]
    pub size: String,
    /// `"off"` | `"on"` | `"smart"`
    #[serde(default = "default_dock_autohide")]
    pub autohide: String,
    /// `"on"` | `"off"`
    #[serde(default = "default_dock_previews")]
    pub previews: String,
    /// `"obuntu"` | `"spacedock"`
    #[serde(default = "default_dock_style")]
    pub style: String,
}

fn default_dock_size() -> String {
    "small".into()
}
fn default_dock_autohide() -> String {
    "off".into()
}
fn default_dock_previews() -> String {
    "on".into()
}
fn default_dock_style() -> String {
    "obuntu".into()
}

impl Default for DockSettings {
    fn default() -> Self {
        Self {
            size: default_dock_size(),
            autohide: default_dock_autohide(),
            previews: default_dock_previews(),
            style: default_dock_style(),
        }
    }
}

impl DockSettings {
    pub fn load_from(dir: &Path) -> Self {
        let path = dir.join("dock-settings.json");
        if let Ok(raw) = std::fs::read_to_string(&path) {
            if let Ok(cfg) = serde_json::from_str::<Self>(&raw) {
                return cfg;
            }
        }
        Self::default()
    }

    pub fn load() -> Self {
        for dir in [
            osmund_config_dir(),
            obuntu_config_dir(),
            crate::theme::default_state_root(),
        ] {
            if dir.join("dock-settings.json").is_file() {
                return Self::load_from(&dir);
            }
        }
        Self::default()
    }

    /// Exact scale factor `k` from `Dock.qml` (`small=1.0`, `medium=1.25`, `large=1.55`).
    pub fn scale_factor(&self) -> f32 {
        match self.size.trim().to_ascii_lowercase().as_str() {
            "large" => 1.55,
            "medium" => 1.25,
            _ => 1.0,
        }
    }

    pub fn pixel_height(&self) -> i32 {
        (36.0 * self.scale_factor()).ceil() as i32
    }

    pub fn is_hidden_by_file(dir: &Path) -> bool {
        std::fs::read_to_string(dir.join("dock-hidden"))
            .map(|s| s.trim() == "1")
            .unwrap_or(false)
    }

    pub fn is_hidden() -> bool {
        Self::is_hidden_by_file(&osmund_config_dir())
            || Self::is_hidden_by_file(&obuntu_config_dir())
            || Self::is_hidden_by_file(&crate::theme::default_state_root())
    }
}

/// Exact schema of Obuntu Linux `~/.config/obuntu/dock.json` (`Dock.qml`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DockPin {
    pub name: String,
    #[serde(default)]
    pub hint: String,
    #[serde(default)]
    pub glyph: String,
    #[serde(default)]
    pub cmd: String,
    #[serde(default, rename = "appIds", alias = "app_ids")]
    pub app_ids: Vec<String>,
}

/// Exact 6 canonical Obuntu Linux bottom dock pins from `Dock.qml`.
pub fn default_dock_pins() -> Vec<DockPin> {
    vec![
        DockPin {
            name: "Terminal".into(),
            hint: "Alt+Enter".into(),
            glyph: "terminal".into(),
            cmd: "obuntu-launch terminal".into(),
            app_ids: vec![
                "windowsterminal".into(),
                "wt".into(),
                "powershell".into(),
                "pwsh".into(),
                "com.mitchellh.ghostty".into(),
                "ghostty".into(),
                "noctty".into(),
                "ghostwin".into(),
                "foot".into(),
            ],
        },
        DockPin {
            name: "Browser".into(),
            hint: "Alt+Shift+W".into(),
            glyph: "browser".into(),
            cmd: "obuntu-launch browser".into(),
            app_ids: vec![
                "zen".into(),
                "brave".into(),
                "firefox".into(),
                "librewolf".into(),
                "vivaldi".into(),
                "chrome".into(),
                "chromium".into(),
            ],
        },
        DockPin {
            name: "Files".into(),
            hint: "Alt+E".into(),
            glyph: "files".into(),
            cmd: "obuntu-launch files".into(),
            app_ids: vec![
                "osmund-win-files".into(),
                "obuntu-win-files".into(),
                "flea".into(),
                "flea-gui".into(),
                "com.thisisgm.flea".into(),
            ],
        },
        DockPin {
            name: "Monitor".into(),
            hint: "Alt+Shift+P".into(),
            glyph: "monitor".into(),
            cmd: "obuntu-launch monitor".into(),
            app_ids: vec!["obuntu-perf".into(), "btop".into()],
        },
        DockPin {
            name: "AI".into(),
            hint: "Alt+Shift+A".into(),
            glyph: "ai".into(),
            cmd: "obuntu-ai panel".into(),
            app_ids: vec!["obuntu-ai".into(), "dev.obuntu.ai".into()],
        },
        DockPin {
            name: "Setup".into(),
            hint: "Alt+F1".into(),
            glyph: "settings".into(),
            cmd: "obuntu-menu setup".into(),
            app_ids: vec![],
        },
    ]
}

pub fn load_dock_pins() -> Vec<DockPin> {
    for dir in [obuntu_config_dir(), crate::theme::default_state_root()] {
        let p = dir.join("dock.json");
        if let Ok(raw) = std::fs::read_to_string(&p) {
            if let Ok(pins) = serde_json::from_str::<Vec<DockPin>>(&raw) {
                if !pins.is_empty() {
                    return pins;
                }
            }
        }
    }
    default_dock_pins()
}

pub fn save_dock_pins(pins: &[DockPin]) -> Result<PathBuf, String> {
    let dir = obuntu_config_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("mkdir {}: {e}", dir.display()))?;
    let path = dir.join("dock.json");
    let json = serde_json::to_string_pretty(pins).map_err(|e| format!("serialize dock.json: {e}"))?;
    std::fs::write(&path, json).map_err(|e| format!("write {}: {e}", path.display()))?;
    Ok(path)
}

/// Exact schema of Obuntu Linux `~/.config/obuntu/appearance.json` (`Theme.qml`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AppearanceConfig {
    #[serde(default = "default_ui_font")]
    pub ui_font: String,
    #[serde(default = "default_mono_font")]
    pub mono_font: String,
    #[serde(default)]
    pub reduce_motion: bool,
}

fn default_ui_font() -> String {
    "Inter".into()
}
fn default_mono_font() -> String {
    "JetBrains Mono".into()
}

impl Default for AppearanceConfig {
    fn default() -> Self {
        Self {
            ui_font: default_ui_font(),
            mono_font: default_mono_font(),
            reduce_motion: false,
        }
    }
}

impl AppearanceConfig {
    pub fn load() -> Self {
        for dir in [obuntu_config_dir(), crate::theme::default_state_root()] {
            let p = dir.join("appearance.json");
            if let Ok(raw) = std::fs::read_to_string(&p) {
                if let Ok(cfg) = serde_json::from_str::<Self>(&raw) {
                    return cfg;
                }
            }
        }
        Self::default()
    }
}

fn default_engine_blood() -> String {
    "blood".into()
}

fn default_engine_quickshell() -> String {
    "quickshell".into()
}

/// Selects the primary live desktop WM and Shell engine (`~/.config/osmund/engine.json`).
///
/// Defaults to Bloodlang WM (`wm: "blood"` -> `osmund-wm-win.exe`, fallback `osmund-win-wm.exe`)
/// and Qt6 Quickshell (`shell: "quickshell"` -> `quickshell.exe`, matching Linux PR #150 until
/// Bloodlang `osmund-shell.exe` renders native Win32 TopBar/Dock surfaces; opt-in via
/// `osmund engine set --shell blood`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DesktopEngineConfig {
    /// `"blood"` (default: `osmund-wm-win.exe` -> fallback `osmund-win-wm.exe`) or `"legacy"`.
    #[serde(default = "default_engine_blood")]
    pub wm: String,
    /// `"quickshell"` (default: `quickshell.exe` -> fallback `osmund-shell.exe`), `"blood"`, or `"gdi"`.
    #[serde(default = "default_engine_quickshell")]
    pub shell: String,
}

impl Default for DesktopEngineConfig {
    fn default() -> Self {
        Self {
            wm: default_engine_blood(),
            shell: default_engine_quickshell(),
        }
    }
}

impl DesktopEngineConfig {
    pub fn load_from(dir: &Path) -> Self {
        let p = dir.join("engine.json");
        std::fs::read_to_string(&p)
            .ok()
            .and_then(|raw| serde_json::from_str::<Self>(&raw).ok())
            .unwrap_or_default()
    }

    pub fn load() -> Self {
        for dir in [osmund_config_dir(), obuntu_config_dir(), crate::theme::default_state_root()] {
            let p = dir.join("engine.json");
            if p.is_file() {
                return Self::load_from(&dir);
            }
        }
        Self::default()
    }

    pub fn save_all(&self) -> Result<(), String> {
        let payload = serde_json::to_string_pretty(self)
            .map_err(|e| format!("serialize engine.json: {e}"))?;
        for dir in [osmund_config_dir(), obuntu_config_dir(), crate::theme::default_state_root()] {
            std::fs::create_dir_all(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
            std::fs::write(dir.join("engine.json"), &payload)
                .map_err(|e| format!("write engine.json: {e}"))?;
        }
        Ok(())
    }

    /// Ordered WM executable candidates to try in the live supervisor.
    pub fn wm_candidates(&self, bin_dir: &Path) -> Vec<PathBuf> {
        let blood = bin_dir.join("osmund-wm-win.exe");
        let legacy = bin_dir.join("osmund-win-wm.exe");
        let mut out = Vec::with_capacity(2);
        if self.wm.eq_ignore_ascii_case("legacy") || self.wm.eq_ignore_ascii_case("rust") {
            if legacy.is_file() {
                out.push(legacy);
            }
            if blood.is_file() {
                out.push(blood);
            }
        } else {
            if blood.is_file() {
                out.push(blood);
            }
            if legacy.is_file() {
                out.push(legacy);
            }
        }
        out
    }

    /// Ordered QML shell host executable candidates to try in the live supervisor.
    pub fn shell_candidates(&self, bin_dir: &Path) -> Vec<PathBuf> {
        if self.shell.eq_ignore_ascii_case("gdi") {
            return Vec::new();
        }
        let blood = bin_dir.join("osmund-shell.exe");
        let qs = bin_dir.join("quickshell.exe");
        let mut out = Vec::with_capacity(2);
        if self.shell.eq_ignore_ascii_case("quickshell") || self.shell.eq_ignore_ascii_case("qt") {
            if qs.is_file() {
                out.push(qs);
            }
            if blood.is_file() {
                out.push(blood);
            }
        } else {
            if blood.is_file() {
                out.push(blood);
            }
            if qs.is_file() {
                out.push(qs);
            }
        }
        out
    }
}

/// Deterministic supervisor crash-and-restart policy when Bloodlang `osmund-wm-win.exe` or
/// `osmund-shell.exe` exits unexpectedly (Issue #208 retirement gate).
///
/// After `max_crashes_in_window` crashes within `window_secs`, the supervisor advances to the
/// next fallback candidate (if any) and, once all OSmund candidates are exhausted, launches
/// `explorer.exe` so the user is never stranded without a desktop shell.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SupervisorCrashPolicy {
    pub max_crashes_in_window: usize,
    pub window_secs: u64,
    pub terminal_fallback: String,
}

impl Default for SupervisorCrashPolicy {
    fn default() -> Self {
        Self {
            max_crashes_in_window: 3,
            window_secs: 60,
            terminal_fallback: "explorer.exe".into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CrashDecision {
    RestartCurrent,
    PromoteNextCandidate(usize),
    FallbackToExplorer,
}

impl SupervisorCrashPolicy {
    /// Evaluates what the supervisor should do given the crash timestamps (in seconds) within
    /// the current sliding window, the active candidate index, and total candidate count.
    pub fn decide(
        &self,
        recent_crash_count: usize,
        current_idx: usize,
        total_candidates: usize,
    ) -> CrashDecision {
        if recent_crash_count < self.max_crashes_in_window {
            return CrashDecision::RestartCurrent;
        }
        if current_idx + 1 < total_candidates {
            CrashDecision::PromoteNextCandidate(current_idx + 1)
        } else {
            CrashDecision::FallbackToExplorer
        }
    }
}

/// Seeds starter Obuntu Linux config files under `~/.config/obuntu/` & `~/.config/hypr/`
/// if they don't already exist (never overwrites existing user customizations).
pub fn ensure_default_obuntu_configs() {
    let ob_dir = obuntu_config_dir();
    let _ = std::fs::create_dir_all(ob_dir.join("current"));
    let _ = std::fs::create_dir_all(quickshell_plugins_dir());
    let _ = std::fs::create_dir_all(flea_config_dir().join("plugins"));
    let _ = std::fs::create_dir_all(hypr_config_dir());

    let bar_path = ob_dir.join("bar.json");
    if !bar_path.exists() {
        if let Ok(j) = serde_json::to_string_pretty(&BarConfig::default()) {
            let _ = std::fs::write(bar_path, j);
        }
    }
    let dock_settings_path = ob_dir.join("dock-settings.json");
    if !dock_settings_path.exists() {
        if let Ok(j) = serde_json::to_string_pretty(&DockSettings::default()) {
            let _ = std::fs::write(dock_settings_path, j);
        }
    }
    let dock_path = ob_dir.join("dock.json");
    if !dock_path.exists() {
        if let Ok(j) = serde_json::to_string_pretty(&default_dock_pins()) {
            let _ = std::fs::write(dock_path, j);
        }
    }
    let appearance_path = ob_dir.join("appearance.json");
    if !appearance_path.exists() {
        if let Ok(j) = serde_json::to_string_pretty(&AppearanceConfig::default()) {
            let _ = std::fs::write(appearance_path, j);
        }
    }
}
