//! From sound to frames of meaning, as it comes in: 80 samples make a short frame, four of those make a frame of
//! 20 ms, and each layer looks 16 frames back and at most 3 ahead. So what was worked out never changes, and what
//! comes out is the same whether the sound arrived in pieces or all at once.

use std::io::Result;

use crate::maths::{add, add_scaled, dot, gelu, norm, silu, softmax};
use crate::weights::{Matrix, Weights};

/// Samples in the shortest frame: 5 ms
pub const SHORT: usize = 80;
/// Short frames that go into one step of the two that halve the rate
const REACH: usize = 5;

struct Layer {
    before: Vec<f32>,
    ask: Matrix,
    key: Matrix,
    value: Matrix,
    out: Matrix,
    after: Vec<f32>,
    wide: Matrix,
    narrow: Matrix,
    back: usize,
    ahead: usize,
}

pub struct Encoder {
    squash: f32,
    first: Matrix,
    halve: [Matrix; 2],
    layers: Vec<Layer>,
    last: Vec<f32>,
    pub width: usize,
    heads: usize,
}

/// One halving: the last frames that came in, and how many there were
#[derive(Clone, Default)]
struct Half {
    held: Vec<f32>,
    seen: usize,
}

#[derive(Clone, Default)]
struct Kept {
    keys: Vec<f32>,
    values: Vec<f32>,
    /// The number of the first frame in `keys`
    from: usize,
    seen: usize,
    /// Frames that wait for the ones after them
    asks: Vec<f32>,
    frames: Vec<f32>,
    done: usize,
}

/// What has been heard so far of one recording
#[derive(Clone, Default)]
pub struct Hearing {
    samples: Vec<f32>,
    halves: [Half; 2],
    layers: Vec<Kept>,
}

impl Encoder {
    pub fn open(w: &Weights) -> Result<Self> {
        let width = w.number("encoder_width")?;
        let heads = w.number("heads")?;
        let (inner, deep) = (heads * w.number("head_width")?, w.number("encoder_inner")?);
        let n = w.number("encoder_layers")?;
        // The file keeps the gammas with their one already added
        let layers = (0..n)
            .map(|i| {
                let p = |s: &str| format!("encoder.{i}.{s}");
                let window = &w.about["windows"][i];
                let side = |k: usize| window[k].as_u64().and_then(|v| usize::try_from(v).ok());
                let (Some(back @ 1..=4096), Some(ahead @ 0..=4096)) = (side(0), side(1)) else {
                    return Err(crate::weights::wrong("windows"));
                };
                Ok(Layer {
                    before: w.floats(&p("before"), width)?,
                    ask: w.matrix(&p("ask"), inner, width)?,
                    key: w.matrix(&p("key"), inner, width)?,
                    value: w.matrix(&p("value"), inner, width)?,
                    out: w.matrix(&p("out"), width, inner)?,
                    after: w.floats(&p("after"), width)?,
                    wide: w.matrix(&p("wide"), deep, width)?,
                    narrow: w.matrix(&p("narrow"), width, deep)?,
                    back,
                    // "4 ahead" counts the frame itself, as in the published settings
                    ahead: ahead.saturating_sub(1),
                })
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Self {
            squash: w.floats("squash", 1)?[0],
            first: w.matrix("first", width, SHORT)?,
            halve: [
                w.matrix("halve.0", width * 2, width * REACH)?,
                w.matrix("halve.1", width, width * 2 * REACH)?,
            ],
            layers,
            last: w.floats("encoder.last", width)?,
            width,
            heads,
        })
    }

    /// Products of two numbers for a second of sound.
    #[allow(clippy::cast_precision_loss)]
    pub fn work(&self) -> f64 {
        let n = |m: &Matrix| (m.rows * m.cols) as f64;
        let layer =
            |l: &Layer| n(&l.ask) + n(&l.key) + n(&l.value) + n(&l.out) + n(&l.wide) + n(&l.narrow);
        200.0 * n(&self.first)
            + 100.0 * n(&self.halve[0])
            + 50.0 * n(&self.halve[1])
            + 50.0 * self.layers.iter().map(layer).sum::<f64>()
    }

    /// Takes in more sound and gives the frames that are finished. `end`: there is no more.
    pub fn hear(&self, w: &Weights, h: &mut Hearing, sound: &[f32], end: bool) -> Vec<f32> {
        h.layers.resize_with(self.layers.len(), Kept::default);
        let x = self.front(w, &mut h.samples, &mut h.halves, sound, end);
        self.through(w, &self.layers, &mut h.layers, x, end)
    }

    /// A whole recording, on two cores: one does the first layers, the other the rest, a second of sound apart.
    /// `done` gets the frames as they are ready and says whether to go on.
    pub fn hear_all(&self, w: &Weights, sound: &[f32], mut done: impl FnMut(Vec<f32>) -> bool) {
        let mut h = Hearing::default();
        h.layers.resize_with(self.layers.len(), Kept::default);
        // The front is worth about one layer and a half
        let half = (self.layers.len() / 2).saturating_sub(1);
        let (mut a, mut b) = (h.layers.split_off(half), h.layers);
        std::mem::swap(&mut a, &mut b);
        let (tell, next) = std::sync::mpsc::sync_channel(4);
        std::thread::scope(|s| {
            s.spawn(move || {
                let pieces = sound.chunks(SHORT * 200);
                let last = pieces.len().saturating_sub(1);
                for (i, piece) in pieces.enumerate() {
                    let x = self.front(w, &mut h.samples, &mut h.halves, piece, i == last);
                    let x = self.through(w, &self.layers[..half], &mut a, x, i == last);
                    if tell.send((x, i == last)).is_err() {
                        break;
                    }
                }
            });
            for (x, end) in next {
                if !done(self.through(w, &self.layers[half..], &mut b, x, end)) {
                    break;
                }
            }
        });
    }

    fn front(
        &self,
        w: &Weights,
        samples: &mut Vec<f32>,
        halves: &mut [Half; 2],
        sound: &[f32],
        end: bool,
    ) -> Vec<f32> {
        let mut x = self.short_frames(w, samples, sound, end);
        for (i, (m, half)) in self.halve.iter().zip(halves).enumerate() {
            x = half.step(w, m, &x);
            if i == 0 {
                x.iter_mut().for_each(|v| *v = silu(*v));
            }
        }
        x
    }

    /// Through some of the layers, and after the very last one the closing normalisation
    fn through(
        &self,
        w: &Weights,
        layers: &[Layer],
        kept: &mut [Kept],
        mut x: Vec<f32>,
        end: bool,
    ) -> Vec<f32> {
        for (l, kept) in layers.iter().zip(kept) {
            x = l.step(w, kept, x, self.heads, end);
        }
        if layers.as_ptr_range().end == self.layers.as_ptr_range().end {
            x.chunks_exact_mut(self.width)
                .for_each(|f| norm(f, &self.last));
        }
        x
    }

    #[allow(clippy::cast_precision_loss)]
    fn short_frames(&self, w: &Weights, held: &mut Vec<f32>, sound: &[f32], end: bool) -> Vec<f32> {
        held.extend_from_slice(sound);
        let whole = held.len() / SHORT * SHORT;
        let mut x = held[..whole].to_vec();
        held.drain(..whole);
        for f in x.as_chunks_mut::<SHORT>().0 {
            let mean = f.iter().sum::<f32>() / SHORT as f32;
            f.iter_mut().for_each(|v| *v -= mean);
            let by = self.squash / (dot(f, f) / SHORT as f32 + 1e-6).sqrt();
            f.iter_mut().for_each(|v| *v = (*v * by).asinh());
        }
        let mut x = self.first.times(w, &x);
        x.iter_mut().for_each(|v| *v = silu(*v));
        if end && !held.is_empty() {
            // A piece of a frame counts as an empty one
            x.resize(x.len() + self.width, 0.0);
            held.clear();
        }
        x
    }
}

impl Half {
    /// Every second frame, each made from itself and the four before it. Nothing comes before the first.
    fn step(&mut self, w: &Weights, m: &Matrix, x: &[f32]) -> Vec<f32> {
        let wide = m.cols / REACH;
        if self.held.is_empty() {
            self.held.resize(wide * (REACH - 1), 0.0);
        }
        self.held.extend_from_slice(x);
        let n = x.len() / wide;
        let mut take = Vec::with_capacity(n.div_ceil(2) * m.cols);
        for i in (0..n).filter(|i| (self.seen + i).is_multiple_of(2)) {
            take.extend_from_slice(&self.held[i * wide..][..m.cols]);
        }
        self.seen += n;
        self.held.drain(..n * wide);
        m.times(w, &take)
    }
}

impl Layer {
    fn step(&self, w: &Weights, k: &mut Kept, x: Vec<f32>, heads: usize, end: bool) -> Vec<f32> {
        let (width, inner) = (self.key.cols, self.key.rows);
        let mut n = x.clone();
        for f in n.chunks_exact_mut(width) {
            norm(f, &self.before);
        }
        k.asks.extend(self.ask.times(w, &n));
        k.keys.extend(self.key.times(w, &n));
        k.values.extend(self.value.times(w, &n));
        k.seen += x.len() / width;
        k.frames.extend(x);
        let ready = if end {
            k.seen
        } else {
            k.seen.saturating_sub(self.ahead)
        };
        let count = ready.saturating_sub(k.done);
        let mut seen = vec![0.0; count * inner];
        for (i, (out, ask)) in seen
            .chunks_exact_mut(inner)
            .zip(k.asks.chunks_exact(inner))
            .enumerate()
        {
            let t = k.done + i;
            let from = (t + 1).saturating_sub(self.back) - k.from;
            let to = (t + self.ahead + 1).min(k.seen) - k.from;
            attend(
                out,
                ask,
                &k.keys[from * inner..to * inner],
                &k.values[from * inner..to * inner],
                heads,
            );
        }
        let mut y: Vec<f32> = k.frames.drain(..count * width).collect();
        k.asks.drain(..count * inner);
        k.done += count;
        // Frames nobody will look at again
        let old = (k.done + 1)
            .saturating_sub(self.back)
            .saturating_sub(k.from);
        k.keys.drain(..old * inner);
        k.values.drain(..old * inner);
        k.from += old;

        add(&mut y, &self.out.times(w, &seen));
        let mut n = y.clone();
        for f in n.chunks_exact_mut(width) {
            norm(f, &self.after);
        }
        let mut n = self.wide.times(w, &n);
        n.iter_mut().for_each(|v| *v = gelu(*v));
        add(&mut y, &self.narrow.times(w, &n));
        y
    }
}

/// One frame looks at others, with several heads: `out` becomes the values, weighed by how well each key fits.
#[allow(clippy::cast_precision_loss)]
pub fn attend(out: &mut [f32], ask: &[f32], keys: &[f32], values: &[f32], heads: usize) {
    let inner = ask.len();
    let one = inner / heads;
    let by = 1.0 / (one as f32).sqrt();
    let mut fit = Vec::with_capacity(keys.len() / inner);
    for h in 0..heads {
        let part = h * one..(h + 1) * one;
        let ask = &ask[part.clone()];
        fit.clear();
        fit.extend(
            keys.chunks_exact(inner)
                .map(|k| dot(ask, &k[part.clone()]) * by),
        );
        softmax(&mut fit);
        let out = &mut out[part.clone()];
        out.fill(0.0);
        for (f, v) in fit.iter().zip(values.chunks_exact(inner)) {
            add_scaled(out, *f, &v[part.clone()]);
        }
    }
}
