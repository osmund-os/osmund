//! Names that are likely to be said: what the phone's other programs put in a file in memory (contacts), the apps
//! that are installed, and places in the UK. Read when listening starts, kept only while it lasts.

use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::PathBuf;

use crate::names::MOST;

/// One name to a line, in the session's private folder in memory. Whoever writes it deletes it
pub const FILE: &str = "speech-names";
const PLACES: &str = include_str!("../data/places");

fn fits(n: &str) -> bool {
    (2..=40).contains(&n.chars().count())
        && n.chars().any(char::is_alphabetic)
        && !n.chars().any(char::is_control)
}

fn apps() -> Vec<String> {
    let mut dirs: Vec<PathBuf> = vec![
        "/usr/share/applications".into(),
        "/usr/local/share/applications".into(),
    ];
    dirs.extend(env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share/applications")));
    let mut all = Vec::new();
    for f in dirs
        .iter()
        .filter_map(|d| fs::read_dir(d).ok())
        .flatten()
        .flatten()
        .take(500)
    {
        if f.path().extension().is_none_or(|e| e != "desktop") {
            continue;
        }
        let text = fs::read_to_string(f.path()).unwrap_or_default();
        let entry = text.split("\n[").next().unwrap_or("");
        if !entry
            .lines()
            .any(|l| l == "NoDisplay=true" || l == "Hidden=true")
        {
            all.extend(
                entry
                    .lines()
                    .find_map(|l| l.strip_prefix("Name="))
                    .map(str::to_string),
            );
        }
    }
    all
}

/// Contacts first, then apps, then places: if there are too many, the last ones go.
pub fn all() -> Vec<String> {
    let given = env::var_os("XDG_RUNTIME_DIR")
        .and_then(|d| fs::read_to_string(PathBuf::from(d).join(FILE)).ok())
        .unwrap_or_default();
    let mut seen = BTreeSet::new();
    given
        .lines()
        .map(str::to_string)
        .chain(apps())
        .chain(PLACES.lines().map(str::to_string))
        .map(|n| n.trim().to_string())
        .filter(|n| fits(n) && seen.insert(n.clone()))
        .take(MOST)
        .collect()
}
