//! From sound to the network's first frames. Each 10 ms the loudness in 80 bands, as Kaldi measures it (25 ms at a
//! time, its "povey" window); then three small convolutions and a wider one, which leave a frame every 20 ms.

use std::f64::consts::PI;
use std::io::Result;

use crate::maths::{add, swoosh_l, swoosh_r};
use crate::weights::{Matrix, Weights};

pub const BANDS: usize = 80;
const WIDE: usize = 400;
const STEP: usize = 160;
const POINTS: usize = 512;
/// A frame's middle is half a step into it, so it begins this much before
const EARLY: usize = (WIDE - STEP) / 2;

/// Bands of loudness, as sound comes in
pub struct Bands {
    window: Vec<f32>,
    turns: Vec<(f32, f32)>,
    /// For each band its first point and how much of each point from there
    bands: Vec<(usize, Vec<f32>)>,
}

/// The sound that later frames still need
#[derive(Clone, Default)]
pub struct Tail {
    sound: Vec<f32>,
    /// The number of the first sample in `sound`
    from: usize,
    frames: usize,
}

impl Tail {
    /// How many samples were taken in
    pub fn heard(&self) -> usize {
        self.from + self.sound.len()
    }
}

impl Default for Bands {
    #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
    fn default() -> Self {
        let mel = |f: f64| 1127.0 * (1.0 + f / 700.0).ln();
        let (low, high) = (mel(20.0), mel(7600.0));
        let step = (high - low) / (BANDS + 1) as f64;
        let bands = (0..BANDS)
            .map(|b| {
                let middle = low + (b + 1) as f64 * step;
                let part = |p: usize| {
                    1.0 - (mel(p as f64 * 16_000.0 / POINTS as f64) - middle).abs() / step
                };
                let first = (0..POINTS / 2).find(|p| part(*p) > 0.0).unwrap_or(0);
                (
                    first,
                    (first..POINTS / 2)
                        .map(part)
                        .take_while(|p| *p > 0.0)
                        .map(|p| p as f32)
                        .collect(),
                )
            })
            .collect();
        let turn = |i: usize| (-2.0 * PI * i as f64 / POINTS as f64).sin_cos();
        Self {
            window: (0..WIDE)
                .map(|i| {
                    (0.5 - 0.5 * (2.0 * PI * i as f64 / (WIDE - 1) as f64).cos()).powf(0.85) as f32
                })
                .collect(),
            turns: (0..POINTS / 2)
                .map(|i| (turn(i).1 as f32, turn(i).0 as f32))
                .collect(),
            bands,
        }
    }
}

impl Bands {
    /// More sound: the frames that can be worked out now, one after the other. `end`: no more will come.
    pub fn hear(&self, t: &mut Tail, sound: &[f32], end: bool) -> Vec<f32> {
        t.sound.extend_from_slice(sound);
        let all = t.from + t.sound.len();
        let ready = if end {
            (all + STEP / 2) / STEP
        } else {
            (all + EARLY).saturating_sub(WIDE - STEP) / STEP
        };
        let mut out = Vec::with_capacity(ready.saturating_sub(t.frames) * BANDS);
        let mut x = [0.0; WIDE];
        for f in t.frames..ready {
            for (i, x) in x.iter_mut().enumerate() {
                // Before the start and after the end the sound is mirrored
                let at = (f * STEP + i)
                    .checked_sub(EARLY)
                    .unwrap_or_else(|| EARLY - 1 - f * STEP - i);
                let at = if at >= all {
                    (2 * all - 1).saturating_sub(at)
                } else {
                    at
                };
                *x = t
                    .sound
                    .get(at.saturating_sub(t.from))
                    .copied()
                    .unwrap_or(0.0);
            }
            self.frame(&mut x, &mut out);
        }
        t.frames = t.frames.max(ready);
        let old = (t.frames * STEP)
            .saturating_sub(EARLY)
            .saturating_sub(t.from)
            .min(t.sound.len());
        t.sound.drain(..old);
        t.from += old;
        out
    }

    #[allow(clippy::cast_precision_loss)]
    fn frame(&self, x: &mut [f32; WIDE], out: &mut Vec<f32>) {
        let mean = x.iter().sum::<f32>() / WIDE as f32;
        x.iter_mut().for_each(|v| *v -= mean);
        // Lifts the high notes
        for i in (1..WIDE).rev() {
            x[i] -= 0.97 * x[i - 1];
        }
        x[0] -= 0.97 * x[0];
        let mut p = [(0.0_f32, 0.0_f32); POINTS];
        for (i, (v, w)) in x.iter().zip(&self.window).enumerate() {
            p[i.reverse_bits() >> (usize::BITS - POINTS.trailing_zeros())].0 = v * w;
        }
        let mut half = 1;
        while half < POINTS {
            let by = POINTS / 2 / half;
            for group in p.chunks_exact_mut(half * 2) {
                let (a, b) = group.split_at_mut(half);
                for (i, (a, b)) in a.iter_mut().zip(b).enumerate() {
                    let (c, s) = self.turns[i * by];
                    let t = (b.0 * c - b.1 * s, b.0 * s + b.1 * c);
                    *b = (a.0 - t.0, a.1 - t.1);
                    *a = (a.0 + t.0, a.1 + t.1);
                }
            }
            half *= 2;
        }
        let power: Vec<f32> = p[..POINTS / 2]
            .iter()
            .map(|p| p.0 * p.0 + p.1 * p.1)
            .collect();
        out.extend(self.bands.iter().map(|(from, w)| {
            let sum: f32 = power[*from..].iter().zip(w).map(|(p, w)| p * w).sum();
            sum.max(f32::EPSILON).ln()
        }));
    }
}

/// The convolutions. Between them a frame is a row of places (along the bands), each with its channels together.
pub struct Front {
    small: [Matrix; 3],
    /// For each channel a square of 7 by 7, and what is added
    square: Vec<f32>,
    plus: Vec<f32>,
    wide: Matrix,
    narrow: Matrix,
    out: Matrix,
    norm: Norm,
    /// Added to say which language it is
    language: Vec<f32>,
    places: usize,
}

const SQUARE: usize = 7;
/// Bands of loudness a first frame is made from, in frames of 10 ms
const REACH: usize = 9;

#[derive(Clone, Default)]
pub struct Waiting {
    bands: Vec<f32>,
    /// Frames before the square: the last three that are done with, and those that wait for three more
    rows: Vec<f32>,
    done: usize,
    began: bool,
}

/// Brings a frame to a length of its own, measured from a point that was learned.
pub struct Norm {
    from: Vec<f32>,
    size: f32,
}

impl Norm {
    pub fn open(w: &Weights, name: &str, width: usize) -> Result<Self> {
        Ok(Self {
            from: w.floats(&format!("{name}.from"), width)?,
            size: w.floats(&format!("{name}.size"), 1)?[0],
        })
    }
    #[allow(clippy::cast_precision_loss)]
    pub fn apply(&self, x: &mut [f32]) {
        for f in x.chunks_exact_mut(self.from.len()) {
            let far: f32 = f
                .iter()
                .zip(&self.from)
                .map(|(v, b)| (v - b) * (v - b))
                .sum();
            let by = self.size / (far / f.len() as f32).sqrt().max(1e-20);
            f.iter_mut().for_each(|v| *v *= by);
        }
    }
}

impl Front {
    pub fn open(w: &Weights, width: usize) -> Result<Self> {
        let places = ((BANDS - 1) / 2 - 1) / 2;
        let c = [
            1,
            w.number("front.0")?,
            w.number("front.1")?,
            w.number("front.2")?,
        ];
        let one = |i: usize| w.matrix(&format!("front.{i}"), c[i + 1], c[i] * 9);
        let deep = w.number("front.3")?;
        Ok(Self {
            small: [one(0)?, one(1)?, one(2)?],
            square: w.floats("front.square", c[3] * SQUARE * SQUARE)?,
            plus: w.floats("front.square.bias", c[3])?,
            wide: w.matrix("front.wide", deep, c[3])?,
            narrow: w.matrix("front.narrow", c[3], deep)?,
            out: w.matrix("front.out", width, places * c[3])?,
            norm: Norm::open(w, "front.norm", width)?,
            language: w.floats("language", width)?,
            places,
        })
    }

    /// One of the small ones, 3 by 3: `step` is how far it moves along frames and bands.
    fn small(
        w: &Weights,
        m: &Matrix,
        x: &[f32],
        places: usize,
        step: (usize, usize),
        edge: bool,
    ) -> (Vec<f32>, usize) {
        let channels = m.cols / 9;
        let row = places * channels;
        let rows = x.len() / row;
        let e = usize::from(edge);
        let to = (places + 2 * e - 3) / step.1 + 1;
        let mut take = Vec::new();
        for t in (0..rows.saturating_sub(2)).step_by(step.0) {
            for p in 0..to {
                for dt in 0..3 {
                    for dp in 0..3 {
                        let at = (p * step.1 + dp).checked_sub(e).filter(|at| *at < places);
                        match at {
                            Some(at) => take.extend_from_slice(
                                &x[(t + dt) * row + at * channels..][..channels],
                            ),
                            None => take.resize(take.len() + channels, 0.0),
                        }
                    }
                }
            }
        }
        let mut y = m.times(w, &take);
        y.iter_mut().for_each(|v| *v = swoosh_r(*v));
        (y, to)
    }

    /// Takes bands of loudness and gives the first frames that are finished.
    pub fn hear(&self, w: &Weights, k: &mut Waiting, bands: &[f32], end: bool) -> Vec<f32> {
        let channels = self.small[2].rows;
        let row = self.places * channels;
        k.bands.extend_from_slice(bands);
        let n = k.bands.len() / BANDS;
        if n >= REACH {
            let new = (n - REACH) / 2 + 1;
            let take = &k.bands[..(new * 2 + REACH - 2) * BANDS];
            let (y, p) = Self::small(w, &self.small[0], take, BANDS, (1, 1), true);
            let (y, p) = Self::small(w, &self.small[1], &y, p, (2, 2), false);
            let (y, _) = Self::small(w, &self.small[2], &y, p, (1, 2), false);
            k.bands.drain(..new * 2 * BANDS);
            if !k.began {
                k.began = true;
                k.rows.resize(SQUARE / 2 * row, 0.0);
            }
            k.rows.extend(y);
        }
        if end && k.began {
            k.rows.resize(k.rows.len() + SQUARE / 2 * row, 0.0);
        }
        let count = (k.rows.len() / row).saturating_sub(SQUARE - 1);
        if count == 0 {
            return Vec::new();
        }
        let mut y = self.squares(&k.rows, count, channels);
        y = self.wide.times(w, &y);
        y.iter_mut().for_each(|v| *v = swoosh_l(*v));
        y = self.narrow.times(w, &y);
        add(&mut y, &k.rows[SQUARE / 2 * row..][..count * row]);
        k.rows.drain(..count * row);
        k.done += count;
        let mut y = self.out.times(w, &y);
        self.norm.apply(&mut y);
        y.chunks_exact_mut(self.language.len())
            .for_each(|f| add(f, &self.language));
        y
    }

    /// Each channel by itself, over 7 frames and 7 places.
    fn squares(&self, x: &[f32], count: usize, channels: usize) -> Vec<f32> {
        let row = self.places * channels;
        let mut out = vec![0.0; count * row];
        for (t, out) in out.chunks_exact_mut(row).enumerate() {
            for (p, out) in out.chunks_exact_mut(channels).enumerate() {
                out.copy_from_slice(&self.plus);
                for dt in 0..SQUARE {
                    for dp in 0..SQUARE {
                        let Some(at) = (p + dp)
                            .checked_sub(SQUARE / 2)
                            .filter(|at| *at < self.places)
                        else {
                            continue;
                        };
                        let by = &self.square[(dt * SQUARE + dp) * channels..][..channels];
                        let x = &x[(t + dt) * row + at * channels..][..channels];
                        for ((o, b), x) in out.iter_mut().zip(by).zip(x) {
                            *o += b * x;
                        }
                    }
                }
            }
        }
        out
    }

    /// Products of two numbers for a second of sound
    #[allow(clippy::cast_precision_loss)]
    pub fn work(&self) -> f64 {
        let n = |m: &Matrix, places: usize| (m.rows * m.cols * places) as f64;
        100.0 * n(&self.small[0], BANDS)
            + 50.0
                * (n(&self.small[1], BANDS / 2 - 1)
                    + n(&self.small[2], self.places)
                    + n(&self.wide, self.places))
            + 50.0
                * (n(&self.narrow, self.places)
                    + n(&self.out, 1)
                    + (self.square.len() * self.places) as f64)
    }
}
