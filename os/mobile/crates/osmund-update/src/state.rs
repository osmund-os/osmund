//! What is remembered between starts, and what Settings is shown.

use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::bundle::Manifest;
use crate::place::Places;
use crate::{disk, Result};

/// An update that is in place and not yet kept.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Trial {
    pub from: String,
    pub to: String,
    /// Which start of the phone it was put in place in
    pub boot: String,
    /// Part of it only works after a restart, so it is kept after one that went well
    pub restart: bool,
    /// Starts since then that did not say they went well
    pub starts: u32,
    /// Services that were switched on for it
    pub wants: Vec<String>,
    /// The person asked to go back, so this is no failure of the version it leaves
    pub back: bool,
    /// What worked before it, and must work after the restart too
    pub modem: bool,
    pub touch: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Failed {
    pub number: u64,
    pub name: String,
    pub why: String,
    pub at: i64,
}

/// A version that could be installed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Waiting {
    pub number: u64,
    pub name: String,
    pub notes: Vec<String>,
    /// Bytes to fetch
    pub size: u64,
    /// It is on the phone, whole and checked
    pub ready: bool,
    /// It is not newer than what is installed
    pub older: bool,
    /// From a file, not found by looking
    pub file: bool,
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    /// "ask", "night" or "off"
    pub how: String,
    pub previous: String,
    pub trial: Option<Trial>,
    pub failed: Option<Failed>,
    pub waiting: Option<Waiting>,
    pub looked: i64,
    pub updated: i64,
    /// Settings files that are not OSmund's any more, as someone changed them
    pub kept: Vec<String>,
    /// What the last piece of work ended with
    pub note: String,
    pub wrong: bool,
    /// A version the person went back from: never put on again by itself
    pub skip: u64,
}

impl Default for State {
    fn default() -> Self {
        Self {
            how: "ask".into(),
            previous: String::new(),
            trial: None,
            failed: None,
            waiting: None,
            looked: 0,
            updated: 0,
            kept: Vec::new(),
            note: String::new(),
            wrong: false,
            skip: 0,
        }
    }
}

pub fn seconds() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0))
}

impl State {
    pub fn load(p: &Places) -> Self {
        fs::read(p.kept().join("state.json"))
            .ok()
            .and_then(|t| serde_json::from_slice(&t).ok())
            .unwrap_or_default()
    }
    pub fn save(&self, p: &Places) -> Result<()> {
        disk::folder(&p.kept(), 0o700)?;
        let text = serde_json::to_vec(self).unwrap_or_default();
        Ok(disk::write(&p.kept().join("state.json"), &text, 0o600)?)
    }

    /// Everything a page needs. `busy` is what is being done: {"at": "get", "part": 0.4}
    pub fn shown(&self, p: &Places, busy: &Value, keys: usize) -> Value {
        let now = p.installed();
        let brief = |m: &Manifest| json!({"number": m.number, "name": m.name, "notes": m.notes, "made": m.made});
        let back = match &self.trial {
            None if !self.previous.is_empty() => p.manifest(&self.previous).ok(),
            _ => None,
        };
        let waiting = self.waiting.as_ref().map(|w| {
            json!({"number": w.number, "name": w.name, "notes": w.notes, "size": w.size, "ready": w.ready, "older": w.older, "file": w.file})
        });
        json!({
            "version": brief(&now),
            "back": back.as_ref().map(brief),
            "waiting": waiting,
            "how": self.how,
            "looked": self.looked,
            "updated": self.updated,
            "busy": busy,
            "failed": self.failed,
            "kept": self.kept,
            "restart": self.trial.as_ref().is_some_and(|t| t.restart),
            "note": self.note,
            "wrong": self.wrong,
            "keys": keys,
        })
    }
}

/// Written into the same file each time: the shell watches it.
pub fn show(p: &Places, what: &Value) {
    let _ = disk::folder(&p.run(), 0o755);
    let _ = fs::write(p.run().join("updates.json"), format!("{what}\n"));
}
