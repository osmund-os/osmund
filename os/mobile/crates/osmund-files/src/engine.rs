//! Flea's engine: one child, one line of JSON each way (docs/protocol.md in github.com/osmund-os/flea).

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::Sender;

use serde_json::Value;

use crate::serve::Heard;

pub struct Engine {
    child: Child,
    to: Option<ChildStdin>,
}

impl Engine {
    pub fn start(tell: Sender<Heard>) -> std::io::Result<Self> {
        let program = std::env::var("OSMUND_FLEA").unwrap_or_else(|_| "flea".into());
        let mut child = Command::new(program)
            .arg("--backend")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let to = child.stdin.take();
        if let Some(from) = child.stdout.take() {
            std::thread::spawn(move || {
                for line in BufReader::new(from).split(b'\n') {
                    let Ok(line) = line else { break };
                    // A line we can't read is not an answer to anything
                    let Ok(v) = serde_json::from_slice(&line) else {
                        continue;
                    };
                    if tell.send(Heard::Flea(v)).is_err() {
                        return;
                    }
                }
                let _ = tell.send(Heard::FleaGone);
            });
        }
        Ok(Self { child, to })
    }

    /// If it is gone, `FleaGone` says so.
    pub fn ask(&mut self, request: &Value) {
        if let Some(to) = &mut self.to {
            let _ = writeln!(to, "{request}").and_then(|()| to.flush());
        }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        // The end of its input: it finishes what it is doing and leaves
        self.to = None;
        let _ = self.child.wait();
    }
}
