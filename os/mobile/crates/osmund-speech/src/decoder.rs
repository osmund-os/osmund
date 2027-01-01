//! From frames to words, a piece of a word at a time. Several guesses can go on side by side (`lean` of them);
//! names the owner is likely to say get a little help, which is taken back if the rest of the name doesn't follow.

use std::io::Result;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use crate::encoder::attend;
use crate::maths::{add, log_softmax, norm, silu};
use crate::names::{Names, NOWHERE};
use crate::weights::{Matrix, Weights};

pub const START: u32 = 1;
pub const END: u32 = 2;
/// The published limit: nobody says more pieces than this in a second. It ends a loop of the same words
const PIECES: f32 = 6.5;

struct Layer {
    before: Vec<f32>,
    ask: Matrix,
    key: Matrix,
    value: Matrix,
    out: Matrix,
    between: Vec<f32>,
    far_ask: Matrix,
    far_key: Matrix,
    far_value: Matrix,
    far_out: Matrix,
    after: Vec<f32>,
    wide: Matrix,
    narrow: Matrix,
}

pub struct Decoder {
    places: Matrix,
    fit: Option<Matrix>,
    words: Matrix,
    layers: Vec<Layer>,
    last: Vec<f32>,
    choose: Matrix,
    width: usize,
    heads: usize,
    turn: usize,
}

/// The sound, as each layer wants to see it
#[derive(Clone, Default)]
pub struct Sound {
    keys: Vec<Vec<f32>>,
    values: Vec<Vec<f32>>,
    pub frames: usize,
}

/// One guess at the words so far
#[derive(Clone)]
pub struct Guess {
    pub pieces: Vec<u32>,
    /// How likely, as a logarithm, with the help for names
    score: f32,
    help: f32,
    /// Where in which name it is
    at: u32,
    keys: Vec<Vec<f32>>,
    values: Vec<Vec<f32>>,
}

impl Guess {
    fn per_piece(&self) -> f32 {
        #[allow(clippy::cast_precision_loss)]
        let n = self.pieces.len() as f32 + 1.0;
        self.score / n
    }
}

impl Decoder {
    pub fn open(w: &Weights) -> Result<Self> {
        let (width, heads, head) = (
            w.number("decoder_width")?,
            w.number("heads")?,
            w.number("head_width")?,
        );
        let (inner, deep, words) = (
            heads * head,
            w.number("decoder_inner")?,
            w.number("pieces")?,
        );
        let from = w.number("encoder_width")?;
        let layers = (0..w.number("decoder_layers")?)
            .map(|i| {
                let p = |s: &str| format!("decoder.{i}.{s}");
                Ok(Layer {
                    before: w.floats(&p("before"), width)?,
                    ask: w.matrix(&p("ask"), inner, width)?,
                    key: w.matrix(&p("key"), inner, width)?,
                    value: w.matrix(&p("value"), inner, width)?,
                    out: w.matrix(&p("out"), width, inner)?,
                    between: w.floats(&p("between"), width)?,
                    far_ask: w.matrix(&p("far_ask"), inner, width)?,
                    far_key: w.matrix(&p("far_key"), inner, width)?,
                    far_value: w.matrix(&p("far_value"), inner, width)?,
                    far_out: w.matrix(&p("far_out"), width, inner)?,
                    after: w.floats(&p("after"), width)?,
                    wide: w.matrix(&p("wide"), deep * 2, width)?,
                    narrow: w.matrix(&p("narrow"), width, deep)?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Self {
            places: w.matrix("places", w.number("longest")?, from)?,
            fit: if from == width {
                None
            } else {
                Some(w.matrix("fit", width, from)?)
            },
            words: w.matrix("words", words, width)?,
            layers,
            last: w.floats("decoder.last", width)?,
            choose: w.matrix("choose", words, width)?,
            width,
            heads,
            turn: w.number("turn")?,
        })
    }

    /// The most frames one recording can have
    pub fn longest(&self) -> usize {
        self.places.rows
    }

    /// Products of two numbers for one piece of a word
    #[allow(clippy::cast_precision_loss)]
    pub fn work(&self) -> f64 {
        let n = |m: &Matrix| (m.rows * m.cols) as f64;
        let layer = |l: &Layer| {
            [
                &l.ask, &l.key, &l.value, &l.out, &l.far_ask, &l.far_out, &l.wide, &l.narrow,
            ]
            .into_iter()
            .map(n)
            .sum::<f64>()
        };
        n(&self.choose) + self.layers.iter().map(layer).sum::<f64>()
    }

    /// And for one frame of sound
    #[allow(clippy::cast_precision_loss)]
    pub fn work_to_hear(&self) -> f64 {
        let n = |m: &Matrix| (m.rows * m.cols) as f64;
        self.fit.as_ref().map_or(0.0, n)
            + self
                .layers
                .iter()
                .map(|l| n(&l.far_key) + n(&l.far_value))
                .sum::<f64>()
    }

    pub fn scores(&self, w: &Weights, s: &Sound, pieces: &[u32]) -> Vec<Vec<f32>> {
        let mut one = [self.empty()];
        let mut all = vec![self.step(w, s, &mut one)];
        for p in pieces {
            one[0].pieces.push(*p);
            all.push(self.step(w, s, &mut one));
        }
        all
    }

    /// For measuring: `n` steps with `lean` guesses, whatever they say.
    pub fn just(&self, w: &Weights, s: &Sound, lean: usize, n: usize) {
        let mut all = vec![self.empty(); lean];
        for i in 0..n {
            self.step(w, s, &mut all);
            all.iter_mut()
                .for_each(|g| g.pieces.push(300 + u32::try_from(i).unwrap_or(0)));
        }
    }

    /// Adds frames from the encoder.
    pub fn hear(&self, w: &Weights, s: &mut Sound, frames: &[f32]) {
        let wide = self.places.cols;
        let room = self.longest().saturating_sub(s.frames);
        let mut x = frames[..frames.len().min(room * wide)].to_vec();
        for (i, f) in x.chunks_exact_mut(wide).enumerate() {
            add(f, &self.places.row(w, s.frames + i));
        }
        s.frames += x.len() / wide;
        let x = self
            .fit
            .as_ref()
            .map_or_else(|| x.clone(), |m| m.times(w, &x));
        s.keys.resize_with(self.layers.len(), Vec::new);
        s.values.resize_with(self.layers.len(), Vec::new);
        for ((l, k), v) in self.layers.iter().zip(&mut s.keys).zip(&mut s.values) {
            k.extend(l.far_key.times(w, &x));
            v.extend(l.far_value.times(w, &x));
        }
    }

    fn empty(&self) -> Guess {
        let none = vec![Vec::new(); self.layers.len()];
        Guess {
            pieces: Vec::new(),
            score: 0.0,
            help: 0.0,
            at: NOWHERE,
            keys: none.clone(),
            values: none,
        }
    }

    /// Turns what is looked up by its place in the line, two numbers at a time.
    #[allow(clippy::cast_precision_loss)]
    fn turn(&self, x: &mut [f32], place: usize) {
        for head in x.chunks_exact_mut(x.len() / self.heads) {
            for (i, p) in head[..self.turn]
                .as_chunks_mut::<2>()
                .0
                .iter_mut()
                .enumerate()
            {
                let by = place as f32 * 10_000_f32.powf(-2.0 * i as f32 / self.turn as f32);
                let (sin, cos) = by.sin_cos();
                *p = [p[0] * cos - p[1] * sin, p[1] * cos + p[0] * sin];
            }
        }
    }

    /// One piece more for each guess. Gives how likely each next piece is, for each.
    fn step(&self, w: &Weights, s: &Sound, guesses: &mut [Guess]) -> Vec<f32> {
        let mut x = Vec::with_capacity(guesses.len() * self.width);
        for g in guesses.iter() {
            x.extend(
                self.words
                    .row(w, g.pieces.last().map_or(START, |p| *p) as usize),
            );
        }
        for (n, l) in self.layers.iter().enumerate() {
            let normed = |x: &[f32], by: &[f32]| {
                let mut y = x.to_vec();
                y.chunks_exact_mut(self.width).for_each(|f| norm(f, by));
                y
            };
            let y = normed(&x, &l.before);
            let (mut asks, mut keys, values) =
                (l.ask.times(w, &y), l.key.times(w, &y), l.value.times(w, &y));
            let inner = l.ask.rows;
            let mut seen = vec![0.0; asks.len()];
            let rows = asks
                .chunks_exact_mut(inner)
                .zip(keys.chunks_exact_mut(inner))
                .zip(values.chunks_exact(inner));
            for ((out, g), ((ask, key), value)) in seen
                .chunks_exact_mut(inner)
                .zip(guesses.iter_mut())
                .zip(rows)
            {
                self.turn(ask, g.pieces.len());
                self.turn(key, g.pieces.len());
                g.keys[n].extend_from_slice(key);
                g.values[n].extend_from_slice(value);
                attend(out, ask, &g.keys[n], &g.values[n], self.heads);
            }
            add(&mut x, &l.out.times(w, &seen));

            let asks = l.far_ask.times(w, &normed(&x, &l.between));
            for (out, ask) in seen.chunks_exact_mut(inner).zip(asks.chunks_exact(inner)) {
                attend(out, ask, &s.keys[n], &s.values[n], self.heads);
            }
            add(&mut x, &l.far_out.times(w, &seen));

            let y = l.wide.times(w, &normed(&x, &l.after));
            let half = l.wide.rows / 2;
            let mut gated = Vec::with_capacity(y.len() / 2);
            for f in y.chunks_exact(half * 2) {
                let (v, gate) = f.split_at(half);
                gated.extend(v.iter().zip(gate).map(|(v, g)| v * silu(*g)));
            }
            add(&mut x, &l.narrow.times(w, &gated));
        }
        x.chunks_exact_mut(self.width)
            .for_each(|f| norm(f, &self.last));
        let mut all = self.choose.times(w, &x);
        all.chunks_exact_mut(self.choose.rows).for_each(log_softmax);
        all
    }

    /// The words. `lean`: how many guesses go on side by side. None if `stop` was set.
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss
    )]
    pub fn words(
        &self,
        w: &Weights,
        s: &Sound,
        names: &Names,
        lean: usize,
        stop: &Arc<AtomicBool>,
    ) -> Option<Vec<u32>> {
        if s.frames == 0 {
            return Some(Vec::new());
        }
        let most = (s.frames as f32 / 50.0 * PIECES) as usize + 4;
        let mut going = vec![self.empty()];
        let mut finished: Vec<Guess> = Vec::new();
        for _ in 0..most {
            if stop.load(Ordering::Relaxed) {
                return None;
            }
            let all = self.step(w, s, &mut going);
            let mut next: Vec<(usize, u32, f32, f32, u32)> = Vec::new();
            for (i, (g, row)) in going
                .iter()
                .zip(all.chunks_exact(self.choose.rows))
                .enumerate()
            {
                let mut consider = |p: u32| {
                    let (at, help) = if p == END {
                        names.over(g.at)
                    } else {
                        names.follow(g.at, p)
                    };
                    next.push((i, p, g.score + row[p as usize] + help, g.help + help, at));
                };
                let likely = best(row, lean + 1);
                likely.iter().for_each(|p| consider(*p));
                for p in names.could_be(g.at) {
                    // A name has to be possible at all before it is helped
                    if row[*p as usize] > names.least && !likely.contains(p) {
                        consider(*p);
                    }
                }
            }
            next.sort_by(|a, b| b.2.total_cmp(&a.2));
            let mut then = Vec::with_capacity(lean);
            for (i, p, score, help, at) in next.into_iter().take(lean.max(1)) {
                let g = &going[i];
                if p == END {
                    finished.push(Guess {
                        score,
                        help,
                        keys: Vec::new(),
                        values: Vec::new(),
                        ..g.clone()
                    });
                } else {
                    let mut g = g.clone();
                    (g.score, g.help, g.at) = (score, help, at);
                    g.pieces.push(p);
                    then.push(g);
                }
            }
            going = then;
            let top = finished
                .iter()
                .map(Guess::per_piece)
                .fold(f32::NEG_INFINITY, f32::max);
            // One that goes round in circles is as good as finished, without the circles
            for g in going.extract_if(.., |g| circling(&g.pieces)) {
                finished.push(Guess {
                    pieces: straight(g.pieces),
                    keys: Vec::new(),
                    values: Vec::new(),
                    ..g
                });
            }
            going.retain(|g| finished.is_empty() || g.per_piece() > top);
            if going.is_empty() || finished.len() >= lean.max(1) {
                break;
            }
        }
        finished.extend(going);
        finished
            .into_iter()
            .max_by(|a, b| a.per_piece().total_cmp(&b.per_piece()))
            .map(|g| g.pieces)
            .or(Some(Vec::new()))
    }

    /// Goes on from words already settled, always with the likeliest piece: for showing words while they are said.
    pub fn more(
        &self,
        w: &Weights,
        s: &Sound,
        g: &mut Draft,
        stop: &Arc<AtomicBool>,
    ) -> Option<Vec<u32>> {
        let base = g.0.get_or_insert_with(|| self.empty());
        let mut one = [base.clone()];
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            clippy::cast_precision_loss
        )]
        let most = (s.frames as f32 / 50.0 * PIECES) as usize + 4;
        while one[0].pieces.len() < most && !circling(&one[0].pieces) {
            if stop.load(Ordering::Relaxed) {
                return None;
            }
            let row = self.step(w, s, &mut one);
            match best(&row, 1)[0] {
                END => break,
                p => one[0].pieces.push(p),
            }
        }
        let [done] = one;
        Some(self.settle(g, done))
    }

    /// Keeps what two drafts in a row agree on, but for the last pieces: those change with what comes next.
    fn settle(&self, g: &mut Draft, mut now: Guess) -> Vec<u32> {
        let said = now.pieces.clone();
        let same = said
            .iter()
            .zip(&g.1)
            .take_while(|(a, b)| a == b)
            .count()
            .saturating_sub(4);
        let inner = self.layers[0].ask.rows;
        if same > g.0.as_ref().map_or(0, |b| b.pieces.len()) {
            now.pieces.truncate(same);
            for k in now.keys.iter_mut().chain(&mut now.values) {
                k.truncate(same * inner);
            }
            g.0 = Some(now);
        }
        g.1.clone_from(&said);
        said
    }
}

/// A guess that is added to as more is heard
#[derive(Default)]
pub struct Draft(Option<Guess>, Vec<u32>);

/// The likeliest pieces, the best first
#[allow(clippy::cast_possible_truncation)]
fn best(row: &[f32], n: usize) -> Vec<u32> {
    let mut top: Vec<(f32, u32)> = Vec::with_capacity(n + 1);
    let mut least = f32::NEG_INFINITY;
    for (i, block) in row.chunks(64).enumerate() {
        if top.len() == n && block.iter().copied().fold(f32::NEG_INFINITY, f32::max) <= least {
            continue;
        }
        for (j, v) in block.iter().enumerate() {
            if top.len() < n || *v > least {
                let at = top.partition_point(|t| t.0 >= *v);
                top.insert(at, (*v, (i * 64 + j) as u32));
                top.truncate(n);
                least = top.last().map_or(least, |t| t.0);
            }
        }
    }
    top.into_iter().map(|t| t.1).collect()
}

/// The same few pieces over and over: the model has lost the thread.
fn circling(p: &[u32]) -> bool {
    (1..=8).any(|n| {
        let times = if n < 3 { 8 } else { 5 };
        p.len() >= n * times
            && p[p.len() - n * times..]
                .chunks_exact(n)
                .all(|c| c == &p[p.len() - n..])
    })
}

/// The same with the circles taken out.
fn straight(mut p: Vec<u32>) -> Vec<u32> {
    while let Some(n) =
        (1..=8).find(|n| p.len() >= 2 * n && p[p.len() - n..] == p[p.len() - 2 * n..p.len() - n])
    {
        p.truncate(p.len() - n);
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_best_come_first() {
        let mut row = vec![-9.0; 300];
        (row[7], row[130], row[299]) = (-1.0, -0.5, -2.0);
        assert_eq!(best(&row, 3), [130, 7, 299]);
        assert_eq!(best(&row, 1), [130]);
    }

    #[test]
    fn loops_are_noticed_and_plain_repeats_are_not() {
        assert!(circling(&[5; 8]));
        assert!(circling(&[1, 2, 3, 1, 2, 3, 1, 2, 3, 1, 2, 3, 1, 2, 3]));
        assert_eq!(straight(vec![4, 1, 2, 3, 1, 2, 3, 1, 2, 3]), [4, 1, 2, 3]);
        assert!(!circling(&[9, 7, 7, 7, 7]));
        assert!(!circling(&[1, 2, 3, 1, 2, 3, 4]));
    }
}
