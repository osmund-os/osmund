//! The light beside the lenses. OSmund's own small program switches it; this one only asks, and never leaves it on.

use std::path::PathBuf;
use std::process::{Command, Stdio};

pub struct Torch {
    helper: PathBuf,
    /// This phone has one we can switch
    pub there: bool,
    on: bool,
}

impl Torch {
    pub fn new(helper: PathBuf) -> Self {
        let mut t = Self {
            helper,
            there: false,
            on: false,
        };
        // Somebody's torch that is on already stays on: it isn't ours to switch off
        t.there = t.ask("get").is_some();
        t
    }

    pub fn none() -> Self {
        Self {
            helper: PathBuf::new(),
            there: false,
            on: false,
        }
    }

    fn ask(&self, what: &str) -> Option<String> {
        let out = Command::new(&self.helper)
            .arg(what)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
    }

    pub fn is_on(&self) -> bool {
        self.on
    }

    pub fn set(&mut self, on: bool) {
        if self.there && on != self.on && self.ask(if on { "on" } else { "off" }).is_some() {
            self.on = on;
        }
    }
}

impl Drop for Torch {
    fn drop(&mut self) {
        self.set(false);
    }
}
