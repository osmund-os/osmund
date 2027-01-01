//! Live sound into words: when someone starts, what they have said so far, and when they have finished.

use crate::names::Names;
use crate::wav::RATE;
use crate::{Engine, Saying, Stop, LEAN};

/// 20 ms
pub const BLOCK: usize = RATE / 50;
/// Kept from before the first loud moment, in blocks: words start softly
const BEFORE: usize = 20;
/// New words are looked for this often, in blocks
const LOOK: usize = 16;
/// The words haven't changed for this long, though it isn't quiet: the noise isn't them
const SAME: usize = 90;
/// Quiet after which the final words are worked out, though more may come
const EARLY: usize = 15;
/// What one go can hold, in blocks: 25 s
const LONGEST: usize = 50 * 25;

#[allow(clippy::cast_precision_loss)]
pub fn level(x: &[f32]) -> f32 {
    (crate::maths::dot(x, x) / x.len().max(1) as f32).sqrt()
}

/// Loud or not, against the room's own noise: down to it at once, up to it slowly.
struct Room(f32);

impl Room {
    fn loud(&mut self, level: f32) -> bool {
        self.0 = if level < self.0 {
            level
        } else {
            self.0 * 1.004
        }
        .clamp(0.0005, 0.05);
        level > self.0 * 3.0 && level > 0.003
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Heard {
    /// What it sounds like so far
    SoFar(String),
    /// Said and done
    Words(String),
}

pub struct Listener<'a> {
    engine: &'a Engine,
    names: &'a Names,
    stop: &'a Stop,
    /// Blocks of quiet that end what is being said
    pause: usize,
    rest: Vec<f32>,
    before: Vec<f32>,
    room: Room,
    loud: u32,
    saying: Option<Now>,
    /// Blocks since anyone spoke
    pub silent: usize,
}

#[derive(Default)]
struct Now {
    saying: Saying,
    blocks: usize,
    quiet: usize,
    looked: usize,
    text: String,
    changed: usize,
    ready: Option<String>,
}

impl<'a> Listener<'a> {
    pub fn new(engine: &'a Engine, names: &'a Names, pause: usize, stop: &'a Stop) -> Self {
        Self {
            engine,
            names,
            stop,
            pause,
            rest: Vec::new(),
            before: Vec::new(),
            room: Room(0.01),
            loud: 0,
            saying: None,
            silent: 0,
        }
    }

    /// More sound. `behind`: more is waiting already, so the words so far are left out to catch up.
    /// None if stopped.
    pub fn hear(&mut self, sound: &[f32], behind: bool) -> Option<Vec<Heard>> {
        let mut out = Vec::new();
        self.rest.extend_from_slice(sound);
        let blocks = self.rest.len() / BLOCK;
        let all: Vec<f32> = self.rest.drain(..blocks * BLOCK).collect();
        for b in all.as_chunks::<BLOCK>().0 {
            if self.stopped() {
                return None;
            }
            let loud = self.room.loud(level(b));
            self.loud = if loud {
                self.loud + 1
            } else {
                self.loud.saturating_sub(1)
            };
            let Some(now) = &mut self.saying else {
                self.silent += 1;
                self.before.extend_from_slice(b);
                if self.loud >= 4 {
                    let mut now = Now::default();
                    now.saying.hear(&self.before);
                    (self.saying, self.silent) = (Some(now), 0);
                    self.before.clear();
                } else if self.before.len() > BEFORE * BLOCK {
                    self.before.drain(..BLOCK);
                }
                continue;
            };
            now.saying.hear(b);
            now.blocks += 1;
            now.quiet = if loud { 0 } else { now.quiet + 1 };
            if now.blocks - now.looked >= LOOK && !behind && now.quiet < self.pause {
                now.looked = now.blocks;
                let text = now.saying.so_far(self.engine, self.stop)?;
                if text != now.text {
                    now.changed = now.blocks;
                    now.text.clone_from(&text);
                    out.push(Heard::SoFar(text));
                }
            }
            // Most likely that was all. The final words are worked out now, and are ready when it turns out to be so
            if loud {
                now.ready = None;
            } else if now.quiet == EARLY.min(self.pause - 1) && !behind {
                now.ready = Some(now.saying.words(self.engine, self.names, LEAN, self.stop)?);
            }
            let same = now.looked > now.changed + SAME;
            if now.quiet >= self.pause || same || now.blocks >= LONGEST {
                out.extend(self.end()?);
            }
        }
        Some(out)
    }

    fn stopped(&self) -> bool {
        self.stop.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Nothing more will come, or the owner said it is enough.
    pub fn end(&mut self) -> Option<Option<Heard>> {
        self.loud = 0;
        let Some(now) = self.saying.take() else {
            return Some(None);
        };
        let words = match now.ready {
            Some(words) => words,
            None => now.saying.words(self.engine, self.names, LEAN, self.stop)?,
        };
        Some(Some(Heard::Words(words)))
    }
}

/// A whole recording of any length, cut where it is quietest if it is long. None if stopped.
pub fn whole(e: &Engine, sound: &[f32], names: &Names, stop: &Stop) -> Option<String> {
    let mut out: Vec<String> = Vec::new();
    let mut rest = sound;
    while !rest.is_empty() {
        let (piece, more) = rest.split_at(cut(rest));
        rest = more;
        // Nobody can have spoken in that
        if piece.chunks(BLOCK).any(|b| level(b) > 0.002) {
            out.push(e.words(piece, names, LEAN, stop)?);
        }
    }
    out.retain(|t| !t.is_empty());
    Some(out.join(" "))
}

fn cut(x: &[f32]) -> usize {
    let most = LONGEST * BLOCK;
    if x.len() <= most + most / 5 {
        return x.len();
    }
    let wide = BLOCK * 10;
    let from = most / 2;
    (from..most - wide)
        .step_by(BLOCK)
        .min_by(|a, b| level(&x[*a..*a + wide]).total_cmp(&level(&x[*b..*b + wide])))
        .map_or(most, |at| at + wide / 2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_recordings_are_cut_in_the_quiet() {
        let mut x = vec![0.1; RATE * 60];
        let quiet = RATE * 20;
        x[quiet..quiet + RATE / 2].fill(0.0);
        let at = cut(&x);
        assert!((quiet..quiet + RATE / 2).contains(&at), "{at}");
        assert_eq!(cut(&x[..RATE * 20]), RATE * 20);
    }

    #[test]
    fn a_steady_noise_is_the_room_and_not_a_voice() {
        let mut r = Room(0.01);
        let loud = (0..1500).filter(|_| r.loud(0.02)).count();
        assert!(loud < 300, "{loud}");
        assert!(r.loud(0.2));
    }
}
