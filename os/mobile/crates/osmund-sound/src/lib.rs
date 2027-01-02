//! The Pixel 6 Pro's sound: its sound processor, its two speaker amplifiers and the sound of phone calls.

pub mod alsa;
pub mod aoc;
pub mod downlink;
#[cfg(test)]
mod fake;
pub mod headset;
pub mod marker;
pub mod notify;
pub mod speakers;
mod sys;
pub mod trial;
pub mod voice;

use std::io;
use std::process::Command;

fn modprobe(module: &str, options: &[&str]) -> io::Result<()> {
    let done = Command::new("modprobe")
        .arg(module)
        .args(options)
        .status()?;
    if done.success() {
        Ok(())
    } else {
        Err(alsa::wrong(format!(
            "modprobe {module} {} failed",
            options.join(" ")
        )))
    }
}
