#![forbid(unsafe_code)]
//! Display Safe Area & Damaged-Screen Dead-Zone Insets (`~/.config/osmund/display-safe-areas.json`).
//!
//! Lets users with cracked/dead LCD columns or rows (e.g. a 160 px dead vertical strip down the
//! left edge) shift the entire OSmund UI (TopBar, Dock, HUD overlays) and Win32/WM desktop work
//! area (`SPI_SETWORKAREA` + Dwindle/Master/Snap bounds) cleanly into the intact portion of the
//! screen, with strict `>= 320×240` clamping and a one-command `reset` escape hatch so a user
//! can never lock themselves out.

use crate::ai_control::write_file_atomic_windows_safe;
use crate::layout::Rect;
use crate::obuntu_config::{obuntu_config_dir, osmund_config_dir};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const DISPLAY_SAFE_AREA_SCHEMA: &str = "osmund.display-safe-areas/v1";
pub const DISPLAY_SAFE_AREA_FILENAME: &str = "display-safe-areas.json";
pub const DEFAULT_MONITOR_KEY: &str = "primary";
pub const MIN_USABLE_WIDTH: i32 = 320;
pub const MIN_USABLE_HEIGHT: i32 = 240;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EdgeInsets {
    #[serde(default)]
    pub top: i32,
    #[serde(default)]
    pub bottom: i32,
    #[serde(default)]
    pub left: i32,
    #[serde(default)]
    pub right: i32,
}

impl EdgeInsets {
    #[inline]
    pub const fn new(top: i32, bottom: i32, left: i32, right: i32) -> Self {
        Self {
            top,
            bottom,
            left,
            right,
        }
    }

    #[inline]
    pub const fn is_zero(self) -> bool {
        self.top <= 0 && self.bottom <= 0 && self.left <= 0 && self.right <= 0
    }

    /// Clamps insets non-negatively so the remaining usable viewport is ALWAYS `>= 320×240`.
    #[inline]
    pub fn clamp_to_screen(self, screen_w: i32, screen_h: i32) -> Self {
        let max_horiz = (screen_w - MIN_USABLE_WIDTH).max(0);
        let max_vert = (screen_h - MIN_USABLE_HEIGHT).max(0);
        let (left, right) = clamp_pair(self.left.max(0), self.right.max(0), max_horiz);
        let (top, bottom) = clamp_pair(self.top.max(0), self.bottom.max(0), max_vert);
        Self {
            top,
            bottom,
            left,
            right,
        }
    }
}

#[inline]
fn clamp_pair(a: i32, b: i32, max_sum: i32) -> (i32, i32) {
    let sum = a.saturating_add(b);
    if sum <= max_sum || sum == 0 {
        return (a, b);
    }
    if max_sum <= 0 {
        return (0, 0);
    }
    // Proportional clamp so both edges shrink cleanly while preserving exact sum <= max_sum
    let na = ((i64::from(a) * i64::from(max_sum)) / i64::from(sum)) as i32;
    let nb = (max_sum - na).max(0);
    (na.max(0), nb)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeadZoneRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MonitorSafeArea {
    #[serde(default)]
    pub top: i32,
    #[serde(default)]
    pub bottom: i32,
    #[serde(default)]
    pub left: i32,
    #[serde(default)]
    pub right: i32,
    #[serde(default = "default_blackout")]
    pub blackout_mask: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dead_zones: Vec<DeadZoneRect>,
}

fn default_blackout() -> bool {
    true
}

impl Default for MonitorSafeArea {
    fn default() -> Self {
        Self {
            top: 0,
            bottom: 0,
            left: 0,
            right: 0,
            blackout_mask: true,
            dead_zones: Vec::new(),
        }
    }
}

impl MonitorSafeArea {
    #[inline]
    pub const fn insets(&self) -> EdgeInsets {
        EdgeInsets::new(self.top, self.bottom, self.left, self.right)
    }

    pub fn set_insets(&mut self, insets: EdgeInsets) {
        self.top = insets.top.max(0);
        self.bottom = insets.bottom.max(0);
        self.left = insets.left.max(0);
        self.right = insets.right.max(0);
    }

    #[inline]
    pub fn is_zero(&self) -> bool {
        self.insets().is_zero() && self.dead_zones.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisplaySafeAreaConfig {
    #[serde(default = "default_schema")]
    pub schema: String,
    #[serde(default)]
    pub monitors: BTreeMap<String, MonitorSafeArea>,
}

fn default_schema() -> String {
    DISPLAY_SAFE_AREA_SCHEMA.to_string()
}

impl Default for DisplaySafeAreaConfig {
    fn default() -> Self {
        Self {
            schema: default_schema(),
            monitors: BTreeMap::new(),
        }
    }
}

impl DisplaySafeAreaConfig {
    /// Returns the safe area for `monitor_name` (exact or case-insensitive match), falling back
    /// to `"primary"` / `"default"` if configured, or zero insets.
    pub fn for_monitor_or_primary(&self, monitor_name: &str) -> MonitorSafeArea {
        if let Some(m) = self.monitors.get(monitor_name) {
            return m.clone();
        }
        let needle = monitor_name.trim();
        if !needle.is_empty() {
            if let Some((_, m)) = self
                .monitors
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(needle))
            {
                return m.clone();
            }
        }
        if let Some(m) = self
            .monitors
            .get(DEFAULT_MONITOR_KEY)
            .or_else(|| self.monitors.get("default"))
            .or_else(|| self.monitors.get("*"))
        {
            return m.clone();
        }
        MonitorSafeArea::default()
    }

    pub fn set_monitor_insets(
        &mut self,
        monitor_name: &str,
        insets: EdgeInsets,
        blackout_mask: bool,
        screen_dims: Option<(i32, i32)>,
    ) {
        let key = if monitor_name.trim().is_empty() {
            DEFAULT_MONITOR_KEY.to_string()
        } else {
            monitor_name.trim().to_string()
        };
        let clamped = match screen_dims {
            Some((sw, sh)) => insets.clamp_to_screen(sw, sh),
            None => EdgeInsets::new(
                insets.top.max(0),
                insets.bottom.max(0),
                insets.left.max(0),
                insets.right.max(0),
            ),
        };
        let mut entry = MonitorSafeArea {
            top: clamped.top,
            bottom: clamped.bottom,
            left: clamped.left,
            right: clamped.right,
            blackout_mask,
            dead_zones: Vec::new(),
        };
        if let Some((sw, sh)) = screen_dims {
            entry.dead_zones = compute_dead_zone_rects(Rect::new(0, 0, sw, sh), &entry)
                .into_iter()
                .map(|r| DeadZoneRect {
                    x: r.x,
                    y: r.y,
                    w: r.width,
                    h: r.height,
                })
                .collect();
        }
        if entry.is_zero() {
            self.monitors.remove(&key);
        } else {
            self.monitors.insert(key, entry);
        }
    }

    pub fn reset(&mut self, monitor_name: Option<&str>) {
        match monitor_name.map(str::trim).filter(|s| !s.is_empty()) {
            Some(mon) => {
                self.monitors.remove(mon);
                let keys: Vec<String> = self
                    .monitors
                    .keys()
                    .filter(|k| k.eq_ignore_ascii_case(mon))
                    .cloned()
                    .collect();
                for k in keys {
                    self.monitors.remove(&k);
                }
            }
            None => self.monitors.clear(),
        }
    }

    /// Flexible parser compatible with Core's canonical `~/.config/osmund/display-safe-areas.json`
    /// whether monitor entries use flat `{top,bottom,left,right}` or nested `{insets:{...}}`
    /// or `monitors` as an object map or array.
    pub fn parse_json(raw: &str) -> Result<Self, String> {
        let v: Value =
            serde_json::from_str(raw).map_err(|e| format!("invalid display-safe-areas.json: {e}"))?;
        let mut cfg = Self::default();
        if let Some(s) = v.get("schema").and_then(Value::as_str) {
            if !s.is_empty() {
                cfg.schema = s.to_string();
            }
        }
        let parse_entry = |obj: &Value| -> MonitorSafeArea {
            let src = obj.get("insets").unwrap_or(obj);
            let get_i32 = |k: &str| {
                src.get(k)
                    .or_else(|| obj.get(k))
                    .and_then(Value::as_i64)
                    .unwrap_or(0)
                    .clamp(0, 16384) as i32
            };
            let blackout_mask = obj
                .get("blackout_mask")
                .or_else(|| obj.get("blackout"))
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let dead_zones = obj
                .get("dead_zones")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|dz| {
                            Some(DeadZoneRect {
                                x: dz.get("x")?.as_i64()? as i32,
                                y: dz.get("y")?.as_i64()? as i32,
                                w: dz.get("w").or_else(|| dz.get("width"))?.as_i64()? as i32,
                                h: dz.get("h").or_else(|| dz.get("height"))?.as_i64()? as i32,
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            MonitorSafeArea {
                top: get_i32("top"),
                bottom: get_i32("bottom"),
                left: get_i32("left"),
                right: get_i32("right"),
                blackout_mask,
                dead_zones,
            }
        };

        if let Some(map) = v.get("monitors").and_then(Value::as_object) {
            for (k, mv) in map {
                cfg.monitors.insert(k.clone(), parse_entry(mv));
            }
        } else if let Some(arr) = v.get("monitors").and_then(Value::as_array) {
            for mv in arr {
                let name = mv
                    .get("monitor")
                    .or_else(|| mv.get("name"))
                    .or_else(|| mv.get("id"))
                    .and_then(Value::as_str)
                    .unwrap_or(DEFAULT_MONITOR_KEY);
                cfg.monitors.insert(name.to_string(), parse_entry(mv));
            }
        } else if v.get("left").is_some()
            || v.get("right").is_some()
            || v.get("top").is_some()
            || v.get("bottom").is_some()
            || v.get("insets").is_some()
        {
            cfg.monitors
                .insert(DEFAULT_MONITOR_KEY.to_string(), parse_entry(&v));
        }

        Ok(cfg)
    }

    /// Serializes canonical JSON with both flat `top/bottom/left/right` and nested `insets`
    /// compatibility so Core `SafeArea.qml` and Rust consumers read it identically.
    pub fn to_canonical_json(&self) -> Result<String, String> {
        let mut mons = serde_json::Map::new();
        for (name, m) in &self.monitors {
            mons.insert(
                name.clone(),
                json!({
                    "top": m.top,
                    "bottom": m.bottom,
                    "left": m.left,
                    "right": m.right,
                    "insets": {
                        "top": m.top,
                        "bottom": m.bottom,
                        "left": m.left,
                        "right": m.right,
                    },
                    "blackout_mask": m.blackout_mask,
                    "dead_zones": m.dead_zones,
                }),
            );
        }
        serde_json::to_string_pretty(&json!({
            "schema": self.schema,
            "monitors": mons,
        }))
        .map_err(|e| format!("serialize display-safe-areas.json: {e}"))
    }
}

/// Computes the guaranteed-usable (`>= 320×240`) portion of `screen_rect` after subtracting
/// damaged-screen `EdgeInsets`.
#[inline]
pub fn usable_rect(screen_rect: Rect, safe: &MonitorSafeArea) -> Rect {
    let clamped = safe.insets().clamp_to_screen(screen_rect.width, screen_rect.height);
    Rect::new(
        screen_rect.x + clamped.left,
        screen_rect.y + clamped.top,
        (screen_rect.width - clamped.left - clamped.right).max(1),
        (screen_rect.height - clamped.top - clamped.bottom).max(1),
    )
}

/// Computes the non-overlapping dead-zone blackout rectangles covering damaged edge strips.
pub fn compute_dead_zone_rects(screen_rect: Rect, safe: &MonitorSafeArea) -> Vec<Rect> {
    let c = safe.insets().clamp_to_screen(screen_rect.width, screen_rect.height);
    let mut rects = Vec::with_capacity(4);
    if c.left > 0 {
        rects.push(Rect::new(screen_rect.x, screen_rect.y, c.left, screen_rect.height));
    }
    if c.right > 0 {
        rects.push(Rect::new(
            screen_rect.x + screen_rect.width - c.right,
            screen_rect.y,
            c.right,
            screen_rect.height,
        ));
    }
    let mid_x = screen_rect.x + c.left;
    let mid_w = (screen_rect.width - c.left - c.right).max(0);
    if c.top > 0 && mid_w > 0 {
        rects.push(Rect::new(mid_x, screen_rect.y, mid_w, c.top));
    }
    if c.bottom > 0 && mid_w > 0 {
        rects.push(Rect::new(
            mid_x,
            screen_rect.y + screen_rect.height - c.bottom,
            mid_w,
            c.bottom,
        ));
    }
    rects
}

/// Loads `~/.config/osmund/display-safe-areas.json` (fallback `<state_dir>/display-safe-areas.json`,
/// then `~/.config/obuntu/display-safe-areas.json`). Zero overhead when absent.
pub fn load_display_safe_areas(state_dir: Option<&Path>) -> DisplaySafeAreaConfig {
    let mut candidates = Vec::with_capacity(3);
    candidates.push(osmund_config_dir().join(DISPLAY_SAFE_AREA_FILENAME));
    if let Some(dir) = state_dir {
        candidates.push(dir.join(DISPLAY_SAFE_AREA_FILENAME));
    }
    candidates.push(obuntu_config_dir().join(DISPLAY_SAFE_AREA_FILENAME));

    for path in candidates {
        if let Ok(raw) = std::fs::read_to_string(&path) {
            if let Ok(cfg) = DisplaySafeAreaConfig::parse_json(&raw) {
                return cfg;
            }
        }
    }
    DisplaySafeAreaConfig::default()
}

/// Atomically persists `display-safe-areas.json` to canonical `~/.config/osmund/`, state dir,
/// and legacy `~/.config/obuntu/` compat mirror.
pub fn save_display_safe_areas(
    cfg: &DisplaySafeAreaConfig,
    state_dir: &Path,
    xdg_root: Option<&Path>,
) -> Result<PathBuf, String> {
    let payload = cfg.to_canonical_json()?;
    let bytes = payload.as_bytes();
    let state_path = state_dir.join(DISPLAY_SAFE_AREA_FILENAME);
    write_file_atomic_windows_safe(&state_path, bytes)?;
    if let Some(xdg) = xdg_root {
        let primary = xdg.join("osmund").join(DISPLAY_SAFE_AREA_FILENAME);
        write_file_atomic_windows_safe(&primary, bytes)?;
        let legacy = xdg.join("obuntu").join(DISPLAY_SAFE_AREA_FILENAME);
        let _ = write_file_atomic_windows_safe(&legacy, bytes);
        return Ok(primary);
    }
    Ok(state_path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usable_rect_shifts_past_160px_left_dead_strip_and_clamps_never_lockout() {
        let screen = Rect::new(0, 0, 1920, 1080);
        let mut cfg = DisplaySafeAreaConfig::default();
        cfg.set_monitor_insets("primary", EdgeInsets::new(0, 0, 160, 0), true, Some((1920, 1080)));
        let safe = cfg.for_monitor_or_primary(r"\\.\DISPLAY1");
        assert_eq!(safe.left, 160);
        assert!(safe.blackout_mask);
        assert_eq!(safe.dead_zones.len(), 1);
        assert_eq!(safe.dead_zones[0], DeadZoneRect { x: 0, y: 0, w: 160, h: 1080 });

        let usable = usable_rect(screen, &safe);
        assert_eq!(usable, Rect::new(160, 0, 1760, 1080));

        // Extreme insets must NEVER produce usable area < 320x240 (anti-lockout invariant)
        let extreme = MonitorSafeArea {
            top: 2000,
            bottom: 2000,
            left: 5000,
            right: 5000,
            blackout_mask: true,
            dead_zones: Vec::new(),
        };
        let clamped_usable = usable_rect(screen, &extreme);
        assert!(clamped_usable.width >= MIN_USABLE_WIDTH);
        assert!(clamped_usable.height >= MIN_USABLE_HEIGHT);
    }

    #[test]
    fn json_roundtrip_and_core_schema_variants_parse_identically() {
        let tmp = std::env::temp_dir().join(format!("osmund-safe-area-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let state_dir = tmp.join("state");
        let xdg_dir = tmp.join("xdg");

        let mut cfg = DisplaySafeAreaConfig::default();
        cfg.set_monitor_insets("primary", EdgeInsets::new(8, 12, 160, 20), true, Some((1920, 1080)));
        let path = save_display_safe_areas(&cfg, &state_dir, Some(&xdg_dir)).unwrap();
        assert!(path.is_file());

        let loaded = DisplaySafeAreaConfig::parse_json(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let m = loaded.for_monitor_or_primary("primary");
        assert_eq!(m.insets(), EdgeInsets::new(8, 12, 160, 20));
        assert_eq!(m.dead_zones.len(), 4);

        // Also parse nested Core variant & array variant
        let nested_json = r#"{"monitors":{"eDP-1":{"insets":{"left":150,"top":0,"right":0,"bottom":0},"blackout_mask":false}}}"#;
        let parsed_nested = DisplaySafeAreaConfig::parse_json(nested_json).unwrap();
        assert_eq!(parsed_nested.for_monitor_or_primary("eDP-1").left, 150);
        assert!(!parsed_nested.for_monitor_or_primary("eDP-1").blackout_mask);

        // Reset escape hatch clears cleanly
        let mut reset_cfg = loaded;
        reset_cfg.reset(None);
        assert!(reset_cfg.monitors.is_empty());
        assert_eq!(usable_rect(Rect::new(0, 0, 1920, 1080), &reset_cfg.for_monitor_or_primary("primary")), Rect::new(0, 0, 1920, 1080));

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
