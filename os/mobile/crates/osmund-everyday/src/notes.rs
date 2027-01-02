//! Notes: a folder of plain text files, one for each. The first line is the title, a line that begins with
//! "- [ ]" is something to tick, and nothing about a note is anywhere else but which are pinned.

use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use osmund_files::trash;
use serde_json::{json, Value};

use crate::ask::{words, Places};
use crate::files;
use crate::{said, Problem, Result};

/// The longest note, and how many are looked at.
const LONGEST: u64 = 1_000_000;
const MOST: usize = 5000;

fn folder(p: &Places) -> PathBuf {
    p.home.join("Documents/Notes")
}

fn is_note(name: &str) -> bool {
    files::plain_name(name)
        && Path::new(name)
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| ["md", "txt", "markdown"].contains(&e.to_ascii_lowercase().as_str()))
}

/// Which version of a note someone has, so that two who write never undo each other.
fn mark(bytes: &[u8]) -> String {
    let mut h = DefaultHasher::new();
    bytes.hash(&mut h);
    format!("{:016x}", h.finish())
}

/// A line without what makes it a heading, a list or a box to tick.
fn bare(line: &str) -> &str {
    let t = line.trim();
    let t = t.trim_start_matches('#').trim_start();
    for p in ["- [ ] ", "- [x] ", "- [X] ", "- ", "* "] {
        if let Some(r) = t.strip_prefix(p) {
            return r.trim();
        }
    }
    if ["- [ ]", "- [x]", "-", "*"].contains(&t) {
        ""
    } else {
        t
    }
}

fn title(text: &str) -> String {
    let first = text.lines().map(bare).find(|l| !l.is_empty());
    first.unwrap_or("").chars().take(120).collect()
}

fn pins(p: &Places) -> Vec<String> {
    let text = files::read(&p.data.join("notes.json"), LONGEST).unwrap_or_default();
    let v: Value = serde_json::from_slice(&text).unwrap_or(Value::Null);
    let all = v["pinned"].as_array().cloned().unwrap_or_default();
    all.iter()
        .filter_map(|n| n.as_str().map(String::from))
        .collect()
}

fn keep_pins(p: &Places, all: &[String]) -> Result<()> {
    files::folder(&p.data)?;
    files::write(
        &p.data.join("notes.json"),
        json!({ "pinned": all }).to_string().as_bytes(),
    )
}

fn list(p: &Places, find: &str) -> Value {
    let pinned = pins(p);
    let wants: Vec<String> = find
        .to_lowercase()
        .split_whitespace()
        .map(String::from)
        .collect();
    let mut out = vec![];
    for e in fs::read_dir(folder(p))
        .into_iter()
        .flatten()
        .flatten()
        .take(MOST)
    {
        let Ok(name) = e.file_name().into_string() else {
            continue;
        };
        if !is_note(&name) {
            continue;
        }
        let Some(bytes) = files::read(&e.path(), LONGEST) else {
            continue;
        };
        let text = String::from_utf8_lossy(&bytes);
        if !wants.is_empty() {
            let low = text.to_lowercase();
            if !wants.iter().all(|w| low.contains(w.as_str())) {
                continue;
            }
        }
        let at = e.metadata().ok().and_then(|m| m.modified().ok());
        let at = at
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs());
        // What it says after its title, or around what was looked for
        let mut lines = text.lines().map(bare).filter(|l| !l.is_empty()).skip(1);
        let hit = wants.first().and_then(|w| {
            text.lines()
                .map(bare)
                .filter(|l| !l.is_empty())
                .skip(1)
                .find(|l| l.to_lowercase().contains(w.as_str()))
        });
        let more: String = match hit {
            Some(l) => l.chars().take(160).collect(),
            None => lines
                .by_ref()
                .take(3)
                .collect::<Vec<_>>()
                .join("  ")
                .chars()
                .take(160)
                .collect(),
        };
        let boxes = text.lines().filter_map(|l| ticked(l).map(|t| t.0));
        let (done, all) = boxes.fold((0, 0), |(d, a), on| (d + usize::from(on), a + 1));
        out.push((
            !pinned.contains(&name),
            std::cmp::Reverse(at),
            json!({"name": name, "title": title(&text), "more": more, "at": at, "pinned": pinned.contains(&name), "done": done, "boxes": all}),
        ));
    }
    out.sort_by(|a, b| (a.0, a.1, a.2["name"].as_str()).cmp(&(b.0, b.1, b.2["name"].as_str())));
    json!({"notes": out.into_iter().map(|o| o.2).collect::<Vec<_>>()})
}

/// A note as a widget on home shows it: the one that is asked for, or else the one at the top of the list.
fn glance(p: &Places, name: &str) -> Value {
    let all = list(p, "");
    let notes = all["notes"].as_array().map_or(&[][..], Vec::as_slice);
    let Some(n) = notes.iter().find(|n| n["name"] == name).or(notes.first()) else {
        return json!({ "note": null });
    };
    let at = folder(p).join(words(n, "name"));
    let text = files::read(&at, LONGEST).unwrap_or_default();
    let text = String::from_utf8_lossy(&text);
    let lines = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .skip(1)
        .take(20)
        .map(|l| {
            let t: String = bare(l).chars().take(120).collect();
            let on = ticked(l).map(|t| t.0);
            json!({"t": t, "box": on.is_some(), "on": on == Some(true)})
        })
        .collect::<Vec<_>>();
    json!({"note": {"name": n["name"], "title": n["title"], "lines": lines}})
}

/// A line to tick: whether it is, and where its words begin.
pub fn ticked(line: &str) -> Option<(bool, usize)> {
    let from = line.len() - line.trim_start().len();
    let t = &line[from..];
    for (p, on) in [("- [ ]", false), ("- [x]", true), ("- [X]", true)] {
        if let Some(r) = t.strip_prefix(p) {
            if r.is_empty() || r.starts_with(' ') {
                return Some((on, from + p.len() + usize::from(!r.is_empty())));
            }
        }
    }
    None
}

fn there(p: &Places, name: &str) -> Result<PathBuf> {
    if !is_note(name) {
        return said("That is not a note");
    }
    Ok(folder(p).join(name))
}

fn open(p: &Places, name: &str) -> Result<Value> {
    let at = there(p, name)?;
    if !at.exists() {
        return said("That note is gone");
    }
    let Some(bytes) = files::read(&at, LONGEST) else {
        return said("That note is too long to open here");
    };
    let mark = mark(&bytes);
    Ok(match String::from_utf8(bytes) {
        Ok(text) => {
            json!({"name": name, "title": title(&text), "text": text, "mark": mark, "locked": false})
        }
        // Saving would change letters that are in no alphabet we know
        Err(e) => {
            json!({"name": name, "title": "", "text": String::from_utf8_lossy(e.as_bytes()), "mark": mark, "locked": true})
        }
    })
}

fn save(p: &Places, q: &Value) -> Result<Value> {
    let (name, text) = (words(q, "name"), words(q, "text"));
    if text.len() as u64 > LONGEST {
        return said("This note is too long. Begin another one");
    }
    let _lock = files::hold(&p.data, "notes.lock")?;
    let fresh = || files::name_for(&title(text), "Note");
    let (mut name, mut apart) = (name.to_string(), false);
    if name.is_empty() {
        if text.trim().is_empty() {
            return Ok(json!({"name": "", "mark": "", "apart": false}));
        }
        name = files::write_new(&folder(p), &fresh(), ".md", text.as_bytes())?;
    } else {
        let at = there(p, &name)?;
        let was = files::read(&at, LONGEST);
        if was.as_deref().is_some_and(|w| w == text.as_bytes()) {
            // Nothing to write
        } else if was.as_ref().is_some_and(|w| mark(w) == words(q, "mark")) {
            files::write(&at, text.as_bytes())?;
        } else {
            // Something else wrote to it, or it is gone. Both are kept
            apart = was.is_some();
            name = files::write_new(&folder(p), &fresh(), ".md", text.as_bytes())?;
        }
    }
    // The file is called what the note is called, once its writer has gone. A name of someone's own stays
    let old = words(q, "title");
    if q["done"] == true && name == words(q, "name") && !title(text).is_empty() {
        let (stem, end) = name.rsplit_once('.').unwrap_or((&name, ""));
        let had = files::name_for(old, "Note");
        let number = stem.strip_prefix(had.as_str()).unwrap_or("x");
        let ours = number.is_empty()
            || number
                .strip_prefix(' ')
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
        if ours && fresh() != had {
            let to = files::free(
                &folder(p).join(&name),
                &folder(p),
                &fresh(),
                &format!(".{end}"),
            )?;
            let mut all = pins(p);
            if let Some(n) = all.iter_mut().find(|n| **n == name) {
                n.clone_from(&to);
                keep_pins(p, &all)?;
            }
            name = to;
        }
    }
    Ok(json!({"name": name, "title": title(text), "mark": mark(text.as_bytes()), "apart": apart}))
}

pub fn answer(q: &Value, p: &Places) -> Result<Value> {
    let name = words(q, "name");
    match words(q, "cmd") {
        "list" => Ok(list(p, words(q, "find"))),
        "glance" => Ok(glance(p, name)),
        "open" => open(p, name),
        "save" => save(p, q),
        "pin" => {
            there(p, name)?;
            let _lock = files::hold(&p.data, "notes.lock")?;
            let mut all = pins(p);
            all.retain(|n| n != name && folder(p).join(n).exists());
            if q["on"] == true {
                all.push(name.into());
            }
            keep_pins(p, &all)?;
            Ok(json!({}))
        }
        "delete" => {
            let at = there(p, name)?;
            let held = trash::put(&p.bins()[0], &at, &p.now_words()).map_err(Problem)?;
            Ok(json!({ "held": held.to_string_lossy() }))
        }
        "undo" => {
            let back = trash::restore(&p.bins(), Path::new(words(q, "held"))).map_err(Problem)?;
            let name = back.file_name().unwrap_or_default().to_string_lossy();
            Ok(json!({ "name": name }))
        }
        _ => said("That is not something Notes does"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn places() -> (tempfile::TempDir, Places) {
        let d = tempfile::tempdir().unwrap();
        let p = Places {
            home: d.path().into(),
            data: d.path().join("data/osmund"),
            cache: d.path().join("cache"),
        };
        (d, p)
    }
    fn ask(p: &Places, q: Value) -> Value {
        crate::ask::answer(&q, p)
    }

    #[test]
    fn a_note_is_a_file_that_is_called_what_it_is() {
        let (_d, p) = places();
        let r = ask(
            &p,
            json!({"app": "notes", "cmd": "save", "name": "", "text": "Shopping\n- [ ] milk\n- [x] eggs\n"}),
        );
        assert_eq!(r["name"], "Shopping.md");
        assert_eq!(
            fs::read_to_string(folder(&p).join("Shopping.md")).unwrap(),
            "Shopping\n- [ ] milk\n- [x] eggs\n"
        );
        let l = ask(&p, json!({"app": "notes", "cmd": "list"}));
        let n = &l["notes"][0];
        assert_eq!(
            (&n["title"], &n["more"], &n["done"], &n["boxes"]),
            (
                &json!("Shopping"),
                &json!("milk  eggs"),
                &json!(1),
                &json!(2)
            )
        );
        // A new title, and the file follows when the writer goes
        ask(
            &p,
            json!({"app": "notes", "cmd": "pin", "name": "Shopping.md", "on": true}),
        );
        let r = ask(
            &p,
            json!({"app": "notes", "cmd": "save", "name": "Shopping.md", "mark": r["mark"], "title": "Shopping", "text": "Party\n", "done": true}),
        );
        assert_eq!(r["name"], "Party.md");
        assert_eq!(
            ask(&p, json!({"app": "notes", "cmd": "list"}))["notes"][0]["pinned"],
            true
        );
        let g = ask(
            &p,
            json!({"app": "notes", "cmd": "glance", "name": "nothing"}),
        );
        assert_eq!(
            (&g["note"]["name"], &g["note"]["lines"]),
            (&json!("Party.md"), &json!([]))
        );
        // One that someone named themselves keeps its name
        fs::write(folder(&p).join("mine.txt"), "One").unwrap();
        let o = ask(
            &p,
            json!({"app": "notes", "cmd": "open", "name": "mine.txt"}),
        );
        let r = ask(
            &p,
            json!({"app": "notes", "cmd": "save", "name": "mine.txt", "mark": o["mark"], "title": "One", "text": "Two", "done": true}),
        );
        assert_eq!(r["name"], "mine.txt");
    }

    #[test]
    fn nothing_is_ever_lost() {
        let (_d, p) = places();
        let r = ask(&p, json!({"app": "notes", "cmd": "save", "text": "A"}));
        fs::write(folder(&p).join("A.md"), "from elsewhere").unwrap();
        let r = ask(
            &p,
            json!({"app": "notes", "cmd": "save", "name": "A.md", "mark": r["mark"], "text": "A mine"}),
        );
        assert_eq!(
            (&r["name"], &r["apart"]),
            (&json!("A mine.md"), &json!(true))
        );
        assert_eq!(
            fs::read_to_string(folder(&p).join("A.md")).unwrap(),
            "from elsewhere"
        );
        // Deleted, and back
        let d = ask(&p, json!({"app": "notes", "cmd": "delete", "name": "A.md"}));
        assert!(!folder(&p).join("A.md").exists());
        assert_eq!(
            ask(
                &p,
                json!({"app": "notes", "cmd": "undo", "held": d["held"]})
            )["name"],
            "A.md"
        );
        assert_eq!(
            fs::read_to_string(folder(&p).join("A.md")).unwrap(),
            "from elsewhere"
        );
        // Written to while it was deleted: the writing stays
        let r = ask(
            &p,
            json!({"app": "notes", "cmd": "save", "name": "gone.md", "mark": "x", "text": "late"}),
        );
        assert_eq!(
            (&r["name"], &r["apart"]),
            (&json!("late.md"), &json!(false))
        );
    }

    #[test]
    fn only_notes_are_reached() {
        let (_d, p) = places();
        for name in ["../secret.md", "/etc/passwd", ".x.md", "a.sh", ""] {
            for cmd in ["open", "delete", "pin"] {
                assert_eq!(
                    ask(&p, json!({"app": "notes", "cmd": cmd, "name": name}))["ok"],
                    false,
                    "{cmd} {name}"
                );
            }
        }
        assert_eq!(
            ask(
                &p,
                json!({"app": "notes", "cmd": "undo", "held": "/etc/passwd"})
            )["ok"],
            false
        );
        fs::create_dir_all(folder(&p)).unwrap();
        fs::write(folder(&p).join("bad.md"), b"caf\xe9").unwrap();
        assert_eq!(
            ask(&p, json!({"app": "notes", "cmd": "open", "name": "bad.md"}))["locked"],
            true
        );
        fs::write(folder(&p).join("big.md"), vec![b'a'; 1_000_001]).unwrap();
        assert_eq!(
            ask(&p, json!({"app": "notes", "cmd": "list"}))["notes"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn found_by_any_of_its_words() {
        let (_d, p) = places();
        for t in ["Garden\nPlant the Roses in March", "Work\nCall the plumber"] {
            ask(&p, json!({"app": "notes", "cmd": "save", "text": t}));
        }
        let hit = |w: &str| {
            let l = ask(&p, json!({"app": "notes", "cmd": "list", "find": w}));
            l["notes"]
                .as_array()
                .unwrap()
                .iter()
                .map(|n| n["title"].as_str().unwrap().to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(hit("roses march"), ["Garden"]);
        assert_eq!(hit("the").len(), 2);
        assert!(hit("roses plumber").is_empty());
    }

    #[test]
    fn boxes() {
        assert_eq!(ticked("- [ ] milk"), Some((false, 6)));
        assert_eq!(ticked("  - [x] milk"), Some((true, 8)));
        assert_eq!(ticked("- [ ]"), Some((false, 5)));
        assert_eq!(ticked("- milk"), None);
        assert_eq!(ticked("- [ ]x"), None);
    }
}
