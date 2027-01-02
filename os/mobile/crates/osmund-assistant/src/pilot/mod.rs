//! Using any app for its owner, while they watch: look, decide, ask where it must, act, look again.
//!
//! The way in is [`run`], with a [`Host`] that shows things to the person and takes their answers. What is seen
//! comes from [`eyes`] and [`picture`], what is wanted from [`brain`], whether it may happen from [`guard`], and
//! it happens through [`glass`], the one file that knows the compositor. [`diary`] keeps what was done.

pub mod act;
pub mod brain;
pub mod diary;
pub mod eyes;
pub mod glass;
pub mod guard;
mod job;
pub mod picture;
mod target;
mod there;

use std::path::Path;

use crate::gate::{Answer, Card};
use crate::run::Work;
use crate::screen::Shell;
use crate::store::{Places, Settings};
use crate::Result;

/// How long one task may go on. The person's own time doesn't count.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// How often the AI is asked
    pub turns: u32,
    pub deeds: u32,
    pub seconds: u64,
    /// US dollars, for an AI that is paid for by use
    pub dollars: f64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            turns: 40,
            deeds: 60,
            seconds: 600,
            dollars: 0.50,
        }
    }
}

/// The person, as far as this can reach them.
pub trait Host {
    /// What it is doing now, for the sign
    fn sign(&self, words: &str);
    /// Shows a card, with a picture of what is meant, and waits. Only a tap on the screen answers it
    fn ask(&self, card: &Card, picture: Option<&Path>) -> Answer;
    /// The person has the screen. Waits until they give it back (true), or end it or leave (false)
    fn yours(&self, why: &str) -> bool;
    /// The person asked for the screen since this was last asked
    fn wants_it(&self) -> bool;
    /// For the log
    fn note(&self, kind: &str, words: &str);
}

/// What it needs to work with.
pub struct Tools<'a> {
    pub places: &'a Places,
    pub settings: &'a Settings,
    pub shell: &'a Shell,
    pub work: &'a Work,
    pub host: &'a dyn Host,
    pub limits: Limits,
    /// Where the chosen plan of Claude Code keeps its sign-in, when it isn't Claude Code's own place
    pub plan: Option<std::path::PathBuf>,
}

/// What is to be done, and whose words are whose.
#[derive(Debug, Clone, Copy, Default)]
pub struct Task<'a> {
    /// The person's own words. What is free is decided from these, so nothing else may ever be here: no AI's words,
    /// no attachment, no rule, no answer from a computer
    pub words: &'a str,
    /// What an AI says it must know from the conversation. Information, which the gate never sees
    pub about: &'a str,
    /// The conversation holds words that others wrote: every change is asked about
    pub has_read: bool,
}

/// How a task ended.
#[derive(Debug, Clone)]
pub struct End {
    pub words: String,
    pub done: bool,
}

/// Does what the person asked for in the apps on the phone.
pub fn run(task: &Task, t: &Tools) -> Result<End> {
    job::run(task, t)
}

/// What a terminal shows, handed over by the terminal itself: foot runs `assistant terminal` with its visible
/// text when the assistant presses a key for it. Nothing is kept unless it was asked for just now.
pub fn take_terminal(p: &Places, text: &str) {
    let at = job::terminal_file(p);
    if at.exists() {
        let _ = crate::store::replace(&at, &format!("{text}\n"));
    }
}

/// Firefox looks whether anyone wants it to speak only when a key is pressed. This presses one that means nothing,
/// and waits until it speaks. Any other program is left alone.
pub fn wake(pid: u64) {
    if !job::is_browser(pid) {
        return;
    }
    let (Ok(mut g), Ok(mut e)) = (glass::Glass::open(), eyes::Eyes::open()) else {
        return;
    };
    for _ in 0..40 {
        if e.find(pid).is_some() || g.press("nothing", false, false).is_err() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(80));
    }
}
