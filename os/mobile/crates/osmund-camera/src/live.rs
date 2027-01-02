//! The live picture, thirty times a second: the same colours as `develop_small` at its sharpest, but whole
//! rows at a time, and straight into the upright XRGB pixels (B, G, R, x) the phone's shell takes.

use crate::cores;
use crate::develop::{Look, Meter, Picture, Recipe, COLOUR};
use crate::raw::Raw;

/// Pixels worked on together: small enough to stay in the fastest memory
pub(crate) const RUN: usize = 64;
/// Sensor rows turned together: their pixels fill whole cache lines of the picture
const ROWS: usize = 16;
/// Picture rows one thread takes at a time
const BAND: usize = 64;

/// Between 0 and 1. Written as plain choices, which every processor has as single vector steps; `clamp` also looks
/// after numbers that can't occur here, and takes three times as long
#[inline(always)]
pub(crate) fn hold(v: f32) -> f32 {
    let v = if v > 0.0 { v } else { 0.0 };
    if v < 1.0 {
        v
    } else {
        1.0
    }
}

/// From light, 0 to 1 in each colour, to the screen's pixels.
#[inline(always)]
pub(crate) fn paint(recipe: &Recipe, c: &[[f32; RUN]; 3], out: &mut [[u8; 4]]) {
    let n = out.len().min(RUN);
    let mut at = [[0u32; RUN]; 3];
    for (at, m) in at.iter_mut().zip(COLOUR) {
        for i in 0..n {
            let v = m[0] * c[0][i] + m[1] * c[1][i] + m[2] * c[2][i];
            // The sum is a number whose lowest bits are the whole part wanted; `as i32` is far slower
            at[i] = (hold(v) * 4095.0 + 12_582_912.0).to_bits();
        }
    }
    let tone = |v: u32| recipe.tone[(v & 4095) as usize];
    for (i, o) in out.iter_mut().enumerate() {
        *o = [tone(at[2][i]), tone(at[1][i]), tone(at[0][i]), 255];
    }
}

/// The size, before it is made to fit, of the live picture of a frame.
pub fn size(raw: &Raw, turns: u8) -> (usize, usize) {
    let (w, h) = (raw.width / 2, raw.height / 2);
    if turns % 2 == 1 {
        (h, w)
    } else {
        (w, h)
    }
}

/// The two sensor rows of one picture row, the one with red in it first.
struct Lines<'a> {
    red: &'a [[u16; 2]],
    blue: &'a [[u16; 2]],
    /// Red's side in its row; blue is on the other
    side: usize,
}

fn run(recipe: &Recipe, lines: &Lines, shade: impl Fn(usize) -> f32, out: &mut [[u8; 4]]) {
    let n = out.len();
    let (red, blue) = (&lines.red[..n], &lines.blue[..n]);
    let mut c = [[0.0f32; RUN]; 3];
    let [k0, k1, k2] = recipe.gains.map(|g| g * recipe.scale);
    let light = |v: u16, k: f32| hold((f32::from(v) - recipe.black) * k);
    let light2 = |v: u16, k: f32| hold((f32::from(v) * 0.5 - recipe.black) * k);
    // The side is fixed for a whole frame: known here, both loops become plain vector work
    let split = |c: &mut [[f32; RUN]; 3], side: usize| {
        for i in 0..n {
            let (r, b) = (red[i], blue[i]);
            c[0][i] = light(r[side], k0);
            c[1][i] = light2(r[1 - side] + b[side], k1);
            c[2][i] = light(b[1 - side], k2);
        }
    };
    if lines.side == 0 {
        split(&mut c, 0);
    } else {
        split(&mut c, 1);
    }
    if recipe.corners != 0.0 {
        for i in 0..n {
            let s = shade(i);
            for c in &mut c {
                c[i] = (c[i] * s).min(1.0);
            }
        }
    }
    paint(recipe, &c, out);
}

/// Fills `out` (width * height * 4 bytes, no gaps) with the upright picture.
pub fn develop(raw: &Raw, look: &Look, m: &Meter, out: &mut [u8], threads: usize) {
    let recipe = Recipe::new(m, look);
    let (sw, sh) = (raw.width / 2, raw.height / 2);
    let (w, _) = size(raw, look.turns);
    let turns = look.turns % 4;
    let (rx, ry) = raw.bayer.red();
    // Picture pixels first..first+out.len() of the sensor's row
    let line = |y: usize, first: usize, out: &mut [[u8; 4]]| {
        let row = |n: usize| {
            &raw.data[(2 * y + n) * raw.width..][..raw.width]
                .as_chunks::<2>()
                .0[first..]
        };
        let (red, blue) = (row(ry), row(1 - ry));
        for (n, out) in out.chunks_mut(RUN).enumerate() {
            let lines = Lines {
                red: &red[n * RUN..],
                blue: &blue[n * RUN..],
                side: rx,
            };
            let shade = |i| recipe.shade(first + n * RUN + i, y, sw, sh);
            run(&recipe, &lines, shade, out);
        }
    };
    let work = |part: usize, band: &mut [[u8; 4]]| {
        let (top, count) = (part * BAND, band.len() / w);
        if turns.is_multiple_of(2) {
            for (n, row) in band.chunks_exact_mut(w).enumerate() {
                if turns == 0 {
                    line(top + n, 0, row);
                } else {
                    line(sh - 1 - top - n, 0, row);
                    row.reverse();
                }
            }
            return;
        }
        // A band of the picture's rows is a band of the sensor's columns
        let first = if turns == 1 { top } else { sw - top - count };
        let mut kept = vec![[0u8; 4]; count * ROWS];
        for from in (0..w).step_by(ROWS) {
            let many = ROWS.min(w - from);
            for (n, kept) in kept.chunks_exact_mut(count).take(many).enumerate() {
                let x = from + n;
                line(if turns == 1 { sh - 1 - x } else { x }, first, kept);
            }
            for (n, row) in band.chunks_exact_mut(w).enumerate() {
                let column = if turns == 1 { n } else { count - 1 - n };
                for (o, kept) in row[from..from + many]
                    .iter_mut()
                    .zip(kept.chunks_exact(count))
                {
                    *o = kept[column];
                }
            }
        }
    };
    let bands = out.as_chunks_mut::<4>().0.chunks_mut(BAND * w).enumerate();
    cores::share(bands, threads, |(part, band)| work(part, band));
}

/// The same picture for a JPEG.
pub fn picture(width: usize, height: usize, pixels: &[u8]) -> Picture {
    let mut rgb = vec![0u8; width * height * 3];
    for (o, p) in rgb
        .as_chunks_mut::<3>()
        .0
        .iter_mut()
        .zip(pixels.as_chunks::<4>().0)
    {
        *o = [p[2], p[1], p[0]];
    }
    Picture { width, height, rgb }
}

/// Left becomes right, as in a mirror: for the front camera's viewfinder only.
pub fn mirror(width: usize, pixels: &mut [u8]) {
    for row in pixels.as_chunks_mut::<4>().0.chunks_exact_mut(width) {
        row.reverse();
    }
}
