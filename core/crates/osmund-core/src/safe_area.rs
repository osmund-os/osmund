#![forbid(unsafe_code)]
//! Cross-OS Display Safe Area & broken-screen dead-zone insets (`~/.config/osmund/display-safe-areas.json`).
//!
//! Allows users with cracked/dead LCD edges or regions (e.g. a ~150 px dead vertical strip on the
//! left edge) to shift the entire OSmund UI (TopBar, Dock, Launcher, overlays) and compositor/WM
//! work area cleanly into the intact display area — with strict `>= 320×240` clamping and a
//! one-call `reset()` escape hatch so a user can never lock themselves out.

use crate::push_json_string;
use std::collections::BTreeMap;
use std::fmt::Write as _;

pub const DISPLAY_SAFE_AREAS_FILENAME: &str = "display-safe-areas.json";
pub const DEFAULT_MONITOR_KEY: &str = "primary";
pub const MIN_USABLE_WIDTH: u32 = 320;
pub const MIN_USABLE_HEIGHT: u32 = 240;
pub const MAX_INSET_PX: u16 = 4096;

/// Per-edge dead-zone insets in logical pixels. Guaranteed 8-byte `Copy`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct EdgeInsets {
    pub top: u16,
    pub bottom: u16,
    pub left: u16,
    pub right: u16,
}

impl EdgeInsets {
    #[inline(always)]
    pub const fn new(top: u16, bottom: u16, left: u16, right: u16) -> Self {
        Self {
            top,
            bottom,
            left,
            right,
        }
    }

    #[inline(always)]
    pub const fn is_zero(self) -> bool {
        self.top == 0 && self.bottom == 0 && self.left == 0 && self.right == 0
    }

    /// Clamps insets proportionally so the remaining usable viewport is ALWAYS `>= 320×240`.
    #[inline]
    pub fn clamp_to_screen(self, screen_w: u32, screen_h: u32) -> Self {
        let max_h = screen_w.saturating_sub(MIN_USABLE_WIDTH);
        let max_v = screen_h.saturating_sub(MIN_USABLE_HEIGHT);
        let (left, right) = clamp_pair(
            u32::from(self.left.min(MAX_INSET_PX)),
            u32::from(self.right.min(MAX_INSET_PX)),
            max_h,
        );
        let (top, bottom) = clamp_pair(
            u32::from(self.top.min(MAX_INSET_PX)),
            u32::from(self.bottom.min(MAX_INSET_PX)),
            max_v,
        );
        Self {
            top: top.min(u32::from(MAX_INSET_PX)) as u16,
            bottom: bottom.min(u32::from(MAX_INSET_PX)) as u16,
            left: left.min(u32::from(MAX_INSET_PX)) as u16,
            right: right.min(u32::from(MAX_INSET_PX)) as u16,
        }
    }
}

#[inline]
fn clamp_pair(a: u32, b: u32, max_sum: u32) -> (u32, u32) {
    let sum = a.saturating_add(b);
    if sum <= max_sum || sum == 0 {
        return (a, b);
    }
    if max_sum == 0 {
        return (0, 0);
    }
    let na = ((u64::from(a) * u64::from(max_sum)) / u64::from(sum)) as u32;
    let nb = max_sum.saturating_sub(na);
    (na, nb)
}

/// Logical display or usable work-area rectangle.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct ScreenRect {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
}

impl ScreenRect {
    #[inline(always)]
    pub const fn new(x: i32, y: i32, w: u32, h: u32) -> Self {
        Self { x, y, w, h }
    }
}

/// Optional arbitrary broken/dead screen rectangle (e.g. an internal LCD blotch).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct DeadZoneRect {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
}

impl DeadZoneRect {
    #[inline(always)]
    pub const fn new(x: i32, y: i32, w: u32, h: u32) -> Self {
        Self { x, y, w, h }
    }
}

/// Per-monitor safe-area configuration stored under `monitors.<name>` in `display-safe-areas.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonitorSafeArea {
    pub insets: EdgeInsets,
    pub blackout_mask: bool,
    pub dead_zones: Vec<DeadZoneRect>,
}

impl Default for MonitorSafeArea {
    fn default() -> Self {
        Self {
            insets: EdgeInsets::default(),
            blackout_mask: true,
            dead_zones: Vec::new(),
        }
    }
}

impl MonitorSafeArea {
    #[inline]
    pub fn from_insets(insets: EdgeInsets) -> Self {
        Self {
            insets,
            blackout_mask: true,
            dead_zones: Vec::new(),
        }
    }

    /// Computes the guaranteed-usable (`>= 320×240`) screen rectangle inside `screen`.
    #[inline]
    pub fn usable_rect(&self, screen: ScreenRect) -> ScreenRect {
        let c = self.insets.clamp_to_screen(screen.w, screen.h);
        let horiz = u32::from(c.left).saturating_add(u32::from(c.right));
        let vert = u32::from(c.top).saturating_add(u32::from(c.bottom));
        ScreenRect {
            x: screen.x.saturating_add(i32::from(c.left)),
            y: screen.y.saturating_add(i32::from(c.top)),
            w: screen.w.saturating_sub(horiz),
            h: screen.h.saturating_sub(vert),
        }
    }

    /// Escape hatch: clears all insets and dead-zone masks immediately.
    #[inline]
    pub fn reset(&mut self) {
        self.insets = EdgeInsets::default();
        self.dead_zones.clear();
    }
}

/// Canonical `~/.config/osmund/display-safe-areas.json` store shared across Linux, Windows,
/// Quickshell, and `osmund-wm` / `osmund-shell`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisplaySafeAreaConfig {
    pub version: u8,
    pub monitors: BTreeMap<String, MonitorSafeArea>,
}

impl Default for DisplaySafeAreaConfig {
    fn default() -> Self {
        Self {
            version: 1,
            monitors: BTreeMap::new(),
        }
    }
}

/// Validates a monitor identifier (`eDP-1`, `DP-2`, `DISPLAY1`, `primary`).
pub fn is_valid_display_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && !name.contains("..")
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'-'))
}

impl DisplaySafeAreaConfig {
    /// Looks up safe-area config for `monitor_name`, falling back to `"primary"` if present.
    pub fn for_monitor(&self, monitor_name: &str) -> MonitorSafeArea {
        self.monitors
            .get(monitor_name)
            .or_else(|| self.monitors.get(DEFAULT_MONITOR_KEY))
            .cloned()
            .unwrap_or_default()
    }

    /// Sets per-monitor safe area (validating monitor name).
    pub fn set_monitor(&mut self, name: &str, area: MonitorSafeArea) -> Result<(), String> {
        if !is_valid_display_name(name) {
            return Err(format!("invalid display name: {name}"));
        }
        if area.insets.is_zero() && area.dead_zones.is_empty() {
            self.monitors.remove(name);
        } else {
            self.monitors.insert(name.to_string(), area);
        }
        Ok(())
    }

    /// Resets one monitor back to zero insets.
    pub fn reset_monitor(&mut self, name: &str) {
        self.monitors.remove(name);
    }

    /// Global escape hatch: clears every monitor safe-area inset.
    pub fn reset_all(&mut self) {
        self.monitors.clear();
    }

    /// Computes the guaranteed-usable rectangle for `monitor_name`.
    #[inline]
    pub fn usable_rect(&self, monitor_name: &str, screen: ScreenRect) -> ScreenRect {
        self.for_monitor(monitor_name).usable_rect(screen)
    }

    /// Serializes deterministic canonical JSON matching Linux (`osmund-display-safe-area`) and
    /// Windows (`display_safe_area.rs`).
    pub fn to_json(&self) -> String {
        let mut out = String::with_capacity(self.monitors.len() * 140 + 48);
        let _ = write!(out, "{{\"version\":{},\"monitors\":{{", self.version);
        for (idx, (name, area)) in self.monitors.iter().enumerate() {
            if idx > 0 {
                out.push(',');
            }
            push_json_string(&mut out, name);
            let _ = write!(
                out,
                ":{{\"top\":{},\"bottom\":{},\"left\":{},\"right\":{},\"blackout_mask\":{}",
                area.insets.top,
                area.insets.bottom,
                area.insets.left,
                area.insets.right,
                if area.blackout_mask { "true" } else { "false" }
            );
            if !area.dead_zones.is_empty() {
                out.push_str(",\"dead_zones\":[");
                for (di, dz) in area.dead_zones.iter().enumerate() {
                    if di > 0 {
                        out.push(',');
                    }
                    let _ = write!(
                        out,
                        "{{\"x\":{},\"y\":{},\"w\":{},\"h\":{}}}",
                        dz.x, dz.y, dz.w, dz.h
                    );
                }
                out.push(']');
            }
            out.push('}');
        }
        out.push_str("}}");
        out
    }

    /// Parses `~/.config/osmund/display-safe-areas.json` with zero external dependencies.
    pub fn from_json(raw: &str) -> Result<Self, String> {
        let mut cfg = Self::default();
        let bytes = raw.as_bytes();
        let Some(mon_key) = raw.find("\"monitors\"") else {
            return Ok(cfg);
        };
        let mut i = mon_key + "\"monitors\"".len();
        while i < bytes.len() && bytes[i] != b'{' {
            i += 1;
        }
        if i >= bytes.len() {
            return Err("malformed display-safe-areas.json: missing monitors object".into());
        }
        i += 1;
        loop {
            while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b',') {
                i += 1;
            }
            if i >= bytes.len() || bytes[i] == b'}' {
                break;
            }
            if bytes[i] != b'"' {
                return Err("malformed monitor key in display-safe-areas.json".into());
            }
            let key_start = i + 1;
            i += 1;
            while i < bytes.len() && bytes[i] != b'"' {
                i += 1;
            }
            if i >= bytes.len() {
                return Err("unterminated monitor key in display-safe-areas.json".into());
            }
            let mon_name = &raw[key_start..i];
            i += 1;
            while i < bytes.len() && bytes[i] != b'{' {
                i += 1;
            }
            if i >= bytes.len() {
                return Err("missing monitor object in display-safe-areas.json".into());
            }
            let obj_start = i;
            let mut depth = 0usize;
            while i < bytes.len() {
                match bytes[i] {
                    b'{' => depth += 1,
                    b'}' => {
                        depth -= 1;
                        if depth == 0 {
                            i += 1;
                            break;
                        }
                    }
                    _ => {}
                }
                i += 1;
            }
            let obj = &raw[obj_start..i];
            let area = MonitorSafeArea {
                insets: EdgeInsets {
                    top: extract_u16(obj, "top").unwrap_or(0).min(MAX_INSET_PX),
                    bottom: extract_u16(obj, "bottom").unwrap_or(0).min(MAX_INSET_PX),
                    left: extract_u16(obj, "left").unwrap_or(0).min(MAX_INSET_PX),
                    right: extract_u16(obj, "right").unwrap_or(0).min(MAX_INSET_PX),
                },
                blackout_mask: extract_bool(obj, "blackout_mask").unwrap_or(true),
                dead_zones: extract_dead_zones(obj),
            };
            if is_valid_display_name(mon_name) {
                cfg.monitors.insert(mon_name.to_string(), area);
            }
        }
        Ok(cfg)
    }
}

fn extract_u16(obj: &str, key: &str) -> Option<u16> {
    let needle = format!("\"{key}\"");
    let pos = obj.find(&needle)? + needle.len();
    let rest = obj[pos..].trim_start().strip_prefix(':')?.trim_start();
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse::<u16>().ok()
}

fn extract_i32(obj: &str, key: &str) -> Option<i32> {
    let needle = format!("\"{key}\"");
    let pos = obj.find(&needle)? + needle.len();
    let rest = obj[pos..].trim_start().strip_prefix(':')?.trim_start();
    let mut num = String::new();
    for (idx, c) in rest.chars().enumerate() {
        if (idx == 0 && c == '-') || c.is_ascii_digit() {
            num.push(c);
        } else {
            break;
        }
    }
    num.parse::<i32>().ok()
}

fn extract_bool(obj: &str, key: &str) -> Option<bool> {
    let needle = format!("\"{key}\"");
    let pos = obj.find(&needle)? + needle.len();
    let rest = obj[pos..].trim_start().strip_prefix(':')?.trim_start();
    if rest.starts_with("true") {
        Some(true)
    } else if rest.starts_with("false") {
        Some(false)
    } else {
        None
    }
}

fn extract_dead_zones(obj: &str) -> Vec<DeadZoneRect> {
    let mut out = Vec::new();
    let Some(pos) = obj.find("\"dead_zones\"") else {
        return out;
    };
    let Some(arr_start) = obj[pos..].find('[') else {
        return out;
    };
    let rest = &obj[pos + arr_start + 1..];
    let Some(arr_end) = rest.find(']') else {
        return out;
    };
    let body = &rest[..arr_end];
    let mut cur = body;
    while let Some(s) = cur.find('{') {
        let Some(e) = cur[s..].find('}') else {
            break;
        };
        let item = &cur[s..=s + e];
        if let (Some(x), Some(y), Some(w), Some(h)) = (
            extract_i32(item, "x"),
            extract_i32(item, "y"),
            extract_i32(item, "w"),
            extract_i32(item, "h"),
        ) {
            if w > 0 && h > 0 {
                out.push(DeadZoneRect::new(x, y, w as u32, h as u32));
            }
        }
        cur = &cur[s + e + 1..];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usable_rect_shifts_around_dead_left_strip_and_clamps_safely() {
        let area = MonitorSafeArea::from_insets(EdgeInsets::new(0, 0, 160, 0));
        let usable = area.usable_rect(ScreenRect::new(0, 0, 1920, 1080));
        assert_eq!(usable, ScreenRect::new(160, 0, 1760, 1080));

        // Extreme inset cannot lock the user out: usable area stays >= 320x240
        let extreme = MonitorSafeArea::from_insets(EdgeInsets::new(900, 900, 1800, 1800));
        let clamped = extreme.usable_rect(ScreenRect::new(0, 0, 1920, 1080));
        assert!(clamped.w >= MIN_USABLE_WIDTH);
        assert!(clamped.h >= MIN_USABLE_HEIGHT);
    }

    #[test]
    fn config_round_trips_json_with_dead_zones_and_reset_escape_hatch() {
        let mut cfg = DisplaySafeAreaConfig::default();
        let mut area = MonitorSafeArea::from_insets(EdgeInsets::new(0, 0, 150, 0));
        area.dead_zones.push(DeadZoneRect::new(0, 0, 150, 1080));
        cfg.set_monitor("eDP-1", area).unwrap();

        let json = cfg.to_json();
        let parsed = DisplaySafeAreaConfig::from_json(&json).unwrap();
        assert_eq!(parsed, cfg);
        assert_eq!(
            parsed.usable_rect("eDP-1", ScreenRect::new(0, 0, 1536, 960)),
            ScreenRect::new(150, 0, 1386, 960)
        );

        // Reject unsafe display names
        assert!(cfg.set_monitor("../evil", MonitorSafeArea::default()).is_err());

        // Escape hatch clears everything cleanly
        cfg.reset_all();
        assert_eq!(
            cfg.usable_rect("eDP-1", ScreenRect::new(0, 0, 1536, 960)),
            ScreenRect::new(0, 0, 1536, 960)
        );
    }
}
