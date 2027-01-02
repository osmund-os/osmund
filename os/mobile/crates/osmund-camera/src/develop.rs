//! From a raw frame to a picture: black level, white balance, colour for every pixel, tone.

use crate::cores;
use crate::raw::{Bayer, Raw};
use std::borrow::Cow;

/// Interleaved 8-bit RGB.
#[derive(Clone, Debug)]
pub struct Picture {
    pub width: usize,
    pub height: usize,
    pub rgb: Vec<u8>,
}

impl Picture {
    /// Mirrors the picture left-to-right in place (for the front camera's live viewfinder).
    pub fn mirror_horizontal(&mut self) {
        if self.width < 2 {
            return;
        }
        let row_bytes = self.width * 3;
        for row in self.rgb.chunks_exact_mut(row_bytes) {
            let pixels = row.as_chunks_mut::<3>().0;
            pixels.reverse();
        }
    }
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
    /// Shadow lift/crush (-1.0 ..= 1.0, 0.0 neutral)
    pub shadow: f32,
    /// Warmth/white-balance tint (-1.0 cool ..= 1.0 warm, 0.0 neutral)
    pub warmth: f32,
    /// HDR+ highlight roll-off and local shadow recovery
    pub hdr: bool,
}

impl Default for Look {
    fn default() -> Self {
        Self {
            black: 64,
            balance: None,
            gain: None,
            corners: 0.0,
            turns: 0,
            shadow: 0.0,
            warmth: 0.0,
            hdr: false,
        }
    }
}

/// Converts a colour temperature in Kelvin (2500 ..= 10000) to approximate `(red_gain, blue_gain)`
/// multipliers relative to green (1.0), centred around neutral daylight (~5500K).
pub fn kelvin_gains(kelvin: f32) -> (f32, f32) {
    let t = kelvin.clamp(2500.0, 10000.0) / 100.0;
    let r = if t <= 66.0 {
        1.0
    } else {
        (1.292_936 * (t - 60.0).powf(-0.133_205)).clamp(0.4, 2.5)
    };
    let g = if t <= 66.0 {
        (0.390_081 * t.ln() - 0.631_841).clamp(0.3, 2.5)
    } else {
        (1.129_891 * (t - 60.0).powf(-0.075_515)).clamp(0.3, 2.5)
    };
    let b = if t >= 66.0 {
        1.0
    } else if t <= 19.0 {
        0.25
    } else {
        (0.543_207 * (t - 10.0).ln() - 1.196_254).clamp(0.25, 2.5)
    };
    // Invert illuminant colour so a warm tungsten scene (3200K) gets cooler gains and a cool shade
    // scene (7500K) gets warmer gains, normalised to green = 1.0.
    let rg = (g / r.max(0.1)).clamp(0.5, 4.0);
    let bg = (g / b.max(0.1)).clamp(0.5, 4.0);
    (rg, bg)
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

/// Looks at one 2x2 cell in every 8x8 block. The middle counts for more than the edges.
pub fn meter(raw: &Raw, black: u16) -> Meter {
    meter_at(raw, black, None)
}

/// The same, for the spot someone touched: where it is across and down the sensor's picture, 0 to 1. The colours
/// still come from the whole picture, as one thing in it is rarely grey.
pub fn meter_at(raw: &Raw, black: u16, spot: Option<(f32, f32)>) -> Meter {
    let span = WHITE - f32::from(black);
    let level = |v: u16| (f32::from(v.saturating_sub(black)) / span).min(1.0);
    let mut hist = [0u32; 256];
    let (mut n, mut all, mut sum, mut clipped) = (0u32, 0f32, 0f32, 0f32);
    let (mut sr, mut sg, mut sb) = (0f32, 0f32, 0f32);
    let (w, h) = (raw.width as f32, raw.height as f32);
    let near = w.min(h) * 0.12;
    let weigh = |x: usize, y: usize| match spot {
        Some((sx, sy)) => {
            let (dx, dy) = ((x as f32 - sx * w) / near, (y as f32 - sy * h) / near);
            if dx * dx + dy * dy <= 1.0 {
                1.0
            } else {
                0.002
            }
        }
        None => {
            let (dx, dy) = (2.0 * x as f32 / w - 1.0, 2.0 * y as f32 / h - 1.0);
            1.5 - 0.5 * (dx * dx + dy * dy)
        }
    };
    for y in (0..raw.height - 1).step_by(8) {
        let (mut rr, mut rg, mut rb) = (0f32, 0f32, 0f32);
        for x in (0..raw.width - 1).step_by(8) {
            let (r, g1, g2, b) = cell(raw, x, y);
            let (r, g, b) = (level(r), (level(g1) + level(g2)) / 2.0, level(b));
            let weight = weigh(x, y);
            n += 1;
            all += weight;
            sum += g * weight;
            hist[(g * 255.0) as usize] += 1;
            if r.max(g).max(b) > 0.97 {
                clipped += weight;
            } else if g > 0.01 && (0.2..2.2).contains(&(r / g)) && (0.2..2.2).contains(&(b / g)) {
                rr += r;
                rg += g;
                rb += b;
            }
        }
        (sr, sg, sb) = (sr + rr, sg + rg, sb + rb);
    }
    let n = n.max(1);
    let mut left = n / 200;
    let mut top = 255;
    while top > 0 && hist[top] <= left {
        left -= hist[top];
        top -= 1;
    }
    let ratio = |s: f32| {
        if s > 0.0 {
            (sg / s).clamp(0.5, 4.0)
        } else {
            1.0
        }
    };
    let all = all.max(0.001);
    Meter {
        mean: sum / all,
        bright: top as f32 / 255.0,
        clipped: clipped / all,
        red_gain: ratio(sr),
        blue_gain: ratio(sb),
    }
}

/// How much brighter a frame is made than the sensor saw it. `ev` is the user's own brighter or darker. With a
/// spot chosen, what lies outside it may turn white.
pub fn lift(m: &Meter, ev: f32, spot: bool) -> f32 {
    let more = 2f32.powf(ev);
    let want = 0.18 * more / m.mean.max(0.004);
    let room = 0.95 / m.bright.max(0.02) * more.max(1.0);
    if spot { want } else { want.min(room) }.clamp(1.0, 6.0)
}

/// The straight-line numbers a frame is developed with.
pub(crate) struct Recipe {
    pub black: f32,
    pub scale: f32,
    pub gains: [f32; 3],
    pub corners: f32,
    pub tone: Cow<'static, [u8; 4096]>,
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

/// Builds a tone LUT with shadow adjustment (`-1.0 ..= 1.0`) and/or HDR+ highlight compression.
fn custom_tone(shadow: f32, hdr: bool) -> [u8; 4096] {
    std::array::from_fn(|i| {
        let mut v = i as f32 / 4095.0;
        if hdr {
            // Filmic highlight roll-off + gentle deep-shadow lift for wider perceived dynamic range
            v = (v * (1.0 + 0.35 * (1.0 - v).powi(2))) / (1.0 + 0.25 * v);
        }
        let mut s = if v <= 0.003_130_8 {
            v * 12.92
        } else {
            1.055 * v.powf(1.0 / 2.4) - 0.055
        };
        if shadow.abs() > 0.005 {
            // Smooth shadow-only lift/crush (peaks around dark midtones, leaves highlights untouched)
            let mask = (1.0 - s).powi(2) * (1.0 - (1.0 - s).powi(3));
            s = (s + shadow * 0.42 * mask).clamp(0.0, 1.0);
        }
        let contrast = if hdr { 0.13 } else { 0.10 };
        let s = (s + contrast * (s - 0.5) * (1.0 - (2.0 * s - 1.0).powi(2))).clamp(0.0, 1.0);
        (s * 255.0 + 0.5) as u8
    })
}

impl Recipe {
    pub fn new(m: &Meter, look: &Look) -> Self {
        let (mut r, mut b) = look.balance.unwrap_or((m.red_gain, m.blue_gain));
        if look.warmth.abs() > 0.005 {
            let w = look.warmth.clamp(-1.0, 1.0);
            r = (r * (1.0 + 0.22 * w)).clamp(0.4, 4.5);
            b = (b * (1.0 - 0.22 * w)).clamp(0.4, 4.5);
        }
        // Every gain at least 1, so a sample at the top of its range comes out white, not tinted
        let low = r.min(b).min(1.0);
        let lift = look.gain.unwrap_or_else(|| lift(m, 0.0, false));
        let lut = if look.shadow.abs() > 0.005 || look.hdr {
            Cow::Owned(custom_tone(look.shadow.clamp(-1.0, 1.0), look.hdr))
        } else {
            Cow::Borrowed(tone())
        };
        Self {
            black: f32::from(look.black),
            scale: 1.0 / (WHITE - f32::from(look.black)),
            gains: [r / low * lift, lift / low, b / low * lift],
            corners: look.corners,
            tone: lut,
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

/// Shares the rows of `out` between the processor's cores.
fn rows(out: &mut [u8], line: usize, work: impl Fn(usize, &mut [u8]) + Sync) {
    const TOGETHER: usize = 32;
    let parts = out.chunks_mut(TOGETHER * line).enumerate();
    cores::share(parts, cores::threads(8), |(part, rows)| {
        for (i, row) in rows.chunks_exact_mut(line).enumerate() {
            work(part * TOGETHER + i, row);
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
    develop_metered(raw, look, &meter(raw, look.black), step)
}

/// The same, when it is known what the frame looks like.
pub fn develop_metered(raw: &Raw, look: &Look, m: &Meter, step: usize) -> Picture {
    let recipe = Recipe::new(m, look);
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
