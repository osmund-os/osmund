//! From a raw frame to a picture: black level, white balance, colour for every pixel, tone.

use crate::raw::{Bayer, Raw};

/// Interleaved 8-bit RGB.
#[derive(Clone, Debug)]
pub struct Picture {
    pub width: usize,
    pub height: usize,
    pub rgb: Vec<u8>,
}

#[derive(Clone, Copy, Debug)]
pub struct Look {
    /// What the sensor reads in the dark, of 1023
    pub black: u16,
    /// Red and blue gains against green; None works them out from the frame
    pub balance: Option<(f32, f32)>,
    /// Extra brightness; None works it out from the frame
    pub gain: Option<f32>,
    /// How much brighter the corners are made (0.0 leaves them)
    pub corners: f32,
    /// Clockwise quarter turns
    pub turns: u8,
}

impl Default for Look {
    fn default() -> Self {
        Self {
            black: 64,
            balance: None,
            gain: None,
            corners: 0.0,
            turns: 0,
        }
    }
}

/// What a frame looks like, for the exposure and the balance.
#[derive(Clone, Copy, Debug)]
pub struct Meter {
    /// Average green, 0 to 1
    pub mean: f32,
    /// The brightest one in two hundred, 0 to 1
    pub bright: f32,
    /// Share of cells with a sample at the top of its range
    pub clipped: f32,
    pub red_gain: f32,
    pub blue_gain: f32,
}

const WHITE: f32 = 1023.0;
/// Turns sensor colours into screen colours. Each row adds up to 1, so grey stays grey. Ours, by
/// eye: a real calibration needs a colour chart and the finished phone.
pub(crate) const COLOUR: [[f32; 3]; 3] = [
    [1.50, -0.38, -0.12],
    [-0.20, 1.42, -0.22],
    [-0.03, -0.47, 1.50],
];

fn cell(raw: &Raw, x: usize, y: usize) -> (u16, u16, u16, u16) {
    let (rx, ry) = raw.bayer.red();
    let at = |cx: usize, cy: usize| raw.data[(y + cy) * raw.width + x + cx];
    (
        at(rx, ry),
        at(1 - rx, ry),
        at(rx, 1 - ry),
        at(1 - rx, 1 - ry),
    )
}

/// Looks at one 2x2 cell in every 8x8 block.
pub fn meter(raw: &Raw, black: u16) -> Meter {
    let span = WHITE - f32::from(black);
    let level = |v: u16| (f32::from(v.saturating_sub(black)) / span).min(1.0);
    let mut hist = [0u32; 256];
    let (mut n, mut sum, mut clipped) = (0u32, 0.0f64, 0u32);
    let (mut sr, mut sg, mut sb) = (0.0f64, 0.0f64, 0.0f64);
    for y in (0..raw.height - 1).step_by(8) {
        for x in (0..raw.width - 1).step_by(8) {
            let (r, g1, g2, b) = cell(raw, x, y);
            let (r, g, b) = (level(r), (level(g1) + level(g2)) / 2.0, level(b));
            n += 1;
            sum += f64::from(g);
            hist[(g * 255.0) as usize] += 1;
            if r.max(g).max(b) > 0.97 {
                clipped += 1;
            } else if g > 0.01 && (0.2..2.2).contains(&(r / g)) && (0.2..2.2).contains(&(b / g)) {
                sr += f64::from(r);
                sg += f64::from(g);
                sb += f64::from(b);
            }
        }
    }
    let n = n.max(1);
    let mut left = n / 200;
    let mut top = 255;
    while top > 0 && hist[top] <= left {
        left -= hist[top];
        top -= 1;
    }
    let ratio = |s: f64| {
        if s > 0.0 {
            ((sg / s) as f32).clamp(0.5, 4.0)
        } else {
            1.0
        }
    };
    Meter {
        mean: (sum / f64::from(n)) as f32,
        bright: top as f32 / 255.0,
        clipped: clipped as f32 / n as f32,
        red_gain: ratio(sr),
        blue_gain: ratio(sb),
    }
}

/// The straight-line numbers a frame is developed with.
pub(crate) struct Recipe {
    pub black: f32,
    pub scale: f32,
    pub gains: [f32; 3],
    pub corners: f32,
    pub tone: &'static [u8; 4096],
}

/// From straight-line light to what a screen wants.
fn tone() -> &'static [u8; 4096] {
    static TONE: std::sync::OnceLock<[u8; 4096]> = std::sync::OnceLock::new();
    TONE.get_or_init(|| {
        std::array::from_fn(|i| {
            let v = i as f32 / 4095.0;
            let v = if v <= 0.003_130_8 {
                v * 12.92
            } else {
                1.055 * v.powf(1.0 / 2.4) - 0.055
            };
            // A little contrast around the middle
            let v = v + 0.10 * (v - 0.5) * (1.0 - (2.0 * v - 1.0).powi(2));
            (v * 255.0 + 0.5) as u8
        })
    })
}

impl Recipe {
    pub fn new(m: &Meter, look: &Look) -> Self {
        let (r, b) = look.balance.unwrap_or((m.red_gain, m.blue_gain));
        // Every gain at least 1, so a sample at the top of its range comes out white, not tinted
        let low = r.min(b).min(1.0);
        let lift = look.gain.unwrap_or_else(|| {
            let want = 0.18 / m.mean.max(0.004);
            let room = 0.95 / m.bright.max(0.02);
            want.min(room.max(1.0)).clamp(1.0, 6.0)
        });
        Self {
            black: f32::from(look.black),
            scale: 1.0 / (WHITE - f32::from(look.black)),
            gains: [r / low * lift, lift / low, b / low * lift],
            corners: look.corners,
            tone: tone(),
        }
    }

    pub fn shade(&self, x: usize, y: usize, w: usize, h: usize) -> f32 {
        if self.corners == 0.0 {
            return 1.0;
        }
        let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
        let d = ((x as f32 - cx).powi(2) + (y as f32 - cy).powi(2)) / (cx * cx + cy * cy);
        1.0 + self.corners * d
    }

    fn finish(&self, linear: [f32; 3], shade: f32) -> [u8; 3] {
        let mut c = [0.0f32; 3];
        for i in 0..3 {
            c[i] = (linear[i] * self.gains[i] * shade).clamp(0.0, 1.0);
        }
        let mut out = [0u8; 3];
        for i in 0..3 {
            let v = COLOUR[i][0] * c[0] + COLOUR[i][1] * c[1] + COLOUR[i][2] * c[2];
            out[i] = self.tone[(v.clamp(0.0, 1.0) * 4095.0) as usize];
        }
        out
    }
}

/// Splits the rows of `out` between the processor's cores.
fn rows(out: &mut [u8], line: usize, work: impl Fn(usize, &mut [u8]) + Sync) {
    let height = out.len() / line;
    let cores = std::thread::available_parallelism()
        .map_or(1, usize::from)
        .min(8);
    let each = height.div_ceil(cores).max(1);
    std::thread::scope(|s| {
        for (part, chunk) in out.chunks_mut(each * line).enumerate() {
            let work = &work;
            s.spawn(move || {
                for (i, row) in chunk.chunks_exact_mut(line).enumerate() {
                    work(part * each + i, row);
                }
            });
        }
    });
}

/// Full size, a colour for every pixel.
pub fn develop(raw: &Raw, look: &Look) -> Picture {
    let recipe = Recipe::new(&meter(raw, look.black), look);
    let (w, h) = (raw.width, raw.height);
    let (rx, ry) = raw.bayer.red();
    let level = |x: isize, y: isize| {
        // Mirrored at the edges, which keeps the colour pattern
        let mirror = |v: isize, n: usize| {
            let n = n as isize;
            (if v < 0 {
                -v
            } else if v >= n {
                2 * n - 2 - v
            } else {
                v
            }) as usize
        };
        let v = raw.data[mirror(y, h) * w + mirror(x, w)];
        (f32::from(v) - recipe.black).max(0.0) * recipe.scale
    };
    // Green first, following whichever direction changes least
    let green = |x: isize, y: isize| {
        if (x as usize % 2 == rx) != (y as usize % 2 == ry) {
            return level(x, y);
        }
        let here = level(x, y);
        let (l, r, u, d) = (
            level(x - 1, y),
            level(x + 1, y),
            level(x, y - 1),
            level(x, y + 1),
        );
        let across = 2.0 * here - level(x - 2, y) - level(x + 2, y);
        let down = 2.0 * here - level(x, y - 2) - level(x, y + 2);
        let (gx, gy) = ((l - r).abs() + across.abs(), (u - d).abs() + down.abs());
        let (gx2, gy2) = ((l + r) / 2.0, (u + d) / 2.0);
        // The sample's own detail, held to what its neighbours show
        let hold =
            |base: f32, fine: f32, a: f32, b: f32| (base + fine / 4.0).clamp(a.min(b), a.max(b));
        if gx < gy {
            hold(gx2, across, l, r)
        } else if gy < gx {
            hold(gy2, down, u, d)
        } else {
            (gx2 + gy2) / 2.0
        }
    };
    let mut rgb = vec![0u8; w * h * 3];
    rows(&mut rgb, w * 3, |y, row| {
        // Green for this line and the ones next to it
        let pad = 1isize;
        let lines: Vec<Vec<f32>> = (-1..=1)
            .map(|dy| {
                let yy = (y as isize + dy)
                    .unsigned_abs()
                    .min(if y + 1 == h && dy == 1 {
                        h.saturating_sub(2)
                    } else {
                        h - 1
                    });
                (-pad..w as isize + pad)
                    .map(|x| {
                        let xx = if x < 0 {
                            1
                        } else if x >= w as isize {
                            w as isize - 2
                        } else {
                            x
                        };
                        green(xx, yy as isize)
                    })
                    .collect()
            })
            .collect();
        let g_at = |x: isize, dy: isize| lines[(dy + 1) as usize][(x + pad) as usize];
        // Red and blue follow green: fill in the difference, which changes slowly
        let diff = |x: isize, dy: isize| level(x, y as isize + dy) - g_at(x, dy);
        for x in 0..w {
            let xi = x as isize;
            let g = g_at(xi, 0);
            let (on_rx, on_ry) = (x % 2 == rx, y % 2 == ry);
            let cross =
                || (diff(xi - 1, -1) + diff(xi + 1, -1) + diff(xi - 1, 1) + diff(xi + 1, 1)) / 4.0;
            let side = || (diff(xi - 1, 0) + diff(xi + 1, 0)) / 2.0;
            let above = || (diff(xi, -1) + diff(xi, 1)) / 2.0;
            let (r, b) = match (on_rx, on_ry) {
                (true, true) => (level(xi, y as isize), g + cross()),
                (false, false) => (g + cross(), level(xi, y as isize)),
                (false, true) => (g + side(), g + above()),
                (true, false) => (g + above(), g + side()),
            };
            let px = recipe.finish([r.max(0.0), g, b.max(0.0)], recipe.shade(x, y, w, h));
            row[x * 3..x * 3 + 3].copy_from_slice(&px);
        }
    });
    turn(
        Picture {
            width: w,
            height: h,
            rgb,
        },
        look.turns,
    )
}

/// Quick and small, for the live picture and video: one pixel for each `2 * step` square.
pub fn develop_small(raw: &Raw, look: &Look, step: usize) -> Picture {
    let recipe = Recipe::new(&meter(raw, look.black), look);
    let step = step.max(1);
    let (w, h) = (raw.width / (2 * step), raw.height / (2 * step));
    let level = |v: f32| (v - recipe.black).max(0.0) * recipe.scale;
    let mut rgb = vec![0u8; w * h * 3];
    rows(&mut rgb, w * 3, |y, row| {
        for x in 0..w {
            let (mut r, mut g, mut b) = (0u32, 0u32, 0u32);
            for cy in 0..step {
                for cx in 0..step {
                    let (cr, g1, g2, cb) = cell(raw, (x * step + cx) * 2, (y * step + cy) * 2);
                    r += u32::from(cr);
                    g += u32::from(g1) + u32::from(g2);
                    b += u32::from(cb);
                }
            }
            let n = (step * step) as f32;
            let px = recipe.finish(
                [
                    level(r as f32 / n),
                    level(g as f32 / (2.0 * n)),
                    level(b as f32 / n),
                ],
                recipe.shade(x, y, w, h),
            );
            row[x * 3..x * 3 + 3].copy_from_slice(&px);
        }
    });
    turn(
        Picture {
            width: w,
            height: h,
            rgb,
        },
        look.turns,
    )
}

/// Clockwise quarter turns.
pub fn turn(p: Picture, turns: u8) -> Picture {
    let (w, h) = (p.width, p.height);
    let (nw, nh) = if turns % 2 == 1 { (h, w) } else { (w, h) };
    if turns.is_multiple_of(4) {
        return p;
    }
    let mut rgb = vec![0u8; p.rgb.len()];
    rows(&mut rgb, nw * 3, |y, row| {
        for x in 0..nw {
            let (sx, sy) = match turns % 4 {
                1 => (y, h - 1 - x),
                2 => (w - 1 - x, h - 1 - y),
                _ => (w - 1 - y, x),
            };
            let s = (sy * w + sx) * 3;
            row[x * 3..x * 3 + 3].copy_from_slice(&p.rgb[s..s + 3]);
        }
    });
    Picture {
        width: nw,
        height: nh,
        rgb,
    }
}

/// A made-up frame of a scene: what a sensor with these colours would have read. For tests and
/// for trying the camera app without a camera.
pub fn pretend(
    width: usize,
    height: usize,
    bayer: Bayer,
    scene: impl Fn(usize, usize) -> [f32; 3],
) -> Raw {
    let (rx, ry) = bayer.red();
    let mut data = Vec::with_capacity(width * height);
    for y in 0..height {
        for x in 0..width {
            let c = scene(x, y);
            let v = match (x % 2 == rx, y % 2 == ry) {
                (true, true) => c[0],
                (false, false) => c[2],
                _ => c[1],
            };
            data.push((64.0 + v.clamp(0.0, 1.0) * 959.0) as u16);
        }
    }
    Raw {
        width,
        height,
        bayer,
        data,
    }
}
