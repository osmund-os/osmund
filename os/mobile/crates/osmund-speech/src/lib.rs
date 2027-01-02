#![forbid(unsafe_code)]
//! Words from speech, on the phone's own processor. The network is TinyASR's for English (its weights are
//! Apache-2.0); everything that runs it is here. Start at `Engine`.

pub mod bench;
pub mod cores;
pub mod front;
pub mod hints;
pub mod listen;
pub mod maths;
pub mod names;
pub mod network;
pub mod published;
pub mod reading;
pub mod serve;
pub mod typing;
pub mod voice;
pub mod wav;
pub mod weights;
pub mod words;

use std::io::Result;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use front::{Bands, Front, Tail, Waiting};
use names::{Names, Pieces};
use network::{Live, Network, PIECE};
use weights::Weights;
use words::{Draft, Words};

/// Set it, and the work ends at the next small step
pub type Stop = Arc<AtomicBool>;

/// How many guesses go on side by side for the final words
pub const LEAN: usize = 4;
/// Quiet put after a recording, in samples: the last word needs some to be sure it is over
const AFTER: usize = wav::RATE / 2;

pub struct Engine {
    weights: Weights,
    bands: Bands,
    front: Front,
    network: Network,
    words: Words,
    pub pieces: Pieces,
}

/// Products of two numbers: for a second of sound, for each guess in that second, and for a piece of a word
pub struct Work {
    pub sound: f64,
    pub guess: f64,
    pub piece: f64,
}

impl Engine {
    pub fn open(path: &Path) -> Result<Self> {
        let weights = Weights::open(path)?;
        let network = Network::open(&weights)?;
        Ok(Self {
            bands: Bands::default(),
            front: Front::open(&weights, network.first())?,
            words: Words::open(&weights, network.width)?,
            pieces: Pieces::open(&weights)?,
            network,
            weights,
        })
    }

    pub fn names<'a>(&self, names: impl IntoIterator<Item = &'a str>, help: f32) -> Names {
        Names::new(&self.pieces, names, help)
    }

    /// The network's view of a whole recording: a frame for every 40 ms.
    pub fn hear(&self, sound: &[f32]) -> Vec<f32> {
        let bands = self.bands.hear(&mut Tail::default(), sound, true);
        let x = self
            .front
            .hear(&self.weights, &mut Waiting::default(), &bands, true);
        self.network.hear(&self.weights, x, None)
    }

    /// The best words for frames from `hear`. None if stopped.
    pub fn put(&self, frames: &[f32], names: &Names, lean: usize, stop: &Stop) -> Option<String> {
        Some(
            self.pieces
                .say(&self.words.best(&self.weights, frames, names, lean, stop)?),
        )
    }

    /// The words in one recording. None if stopped.
    pub fn words(&self, sound: &[f32], names: &Names, lean: usize, stop: &Stop) -> Option<String> {
        let mut x = sound.to_vec();
        x.resize(x.len() + AFTER, 0.0);
        let frames = self.hear(&x);
        if stop.load(Ordering::Relaxed) {
            return None;
        }
        self.put(&frames, names, lean, stop)
    }

    pub fn work(&self) -> Work {
        let (guess, piece) = self.words.work();
        Work {
            sound: self.front.work() + self.network.work(),
            guess: guess * 25.0,
            piece,
        }
    }

    /// For proving the sums: the scores of everything for each frame, after these pieces. `bands`: loudness in 80
    /// bands every 10 ms. `live`: in pieces, as sound comes in.
    pub fn scores(&self, bands: &[f32], pieces: &[u32], live: bool) -> Vec<f32> {
        let w = &self.weights;
        let x = self.front.hear(w, &mut Waiting::default(), bands, true);
        let frames = if live {
            let mut l = Live::default();
            let piece = PIECE * self.network.first();
            x.chunks(piece)
                .flat_map(|p| self.network.hear(w, p.to_vec(), Some(&mut l)))
                .collect()
        } else {
            self.network.hear(w, x, None)
        };
        self.words.scores(w, &frames, pieces)
    }
}

/// One thing being said, while it is being said.
#[derive(Default)]
pub struct Saying {
    sound: Vec<f32>,
    tail: Tail,
    waiting: Waiting,
    first: Vec<f32>,
    live: Live,
    draft: Draft,
}

impl Saying {
    /// Takes in sound. Words for it come with `so_far`.
    pub fn hear(&mut self, sound: &[f32]) {
        self.sound.extend_from_slice(sound);
    }

    /// The words so far, a third of a second behind. The last ones may still change.
    pub fn so_far(&mut self, e: &Engine, stop: &Stop) -> Option<String> {
        let w = &e.weights;
        let new = self.sound[self.tail.heard()..].to_vec();
        let bands = e.bands.hear(&mut self.tail, &new, false);
        self.first
            .extend(e.front.hear(w, &mut self.waiting, &bands, false));
        let piece = PIECE * e.network.first();
        while self.first.len() >= piece {
            if stop.load(Ordering::Relaxed) {
                return None;
            }
            let x = self.first.drain(..piece).collect();
            let frames = e.network.hear(w, x, Some(&mut self.live));
            e.words.more(w, &mut self.draft, &frames);
        }
        Some(e.pieces.say(&self.draft.pieces))
    }

    /// The final words for everything heard up to now: all of it again, each moment in the light of all the others.
    pub fn words(&self, e: &Engine, names: &Names, lean: usize, stop: &Stop) -> Option<String> {
        e.words(&self.sound, names, lean, stop)
    }
}
