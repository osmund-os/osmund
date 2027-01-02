#![forbid(unsafe_code)]
//! Updates for OSmund's phone. How it fits together is in os/mobile/docs/UPDATES.md.
//!
//! [`bundle`] is the signed file, [`place`] puts one on the disk beside what is there, [`phone`] looks at the
//! phone, [`work`] is the whole way from a file to an update that is kept or taken back, [`shell`] changes the
//! shell without closing the session, and [`serve`] is what Settings talks to.

pub mod bundle;
pub mod disk;
pub mod fetch;
pub mod pack;
pub mod phone;
pub mod place;
pub mod serve;
pub mod shell;
pub mod state;
pub mod work;

use std::fmt;

/// Something to tell the person, in words they can use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem(pub String);

pub type Result<T, E = Problem> = std::result::Result<T, E>;

pub fn said<T>(words: impl Into<String>) -> Result<T> {
    Err(Problem(words.into()))
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<std::io::Error> for Problem {
    fn from(e: std::io::Error) -> Self {
        Self(match e.kind() {
            std::io::ErrorKind::StorageFull => "There isn't enough room on the phone".into(),
            _ => format!("The phone's storage can't be used ({e})"),
        })
    }
}
