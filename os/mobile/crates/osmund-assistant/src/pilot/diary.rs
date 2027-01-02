//! What it did in apps, step by step, with small pictures, for the person to look back at and to throw away.
//! Only on this phone, only for its owner, and only for a week.

use std::fs::{self, DirBuilder, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use super::brain::Spent;
use super::picture::Picture;
use crate::store::{replace, Places};
use crate::{one_line, said, Result};

const KEPT_TASKS: usize = 12;
const KEPT_MS: u64 = 7 * 24 * 3600 * 1000;
const MOST_PICTURES: usize = 24;
/// Across, in dots: enough to see which page it was
const SMALL: usize = 180;

fn home(p: &Places) -> PathBuf {
    p.data.join("assistant-tasks")
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(0))
}

pub struct Diary {
    at: PathBuf,
    v: Value,
    pictures: usize,
}

impl Diary {
    pub fn begin(p: &Places, request: &str) -> Self {
        tidy(p);
        let id = now();
        let at = home(p).join(id.to_string());
        let _ = DirBuilder::new().recursive(true).mode(0o700).create(&at);
        let d = Self {
            at,
            v: json!({"id": id.to_string(), "at": id / 1000, "request": one_line(request, 300), "steps": [], "end": "", "done": false}),
            pictures: 0,
        };
        d.save();
        d
    }

    fn save(&self) {
        let _ = replace(&self.at.join("task.json"), &(self.v.to_string() + "\n"));
    }

    /// One step. The picture is made small here and has had its private parts painted over before.
    pub fn step(&mut self, words: &str, picture: Option<&Picture>) {
        let mut name = String::new();
        if let Some(p) = picture.filter(|_| self.pictures < MOST_PICTURES) {
            self.pictures += 1;
            name = format!("{}.png", self.pictures);
            let f = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(self.at.join(&name));
            if f.and_then(|mut f| f.write_all(&p.shrunk(SMALL).png()))
                .is_err()
            {
                name.clear();
            }
        }
        if let Some(s) = self.v["steps"].as_array_mut() {
            s.push(json!({"at": now() / 1000, "words": one_line(words, 300), "picture": name}));
        }
        self.save();
    }

    pub fn end(&mut self, words: &str, done: bool, s: Spent, seconds: u64) {
        self.v["end"] = json!(one_line(words, 600));
        self.v["done"] = json!(done);
        self.v["seconds"] = json!(seconds);
        self.v["turns"] = json!(s.turns);
        self.v["tokens"] = json!({"new": s.fresh + s.kept, "reused": s.reused, "out": s.out});
        self.v["dollars"] = json!((s.dollars * 10_000.0).round() / 10_000.0);
        self.save();
    }
}

fn ids(p: &Places) -> Vec<u64> {
    let mut all: Vec<u64> = fs::read_dir(home(p))
        .map(|d| {
            d.flatten()
                .filter_map(|e| e.file_name().to_str()?.parse().ok())
                .collect()
        })
        .unwrap_or_default();
    all.sort_unstable_by(|a, b| b.cmp(a));
    all
}

fn tidy(p: &Places) {
    for (i, id) in ids(p).into_iter().enumerate() {
        if i + 1 >= KEPT_TASKS || id + KEPT_MS < now() {
            let _ = fs::remove_dir_all(home(p).join(id.to_string()));
        }
    }
}

/// Every task, newest first, with where its pictures are.
pub fn list(p: &Places) -> Vec<Value> {
    ids(p)
        .into_iter()
        .filter(|id| id + KEPT_MS >= now())
        .filter_map(|id| {
            let at = home(p).join(id.to_string());
            let mut v: Value =
                serde_json::from_slice(&fs::read(at.join("task.json")).ok()?).ok()?;
            for s in v["steps"].as_array_mut()? {
                if let Some(n) = s["picture"].as_str().filter(|n| !n.is_empty()) {
                    s["picture"] = json!(at.join(n));
                }
            }
            Some(v)
        })
        .collect()
}

/// One task, or all of them with an empty name.
pub fn forget(p: &Places, id: &str) -> Result<()> {
    let at = match id.parse::<u64>() {
        Ok(n) => home(p).join(n.to_string()),
        Err(_) if id.is_empty() => home(p),
        Err(_) => return said("There is no such task"),
    };
    match fs::remove_dir_all(at) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => said("It could not be deleted"),
        _ => Ok(()),
    }
}
