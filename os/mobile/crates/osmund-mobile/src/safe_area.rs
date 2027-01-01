#![forbid(unsafe_code)]
//! Display Safe Area & Broken-Screen Dead-Zone Masking for OSmund Mobile.
//!
//! Implements the shared cross-OS `~/.config/osmund/display-safe-areas.json` contract
//! (`DisplaySafeArea`, `EdgeInsets { top, bottom, left, right }`, `DeadZoneRect`) so phones
//! with cracked screen edges, dead touch bands, OLED green lines, notches, or punch-hole
//! cutouts shift the entire Liquid Glass touch shell, LockScreen PIN pad, gesture edges,
//! and `osmund-wm` Wayland app viewport cleanly into the healthy screen region — while
//! painting masked zones pure `#000000` OLED black and swallowing phantom digitizer touches.

use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use osmund_core::{
    push_json_string, DamagedZone, DisplayDamage, EdgeInsets as CoreInsets, GoodPart, LineChoice,
    PartLimits,
};

use crate::device::DeviceProfile;

/// Canonical shared config path across OSmund Linux, Windows & Mobile.
pub const DISPLAY_SAFE_AREAS_REL_PATH: &str = ".config/osmund/display-safe-areas.json";
/// Runtime live copy synced for `MobileShell.qml` & `osmund-mobiled`.
pub const DISPLAY_SAFE_AREAS_RUN_PATH: &str = "/run/osmund/display-safe-areas.json";
/// Minimum usable logical mobile viewport dimensions (dp) enforced so a misconfigured
/// safe area can never collapse the touch UI or lock screen into an unusable sliver.
pub const MIN_HEALTHY_WIDTH_DP: u32 = 320;
pub const MIN_HEALTHY_HEIGHT_DP: u32 = 400;

/// Edge insets in density-independent pixels (`dp`) reserved around the physical display perimeter.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EdgeInsets {
    pub top: u32,
    pub bottom: u32,
    pub left: u32,
    pub right: u32,
}

impl EdgeInsets {
    #[inline]
    pub const fn new(top: u32, bottom: u32, left: u32, right: u32) -> Self {
        Self {
            top,
            bottom,
            left,
            right,
        }
    }

    #[inline]
    pub const fn is_zero(self) -> bool {
        self.top == 0 && self.bottom == 0 && self.left == 0 && self.right == 0
    }

    /// Component-wise maximum — safely merges user broken-screen insets with hardware cutouts.
    #[inline]
    pub const fn max_with(self, other: Self) -> Self {
        Self {
            top: if self.top >= other.top {
                self.top
            } else {
                other.top
            },
            bottom: if self.bottom >= other.bottom {
                self.bottom
            } else {
                other.bottom
            },
            left: if self.left >= other.left {
                self.left
            } else {
                other.left
            },
            right: if self.right >= other.right {
                self.right
            } else {
                other.right
            },
        }
    }
}

/// An arbitrary broken-display or dead-digitizer rectangle masked out of the active viewport.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeadZoneRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub label: String,
    pub mask_black: bool,
}

impl DeadZoneRect {
    pub fn new(x: u32, y: u32, width: u32, height: u32, label: impl Into<String>) -> Self {
        Self {
            x,
            y,
            width,
            height,
            label: label.into(),
            mask_black: true,
        }
    }

    #[inline]
    pub const fn right(&self) -> u32 {
        self.x.saturating_add(self.width)
    }

    #[inline]
    pub const fn bottom(&self) -> u32 {
        self.y.saturating_add(self.height)
    }

    #[inline]
    pub const fn contains_point(&self, px: u32, py: u32) -> bool {
        self.width > 0
            && self.height > 0
            && px >= self.x
            && px < self.right()
            && py >= self.y
            && py < self.bottom()
    }
}

/// Computed unobstructed healthy viewport rectangle (in logical `dp`) and its effective edge insets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HealthyViewportRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub effective_insets: EdgeInsets,
    pub clamped_for_usability: bool,
}

impl HealthyViewportRect {
    #[inline]
    pub const fn area(self) -> u64 {
        (self.width as u64) * (self.height as u64)
    }
}

/// Per-display safe area & broken-screen dead-zone profile matching `~/.config/osmund/display-safe-areas.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisplaySafeArea {
    pub output: String,
    pub enabled: bool,
    pub insets: EdgeInsets,
    pub dead_zones: Vec<DeadZoneRect>,
    pub mask_oled_black: bool,
    pub auto_collapse_dead_zones: bool,
    /// Give up one side of a thin line, instead of keeping the layout clear of it.
    pub beside_lines: bool,
    /// Taps in the black part are for getting around, instead of nothing.
    pub touch_works: bool,
}

impl Default for DisplaySafeArea {
    fn default() -> Self {
        Self {
            output: "DSI-1".to_string(),
            enabled: true,
            insets: EdgeInsets::default(),
            dead_zones: Vec::new(),
            mask_oled_black: true,
            auto_collapse_dead_zones: true,
            beside_lines: false,
            touch_works: false,
        }
    }
}

impl DisplaySafeArea {
    /// Creates a baseline safe area pre-populated with the device's hardware cutout insets.
    pub fn for_device(device: &DeviceProfile) -> Self {
        Self {
            output: "DSI-1".to_string(),
            enabled: true,
            insets: EdgeInsets::new(
                device.display.top_safe_inset_dp,
                device.display.bottom_gesture_inset_dp,
                device.display.side_edge_inset_dp,
                device.display.side_edge_inset_dp,
            ),
            dead_zones: Vec::new(),
            mask_oled_black: true,
            auto_collapse_dead_zones: true,
            beside_lines: false,
            touch_works: false,
        }
    }

    /// Returns true if any non-zero broken-screen insets or dead zones are active.
    #[inline]
    pub fn has_custom_mask(&self) -> bool {
        self.enabled && (!self.insets.is_zero() || !self.dead_zones.is_empty())
    }

    /// Applies a built-in real-world broken-phone screen preset.
    pub fn apply_preset(preset: &str, screen_w: u32, screen_h: u32) -> Result<Self, String> {
        let mut area = Self::default();
        match preset.trim().to_ascii_lowercase().as_str() {
            "none" | "reset" | "clear" => {}
            "punch-hole-cutout" | "notch" => {
                area.insets = EdgeInsets::new(36, 20, 0, 0);
            }
            "cracked-bottom" => {
                let band = (screen_h / 6).clamp(120, 220);
                area.insets = EdgeInsets::new(28, band, 0, 0);
                area.dead_zones.push(DeadZoneRect::new(
                    0,
                    screen_h.saturating_sub(band),
                    screen_w,
                    band,
                    "Cracked bottom touch band",
                ));
            }
            "cracked-top" => {
                let band = (screen_h / 6).clamp(120, 200);
                area.insets = EdgeInsets::new(band, 20, 0, 0);
                area.dead_zones.push(DeadZoneRect::new(
                    0,
                    0,
                    screen_w,
                    band,
                    "Cracked top speaker/cutout band",
                ));
            }
            "dead-left-strip" => {
                let strip = (screen_w / 7).clamp(48, 96);
                area.insets = EdgeInsets::new(28, 20, strip, 0);
                area.dead_zones.push(DeadZoneRect::new(
                    0,
                    0,
                    strip,
                    screen_h,
                    "Dead left touch strip",
                ));
            }
            "dead-right-strip" => {
                let strip = (screen_w / 7).clamp(48, 96);
                area.insets = EdgeInsets::new(28, 20, 0, strip);
                area.dead_zones.push(DeadZoneRect::new(
                    screen_w.saturating_sub(strip),
                    0,
                    strip,
                    screen_h,
                    "Dead right touch strip",
                ));
            }
            "oled-green-line-right" => {
                let strip = 56;
                area.insets = EdgeInsets::new(28, 20, 0, strip);
                area.dead_zones.push(DeadZoneRect::new(
                    screen_w.saturating_sub(strip),
                    0,
                    strip,
                    screen_h,
                    "OLED vertical green line",
                ));
            }
            other => {
                return Err(format!(
                    "unknown safe-area preset '{other}' (available: none, punch-hole-cutout, cracked-bottom, cracked-top, dead-left-strip, dead-right-strip, oled-green-line-right)"
                ));
            }
        }
        Ok(area)
    }

    /// Computes the maximum-area unobstructed healthy viewport rectangle for `(screen_w, screen_h)`.
    ///
    /// Guarantees:
    /// 1. When `enabled == false`, returns the full screen with zero insets.
    /// 2. Applies explicit `EdgeInsets`, then finds the largest rectangle with no `DeadZoneRect` in it.
    ///    Small spots and thin lines stay inside it (see `kept_zones`) unless going round them costs
    ///    less than a tenth of the screen. The same as GesturePhysics.js, tested with the same cases.
    /// 3. Never shrinks below `MIN_HEALTHY_WIDTH_DP × MIN_HEALTHY_HEIGHT_DP` (setting
    ///    `clamped_for_usability = true` if clamping was required).
    pub fn compute_healthy_viewport(&self, screen_w: u32, screen_h: u32) -> HealthyViewportRect {
        let part = self.good_part(screen_w, screen_h);
        let at = |v: i32| u32::try_from(v).unwrap_or(0);
        let i = part.insets;
        HealthyViewportRect {
            x: at(part.rect.x),
            y: at(part.rect.y),
            width: part.rect.w,
            height: part.rect.h,
            effective_insets: EdgeInsets::new(
                i.top.into(),
                i.bottom.into(),
                i.left.into(),
                i.right.into(),
            ),
            clamped_for_usability: part.clamped,
        }
    }

    /// Spots and lines left inside the healthy rectangle, for the layout to keep clear of.
    pub fn kept_zones(
        &self,
        screen_w: u32,
        screen_h: u32,
    ) -> Vec<(&'static str, u32, u32, u32, u32)> {
        let at = |v: i32| u32::try_from(v).unwrap_or(0);
        self.good_part(screen_w, screen_h)
            .kept
            .iter()
            .map(|k| {
                (
                    k.kind.as_str(),
                    at(k.rect.x),
                    at(k.rect.y),
                    k.rect.w,
                    k.rect.h,
                )
            })
            .collect()
    }

    /// The rules are osmund-core's, the same on every device (core/docs/SCREEN-DAMAGE.md).
    fn good_part(&self, screen_w: u32, screen_h: u32) -> GoodPart {
        let (w, h) = (
            screen_w.max(MIN_HEALTHY_WIDTH_DP),
            screen_h.max(MIN_HEALTHY_HEIGHT_DP),
        );
        let edge = |v: u32| u16::try_from(v).unwrap_or(u16::MAX);
        let i = self.insets;
        let damage = DisplayDamage {
            enabled: self.enabled,
            insets: CoreInsets::new(edge(i.top), edge(i.bottom), edge(i.left), edge(i.right)),
            zones: if self.auto_collapse_dead_zones {
                let zone = |z: &DeadZoneRect| DamagedZone {
                    x: z.x,
                    y: z.y,
                    w: z.width,
                    h: z.height,
                };
                self.dead_zones.iter().map(zone).collect()
            } else {
                Vec::new()
            },
            line_choice: if self.beside_lines {
                LineChoice::Beside
            } else {
                LineChoice::Clear
            },
            ..DisplayDamage::new(self.output.clone())
        };
        damage.good_part(w, h, PartLimits::PHONE)
    }

    /// Returns `true` if logical point `(px, py)` falls inside a masked edge inset or dead zone.
    pub fn is_point_in_dead_zone(&self, px: u32, py: u32, screen_w: u32, screen_h: u32) -> bool {
        if !self.enabled {
            return false;
        }
        let hv = self.compute_healthy_viewport(screen_w, screen_h);
        if px < hv.x || px >= hv.x + hv.width || py < hv.y || py >= hv.y + hv.height {
            return true;
        }
        self.dead_zones.iter().any(|dz| dz.contains_point(px, py))
    }

    /// Clamps any touch coordinate into the healthy screen bounds.
    pub fn clamp_touch_to_healthy(
        &self,
        px: i32,
        py: i32,
        screen_w: u32,
        screen_h: u32,
    ) -> (i32, i32) {
        let hv = self.compute_healthy_viewport(screen_w, screen_h);
        let min_x = hv.x as i32;
        let max_x = (hv.x + hv.width).saturating_sub(1) as i32;
        let min_y = hv.y as i32;
        let max_y = (hv.y + hv.height).saturating_sub(1) as i32;
        (px.clamp(min_x, max_x), py.clamp(min_y, max_y))
    }

    /// Renders `osmund-wm` / Hyprland `addreserved` & environment rules shifting all native Wayland
    /// and sandboxed Apple/Android app windows cleanly into the healthy screen area.
    pub fn render_wm_safe_area_rules(&self, device: &DeviceProfile) -> String {
        let sw = device.display.logical_width_dp();
        let sh = device.display.logical_height_dp();
        let hv = self.compute_healthy_viewport(sw, sh);
        let eff = hv.effective_insets;
        format!(
            "# OSmund Mobile Display Safe Area / Broken Screen Dead-Zone Masking\n\
# Output: {} | Healthy viewport: {}x{} dp @ ({},{}) | OLED black mask: {}\n\
monitor = {}, addreserved, {}, {}, {}, {}\n\
monitor = , addreserved, {}, {}, {}, {}\n\
env = OSMUND_SAFE_AREA_ENABLED,{}\n\
env = OSMUND_SAFE_AREA_TOP_DP,{}\n\
env = OSMUND_SAFE_AREA_BOTTOM_DP,{}\n\
env = OSMUND_SAFE_AREA_LEFT_DP,{}\n\
env = OSMUND_SAFE_AREA_RIGHT_DP,{}\n\
env = OSMUND_SAFE_AREA_DEAD_ZONES,{}\n",
            self.output,
            hv.width,
            hv.height,
            hv.x,
            hv.y,
            self.mask_oled_black,
            self.output,
            eff.top,
            eff.bottom,
            eff.left,
            eff.right,
            eff.top,
            eff.bottom,
            eff.left,
            eff.right,
            self.enabled,
            eff.top,
            eff.bottom,
            eff.left,
            eff.right,
            self.dead_zones.len(),
        )
    }

    /// Renders the shared `~/.config/osmund/display-safe-areas.json` JSON contract.
    pub fn render_json(&self) -> String {
        let mut out = String::with_capacity(512 + self.dead_zones.len() * 128);
        out.push_str(
            "{\n  \"schema_version\": \"1.0.0\",\n  \"displays\": [\n    {\n      \"output\": ",
        );
        push_json_string(&mut out, &self.output);
        let _ = write!(
            out,
            ",\n      \"enabled\": {},\n      \"mask_oled_black\": {},\n      \"auto_collapse_dead_zones\": {},\n      \"line_choice\": \"{}\",\n      \"touch_works\": {},\n      \"insets\": {{ \"top\": {}, \"bottom\": {}, \"left\": {}, \"right\": {} }},\n      \"dead_zones\": [",
            self.enabled,
            self.mask_oled_black,
            self.auto_collapse_dead_zones,
            if self.beside_lines { "beside" } else { "clear" },
            self.touch_works,
            self.insets.top,
            self.insets.bottom,
            self.insets.left,
            self.insets.right
        );
        for (idx, dz) in self.dead_zones.iter().enumerate() {
            if idx > 0 {
                out.push(',');
            }
            let _ = write!(
                out,
                "\n        {{ \"x\": {}, \"y\": {}, \"width\": {}, \"height\": {}, \"mask_black\": {}, \"label\": ",
                dz.x, dz.y, dz.width, dz.height, dz.mask_black
            );
            push_json_string(&mut out, &dz.label);
            out.push_str(" }");
        }
        if !self.dead_zones.is_empty() {
            out.push_str("\n      ");
        }
        out.push_str("]\n    }\n  ]\n}\n");
        out
    }

    /// Zero-dependency parser for `~/.config/osmund/display-safe-areas.json` (supports both
    /// canonical `{"displays":[...]}` array format and flat single-display objects).
    pub fn from_json(raw: &str) -> Result<Self, String> {
        let trimmed = raw.trim();
        if !trimmed.starts_with('{') || !trimmed.ends_with('}') {
            return Err("display-safe-areas.json must be a JSON object".into());
        }

        // Locate the first display entry inside `"displays": [ { ... } ]` or fall back to root object
        let scope = if let Some(arr) = extract_field(trimmed, "displays") {
            extract_first_object_in_array(arr).unwrap_or(trimmed)
        } else {
            trimmed
        };

        let mut area = Self::default();
        if let Some(output) = extract_str_field(scope, "output") {
            if !output.is_empty() {
                area.output = output;
            }
        }
        if let Some(en) = extract_bool_field(scope, "enabled") {
            area.enabled = en;
        }
        if let Some(mask) = extract_bool_field(scope, "mask_oled_black") {
            area.mask_oled_black = mask;
        }
        if let Some(auto) = extract_bool_field(scope, "auto_collapse_dead_zones") {
            area.auto_collapse_dead_zones = auto;
        }
        area.beside_lines = extract_str_field(scope, "line_choice").as_deref() == Some("beside");
        area.touch_works = extract_bool_field(scope, "touch_works") == Some(true);

        if let Some(insets_obj) = extract_field(scope, "insets") {
            area.insets = EdgeInsets {
                top: extract_u32_field(insets_obj, "top").unwrap_or(0),
                bottom: extract_u32_field(insets_obj, "bottom").unwrap_or(0),
                left: extract_u32_field(insets_obj, "left").unwrap_or(0),
                right: extract_u32_field(insets_obj, "right").unwrap_or(0),
            };
        } else {
            // Flat inset fallback (`top`, `bottom`, `left`, `right`)
            area.insets = EdgeInsets {
                top: extract_u32_field(scope, "top").unwrap_or(0),
                bottom: extract_u32_field(scope, "bottom").unwrap_or(0),
                left: extract_u32_field(scope, "left").unwrap_or(0),
                right: extract_u32_field(scope, "right").unwrap_or(0),
            };
        }

        if let Some(dz_arr) = extract_field(scope, "dead_zones") {
            for obj in extract_objects_in_array(dz_arr) {
                let x = extract_u32_field(obj, "x").unwrap_or(0);
                let y = extract_u32_field(obj, "y").unwrap_or(0);
                let width = extract_u32_field(obj, "width")
                    .or_else(|| extract_u32_field(obj, "w"))
                    .unwrap_or(0);
                let height = extract_u32_field(obj, "height")
                    .or_else(|| extract_u32_field(obj, "h"))
                    .unwrap_or(0);
                let mask_black = extract_bool_field(obj, "mask_black").unwrap_or(true);
                let label =
                    extract_str_field(obj, "label").unwrap_or_else(|| "Broken screen zone".into());
                if width > 0 && height > 0 {
                    area.dead_zones.push(DeadZoneRect {
                        x,
                        y,
                        width,
                        height,
                        label,
                        mask_black,
                    });
                }
            }
        }

        Ok(area)
    }

    /// Atomically writes `display-safe-areas.json` via temp-file rename (zero tearing for QML `FileView`).
    pub fn save_atomic(&self, path: impl AsRef<Path>) -> Result<(), String> {
        let dest = path.as_ref();
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("failed to create safe-area dir {}: {e}", parent.display()))?;
        }
        let tmp = dest.with_extension("json.tmp");
        fs::write(&tmp, self.render_json())
            .map_err(|e| format!("failed to write temp safe-area file: {e}"))?;
        fs::rename(&tmp, dest)
            .map_err(|e| format!("failed to atomically replace safe-area file: {e}"))?;
        Ok(())
    }

    /// Loads `display-safe-areas.json` from disk.
    pub fn load_from_file(path: impl AsRef<Path>) -> Result<Self, String> {
        let raw = fs::read_to_string(path.as_ref()).map_err(|e| {
            format!(
                "failed to read safe-area file {}: {e}",
                path.as_ref().display()
            )
        })?;
        Self::from_json(&raw)
    }
}

/// Parses a CLI `--dead-zone x,y,w,h[,label]` specification.
pub fn parse_dead_zone_spec(spec: &str) -> Result<DeadZoneRect, String> {
    let parts: Vec<&str> = spec.splitn(5, ',').collect();
    if parts.len() < 4 {
        return Err(format!(
            "invalid dead-zone '{spec}' (expected x,y,width,height[,label])"
        ));
    }
    let parse_n = |s: &str, name: &str| {
        s.trim()
            .parse::<u32>()
            .map_err(|_| format!("invalid {name} integer '{s}' in dead-zone"))
    };
    let x = parse_n(parts[0], "x")?;
    let y = parse_n(parts[1], "y")?;
    let width = parse_n(parts[2], "width")?;
    let height = parse_n(parts[3], "height")?;
    if width == 0 || height == 0 {
        return Err("dead-zone width and height must be > 0".into());
    }
    let label = parts
        .get(4)
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .unwrap_or("Dead touch zone")
        .to_string();
    Ok(DeadZoneRect::new(x, y, width, height, label))
}

// --- Zero-dependency JSON helpers ---

fn skip_ws(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    i
}

fn scan_str_end(bytes: &[u8], start: usize) -> Option<usize> {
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

fn scan_val_end(bytes: &[u8], start: usize) -> Option<usize> {
    let first = *bytes.get(start)?;
    match first {
        b'"' => scan_str_end(bytes, start),
        b'{' | b'[' => {
            let mut depth = 0usize;
            let mut i = start;
            while i < bytes.len() {
                match bytes[i] {
                    b'"' => {
                        i = scan_str_end(bytes, i)?;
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
            (i > start).then_some(i)
        }
    }
}

fn extract_field<'a>(obj: &'a str, key: &str) -> Option<&'a str> {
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
        let key_end = scan_str_end(bytes, i)?;
        let raw_key = &obj[i + 1..key_end - 1];
        i = skip_ws(bytes, key_end);
        if bytes.get(i).copied() != Some(b':') {
            return None;
        }
        i = skip_ws(bytes, i + 1);
        let val_start = i;
        let val_end = scan_val_end(bytes, val_start)?;
        if raw_key == key {
            return Some(&obj[val_start..val_end]);
        }
        i = val_end;
    }
}

fn extract_u32_field(obj: &str, key: &str) -> Option<u32> {
    extract_field(obj, key)?.parse::<u32>().ok()
}

fn extract_bool_field(obj: &str, key: &str) -> Option<bool> {
    match extract_field(obj, key)? {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

fn extract_str_field(obj: &str, key: &str) -> Option<String> {
    let raw = extract_field(obj, key)?;
    if !raw.starts_with('"') || !raw.ends_with('"') || raw.len() < 2 {
        return None;
    }
    Some(
        raw[1..raw.len() - 1]
            .replace("\\\"", "\"")
            .replace("\\\\", "\\"),
    )
}

fn extract_first_object_in_array(arr: &str) -> Option<&str> {
    extract_objects_in_array(arr).into_iter().next()
}

fn extract_objects_in_array(arr: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let bytes = arr.as_bytes();
    let mut i = skip_ws(bytes, 0);
    if bytes.get(i).copied() != Some(b'[') {
        return out;
    }
    i += 1;
    loop {
        i = skip_ws(bytes, i);
        if i >= bytes.len() || bytes[i] == b']' {
            break;
        }
        if bytes[i] == b',' {
            i += 1;
            continue;
        }
        let Some(end) = scan_val_end(bytes, i) else {
            break;
        };
        if bytes[i] == b'{' {
            out.push(&arr[i..end]);
        }
        i = end;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The cases GesturePhysics.js is tested with too.
    #[test]
    fn the_same_answer_as_the_shell() {
        let cases = include_str!("../../../tests/safe-area-cases.json");
        let numbers = |list: &str| -> Vec<u32> {
            list.split(|c: char| !c.is_ascii_digit())
                .filter_map(|n| n.parse().ok())
                .collect()
        };
        let mut seen = 0;
        for case in extract_objects_in_array(cases) {
            let name = extract_str_field(case, "name").unwrap();
            let zones = numbers(extract_field(case, "zones").unwrap());
            let area = DisplaySafeArea {
                dead_zones: zones
                    .chunks(4)
                    .map(|z| DeadZoneRect::new(z[0], z[1], z[2], z[3], ""))
                    .collect(),
                beside_lines: extract_bool_field(case, "beside") == Some(true),
                ..Default::default()
            };
            let got = area.compute_healthy_viewport(480, 1040);
            assert_eq!(
                vec![got.x, got.y, got.width, got.height],
                numbers(extract_field(case, "want").unwrap()),
                "{name}"
            );
            assert_eq!(
                got.clamped_for_usability,
                extract_bool_field(case, "clamped") == Some(true),
                "{name}"
            );
            let kept: Vec<String> = area
                .kept_zones(480, 1040)
                .iter()
                .map(|k| format!("\"{}\"", k.0))
                .collect();
            assert_eq!(
                format!("[{}]", kept.join(", ")),
                extract_field(case, "kept").unwrap(),
                "{name}"
            );
            // And it survives its own file
            assert_eq!(
                DisplaySafeArea::from_json(&area.render_json()).unwrap(),
                area,
                "{name}"
            );
            seen += 1;
        }
        assert!(seen > 10);
    }
}
