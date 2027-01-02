#![forbid(unsafe_code)]
//! Calls, texts and contacts for OSmund's phone.
//!
//! The store is one SQLite file only its owner can read. The modem is behind [`modem::Modem`], so the
//! service that drives it can change without the rest noticing. [`watch`] follows the modem and writes
//! one small state file for the shell. Numbers, names and message text never go to the log.

pub mod bell;
mod code;
pub mod commands;
pub mod copy;
pub mod modem;
pub mod numbers;
pub mod socket_modem;
pub mod store;
pub mod vcard;
pub mod watch;

use std::fmt;

/// Something to tell the user, in words they can use.
#[derive(Debug)]
pub enum Problem {
    /// There is no modem to ask, so nothing was sent.
    NoModem(String),
    /// The request went out and no answer came back.
    Unsure(String),
    Said(String),
    Store(rusqlite::Error),
}

pub type Result<T> = std::result::Result<T, Problem>;

pub fn said<T>(words: impl Into<String>) -> Result<T> {
    Err(Problem::Said(words.into()))
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoModem(s) | Self::Unsure(s) | Self::Said(s) => f.write_str(s),
            Self::Store(_) => f.write_str("The phone's storage can't be used. It may be full"),
        }
    }
}

impl std::error::Error for Problem {}

impl From<rusqlite::Error> for Problem {
    fn from(e: rusqlite::Error) -> Self {
        Self::Store(e)
    }
}

/// Seconds since 1970.
pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0))
}
