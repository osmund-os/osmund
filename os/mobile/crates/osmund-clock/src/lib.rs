#![forbid(unsafe_code)]
//! Alarms, timers, a stopwatch and world times for OSmund's phone.
//!
//! [`model`] decides what rings and when, from nothing but the time it is given. [`store`] keeps it in one
//! file only its owner can read. [`watch`] sleeps until something is due, rings, and writes one small state
//! file for the shell. [`rtc`] is the only part that runs as root: it sets the phone's wake-up.

pub mod cities;
pub mod commands;
pub mod model;
pub mod rtc;
pub mod sound;
pub mod store;
pub mod watch;
pub mod zone;

use std::fmt;

/// Something to tell the user, in words they can use.
#[derive(Debug, PartialEq, Eq)]
pub struct Problem(pub String);

pub type Result<T> = std::result::Result<T, Problem>;

pub fn said<T>(words: impl Into<String>) -> Result<T> {
    Err(Problem(words.into()))
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Problem {}
