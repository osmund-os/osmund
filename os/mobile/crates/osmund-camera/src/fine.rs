//! Every pixel in full detail, whole rows at a time: photos, video, and the live picture when it is zoomed in.
//!
//! Green is worked out first, leaning towards whichever direction changes less. Red and blue then follow green,
//! because the difference between two colours changes slowly. No step asks about a single pixel, so the compiler
//! can do many at once.

use crate::cores;
use crate::develop::{Look, Meter, Recipe};
use crate::live::{self, hold, RUN};
use crate::raw::Raw;

/// Sensor rows one thread takes at a time
const BAND: usize = 24;
/// Room beside each row, filled with its mirror image
const PAD: usize = 4;
/// Below this, a difference is noise and says nothing about direction
const NOISE: f32 = 0.004;

/// Row or column `v` of `n`, mirrored at the edges, which keeps the colour pattern.
fn mirror(v: isize, n: usize) -> usize {
    let last = n as isize - 1;
    let v = if v < 0 { -v } else { v };
    (if v > last { 2 * last - v } else { v }).clamp(0, last) as usize
}

/// One row of samples as light, each colour already at its own strength, with its padding.
fn levels(raw: &Raw, recipe: &Recipe, y: usize, out: &mut [f32]) {
    let w = raw.width;
    let (rx, ry) = raw.bayer.red();
    let own = if y % 2 == ry { 0 } else { 2 };
    let own_side = if y % 2 == ry { rx } else { 1 - rx };
    let mut k = [recipe.gains[1] * recipe.scale; 2];
    k[own_side] = recipe.gains[own] * recipe.scale;
    let row = raw.data[y * w..][..w].as_chunks::<2>().0;
    let black = recipe.black;
    for (o, v) in out[PAD..PAD + w].as_chunks_mut::<2>().0.iter_mut().zip(row) {
        for i in 0..2 {
            let v = (f32::from(v[i]) - black) * k[i];
            o[i] = if v > 0.0 { v } else { 0.0 };
        }
    }
    for i in 1..=PAD {
        out[PAD - i] = out[PAD + mirror(-(i as isize), w)];
        out[PAD + w - 1 + i] = out[PAD + mirror((w - 1 + i) as isize, w)];
    }
}

fn low(a: f32, b: f32) -> f32 {
    if a < b {
        a
    } else {
        b
    }
}

fn high(a: f32, b: f32) -> f32 {
    if a > b {
        a
    } else {
        b
    }
}

/// Green for a whole row, and how far the row's own colour is from it (nothing where green was measured).
/// `rows` are the row's two above, itself and its two below.
fn green(rows: [&[f32]; 5], measured: usize, green: &mut [f32], apart: &mut [f32]) {
    let n = green.len() - 4;
    let [uu, u, mid, d, dd] = rows.map(|r| &r[..n + 4]);
    let (out, off) = (&mut green[2..2 + n], &mut apart[2..2 + n]);
    for i in 0..n {
        let here = mid[i + 2];
        let (ll, l, r, rr) = (mid[i], mid[i + 1], mid[i + 3], mid[i + 4]);
        let (a, b) = (u[i + 2], d[i + 2]);
        let across = 2.0 * here - ll - rr;
        let down = 2.0 * here - uu[i + 2] - dd[i + 2];
        let change_x = (l - r).abs() + across.abs() + NOISE;
        let change_y = (a - b).abs() + down.abs() + NOISE;
        // The sample's own detail, held to what its neighbours show
        let x = low(high((l + r) * 0.5 + across * 0.25, low(l, r)), high(l, r));
        let y = low(high((a + b) * 0.5 + down * 0.25, low(a, b)), high(a, b));
        let g = y + (x - y) * (change_y / (change_x + change_y));
        out[i] = g;
        off[i] = here - g;
    }
    for i in (measured..n).step_by(2) {
        out[i] = mid[i + 2];
        off[i] = 0.0;
    }
}

/// Rows `first..` of the sensor's picture into `out`.
fn band(raw: &Raw, recipe: &Recipe, first: usize, out: &mut [[u8; 4]]) {
    let (w, h) = (raw.width, raw.height);
    let (count, wide) = (out.len() / w, w + 2 * PAD);
    let (rx, ry) = raw.bayer.red();
    let mut light = vec![0f32; (count + 6) * wide];
    for (i, row) in light.chunks_exact_mut(wide).enumerate() {
        levels(raw, recipe, mirror((first + i) as isize - 3, h), row);
    }
    let light = |i: usize| &light[i * wide..][..wide];
    let mut greens = vec![0f32; (count + 2) * wide];
    let mut aparts = vec![0f32; (count + 2) * wide];
    for (i, (g, a)) in greens
        .chunks_exact_mut(wide)
        .zip(aparts.chunks_exact_mut(wide))
        .enumerate()
    {
        let y = mirror((first + i) as isize - 1, h);
        // Green is beside red in red's rows; the padding is an even number, so it changes nothing
        let measured = if y % 2 == ry { 1 - rx } else { rx };
        green(
            [
                light(i),
                light(i + 1),
                light(i + 2),
                light(i + 3),
                light(i + 4),
            ],
            measured,
            g,
            a,
        );
    }
    for (i, out) in out.chunks_exact_mut(w).enumerate() {
        let g = &greens[(i + 1) * wide + PAD..][..w];
        let [above, mid, below] = [0, 1, 2].map(|n| &aparts[(i + n) * wide + PAD - 1..][..w + 2]);
        let red_row = (first + i) % 2 == ry;
        for (n, out) in out.chunks_mut(RUN).enumerate() {
            let (at, len) = (n * RUN, out.len());
            let g = &g[at..][..len];
            let [a, m, b] = [above, mid, below].map(|r| &r[at..][..len + 2]);
            let (mut own, mut mine, mut other) = ([0f32; RUN], [0f32; RUN], [0f32; RUN]);
            for x in 0..len {
                mine[x] = hold(g[x] + m[x + 1] + (m[x] + m[x + 2]) * 0.5);
                other[x] = hold(
                    g[x] + (a[x + 1] + b[x + 1]) * 0.5 + (a[x] + b[x] + a[x + 2] + b[x + 2]) * 0.25,
                );
                own[x] = hold(g[x]);
            }
            let mut c = if red_row {
                [mine, own, other]
            } else {
                [other, own, mine]
            };
            if recipe.corners != 0.0 {
                for x in 0..len {
                    let s = recipe.shade(at + x, first + i, w, h);
                    for c in &mut c {
                        c[x] = hold(c[x] * s);
                    }
                }
            }
            live::paint(recipe, &c, out);
        }
    }
}

/// Fills `out` (width * height pixels) as the sensor lies.
pub fn flat(raw: &Raw, look: &Look, m: &Meter, out: &mut [[u8; 4]], threads: usize) {
    let recipe = Recipe::new(m, look);
    let bands = out.chunks_mut(BAND * raw.width).enumerate();
    cores::share(bands, threads, |(n, rows)| {
        band(raw, &recipe, n * BAND, rows)
    });
}

/// Upright, in `out`. `room` is memory to work in, kept from one picture to the next.
pub fn develop(
    raw: &Raw,
    look: &Look,
    m: &Meter,
    room: &mut Vec<[u8; 4]>,
    out: &mut [[u8; 4]],
    threads: usize,
) {
    if look.turns.is_multiple_of(4) {
        return flat(raw, look, m, out, threads);
    }
    room.resize(raw.width * raw.height, [0; 4]);
    flat(raw, look, m, room, threads);
    turn((raw.width, raw.height), room, look.turns, out, threads);
}

/// The size upright.
pub fn size(raw: &Raw, turns: u8) -> (usize, usize) {
    if turns % 2 == 1 {
        (raw.height, raw.width)
    } else {
        (raw.width, raw.height)
    }
}

/// Clockwise quarter turns. Small squares at a time, which stay in the fastest memory.
pub fn turn(
    (w, h): (usize, usize),
    from: &[[u8; 4]],
    turns: u8,
    to: &mut [[u8; 4]],
    threads: usize,
) {
    const SIDE: usize = 16;
    let nw = if turns % 2 == 1 { h } else { w };
    let strips = to.chunks_mut(nw * SIDE).enumerate();
    cores::share(strips, threads, |(n, strip)| {
        let top = n * SIDE;
        for left in (0..nw).step_by(SIDE) {
            let many = SIDE.min(nw - left);
            for (i, row) in strip.chunks_exact_mut(nw).enumerate() {
                let (y, row) = (top + i, &mut row[left..left + many]);
                match turns % 4 {
                    0 => row.copy_from_slice(&from[y * w + left..][..many]),
                    1 => {
                        for (x, o) in (left..).zip(row) {
                            *o = from[(h - 1 - x) * w + y];
                        }
                    }
                    2 => {
                        for (x, o) in (left..).zip(row) {
                            *o = from[(h - 1 - y) * w + w - 1 - x];
                        }
                    }
                    _ => {
                        for (x, o) in (left..).zip(row) {
                            *o = from[x * w + w - 1 - y];
                        }
                    }
                }
            }
        }
    });
}
