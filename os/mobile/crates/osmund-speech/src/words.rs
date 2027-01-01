//! From the network's frames to words, a piece of a word at a time. For each frame it asks: a new piece or nothing,
//! and how many frames to go on. So every piece belongs to a moment in the sound: where nobody speaks there are no
//! words, and it can't talk on by itself.

use std::io::Result;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::maths::{log_softmax, sigmoid, tanh};
use crate::names::{Names, NOWHERE};
use crate::weights::{Matrix, Weights};

/// This far behind another guess that has got as far, as a logarithm, and a guess is given up
const HOPELESS: f32 = 8.0;
/// "Nothing new here", and also how every line begins
const NOTHING: u32 = 0;
/// So many pieces without moving on, and it is moved on
const MOST_AT_ONCE: u32 = 5;
/// The next piece goes by this many before it, besides the longer memory. Four channels at a time
const LAST: usize = 2;
const GROUP: usize = 4;

pub struct Words {
    pieces: Matrix,
    near: Vec<f32>,
    memory: Matrix,
    /// How much the longer memory counts is in this already
    recall: Matrix,
    from_memory: Matrix,
    from_sound: Matrix,
    choose: Matrix,
    onward: Matrix,
    width: usize,
}

/// What one guess remembers of its pieces
#[derive(Clone)]
struct Mind {
    last: [Option<u32>; LAST],
    hidden: Vec<f32>,
    cell: Vec<f32>,
    /// Ready to be joined with a frame
    out: Vec<f32>,
}

#[derive(Clone)]
struct Guess {
    pieces: Vec<u32>,
    score: f32,
    /// Where in which name it is
    at: u32,
    mind: Mind,
    /// Its last piece isn't in `mind` yet
    new: bool,
}

/// Words as they are said: one guess, always the likeliest piece
#[derive(Default)]
pub struct Draft {
    mind: Option<Mind>,
    pub pieces: Vec<u32>,
    /// Frames of the next piece of sound that are passed over
    ahead: usize,
    at_once: u32,
}

impl Words {
    pub fn open(w: &Weights, from: usize) -> Result<Self> {
        let (width, join, pieces) = (w.number("memory")?, w.number("join")?, w.number("pieces")?);
        Ok(Self {
            pieces: w.matrix("pieces", pieces, width)?,
            near: w.floats("near", width * GROUP * LAST)?,
            memory: w.matrix("memory", width * 4, width * 2)?,
            recall: w.matrix("recall", width, width)?,
            from_memory: w.matrix("from_memory", join, width)?,
            from_sound: w.matrix("from_sound", join, from)?,
            choose: w.matrix("choose", pieces, join)?,
            onward: w.matrix("onward", w.number("onward")?, join)?,
            width,
        })
    }

    /// Products of two numbers for each frame of sound and guess, and for each new piece
    #[allow(clippy::cast_precision_loss)]
    pub fn work(&self) -> (f64, f64) {
        let n = |m: &Matrix| (m.rows * m.cols) as f64;
        (
            n(&self.choose) + n(&self.onward),
            n(&self.memory) + n(&self.recall) + n(&self.from_memory),
        )
    }

    fn begin(&self, w: &Weights) -> Mind {
        let none = vec![0.0; self.width];
        let mut m = Mind {
            last: [None; LAST],
            hidden: none.clone(),
            cell: none.clone(),
            out: none,
        };
        self.learn(w, &mut m, NOTHING);
        m
    }

    fn learn(&self, w: &Weights, m: &mut Mind, piece: u32) {
        let width = self.width;
        let mut x = self.pieces.row(w, piece as usize);
        m.last.rotate_left(1);
        m.last[LAST - 1] = Some(piece);
        let mut out = vec![0.0; width];
        for (k, p) in m.last.iter().enumerate() {
            let Some(p) = p else { continue };
            let p = self.pieces.row(w, *p as usize);
            for (c, out) in out.iter_mut().enumerate() {
                let group = &p[c / GROUP * GROUP..][..GROUP];
                let by = self.near[(c * GROUP * LAST)..][..GROUP * LAST]
                    .as_chunks::<LAST>()
                    .0;
                *out += group.iter().zip(by).map(|(p, by)| p * by[k]).sum::<f32>();
            }
        }
        out.iter_mut().for_each(|v| *v = v.max(0.0));

        x.extend_from_slice(&m.hidden);
        let y = self.memory.times(w, &x);
        for i in 0..width {
            let (take, keep, new, show) = (y[i], y[width + i], y[2 * width + i], y[3 * width + i]);
            m.cell[i] = sigmoid(keep) * m.cell[i] + sigmoid(take) * tanh(new);
            m.hidden[i] = sigmoid(show) * tanh(m.cell[i]);
        }
        crate::maths::add(&mut out, &self.recall.times(w, &m.hidden));
        m.out = self.from_memory.times(w, &out);
    }

    /// How likely each piece is, and each number of frames to go on, for each mind at one frame.
    fn join(&self, w: &Weights, frame: &[f32], minds: &[&Mind]) -> (Vec<f32>, Vec<f32>) {
        let mut x = Vec::with_capacity(minds.len() * frame.len());
        for m in minds {
            x.extend(frame.iter().zip(&m.out).map(|(f, o)| tanh(f + o)));
        }
        let (mut pieces, mut onward) = (self.choose.times(w, &x), self.onward.times(w, &x));
        pieces
            .chunks_exact_mut(self.choose.rows)
            .for_each(log_softmax);
        onward
            .chunks_exact_mut(self.onward.rows)
            .for_each(log_softmax);
        (pieces, onward)
    }

    /// For proving the sums: both tables for each frame, after these pieces.
    pub fn scores(&self, w: &Weights, frames: &[f32], pieces: &[u32]) -> Vec<f32> {
        let mut m = self.begin(w);
        pieces.iter().for_each(|p| self.learn(w, &mut m, *p));
        let f = self.from_sound.times(w, frames);
        let mut all = Vec::new();
        for f in f.chunks_exact(self.from_sound.rows) {
            let (p, o) = self.join(w, f, &[&m]);
            all.extend(p);
            all.extend(o);
        }
        all
    }

    /// The best words for these frames, with `lean` guesses side by side. None if `stop` was set.
    pub fn best(
        &self,
        w: &Weights,
        frames: &[f32],
        names: &Names,
        lean: usize,
        stop: &AtomicBool,
    ) -> Option<Vec<u32>> {
        let words = self.search(w, frames, names, lean, stop)?;
        if words.is_empty() && lean > 1 {
            // Where speech is hard to make out, "nobody spoke" can beat every one of many unsure guesses. One guess,
            // that takes the likeliest piece each time, still hears words then, and none in silence
            return self.search(w, frames, &Names::none(), 1, stop);
        }
        Some(words)
    }

    fn search(
        &self,
        w: &Weights,
        frames: &[f32],
        names: &Names,
        lean: usize,
        stop: &AtomicBool,
    ) -> Option<Vec<u32>> {
        let frames = self.from_sound.times(w, frames);
        let count = frames.len() / self.from_sound.rows;
        let lean = lean.max(1);
        let first = Guess {
            pieces: Vec::new(),
            score: 0.0,
            at: NOWHERE,
            mind: self.begin(w),
            new: false,
        };
        // Guesses wait at the frame they have got to. After the last frame they are finished
        let mut waiting: Vec<Vec<Guess>> = vec![Vec::new(); count + 1];
        waiting[0].push(first);
        // The best score at each frame and after it: a guess only gets less likely as it goes on
        let mut ahead = vec![f32::NEG_INFINITY; count + 1];
        for t in 0..count {
            if stop.load(Ordering::Relaxed) {
                return None;
            }
            let mut here = std::mem::take(&mut waiting[t]);
            for round in 0..=MOST_AT_ONCE {
                if here.is_empty() {
                    break;
                }
                here.sort_by(|a, b| b.score.total_cmp(&a.score));
                here.truncate(lean);
                // Help for a name that isn't finished doesn't count here: it may all have to be given back. And the best
                // guess always goes on, or there could be none left
                let sure = |g: &Guess| g.score + names.over(g.at).1;
                let least = here.iter().map(sure).fold(ahead[t], f32::max) - HOPELESS;
                let mut first = true;
                here.retain(|g| std::mem::take(&mut first) || sure(g) >= least);
                for g in here.iter_mut().filter(|g| g.new) {
                    self.learn(w, &mut g.mind, g.pieces.last().copied().unwrap_or(NOTHING));
                    g.new = false;
                }
                let minds: Vec<&Mind> = here.iter().map(|g| &g.mind).collect();
                let (pieces, onward) = self.join(
                    w,
                    &frames[t * self.from_sound.rows..][..self.from_sound.rows],
                    &minds,
                );
                let mut stay = Vec::new();
                let rows = pieces
                    .chunks_exact(self.choose.rows)
                    .zip(onward.chunks_exact(self.onward.rows));
                for (i, (g, (pieces, onward))) in here.iter().zip(rows).enumerate() {
                    for (j, (piece, go, score, at)) in Self::ways(g, pieces, onward, names, lean)
                        .into_iter()
                        .enumerate()
                    {
                        // Enough at once: now it has to move
                        let go = if round == MOST_AT_ONCE { go.max(1) } else { go };
                        let mut g = Guess {
                            score,
                            at,
                            ..g.clone()
                        };
                        if piece != NOTHING {
                            g.pieces.push(piece);
                            g.new = true;
                        }
                        if (i, j) != (0, 0) && sure(&g) < least {
                            continue;
                        }
                        if go == 0 {
                            put(&mut stay, g);
                        } else {
                            let to = (t + go).min(count);
                            ahead[t..=to].iter_mut().for_each(|a| *a = a.max(sure(&g)));
                            put(&mut waiting[to], g);
                        }
                    }
                }
                here = stay;
            }
        }
        let done = waiting.pop().unwrap_or_default();
        let whole = |g: &Guess| g.score + names.over(g.at).1;
        Some(
            done.into_iter()
                .max_by(|a, b| whole(a).total_cmp(&whole(b)))
                .map_or_else(Vec::new, |g| g.pieces),
        )
    }

    /// The best ways on from a guess: a piece or none, how far to go, the score then, and where in a name that is.
    fn ways(
        g: &Guess,
        pieces: &[f32],
        onward: &[f32],
        names: &Names,
        lean: usize,
    ) -> Vec<(u32, usize, f32, u32)> {
        let mut next: Vec<(u32, f32, u32)> = best(pieces, lean)
            .into_iter()
            .chain(names.could_be(g.at).iter().copied())
            .chain(names.could_be(NOWHERE).iter().copied())
            .filter(|p| *p == NOTHING || pieces[*p as usize] > -14.0)
            .map(|p| {
                let (at, help) = if p == NOTHING {
                    (g.at, 0.0)
                } else {
                    names.follow(g.at, p)
                };
                (p, g.score + pieces[p as usize] + help, at)
            })
            .collect();
        next.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        next.dedup_by_key(|n| n.0);
        next.truncate(lean);
        let mut all: Vec<_> = next
            .iter()
            .flat_map(|(p, score, at)| {
                let from = usize::from(*p == NOTHING);
                onward
                    .iter()
                    .enumerate()
                    .skip(from)
                    .map(move |(go, l)| (*p, go, score + l, *at))
            })
            .collect();
        all.sort_by(|a, b| b.2.total_cmp(&a.2));
        all.truncate(lean);
        all
    }

    /// Goes on with words that are still being said.
    pub fn more(&self, w: &Weights, d: &mut Draft, frames: &[f32]) {
        let frames = self.from_sound.times(w, frames);
        let count = frames.len() / self.from_sound.rows;
        let mut mind = d.mind.take().unwrap_or_else(|| self.begin(w));
        let mut t = d.ahead;
        while t < count {
            let (pieces, onward) = self.join(
                w,
                &frames[t * self.from_sound.rows..][..self.from_sound.rows],
                &[&mind],
            );
            let piece = best(&pieces, 1)[0];
            let least = usize::from(piece == NOTHING);
            let mut go = least + best(&onward[least..], 1)[0] as usize;
            if piece == NOTHING {
                d.at_once = 0;
            } else {
                d.pieces.push(piece);
                self.learn(w, &mut mind, piece);
                d.at_once = if go == 0 { d.at_once + 1 } else { 0 };
                if d.at_once >= MOST_AT_ONCE {
                    (go, d.at_once) = (1, 0);
                }
            }
            t += go;
        }
        d.ahead = t - count;
        d.mind = Some(mind);
    }
}

/// Two ways to the same words count together.
fn put(to: &mut Vec<Guess>, g: Guess) {
    if let Some(same) = to.iter_mut().find(|s| s.pieces == g.pieces) {
        let (more, less) = (same.score.max(g.score), same.score.min(g.score));
        same.score = more + (less - more).exp().ln_1p();
    } else {
        to.push(g);
    }
}

/// The likeliest, the best first
#[allow(clippy::cast_possible_truncation)]
fn best(row: &[f32], n: usize) -> Vec<u32> {
    let mut top: Vec<(f32, u32)> = Vec::with_capacity(n + 1);
    for (i, v) in row.iter().enumerate() {
        if top.len() < n || *v > top[n - 1].0 {
            top.insert(top.partition_point(|t| t.0 >= *v), (*v, i as u32));
            top.truncate(n);
        }
    }
    top.into_iter().map(|t| t.1).collect()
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
        assert_eq!(best(&row[..2], 3), [0, 1]);
    }
}
