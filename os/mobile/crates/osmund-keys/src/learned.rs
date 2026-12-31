//! Words and pairs this person uses, from ordinary fields only. One private file, and all of it can be
//! forgotten or never kept at all.

use std::collections::{BTreeMap, HashMap};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::Path;
use std::{fs, io};

use serde::{Deserialize, Serialize};

/// The most that is kept; the least used go first
const WORDS: usize = 4000;
const PAIRS: usize = 8000;

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
struct Word {
    shown: String,
    times: u32,
    /// Its owner put it back after it was changed, or picked it as typed
    #[serde(default)]
    kept: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Learned {
    words: BTreeMap<String, Word>,
    pairs: HashMap<String, BTreeMap<String, u32>>,
    /// The newest first
    #[serde(default)]
    emoji: Vec<String>,
    #[serde(skip)]
    pub changed: bool,
    /// Goes up with every change
    #[serde(skip)]
    count: u64,
}

impl Learned {
    pub fn load(path: &Path) -> Self {
        fs::read_to_string(path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    /// Written whole beside the old file, then put in its place, for its owner's eyes only
    pub fn save(&mut self, path: &Path) -> io::Result<()> {
        if let Some(dir) = path.parent() {
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(dir)?;
        }
        let new = path.with_extension("new");
        let _ = fs::remove_file(&new);
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&new)?;
        f.write_all(serde_json::to_string(self)?.as_bytes())?;
        f.sync_all()?;
        fs::rename(&new, path)?;
        self.changed = false;
        Ok(())
    }

    pub fn forget(&mut self, path: &Path) -> io::Result<()> {
        *self = Self {
            count: self.count + 1,
            ..Self::default()
        };
        match fs::remove_file(path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    pub fn emoji(&self) -> &[String] {
        &self.emoji
    }

    pub fn hear_emoji(&mut self, e: &str) {
        self.emoji.retain(|x| x != e);
        self.emoji.insert(0, e.to_string());
        self.emoji.truncate(40);
        self.changed = true;
        self.count += 1;
    }

    pub fn changes(&self) -> u64 {
        self.count
    }

    pub fn times(&self, key: &str) -> u32 {
        self.words.get(key).map_or(0, |w| w.times)
    }

    pub fn kept(&self, key: &str) -> bool {
        self.words.get(key).is_some_and(|w| w.kept || w.times >= 3)
    }

    pub fn shown<'a>(&'a self, key: &'a str) -> &'a str {
        self.words.get(key).map_or(key, |w| w.shown.as_str())
    }

    pub fn after(&self, one: &str) -> impl Iterator<Item = (&str, u32)> {
        self.pairs
            .get(one)
            .into_iter()
            .flatten()
            .map(|(w, n)| (w.as_str(), *n))
    }

    /// Used more than once, or it may just have been a slip
    pub fn starting<'a>(&'a self, key: &'a str) -> impl Iterator<Item = (&'a str, u32)> {
        self.words
            .range(key.to_string()..)
            .take_while(move |(w, _)| w.starts_with(key))
            .filter(|(_, w)| w.times > 1 || w.kept)
            .map(|(k, w)| (k.as_str(), w.times))
    }

    /// One word was typed after `one`
    pub fn hear(&mut self, one: Option<&str>, shown: &str, kept: bool) {
        let key = crate::words::key_of(shown);
        let letters = key.chars().filter(|c| c.is_alphabetic()).count();
        if letters == 0
            || key.chars().count() > 24
            || key.chars().any(|c| !c.is_alphabetic() && c != '\'')
        {
            return;
        }
        let w = self.words.entry(key.clone()).or_default();
        w.times = w.times.saturating_add(1);
        w.kept |= kept;
        // At the start of a sentence a capital says nothing
        if w.shown.is_empty() || one != Some("^") {
            w.shown = if one == Some("^") {
                key.clone()
            } else {
                shown.to_string()
            };
        }
        if let Some(one) = one.filter(|o| !o.is_empty()) {
            *self
                .pairs
                .entry(one.to_string())
                .or_default()
                .entry(key)
                .or_default() += 1;
        }
        self.changed = true;
        self.count += 1;
        self.trim();
    }

    fn trim(&mut self) {
        if self.words.len() > WORDS + WORDS / 10 {
            let mut n: Vec<u32> = self.words.values().map(|w| w.times).collect();
            n.sort_unstable();
            let least = n[n.len() - WORDS];
            self.words.retain(|_, w| w.times > least || w.kept);
        }
        if self.pairs.values().map(BTreeMap::len).sum::<usize>() > PAIRS + PAIRS / 10 {
            for p in self.pairs.values_mut() {
                p.retain(|_, n| *n > 1);
                p.values_mut().for_each(|n| *n -= *n / 4);
            }
            self.pairs.retain(|_, p| !p.is_empty());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn kept_privately_and_forgotten() {
        let dir = std::env::temp_dir().join(format!("osmund-keys-{}", std::process::id()));
        let path = dir.join("keys/learned.json");
        let mut l = Learned::default();
        l.hear(Some("^"), "Zorblax", false);
        l.hear(Some("my"), "Zorblax", false);
        assert_eq!(l.starting("zor").collect::<Vec<_>>(), [("zorblax", 2)]);
        assert_eq!(l.shown("zorblax"), "Zorblax");
        l.save(&path).unwrap();
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(
            Learned::load(&path),
            Learned {
                changed: false,
                count: 0,
                ..l.clone()
            }
        );
        l.forget(&path).unwrap();
        assert!(!path.exists() && l.times("zorblax") == 0);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn numbers_and_codes_are_not_words() {
        let mut l = Learned::default();
        for w in ["1234", "pa55word", "", "a@b.uk"] {
            l.hear(None, w, false);
        }
        assert_eq!(l, Learned::default());
    }
}
