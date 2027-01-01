#![forbid(unsafe_code)]
//! The assistant on OSmund's phone.
//!
//! [`grammar`] understands simple commands with no AI and no network. [`mind`] asks the AI its owner chose
//! for the rest. Either way what comes out is an [`action::Action`], and [`gate`] decides whether it may
//! happen, must be asked about, or never happens. Only the gate can make an [`gate::Allowed`], and
//! [`hands`] only does what is [`gate::Allowed`], so nothing gets round it. [`screen`] reads and touches
//! what is on the screen. [`ears`] records and hands the sound to a speech engine. [`service`] runs it all
//! and tells the shell what to show.
//!
//! The AI app is on top of that: [`threads`] keeps and runs its threads in the AI Hub's format ([`keep`]),
//! [`stream`] gets the answers, [`ways`] knows who can answer, and [`page`] and [`blocks`] make rows of it.
//! What a thread wants done on the phone goes through the same gate.

pub mod action;
pub mod apps;
pub mod attach;
pub mod blocks;
pub mod bus;
pub mod changes;
pub mod ears;
pub mod find;
pub mod gate;
pub mod grammar;
pub mod hands;
pub mod keep;
pub mod link;
pub mod mind;
pub mod page;
pub mod pilot;
pub mod run;
pub mod screen;
pub mod service;
pub mod store;
pub mod stream;
pub mod threads;
pub mod ways;

use std::fmt;

/// Something to tell the user, in words they can use.
#[derive(Debug, Clone, PartialEq, Eq)]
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

/// One line, with nothing in it that a terminal or a protocol would act on.
pub fn one_line(text: &str, most: usize) -> String {
    let plain: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .filter(|c| !is_hidden(*c))
        .collect();
    plain
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(most)
        .collect()
}

/// Characters that can't be seen, or that turn the text around them, so that a card could read
/// differently from what is sent.
pub fn is_hidden(c: char) -> bool {
    matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}' | '\u{ad}' | '\u{e0000}'..='\u{e007f}')
}
