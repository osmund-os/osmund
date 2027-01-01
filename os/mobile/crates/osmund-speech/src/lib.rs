#![forbid(unsafe_code)]
//! Words from speech, on the phone's own processor. The model is Moonshine v2 (its weights are MIT); everything
//! that runs it is here. Start at `Engine`.

pub mod bench;
pub mod cores;
pub mod decoder;
pub mod encoder;
pub mod hints;
pub mod listen;
pub mod maths;
pub mod names;
pub mod serve;
pub mod typing;
pub mod wav;
pub mod weights;

use std::io::Result;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use decoder::{Decoder, Draft, Sound};
use encoder::{Encoder, Hearing};
use names::{Names, Pieces};
use weights::Weights;

/// Set it, and the work ends at the next small step
pub type Stop = Arc<AtomicBool>;

/// How many guesses go on side by side for the final words
pub const LEAN: usize = 4;

pub struct Engine {
    weights: Weights,
    encoder: Encoder,
    decoder: Decoder,
    pub pieces: Pieces,
}

impl Engine {
    pub fn open(path: &Path) -> Result<Self> {
        let weights = Weights::open(path)?;
        Ok(Self {
            encoder: Encoder::open(&weights)?,
            decoder: Decoder::open(&weights)?,
            pieces: Pieces::open(&weights)?,
            weights,
        })
    }

    pub fn names<'a>(&self, names: impl IntoIterator<Item = &'a str>, help: f32) -> Names {
        Names::new(&self.pieces, names, help)
    }

    /// The words in one recording of at most `longest` seconds. None if stopped.
    pub fn words(&self, sound: &[f32], names: &Names, lean: usize, stop: &Stop) -> Option<String> {
        let mut s = Sound::default();
        self.encoder.hear_all(&self.weights, sound, |frames| {
            self.decoder.hear(&self.weights, &mut s, &frames);
            !stop.load(Ordering::Relaxed)
        });
        let p = self.decoder.words(&self.weights, &s, names, lean, stop)?;
        Some(self.pieces.say(&p))
    }

    /// Products of two numbers: for a second of sound, and for a piece of a word.
    pub fn work(&self) -> (f64, f64) {
        (
            self.encoder.work() + self.decoder.work_to_hear() * 50.0,
            self.decoder.work(),
        )
    }

    /// For proving the sums: how likely every next piece is (as a logarithm) at the start and after each of these,
    /// and how many frames the sound became.
    pub fn scores(&self, sound: &[f32], pieces: &[u32]) -> (usize, Vec<Vec<f32>>) {
        let mut s = Saying::default();
        s.hear(self, sound);
        s.over(self);
        (
            s.sound.frames,
            self.decoder.scores(&self.weights, &s.sound, pieces),
        )
    }

    /// For measuring: only the first half of the work.
    pub fn hear_only(&self, sound: &[f32]) -> usize {
        let mut s = Sound::default();
        self.encoder.hear_all(&self.weights, sound, |f| {
            self.decoder.hear(&self.weights, &mut s, &f);
            true
        });
        s.frames
    }

    /// For measuring: this many pieces, whatever they are, after the sound's first second.
    pub fn pieces_only(&self, sound: &[f32], lean: usize, n: usize) {
        let mut s = Saying::default();
        s.hear(self, &sound[..sound.len().min(wav::RATE)]);
        self.decoder.just(&self.weights, &s.sound, lean, n);
    }
}

/// One thing being said, while it is being said.
#[derive(Default)]
pub struct Saying {
    hearing: Hearing,
    sound: Sound,
    draft: Draft,
}

impl Saying {
    pub fn hear(&mut self, e: &Engine, sound: &[f32]) {
        let x = e.encoder.hear(&e.weights, &mut self.hearing, sound, false);
        e.decoder.hear(&e.weights, &mut self.sound, &x);
    }

    /// The words so far. The last ones may still change.
    pub fn so_far(&mut self, e: &Engine, stop: &Stop) -> Option<String> {
        let p = e
            .decoder
            .more(&e.weights, &self.sound, &mut self.draft, stop)?;
        Some(e.pieces.say(&p))
    }

    /// The final words, from everything that was heard.
    pub fn end(mut self, e: &Engine, names: &Names, lean: usize, stop: &Stop) -> Option<String> {
        self.over(e);
        self.words(e, names, lean, stop)
    }

    /// There is no more sound.
    pub fn over(&mut self, e: &Engine) {
        let x = e.encoder.hear(&e.weights, &mut self.hearing, &[], true);
        e.decoder.hear(&e.weights, &mut self.sound, &x);
    }

    /// The best words for what was heard up to now.
    pub fn words(&self, e: &Engine, names: &Names, lean: usize, stop: &Stop) -> Option<String> {
        let p = e
            .decoder
            .words(&e.weights, &self.sound, names, lean, stop)?;
        Some(e.pieces.say(&p))
    }
}
