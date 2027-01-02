//! Computational photography pipelines:
//! - Multi-frame Bayer burst alignment & robust temporal stacking (Night / Low Light & HDR+)
//! - Portrait software depth & bokeh blur around the subject focus point
//! - Electronic Image Stabilisation (EIS) motion estimator & crop smoother

use crate::cores;
use crate::raw::{Part, Raw};

/// Aligns a burst of Bayer `Raw` frames to the first (reference) frame using coarse-to-fine
/// 2D block-matching on green luminance, then performs Huber-weighted temporal stacking to
/// dramatically boost SNR without ghosting moving objects.
///
/// Shifts are restricted to even pixel offsets so the Bayer colour filter pattern is preserved.
pub fn stack_burst(frames: &[Raw], black: u16) -> Raw {
    assert!(
        !frames.is_empty(),
        "stack_burst requires at least one frame"
    );
    if frames.len() == 1 {
        return frames[0].clone();
    }
    let base = &frames[0];
    let (w, h) = (base.width, base.height);
    let base_luma = bayer_thumb(base, black);
    let tw = w / 8;
    let th = h / 8;

    let mut shifts = Vec::with_capacity(frames.len());
    shifts.push((0i32, 0i32));
    for f in &frames[1..] {
        if f.width != w || f.height != h {
            shifts.push((0, 0));
            continue;
        }
        let fluma = bayer_thumb(f, black);
        let (dx_t, dy_t) = match_shift(&base_luma, &fluma, tw, th, 8);
        // Scale back to raw pixels and snap to even offset to preserve Bayer CFA phase
        let dx = (dx_t * 8) & !1;
        let dy = (dy_t * 8) & !1;
        shifts.push((dx, dy));
    }

    // Robust Huber-weighted temporal average across all aligned frames
    let mut out = vec![0u16; w * h];
    let threads = cores::threads(4);
    const BAND: usize = 32;
    let rows = out.chunks_mut(BAND * w).enumerate();
    cores::share(rows, threads, |(band_idx, band)| {
        let y0 = band_idx * BAND;
        let count = band.len() / w;
        for local_y in 0..count {
            let y = y0 + local_y;
            let row_out = &mut band[local_y * w..(local_y + 1) * w];
            for (x, dst) in row_out.iter_mut().enumerate() {
                let ref_v = f32::from(base.data[y * w + x]);
                let mut sum = ref_v;
                let mut weight = 1.0f32;
                // Noise threshold scales with signal level (shot noise)
                let sigma = 14.0 + (ref_v - f32::from(black)).max(0.0) * 0.08;
                for (f, &(dx, dy)) in frames[1..].iter().zip(&shifts[1..]) {
                    if f.width != w || f.height != h {
                        continue;
                    }
                    let sx = x as i32 - dx;
                    let sy = y as i32 - dy;
                    if sx < 0 || sx >= w as i32 || sy < 0 || sy >= h as i32 {
                        continue;
                    }
                    let v = f32::from(f.data[sy as usize * w + sx as usize]);
                    let diff = (v - ref_v).abs();
                    // Huber/Tukey robust weight rejects moving objects (anti-ghosting)
                    let w_i = if diff <= sigma {
                        1.0
                    } else if diff <= sigma * 3.0 {
                        let t = (diff - sigma) / (sigma * 2.0);
                        (1.0 - t * t).powi(2)
                    } else {
                        0.0
                    };
                    sum += v * w_i;
                    weight += w_i;
                }
                *dst = (sum / weight).round().clamp(0.0, 1023.0) as u16;
            }
        }
    });

    Raw {
        width: w,
        height: h,
        bayer: base.bayer,
        data: out,
    }
}

/// Downsamples the green channel of a Bayer `Raw` frame by 8x for fast alignment.
fn bayer_thumb(raw: &Raw, black: u16) -> Vec<u8> {
    let tw = (raw.width / 8).max(1);
    let th = (raw.height / 8).max(1);
    let (rx, ry) = raw.bayer.red();
    let (gx, gy) = (1 - rx, ry);
    let mut out = vec![0u8; tw * th];
    for y in 0..th {
        let sy = (y * 8 + gy).min(raw.height - 1);
        for x in 0..tw {
            let sx = (x * 8 + gx).min(raw.width - 1);
            let v = raw.data[sy * raw.width + sx].saturating_sub(black);
            out[y * tw + x] = (v >> 2).min(255) as u8;
        }
    }
    out
}

fn match_shift(a: &[u8], b: &[u8], w: usize, h: usize, max_d: i32) -> (i32, i32) {
    if w < 16 || h < 16 {
        return (0, 0);
    }
    let max_d = max_d.min((w as i32 / 4).min(h as i32 / 4));
    let mut best = (0i32, 0i32);
    let mut best_cost = u64::MAX;
    for dy in -max_d..=max_d {
        for dx in -max_d..=max_d {
            let x0 = dx.max(0) as usize;
            let x1 = (w as i32 + dx.min(0)).max(0) as usize;
            let y0 = dy.max(0) as usize;
            let y1 = (h as i32 + dy.min(0)).max(0) as usize;
            let mut sum = 0u64;
            let mut n = 0u64;
            for y in (y0..y1).step_by(2) {
                let by = (y as i32 - dy) as usize;
                for x in (x0..x1).step_by(2) {
                    let bx = (x as i32 - dx) as usize;
                    sum += u64::from(a[y * w + x].abs_diff(b[by * w + bx]));
                    n += 1;
                }
            }
            let cost = (sum << 8).checked_div(n).unwrap_or(u64::MAX);
            if cost < best_cost {
                best_cost = cost;
                best = (dx, dy);
            }
        }
    }
    best
}

/// Applies real software Portrait bokeh blur to an upright BGRX image around `focus` `(0..1, 0..1)`.
/// `f_stop` ranges from `1.4` (strong creamy bokeh) to `16.0` (almost flat focus).
pub fn apply_portrait_bokeh(
    width: usize,
    height: usize,
    pixels: &mut [[u8; 4]],
    focus: (f32, f32),
    f_stop: f32,
) {
    if width < 32 || height < 32 || pixels.len() != width * height {
        return;
    }
    let strength = ((16.0 - f_stop.clamp(1.4, 16.0)) / (16.0 - 1.4)).clamp(0.0, 1.0);
    if strength < 0.05 {
        return;
    }

    // 1. Sample subject colour signature around focus point
    let fx = (focus.0.clamp(0.05, 0.95) * width as f32) as usize;
    let fy = (focus.1.clamp(0.05, 0.95) * height as f32) as usize;
    let sample_r = (width.min(height) / 14).max(4);
    let (mut sr, mut sg, mut sb, mut sn) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
    for y in fy.saturating_sub(sample_r)..(fy + sample_r).min(height) {
        for x in fx.saturating_sub(sample_r)..(fx + sample_r).min(width) {
            let p = pixels[y * width + x];
            sb += f32::from(p[0]);
            sg += f32::from(p[1]);
            sr += f32::from(p[2]);
            sn += 1.0;
        }
    }
    let (sub_b, sub_g, sub_r) = (sb / sn.max(1.0), sg / sn.max(1.0), sr / sn.max(1.0));

    // 2. Build foreground depth/matte map on a 1/4-scale grid for speed, then upsample smoothly
    let mw = (width / 4).max(8);
    let mh = (height / 4).max(8);
    let mut matte = vec![0.0f32; mw * mh];
    let rx = 0.28f32; // portrait width radius
    let ry = 0.36f32; // portrait height radius (taller for head & shoulders)
    for my in 0..mh {
        let ny = (my as f32 + 0.5) / mh as f32;
        let py = (my * 4).min(height - 1);
        for mx in 0..mw {
            let nx = (mx as f32 + 0.5) / mw as f32;
            let px = (mx * 4).min(width - 1);
            let dx = (nx - focus.0) / rx;
            let dy = (ny - focus.1) / ry;
            let radial = (dx * dx + dy * dy).sqrt();

            // Colour affinity to subject region (keeps subject silhouette crisp)
            let p = pixels[py * width + px];
            let cdist = ((f32::from(p[0]) - sub_b).powi(2)
                + (f32::from(p[1]) - sub_g).powi(2)
                + (f32::from(p[2]) - sub_r).powi(2))
            .sqrt()
                / 255.0;
            let colour_keep = (-cdist * cdist * 5.0).exp();

            // Combine radial portrait prior + bilateral colour affinity
            let eff_dist = (radial - colour_keep * 0.42).max(0.0);
            // Smoothstep: 0.0 = sharp foreground, 1.0 = full background blur
            let t = ((eff_dist - 0.55) / 0.85).clamp(0.0, 1.0);
            matte[my * mw + mx] = t * t * (3.0 - 2.0 * t);
        }
    }
    // Smooth the matte so foreground-background transitions have no hard halos
    blur_f32(&mut matte, mw, mh, 3);

    // 3. Build bokeh-blurred copy using 3-pass separable box blur with subtle highlight bloom
    let radius = ((width.min(height) as f32 * 0.022 * strength).round() as usize).clamp(2, 28);
    let mut blurred = pixels.to_vec();
    box_blur_bgrx(&mut blurred, width, height, radius);
    box_blur_bgrx(&mut blurred, width, height, radius);
    box_blur_bgrx(&mut blurred, width, height, (radius / 2).max(1));

    // 4. Composite sharp foreground with blurred background according to depth matte
    for y in 0..height {
        let my = (y * mh / height).min(mh - 1);
        for x in 0..width {
            let mx = (x * mw / width).min(mw - 1);
            let alpha = matte[my * mw + mx] * strength;
            if alpha <= 0.01 {
                continue;
            }
            let i = y * width + x;
            let fg = pixels[i];
            let bg = blurred[i];
            // Subtle specular bokeh lift on very bright background highlights
            let luma = (u32::from(bg[0]) + u32::from(bg[1]) * 2 + u32::from(bg[2])) >> 2;
            let bloom = if luma > 215 { 1.06 } else { 1.0 };
            for c in 0..3 {
                let v = f32::from(fg[c]) * (1.0 - alpha)
                    + (f32::from(bg[c]) * bloom).min(255.0) * alpha;
                pixels[i][c] = v.round().clamp(0.0, 255.0) as u8;
            }
        }
    }
}

/// Fast separable box blur on BGRX pixels (O(1) per pixel using running sum).
fn box_blur_bgrx(pixels: &mut [[u8; 4]], w: usize, h: usize, r: usize) {
    if r == 0 || w < 2 || h < 2 {
        return;
    }
    let mut tmp = vec![[0u8; 4]; w * h];
    let diam = (2 * r + 1) as u32;
    // Horizontal pass
    for y in 0..h {
        let row = &pixels[y * w..(y + 1) * w];
        let dst = &mut tmp[y * w..(y + 1) * w];
        let mut sum = [0u32; 3];
        for k in 0..=r {
            let p = row[0];
            for c in 0..3 {
                sum[c] += u32::from(p[c]);
            }
            let q = row[k.min(w - 1)];
            if k > 0 {
                for c in 0..3 {
                    sum[c] += u32::from(q[c]);
                }
            }
        }
        for (x, pixel) in dst.iter_mut().enumerate().take(w) {
            *pixel = [
                (sum[0] / diam) as u8,
                (sum[1] / diam) as u8,
                (sum[2] / diam) as u8,
                255,
            ];
            let sub_x = x.saturating_sub(r);
            let add_x = (x + r + 1).min(w - 1);
            for c in 0..3 {
                sum[c] = sum[c] + u32::from(row[add_x][c]) - u32::from(row[sub_x][c]);
            }
        }
    }
    // Vertical pass
    for x in 0..w {
        let mut sum = [0u32; 3];
        for k in 0..=r {
            let p = tmp[x];
            for c in 0..3 {
                sum[c] += u32::from(p[c]);
            }
            if k > 0 {
                let q = tmp[k.min(h - 1) * w + x];
                for c in 0..3 {
                    sum[c] += u32::from(q[c]);
                }
            }
        }
        for y in 0..h {
            pixels[y * w + x] = [
                (sum[0] / diam) as u8,
                (sum[1] / diam) as u8,
                (sum[2] / diam) as u8,
                255,
            ];
            let sub_y = y.saturating_sub(r);
            let add_y = (y + r + 1).min(h - 1);
            for c in 0..3 {
                sum[c] =
                    sum[c] + u32::from(tmp[add_y * w + x][c]) - u32::from(tmp[sub_y * w + x][c]);
            }
        }
    }
}

fn blur_f32(buf: &mut [f32], w: usize, h: usize, r: usize) {
    let mut tmp = vec![0.0f32; w * h];
    let diam = (2 * r + 1) as f32;
    for y in 0..h {
        for x in 0..w {
            let mut s = 0.0f32;
            for k in -(r as isize)..=(r as isize) {
                let sx = (x as isize + k).clamp(0, w as isize - 1) as usize;
                s += buf[y * w + sx];
            }
            tmp[y * w + x] = s / diam;
        }
    }
    for y in 0..h {
        for x in 0..w {
            let mut s = 0.0f32;
            for k in -(r as isize)..=(r as isize) {
                let sy = (y as isize + k).clamp(0, h as isize - 1) as usize;
                s += tmp[sy * w + x];
            }
            buf[y * w + x] = s / diam;
        }
    }
}

/// Real-time Electronic Image Stabilisation (EIS) for video recording.
/// Estimates inter-frame motion on a downsampled green channel and applies a damped high-pass
/// crop offset within the stabilisation margin to cancel hand shake.
#[derive(Default)]
pub struct Stabiliser {
    prev: Vec<u8>,
    tw: usize,
    th: usize,
    /// Smoothed camera offset (in raw sensor pixels)
    offset_x: f32,
    offset_y: f32,
}

impl Stabiliser {
    pub fn reset(&mut self) {
        self.prev.clear();
        self.offset_x = 0.0;
        self.offset_y = 0.0;
    }

    /// Updates motion tracking from the current raw frame and shifts `part` within the sensor bounds
    /// (preserving even Bayer alignment).
    pub fn stabilise(&mut self, raw: &Raw, black: u16, mut part: Part) -> Part {
        let thumb = bayer_thumb(raw, black);
        let tw = (raw.width / 8).max(1);
        let th = (raw.height / 8).max(1);

        if self.prev.len() == thumb.len() && self.tw == tw && self.th == th {
            let (dx_t, dy_t) = match_shift(&self.prev, &thumb, tw, th, 4);
            // Compensate high-frequency jitter while gently recentering (damping 0.82)
            self.offset_x = (self.offset_x + dx_t as f32 * 4.0) * 0.82;
            self.offset_y = (self.offset_y + dy_t as f32 * 4.0) * 0.82;
        } else {
            self.offset_x = 0.0;
            self.offset_y = 0.0;
        }
        self.prev = thumb;
        self.tw = tw;
        self.th = th;

        let max_ox = (raw.width.saturating_sub(part.width) / 2) as f32;
        let max_oy = (raw.height.saturating_sub(part.height) / 2) as f32;
        let ox = self.offset_x.clamp(-max_ox, max_ox).round() as isize;
        let oy = self.offset_y.clamp(-max_oy, max_oy).round() as isize;

        let nx =
            (part.x as isize + ox).clamp(0, raw.width.saturating_sub(part.width) as isize) as usize;
        let ny = (part.y as isize + oy).clamp(0, raw.height.saturating_sub(part.height) as isize)
            as usize;
        // Preserve Bayer CFA parity (even coordinates)
        part.x = nx & !1;
        part.y = ny & !1;
        part
    }
}
