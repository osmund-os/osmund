//! Voice typing. The phone's own speech engine listens and says what to type; this starts it, reads what it says and
//! ends it. It belongs to one box: in another one, or if this one turns out to be private, it ends at once and
//! nothing more of it is typed.

use std::env;
use std::fs;
use std::io;
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};

use rustix::fs::{fcntl_getfl, fcntl_setfl, OFlags};
use rustix::process::{kill_process_group, Pid, Signal};
use serde::Serialize;
use serde_json::Value;

use crate::typist::{Field, Kind};

/// Which box it is: how often a program had asked for typing, or that it is one of the shell's own, and of what kind
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Box {
    pub asked: u32,
    pub local: bool,
    pub kind: Kind,
}

/// For the sign while it listens
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Sign {
    /// How loud, in percent
    pub level: u32,
    pub so_far: String,
    /// The microphone was told to close; the last words are on their way
    pub ending: bool,
}

pub struct Talk {
    child: Child,
    from: ChildStdout,
    rest: Vec<u8>,
    at: Box,
    pub sign: Sign,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Said {
    Put(String),
    /// Why, or nothing if it just ended
    Over(String),
}

/// Words are for boxes of words. Not for a password, and not where a program didn't say what its box is for
pub fn fits(f: &Field) -> bool {
    !f.private && matches!(f.kind, Kind::Text | Kind::Name | Kind::Search)
}

/// The engine chosen for the assistant, if it is one that can type by voice.
pub fn engine(config: &Path) -> Option<PathBuf> {
    let set: Value =
        serde_json::from_slice(&fs::read(config.with_file_name("assistant.json")).ok()?).ok()?;
    let name = set["speech"]
        .as_str()
        .filter(|n| !n.is_empty() && !n.contains('/') && !n.starts_with('.'))?;
    let helpers =
        env::var_os("OSMUND_HELPERS").map_or_else(|| "/usr/lib/osmund".into(), PathBuf::from);
    let at = helpers.join("speech").join(name);
    (at.is_file() && at.with_file_name(format!("{name}.live")).is_file()).then_some(at)
}

impl Talk {
    pub fn start(engine: &Path, lines: bool, at: Box) -> io::Result<Self> {
        let mut c = Command::new(engine);
        c.arg("type");
        if lines {
            c.arg("lines");
        }
        let mut child = c
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            // With the microphone's program, so that both end together
            .process_group(0)
            .spawn()?;
        let from = child.stdout.take().ok_or(io::ErrorKind::BrokenPipe)?;
        // Typing must never wait for it
        fcntl_setfl(&from, fcntl_getfl(&from)? | OFlags::NONBLOCK)?;
        Ok(Self {
            child,
            from,
            rest: Vec::new(),
            at,
            sign: Sign::default(),
        })
    }

    pub fn fd(&self) -> BorrowedFd<'_> {
        self.from.as_fd()
    }

    /// Still the same box, and still one for words
    pub fn belongs(&self, now: Box, f: &Field) -> bool {
        self.at == now && fits(f)
    }

    /// Closes the microphone and keeps what was said.
    pub fn finish(&mut self) {
        self.sign.ending = true;
        if let Some(to) = &self.child.stdin {
            let _ = rustix::io::write(to, b"finish\n");
        }
    }

    /// Reads what there is.
    pub fn read(&mut self) -> Vec<Said> {
        let mut b = [0; 4096];
        let n = match rustix::io::read(&self.from, &mut b) {
            Err(rustix::io::Errno::INTR | rustix::io::Errno::AGAIN) => return Vec::new(),
            r => r.unwrap_or(0),
        };
        self.rest.extend_from_slice(&b[..n]);
        let mut out = Vec::new();
        while let Some(i) = self.rest.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = self.rest.drain(..=i).collect();
            out.extend(self.hear(&serde_json::from_slice(&line).unwrap_or(Value::Null)));
        }
        if (n == 0 || self.rest.len() > 100_000) && !out.iter().any(|s| matches!(s, Said::Over(_)))
        {
            out.push(Said::Over("Voice typing stopped".into()));
        }
        out
    }

    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    fn hear(&mut self, v: &Value) -> Option<Said> {
        if let Some(l) = v["level"].as_f64() {
            // In steps, so that a quiet room is not news ten times a second
            self.sign.level = ((l * 600.0).clamp(0.0, 100.0) as u32)
                .next_multiple_of(5)
                .min(100);
        } else if let Some(t) = v["so_far"].as_str() {
            self.sign.so_far = t.chars().filter(|c| !c.is_control()).collect();
        } else if let Some(t) = v["put"].as_str() {
            self.sign.so_far.clear();
            return Some(Said::Put(
                t.chars()
                    .filter(|c| *c == '\n' || !c.is_control())
                    .collect(),
            ));
        } else if let Some(t) = v["problem"].as_str() {
            return Some(Said::Over(t.into()));
        } else if v["over"] == true {
            return Some(Said::Over(String::new()));
        }
        None
    }
}

impl Drop for Talk {
    fn drop(&mut self) {
        if let Some(p) = i32::try_from(self.child.id()).ok().and_then(Pid::from_raw) {
            let _ = kill_process_group(p, Signal::KILL);
        }
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_boxes_of_words() {
        let f = |kind, private| Field {
            kind,
            private,
            ..Field::default()
        };
        assert!(fits(&f(Kind::Text, false)) && fits(&f(Kind::Search, false)));
        for kind in [
            Kind::Password,
            Kind::Pin,
            Kind::Number,
            Kind::Terminal,
            Kind::Email,
            Kind::Url,
        ] {
            assert!(!fits(&f(kind, false)), "{kind:?}");
        }
        assert!(!fits(&f(Kind::Text, true)));
    }
}
