#![forbid(unsafe_code)]
//! Cross-OS declarative shell & compositor layout system (`LayoutSpec` + zero-`dyn` `ShellLayoutAdapter`).
//!
//! Enables instant (`<50ms`), config-only, zero-bloat look-and-feel switching across Linux,
//! Windows, Bloodlang `osmund-shell`, `osmund-wm`, Quickshell, and Flea via
//! `~/.config/osmund/current/layout.json` (with `~/.config/obuntu/current/layout.json` compat mirror).

use crate::{is_safe_path_segment, push_json_string};
use std::fmt;
use std::str::FromStr;

pub const DEFAULT_LAYOUT_ID: &str = "osmund";
pub const BUILTIN_LAYOUT_IDS: [&str; 5] = ["osmund", "windows-11", "omarchy", "ubuntu", "macos"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BarPosition {
    Top,
    Bottom,
    Hidden,
}

impl BarPosition {
    #[inline(always)]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Top => "top",
            Self::Bottom => "bottom",
            Self::Hidden => "hidden",
        }
    }
}

impl FromStr for BarPosition {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "top" => Ok(Self::Top),
            "bottom" => Ok(Self::Bottom),
            "hidden" => Ok(Self::Hidden),
            other => Err(format!("invalid bar position: {other}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TaskbarMode {
    None,
    Centered,
    Left,
}

impl TaskbarMode {
    #[inline(always)]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Centered => "centered",
            Self::Left => "left",
        }
    }
}

impl FromStr for TaskbarMode {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "none" => Ok(Self::None),
            "centered" => Ok(Self::Centered),
            "left" => Ok(Self::Left),
            other => Err(format!("invalid taskbar mode: {other}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DockMode {
    BottomPill,
    LeftRail,
    Hidden,
}

impl DockMode {
    #[inline(always)]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::BottomPill => "bottom-pill",
            Self::LeftRail => "left-rail",
            Self::Hidden => "hidden",
        }
    }
}

impl FromStr for DockMode {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "bottom-pill" => Ok(Self::BottomPill),
            "left-rail" => Ok(Self::LeftRail),
            "hidden" => Ok(Self::Hidden),
            other => Err(format!("invalid dock mode: {other}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LauncherStyle {
    Spotlight,
    StartMenuCenter,
    StartMenuLeft,
}

impl LauncherStyle {
    #[inline(always)]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Spotlight => "spotlight",
            Self::StartMenuCenter => "start-menu-center",
            Self::StartMenuLeft => "start-menu-left",
        }
    }
}

impl FromStr for LauncherStyle {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "spotlight" => Ok(Self::Spotlight),
            "start-menu-center" => Ok(Self::StartMenuCenter),
            "start-menu-left" => Ok(Self::StartMenuLeft),
            other => Err(format!("invalid launcher style: {other}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WindowLayoutMode {
    Freedom,
    Tiling,
    Dwindle,
    Master,
}

impl WindowLayoutMode {
    #[inline(always)]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Freedom => "freedom",
            Self::Tiling => "tiling",
            Self::Dwindle => "dwindle",
            Self::Master => "master",
        }
    }
}

impl FromStr for WindowLayoutMode {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "freedom" => Ok(Self::Freedom),
            "tiling" => Ok(Self::Tiling),
            "dwindle" => Ok(Self::Dwindle),
            "master" => Ok(Self::Master),
            other => Err(format!("invalid window layout mode: {other}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TitlebarButtons {
    None,
    RightIcons,
    LeftDots,
}

impl TitlebarButtons {
    #[inline(always)]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::RightIcons => "right-icons",
            Self::LeftDots => "left-dots",
        }
    }
}

impl FromStr for TitlebarButtons {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "none" => Ok(Self::None),
            "right-icons" => Ok(Self::RightIcons),
            "left-dots" => Ok(Self::LeftDots),
            other => Err(format!("invalid titlebar buttons: {other}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FleaLayoutMode {
    Flea,
    Explorer,
    Commander,
}

impl FleaLayoutMode {
    #[inline(always)]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Flea => "flea",
            Self::Explorer => "explorer",
            Self::Commander => "commander",
        }
    }
}

impl FromStr for FleaLayoutMode {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "flea" => Ok(Self::Flea),
            "explorer" => Ok(Self::Explorer),
            "commander" => Ok(Self::Commander),
            other => Err(format!("invalid flea layout mode: {other}")),
        }
    }
}

impl fmt::Display for BarPosition {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Declarative, config-only layout specification written to `~/.config/osmund/current/layout.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayoutSpec {
    pub id: String,
    pub display_name: String,
    pub description: String,
    pub bar: BarPosition,
    pub bar_height_px: u16,
    pub taskbar: TaskbarMode,
    pub dock: DockMode,
    pub launcher: LauncherStyle,
    pub window_layout: WindowLayoutMode,
    pub titlebar_buttons: TitlebarButtons,
    pub gaps_in_px: u16,
    pub gaps_out_px: u16,
    pub border_px: u16,
    pub flea_layout: FleaLayoutMode,
    pub preferred_theme: Option<String>,
    pub addon_id: Option<String>,
}

impl LayoutSpec {
    /// Validates all IDs, path safety, and numeric geometry bounds.
    pub fn is_valid(&self) -> bool {
        let addon_ok = match &self.addon_id {
            Some(a) => is_safe_path_segment(a),
            None => true,
        };
        let theme_ok = match &self.preferred_theme {
            Some(t) => is_safe_path_segment(t),
            None => true,
        };
        is_safe_path_segment(&self.id)
            && !self.display_name.trim().is_empty()
            && self.bar_height_px <= 96
            && self.gaps_in_px <= 64
            && self.gaps_out_px <= 128
            && self.border_px <= 16
            && addon_ok
            && theme_ok
    }

    /// Serializes a deterministic canonical JSON document for `~/.config/osmund/current/layout.json`.
    pub fn to_layout_json(&self) -> String {
        let mut out = String::with_capacity(420);
        out.push_str("{\"id\":");
        push_json_string(&mut out, &self.id);
        out.push_str(",\"display_name\":");
        push_json_string(&mut out, &self.display_name);
        out.push_str(",\"description\":");
        push_json_string(&mut out, &self.description);
        out.push_str(",\"bar\":");
        push_json_string(&mut out, self.bar.as_str());
        out.push_str(&format!(",\"bar_height_px\":{}", self.bar_height_px));
        out.push_str(",\"taskbar\":");
        push_json_string(&mut out, self.taskbar.as_str());
        out.push_str(",\"dock\":");
        push_json_string(&mut out, self.dock.as_str());
        out.push_str(",\"launcher\":");
        push_json_string(&mut out, self.launcher.as_str());
        out.push_str(",\"window_layout\":");
        push_json_string(&mut out, self.window_layout.as_str());
        out.push_str(",\"titlebar_buttons\":");
        push_json_string(&mut out, self.titlebar_buttons.as_str());
        out.push_str(&format!(
            ",\"gaps_in_px\":{},\"gaps_out_px\":{},\"border_px\":{}",
            self.gaps_in_px, self.gaps_out_px, self.border_px
        ));
        out.push_str(",\"flea_layout\":");
        push_json_string(&mut out, self.flea_layout.as_str());
        if let Some(theme) = &self.preferred_theme {
            out.push_str(",\"preferred_theme\":");
            push_json_string(&mut out, theme);
        }
        if let Some(addon) = &self.addon_id {
            out.push_str(",\"addon_id\":");
            push_json_string(&mut out, addon);
        }
        out.push('}');
        out
    }

    /// Parses a flat declarative layout JSON manifest (used for `core/layouts/*.json` and user add-ons).
    pub fn from_layout_json(raw: &str) -> Result<Self, String> {
        let fields = parse_flat_json_object(raw)?;
        let req_str = |k: &str| -> Result<String, String> {
            match fields.iter().find(|(fk, _)| fk == k).map(|(_, v)| v) {
                Some(JsonVal::Str(s)) => Ok(s.clone()),
                _ => Err(format!("layout JSON missing required string field '{k}'")),
            }
        };
        let opt_str = |k: &str| -> Option<String> {
            match fields.iter().find(|(fk, _)| fk == k).map(|(_, v)| v) {
                Some(JsonVal::Str(s)) if !s.is_empty() => Some(s.clone()),
                _ => None,
            }
        };
        let req_u16 = |k: &str, default: u16| -> Result<u16, String> {
            match fields.iter().find(|(fk, _)| fk == k).map(|(_, v)| v) {
                Some(JsonVal::Num(n)) => u16::try_from(*n)
                    .map_err(|_| format!("layout field '{k}' out of u16 range: {n}")),
                None => Ok(default),
                _ => Err(format!("layout field '{k}' must be an integer")),
            }
        };

        let spec = Self {
            id: req_str("id")?,
            display_name: req_str("display_name")?,
            description: opt_str("description").unwrap_or_default(),
            bar: BarPosition::from_str(&req_str("bar")?)?,
            bar_height_px: req_u16("bar_height_px", 24)?,
            taskbar: TaskbarMode::from_str(&req_str("taskbar")?)?,
            dock: DockMode::from_str(&req_str("dock")?)?,
            launcher: LauncherStyle::from_str(&req_str("launcher")?)?,
            window_layout: WindowLayoutMode::from_str(&req_str("window_layout")?)?,
            titlebar_buttons: TitlebarButtons::from_str(&req_str("titlebar_buttons")?)?,
            gaps_in_px: req_u16("gaps_in_px", 6)?,
            gaps_out_px: req_u16("gaps_out_px", 10)?,
            border_px: req_u16("border_px", 1)?,
            flea_layout: FleaLayoutMode::from_str(&req_str("flea_layout")?)?,
            preferred_theme: opt_str("preferred_theme"),
            addon_id: opt_str("addon_id"),
        };
        if !spec.is_valid() {
            return Err(format!("layout '{}' failed validation", spec.id));
        }
        Ok(spec)
    }
}

/// Returns one of the 5 canonical OSmund / official add-on layout presets.
pub fn builtin_layout(id: &str) -> Option<LayoutSpec> {
    match id.trim().to_ascii_lowercase().as_str() {
        "osmund" | "default" => Some(LayoutSpec {
            id: "osmund".into(),
            display_name: "OSmund".into(),
            description: "Default OSmund look — thin top bar, bottom floating capsule dock, Spotlight launcher, and Liquid Glass.".into(),
            bar: BarPosition::Top,
            bar_height_px: 24,
            taskbar: TaskbarMode::None,
            dock: DockMode::BottomPill,
            launcher: LauncherStyle::Spotlight,
            window_layout: WindowLayoutMode::Freedom,
            titlebar_buttons: TitlebarButtons::RightIcons,
            gaps_in_px: 6,
            gaps_out_px: 10,
            border_px: 1,
            flea_layout: FleaLayoutMode::Flea,
            preferred_theme: Some("osmund-liquid-glass".into()),
            addon_id: None,
        }),
        "windows-11" | "win11" | "windows" => Some(LayoutSpec {
            id: "windows-11".into(),
            display_name: "Windows 11".into(),
            description: "1:1 Windows 11 look & feel — 48px centered bottom taskbar with Start menu, right tray/clock, floating/Snap windows, and Explorer Flea layout.".into(),
            bar: BarPosition::Bottom,
            bar_height_px: 48,
            taskbar: TaskbarMode::Centered,
            dock: DockMode::Hidden,
            launcher: LauncherStyle::StartMenuCenter,
            window_layout: WindowLayoutMode::Freedom,
            titlebar_buttons: TitlebarButtons::RightIcons,
            gaps_in_px: 0,
            gaps_out_px: 0,
            border_px: 1,
            flea_layout: FleaLayoutMode::Explorer,
            preferred_theme: None,
            addon_id: Some("osmund-layout-windows-11".into()),
        }),
        "omarchy" => Some(LayoutSpec {
            id: "omarchy".into(),
            display_name: "Omarchy".into(),
            description: "Keyboard-first tiling — flush top bar, zero dock, pure dwindle tiling, no titlebars, and Spotlight.".into(),
            bar: BarPosition::Top,
            bar_height_px: 24,
            taskbar: TaskbarMode::None,
            dock: DockMode::Hidden,
            launcher: LauncherStyle::Spotlight,
            window_layout: WindowLayoutMode::Dwindle,
            titlebar_buttons: TitlebarButtons::None,
            gaps_in_px: 4,
            gaps_out_px: 8,
            border_px: 2,
            flea_layout: FleaLayoutMode::Flea,
            preferred_theme: Some("osmund-admiralty".into()),
            addon_id: Some("osmund-layout-omarchy".into()),
        }),
        "ubuntu" => Some(LayoutSpec {
            id: "ubuntu".into(),
            display_name: "Ubuntu".into(),
            description: "Classic Ubuntu workstation — 28px top bar, full-height left vertical dock rail, stacked/floating windows, and right controls.".into(),
            bar: BarPosition::Top,
            bar_height_px: 28,
            taskbar: TaskbarMode::None,
            dock: DockMode::LeftRail,
            launcher: LauncherStyle::StartMenuLeft,
            window_layout: WindowLayoutMode::Freedom,
            titlebar_buttons: TitlebarButtons::RightIcons,
            gaps_in_px: 4,
            gaps_out_px: 6,
            border_px: 1,
            flea_layout: FleaLayoutMode::Flea,
            preferred_theme: None,
            addon_id: Some("osmund-layout-ubuntu".into()),
        }),
        "macos" | "mac" => Some(LayoutSpec {
            id: "macos".into(),
            display_name: "macOS".into(),
            description: "Apple-inspired layout — top menu bar, bottom floating Liquid Glass dock, left traffic-light titlebar dots, and Spotlight.".into(),
            bar: BarPosition::Top,
            bar_height_px: 26,
            taskbar: TaskbarMode::None,
            dock: DockMode::BottomPill,
            launcher: LauncherStyle::Spotlight,
            window_layout: WindowLayoutMode::Freedom,
            titlebar_buttons: TitlebarButtons::LeftDots,
            gaps_in_px: 8,
            gaps_out_px: 12,
            border_px: 1,
            flea_layout: FleaLayoutMode::Flea,
            preferred_theme: Some("osmund-liquid-glass".into()),
            addon_id: Some("osmund-layout-macos".into()),
        }),
        _ => None,
    }
}

/// Returns all 5 canonical built-in / official add-on layouts in display order.
pub fn builtin_layouts() -> Vec<LayoutSpec> {
    BUILTIN_LAYOUT_IDS
        .iter()
        .filter_map(|id| builtin_layout(id))
        .collect()
}

/// Zero-`dyn` cross-OS layout adapter implemented natively by Linux, Windows, `osmund-shell`,
/// `osmund-wm`, and Flea.
pub trait ShellLayoutAdapter {
    fn apply_layout(&self, spec: &LayoutSpec) -> Result<(), String>;
    fn current_layout_id(&self) -> Result<String, String>;
    fn list_layouts(&self) -> Result<Vec<LayoutSpec>, String>;
    fn install_addon_layout(&self, spec: &LayoutSpec) -> Result<(), String>;
    fn remove_addon_layout(&self, id: &str) -> Result<(), String>;
}

/// Zero-`dyn` helper that resolves a built-in layout (or alias like `"win11"` / `"mac"`)
/// and applies it directly via static monomorphisation.
#[inline]
pub fn apply_builtin_layout<A: ShellLayoutAdapter>(
    adapter: &A,
    id_or_alias: &str,
) -> Result<LayoutSpec, String> {
    let spec = builtin_layout(id_or_alias)
        .ok_or_else(|| format!("unknown OSmund layout: {}", id_or_alias.trim()))?;
    adapter.apply_layout(&spec)?;
    Ok(spec)
}

/// Zero-`dyn` helper that parses, validates, and installs an add-on layout JSON manifest
/// while preventing accidental overwrite of the core `"osmund"` default layout.
#[inline]
pub fn install_validated_addon_layout<A: ShellLayoutAdapter>(
    adapter: &A,
    raw_json: &str,
) -> Result<LayoutSpec, String> {
    let spec = LayoutSpec::from_layout_json(raw_json)?;
    if spec.id == DEFAULT_LAYOUT_ID {
        return Err("cannot overwrite built-in 'osmund' default layout via add-on install".into());
    }
    adapter.install_addon_layout(&spec)?;
    Ok(spec)
}

// ---- minimal zero-dependency flat JSON object parser (no serde / no unsafe) ----

#[derive(Debug)]
enum JsonVal {
    Str(String),
    Num(i64),
    Null,
}

fn parse_flat_json_object(raw: &str) -> Result<Vec<(String, JsonVal)>, String> {
    let bytes = raw.as_bytes();
    let mut i = 0usize;
    let skip_ws = |idx: &mut usize| {
        while *idx < bytes.len() && bytes[*idx].is_ascii_whitespace() {
            *idx += 1;
        }
    };
    let parse_str = |idx: &mut usize| -> Result<String, String> {
        if *idx >= bytes.len() || bytes[*idx] != b'"' {
            return Err("expected '\"' in layout JSON".into());
        }
        *idx += 1;
        let mut out = String::new();
        while *idx < bytes.len() {
            let b = bytes[*idx];
            *idx += 1;
            if b == b'"' {
                return Ok(out);
            }
            if b == b'\\' {
                if *idx >= bytes.len() {
                    return Err("unterminated escape in layout JSON".into());
                }
                let esc = bytes[*idx];
                *idx += 1;
                match esc {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    _ => return Err(format!("unsupported escape '\\{}' in layout JSON", esc as char)),
                }
            } else if b < 0x80 {
                out.push(b as char);
            } else {
                // Multi-byte UTF-8 slice
                let start = *idx - 1;
                while *idx < bytes.len() && (bytes[*idx] & 0b1100_0000) == 0b1000_0000 {
                    *idx += 1;
                }
                let ch = std::str::from_utf8(&bytes[start..*idx])
                    .map_err(|_| "invalid UTF-8 in layout JSON".to_string())?;
                out.push_str(ch);
            }
        }
        Err("unterminated string in layout JSON".into())
    };

    skip_ws(&mut i);
    if i >= bytes.len() || bytes[i] != b'{' {
        return Err("layout JSON must be an object".into());
    }
    i += 1;

    let mut pairs = Vec::new();
    loop {
        skip_ws(&mut i);
        if i < bytes.len() && bytes[i] == b'}' {
            i += 1;
            break;
        }
        let key = parse_str(&mut i)?;
        skip_ws(&mut i);
        if i >= bytes.len() || bytes[i] != b':' {
            return Err(format!("expected ':' after key '{key}'"));
        }
        i += 1;
        skip_ws(&mut i);
        if i >= bytes.len() {
            return Err("unexpected EOF in layout JSON".into());
        }
        let val = if bytes[i] == b'"' {
            JsonVal::Str(parse_str(&mut i)?)
        } else if bytes[i..].starts_with(b"null") {
            i += 4;
            JsonVal::Null
        } else {
            let start = i;
            if bytes[i] == b'-' {
                i += 1;
            }
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            let num_str = std::str::from_utf8(&bytes[start..i])
                .map_err(|_| "invalid number in layout JSON".to_string())?;
            let n = num_str
                .parse::<i64>()
                .map_err(|_| format!("invalid integer '{num_str}' for key '{key}'"))?;
            JsonVal::Num(n)
        };
        pairs.push((key, val));
        skip_ws(&mut i);
        if i < bytes.len() && bytes[i] == b',' {
            i += 1;
            continue;
        }
        if i < bytes.len() && bytes[i] == b'}' {
            i += 1;
            break;
        }
        return Err("expected ',' or '}' in layout JSON".into());
    }
    skip_ws(&mut i);
    if i != bytes.len() {
        return Err("trailing characters after layout JSON object".into());
    }
    Ok(pairs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    struct MockLayoutAdapter {
        current: RefCell<String>,
        installed: RefCell<Vec<LayoutSpec>>,
    }

    impl ShellLayoutAdapter for MockLayoutAdapter {
        fn apply_layout(&self, spec: &LayoutSpec) -> Result<(), String> {
            *self.current.borrow_mut() = spec.id.clone();
            Ok(())
        }
        fn current_layout_id(&self) -> Result<String, String> {
            Ok(self.current.borrow().clone())
        }
        fn list_layouts(&self) -> Result<Vec<LayoutSpec>, String> {
            let mut all = builtin_layouts();
            all.extend(self.installed.borrow().iter().cloned());
            Ok(all)
        }
        fn install_addon_layout(&self, spec: &LayoutSpec) -> Result<(), String> {
            self.installed.borrow_mut().push(spec.clone());
            Ok(())
        }
        fn remove_addon_layout(&self, id: &str) -> Result<(), String> {
            self.installed.borrow_mut().retain(|l| l.id != id);
            Ok(())
        }
    }

    #[test]
    fn all_five_builtin_layouts_round_trip_json_and_validate() {
        let all = builtin_layouts();
        assert_eq!(all.len(), 5);
        for spec in &all {
            assert!(spec.is_valid(), "layout {} must be valid", spec.id);
            let json = spec.to_layout_json();
            let parsed = LayoutSpec::from_layout_json(&json).expect("round-trip JSON");
            assert_eq!(&parsed, spec);
        }
        let win11 = builtin_layout("win11").unwrap();
        assert_eq!(win11.id, "windows-11");
        assert_eq!(win11.bar, BarPosition::Bottom);
        assert_eq!(win11.bar_height_px, 48);
        assert_eq!(win11.taskbar, TaskbarMode::Centered);
        assert_eq!(win11.flea_layout, FleaLayoutMode::Explorer);
    }

    #[test]
    fn zero_dyn_layout_adapter_applies_and_installs_addons_safely() {
        let adapter = MockLayoutAdapter {
            current: RefCell::new(DEFAULT_LAYOUT_ID.into()),
            installed: RefCell::new(Vec::new()),
        };
        let applied = apply_builtin_layout(&adapter, "macos").unwrap();
        assert_eq!(applied.titlebar_buttons, TitlebarButtons::LeftDots);
        assert_eq!(adapter.current_layout_id().unwrap(), "macos");

        // Reject overwriting default osmund layout
        let default_json = builtin_layout("osmund").unwrap().to_layout_json();
        assert!(install_validated_addon_layout(&adapter, &default_json).is_err());

        // Install a valid custom add-on layout
        let custom_json = r#"{"id":"kde-plasma","display_name":"Plasma Classic","description":"Bottom left-aligned panel","bar":"bottom","bar_height_px":44,"taskbar":"left","dock":"hidden","launcher":"start-menu-left","window_layout":"freedom","titlebar_buttons":"right-icons","gaps_in_px":4,"gaps_out_px":4,"border_px":1,"flea_layout":"commander","addon_id":"community-kde-plasma"}"#;
        let installed = install_validated_addon_layout(&adapter, custom_json).unwrap();
        assert_eq!(installed.id, "kde-plasma");
        assert_eq!(installed.flea_layout, FleaLayoutMode::Commander);
        assert_eq!(adapter.list_layouts().unwrap().len(), 6);
        adapter.remove_addon_layout("kde-plasma").unwrap();
        assert_eq!(adapter.list_layouts().unwrap().len(), 5);
    }
}
