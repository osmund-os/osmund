#![forbid(unsafe_code)]
//! Notifications for OSmund's phone.
//!
//! [`bus`] speaks D-Bus, where apps send them. [`words`] makes plain, short text of what they wrote. [`who`]
//! finds out which app it was. [`list`] holds the notifications and decides what may be shown where, from
//! nothing but what it is told. [`quiet`] knows when nobody wants to be disturbed. [`watch`] joins these
//! together and writes one private state file for the shell. Nothing here logs what a notification says.

pub mod bus;
pub mod list;
pub mod picture;
pub mod places;
pub mod quiet;
pub mod send;
pub mod tone;
pub mod watch;
pub mod who;
pub mod words;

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
