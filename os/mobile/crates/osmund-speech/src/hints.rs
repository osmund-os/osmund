//! Names that are likely to be said: people in Contacts, the apps that are installed, and places in the UK. Asked for
//! when listening starts, kept in memory while it lasts, and never written anywhere.

use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::io::{Read, Write};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::channel;
use std::thread;
use std::time::Duration;

use serde_json::Value;

use crate::names::MOST;

const PLACES: &str = include_str!("../data/places");
/// Contacts are not worth waiting for longer: words without them are better than no words
const WAIT: Duration = Duration::from_millis(700);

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

/// Everyone in Contacts, by their whole name and by the first part of it.
fn people(reply: &Value) -> Vec<String> {
    let whole = || {
        reply["contacts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|c| c["name"].as_str())
    };
    let first = whole()
        .filter_map(|n| n.split_whitespace().next())
        .filter(|n| n.chars().count() > 2);
    whole().chain(first).map(str::to_string).collect()
}

/// Asks the phone's contacts program, on its stdin.
fn contacts() -> Vec<String> {
    let helpers =
        env::var_os("OSMUND_HELPERS").map_or_else(|| "/usr/lib/osmund".into(), PathBuf::from);
    let child = Command::new(helpers.join("telephony"))
        .arg("ask")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn();
    let Ok(mut child) = child else {
        return Vec::new();
    };
    if let Some(mut to) = child.stdin.take() {
        let _ = to.write_all(b"{\"cmd\":\"contacts\"}\n");
    }
    let (tell, next) = channel();
    if let Some(from) = child.stdout.take() {
        thread::spawn(move || {
            let mut b = Vec::new();
            let _ = from.take(4_000_000).read_to_end(&mut b);
            let _ = tell.send(b);
        });
    }
    let reply = next
        .recv_timeout(WAIT)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok());
    let _ = child.kill();
    let _ = child.wait();
    people(&reply.unwrap_or(Value::Null))
}

/// People first, then apps, then places: if there are too many, the last ones go.
pub fn all() -> Vec<String> {
    pick(contacts().into_iter().chain(apps()))
}

fn pick(first: impl Iterator<Item = String>) -> Vec<String> {
    let mut seen = BTreeSet::new();
    first
        .chain(PLACES.lines().map(str::to_string))
        .map(|n| n.trim().to_string())
        .filter(|n| fits(n) && seen.insert(n.clone()))
        .take(MOST)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn people_by_both_names_and_before_the_rest() {
        let reply = json!({"contacts": [{"name": "Siobhan Murphy"}, {"name": "Mum"}, {"name": "0770"}, {"name": "J Doe"}]});
        let all = pick(people(&reply).into_iter());
        assert_eq!(all[..4], ["Siobhan Murphy", "Mum", "J Doe", "Siobhan"]);
        assert!(all.contains(&"Aberystwyth".into()) && !all.contains(&"0770".into()));
        assert!(people(&json!(null)).is_empty());
    }
}
