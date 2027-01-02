//! Multi-frame horizontal panorama stitcher: tracks horizontal/vertical pan displacement via
//! luminance strip correlation, captures keyframes as the user sweeps, and blends them with
//! smooth feathered overlap seams into a single wide panoramic image.

/// Maximum keyframes kept in memory for a single panorama sweep.
const MAX_KEYFRAMES: usize = 12;
/// Minimum horizontal shift (as a fraction of frame width) before capturing the next keyframe.
const STRIDE_FRAC: f32 = 0.28;
/// Downsampled width used for fast correlation tracking.
const TRACK_W: usize = 120;

#[derive(Clone)]
struct Keyframe {
    width: usize,
    height: usize,
    /// Upright BGRX pixels
    bgrx: Vec<u8>,
    /// Cumulative horizontal offset (pixels in full frame coords) from first keyframe
    offset_x: i32,
    /// Cumulative vertical offset (pixels in full frame coords) from first keyframe
    offset_y: i32,
    /// Downsampled greyscale strip for fast correlation
    thumb: Vec<u8>,
}

#[derive(Clone, Copy, Debug)]
pub struct PanoProgress {
    pub frames: usize,
    /// Normalised sweep progress 0.0 ..= 1.0
    pub progress: f32,
    /// Cumulative horizontal displacement in frame widths
    pub shift_x: f32,
    /// Current vertical drift (-1.0 ..= 1.0, 0 is centred)
    pub drift_y: f32,
    /// True once MAX_KEYFRAMES is reached and the sweep should finish automatically
    pub full: bool,
}

pub struct Panorama {
    keyframes: Vec<Keyframe>,
    /// Total horizontal pixels swept so far
    total_dx: i32,
    /// Total vertical drift in pixels
    total_dy: i32,
    /// Direction locked after first significant movement (+1 right, -1 left, 0 undecided)
    direction: i32,
}

impl Default for Panorama {
    fn default() -> Self {
        Self::new()
    }
}

impl Panorama {
    pub fn new() -> Self {
        Self {
            keyframes: Vec::new(),
            total_dx: 0,
            total_dy: 0,
            direction: 0,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.keyframes.is_empty()
    }

    pub fn count(&self) -> usize {
        self.keyframes.len()
    }

    /// Feeds a new upright BGRX live frame during a panorama sweep.
    pub fn push(&mut self, width: usize, height: usize, bgrx: &[u8]) -> PanoProgress {
        let (thumb, tw, th) = downsample_luma(width, height, bgrx, TRACK_W);

        if self.keyframes.is_empty() {
            self.keyframes.push(Keyframe {
                width,
                height,
                bgrx: bgrx.to_vec(),
                offset_x: 0,
                offset_y: 0,
                thumb,
            });
            return PanoProgress {
                frames: 1,
                progress: 1.0 / MAX_KEYFRAMES as f32,
                shift_x: 0.0,
                drift_y: 0.0,
                full: false,
            };
        }

        let last = self.keyframes.last().unwrap();
        let (dx_t, dy_t) = estimate_shift(&last.thumb, &thumb, tw, th);
        let scale_x = width as f32 / tw.max(1) as f32;
        let scale_y = height as f32 / th.max(1) as f32;
        let dx = (dx_t as f32 * scale_x).round() as i32;
        let dy = (dy_t as f32 * scale_y).round() as i32;

        // Lock pan direction once motion exceeds 8% of width
        let min_dir = (width as f32 * 0.08) as i32;
        if self.direction == 0 && dx.abs() >= min_dir {
            self.direction = dx.signum();
        }

        let stride = (width as f32 * STRIDE_FRAC).round() as i32;
        let forward = if self.direction == 0 {
            dx.abs() >= stride
        } else {
            dx * self.direction >= stride
        };

        if forward && self.keyframes.len() < MAX_KEYFRAMES {
            let ox = last.offset_x + dx;
            let oy = last.offset_y + dy;
            self.total_dx = ox;
            self.total_dy = oy;
            self.keyframes.push(Keyframe {
                width,
                height,
                bgrx: bgrx.to_vec(),
                offset_x: ox,
                offset_y: oy,
                thumb,
            });
        }

        let live_x = self.keyframes.last().unwrap().offset_x + dx;
        let live_y = self.keyframes.last().unwrap().offset_y + dy;
        let progress = (self.keyframes.len() as f32 / MAX_KEYFRAMES as f32).clamp(0.0, 1.0);
        PanoProgress {
            frames: self.keyframes.len(),
            progress,
            shift_x: live_x as f32 / width.max(1) as f32,
            drift_y: (live_y as f32 / (height.max(1) as f32 * 0.25)).clamp(-1.0, 1.0),
            full: self.keyframes.len() >= MAX_KEYFRAMES,
        }
    }

    /// Stitches all captured keyframes into one wide BGRX panorama with smooth feathered seams.
    /// Returns `(width, height, bgrx_pixels)`.
    pub fn stitch(self) -> Result<(usize, usize, Vec<[u8; 4]>), String> {
        if self.keyframes.is_empty() {
            return Err("No panorama frames were captured".to_owned());
        }
        if self.keyframes.len() == 1 {
            let kf = &self.keyframes[0];
            let pixels: Vec<[u8; 4]> = kf
                .bgrx
                .as_chunks::<4>()
                .0
                .iter()
                .map(|c| [c[0], c[1], c[2], 255])
                .collect();
            return Ok((kf.width, kf.height, pixels));
        }

        let min_x = self.keyframes.iter().map(|k| k.offset_x).min().unwrap_or(0);
        let max_x = self
            .keyframes
            .iter()
            .map(|k| k.offset_x + k.width as i32)
            .max()
            .unwrap_or(0);
        let min_y = self.keyframes.iter().map(|k| k.offset_y).min().unwrap_or(0);
        let max_y = self
            .keyframes
            .iter()
            .map(|k| k.offset_y + k.height as i32)
            .max()
            .unwrap_or(0);

        let canvas_w = (max_x - min_x).max(1) as usize;
        // Crop vertically to the common overlapping band so there are no jagged black edges
        let common_top = self
            .keyframes
            .iter()
            .map(|k| k.offset_y)
            .max()
            .unwrap_or(min_y);
        let common_bot = self
            .keyframes
            .iter()
            .map(|k| k.offset_y + k.height as i32)
            .min()
            .unwrap_or(max_y);
        let (crop_top, canvas_h) =
            if common_bot - common_top >= (self.keyframes[0].height as i32 / 2) {
                (common_top, (common_bot - common_top) as usize)
            } else {
                (min_y, (max_y - min_y).max(1) as usize)
            };

        // Weighted accumulation buffer for smooth linear feathering across seams
        let total = canvas_w * canvas_h;
        let mut acc_b = vec![0.0f32; total];
        let mut acc_g = vec![0.0f32; total];
        let mut acc_r = vec![0.0f32; total];
        let mut acc_w = vec![0.0f32; total];

        for kf in &self.keyframes {
            let half_w = (kf.width as f32 * 0.5).max(1.0);
            for y in 0..canvas_h {
                let sy = (crop_top + y as i32) - kf.offset_y;
                if sy < 0 || sy >= kf.height as i32 {
                    continue;
                }
                let sy = sy as usize;
                let dst_row = y * canvas_w;
                let src_row = sy * kf.width;
                for sx in 0..kf.width {
                    let dx = (kf.offset_x + sx as i32) - min_x;
                    if dx < 0 || dx >= canvas_w as i32 {
                        continue;
                    }
                    // Triangular feather weight: strongest in the middle of each keyframe, tapering at edges
                    let dist = ((sx as f32 - half_w).abs() / half_w).clamp(0.0, 1.0);
                    let w = (1.0 - dist * 0.92).max(0.05);
                    let di = dst_row + dx as usize;
                    let si = (src_row + sx) * 4;
                    acc_b[di] += f32::from(kf.bgrx[si]) * w;
                    acc_g[di] += f32::from(kf.bgrx[si + 1]) * w;
                    acc_r[di] += f32::from(kf.bgrx[si + 2]) * w;
                    acc_w[di] += w;
                }
            }
        }

        let mut out = vec![[0u8; 4]; total];
        for i in 0..total {
            let w = acc_w[i];
            if w > 0.0 {
                out[i] = [
                    (acc_b[i] / w).round().clamp(0.0, 255.0) as u8,
                    (acc_g[i] / w).round().clamp(0.0, 255.0) as u8,
                    (acc_r[i] / w).round().clamp(0.0, 255.0) as u8,
                    255,
                ];
            } else {
                out[i] = [0, 0, 0, 255];
            }
        }
        Ok((canvas_w, canvas_h, out))
    }
}

fn downsample_luma(
    width: usize,
    height: usize,
    bgrx: &[u8],
    target_w: usize,
) -> (Vec<u8>, usize, usize) {
    let tw = target_w.min(width).max(16);
    let th = (height * tw / width.max(1)).max(16);
    let mut out = vec![0u8; tw * th];
    for y in 0..th {
        let sy = (y * height / th).min(height.saturating_sub(1));
        for x in 0..tw {
            let sx = (x * width / tw).min(width.saturating_sub(1));
            let i = (sy * width + sx) * 4;
            if i + 2 < bgrx.len() {
                let l = (29 * u32::from(bgrx[i])
                    + 150 * u32::from(bgrx[i + 1])
                    + 77 * u32::from(bgrx[i + 2]))
                    >> 8;
                out[y * tw + x] = l as u8;
            }
        }
    }
    (out, tw, th)
}

/// Estimates `(dx, dy)` translation of `curr` relative to `prev` in thumbnail pixels via SAD.
/// Positive `dx` means the camera panned right (scene moved left in `curr`).
pub fn estimate_shift(prev: &[u8], curr: &[u8], w: usize, h: usize) -> (i32, i32) {
    let max_dx = (w as i32 * 45 / 100).max(4);
    let max_dy = (h as i32 * 12 / 100).max(2);
    let mut best = (0i32, 0i32);
    let mut best_cost = u64::MAX;

    // Coarse search (step 2) then fine refinement around best
    for dy in (-max_dy..=max_dy).step_by(2) {
        for dx in (-max_dx..=max_dx).step_by(2) {
            let cost = sad_cost(prev, curr, w, h, dx, dy, 2);
            if cost < best_cost {
                best_cost = cost;
                best = (dx, dy);
            }
        }
    }
    let (cx, cy) = best;
    for dy in (cy - 2).max(-max_dy)..=(cy + 2).min(max_dy) {
        for dx in (cx - 2).max(-max_dx)..=(cx + 2).min(max_dx) {
            let cost = sad_cost(prev, curr, w, h, dx, dy, 1);
            if cost < best_cost {
                best_cost = cost;
                best = (dx, dy);
            }
        }
    }
    best
}

fn sad_cost(prev: &[u8], curr: &[u8], w: usize, h: usize, dx: i32, dy: i32, step: usize) -> u64 {
    let x0 = dx.max(0) as usize;
    let x1 = (w as i32 + dx.min(0)).max(0) as usize;
    let y0 = dy.max(0) as usize;
    let y1 = (h as i32 + dy.min(0)).max(0) as usize;
    if x1 <= x0 + 8 || y1 <= y0 + 8 {
        return u64::MAX;
    }
    let mut sum = 0u64;
    let mut count = 0u64;
    for y in (y0..y1).step_by(step) {
        let cy = (y as i32 - dy) as usize;
        let prow = y * w;
        let crow = cy * w;
        for x in (x0..x1).step_by(step) {
            let cx = (x as i32 - dx) as usize;
            sum += u64::from(prev[prow + x].abs_diff(curr[crow + cx]));
            count += 1;
        }
    }
    (sum << 8).checked_div(count).unwrap_or(u64::MAX)
}
