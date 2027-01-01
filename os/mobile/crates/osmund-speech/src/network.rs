//! The network between sound and words: a Zipformer. Six stacks of layers work at their own pace, from every 20 ms
//! to every 160 ms, and what they find is laid over each other again.
//!
//! It can hear a recording whole, every frame looking at all others, or in pieces of 320 ms that look back 2.5
//! seconds. The first is better and gives the final words. The second is for showing words while they are said.

use std::io::Result;

use crate::front::Norm;
use crate::maths::{add, add_scaled, dot, sigmoid, softmax, swoosh_l, swoosh_r, tanh};
use crate::weights::{Matrix, Weights};

/// Frames of 20 ms in one piece of live sound, and how many frames before it are looked at
pub const PIECE: usize = 16;
const BACK: usize = 128;

struct Forward {
    wide: Matrix,
    narrow: Matrix,
}

/// Mixes each channel along time: one part only looks back, the other at the whole piece.
struct Mix {
    gates: Matrix,
    back: Vec<f32>,
    back_plus: Vec<f32>,
    around: Vec<f32>,
    around_plus: Vec<f32>,
    /// What the edges of a piece count for
    edges: [Vec<f32>; 2],
    out: Matrix,
    reach: usize,
}

struct Layer {
    look: Matrix,
    places: Matrix,
    forward: [Forward; 3],
    gated: Matrix,
    gated_out: Matrix,
    values: [Matrix; 2],
    values_out: [Matrix; 2],
    mix: [Mix; 2],
    norm: Norm,
    halfway: Vec<f32>,
    bypass: Vec<f32>,
    heads: usize,
    ask: usize,
    place: usize,
}

struct Stack {
    layers: Vec<Layer>,
    width: usize,
    /// Frames that become one, and how much each of them counts
    slow: usize,
    shares: Vec<f32>,
    bypass: Vec<f32>,
}

pub struct Network {
    stacks: Vec<Stack>,
    shares: Vec<f32>,
    pub width: usize,
}

/// What a layer remembers from the pieces before
#[derive(Clone, Default)]
struct Memory {
    keys: Vec<f32>,
    gated: Vec<f32>,
    values: [Vec<f32>; 2],
    mix: [Vec<f32>; 2],
}

/// What the network remembers of live sound
#[derive(Clone, Default)]
pub struct Live(Vec<Memory>);

/// Who looks at whom: for each head and frame, how much of each frame (those remembered first)
struct Looks {
    by: Vec<f32>,
    heads: usize,
    to: usize,
}

const PLACE: usize = 48;

/// Where one frame is from another, in a form that tells near ones well apart and far ones roughly.
#[allow(clippy::cast_precision_loss)]
fn place(far: f32) -> [f32; PLACE] {
    let root = (PLACE as f32).sqrt();
    let near = root * far.signum() * ((far.abs() + root).ln() - root.ln());
    let near = if far == 0.0 { 0.0 } else { near };
    let angle = (near / (PLACE as f32 / std::f32::consts::TAU)).atan();
    let mut p = [0.0; PLACE];
    for (i, p) in p.as_chunks_mut::<2>().0.iter_mut().enumerate() {
        let a = angle * (i + 1) as f32;
        *p = [a.cos(), a.sin()];
    }
    p[PLACE - 1] = 1.0;
    p
}

impl Forward {
    fn open(w: &Weights, name: &str, width: usize, deep: usize) -> Result<Self> {
        Ok(Self {
            wide: w.matrix(&format!("{name}.wide"), deep, width)?,
            narrow: w.matrix(&format!("{name}.narrow"), width, deep)?,
        })
    }
    fn add_to(&self, w: &Weights, x: &mut [f32]) {
        let mut y = self.wide.times(w, x);
        y.iter_mut().for_each(|v| *v = swoosh_l(*v));
        add(x, &self.narrow.times(w, &y));
    }
}

impl Mix {
    fn open(w: &Weights, name: &str, width: usize, reach: usize) -> Result<Self> {
        let f = |s: &str, n: usize| w.floats(&format!("{name}.{s}"), n * width);
        Ok(Self {
            gates: w.matrix(&format!("{name}.gates"), width * 2, width)?,
            back: f("back", reach.div_ceil(2))?,
            back_plus: f("back.bias", 1)?,
            around: f("around", reach)?,
            around_plus: f("around.bias", 1)?,
            edges: [f("edge.0", reach)?, f("edge.1", reach)?],
            out: w.matrix(&format!("{name}.out"), width, width)?,
            reach,
        })
    }

    fn add_to(&self, w: &Weights, x: &mut [f32], before: &mut Vec<f32>) {
        let width = self.out.rows;
        let y = self.gates.times(w, x);
        before.resize(self.reach / 2 * width, 0.0);
        let mut all = std::mem::take(before);
        for f in y.chunks_exact(width * 2) {
            let (v, gate) = f.split_at(width);
            all.extend(v.iter().zip(gate).map(|(v, g)| v * sigmoid(*g)));
        }
        let half = self.reach / 2;
        let n = x.len() / width;
        let now = &all[half * width..];
        let mut out = vec![0.0; x.len()];
        for (t, out) in out.chunks_exact_mut(width).enumerate() {
            out.copy_from_slice(&self.around_plus);
            for k in (half.saturating_sub(t))..self.reach.min(n + half - t) {
                let (by, x) = (
                    &self.around[k * width..],
                    &now[(t + k - half) * width..][..width],
                );
                for ((o, b), x) in out.iter_mut().zip(by).zip(x) {
                    *o += b * x;
                }
            }
            // Near its start and its end a piece has nothing beyond to go by
            let left = (t < self.reach).then(|| &self.edges[0][t * width..][..width]);
            let right = (n - t <= self.reach)
                .then(|| &self.edges[1][(self.reach - (n - t)) * width..][..width]);
            for (i, o) in out.iter_mut().enumerate() {
                *o *= 1.0 + left.map_or(0.0, |e| e[i]) + right.map_or(0.0, |e| e[i]);
            }
            add(out, &self.back_plus);
            for k in 0..=half {
                let (by, x) = (&self.back[k * width..], &all[(t + k) * width..][..width]);
                for ((o, b), x) in out.iter_mut().zip(by).zip(x) {
                    *o += b * x;
                }
            }
            out.iter_mut().for_each(|v| *v = swoosh_r(*v));
        }
        add(x, &self.out.times(w, &out));
        *before = all.split_off(n * width);
    }
}

impl Layer {
    #[allow(clippy::too_many_arguments)]
    fn open(w: &Weights, name: &str, stack: usize, width: usize) -> Result<Self> {
        let n = |s: &str| w.number(&format!("stack.{stack}.{s}"));
        let (heads, deep, reach) = (n("heads")?, n("inner")?, n("reach")?);
        let (ask, value, place) = (w.number("ask")?, w.number("value")?, w.number("place")?);
        let p = |s: &str| format!("{name}.{s}");
        let forward =
            |i: usize| Forward::open(w, &p(&format!("forward.{i}")), width, deep * (3 + i) / 4);
        let values = |i: usize| w.matrix(&p(&format!("values.{i}")), heads * value, width);
        let values_out = |i: usize| w.matrix(&p(&format!("values_out.{i}")), width, heads * value);
        let mix = |i: usize| Mix::open(w, &p(&format!("mix.{i}")), width, reach);
        Ok(Self {
            look: w.matrix(&p("look"), heads * (2 * ask + place), width)?,
            places: w.matrix(&p("places"), heads * place, PLACE)?,
            forward: [forward(0)?, forward(1)?, forward(2)?],
            gated: w.matrix(&p("gated"), width * 3 / 4 * 3, width)?,
            gated_out: w.matrix(&p("gated_out"), width, width * 3 / 4)?,
            values: [values(0)?, values(1)?],
            values_out: [values_out(0)?, values_out(1)?],
            mix: [mix(0)?, mix(1)?],
            norm: Norm::open(w, &p("norm"), width)?,
            halfway: w.floats(&p("halfway"), width)?,
            bypass: w.floats(&p("bypass"), width)?,
            heads,
            ask,
            place,
        })
    }

    #[allow(clippy::cast_precision_loss)]
    fn looks(&self, w: &Weights, x: &[f32], keys: &mut Vec<f32>, back: usize) -> Looks {
        let n = x.len() / self.look.cols;
        let (heads, ask, place_wide) = (self.heads, self.ask, self.place);
        let y = self.look.times(w, x);
        let long = heads * ask;
        let before = keys.len() / long;
        for f in y.chunks_exact(self.look.rows) {
            keys.extend_from_slice(&f[long..2 * long]);
        }
        let to = before + n;
        // From the furthest frame back to the furthest ahead
        let far: Vec<f32> = (0..to + n - 1)
            .flat_map(|i| place(i as f32 - (to - 1) as f32))
            .collect();
        let far = self.places.times(w, &far);
        let mut by = vec![0.0; heads * n * to];
        for h in 0..heads {
            for (t, f) in y.chunks_exact(self.look.rows).enumerate() {
                let q = &f[h * ask..][..ask];
                let p = &f[2 * long + h * place_wide..][..place_wide];
                let row = &mut by[(h * n + t) * to..][..to];
                for (s, (v, k)) in row.iter_mut().zip(keys.chunks_exact(long)).enumerate() {
                    let apart = s + n - 1 - t;
                    *v = dot(q, &k[h * ask..][..ask])
                        + dot(
                            p,
                            &far[apart * heads * place_wide + h * place_wide..][..place_wide],
                        );
                }
                softmax(row);
            }
        }
        forget(keys, long, back);
        Looks { by, heads, to }
    }

    fn step(&self, w: &Weights, x: &mut [f32], m: &mut Memory, back: usize) {
        let first = x.to_vec();
        let looks = self.looks(w, x, &mut m.keys, back);
        self.forward[0].add_to(w, x);

        // One head's looks, over many channels, with a gate before and after
        let wide = self.gated_out.cols;
        let y = self.gated.times(w, x);
        let mut after = Vec::with_capacity(y.len() / 3);
        for f in y.chunks_exact(wide * 3) {
            let (s, rest) = f.split_at(wide);
            let (v, g) = rest.split_at(wide);
            m.gated.extend(s.iter().zip(v).map(|(s, v)| tanh(*s) * v));
            after.extend_from_slice(g);
        }
        let mut y = looks.gather(&m.gated, wide, 1);
        y.iter_mut().zip(&after).for_each(|(y, g)| *y *= g);
        add(x, &self.gated_out.times(w, &y));
        forget(&mut m.gated, wide, back);

        for i in 0..2 {
            m.values[i].extend(self.values[i].times(w, x));
            let wide = self.values[i].rows;
            let y = looks.gather(&m.values[i], wide, looks.heads);
            add(x, &self.values_out[i].times(w, &y));
            forget(&mut m.values[i], wide, back);
            self.mix[i].add_to(w, x, &mut m.mix[i]);
            self.forward[i + 1].add_to(w, x);
            if i == 0 {
                between(x, &first, &self.halfway);
            }
        }
        self.norm.apply(x);
        between(x, &first, &self.bypass);
    }

    #[allow(clippy::cast_precision_loss)]
    fn work(&self) -> f64 {
        let n = |m: &Matrix| (m.rows * m.cols) as f64;
        let all = [&self.look, &self.gated, &self.gated_out]
            .map(n)
            .iter()
            .sum::<f64>();
        let two = |m: &[Matrix; 2]| m.iter().map(n).sum::<f64>();
        all + two(&self.values)
            + two(&self.values_out)
            + self
                .forward
                .iter()
                .map(|f| n(&f.wide) + n(&f.narrow))
                .sum::<f64>()
            + self
                .mix
                .iter()
                .map(|m| n(&m.gates) + n(&m.out) + (m.back.len() + m.around.len()) as f64)
                .sum::<f64>()
    }
}

/// Keeps the last `back` rows.
fn forget(x: &mut Vec<f32>, wide: usize, back: usize) {
    let old = (x.len() / wide).saturating_sub(back);
    x.drain(..old * wide);
}

/// `x` moves from `first` towards itself, each channel by its own share.
fn between(x: &mut [f32], first: &[f32], share: &[f32]) {
    for (x, f) in x
        .chunks_exact_mut(share.len())
        .zip(first.chunks_exact(share.len()))
    {
        for ((x, f), s) in x.iter_mut().zip(f).zip(share) {
            *x = f + (*x - f) * s;
        }
    }
}

impl Looks {
    /// What each frame sees of `x`, whose channels are divided among the first `heads` heads
    fn gather(&self, x: &[f32], wide: usize, heads: usize) -> Vec<f32> {
        let n = self.by.len() / self.heads / self.to;
        let one = wide / heads;
        let mut out = vec![0.0; n * wide];
        for (t, out) in out.chunks_exact_mut(wide).enumerate() {
            for (h, out) in out.chunks_exact_mut(one).enumerate() {
                let by = &self.by[(h * n + t) * self.to..][..self.to];
                for (b, x) in by.iter().zip(x.chunks_exact(wide)) {
                    add_scaled(out, *b, &x[h * one..][..one]);
                }
            }
        }
        out
    }
}

/// Several frames become one. The last counts for those that are missing at the end.
fn slower(x: &[f32], wide: usize, shares: &[f32]) -> Vec<f32> {
    let n = x.len() / wide;
    let mut out = vec![0.0; n.div_ceil(shares.len()) * wide];
    for (i, out) in out.chunks_exact_mut(wide).enumerate() {
        for (k, s) in shares.iter().enumerate() {
            add_scaled(
                out,
                *s,
                &x[(i * shares.len() + k).min(n - 1) * wide..][..wide],
            );
        }
    }
    out
}

impl Network {
    pub fn open(w: &Weights) -> Result<Self> {
        let mut stacks = Vec::new();
        for i in 0..w.number("stacks")? {
            let n = |s: &str| w.number(&format!("stack.{i}.{s}"));
            let (width, slow) = (n("width")?, n("slow")?);
            stacks.push(Stack {
                layers: (0..n("layers")?)
                    .map(|l| Layer::open(w, &format!("stack.{i}.{l}"), i, width))
                    .collect::<Result<_>>()?,
                shares: if slow > 1 {
                    w.floats(&format!("stack.{i}.shares"), slow)?
                } else {
                    vec![1.0]
                },
                bypass: if slow > 1 {
                    w.floats(&format!("stack.{i}.bypass"), width)?
                } else {
                    Vec::new()
                },
                width,
                slow,
            });
        }
        let width = stacks.iter().map(|s| s.width).max().unwrap_or(0);
        Ok(Self {
            stacks,
            shares: w.floats("shares", 2)?,
            width,
        })
    }

    /// How wide the frames are that go in
    pub fn first(&self) -> usize {
        self.stacks.first().map_or(1, |s| s.width)
    }

    /// Frames of 20 ms to frames of 40 ms. With `live`, `x` is one piece and what came before is remembered.
    pub fn hear(&self, w: &Weights, x: Vec<f32>, live: Option<&mut Live>) -> Vec<f32> {
        let mut once = Live::default();
        let back = if live.is_some() { BACK } else { 0 };
        let memory = &mut live.unwrap_or(&mut once).0;
        memory.resize_with(
            self.stacks.iter().map(|s| s.layers.len()).sum(),
            Memory::default,
        );
        let mut memory = memory.iter_mut();
        let n = x.len() / self.stacks[0].width;
        if n == 0 {
            return Vec::new();
        }
        let mut x = x;
        let mut all = vec![0.0; n * self.width];
        for s in &self.stacks {
            let old = x.len() / n;
            // Channels the stack doesn't have go, and new ones begin empty
            let mut y = vec![0.0; n * s.width];
            for (y, x) in y.chunks_exact_mut(s.width).zip(x.chunks_exact(old)) {
                let same = old.min(s.width);
                y[..same].copy_from_slice(&x[..same]);
            }
            let first = (s.slow > 1).then(|| y.clone());
            if s.slow > 1 {
                y = slower(&y, s.width, &s.shares);
            }
            for (l, m) in s.layers.iter().zip(&mut memory) {
                l.step(w, &mut y, m, back / s.slow);
            }
            if let Some(first) = first {
                let mut up = Vec::with_capacity(first.len());
                for t in 0..n {
                    up.extend_from_slice(&y[t / s.slow * s.width..][..s.width]);
                }
                between(&mut up, &first, &s.bypass);
                y = up;
            }
            // Each channel as the last stack that has it leaves it
            for (a, y) in all
                .chunks_exact_mut(self.width)
                .zip(y.chunks_exact(s.width))
            {
                a[..s.width].copy_from_slice(y);
            }
            x = y;
        }
        slower(&all, self.width, &self.shares)
    }

    /// Products of two numbers for a second of sound, without those of looks, which grow with its length
    #[allow(clippy::cast_precision_loss)]
    pub fn work(&self) -> f64 {
        self.stacks
            .iter()
            .map(|s| 50.0 / s.slow as f64 * s.layers.iter().map(Layer::work).sum::<f64>())
            .sum()
    }
}
