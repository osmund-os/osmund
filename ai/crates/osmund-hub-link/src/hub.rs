//! Runs the hub's own commands. Nothing goes through a shell: values are single arguments of
//! the form `--flag=value`, and words people wrote go on standard input.

use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use osmund_ai_core::link::{Code, LinkError};
use serde::de::DeserializeOwned;
use serde_json::Value;

const LONGEST: Duration = Duration::from_secs(80);
const MOST: u64 = 48 * 1024 * 1024;

pub type Result<T> = std::result::Result<T, LinkError>;

fn program(var: &str, usual: &str) -> String {
    std::env::var(var).ok().filter(|v| !v.is_empty()).unwrap_or_else(|| usual.into())
}
pub fn ai() -> String {
    program("OSMUND_AI_BIN", "obuntu-ai")
}
pub fn usage() -> String {
    program("OSMUND_AI_USAGE_BIN", "obuntu-ai-usage")
}
pub fn companion() -> String {
    program("OSMUND_PHONE_BIN", "obuntu-phone")
}

pub fn failed(words: impl Into<String>) -> LinkError {
    LinkError::new(Code::Failed, words)
}

/// Standard output of a command, whatever its exit code. `words` goes on its standard input.
pub fn run(bin: &str, args: &[String], words: Option<&[u8]>) -> Result<(bool, Vec<u8>)> {
    let mut child = Command::new(bin)
        .args(args)
        .env("OBUNTU_AI_CLIENT", "osmund-hub-link")
        .stdin(if words.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| failed("The AI Hub isn't installed on the computer."))?;
    let (mut stdin, stdout) = (child.stdin.take(), child.stdout.take());
    let words = words.map(<[u8]>::to_vec);
    thread::spawn(move || {
        if let (Some(mut i), Some(w)) = (stdin.take(), words) {
            let _ = i.write_all(&w);
        }
    });
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut out = Vec::new();
        let whole = stdout.is_some_and(|o| o.take(MOST + 1).read_to_end(&mut out).is_ok());
        let _ = tx.send((whole && out.len() as u64 <= MOST, out));
    });
    let until = Instant::now() + LONGEST;
    let got = rx.recv_timeout(LONGEST);
    let code = loop {
        match child.try_wait() {
            Ok(Some(c)) => break Some(c),
            Ok(None) if got.is_ok() && Instant::now() < until => thread::sleep(Duration::from_millis(5)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    match (got, code) {
        (Ok((true, out)), Some(c)) => Ok((c.success(), out)),
        _ => Err(failed("The AI Hub took too long to answer.")),
    }
}

/// A command's JSON. Its `{"error": ...}` becomes a refusal with the same words.
pub fn json(bin: &str, args: &[String], words: Option<&[u8]>) -> Result<Value> {
    let (ok, out) = run(bin, args, words)?;
    let v: Value = serde_json::from_slice(&out).unwrap_or(Value::Null);
    if let Some(e) = v.get("error").and_then(Value::as_str) {
        let code = if e.starts_with("no thread") || e.starts_with("no such attachment") {
            Code::NotFound
        } else if ["still working", "wait for the thread", "stop the thread", "stop its sub-threads", "before settling", "end its turn"]
            .iter()
            .any(|w| e.contains(w))
        {
            Code::Busy
        } else if e.contains("can be applied there only") {
            Code::NotAllowed
        } else {
            Code::Failed
        };
        return Err(LinkError::new(code, e));
    }
    if !ok || v.is_null() {
        return Err(failed("The AI Hub didn't give an answer."));
    }
    Ok(v)
}

pub fn threads(args: &[&str], more: Vec<String>, words: Option<&str>) -> Result<Value> {
    let mut a: Vec<String> = vec!["threads".into()];
    a.extend(args.iter().map(|s| s.to_string()));
    a.extend(more);
    json(&ai(), &a, words.map(str::as_bytes))
}

pub fn typed<T: DeserializeOwned>(v: Value) -> Result<T> {
    serde_json::from_value(v).map_err(|_| failed("The AI Hub's answer wasn't understood."))
}
