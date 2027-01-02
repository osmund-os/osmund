//! What Settings talks to. Settings runs as the person and this as root, over one socket: a line of JSON in, a line
//! out. Work that takes time goes on after the answer, and /run/osmund/updates.json says how far it is.
//!
//! An update from a file comes over the same line, so root never opens a path that somebody else named.

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;

use serde_json::{json, Value};

use crate::bundle::{LARGEST, LONGEST_HEAD};
use crate::place::Places;
use crate::state::State;
use crate::work::{keys, Stop, Worker, Yes};
use crate::{fetch, said, Problem, Result};

const BUSY: &str = "An update is being worked on already";

fn socket() -> PathBuf {
    std::env::var_os("OSMUND_UPDATE_SOCKET")
        .map_or_else(|| "/run/osmund-updates.sock".into(), PathBuf::from)
}

fn no(words: &str) -> Value {
    json!({"ok": false, "error": words})
}

fn stopped(s: Stop) -> Value {
    match s {
        Stop::Wrong(e) => no(&e.0),
        Stop::Wait(w) => json!({"ok": false, "wait": w}),
    }
}

/// One question on `from`, its answer on `to`, and then the work.
pub fn answer(p: &Places, from: &mut impl BufRead, to: &mut impl Write) -> Result<()> {
    let mut line = String::new();
    from.by_ref()
        .take(8000)
        .read_line(&mut line)
        .map_err(|e| Problem(e.to_string()))?;
    let q: Value = serde_json::from_str(&line).unwrap_or(Value::Null);
    // Who asked may be gone. The work is done all the same
    let mut reply = |v: &Value| {
        let _ = writeln!(to, "{v}");
        let _ = to.flush();
    };
    let cmd = q["cmd"].as_str().unwrap_or("");
    if cmd == "state" {
        let mut v = State::load(p).shown(p, &Value::Null, keys(p).len());
        // While somebody works, what they say counts
        if Worker::take(p)?.is_none() {
            if let Some(now) = fs::read(p.run().join("updates.json"))
                .ok()
                .and_then(|t| serde_json::from_slice::<Value>(&t).ok())
            {
                v = now;
            }
        } else {
            crate::state::show(p, &v);
        }
        v["ok"] = json!(true);
        reply(&v);
        return Ok(());
    }
    if cmd == "stop" {
        let _ = fs::write(p.run().join("updates-stop"), "");
        reply(&json!({"ok": true}));
        return Ok(());
    }
    let Some(mut w) = Worker::take(p)? else {
        reply(&no(BUSY));
        return Ok(());
    };
    let yes = Yes {
        anyway: q["anyway"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect(),
        older: q["older"] == true,
    };
    match cmd {
        "how" => {
            let how = q["how"].as_str().unwrap_or("");
            if !["ask", "night", "off"].contains(&how) {
                reply(&no("That is not a choice"));
                return Ok(());
            }
            w.state.how = how.into();
            w.state.save(p)?;
            w.idle();
            reply(&json!({"ok": true}));
        }
        "look" => {
            reply(&json!({"ok": true}));
            let r = fetch::look(&mut w);
            finish(&mut w, r.map(|()| String::new()))?;
        }
        "file" => {
            let size = q["size"].as_u64().unwrap_or(0);
            let r = take_file(&mut w, size, from);
            match &r {
                Ok(()) => reply(&json!({"ok": true})),
                Err(e) => reply(&no(&e.0)),
            }
            finish(&mut w, r.map(|()| String::new()))?;
        }
        "forget" => {
            let _ = fs::remove_file(w.bundle());
            w.state.waiting = None;
            w.end("", false)?;
            reply(&json!({"ok": true}));
        }
        "install" | "back" => {
            // Said before the answer, so that the question can be put; the rest comes in the state
            let waits: Vec<_> = crate::phone::waits(p, false)
                .into_iter()
                .filter(|x| !yes.anyway.iter().any(|a| a == x.id))
                .collect();
            if !waits.is_empty() {
                reply(&stopped(Stop::Wait(waits)));
                return Ok(());
            }
            if cmd == "install" {
                if let Err(e) = get_first(&mut w, &mut reply) {
                    return finish(&mut w, Err(e));
                }
            }
            let done = if cmd == "install" {
                w.install(&yes)
            } else {
                w.back(&yes)
            };
            match done {
                Ok(()) => {
                    reply(&json!({"ok": true}));
                    let name = p.installed().name;
                    let words = match (cmd, w.state.trial.is_some()) {
                        (_, true) => {
                            format!("{name} is in place. Part of it starts to work after a restart")
                        }
                        ("back", _) => format!("Back to: {name}"),
                        _ => format!("Updated to {name}"),
                    };
                    w.end(&words, false)?;
                }
                Err(s) => {
                    let words = match &s {
                        Stop::Wrong(e) => e.0.clone(),
                        Stop::Wait(_) => String::new(),
                    };
                    reply(&stopped(s));
                    w.end(&words, !words.is_empty())?;
                }
            }
        }
        _ => reply(&no("That is not something updates do")),
    }
    Ok(())
}

fn get_first(w: &mut Worker, reply: &mut impl FnMut(&Value)) -> Result<()> {
    if w.state.waiting.as_ref().is_some_and(|x| !x.ready) {
        fetch::get(w).inspect_err(|e| reply(&no(&e.0)))?;
    }
    Ok(())
}

fn finish(w: &mut Worker, r: Result<String>) -> Result<()> {
    match r {
        Ok(words) => w.end(&words, false),
        Err(e) => w.end(&e.0, true),
    }
}

fn take_file(w: &mut Worker, size: u64, from: &mut impl Read) -> Result<()> {
    if size == 0 || size > LARGEST + LONGEST_HEAD {
        return said("This is not an OSmund update");
    }
    let part = w.p.kept().join("file.part");
    let _ = fs::remove_file(&part);
    w.busy("check", 0.0);
    let mut out = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&part)?;
    let n = io::copy(&mut from.take(size), &mut out)?;
    out.sync_all()?;
    if n != size {
        let _ = fs::remove_file(&part);
        return said("The file could not be read to its end");
    }
    w.accept(&part, true)
}

/// The person's side: the question on stdin, {"cmd": "file", "path": ...} with the file itself behind it.
pub fn ask(text: &str) -> Value {
    let gone = || no("The part that installs updates isn't running");
    let mut q: Value = serde_json::from_str(text).unwrap_or(Value::Null);
    let mut file = None;
    if q["cmd"] == "file" {
        let path = q["path"].as_str().unwrap_or("").to_string();
        let Ok(f) = File::open(&path) else {
            return no("That file can't be opened");
        };
        let Ok(m) = f.metadata() else {
            return no("That file can't be opened");
        };
        if !m.is_file() {
            return no("This is not an OSmund update");
        }
        q = json!({"cmd": "file", "size": m.len()});
        file = Some(f.take(m.len()));
    }
    let Ok(mut s) = UnixStream::connect(socket()) else {
        return gone();
    };
    if writeln!(s, "{q}").is_err() {
        return gone();
    }
    if let Some(mut f) = file {
        // It may hang up before the end, with a reason
        let _ = io::copy(&mut f, &mut s);
    }
    let mut line = String::new();
    let _ = BufReader::new(s.take(1 << 20)).read_line(&mut line);
    serde_json::from_str(&line).unwrap_or_else(|_| gone())
}
