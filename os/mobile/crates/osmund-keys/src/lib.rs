//! The typist behind OSmund's on-screen keyboard. The shell draws the keys; this types what they say into
//! whatever program is in front, tells the shell what is being typed into, and guesses words.
//!
//! Nothing typed is ever logged. Only words learned from ordinary fields are kept, in one private file.

pub mod clip;
pub mod emoji;
pub mod feel;
pub mod keymap;
pub mod learned;
pub mod link;
pub mod method;
pub mod run;
pub mod swipe;
mod sys;
pub mod talk;
pub mod typist;
pub mod wire;
pub mod words;
