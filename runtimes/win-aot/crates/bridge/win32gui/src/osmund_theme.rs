//! Official OSmund Liquid Glass theme engine & anti-aliased vector UI renderer for Win32 apps
//! (zero external crates, zero `dyn` dispatch, zero per-frame allocations).
//!
//! Aligns 1:1 with `osmund-core::glass` (`OSMUND_LIQUID_GLASS_DARK_PALETTE` /
//! `OSMUND_LIQUID_GLASS_LIGHT_PALETTE`) so native Windows apps rendered via `osmund-win-aot`
//! visually blend seamlessly with the OSmund desktop shell.

use obuntu_win_platform::linux_wayland::{host_display_metrics, rasterize_text, scale_px, scale_px_for_dpi};
use std::sync::OnceLock;

/// Active host display DPI (e.g. 96 at 1.0x, 120 at 1.25x, 144 at 1.5x, 192 at 2.0x).
#[inline]
pub fn active_dpi() -> u32 {
    host_display_metrics().dpi
}

/// Scales a 96-DPI pixel coordinate/dimension to the active OSmund display DPI.
#[inline]
pub fn spx(px96: i32) -> i32 {
    scale_px(px96)
}

/// Scales a 96-DPI unsigned pixel dimension/font size to the active OSmund display DPI.
#[inline]
pub fn spx_u(px96: u32) -> u32 {
    scale_px(px96 as i32).max(1) as u32
}

/// Scales a 96-DPI float radius/coordinate to the active OSmund display DPI.
#[inline]
pub fn spx_f(px96: f32) -> f32 {
    px96 * (active_dpi() as f32 / 96.0)
}

/// Scales a 96-DPI pixel value to an explicit Win32 DPI.
#[inline]
pub fn spx_dpi(px96: i32, dpi: u32) -> i32 {
    scale_px_for_dpi(px96, dpi.max(72))
}

/// Resolved RGBA8 palette matching OSmund's canonical Liquid Glass Dark / Light design tokens.
#[derive(Clone, Copy, Debug)]
pub struct OsmundUiPalette {
    pub is_dark: bool,
    pub window_bg_top: [u8; 4],
    pub window_bg_bot: [u8; 4],
    pub titlebar_top: [u8; 4],
    pub titlebar_bot: [u8; 4],
    pub menubar_bg: [u8; 4],
    pub card_bg: [u8; 4],
    pub sidebar_bg: [u8; 4],
    pub input_bg: [u8; 4],
    pub button_top: [u8; 4],
    pub button_bot: [u8; 4],
    pub accent_top: [u8; 4],
    pub accent_bot: [u8; 4],
    pub accent_blue: [u8; 4],
    pub selection_bg: [u8; 4],
    pub border: [u8; 4],
    pub border_subtle: [u8; 4],
    pub specular_rim: [u8; 4],
    pub fg: [u8; 4],
    pub muted: [u8; 4],
}

impl OsmundUiPalette {
    /// Official OSmund Liquid Glass Dark (Admiralty Navy + Scarlet `#C8102E` + Frost Rim).
    pub const DARK: Self = Self {
        is_dark: true,
        window_bg_top: [7, 18, 42, 255],    // #07122A (Admiralty Glass)
        window_bg_bot: [4, 11, 28, 255],    // #040B1C (official bg)
        titlebar_top: [14, 34, 76, 255],    // #0E224C
        titlebar_bot: [9, 23, 52, 255],     // #091734
        menubar_bg: [8, 21, 48, 255],       // #081530
        card_bg: [11, 26, 56, 255],         // #0B1A38 (official surface)
        sidebar_bg: [8, 20, 46, 255],       // #08142E
        input_bg: [5, 13, 32, 255],         // #050D20
        button_top: [24, 52, 108, 255],     // #18346C
        button_bot: [16, 38, 82, 255],      // #102652
        accent_top: [216, 22, 54, 255],     // #D81636 (Scarlet top sheen)
        accent_bot: [184, 14, 42, 255],     // #B80E2A (OSmund Scarlet #C8102E base)
        accent_blue: [59, 130, 246, 255],   // #3B82F6 (official accent2)
        selection_bg: [26, 56, 118, 255],   // #1A3876
        border: [38, 76, 152, 255],         // #264C98 (crisp glass border)
        border_subtle: [24, 50, 104, 255],  // #183268
        specular_rim: [120, 168, 245, 72],  // Translucent top specular highlight
        fg: [255, 255, 255, 255],           // #FFFFFF (WCAG AAA)
        muted: [194, 212, 240, 255],        // #C2D4F0 (high contrast muted)
    };

    /// Official OSmund Liquid Glass Light (Dover Chalk `#F7F5F0` + Admiralty + Scarlet).
    pub const LIGHT: Self = Self {
        is_dark: false,
        window_bg_top: [249, 248, 245, 255], // #F9F8F5
        window_bg_bot: [242, 239, 232, 255], // #F2EFE8
        titlebar_top: [255, 255, 255, 255],
        titlebar_bot: [244, 241, 235, 255],
        menubar_bg: [247, 245, 240, 255],
        card_bg: [255, 255, 255, 255],
        sidebar_bg: [243, 240, 234, 255],
        input_bg: [255, 255, 255, 255],
        button_top: [255, 255, 255, 255],
        button_bot: [238, 235, 228, 255],
        accent_top: [216, 22, 54, 255],
        accent_bot: [184, 14, 42, 255],
        accent_blue: [1, 33, 105, 255],      // #012169 Admiralty
        selection_bg: [222, 232, 248, 255],
        border: [204, 198, 186, 255],
        border_subtle: [222, 218, 208, 255],
        specular_rim: [255, 255, 255, 190],
        fg: [13, 27, 42, 255],               // #0D1B2A
        muted: [52, 68, 92, 255],
    };
}

/// Returns the active OSmund Liquid Glass palette (checks `OSMUND_THEME` and `~/.config/osmund/theme.json`).
pub fn active_palette() -> OsmundUiPalette {
    static PAL: OnceLock<OsmundUiPalette> = OnceLock::new();
    *PAL.get_or_init(|| {
        if let Ok(env_t) = std::env::var("OSMUND_THEME") {
            if env_t.to_ascii_lowercase().contains("light") {
                return OsmundUiPalette::LIGHT;
            }
            return OsmundUiPalette::DARK;
        }
        if let Some(home) = std::env::var_os("HOME") {
            let p = std::path::PathBuf::from(home).join(".config/osmund/theme.json");
            if let Ok(txt) = std::fs::read_to_string(p) {
                let low = txt.to_ascii_lowercase();
                if low.contains("\"appearance\":\"light\"") || low.contains("\"appearance\": \"light\"") {
                    return OsmundUiPalette::LIGHT;
                }
            }
        }
        OsmundUiPalette::DARK
    })
}

/// Strips Win32 accelerator ampersands cleanly: `"Cate&gory:" -> "Category:"`, `"A && B" -> "A & B"`.
pub fn strip_mnemonic(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '&' {
            if chars.peek() == Some(&'&') {
                out.push('&');
                chars.next();
            }
            // Otherwise skip single accelerator '&'
        } else {
            out.push(c);
        }
    }
    out
}

/// Alpha-blends a single RGBA pixel onto `buf[idx..idx+4]`.
#[inline(always)]
pub fn blend_pixel(buf: &mut [u8], idx: usize, rgba: [u8; 4]) {
    let a = rgba[3] as u32;
    if a == 0 || idx + 4 > buf.len() {
        return;
    }
    if a == 255 {
        buf[idx] = rgba[0];
        buf[idx + 1] = rgba[1];
        buf[idx + 2] = rgba[2];
        buf[idx + 3] = 255;
    } else {
        let inv = 255 - a;
        buf[idx] = ((rgba[0] as u32 * a + buf[idx] as u32 * inv) / 255) as u8;
        buf[idx + 1] = ((rgba[1] as u32 * a + buf[idx + 1] as u32 * inv) / 255) as u8;
        buf[idx + 2] = ((rgba[2] as u32 * a + buf[idx + 2] as u32 * inv) / 255) as u8;
        buf[idx + 3] = 255;
    }
}

/// Fast vertical linear gradient fill (opaque, word-filled per scanline).
pub fn fill_vertical_gradient(
    buf: &mut [u8],
    bw: u32,
    bh: u32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    top: [u8; 4],
    bot: [u8; 4],
) {
    if w <= 0 || h <= 0 || bw == 0 || bh == 0 {
        return;
    }
    let x0 = x.clamp(0, bw as i32) as usize;
    let x1 = (x + w).clamp(0, bw as i32) as usize;
    let y0 = y.clamp(0, bh as i32);
    let y1 = (y + h).clamp(0, bh as i32);
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let denom = (h - 1).max(1) as i32;
    let stride = bw as usize;
    let max_px = buf.len() / 4;
    let words = unsafe { std::slice::from_raw_parts_mut(buf.as_mut_ptr() as *mut u32, max_px) };
    for yy in y0..y1 {
        let t = (yy - y).clamp(0, denom);
        let lerp = |a: u8, b: u8| -> u8 { (a as i32 + ((b as i32 - a as i32) * t) / denom) as u8 };
        let px = u32::from_ne_bytes([
            lerp(top[0], bot[0]),
            lerp(top[1], bot[1]),
            lerp(top[2], bot[2]),
            255,
        ]);
        let start = (yy as usize) * stride + x0;
        let end = ((yy as usize) * stride + x1).min(max_px);
        if start < end {
            words[start..end].fill(px);
        }
    }
}

/// Smooth anti-aliased rounded rectangle with optional vertical gradient + 1px glass rim.
#[allow(clippy::too_many_arguments)]
pub fn draw_glass_box(
    buf: &mut [u8],
    bw: u32,
    bh: u32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    radius: i32,
    top: [u8; 4],
    bot: [u8; 4],
    border: [u8; 4],
    specular: Option<[u8; 4]>,
) {
    if w <= 1 || h <= 1 || bw == 0 || bh == 0 {
        return;
    }
    let r = radius.clamp(0, (w.min(h) / 2).max(0));
    let x0 = x.clamp(0, bw as i32);
    let x1 = (x + w).clamp(0, bw as i32);
    let y0 = y.clamp(0, bh as i32);
    let y1 = (y + h).clamp(0, bh as i32);
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let rf = r as f32;
    let denom = (h - 1).max(1) as i32;
    let stride = bw as usize;

    for yy in y0..y1 {
        let ly = yy - y;
        let t = ly.clamp(0, denom);
        let fill = [
            (top[0] as i32 + ((bot[0] as i32 - top[0] as i32) * t) / denom) as u8,
            (top[1] as i32 + ((bot[1] as i32 - top[1] as i32) * t) / denom) as u8,
            (top[2] as i32 + ((bot[2] as i32 - top[2] as i32) * t) / denom) as u8,
            top[3],
        ];
        let in_top_band = ly < r;
        let in_bot_band = ly >= h - r;
        let row_base = (yy as usize) * stride;

        for xx in x0..x1 {
            let lx = xx - x;
            let idx = (row_base + xx as usize) * 4;

            if r > 0 && (in_top_band || in_bot_band) && (lx < r || lx >= w - r) {
                let cx = if lx < r { rf - 0.5 } else { w as f32 - rf - 0.5 };
                let cy = if ly < r { rf - 0.5 } else { h as f32 - rf - 0.5 };
                let dx = lx as f32 - cx;
                let dy = ly as f32 - cy;
                let dist = (dx * dx + dy * dy).sqrt();
                let cov = (rf + 0.5 - dist).clamp(0.0, 1.0);
                if cov <= 0.0 {
                    continue;
                }
                let is_rim = dist >= (rf - 1.15);
                let col = if is_rim { border } else { fill };
                let a = ((col[3] as f32) * cov) as u8;
                blend_pixel(buf, idx, [col[0], col[1], col[2], a]);
            } else {
                let is_edge = lx == 0 || lx == w - 1 || ly == 0 || ly == h - 1;
                if is_edge {
                    blend_pixel(buf, idx, border);
                } else {
                    blend_pixel(buf, idx, fill);
                    if ly == 1 {
                        if let Some(spec) = specular {
                            blend_pixel(buf, idx, spec);
                        }
                    }
                }
            }
        }
    }
}

/// Anti-aliased filled + stroked circle (for radio buttons, status dots, and OSmund emblem).
#[allow(clippy::too_many_arguments)]
pub fn draw_circle(
    buf: &mut [u8],
    bw: u32,
    bh: u32,
    cx: f32,
    cy: f32,
    radius: f32,
    fill: [u8; 4],
    border: [u8; 4],
) {
    let x0 = (cx - radius - 1.0).floor().max(0.0) as i32;
    let x1 = (cx + radius + 1.0).ceil().min(bw as f32 - 1.0) as i32;
    let y0 = (cy - radius - 1.0).floor().max(0.0) as i32;
    let y1 = (cy + radius + 1.0).ceil().min(bh as f32 - 1.0) as i32;
    let stride = bw as usize;
    for yy in y0..=y1 {
        for xx in x0..=x1 {
            let dx = xx as f32 + 0.5 - cx;
            let dy = yy as f32 + 0.5 - cy;
            let d = (dx * dx + dy * dy).sqrt();
            let cov = (radius + 0.5 - d).clamp(0.0, 1.0);
            if cov <= 0.0 {
                continue;
            }
            let col = if d >= radius - 1.2 { border } else { fill };
            let idx = ((yy as usize) * stride + xx as usize) * 4;
            blend_pixel(buf, idx, [col[0], col[1], col[2], (col[3] as f32 * cov) as u8]);
        }
    }
}

/// Renders the signature OSmund mini Ring + Scarlet Arc mark inside native app titlebars.
pub fn draw_osmund_title_emblem(buf: &mut [u8], bw: u32, bh: u32, cx: f32, cy: f32, r: f32, is_dark: bool) {
    let x0 = (cx - r - 2.0).floor().max(0.0) as i32;
    let x1 = (cx + r + 2.0).ceil().min(bw as f32 - 1.0) as i32;
    let y0 = (cy - r - 2.0).floor().max(0.0) as i32;
    let y1 = (cy + r + 2.0).ceil().min(bh as f32 - 1.0) as i32;
    let stride = bw as usize;
    let inner = r * 0.56;
    // Frost white ring on Dark titlebar; official OSmund Admiralty Navy (#012169) ring on Light titlebar!
    let ring_rgb = if is_dark { [248u8, 250, 252] } else { [1u8, 33, 105] };
    for yy in y0..=y1 {
        for xx in x0..=x1 {
            let dx = xx as f32 + 0.5 - cx;
            let dy = yy as f32 + 0.5 - cy;
            let d = (dx * dx + dy * dy).sqrt();
            let idx = ((yy as usize) * stride + xx as usize) * 4;
            // Scarlet diagonal arc sweeping across lower ring
            let arc_y = cy + r * 0.35 - dx * 0.22;
            let dist_arc = (yy as f32 + 0.5 - arc_y).abs();
            if dist_arc <= 1.65 && dx.abs() <= r * 1.15 {
                let cov = (1.65 - dist_arc).clamp(0.0, 1.0);
                blend_pixel(buf, idx, [200, 16, 46, (255.0 * cov) as u8]);
                continue;
            }
            if d <= r + 0.5 && d >= inner - 0.5 {
                let outer_cov = (r + 0.5 - d).clamp(0.0, 1.0);
                let inner_cov = (d - (inner - 0.5)).clamp(0.0, 1.0);
                let cov = outer_cov.min(inner_cov);
                if cov > 0.0 {
                    blend_pixel(buf, idx, [ring_rgb[0], ring_rgb[1], ring_rgb[2], (255.0 * cov) as u8]);
                }
            }
        }
    }
}

/// Measures rendered text advance width using cached FreeType glyphs.
pub fn measure_text_width(text: &str, px_size: u32) -> i32 {
    if text.is_empty() {
        return 0;
    }
    rasterize_text(text, px_size).iter().map(|g| g.advance_x).sum()
}

/// Draws FreeType text clipped strictly inside `[x .. x + max_w)` so labels never overflow boxes.
#[allow(clippy::too_many_arguments)]
pub fn draw_text_clipped(
    buf: &mut [u8],
    bw: u32,
    bh: u32,
    x: i32,
    y: i32,
    max_w: i32,
    text: &str,
    px_size: u32,
    color: [u8; 4],
) {
    if text.is_empty() || max_w <= 2 {
        return;
    }
    let glyphs = rasterize_text(text, px_size);
    let mut pen_x = x;
    let limit_x = (x + max_w).min(bw as i32);
    let baseline = y + (px_size as i32);
    for g in glyphs {
        if pen_x >= limit_x {
            break;
        }
        let gx = pen_x + g.bearing_x;
        let gy = baseline - g.bearing_y;
        for row in 0..g.height {
            let dy = gy + row as i32;
            if dy < 0 || dy >= bh as i32 {
                continue;
            }
            for col in 0..g.width {
                let dx = gx + col as i32;
                if dx < 0 || dx >= limit_x {
                    continue;
                }
                let a = g.alpha[(row * g.width + col) as usize] as u32;
                if a == 0 {
                    continue;
                }
                let idx = ((dy as u32 * bw + dx as u32) * 4) as usize;
                if idx + 4 <= buf.len() {
                    let inv = 255 - a;
                    buf[idx] = ((color[0] as u32 * a + buf[idx] as u32 * inv) / 255) as u8;
                    buf[idx + 1] = ((color[1] as u32 * a + buf[idx + 1] as u32 * inv) / 255) as u8;
                    buf[idx + 2] = ((color[2] as u32 * a + buf[idx + 2] as u32 * inv) / 255) as u8;
                    buf[idx + 3] = 255;
                }
            }
        }
        pen_x += g.advance_x;
    }
}

/// Draws a small crisp downward chevron `▾` for ComboBox controls.
pub fn draw_chevron_down(buf: &mut [u8], bw: u32, bh: u32, cx: i32, cy: i32, color: [u8; 4]) {
    let stride = bw as usize;
    for row in 0..4i32 {
        let span = 3 - row;
        for dx in -span..=span {
            let px = cx + dx;
            let py = cy + row;
            if px >= 0 && px < bw as i32 && py >= 0 && py < bh as i32 {
                let idx = ((py as usize) * stride + px as usize) * 4;
                blend_pixel(buf, idx, color);
            }
        }
    }
}
