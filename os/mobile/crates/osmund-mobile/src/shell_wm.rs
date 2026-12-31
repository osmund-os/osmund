#![forbid(unsafe_code)]
//! Generates tailored Apple-grade Liquid Glass `osmund-wm` mobile compositor config and
//! `osmund-shell` QML state JSON for ANY phone profile using canonical `osmund-core` palettes
//! & OSmund brand tokens (`osmund-liquid-glass`, `osmund-liquid-glass-light`, `osmund-admiralty`,
//! `osmund-dover-chalk`).

use osmund_core::glass::{
    render_shell_json_with_glass, GlassSpec, OSMUND_LIQUID_GLASS_DARK,
    OSMUND_LIQUID_GLASS_DARK_PALETTE, OSMUND_LIQUID_GLASS_LIGHT, OSMUND_LIQUID_GLASS_LIGHT_PALETTE,
};
use osmund_core::{ThemeAppearance, ThemePalette};

use crate::device::{DeviceProfile, MobileTrack};
use crate::payments::{AvbBootState, UkPaymentRail};
use crate::safe_area::DisplaySafeArea;
use crate::sandbox::AndroidSandboxBackend;

/// Mobile-tuned Liquid Glass spec derived directly from `osmund_core::glass` (PR #35)
/// with 2-pass mobile Kawase blur protecting 120Hz LTPO frame budgets (`<= 8.33 ms`)
/// and halo-safety guaranteed (`is_halo_safe() == true`).
#[inline]
pub const fn canonical_mobile_glass_spec(
    appearance: ThemeAppearance,
    power_saver: bool,
) -> Option<GlassSpec> {
    if power_saver {
        return None;
    }
    let base = match appearance {
        ThemeAppearance::Dark => OSMUND_LIQUID_GLASS_DARK,
        ThemeAppearance::Light => OSMUND_LIQUID_GLASS_LIGHT,
    };
    Some(GlassSpec {
        blur_size: 8,
        blur_passes: 2,
        ..base
    })
}

/// Renders `~/.config/osmund/current/shell.json` using Core's canonical `render_shell_json_with_glass`.
pub fn render_mobile_theme_shell_json(appearance: ThemeAppearance, power_saver: bool) -> String {
    let palette = match appearance {
        ThemeAppearance::Dark => &OSMUND_LIQUID_GLASS_DARK_PALETTE,
        ThemeAppearance::Light => &OSMUND_LIQUID_GLASS_LIGHT_PALETTE,
    };
    let glass = canonical_mobile_glass_spec(appearance, power_saver);
    render_shell_json_with_glass(palette, glass.as_ref())
}

/// Apple-grade Liquid Glass optical parameters synchronized with `osmund_core::glass`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MobileLiquidGlassSpec {
    pub enabled: bool,
    pub panel_opacity: f32,
    pub bar_opacity: f32,
    pub card_opacity: f32,
    pub edge: f32,
    pub shadow: f32,
    pub radius_px: u32,
    pub blur_size: u32,
    pub blur_passes: u32,
    pub blur_brightness: f32,
}

impl MobileLiquidGlassSpec {
    /// Canonical OSmund Liquid Glass mobile spec derived from `osmund_core::glass::OSMUND_LIQUID_GLASS_DARK`.
    #[inline]
    pub const fn canonical_mobile(power_saver: bool) -> Self {
        match canonical_mobile_glass_spec(ThemeAppearance::Dark, power_saver) {
            Some(g) => Self {
                enabled: true,
                panel_opacity: g.panel_opacity as f32,
                bar_opacity: g.bar_opacity as f32,
                card_opacity: g.card_opacity as f32,
                edge: g.edge as f32,
                shadow: g.shadow as f32,
                radius_px: g.radius as u32,
                blur_size: g.blur_size as u32,
                blur_passes: g.blur_passes as u32,
                blur_brightness: g.blur_brightness as f32,
            },
            None => Self {
                enabled: false,
                panel_opacity: 1.0,
                bar_opacity: 1.0,
                card_opacity: 1.0,
                edge: 0.0,
                shadow: 0.0,
                radius_px: 14,
                blur_size: 0,
                blur_passes: 0,
                blur_brightness: 1.0,
            },
        }
    }
}

/// Renders a device-specific `osmund-wm` mobile compositor config block with Liquid Glass,
/// VRR, and hardware cutout safe areas.
pub fn render_wm_mobile_config(device: &DeviceProfile, palette: &ThemePalette) -> String {
    let default_safe_area = DisplaySafeArea::for_device(device);
    render_wm_mobile_config_with_safe_area(device, palette, &default_safe_area)
}

/// Renders a device-specific `osmund-wm` mobile compositor config block including explicit
/// `DisplaySafeArea` / broken-screen dead-zone `addreserved` masking rules so every Wayland
/// app window shifts cleanly into the healthy screen area.
pub fn render_wm_mobile_config_with_safe_area(
    device: &DeviceProfile,
    palette: &ThemePalette,
    safe_area: &DisplaySafeArea,
) -> String {
    let active_rgba = hex_to_hypr_rgba(palette.accent, "ff");
    let inactive_rgba = hex_to_hypr_rgba(palette.border, "cc");
    let logical_w = device.display.logical_width_dp();
    let logical_h = device.display.logical_height_dp();
    let vrr_mode = if device.display.vrr_ltpo { 2 } else { 1 };
    let glass = MobileLiquidGlassSpec::canonical_mobile(false);
    let dp_hint = if device.display.dp_alt_mode {
        "enabled (convergent desktop mode on USB-C DisplayPort)"
    } else {
        "unavailable in device hardware (wireless/Tailscale desktop relay only)"
    };
    let brand_logo = match palette.appearance {
        ThemeAppearance::Dark => "/usr/share/osmund/brand/svg/osmund-logo-dark.svg",
        ThemeAppearance::Light => "/usr/share/osmund/brand/svg/osmund-logo-light.svg",
    };
    let safe_rules = safe_area.render_wm_safe_area_rules(device);

    format!(
        "# Generated by osmund-mobile for {} ({})\n\
# Theme: {} ({}) | Liquid Glass: enabled (radius={}px, mobile blur_passes={}) | Brand: {}\n\
# Logical viewport: {}x{} dp | External DP: {}\n\
monitor = DSI-1, {}x{}@{}, 0x0, {:.2}\n\
# Fallback for any panel name (simpledrm reports Unknown-1 before a native DSI driver loads)\n\
monitor = , preferred, 0x0, {:.2}\n\
{}\n\
general {{\n\
    gaps_in = 0\n\
    gaps_out = 0\n\
    border_size = 1\n\
    col.active_border = rgba({})\n\
    col.inactive_border = rgba({})\n\
    layout = monocle\n\
}}\n\
\n\
decoration {{\n\
    rounding = {}\n\
    blur {{\n\
        enabled = true\n\
        size = {}\n\
        passes = {}\n\
        brightness = {:.2}\n\
        ignore_opacity = true\n\
        new_optimizations = true\n\
    }}\n\
}}\n\
\n\
misc {{\n\
    vfr = true\n\
    vrr = {}\n\
    disable_hyprland_logo = true\n\
    disable_splash_rendering = true\n\
}}\n\
\n\
env = OSMUND_MOBILE_DEVICE,{}\n\
env = OSMUND_MOBILE_BRAND_LOGO,{}\n\
env = OSMUND_MOBILE_LIQUID_GLASS,{}\n\
env = OSMUND_MOBILE_MIN_HZ,{}\n\
env = OSMUND_MOBILE_MAX_HZ,{}\n\
env = OSMUND_MOBILE_TOP_INSET_DP,{}\n\
env = OSMUND_MOBILE_BOTTOM_INSET_DP,{}\n",
        device.display_name,
        device.codename,
        palette.display_name,
        palette.id,
        glass.radius_px,
        glass.blur_passes,
        brand_logo,
        logical_w,
        logical_h,
        dp_hint,
        device.display.width_px,
        device.display.height_px,
        device.display.max_refresh_hz,
        device.display.scale_factor,
        device.display.scale_factor,
        safe_rules,
        active_rgba,
        inactive_rgba,
        glass.radius_px,
        glass.blur_size,
        glass.blur_passes,
        glass.blur_brightness,
        vrr_mode,
        device.codename,
        brand_logo,
        glass.enabled,
        device.display.min_refresh_hz,
        device.display.max_refresh_hz,
        device.display.top_safe_inset_dp,
        device.display.bottom_gesture_inset_dp,
    )
}

/// Renders `/run/osmund/mobile-state.json` consumed by `os/mobile/shell/MobileShell.qml`.
#[allow(clippy::too_many_arguments)]
pub fn render_shell_state_json(
    device: &DeviceProfile,
    track: MobileTrack,
    boot_state: AvbBootState,
    payment_rail: UkPaymentRail,
    sandbox_backend: AndroidSandboxBackend,
    idle_ram_mb: u64,
    ai_ram_mb: u64,
    battery_pct: u8,
) -> String {
    let static_hz = if device.display.vrr_ltpo {
        device.display.min_refresh_hz
    } else {
        device.display.max_refresh_hz.min(60)
    };
    let power_saver = battery_pct <= 20;
    let glass = MobileLiquidGlassSpec::canonical_mobile(power_saver);
    format!(
        "{{\n\
  \"device_codename\": \"{}\",\n\
  \"device_name\": \"{}\",\n\
  \"host_os\": \"native-linux\",\n\
  \"track\": \"{}\",\n\
  \"app_runtimes\": [\"native-linux-arm64\", \"apple-ios-aot\", \"android-apk-aot\"],\n\
  \"cpu_emulation\": false,\n\
  \"android_sandbox\": \"{}\",\n\
  \"android_sandbox_state\": \"frozen-0pct-cpu\",\n\
  \"liquid_glass\": {},\n\
  \"glass_radius_px\": {},\n\
  \"wallet_passes_native\": [\"apple-pkpass\", \"google-wallet-pass\", \"uk-rail-aztec\"],\n\
  \"battery_pct\": {},\n\
  \"refresh_hz\": {},\n\
  \"idle_ram_mb\": {},\n\
  \"ai_ram_mb\": {},\n\
  \"screen_unlocked\": false,\n\
  \"nfc_armed\": false,\n\
  \"payment_rail\": \"{}\",\n\
  \"boot_state\": \"{}\",\n\
  \"telemetry_disabled\": true\n\
}}\n",
        escape_json(&device.codename),
        escape_json(&device.display_name),
        track.as_str(),
        sandbox_backend.as_str(),
        glass.enabled,
        glass.radius_px,
        battery_pct.min(100),
        static_hz,
        idle_ram_mb,
        ai_ram_mb,
        escape_json(payment_rail.display_name()),
        escape_json(boot_state.label()),
    )
}

fn hex_to_hypr_rgba(hex: &str, alpha: &str) -> String {
    let clean = hex.trim().trim_start_matches('#');
    if clean.len() == 6 {
        format!("{clean}{alpha}")
    } else {
        format!("c8102e{alpha}")
    }
}

fn escape_json(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}
