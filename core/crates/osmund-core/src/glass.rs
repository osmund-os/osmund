#![forbid(unsafe_code)]
//! Canonical Apple-grade Liquid Glass optical contract shared across Linux (Hyprland + Quickshell),
//! Windows (DWM + Quickshell), Mobile (`osmund-shell`), and native app runtimes (`abi-core`).
//!
//! All values match `os/linux/overlay/usr/share/obuntu/themes/osmund-liquid-glass*/theme.toml`
//! and `core/ui/quickshell/controls/GlassRim.qml` / `Theme.qml` 1:1.

use crate::{
    parse_hex_rgb, push_json_string, relative_luminance, ThemeAppearance, ThemePalette,
};

/// Hyprland's `ignore_alpha` threshold for blur surfaces: floating overlay scrim + shadow must
/// stay strictly below this alpha so no black blur ring appears around glass panels.
pub const HYPRLAND_IGNORE_ALPHA: f64 = 0.32;
/// Standard overlay backdrop dim on Liquid Glass themes (`Theme.qml`: `scrim`).
pub const GLASS_SCRIM_ALPHA: f64 = 0.12;
/// Peak drop-shadow band alpha in `GlassRim.qml`.
pub const GLASS_MAX_SHADOW_ALPHA: f64 = 0.11;

pub const LIQUID_GLASS_DARK_ID: &str = "osmund-liquid-glass";
pub const LIQUID_GLASS_LIGHT_ID: &str = "osmund-liquid-glass-light";

/// Optical material parameters for OSmund Liquid Glass surfaces.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GlassSpec {
    pub panel_opacity: f64,
    pub bar_opacity: f64,
    pub card_opacity: f64,
    pub window_opacity: f64,
    pub edge: f64,
    pub shadow: f64,
    pub radius: u16,
    pub blur_size: u16,
    pub blur_passes: u8,
    pub blur_brightness: f64,
    pub blur_contrast: f64,
    pub blur_vibrancy: f64,
}

impl GlassSpec {
    /// Validates that every optical parameter is finite, in range, and safe against Hyprland's
    /// dark blur halo (`GLASS_SCRIM_ALPHA + scaled_shadow < HYPRLAND_IGNORE_ALPHA`).
    #[inline]
    pub fn is_valid(&self) -> bool {
        let unit = |v: f64| v.is_finite() && (0.0..=1.0).contains(&v);
        unit(self.panel_opacity)
            && unit(self.bar_opacity)
            && unit(self.card_opacity)
            && unit(self.window_opacity)
            && unit(self.edge)
            && unit(self.shadow)
            && self.panel_opacity >= 0.30
            && self.bar_opacity >= 0.30
            && self.window_opacity >= 0.50
            && (8..=36).contains(&self.radius)
            && (1..=24).contains(&self.blur_size)
            && (1..=8).contains(&self.blur_passes)
            && self.blur_brightness.is_finite()
            && self.blur_brightness > 0.0
            && self.blur_brightness <= 2.0
            && self.blur_contrast.is_finite()
            && self.blur_contrast > 0.0
            && self.blur_contrast <= 2.0
            && self.blur_vibrancy.is_finite()
            && (0.0..=2.0).contains(&self.blur_vibrancy)
    }

    /// Ensures the peak floating-panel shadow + overlay scrim remains strictly below
    /// `HYPRLAND_IGNORE_ALPHA` (`0.32`) so floating Liquid Glass panels never show a black halo.
    #[inline]
    pub fn is_halo_safe(&self) -> bool {
        let peak_shadow = (GLASS_MAX_SHADOW_ALPHA * (self.shadow / 0.30)).min(GLASS_MAX_SHADOW_ALPHA);
        self.is_valid() && (GLASS_SCRIM_ALPHA + peak_shadow) < HYPRLAND_IGNORE_ALPHA
    }

    /// Computes the worst-case composited background RGB behind a translucent glass surface,
    /// matching `Theme.qml::glassWorst(colors, glass, isDark)` byte-for-byte.
    pub fn worst_case_bg(&self, bg_hex: &str, appearance: ThemeAppearance) -> Option<(u8, u8, u8)> {
        let (r, g, b) = parse_hex_rgb(bg_hex)?;
        let a = self.panel_opacity.min(self.bar_opacity);
        let w = match appearance {
            ThemeAppearance::Dark => self.blur_brightness.min(1.0) * (1.0 - a),
            ThemeAppearance::Light => 0.0,
        };
        let blend = |ch: u8| -> u8 {
            let v = ((f64::from(ch) / 255.0) * a + w).clamp(0.0, 1.0);
            (v * 255.0).round() as u8
        };
        Some((blend(r), blend(g), blend(b)))
    }

    /// Checks whether `palette.fg` and `palette.muted` both achieve WCAG 2.1 AA (`>= 4.5:1`)
    /// contrast against the worst-case blurred glass backdrop.
    pub fn meets_wcag_aa(&self, palette: &ThemePalette) -> bool {
        let Some(worst) = self.worst_case_bg(palette.bg, palette.appearance) else {
            return false;
        };
        let Some(fg) = parse_hex_rgb(palette.fg) else {
            return false;
        };
        let Some(muted) = parse_hex_rgb(palette.muted) else {
            return false;
        };
        let ratio = |a: (u8, u8, u8), b: (u8, u8, u8)| -> f64 {
            let la = relative_luminance(a);
            let lb = relative_luminance(b);
            let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
            (hi + 0.05) / (lo + 0.05)
        };
        ratio(fg, worst) >= 4.5 && ratio(muted, worst) >= 4.5
    }

    /// Renders the `[glass]` TOML table consumed by `obuntu-theme-set` and Linux theme packs.
    pub fn to_linux_glass_toml(&self) -> String {
        format!(
            "[glass]\n\
             panel_opacity = {:.2}\n\
             bar_opacity = {:.2}\n\
             card_opacity = {:.2}\n\
             window_opacity = {:.2}\n\
             edge = {:.2}\n\
             shadow = {:.2}\n\
             radius = {}\n\
             blur_size = {}\n\
             blur_passes = {}\n\
             blur_brightness = {:.2}\n\
             blur_contrast = {:.2}\n\
             blur_vibrancy = {:.2}\n",
            self.panel_opacity,
            self.bar_opacity,
            self.card_opacity,
            self.window_opacity,
            self.edge,
            self.shadow,
            self.radius,
            self.blur_size,
            self.blur_passes,
            self.blur_brightness,
            self.blur_contrast,
            self.blur_vibrancy
        )
    }

    /// Appends the canonical JSON object expected by `Theme.qml` (`shell.json`'s `"glass"` field).
    pub fn push_json(&self, out: &mut String) {
        out.push_str(&format!(
            "{{\"panel_opacity\":{:.2},\"bar_opacity\":{:.2},\"card_opacity\":{:.2},\
              \"window_opacity\":{:.2},\"edge\":{:.2},\"shadow\":{:.2},\
              \"radius\":{},\"blur_size\":{},\"blur_passes\":{},\
              \"blur_brightness\":{:.2},\"blur_contrast\":{:.2},\"blur_vibrancy\":{:.2}}}",
            self.panel_opacity,
            self.bar_opacity,
            self.card_opacity,
            self.window_opacity,
            self.edge,
            self.shadow,
            self.radius,
            self.blur_size,
            self.blur_passes,
            self.blur_brightness,
            self.blur_contrast,
            self.blur_vibrancy
        ));
    }
}

/// Official OSmund Liquid Glass (Dark) optical spec.
pub const OSMUND_LIQUID_GLASS_DARK: GlassSpec = GlassSpec {
    panel_opacity: 0.50,
    bar_opacity: 0.48,
    card_opacity: 0.22,
    window_opacity: 0.80,
    edge: 0.80,
    shadow: 0.30,
    radius: 22,
    blur_size: 11,
    blur_passes: 4,
    blur_brightness: 0.60,
    blur_contrast: 1.16,
    blur_vibrancy: 0.78,
};

/// Official OSmund Liquid Glass Light optical spec.
pub const OSMUND_LIQUID_GLASS_LIGHT: GlassSpec = GlassSpec {
    panel_opacity: 0.64,
    bar_opacity: 0.60,
    card_opacity: 0.36,
    window_opacity: 0.82,
    edge: 0.88,
    shadow: 0.22,
    radius: 22,
    blur_size: 11,
    blur_passes: 4,
    blur_brightness: 1.08,
    blur_contrast: 1.08,
    blur_vibrancy: 0.55,
};

/// Official OSmund Liquid Glass (Dark) 11-colour palette.
pub const OSMUND_LIQUID_GLASS_DARK_PALETTE: ThemePalette = ThemePalette {
    id: LIQUID_GLASS_DARK_ID,
    display_name: "OSmund Liquid Glass",
    appearance: ThemeAppearance::Dark,
    bg: "#040b1c",
    surface: "#0b1a38",
    fg: "#ffffff",
    muted: "#eef4fc",
    accent: "#c8102e",
    accent2: "#3b82f6",
    border: "#1e3e82",
    red: "#e11d48",
    green: "#4ade80",
    yellow: "#fbbf24",
    cyan: "#60a5fa",
};

/// Official OSmund Liquid Glass Light 11-colour palette.
pub const OSMUND_LIQUID_GLASS_LIGHT_PALETTE: ThemePalette = ThemePalette {
    id: LIQUID_GLASS_LIGHT_ID,
    display_name: "OSmund Liquid Glass Light",
    appearance: ThemeAppearance::Light,
    bg: "#f7f5f0",
    surface: "#ffffff",
    fg: "#0d1b2a",
    muted: "#1c2636",
    accent: "#c8102e",
    accent2: "#012169",
    border: "#d8d2c5",
    red: "#c8102e",
    green: "#2e5e4e",
    yellow: "#9a6b20",
    cyan: "#2b5f75",
};

/// Looks up the canonical Liquid Glass spec for a theme ID (returns `None` for solid themes).
#[inline]
pub fn glass_spec_for_theme(id: &str) -> Option<&'static GlassSpec> {
    match id.trim().to_ascii_lowercase().as_str() {
        LIQUID_GLASS_DARK_ID | "liquid-glass" => Some(&OSMUND_LIQUID_GLASS_DARK),
        LIQUID_GLASS_LIGHT_ID | "liquid-glass-light" => Some(&OSMUND_LIQUID_GLASS_LIGHT),
        _ => None,
    }
}

/// Renders a canonical Quickshell `shell.json` payload with an optional `"glass"` optical table.
pub fn render_shell_json_with_glass(palette: &ThemePalette, glass: Option<&GlassSpec>) -> String {
    let mut out = String::with_capacity(if glass.is_some() { 544 } else { 320 });
    out.push_str("{\"id\":");
    push_json_string(&mut out, palette.id);
    out.push_str(",\"name\":");
    push_json_string(&mut out, palette.display_name);
    out.push_str(",\"appearance\":");
    push_json_string(&mut out, palette.appearance.as_str());
    out.push_str(",\"colors\":{");
    for (idx, (key, hex)) in palette.tokens().into_iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        push_json_string(&mut out, key);
        out.push(':');
        push_json_string(&mut out, hex);
    }
    out.push('}');
    if let Some(g) = glass {
        out.push_str(",\"glass\":");
        g.push_json(&mut out);
    }
    out.push('}');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn liquid_glass_presets_are_valid_halo_safe_and_wcag_aa_compliant() {
        for (palette, glass) in [
            (&OSMUND_LIQUID_GLASS_DARK_PALETTE, &OSMUND_LIQUID_GLASS_DARK),
            (&OSMUND_LIQUID_GLASS_LIGHT_PALETTE, &OSMUND_LIQUID_GLASS_LIGHT),
        ] {
            assert!(palette.has_valid_hex_tokens());
            assert!(glass.is_valid(), "invalid glass spec for {}", palette.id);
            assert!(
                glass.is_halo_safe(),
                "glass spec for {} exceeds Hyprland ignore_alpha halo ceiling",
                palette.id
            );
            assert!(
                glass.meets_wcag_aa(palette),
                "glass palette {} failed WCAG AA contrast against worst-case backdrop",
                palette.id
            );
            assert_eq!(glass_spec_for_theme(palette.id), Some(glass));
        }
        assert_eq!(glass_spec_for_theme("osmund-admiralty"), None);
    }

    #[test]
    fn shell_json_with_glass_includes_canonical_optical_fields() {
        let json = render_shell_json_with_glass(
            &OSMUND_LIQUID_GLASS_DARK_PALETTE,
            Some(&OSMUND_LIQUID_GLASS_DARK),
        );
        assert!(json.contains("\"id\":\"osmund-liquid-glass\""));
        assert!(json.contains("\"glass\":{\"panel_opacity\":0.50"));
        assert!(json.contains("\"blur_vibrancy\":0.78}"));

        let toml = OSMUND_LIQUID_GLASS_LIGHT.to_linux_glass_toml();
        assert!(toml.starts_with("[glass]\npanel_opacity = 0.64\n"));
        assert!(toml.contains("blur_vibrancy = 0.55\n"));
    }
}
