//! Makes a live picture exactly the size it is shown at: cropped to that shape around the middle, then scaled
//! smoothly. The shell can then put it on the screen as it is.

use crate::cores;

/// The largest asked-for picture: the phone's whole width, three to four
pub const LARGEST: (usize, usize) = (1440, 1920);
const SMALLEST: usize = 16;
/// Rows of the new picture worked on together
const ROWS: usize = 64;

/// A size as `WxH`, if it is one that can be asked for.
pub fn parse(s: &str) -> Result<(usize, usize), String> {
    s.split_once('x')
        .and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)))
        .filter(|&(w, h): &(usize, usize)| {
            w.min(h) >= SMALLEST && w.max(h) <= LARGEST.1 && w * h <= LARGEST.0 * LARGEST.1
        })
        .ok_or_else(|| {
            format!(
                "a live picture can't be {s}: {SMALLEST}x{SMALLEST} to {}x{}",
                LARGEST.0, LARGEST.1
            )
        })
}

/// For each new pixel along one side: the old one before it, and how far it is on the way to the next, of 256.
/// `real` is how much of the old side is picture: halving can leave half a pixel at the end.
fn steps(old: usize, real: f64, new: usize, seen: f64) -> Vec<(usize, u32)> {
    let first = (real - seen) / 2.0;
    (0..new)
        .map(|n| {
            let at = first + (n as f64 + 0.5) * seen / new as f64 - 0.5;
            let at = (at.clamp(0.0, (old - 1) as f64) * 256.0).round() as usize;
            (at / 256, (at % 256) as u32)
        })
        .map(|(i, f)| {
            if i + 1 < old {
                (i, f)
            } else {
                (old.max(2) - 2, 256 * u32::from(old > 1))
            }
        })
        .collect()
}

/// `f` of 256 on the way from `a` to `b`, in all four bytes at once.
fn between(a: u32, b: u32, f: u32) -> u32 {
    const HALF: u32 = 0x00ff_00ff;
    let mix = |a: u32, b: u32| (a & HALF) * (256 - f) + (b & HALF) * f + 0x0080_0080;
    (mix(a, b) >> 8 & HALF) | (mix(a >> 8, b >> 8) & !HALF)
}

/// Half as wide and high, each pixel the average of four. A last odd row or column is kept.
fn half(w: usize, h: usize, from: &[[u8; 4]]) -> (usize, usize, Vec<[u8; 4]>) {
    let (nw, nh) = (w.div_ceil(2), h.div_ceil(2));
    let mut to = Vec::with_capacity(nw * nh);
    for y in 0..nh {
        let (a, b) = (
            &from[2 * y * w..][..w],
            &from[(2 * y + 1).min(h - 1) * w..][..w],
        );
        for (a, b) in a.chunks(2).zip(b.chunks(2)) {
            let (last, sum) = (a.len() - 1, |p: [u8; 4], i: usize| u16::from(p[i]));
            to.push(std::array::from_fn(|i| {
                ((sum(a[0], i) + sum(a[last], i) + sum(b[0], i) + sum(b[last], i) + 2) >> 2) as u8
            }));
        }
    }
    (nw, nh, to)
}

/// Fills `out` (`new` pixels, four bytes each) from the picture in `from`.
pub fn fill(old: (usize, usize), from: &[u8], new: (usize, usize), out: &mut [u8], threads: usize) {
    let ((mut w, mut h), (nw, nh)) = (old, new);
    let mut from = from.as_chunks::<4>().0;
    // Much smaller: halved first, or it would pick single pixels and flicker
    let mut kept;
    let mut real = (w as f64, h as f64);
    while w >= 2 * nw.max(1) && h >= 2 * nh.max(1) {
        (w, h, kept) = half(w, h, from);
        real = (real.0 / 2.0, real.1 / 2.0);
        from = &kept;
    }
    // The part that is seen has the new picture's shape
    let scale = (nw as f64 / real.0).max(nh as f64 / real.1);
    let across = steps(w, real.0, nw, nw as f64 / scale);
    let down = steps(h, real.1, nh, nh as f64 / scale);
    let whole = |p: [u8; 4]| u32::from_le_bytes(p);
    let widen = |y: usize, to: &mut Vec<[u8; 4]>| {
        let row = &from[y * w..][..w];
        to.clear();
        to.extend(across.iter().map(|&(x, f)| {
            between(whole(row[x]), whole(row[(x + 1).min(w - 1)]), f).to_le_bytes()
        }));
    };
    let strips = out.as_chunks_mut::<4>().0.chunks_mut(nw * ROWS).enumerate();
    cores::share(strips, threads, |(n, strip)| {
        // Two old rows at the new width: enlarging, several new rows lie between the same two
        let (mut a, mut b) = (Vec::with_capacity(nw), Vec::with_capacity(nw));
        let mut at = usize::MAX;
        for (row, &(y, f)) in strip.chunks_exact_mut(nw).zip(&down[n * ROWS..]) {
            if y != at {
                if at != usize::MAX && y == at + 1 {
                    std::mem::swap(&mut a, &mut b);
                } else {
                    widen(y, &mut a);
                }
                widen((y + 1).min(h - 1), &mut b);
                at = y;
            }
            // One share for the whole row: byte by byte, the compiler makes this sixteen at a time
            let (f, g) = (f as u16, 256 - f as u16);
            let old = a.as_flattened().iter().zip(b.as_flattened());
            for (o, (a, b)) in row.as_flattened_mut().iter_mut().zip(old) {
                *o = ((u16::from(*a) * g + u16::from(*b) * f + 128) >> 8) as u8;
            }
        }
    });
}
