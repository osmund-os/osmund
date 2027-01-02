//! Pure-Rust Android 2D `Canvas` + `Paint` software rasterizer over a BGRA8 framebuffer.
//!
//! Supports clip-rect state stack (`clip_rect`, `save`, `restore`), Porter-Duff `SrcOver`
//! alpha compositing, filled/stroked rectangles, rounded rectangles, circles, Bresenham
//! lines, and 5x7 bitmap text rendering.
//!
//! Zero `dyn`, zero unsafe, zero third-party crates.

use crate::{glyph_5x7, BgraColor, Rect};
use osmund_abi_core::BgraImage;

/// Paint rasterization style matching Android `Paint.Style`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaintStyle {
    Fill,
    Stroke { width_px: u32 },
}

/// Brush parameters for `Canvas` drawing operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Paint {
    pub color: BgraColor,
    pub style: PaintStyle,
}

impl Paint {
    /// Creates a solid fill paint with the given color.
    pub const fn fill(color: BgraColor) -> Self {
        Self {
            color,
            style: PaintStyle::Fill,
        }
    }

    /// Creates a stroke paint with the given color and line/border width in pixels.
    pub const fn stroke(color: BgraColor, width_px: u32) -> Self {
        Self {
            color,
            style: PaintStyle::Stroke { width_px },
        }
    }
}

/// Pure-Rust 2D software `Canvas` operating on a tightly-packed BGRA8 framebuffer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Canvas {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
    clip: Rect,
    clip_stack: Vec<Rect>,
}

impl Canvas {
    /// Creates a transparent BGRA8 canvas of `width` x `height` pixels.
    pub fn new(width: u32, height: u32) -> Self {
        let len = (width as usize)
            .saturating_mul(height as usize)
            .saturating_mul(4);
        Self {
            width,
            height,
            pixels: vec![0u8; len],
            clip: Rect {
                x: 0,
                y: 0,
                width,
                height,
            },
            clip_stack: Vec::new(),
        }
    }

    /// Wraps an existing tightly-packed BGRA8 pixel buffer if its length matches `width * height * 4`.
    pub fn from_bgra(width: u32, height: u32, pixels: Vec<u8>) -> Option<Self> {
        let expected = (width as usize).checked_mul(height as usize)?.checked_mul(4)?;
        if pixels.len() != expected {
            return None;
        }
        Some(Self {
            width,
            height,
            pixels,
            clip: Rect {
                x: 0,
                y: 0,
                width,
                height,
            },
            clip_stack: Vec::new(),
        })
    }

    /// Framebuffer width in pixels.
    pub const fn width(&self) -> u32 {
        self.width
    }

    /// Framebuffer height in pixels.
    pub const fn height(&self) -> u32 {
        self.height
    }

    /// Raw tightly-packed BGRA8 pixel slice.
    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    /// Current active clip rectangle (always clamped to framebuffer bounds).
    pub const fn clip_bounds(&self) -> Rect {
        self.clip
    }

    /// Returns the pixel color at `(x, y)` if inside the framebuffer.
    pub fn pixel_at(&self, x: u32, y: u32) -> Option<BgraColor> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let idx = ((y as usize) * (self.width as usize) + (x as usize)) * 4;
        Some(BgraColor {
            b: self.pixels[idx],
            g: self.pixels[idx + 1],
            r: self.pixels[idx + 2],
            a: self.pixels[idx + 3],
        })
    }

    /// Saves the current clip state onto the stack and returns the new stack depth.
    pub fn save(&mut self) -> usize {
        self.clip_stack.push(self.clip);
        self.clip_stack.len()
    }

    /// Restores the most recently saved clip state. Returns `false` if the stack is empty.
    pub fn restore(&mut self) -> bool {
        if let Some(prev) = self.clip_stack.pop() {
            self.clip = prev;
            true
        } else {
            false
        }
    }

    /// Intersects the current clip rectangle with `rect`.
    /// Returns `true` if the resulting clip rectangle is non-empty.
    pub fn clip_rect(&mut self, rect: Rect) -> bool {
        self.clip = intersect_rects(self.clip, rect);
        self.clip.width > 0 && self.clip.height > 0
    }

    /// Fills the active clip region with `color` using Porter-Duff `SrcOver` blending.
    pub fn draw_color(&mut self, color: BgraColor) {
        if color.a == 0 || self.clip.width == 0 || self.clip.height == 0 {
            return;
        }
        let x0 = self.clip.x;
        let y0 = self.clip.y;
        let x1 = self.clip.x + self.clip.width as i32;
        let y1 = self.clip.y + self.clip.height as i32;
        for y in y0..y1 {
            for x in x0..x1 {
                self.blend_pixel_unchecked_in_clip(x as u32, y as u32, color);
            }
        }
    }

    /// Draws an axis-aligned rectangle (filled or inner-stroked) clipped to the active clip rect.
    pub fn draw_rect(&mut self, rect: Rect, paint: Paint) {
        if rect.width == 0
            || rect.height == 0
            || paint.color.a == 0
            || self.clip.width == 0
            || self.clip.height == 0
        {
            return;
        }
        match paint.style {
            PaintStyle::Fill => self.fill_clipped_rect(rect, paint.color),
            PaintStyle::Stroke { width_px } => {
                if width_px == 0 {
                    return;
                }
                let stroke_x = width_px.min(rect.width);
                let stroke_y = width_px.min(rect.height);
                // If stroke covers the entire rect, fill once to avoid double-blending.
                if stroke_x.saturating_mul(2) >= rect.width
                    || stroke_y.saturating_mul(2) >= rect.height
                {
                    self.fill_clipped_rect(rect, paint.color);
                    return;
                }
                // Four disjoint edge strips so translucent strokes never double-blend corners.
                // Top edge
                self.fill_clipped_rect(
                    Rect {
                        x: rect.x,
                        y: rect.y,
                        width: rect.width,
                        height: stroke_y,
                    },
                    paint.color,
                );
                // Bottom edge
                self.fill_clipped_rect(
                    Rect {
                        x: rect.x,
                        y: rect.y + (rect.height - stroke_y) as i32,
                        width: rect.width,
                        height: stroke_y,
                    },
                    paint.color,
                );
                let middle_y = rect.y + stroke_y as i32;
                let middle_h = rect.height - stroke_y * 2;
                // Left edge (between top and bottom)
                self.fill_clipped_rect(
                    Rect {
                        x: rect.x,
                        y: middle_y,
                        width: stroke_x,
                        height: middle_h,
                    },
                    paint.color,
                );
                // Right edge (between top and bottom)
                self.fill_clipped_rect(
                    Rect {
                        x: rect.x + (rect.width - stroke_x) as i32,
                        y: middle_y,
                        width: stroke_x,
                        height: middle_h,
                    },
                    paint.color,
                );
            }
        }
    }

    /// Draws a rounded rectangle with corner radii `(rx, ry)` in pixels.
    pub fn draw_round_rect(&mut self, rect: Rect, rx: u32, ry: u32, paint: Paint) {
        if rect.width == 0
            || rect.height == 0
            || paint.color.a == 0
            || self.clip.width == 0
            || self.clip.height == 0
        {
            return;
        }
        let rx = rx.min(rect.width / 2);
        let ry = ry.min(rect.height / 2);
        if rx == 0 || ry == 0 {
            self.draw_rect(rect, paint);
            return;
        }

        let bounds = intersect_rects(rect, self.clip);
        if bounds.width == 0 || bounds.height == 0 {
            return;
        }

        let x0 = bounds.x;
        let y0 = bounds.y;
        let x1 = bounds.x + bounds.width as i32;
        let y1 = bounds.y + bounds.height as i32;

        match paint.style {
            PaintStyle::Fill => {
                for py in y0..y1 {
                    for px in x0..x1 {
                        if point_in_round_rect(px as f64 + 0.5, py as f64 + 0.5, rect, rx, ry) {
                            self.blend_pixel_unchecked_in_clip(px as u32, py as u32, paint.color);
                        }
                    }
                }
            }
            PaintStyle::Stroke { width_px } => {
                if width_px == 0 {
                    return;
                }
                let has_inner = rect.width > width_px.saturating_mul(2)
                    && rect.height > width_px.saturating_mul(2);
                let inner_rect = if has_inner {
                    Some((
                        Rect {
                            x: rect.x + width_px as i32,
                            y: rect.y + width_px as i32,
                            width: rect.width - width_px * 2,
                            height: rect.height - width_px * 2,
                        },
                        rx.saturating_sub(width_px),
                        ry.saturating_sub(width_px),
                    ))
                } else {
                    None
                };

                for py in y0..y1 {
                    for px in x0..x1 {
                        let fx = px as f64 + 0.5;
                        let fy = py as f64 + 0.5;
                        if !point_in_round_rect(fx, fy, rect, rx, ry) {
                            continue;
                        }
                        if let Some((ir, irx, iry)) = inner_rect {
                            if point_in_round_rect(fx, fy, ir, irx, iry) {
                                continue;
                            }
                        }
                        self.blend_pixel_unchecked_in_clip(px as u32, py as u32, paint.color);
                    }
                }
            }
        }
    }

    /// Draws a crisp filled or stroked circle centered at `(cx, cy)` with the given `radius`.
    pub fn draw_circle(&mut self, cx: i32, cy: i32, radius: u32, paint: Paint) {
        if radius == 0 || paint.color.a == 0 || self.clip.width == 0 || self.clip.height == 0 {
            return;
        }
        let r = radius as i64;
        let bbox_x0 = (cx as i64 - r).max(self.clip.x as i64);
        let bbox_y0 = (cy as i64 - r).max(self.clip.y as i64);
        let bbox_x1 = (cx as i64 + r + 1).min(self.clip.x as i64 + self.clip.width as i64);
        let bbox_y1 = (cy as i64 + r + 1).min(self.clip.y as i64 + self.clip.height as i64);
        if bbox_x1 <= bbox_x0 || bbox_y1 <= bbox_y0 {
            return;
        }

        let outer_sq = r * r;
        match paint.style {
            PaintStyle::Fill => {
                for py in bbox_y0..bbox_y1 {
                    let dy = py - cy as i64;
                    let dy_sq = dy * dy;
                    for px in bbox_x0..bbox_x1 {
                        let dx = px - cx as i64;
                        if dx * dx + dy_sq <= outer_sq {
                            self.blend_pixel_unchecked_in_clip(px as u32, py as u32, paint.color);
                        }
                    }
                }
            }
            PaintStyle::Stroke { width_px } => {
                if width_px == 0 {
                    return;
                }
                let inner_r = radius.saturating_sub(width_px) as i64;
                let check_inner = width_px < radius;
                let inner_sq = inner_r * inner_r;
                for py in bbox_y0..bbox_y1 {
                    let dy = py - cy as i64;
                    let dy_sq = dy * dy;
                    for px in bbox_x0..bbox_x1 {
                        let dx = px - cx as i64;
                        let dist_sq = dx * dx + dy_sq;
                        if dist_sq <= outer_sq && (!check_inner || dist_sq > inner_sq) {
                            self.blend_pixel_unchecked_in_clip(px as u32, py as u32, paint.color);
                        }
                    }
                }
            }
        }
    }

    /// Draws a line segment from `(x0, y0)` to `(x1, y1)` using Bresenham's algorithm for 1px lines
    /// and exact segment-distance rasterization for thicker strokes (preventing double-blending).
    pub fn draw_line(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, paint: Paint) {
        let width_px = match paint.style {
            PaintStyle::Fill => 1,
            PaintStyle::Stroke { width_px } => width_px,
        };
        if width_px == 0 || paint.color.a == 0 || self.clip.width == 0 || self.clip.height == 0 {
            return;
        }

        if width_px == 1 {
            let mut x = x0 as i64;
            let mut y = y0 as i64;
            let tx = x1 as i64;
            let ty = y1 as i64;
            let dx = (tx - x).abs();
            let sx = if x < tx { 1 } else { -1 };
            let dy = -(ty - y).abs();
            let sy = if y < ty { 1 } else { -1 };
            let mut err = dx + dy;

            loop {
                if x >= i32::MIN as i64
                    && x <= i32::MAX as i64
                    && y >= i32::MIN as i64
                    && y <= i32::MAX as i64
                {
                    self.blend_pixel(x as i32, y as i32, paint.color);
                }
                if x == tx && y == ty {
                    break;
                }
                let e2 = 2 * err;
                if e2 >= dy {
                    err += dy;
                    x += sx;
                }
                if e2 <= dx {
                    err += dx;
                    y += sy;
                }
            }
            return;
        }

        let half_w = width_px as f64 * 0.5;
        let pad = half_w.ceil() as i64;
        let min_x = (x0 as i64).min(x1 as i64) - pad;
        let max_x = (x0 as i64).max(x1 as i64) + pad + 1;
        let min_y = (y0 as i64).min(y1 as i64) - pad;
        let max_y = (y0 as i64).max(y1 as i64) + pad + 1;

        let bx0 = min_x.max(self.clip.x as i64);
        let by0 = min_y.max(self.clip.y as i64);
        let bx1 = max_x.min(self.clip.x as i64 + self.clip.width as i64);
        let by1 = max_y.min(self.clip.y as i64 + self.clip.height as i64);
        if bx1 <= bx0 || by1 <= by0 {
            return;
        }

        let half_w_sq = half_w * half_w;
        let ax = x0 as f64;
        let ay = y0 as f64;
        let abx = x1 as f64 - ax;
        let aby = y1 as f64 - ay;
        let ab_len_sq = abx * abx + aby * aby;

        for py in by0..by1 {
            for px in bx0..bx1 {
                let apx = px as f64 - ax;
                let apy = py as f64 - ay;
                let dist_sq = if ab_len_sq <= 0.0 {
                    apx * apx + apy * apy
                } else {
                    let t = ((apx * abx + apy * aby) / ab_len_sq).clamp(0.0, 1.0);
                    let cx = ax + t * abx;
                    let cy = ay + t * aby;
                    let dx = px as f64 - cx;
                    let dy = py as f64 - cy;
                    dx * dx + dy * dy
                };
                if dist_sq <= half_w_sq {
                    self.blend_pixel_unchecked_in_clip(px as u32, py as u32, paint.color);
                }
            }
        }
    }

    /// Renders ASCII text using the built-in 5x7 bitmap font (6px horizontal advance per glyph),
    /// respecting the active clip rectangle and paint alpha.
    pub fn draw_text(&mut self, start_x: i32, start_y: i32, text: &str, paint: Paint) {
        if paint.color.a == 0 || self.clip.width == 0 || self.clip.height == 0 {
            return;
        }
        let mut pen_x = start_x as i64;
        for ch in text.chars() {
            let rows = glyph_5x7(ch);
            for (ry, &bits) in rows.iter().enumerate() {
                for rx in 0..5 {
                    if (bits >> (4 - rx)) & 1 != 0 {
                        let px = pen_x + rx as i64;
                        let py = start_y as i64 + ry as i64;
                        if px >= i32::MIN as i64
                            && px <= i32::MAX as i64
                            && py >= i32::MIN as i64
                            && py <= i32::MAX as i64
                        {
                            self.blend_pixel(px as i32, py as i32, paint.color);
                        }
                    }
                }
            }
            pen_x += 6;
        }
    }

    /// Clones the framebuffer into a `BgraImage`. Returns `None` for zero-sized canvases.
    pub fn to_bgra_image(&self) -> Option<BgraImage> {
        BgraImage::from_tight_bgra(self.width, self.height, self.pixels.clone())
    }

    /// Consumes the canvas and converts its framebuffer into a `BgraImage`.
    /// Returns `None` for zero-sized canvases.
    pub fn into_bgra_image(self) -> Option<BgraImage> {
        BgraImage::from_tight_bgra(self.width, self.height, self.pixels)
    }

    fn fill_clipped_rect(&mut self, rect: Rect, color: BgraColor) {
        let clipped = intersect_rects(rect, self.clip);
        if clipped.width == 0 || clipped.height == 0 {
            return;
        }
        let x0 = clipped.x as u32;
        let y0 = clipped.y as u32;
        let x1 = x0 + clipped.width;
        let y1 = y0 + clipped.height;
        for y in y0..y1 {
            for x in x0..x1 {
                self.blend_pixel_unchecked_in_clip(x, y, color);
            }
        }
    }

    fn blend_pixel(&mut self, x: i32, y: i32, color: BgraColor) {
        if color.a == 0 || self.clip.width == 0 || self.clip.height == 0 {
            return;
        }
        let x64 = x as i64;
        let y64 = y as i64;
        let clip_x0 = self.clip.x as i64;
        let clip_y0 = self.clip.y as i64;
        let clip_x1 = clip_x0 + self.clip.width as i64;
        let clip_y1 = clip_y0 + self.clip.height as i64;
        if x64 < clip_x0 || y64 < clip_y0 || x64 >= clip_x1 || y64 >= clip_y1 {
            return;
        }
        self.blend_pixel_unchecked_in_clip(x as u32, y as u32, color);
    }

    #[inline]
    fn blend_pixel_unchecked_in_clip(&mut self, x: u32, y: u32, color: BgraColor) {
        let idx = ((y as usize) * (self.width as usize) + (x as usize)) * 4;
        if color.a == 255 {
            self.pixels[idx] = color.b;
            self.pixels[idx + 1] = color.g;
            self.pixels[idx + 2] = color.r;
            self.pixels[idx + 3] = 255;
            return;
        }
        let sa = color.a as u32;
        let da = self.pixels[idx + 3] as u32;
        let inv_sa = 255 - sa;
        let out_a = sa + (da * inv_sa + 127) / 255;
        if out_a == 0 {
            self.pixels[idx] = 0;
            self.pixels[idx + 1] = 0;
            self.pixels[idx + 2] = 0;
            self.pixels[idx + 3] = 0;
            return;
        }
        let den = out_a * 255;
        let half = den / 2;
        let dst_b = self.pixels[idx] as u32;
        let dst_g = self.pixels[idx + 1] as u32;
        let dst_r = self.pixels[idx + 2] as u32;

        let out_b = (color.b as u32 * sa * 255 + dst_b * da * inv_sa + half) / den;
        let out_g = (color.g as u32 * sa * 255 + dst_g * da * inv_sa + half) / den;
        let out_r = (color.r as u32 * sa * 255 + dst_r * da * inv_sa + half) / den;

        self.pixels[idx] = out_b.min(255) as u8;
        self.pixels[idx + 1] = out_g.min(255) as u8;
        self.pixels[idx + 2] = out_r.min(255) as u8;
        self.pixels[idx + 3] = out_a.min(255) as u8;
    }
}

fn intersect_rects(a: Rect, b: Rect) -> Rect {
    let x0 = (a.x as i64).max(b.x as i64);
    let y0 = (a.y as i64).max(b.y as i64);
    let x1 = (a.x as i64 + a.width as i64).min(b.x as i64 + b.width as i64);
    let y1 = (a.y as i64 + a.height as i64).min(b.y as i64 + b.height as i64);
    if x1 <= x0 || y1 <= y0 {
        Rect {
            x: x0.clamp(i32::MIN as i64, i32::MAX as i64) as i32,
            y: y0.clamp(i32::MIN as i64, i32::MAX as i64) as i32,
            width: 0,
            height: 0,
        }
    } else {
        Rect {
            x: x0 as i32,
            y: y0 as i32,
            width: (x1 - x0) as u32,
            height: (y1 - y0) as u32,
        }
    }
}

fn point_in_round_rect(px: f64, py: f64, rect: Rect, rx: u32, ry: u32) -> bool {
    let left = rect.x as f64;
    let top = rect.y as f64;
    let right = left + rect.width as f64;
    let bottom = top + rect.height as f64;
    if px < left || px > right || py < top || py > bottom {
        return false;
    }
    if rx == 0 || ry == 0 {
        return true;
    }
    let frx = rx as f64;
    let fry = ry as f64;
    let inner_left = left + frx;
    let inner_right = right - frx;
    let inner_top = top + fry;
    let inner_bottom = bottom - fry;

    let dx = if px < inner_left {
        inner_left - px
    } else if px > inner_right {
        px - inner_right
    } else {
        0.0
    };
    let dy = if py < inner_top {
        inner_top - py
    } else if py > inner_bottom {
        py - inner_bottom
    } else {
        0.0
    };
    if dx == 0.0 || dy == 0.0 {
        return true;
    }
    let nx = dx / frx;
    let ny = dy / fry;
    nx * nx + ny * ny <= 1.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draws_filled_and_stroked_rectangles_at_exact_coordinates() {
        let mut canvas = Canvas::new(32, 32);
        let bg = BgraColor::rgba(10, 20, 30, 255);
        let fill_color = BgraColor::rgba(200, 16, 46, 255);
        let stroke_color = BgraColor::rgba(255, 255, 255, 255);

        canvas.draw_color(bg);
        canvas.draw_rect(
            Rect {
                x: 4,
                y: 5,
                width: 10,
                height: 8,
            },
            Paint::fill(fill_color),
        );
        // Inside filled rect
        assert_eq!(canvas.pixel_at(4, 5), Some(fill_color));
        assert_eq!(canvas.pixel_at(13, 12), Some(fill_color));
        // Outside filled rect
        assert_eq!(canvas.pixel_at(3, 5), Some(bg));
        assert_eq!(canvas.pixel_at(14, 12), Some(bg));
        assert_eq!(canvas.pixel_at(4, 13), Some(bg));

        // Stroked rect with 2px border
        canvas.draw_rect(
            Rect {
                x: 16,
                y: 16,
                width: 12,
                height: 10,
            },
            Paint::stroke(stroke_color, 2),
        );
        // Border pixels
        assert_eq!(canvas.pixel_at(16, 16), Some(stroke_color));
        assert_eq!(canvas.pixel_at(17, 17), Some(stroke_color));
        assert_eq!(canvas.pixel_at(27, 25), Some(stroke_color));
        assert_eq!(canvas.pixel_at(26, 24), Some(stroke_color));
        // Interior remains untouched background
        assert_eq!(canvas.pixel_at(18, 18), Some(bg));
        assert_eq!(canvas.pixel_at(25, 23), Some(bg));
        // Outside remains background
        assert_eq!(canvas.pixel_at(15, 16), Some(bg));
        assert_eq!(canvas.pixel_at(28, 25), Some(bg));
    }

    #[test]
    fn draws_filled_and_stroked_round_rects() {
        let mut canvas = Canvas::new(40, 40);
        let bg = BgraColor::rgba(0, 0, 0, 255);
        let fg = BgraColor::rgba(50, 180, 220, 255);
        canvas.draw_color(bg);

        canvas.draw_round_rect(
            Rect {
                x: 4,
                y: 4,
                width: 24,
                height: 16,
            },
            6,
            6,
            Paint::fill(fg),
        );
        // Extreme corner of bounding box is clipped out by rounding
        assert_eq!(canvas.pixel_at(4, 4), Some(bg));
        assert_eq!(canvas.pixel_at(27, 4), Some(bg));
        assert_eq!(canvas.pixel_at(4, 19), Some(bg));
        assert_eq!(canvas.pixel_at(27, 19), Some(bg));
        // Straight edges and center are filled
        assert_eq!(canvas.pixel_at(16, 4), Some(fg));
        assert_eq!(canvas.pixel_at(16, 12), Some(fg));
        assert_eq!(canvas.pixel_at(4, 12), Some(fg));

        // Stroked round rect
        let ring = BgraColor::rgba(255, 200, 0, 255);
        canvas.draw_color(bg);
        canvas.draw_round_rect(
            Rect {
                x: 4,
                y: 4,
                width: 24,
                height: 20,
            },
            6,
            6,
            Paint::stroke(ring, 2),
        );
        assert_eq!(canvas.pixel_at(4, 4), Some(bg));
        assert_eq!(canvas.pixel_at(16, 4), Some(ring));
        assert_eq!(canvas.pixel_at(16, 5), Some(ring));
        assert_eq!(canvas.pixel_at(16, 12), Some(bg));
    }

    #[test]
    fn draws_filled_and_stroked_circles() {
        let mut canvas = Canvas::new(40, 40);
        let bg = BgraColor::rgba(5, 10, 15, 255);
        let fill_color = BgraColor::rgba(0, 220, 120, 255);
        let ring_color = BgraColor::rgba(240, 80, 40, 255);
        canvas.draw_color(bg);

        // Filled circle centered at (15, 15), radius 8
        canvas.draw_circle(15, 15, 8, Paint::fill(fill_color));
        assert_eq!(canvas.pixel_at(15, 15), Some(fill_color));
        assert_eq!(canvas.pixel_at(23, 15), Some(fill_color));
        assert_eq!(canvas.pixel_at(7, 15), Some(fill_color));
        assert_eq!(canvas.pixel_at(15, 7), Some(fill_color));
        assert_eq!(canvas.pixel_at(15, 23), Some(fill_color));
        // Outside radius
        assert_eq!(canvas.pixel_at(24, 15), Some(bg));
        assert_eq!(canvas.pixel_at(23, 23), Some(bg)); // dx=8, dy=8 -> 128 > 64

        // Stroked circle centered at (28, 28), radius 8, stroke width 2
        canvas.draw_circle(28, 28, 8, Paint::stroke(ring_color, 2));
        // Center is hollow
        assert_eq!(canvas.pixel_at(28, 28), Some(bg));
        assert_eq!(canvas.pixel_at(34, 28), Some(bg)); // dist = 6 <= inner_r (6)
        // Ring pixels at distance 7 and 8
        assert_eq!(canvas.pixel_at(35, 28), Some(ring_color));
        assert_eq!(canvas.pixel_at(36, 28), Some(ring_color));
        assert_eq!(canvas.pixel_at(28, 20), Some(ring_color));
        // Outside ring
        assert_eq!(canvas.pixel_at(37, 28), Some(bg));
    }

    #[test]
    fn draws_diagonal_lines_with_bresenham_and_thick_strokes() {
        let mut canvas = Canvas::new(24, 24);
        let bg = BgraColor::rgba(0, 0, 0, 255);
        let line_color = BgraColor::rgba(255, 255, 0, 255);
        canvas.draw_color(bg);

        // 45-degree diagonal from (2, 2) to (10, 10)
        canvas.draw_line(2, 2, 10, 10, Paint::stroke(line_color, 1));
        for i in 2..=10 {
            assert_eq!(canvas.pixel_at(i, i), Some(line_color));
        }
        assert_eq!(canvas.pixel_at(2, 3), Some(bg));
        assert_eq!(canvas.pixel_at(11, 11), Some(bg));

        // Reverse steep diagonal from (20, 2) to (16, 10)
        let cyan = BgraColor::rgba(0, 255, 255, 255);
        canvas.draw_line(20, 2, 16, 10, Paint::stroke(cyan, 1));
        assert_eq!(canvas.pixel_at(20, 2), Some(cyan));
        assert_eq!(canvas.pixel_at(18, 6), Some(cyan));
        assert_eq!(canvas.pixel_at(16, 10), Some(cyan));

        // Thick horizontal line
        let magenta = BgraColor::rgba(255, 0, 255, 255);
        canvas.draw_line(4, 18, 18, 18, Paint::stroke(magenta, 4));
        assert_eq!(canvas.pixel_at(10, 18), Some(magenta));
        assert_eq!(canvas.pixel_at(10, 16), Some(magenta));
        assert_eq!(canvas.pixel_at(10, 20), Some(magenta));
        assert_eq!(canvas.pixel_at(10, 15), Some(bg));
    }

    #[test]
    fn enforces_clip_rect_with_save_and_restore_stack() {
        let mut canvas = Canvas::new(32, 32);
        let bg = BgraColor::rgba(1, 33, 105, 255);
        let red = BgraColor::rgba(200, 16, 46, 255);
        let green = BgraColor::rgba(20, 200, 80, 255);
        canvas.draw_color(bg);

        assert_eq!(canvas.save(), 1);
        assert!(canvas.clip_rect(Rect {
            x: 8,
            y: 8,
            width: 10,
            height: 10,
        }));
        // Drawing across the whole canvas must only affect [8..18, 8..18)
        canvas.draw_rect(
            Rect {
                x: 0,
                y: 0,
                width: 32,
                height: 32,
            },
            Paint::fill(red),
        );
        assert_eq!(canvas.pixel_at(7, 8), Some(bg));
        assert_eq!(canvas.pixel_at(8, 8), Some(red));
        assert_eq!(canvas.pixel_at(17, 17), Some(red));
        assert_eq!(canvas.pixel_at(18, 17), Some(bg));

        // Nested clip intersects with parent clip -> [12..18, 12..18)
        assert_eq!(canvas.save(), 2);
        assert!(canvas.clip_rect(Rect {
            x: 12,
            y: 12,
            width: 16,
            height: 16,
        }));
        assert_eq!(
            canvas.clip_bounds(),
            Rect {
                x: 12,
                y: 12,
                width: 6,
                height: 6,
            }
        );
        canvas.draw_color(green);
        assert_eq!(canvas.pixel_at(11, 12), Some(red));
        assert_eq!(canvas.pixel_at(12, 12), Some(green));
        assert_eq!(canvas.pixel_at(17, 17), Some(green));
        assert_eq!(canvas.pixel_at(18, 18), Some(bg));

        // Restore inner clip, then outer clip
        assert!(canvas.restore());
        assert_eq!(
            canvas.clip_bounds(),
            Rect {
                x: 8,
                y: 8,
                width: 10,
                height: 10,
            }
        );
        assert!(canvas.restore());
        assert_eq!(
            canvas.clip_bounds(),
            Rect {
                x: 0,
                y: 0,
                width: 32,
                height: 32,
            }
        );
        assert!(!canvas.restore());
    }

    #[test]
    fn composites_translucent_colors_with_src_over_without_corner_double_blending() {
        let mut canvas = Canvas::new(20, 20);
        // Opaque red background
        canvas.draw_color(BgraColor::rgba(200, 0, 0, 255));
        // Semi-transparent green (~50% alpha) over red
        canvas.draw_rect(
            Rect {
                x: 2,
                y: 2,
                width: 10,
                height: 10,
            },
            Paint::fill(BgraColor::rgba(0, 200, 0, 128)),
        );
        let blended = canvas.pixel_at(5, 5).unwrap();
        assert_eq!(blended.a, 255);
        assert_eq!(blended.r, 100);
        assert_eq!(blended.g, 100);
        assert_eq!(blended.b, 0);

        // Translucent stroke must have identical pixel value on corners and edges (no double-blend)
        let mut stroke_canvas = Canvas::new(20, 20);
        stroke_canvas.draw_color(BgraColor::rgba(0, 0, 0, 255));
        stroke_canvas.draw_rect(
            Rect {
                x: 2,
                y: 2,
                width: 12,
                height: 12,
            },
            Paint::stroke(BgraColor::rgba(200, 100, 50, 128), 2),
        );
        let corner = stroke_canvas.pixel_at(2, 2).unwrap();
        let top_edge = stroke_canvas.pixel_at(7, 2).unwrap();
        let left_edge = stroke_canvas.pixel_at(2, 7).unwrap();
        assert_eq!(corner, top_edge);
        assert_eq!(corner, left_edge);
        assert_eq!(corner.r, 100);
        assert_eq!(corner.g, 50);
        assert_eq!(corner.b, 25);
    }

    #[test]
    fn renders_bitmap_text_and_converts_to_bgra_image() {
        let mut canvas = Canvas::new(32, 16);
        let bg = BgraColor::rgba(1, 33, 105, 255);
        let fg = BgraColor::rgba(255, 255, 255, 255);
        canvas.draw_color(bg);
        canvas.draw_text(2, 3, "HI", Paint::fill(fg));

        // 'H' has vertical bars at rx=0 and rx=4 across ry=0..7, crossbar at ry=3
        assert_eq!(canvas.pixel_at(2, 3), Some(fg));
        assert_eq!(canvas.pixel_at(6, 3), Some(fg));
        assert_eq!(canvas.pixel_at(4, 3), Some(bg));
        assert_eq!(canvas.pixel_at(4, 6), Some(fg));
        // 'I' starts at x = 2 + 6 = 8, top bar bits 0x0E => rx=1,2,3 lit
        assert_eq!(canvas.pixel_at(8, 3), Some(bg));
        assert_eq!(canvas.pixel_at(9, 3), Some(fg));
        assert_eq!(canvas.pixel_at(10, 3), Some(fg));
        assert_eq!(canvas.pixel_at(11, 3), Some(fg));

        let img_clone = canvas.to_bgra_image().expect("valid BgraImage");
        let img_owned = canvas.into_bgra_image().expect("valid BgraImage");
        assert_eq!(img_clone, img_owned);
        assert_eq!(img_owned.width, 32);
        assert_eq!(img_owned.height, 16);
        assert_eq!(img_owned.pixel_at(0, 0), Some([105, 33, 1, 255]));
        assert_eq!(img_owned.pixel_at(2, 3), Some([255, 255, 255, 255]));
    }
}
