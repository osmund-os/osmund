#![forbid(unsafe_code)]
//! Bluetooth on OSmund's phone. `BlueZ` does the radio; this asks, decides and tells.
//!
//! [`service`] runs for as long as the shell does. It is the agent that `BlueZ` asks before anything pairs, and it
//! says no to everything unless the Bluetooth page is open on an unlocked phone with its screen on. Only then is the
//! phone to be found, and only then does it search. [`book`] is what `BlueZ` has said, [`names`] makes strangers' names
//! safe to show, [`sound`] is where music goes, [`buttons`] are those on headphones, and [`hands_free`] is what a
//! headset and a phone say about calls.

pub mod book;
pub mod buttons;
pub mod hands_free;
pub mod names;
pub mod service;
pub mod sound;
pub mod store;

pub use osmund_bus::{Problem, Result};

pub(crate) fn said<T>(words: impl Into<String>) -> Result<T> {
    Err(Problem(words.into()))
}
