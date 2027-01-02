#![forbid(unsafe_code)]
//! Backups of the person's own things. How it fits together is in os/mobile/docs/BACKUP.md.
//!
//! [`seal`] is the encrypted file, [`things`] knows where everything of the person is, [`make`] writes a backup,
//! [`back`] puts one back, [`plan`] does it by itself every so often, [`cable`] hands one to a computer on the USB
//! cable, and [`ask`] is what Settings talks to.

pub mod ask;
pub mod back;
pub mod cable;
pub mod make;
pub mod plan;
pub mod seal;
pub mod things;
pub mod wifi;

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
        use std::io::ErrorKind::{FileTooLarge, PermissionDenied, ReadOnlyFilesystem, StorageFull};
        Self(match e.kind() {
            StorageFull => "There isn't enough room there".into(),
            FileTooLarge => {
                "That drive can't hold a file this large. Choose fewer files, or format it as exFAT"
                    .into()
            }
            PermissionDenied | ReadOnlyFilesystem => "Nothing can be written there".into(),
            _ => format!("The storage can't be used ({e})"),
        })
    }
}
