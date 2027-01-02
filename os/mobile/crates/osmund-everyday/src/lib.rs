#![forbid(unsafe_code)]
//! What stands behind the phone's everyday apps. Every part takes one request and gives one answer, both
//! JSON, and keeps what it keeps in files that only their owner can read.

pub mod ask;
pub mod calc;
pub mod calendar;
pub mod days;
pub mod files;
pub mod ics;
pub mod notes;
pub mod weather;

pub use osmund_clock::{said, Problem, Result};
