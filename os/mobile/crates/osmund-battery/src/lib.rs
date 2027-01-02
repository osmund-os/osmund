#![forbid(unsafe_code)]
//! The phone's battery: what used the processor, the choice for each app, and the processor while the screen is dark.
//!
//! Nobody can measure how much battery one app takes. What the kernel does count, exactly, is how long each app
//! kept the processor busy, and that is what is shown, in those words.

pub mod choices;
pub mod places;
pub mod processor;
pub mod serve;
pub mod usage;

/// What went wrong, in words for the person.
#[derive(Debug)]
pub struct Problem(pub String);

pub type Result<T> = std::result::Result<T, Problem>;
