//! What Settings asks. Questions come as JSON on stdin, so no passphrase is ever in the process list. Work that takes
//! time goes on in a process of its own, which outlives the shell, and backup.json in the session's folder says how far.

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use serde_json::{json, Value};

use crate::cable::Cable;
use crate::make::{Made, ENDING};
use crate::plan::{self, Plan};
use crate::seal::Reader;
use crate::things::{folders, Places, KINDS};
use crate::{back, said, Problem, Result};

struct Told {
    p: Places,
    last: (String, f64),
}

impl Told {
    fn new(p: &Places) -> Self {
        Self {
            p: p.clone(),
            last: (String::new(), -1.0),
        }
    }
    /// Into the same file each time: the shell watches it.
    fn say(&self, v: &Value) {
        let at = self.p.runtime.join("backup.json");
        let f = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(at);
        if let Ok(mut f) = f {
            let _ = writeln!(f, "{v}");
        }
    }
    fn part(&mut self, at: &str, part: f64) {
        if self.last.0 != at || part - self.last.1 >= 0.01 {
            self.last = (at.into(), part);
            self.say(&json!({"busy": {"at": at, "part": (part * 100.0).round() / 100.0}}));
        }
    }
    fn end(&self, r: &Result<Value>) {
        self.say(&match r {
            Ok(v) => {
                let mut v = v.clone();
                v["busy"] = Value::Null;
                v
            }
            Err(e) => json!({"busy": null, "wrong": true, "note": e.0}),
        });
    }
}

/// One piece of work at a time.
fn hold(p: &Places) -> Result<File> {
    let f = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(p.runtime.join("backup.lock"))?;
    match f.try_lock() {
        Ok(()) => Ok(f),
        Err(_) => said("A backup is being worked on already"),
    }
}

fn words_of(v: &Value) -> Vec<String> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|k| k.as_str().map(str::to_string))
        .take(100)
        .collect()
}

fn made(m: &Made, plan: &Plan) -> Value {
    let mut note = match plan.to.as_str() {
        "computer" => format!("Sent to {}, and checked", plan.called),
        "drive" => format!("Written to {}, and checked", plan.called),
        _ => "Made and checked. It is in Files, in Backups".into(),
    };
    for (n, one, many) in [
        (
            m.missed,
            "file could not be copied",
            "files could not be copied",
        ),
        (
            m.changed,
            "file was changing while it was copied",
            "files were changing while they were copied",
        ),
    ] {
        if n > 0 {
            note = format!("{note}. {n} {}", if n == 1 { one } else { many });
        }
    }
    json!({"note": note, "path": m.path, "size": m.size})
}

/// Backups that are on the phone, newest first.
fn here(p: &Places) -> Vec<Value> {
    let mut all: Vec<(std::time::SystemTime, Value)> = [p.backups(), p.home.join("Downloads")]
        .iter()
        .flat_map(|d| fs::read_dir(d).into_iter().flatten().flatten())
        .filter(|e| e.path().extension().is_some_and(|x| x == ENDING))
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            let name = e.path().file_stem()?.to_string_lossy().into_owned();
            Some((
                m.modified().ok()?,
                json!({"path": e.path(), "name": name, "size": m.len()}),
            ))
        })
        .collect();
    all.sort_by_key(|a| std::cmp::Reverse(a.0));
    all.into_iter().take(50).map(|a| a.1).collect()
}

/// Memory sticks and cards that are open, by the names people gave them.
fn drives() -> Vec<Value> {
    fs::read_to_string("/proc/self/mounts")
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let at = l.split(' ').nth(1)?.replace("\\040", " ");
            let below = at
                .strip_prefix("/media/")
                .or_else(|| at.strip_prefix("/run/media/"))?;
            Some(json!({"place": at, "called": below.rsplit('/').next()?}))
        })
        .collect()
}

pub fn answer(p: &Places, q: &Value) -> Result<Value> {
    let word = |k: &str| q[k].as_str().unwrap_or("");
    let mut plan = Plan::load(p);
    match word("cmd") {
        "state" => Ok(json!({
            "every": plan.every, "keep": plan.keep, "kinds": plan.kinds, "folders": plan.folders, "to": plan.to, "place": plan.place,
            "called": plan.called, "last": plan.last, "last_size": plan.last_size, "wrong": plan.wrong, "pass": plan.key(p).is_some(),
            "all_folders": folders(p), "here": here(p), "drives": drives(), "undo": back::can_undo(p),
        })),
        "set" => {
            if let Some(e) = q["every"]
                .as_str()
                .filter(|e| ["off", "day", "week", "month"].contains(e))
            {
                plan.every = e.into();
                plan.tried = 0;
            }
            if let Some(k) = q["keep"].as_u64().filter(|k| (1..=50).contains(k)) {
                plan.keep = usize::try_from(k).unwrap_or(3);
            }
            if q["kinds"].is_array() {
                plan.kinds = words_of(&q["kinds"])
                    .into_iter()
                    .filter(|k| KINDS.contains(&k.as_str()))
                    .collect();
            }
            if q["folders"].is_array() {
                let all = folders(p);
                plan.folders = words_of(&q["folders"])
                    .into_iter()
                    .filter(|f| all.contains(f))
                    .collect();
            }
            if let Some(to) = q["to"]
                .as_str()
                .filter(|t| ["phone", "drive", "computer"].contains(t))
            {
                plan.to = to.into();
                plan.place = word("place").into();
                plan.called = word("called")
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(60)
                    .collect();
            }
            plan.save(p)?;
            answer(p, &json!({"cmd": "state"}))
        }
        "pass" => {
            plan.set_pass(p, word("pass"))?;
            Ok(json!({}))
        }
        "is-pass" => {
            if plan.is_pass(p, word("pass"))? {
                Ok(json!({}))
            } else {
                said("That is not the passphrase")
            }
        }
        "look" => plan::look(p, word("path"), word("pass")),
        "undo" => {
            let _lock = hold(p)?;
            back::undo(p)?;
            change_shell();
            Ok(json!({}))
        }
        "stop" => {
            fs::write(p.runtime.join("backup-stop"), "")?;
            Ok(json!({}))
        }
        "make" | "put" | "cable" => {
            drop(hold(p)?);
            if word("cmd") == "put" {
                // A wrong passphrase is said at once
                let r = Reader::open(plan::open(word("path"))?)?;
                plan::key_for(p, &r, word("pass"))?;
            }
            Told::new(p).say(&json!({"busy": {"at": "start", "part": 0}}));
            let mut c = Command::new(std::env::current_exe()?)
                .arg("work")
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                // Not with the shell: it may be changed for a new one meanwhile
                .process_group(0)
                .spawn()?;
            if let Some(mut i) = c.stdin.take() {
                i.write_all(q.to_string().as_bytes())?;
            }
            Ok(json!({}))
        }
        _ => said("That is not something backups do"),
    }
}

fn change_shell() {
    let _ = Command::new("/usr/lib/osmund/updates")
        .arg("change-shell")
        .stdin(Stdio::null())
        .status();
}

/// The long part, in a process of its own.
pub fn work(p: &Places, q: &Value) -> Result<()> {
    let _lock = hold(p)?;
    let mut told = Told::new(p);
    let done = match q["cmd"].as_str().unwrap_or("") {
        "make" => plan::now(p, false, &mut |at, part| told.part(at, part))
            .map(|m| made(&m, &Plan::load(p))),
        "put" => put(p, q, &mut told),
        "cable" => cable(p, q, &told),
        _ => said("That is not something backups do"),
    };
    let shell = done.as_ref().is_ok_and(|v| v["shell"] == true);
    told.end(&done);
    if shell {
        change_shell();
    }
    done.map(|_| ())
}

fn put(p: &Places, q: &Value, told: &mut Told) -> Result<Value> {
    let r = Reader::open(plan::open(q["path"].as_str().unwrap_or(""))?)?;
    let key = plan::key_for(p, &r, q["pass"].as_str().unwrap_or(""))?;
    let d = back::put(p, &r, &key, &words_of(&q["kinds"]), &mut |at, part| {
        told.part(at, part)
    })?;
    let n: u64 = d.added.values().sum();
    let mut note = if n == 0 {
        "Everything was here already".to_string()
    } else {
        format!("Put back: {n} {}", if n == 1 { "thing" } else { "things" })
    };
    if d.beside > 0 {
        note = format!("{note}. {} had changed here, so the older one has \u{201c}from backup\u{201d} in its name", d.beside);
    }
    Ok(
        json!({"note": note, "added": d.added, "left": d.wrong, "wrong": !d.wrong.is_empty(), "shell": d.shell}),
    )
}

fn cable(p: &Places, q: &Value, told: &Told) -> Result<Value> {
    let file = q["path"]
        .as_str()
        .filter(|f| !f.is_empty())
        .map(PathBuf::from);
    if let Some(f) = &file {
        Reader::open(plan::open(&f.to_string_lossy())?)?;
    }
    let c = Cable::new(file)?;
    let stop = p.runtime.join("backup-stop");
    let _ = fs::remove_file(&stop);
    let address = c.address();
    told.say(&json!({"busy": {"at": "cable", "part": 0, "address": address, "said": ""}}));
    let mut last = String::new();
    c.serve(p, &|| stop.exists(), &mut |words| {
        last = words.into();
        told.say(&json!({"busy": {"at": "cable", "part": 0, "address": address, "said": words}}));
    });
    let _ = fs::remove_file(&stop);
    Ok(json!({"note": last}))
}

/// Now and then, from the shell. The work is in a process of its own, as the shell may be changed meanwhile.
pub fn round(p: &Places) -> Result<()> {
    if plan::is_time(p) {
        Command::new(std::env::current_exe()?)
            .arg("round-now")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()?;
    }
    Ok(())
}

pub fn round_now(p: &Places) -> Result<()> {
    let Ok(_lock) = hold(p) else {
        return Ok(());
    };
    let mut told = Told::new(p);
    match plan::round(p, &mut |at, part| told.part(at, part)) {
        None => Ok(()),
        Some(r) => {
            let r = r.map(|m| made(&m, &Plan::load(p)));
            told.end(&r);
            r.map(|_| ())
        }
    }
}

pub fn input() -> Result<Value> {
    let mut text = String::new();
    std::io::stdin()
        .take(1 << 20)
        .read_to_string(&mut text)
        .map_err(|e| Problem(e.to_string()))?;
    serde_json::from_str(&text).map_err(|_| Problem("That is not a question".into()))
}
