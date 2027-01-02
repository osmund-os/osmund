//! From letters to speech. A small transformer is given a voice and a text, and makes a description of the next 80 ms
//! of sound, again and again until it has said it all (`Voice`). Another network turns each description into sound
//! (`Mouth`). Both go forward only, so the first words can be heard while the rest is still being made.
//!
//! The network is Phonon 31M, whose weights are Apache-2.0. What runs it is ours.

use std::collections::HashMap;
use std::io::Result;

use crate::maths::{add, add_scaled, dot, elu, gelu, silu, softmax};
use crate::weights::{wrong, Matrix, Weights};

/// Samples in a second, and in one step
pub const RATE: usize = 24_000;
pub const STEP: usize = 1920;
/// Numbers that describe one step
const SKETCH: usize = 32;
/// The text and the voice, and then no more steps than this: about 20 s
const MOST_STEPS: usize = 250;
/// The network says how sure it is that all has been said. From here on it is
const SURE: f32 = 4.0;

/// Mean 0, spread 1, then each number by its own weight and with its own added
struct Norm {
    by: Vec<f32>,
    plus: Vec<f32>,
    least: f32,
}

impl Norm {
    fn open(w: &Weights, name: &str, width: usize, least: f32) -> Result<Self> {
        Ok(Self {
            by: w.floats(&format!("{name}.by"), width)?,
            plus: w.floats(&format!("{name}.plus"), width)?,
            least,
        })
    }
    fn apply(&self, x: &mut [f32]) {
        for f in x.chunks_exact_mut(self.by.len()) {
            level(f, self.least);
            for ((v, b), p) in f.iter_mut().zip(&self.by).zip(&self.plus) {
                *v = *v * b + p;
            }
        }
    }
}

#[allow(clippy::cast_precision_loss)]
fn level(f: &mut [f32], least: f32) {
    let n = f.len() as f32;
    let mean = f.iter().sum::<f32>() / n;
    f.iter_mut().for_each(|v| *v -= mean);
    let by = 1.0 / (dot(f, f) / n + least).sqrt();
    f.iter_mut().for_each(|v| *v *= by);
}

/// One layer of a transformer that only looks back
struct Layer {
    before: Norm,
    look: Matrix,
    out: Matrix,
    after: Norm,
    wide: Matrix,
    narrow: Matrix,
    /// How much of each half is added, for each number
    share: Option<[Vec<f32>; 2]>,
}

#[derive(Clone, Default)]
struct Kept {
    keys: Vec<f32>,
    values: Vec<f32>,
}

struct Layers {
    all: Vec<Layer>,
    heads: usize,
    /// How many frames back are looked at
    back: usize,
}

#[derive(Clone, Default)]
struct Past {
    kept: Vec<Kept>,
    seen: usize,
}

impl Layers {
    fn open(w: &Weights, name: &str, back: usize, shared: bool) -> Result<Self> {
        let (width, deep, heads) = (w.number("width")?, w.number("deep")?, w.number("heads")?);
        let all = (0..w.number(&format!("{name}.layers"))?)
            .map(|i| {
                let p = |s: &str| format!("{name}.{i}.{s}");
                let share = |k: usize| w.floats(&p(&format!("share.{k}")), width);
                Ok(Layer {
                    before: Norm::open(w, &p("before"), width, 1e-5)?,
                    look: w.matrix(&p("look"), width * 3, width)?,
                    out: w.matrix(&p("out"), width, width)?,
                    after: Norm::open(w, &p("after"), width, 1e-5)?,
                    wide: w.matrix(&p("wide"), deep, width)?,
                    narrow: w.matrix(&p("narrow"), width, deep)?,
                    share: if shared {
                        Some([share(0)?, share(1)?])
                    } else {
                        None
                    },
                })
            })
            .collect::<Result<_>>()?;
        Ok(Self { all, heads, back })
    }

    fn step(&self, w: &Weights, past: &mut Past, x: &mut [f32]) {
        past.kept.resize_with(self.all.len(), Kept::default);
        let Some(width) = self.all.first().map(|l| l.out.rows) else {
            return;
        };
        let turns: Vec<(f32, f32)> = self.turns(past.seen, x.len() / width, width / self.heads);
        for (l, k) in self.all.iter().zip(&mut past.kept) {
            let mut y = x.to_vec();
            l.before.apply(&mut y);
            let y = l.look.times(w, &y);
            let first = k.keys.len() / width;
            let mut asks = Vec::with_capacity(x.len());
            for (f, t) in y
                .chunks_exact(width * 3)
                .zip(turns.chunks_exact(width / self.heads / 2))
            {
                for (to, from) in [(&mut asks, 0), (&mut k.keys, width)] {
                    let at = to.len();
                    to.extend_from_slice(&f[from..from + width]);
                    turn(&mut to[at..], t);
                }
                k.values.extend_from_slice(&f[width * 2..]);
            }
            let mut seen = vec![0.0; x.len()];
            for (i, (out, ask)) in seen
                .chunks_exact_mut(width)
                .zip(asks.chunks_exact(width))
                .enumerate()
            {
                let to = first + i + 1;
                let from = to.saturating_sub(self.back) * width;
                look_at(
                    out,
                    ask,
                    &k.keys[from..to * width],
                    &k.values[from..to * width],
                    self.heads,
                );
            }
            let old = (k.keys.len() / width).saturating_sub(self.back - 1) * width;
            k.keys.drain(..old);
            k.values.drain(..old);
            let halves = |n: usize, y: Vec<f32>, x: &mut [f32]| match &l.share {
                None => add(x, &y),
                Some(s) => {
                    for (x, y) in x.chunks_exact_mut(width).zip(y.chunks_exact(width)) {
                        for ((x, y), s) in x.iter_mut().zip(y).zip(&s[n]) {
                            *x += y * s;
                        }
                    }
                }
            };
            halves(0, l.out.times(w, &seen), x);
            let mut y = x.to_vec();
            l.after.apply(&mut y);
            let mut y = l.wide.times(w, &y);
            y.iter_mut().for_each(|v| *v = gelu(*v));
            halves(1, l.narrow.times(w, &y), x);
        }
        past.seen += x.len() / width;
    }

    /// Sine and cosine for each pair of numbers, by the frame's place in the line
    #[allow(clippy::cast_precision_loss)]
    fn turns(&self, from: usize, count: usize, one: usize) -> Vec<(f32, f32)> {
        (from..from + count)
            .flat_map(|t| {
                (0..one / 2).map(move |i| {
                    (t as f32 * 10_000_f32.powf(-2.0 * i as f32 / one as f32)).sin_cos()
                })
            })
            .collect()
    }

    #[allow(clippy::cast_precision_loss)]
    fn work(&self) -> f64 {
        let n = |m: &Matrix| (m.rows * m.cols) as f64;
        self.all
            .iter()
            .map(|l| n(&l.look) + n(&l.out) + n(&l.wide) + n(&l.narrow))
            .sum()
    }
}

fn turn(x: &mut [f32], by: &[(f32, f32)]) {
    for head in x.chunks_exact_mut(by.len() * 2) {
        for (p, (sin, cos)) in head.as_chunks_mut::<2>().0.iter_mut().zip(by) {
            *p = [p[0] * cos - p[1] * sin, p[1] * cos + p[0] * sin];
        }
    }
}

#[allow(clippy::cast_precision_loss)]
fn look_at(out: &mut [f32], ask: &[f32], keys: &[f32], values: &[f32], heads: usize) {
    let width = ask.len();
    let one = width / heads;
    let by = 1.0 / (one as f32).sqrt();
    for h in 0..heads {
        let part = h * one..(h + 1) * one;
        let mut fit: Vec<f32> = keys
            .chunks_exact(width)
            .map(|k| dot(&ask[part.clone()], &k[part.clone()]) * by)
            .collect();
        softmax(&mut fit);
        for (f, v) in fit.iter().zip(values.chunks_exact(width)) {
            add_scaled(&mut out[part.clone()], *f, &v[part.clone()]);
        }
    }
}

/// From what the transformer thinks to the sketch of a step, by way of some noise
struct Hand {
    first: Matrix,
    mood: Matrix,
    /// Added to the mood: that it goes from noise all the way in one go
    way: Vec<f32>,
    blocks: Vec<(Norm, Matrix, Matrix, Matrix)>,
    shape: Matrix,
    last: Matrix,
}

impl Hand {
    fn open(w: &Weights) -> Result<Self> {
        let width = w.number("width")?;
        Ok(Self {
            first: w.matrix("hand.first", width, SKETCH)?,
            mood: w.matrix("hand.mood", width, width)?,
            way: w.floats("hand.way", width)?,
            blocks: (0..w.number("hand.layers")?)
                .map(|i| {
                    let p = |s: &str| format!("hand.{i}.{s}");
                    Ok((
                        Norm::open(w, &p("norm"), width, 1e-6)?,
                        w.matrix(&p("shape"), width * 3, width)?,
                        w.matrix(&p("one"), width, width)?,
                        w.matrix(&p("two"), width, width)?,
                    ))
                })
                .collect::<Result<_>>()?,
            shape: w.matrix("hand.shape", width * 2, width)?,
            last: w.matrix("hand.last", SKETCH, width)?,
        })
    }

    fn draw(&self, w: &Weights, thought: &[f32], noise: &[f32]) -> Vec<f32> {
        let mut x = self.first.times(w, noise);
        let mut mood = self.mood.times(w, thought);
        add(&mut mood, &self.way);
        mood.iter_mut().for_each(|v| *v = silu(*v));
        // Moved and stretched, as the mood says
        let shaped = |y: &mut [f32], by: &[f32]| {
            let (shift, rest) = by.split_at(y.len());
            for ((y, shift), scale) in y.iter_mut().zip(shift).zip(rest) {
                *y = *y * (1.0 + scale) + shift;
            }
        };
        for (norm, shape, one, two) in &self.blocks {
            let by = shape.times(w, &mood);
            let mut y = x.clone();
            norm.apply(&mut y);
            shaped(&mut y, &by);
            let mut y = one.times(w, &y);
            y.iter_mut().for_each(|v| *v = silu(*v));
            for ((x, y), gate) in x
                .iter_mut()
                .zip(two.times(w, &y))
                .zip(&by[noise_width(&by)..])
            {
                *x += y * gate;
            }
        }
        let by = self.shape.times(w, &mood);
        level(&mut x, 1e-6);
        shaped(&mut x, &by);
        let mut out = self.last.times(w, &x);
        add(&mut out, noise);
        out
    }

    #[allow(clippy::cast_precision_loss)]
    fn work(&self) -> f64 {
        let n = |m: &Matrix| (m.rows * m.cols) as f64;
        [&self.first, &self.mood, &self.shape, &self.last]
            .map(n)
            .iter()
            .sum::<f64>()
            + self
                .blocks
                .iter()
                .map(|b| n(&b.1) + n(&b.2) + n(&b.3))
                .sum::<f64>()
    }
}

/// Where the last third begins
fn noise_width(by: &[f32]) -> usize {
    by.len() / 3 * 2
}

pub struct Voice {
    weights: Weights,
    letters: Letters,
    words: Matrix,
    /// What the mind remembers of having heard the voice
    heard: Past,
    layers: Layers,
    last: Norm,
    end: Matrix,
    hand: Hand,
    sketch: Matrix,
    /// Added to every sketch that goes back in, and the one before the first
    always: Vec<f32>,
    begin: Vec<f32>,
    mean: Vec<f32>,
    spread: Vec<f32>,
    mouth: Mouth,
}

/// A text while it is being said
pub struct Saying<'a> {
    voice: &'a Voice,
    past: Past,
    thought: Vec<f32>,
    dice: Dice,
    warmth: f32,
    left: Option<usize>,
    steps: usize,
    most: usize,
    after: usize,
    mouth: Spoken,
}

impl Voice {
    /// `who`: a voice by its name. Without one, or with one that isn't there, the first.
    pub fn open(w: Weights, who: &str) -> Result<Self> {
        let width = w.number("width")?;
        let letters = Letters::open(&w)?;
        let names = Self::voices(&w);
        let who = names
            .iter()
            .find(|n| *n == who)
            .or(names.first())
            .ok_or_else(|| wrong("voices"))?;
        let layers = Layers::open(&w, "mind", 4096, false)?;
        let frames = w.number("voice_frames")?;
        let one = frames * width;
        let heard = if w.has(&format!("voice.{who}.heard")) {
            let all = w.floats(&format!("voice.{who}.heard"), layers.all.len() * 2 * one)?;
            let kept = all.chunks_exact(2 * one).map(|k| Kept {
                keys: k[..one].to_vec(),
                values: k[one..].to_vec(),
            });
            Past {
                kept: kept.collect(),
                seen: frames,
            }
        } else {
            // Only while the file is being made: the converter keeps what comes out of this
            let mut past = Past::default();
            layers.step(&w, &mut past, &mut w.floats(&format!("voice.{who}"), one)?);
            past
        };
        Ok(Self {
            words: w.matrix("words", letters.count(), width)?,
            heard,
            layers,
            last: Norm::open(&w, "mind.last", width, 1e-5)?,
            end: w.matrix("mind.end", 1, width)?,
            hand: Hand::open(&w)?,
            sketch: w.matrix("sketch", width, SKETCH)?,
            always: w.floats("always", width)?,
            begin: w.floats("begin", SKETCH)?,
            mean: w.floats("mean", SKETCH)?,
            spread: w.floats("spread", SKETCH)?,
            mouth: Mouth::open(&w)?,
            letters,
            weights: w,
        })
    }

    pub fn voices(w: &Weights) -> Vec<String> {
        w.about["voices"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect()
    }

    /// Begins to say a sentence or two. `warmth`: how much it varies, 0 for always the same. `seed`: which way.
    #[allow(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss
    )]
    pub fn say(&self, text: &str, warmth: f32, seed: u64) -> Saying<'_> {
        let w = &self.weights;
        let pieces = self.letters.spell(text.trim());
        let mut x = Vec::new();
        for p in &pieces {
            x.extend(self.words.row(w, *p));
        }
        x.extend(self.back_in(&self.begin));
        let mut s = Saying {
            voice: self,
            past: self.heard.clone(),
            thought: Vec::new(),
            dice: Dice(seed | 1),
            warmth: warmth.sqrt(),
            left: None,
            steps: 0,
            // As long as the published program gives it
            most: (((pieces.len() as f32 / 3.0 + 2.0) * 12.5).ceil() as usize).min(MOST_STEPS),
            after: if text.split_whitespace().count() <= 4 {
                3
            } else {
                1
            },
            mouth: Spoken::default(),
        };
        s.think(x);
        s
    }

    fn back_in(&self, sketch: &[f32]) -> Vec<f32> {
        let mut x = self.sketch.times(&self.weights, sketch);
        add(&mut x, &self.always);
        x
    }

    /// Products of two numbers: for each frame of voice or letter, and for each second of speech
    pub fn work(&self) -> (f64, f64) {
        let mind = self.layers.work();
        (mind, (mind + self.hand.work()) * 12.5 + self.mouth.work())
    }
}

impl Saying<'_> {
    fn think(&mut self, mut x: Vec<f32>) {
        let v = self.voice;
        v.layers.step(&v.weights, &mut self.past, &mut x);
        self.thought = x.split_off(x.len() - v.always.len());
        v.last.apply(&mut self.thought);
    }

    /// The sketch of the next step, as the mouth wants it, or none when all is said.
    pub fn sketch(&mut self) -> Option<Vec<f32>> {
        if self.left == Some(0) || self.steps >= self.most {
            return None;
        }
        let v = self.voice;
        if let Some(n) = &mut self.left {
            *n -= 1;
        } else if v.end.times(&v.weights, &self.thought)[0] > SURE {
            self.left = Some(self.after);
        }
        let noise: Vec<f32> = (0..SKETCH)
            .map(|_| self.dice.bell() * self.warmth)
            .collect();
        let drawn = v.hand.draw(&v.weights, &self.thought, &noise);
        self.steps += 1;
        self.think(v.back_in(&drawn));
        Some(
            drawn
                .iter()
                .zip(&v.spread)
                .zip(&v.mean)
                .map(|((d, s), m)| d * s + m)
                .collect(),
        )
    }
}

/// The next 80 ms of sound
impl Iterator for Saying<'_> {
    type Item = Vec<f32>;
    fn next(&mut self) -> Option<Vec<f32>> {
        let s = self.sketch()?;
        Some(
            self.voice
                .mouth
                .speak(&self.voice.weights, &mut self.mouth, &s),
        )
    }
}

/// Even numbers from a seed, and a bell curve from those
struct Dice(u64);

impl Dice {
    #[allow(clippy::cast_precision_loss)]
    fn even(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 40) as f32 + 0.5) / (1_u32 << 24) as f32
    }
    fn bell(&mut self) -> f32 {
        (-2.0 * self.even().ln()).sqrt() * (std::f32::consts::TAU * self.even()).cos()
    }
}

/// Looks at `reach` frames back, itself included
struct Mix {
    m: Matrix,
    reach: usize,
}

impl Mix {
    fn open(w: &Weights, name: &str, out: usize, width: usize, reach: usize) -> Result<Self> {
        Ok(Self {
            m: w.matrix(name, out, width * reach)?,
            reach,
        })
    }
    fn step(&self, w: &Weights, before: &mut Vec<f32>, x: &[f32]) -> Vec<f32> {
        let width = self.m.cols / self.reach;
        before.resize((self.reach - 1) * width, 0.0);
        before.extend_from_slice(x);
        let mut take = Vec::with_capacity(x.len() * self.reach);
        for t in 0..x.len() / width {
            take.extend_from_slice(&before[t * width..][..self.m.cols]);
        }
        before.drain(..x.len());
        self.m.times(w, &take)
    }
}

/// Each frame becomes several, which reach into those of the next one
struct Spread {
    m: Matrix,
    plus: Vec<f32>,
    times: usize,
}

impl Spread {
    fn step(&self, w: &Weights, tail: &mut Vec<f32>, x: &[f32]) -> Vec<f32> {
        let half = self.times * self.plus.len();
        tail.resize(half, 0.0);
        let y = self.m.times(w, x);
        let mut out = Vec::with_capacity(y.len() / 2);
        for f in y.chunks_exact(half * 2) {
            let (now, later) = f.split_at(half);
            add(tail, now);
            out.append(tail);
            tail.extend_from_slice(later);
        }
        out.chunks_exact_mut(self.plus.len())
            .for_each(|f| add(f, &self.plus));
        out
    }
}

/// From sketches to sound
struct Mouth {
    first: Matrix,
    /// For each of the numbers how it spreads over the next frames
    slow: Vec<f32>,
    frames: usize,
    layers: Layers,
    open: Mix,
    stages: Vec<(Spread, Mix, Matrix)>,
    close: Mix,
}

/// What the mouth remembers of what it said
#[derive(Default)]
struct Spoken {
    slow: Vec<f32>,
    past: Past,
    open: Vec<f32>,
    stages: Vec<[Vec<f32>; 2]>,
    close: Vec<f32>,
}

impl Mouth {
    fn open(w: &Weights) -> Result<Self> {
        let (width, frames) = (w.number("width")?, w.number("mouth.frames")?);
        let times = |i: usize| w.number(&format!("mouth.times.{i}"));
        let mut stages = Vec::new();
        let mut from = width;
        for i in 0..w.number("mouth.stages")? {
            let to = from / 2;
            let p = |s: &str| format!("mouth.{i}.{s}");
            stages.push((
                Spread {
                    m: w.matrix(&p("spread"), to * 2 * times(i)?, from)?,
                    plus: w.floats(&p("plus"), to)?,
                    times: times(i)?,
                },
                Mix::open(w, &p("mix"), to / 2, to, 3)?,
                w.matrix(&p("out"), to, to / 2)?,
            ));
            from = to;
        }
        let m = Self {
            first: w.matrix("mouth.first", width, SKETCH)?,
            slow: w.floats("mouth.slow", width * frames * 2)?,
            frames,
            layers: Layers::open(w, "lips", w.number("mouth.back")?, true)?,
            open: Mix::open(w, "mouth.open", width, width, 7)?,
            stages,
            close: Mix::open(w, "mouth.close", 1, from, 3)?,
        };
        if m.stages.iter().map(|s| s.0.times).product::<usize>() * frames == STEP {
            Ok(m)
        } else {
            Err(wrong("mouth"))
        }
    }

    fn speak(&self, w: &Weights, k: &mut Spoken, sketch: &[f32]) -> Vec<f32> {
        let bend = |x: &mut [f32]| x.iter_mut().for_each(|v| *v = elu(*v));
        let x = self.first.times(w, sketch);
        let width = x.len();
        // One frame becomes sixteen, each number by itself
        k.slow.resize(width * self.frames, 0.0);
        let mut y = std::mem::take(&mut k.slow);
        y.resize(width * self.frames * 2, 0.0);
        for (y, by) in y.chunks_exact_mut(width).zip(self.slow.chunks_exact(width)) {
            for ((y, by), x) in y.iter_mut().zip(by).zip(&x) {
                *y += by * x;
            }
        }
        k.slow = y.split_off(width * self.frames);
        let mut x = y;
        self.layers.step(w, &mut k.past, &mut x);
        let mut x = self.open.step(w, &mut k.open, &x);
        k.stages.resize_with(self.stages.len(), Default::default);
        for ((spread, mix, out), k) in self.stages.iter().zip(&mut k.stages) {
            bend(&mut x);
            x = spread.step(w, &mut k[0], &x);
            let mut y = x.clone();
            bend(&mut y);
            let mut y = mix.step(w, &mut k[1], &y);
            bend(&mut y);
            add(&mut x, &out.times(w, &y));
        }
        bend(&mut x);
        self.close.step(w, &mut k.close, &x)
    }

    /// Products of two numbers for a second of sound
    #[allow(clippy::cast_precision_loss)]
    fn work(&self) -> f64 {
        let n = |m: &Matrix| (m.rows * m.cols) as f64;
        let mut each = 12.5 * self.frames as f64;
        let mut all = n(&self.first) * 12.5 + each * (self.layers.work() + n(&self.open.m));
        for (spread, mix, out) in &self.stages {
            all += each * n(&spread.m);
            each *= spread.times as f64;
            all += each * (n(&mix.m) + n(out));
        }
        all + each * n(&self.close.m)
    }
}

/// Letters in the pieces the network knows: of all ways to cut a text into them, the likeliest.
struct Letters {
    all: HashMap<String, (usize, f32)>,
    count: usize,
    /// The piece for byte 0, if bytes have pieces. Anything there is no piece for goes in by its bytes
    bytes: usize,
    longest: usize,
}

impl Letters {
    fn open(w: &Weights) -> Result<Self> {
        let text = std::str::from_utf8(w.raw("letters")?).map_err(|_| wrong("letters"))?;
        let lines: Vec<&str> = text.split('\n').collect();
        let chances = w.floats("chances", lines.len())?;
        let all: HashMap<String, (usize, f32)> = lines
            .iter()
            .zip(chances)
            .enumerate()
            .filter(|(_, (t, _))| !t.is_empty())
            .map(|(i, (t, c))| ((*t).to_string(), (i, c)))
            .collect();
        let longest = all.keys().map(String::len).max().unwrap_or(0);
        Ok(Self {
            all,
            count: lines.len() + 1,
            bytes: w.number("bytes")?,
            longest,
        })
    }

    fn count(&self) -> usize {
        self.count
    }

    fn spell(&self, text: &str) -> Vec<usize> {
        let text: String = std::iter::once(' ')
            .chain(text.chars())
            .map(|c| if c.is_whitespace() { ' ' } else { c })
            .collect();
        // For each place the best way to it: how likely, from where, and by which piece
        let mut best: Vec<(f32, usize, Option<usize>)> =
            vec![(f32::NEG_INFINITY, 0, None); text.len() + 1];
        best[0].0 = 0.0;
        for (i, c) in text.char_indices() {
            let (so_far, ..) = best[i];
            for to in
                (i + 1..=(i + self.longest).min(text.len())).filter(|t| text.is_char_boundary(*t))
            {
                if let Some((n, chance)) = self.all.get(&text[i..to]) {
                    if so_far + chance > best[to].0 {
                        best[to] = (so_far + chance, i, Some(*n));
                    }
                }
            }
            let to = i + c.len_utf8();
            if best[to].0 == f32::NEG_INFINITY {
                best[to] = (so_far - 30.0, i, None);
            }
        }
        let (mut out, mut at) = (Vec::new(), text.len());
        while at > 0 {
            let (_, from, piece) = best[at];
            match piece {
                Some(n) => out.push(n),
                None => out.extend(
                    text[from..at]
                        .bytes()
                        .rev()
                        .map(|b| self.bytes + usize::from(b)),
                ),
            }
            at = from;
        }
        out.reverse();
        out
    }
}

/// For proving the sums, and for the converter
impl Voice {
    /// What hearing the voice leaves behind: for each layer its keys and then its values
    pub fn heard(&self) -> Vec<f32> {
        self.heard
            .kept
            .iter()
            .flat_map(|k| [&k.keys[..], &k.values[..]].concat())
            .collect()
    }

    pub fn spell(&self, text: &str) -> Vec<usize> {
        self.letters.spell(text)
    }
}
