//! Putting a backup back. First all of what is wanted is read and checked, and only then anything is written. What is
//! there already is added to, or kept beside it; only settings are replaced, and those can be had back.

use std::collections::{BTreeMap, HashSet};
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use osmund_clock::model::Alarm;
use osmund_clock::store as clock;
use rustix::fs::{renameat_with, RenameFlags, CWD};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::make::{same, this_phone};
use crate::seal::{damaged, hex, Key, Reader};
use crate::things::{List, Places, Thing, KINDS, LARGEST_SMALL, MOST_THINGS, STORE, THIS_SCREEN};
use crate::{said, wifi, Problem, Result};

const STRANGE: &str =
    "There is something in this backup that an OSmund backup doesn't have. Nothing was put back";

/// What is inside, checked for sense. Nothing of it is written anywhere.
pub fn list(p: &Places, r: &Reader, key: &Key) -> Result<List> {
    let l: List = serde_json::from_slice(&r.list(key)?)
        .map_err(|_| Problem("This backup is damaged, or not all of it is here".into()))?;
    if l.things.len() > MOST_THINGS {
        return said(STRANGE);
    }
    let mut seen = HashSet::new();
    for t in &l.things {
        let ours = match t.kind.as_str() {
            k if STORE.contains(&k) => t.name == format!("{k}.jsonl"),
            "alarms" => t.name == "alarms.json",
            "words" => t.name == "learned.json",
            "secrets" if t.name == "wifi.json" => true,
            k => p.target(k, &t.name).is_some(),
        };
        let fits = t.kind == "files" || t.size <= LARGEST_SMALL;
        if !ours || !fits || !seen.insert((&t.kind, &t.name)) {
            return said(STRANGE);
        }
    }
    Ok(l)
}

/// For the page that asks what to put back: a line for each kind.
pub fn brief(p: &Places, l: &List) -> Value {
    let kinds: Vec<Value> = KINDS
        .iter()
        .filter_map(|k| {
            let of: Vec<&Thing> = l.things.iter().filter(|t| t.kind == *k).collect();
            (!of.is_empty()).then(|| {
                // A thread is a folder
                let threads: HashSet<&str> =
                    of.iter().filter_map(|t| t.name.split('/').next()).collect();
                let n = match *k {
                    "ai" => threads.len() as u64,
                    _ => of.iter().map(|t| t.count.max(1)).sum(),
                };
                json!({"id": k, "count": n, "size": of.iter().map(|t| t.size).sum::<u64>()})
            })
        })
        .collect();
    json!({"made": l.made, "phone": l.called, "this": l.phone == this_phone(p), "kinds": kinds})
}

#[derive(Debug, Default)]
pub struct Done {
    /// How many things of each kind were added or changed
    pub added: BTreeMap<String, u64>,
    /// Files that were here already, as they are in the backup
    pub same: u64,
    /// Files that were here with something else in them: the one from the backup has another name
    pub beside: u64,
    /// What could not be put back, in words
    pub wrong: Vec<String>,
    /// The shell has to start again to see it
    pub shell: bool,
}

struct Putting<'a> {
    p: &'a Places,
    /// Where what is replaced goes
    old: PathBuf,
    replaced: Vec<Value>,
    done: Done,
}

fn folder(at: &Path) -> std::io::Result<()> {
    DirBuilder::new().recursive(true).mode(0o700).create(at)
}

/// The folder a thing goes to, made if it isn't there. A link on the way could lead anywhere, so it ends there.
fn way(top: &Path, to: &Path) -> Result<()> {
    let bad = || {
        Problem(format!(
            "{} is not a folder here, so what belongs in it was left out",
            to.display()
        ))
    };
    let below = to.strip_prefix(top).map_err(|_| bad())?;
    let mut at = top.to_path_buf();
    folder(&at)?;
    for c in below.components() {
        at.push(c);
        match fs::symlink_metadata(&at) {
            Ok(m) if m.is_dir() => {}
            Ok(_) => return Err(bad()),
            Err(_) => DirBuilder::new().mode(0o700).create(&at)?,
        }
    }
    Ok(())
}

fn hash_of(path: &Path) -> Option<String> {
    let mut f = OpenOptions::new().read(true).open(path).ok()?;
    let mut h = Sha256::new();
    std::io::copy(&mut f, &mut h).ok()?;
    Some(hex(&h.finalize()))
}

/// Writes one thing beside its place. It gets its name when all of it is there.
fn beside(to: &Path, body: &mut impl Read, t: &Thing) -> Result<PathBuf> {
    let name = hex(&Sha256::digest(t.name.as_bytes())[..8]);
    let part = to.with_file_name(format!(".{name}.osmund-part"));
    let _ = fs::remove_file(&part);
    let mut f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&part)?;
    let wrote = (|| {
        let n = std::io::copy(&mut body.take(t.size), &mut f)?;
        if n != t.size {
            return Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof));
        }
        if let Ok(at) = u64::try_from(t.at) {
            let _ = f.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(at));
        }
        f.sync_all()
    })();
    if let Err(e) = wrote {
        let _ = fs::remove_file(&part);
        return Err(damaged(&e));
    }
    Ok(part)
}

/// "trip.jpg" -> "trip (from backup).jpg", "trip (from backup 2).jpg"
fn another_name(to: &Path, n: u32) -> PathBuf {
    let name = to.file_name().unwrap_or_default().to_string_lossy();
    let (stem, end) = match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s.to_string(), format!(".{e}")),
        _ => (name.to_string(), String::new()),
    };
    let n = if n == 1 {
        String::new()
    } else {
        format!(" {n}")
    };
    let short: String = stem.chars().take(50).collect();
    let stem = if name.len() > 220 { short } else { stem };
    to.with_file_name(format!("{stem} (from backup{n}){end}"))
}

impl Putting<'_> {
    fn add(&mut self, kind: &str, n: u64) {
        *self.done.added.entry(kind.into()).or_default() += n;
    }

    /// A file of the person's: never over another one.
    fn file(&mut self, t: &Thing, top: &Path, to: &Path, body: &mut impl Read) -> Result<()> {
        way(top, to.parent().unwrap_or(top))?;
        let part = beside(to, body, t)?;
        let mut name = to.to_path_buf();
        for n in 1.. {
            match renameat_with(CWD, &part, CWD, &name, RenameFlags::NOREPLACE) {
                Ok(()) => break,
                Err(rustix::io::Errno::EXIST) if n < 100 => {
                    if hash_of(&name).as_deref() == Some(t.sha256.as_str()) {
                        let _ = fs::remove_file(&part);
                        self.done.same += 1;
                        return Ok(());
                    }
                    name = another_name(to, n);
                }
                // FAT has no such rename. There a look has to do
                Err(rustix::io::Errno::INVAL) if fs::symlink_metadata(&name).is_err() => {
                    fs::rename(&part, &name)?;
                    break;
                }
                Err(e) => {
                    let _ = fs::remove_file(&part);
                    return Err(std::io::Error::from(e).into());
                }
            }
        }
        if name != to {
            self.done.beside += 1;
        }
        self.add(&t.kind, 1);
        Ok(())
    }

    /// A setting: in place of what is there, which is kept.
    fn setting(&mut self, t: &Thing, to: &Path, bytes: &[u8]) -> Result<()> {
        let was = fs::read(to).ok();
        if was.as_deref() == Some(bytes) {
            self.done.same += 1;
            return Ok(());
        }
        if let Some(d) = to.parent() {
            folder(d)?;
        }
        let n = self.replaced.len();
        if let Some(was) = &was {
            private(&self.old.join(n.to_string()), was)?;
        }
        self.replaced
            .push(json!({"path": to, "was": was.is_some()}));
        private(
            &self.old.join("list.json"),
            json!(self.replaced).to_string().as_bytes(),
        )?;
        let part = beside(to, &mut &*bytes, t)?;
        fs::rename(&part, to)?;
        self.add(&t.kind, 1);
        self.done.shell = true;
        Ok(())
    }

    fn words(&mut self, bytes: &[u8]) -> Result<()> {
        let new: Value = serde_json::from_slice(bytes).map_err(|_| Problem(STRANGE.into()))?;
        let mut all: Value = fs::read(self.p.words())
            .ok()
            .and_then(|t| serde_json::from_slice(&t).ok())
            .unwrap_or_else(|| json!({"words": {}, "pairs": {}, "emoji": []}));
        let mut n = 0;
        // A word that both know counts as often as it does where it counts most
        for (w, v) in new["words"].as_object().into_iter().flatten().take(200_000) {
            let (Some(times), Some(_)) = (v["times"].as_u64(), v["shown"].as_str()) else {
                continue;
            };
            let have = &mut all["words"][w];
            if have.is_null() {
                n += 1;
            }
            if have["times"].as_u64().unwrap_or(0) < times {
                *have = v.clone();
            }
        }
        for (a, next) in new["pairs"].as_object().into_iter().flatten().take(200_000) {
            for (b, times) in next.as_object().into_iter().flatten().take(1000) {
                let have = &mut all["pairs"][a][b];
                if let Some(t) = times.as_u64().filter(|t| *t > have.as_u64().unwrap_or(0)) {
                    *have = json!(t);
                }
            }
        }
        if all["emoji"].as_array().is_none_or(Vec::is_empty) && new["emoji"].is_array() {
            all["emoji"] = new["emoji"].clone();
        }
        let to = self.p.words();
        if let Some(d) = to.parent() {
            folder(d)?;
        }
        private(&to, all.to_string().as_bytes())?;
        self.add("words", n);
        self.done.shell = true;
        Ok(())
    }

    fn alarms(&mut self, bytes: &[u8]) -> Result<()> {
        let bad = |_| Problem(STRANGE.into());
        let new: Value = serde_json::from_slice(bytes).map_err(bad)?;
        let list: Vec<Alarm> = serde_json::from_value(new["alarms"].clone()).map_err(bad)?;
        let places = clock::Places::from_env();
        let mut s = clock::Store::open(&places).map_err(|e| Problem(e.to_string()))?;
        let now = clock::now().wall;
        let mut n = 0;
        for mut a in list {
            let honest = (0..24).contains(&a.hour)
                && (0..60).contains(&a.minute)
                && a.days.iter().all(|d| (1..=7).contains(d))
                && a.days.len() <= 7
                && (0..=60).contains(&a.snooze)
                && a.label.chars().count() <= 200;
            let known = s.data.alarms.iter().any(|b| {
                (b.hour, b.minute, &b.days, &b.label) == (a.hour, a.minute, &a.days, &a.label)
            });
            if !honest || known || s.data.alarms.len() >= 100 {
                continue;
            }
            s.data.last_id += 1;
            a.id = s.data.last_id;
            // It rings the next time it is that time, not for all the times since the backup
            a.since = now;
            a.snoozed = None;
            s.data.alarms.push(a);
            n += 1;
        }
        for c in new["cities"].as_array().into_iter().flatten().take(50) {
            // The name of a time zone: "Europe/London"
            let zone = |c: &&str| {
                c.len() < 60
                    && c.chars()
                        .all(|c| c.is_ascii_alphanumeric() || "/_+-".contains(c))
            };
            if let Some(c) = c.as_str().filter(zone) {
                if !s.data.cities.iter().any(|x| x == c) {
                    s.data.cities.push(c.into());
                }
            }
        }
        s.save().map_err(|e| Problem(e.to_string()))?;
        drop(s);
        clock::nudge(&places, "changed");
        self.add("alarms", n);
        Ok(())
    }

    fn store(&mut self, lines: &[u8], kinds: &[&str]) -> Result<()> {
        let none = || Problem("Contacts, calls and texts could not be put back".into());
        let mut c = Command::new(&self.p.telephony)
            .arg("put-back")
            .args(kinds)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|_| none())?;
        let _ = c.stdin.take().ok_or_else(none)?.write_all(lines);
        let out = c.wait_with_output()?;
        let v: Value = serde_json::from_slice(&out.stdout).unwrap_or(Value::Null);
        if v["ok"] != true {
            let why = String::from_utf8_lossy(&out.stderr);
            let why = why.trim().trim_start_matches("telephony: ");
            return said(format!(
                "Contacts, calls and texts were not put back. {why}"
            ));
        }
        for k in kinds {
            self.add(k, v[*k].as_u64().unwrap_or(0));
        }
        Ok(())
    }
}

fn private(to: &Path, bytes: &[u8]) -> Result<()> {
    let part = to.with_extension("osmund-part");
    let _ = fs::remove_file(&part);
    let mut f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&part)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    fs::rename(&part, to)?;
    Ok(())
}

fn replaced_dir(p: &Places) -> PathBuf {
    p.data.join("before-backup")
}

pub fn can_undo(p: &Places) -> bool {
    replaced_dir(p).join("list.json").exists()
}

/// The settings as they were before the last time something was put back.
pub fn undo(p: &Places) -> Result<()> {
    let old = replaced_dir(p);
    let list: Vec<Value> = fs::read(old.join("list.json"))
        .ok()
        .and_then(|t| serde_json::from_slice(&t).ok())
        .ok_or_else(|| Problem("There is nothing to undo".into()))?;
    for (n, r) in list.iter().enumerate() {
        let to = PathBuf::from(r["path"].as_str().unwrap_or(""));
        if r["was"] == true {
            private(&to, &fs::read(old.join(n.to_string()))?)?;
        } else {
            let _ = fs::remove_file(&to);
        }
    }
    fs::remove_dir_all(&old)?;
    Ok(())
}

/// Puts back these kinds.
#[allow(clippy::cast_precision_loss, clippy::too_many_lines)]
pub fn put(
    p: &Places,
    r: &Reader,
    key: &Key,
    kinds: &[String],
    told: &mut dyn FnMut(&str, f64),
) -> Result<Done> {
    let l = list(p, r, key)?;
    let here = l.phone == this_phone(p);
    let wanted = |t: &Thing| kinds.contains(&t.kind);
    let last = l.things.iter().rposition(wanted);
    let Some(last) = last else {
        return said("There is nothing of that in this backup");
    };
    let things = &l.things[..=last];
    let total = things.iter().map(|t| t.size).sum::<u64>().max(1);
    let mine: u64 = things.iter().filter(|t| wanted(t)).map(|t| t.size).sum();
    let room = rustix::fs::statvfs(&p.home).map_err(std::io::Error::from)?;
    if room.f_bavail * room.f_frsize < mine + (100 << 20) {
        return said("There isn't enough room on the phone for this");
    }

    // All of it once, before anything is changed
    let mut body = r.body(key)?;
    let mut read = 0;
    for t in things {
        told("check", read as f64 / total as f64);
        same(&mut body, t)?;
        read += t.size;
    }

    let old = replaced_dir(p);
    if kinds
        .iter()
        .any(|k| ["settings", "home", "secrets"].contains(&k.as_str()))
    {
        let _ = fs::remove_dir_all(&old);
        folder(&old)?;
    }
    let mut w = Putting {
        p,
        old,
        replaced: Vec::new(),
        done: Done::default(),
    };
    let mut body = r.body(key)?;
    let (mut lines, mut stored) = (Vec::new(), Vec::new());
    let mut read = 0;
    // A thread that is here already stays as it is, whole
    let threads: HashSet<String> = fs::read_dir(p.data.join("ai"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    for t in things {
        told("put", read as f64 / total as f64);
        read += t.size;
        let mut this = (&mut body).take(t.size);
        if wanted(t) {
            let one = match (t.kind.as_str(), p.target(&t.kind, &t.name)) {
                ("files", Some(to)) => w.file(t, &p.home, &to, &mut this),
                ("notes", Some(to)) => w.file(t, &p.home, &to, &mut this),
                ("ai", Some(to)) => {
                    if t.name
                        .split('/')
                        .next()
                        .is_some_and(|id| threads.contains(id))
                    {
                        w.done.same += 1;
                        Ok(())
                    } else {
                        w.done.shell = true;
                        w.file(t, &p.data, &to, &mut this)
                    }
                }
                (kind, target) => {
                    let mut bytes = Vec::new();
                    this.read_to_end(&mut bytes).map_err(|e| damaged(&e))?;
                    match (kind, target) {
                        ("settings", Some(_)) if t.name == THIS_SCREEN && !here => {
                            w.done.wrong.push("The marks of the damaged screen were left out: they belong to another phone".into());
                            Ok(())
                        }
                        (_, Some(to)) => w.setting(t, &to, &bytes),
                        ("alarms", _) => w.alarms(&bytes),
                        ("words", _) => w.words(&bytes),
                        ("secrets", _) => {
                            let all: Vec<Value> =
                                serde_json::from_slice(&bytes).unwrap_or_default();
                            let n = wifi::add(&all);
                            w.add("secrets", n);
                            Ok(())
                        }
                        _ => {
                            if let Some(k) = STORE.iter().find(|k| **k == kind) {
                                stored.push(*k);
                                lines.extend(bytes);
                            }
                            Ok(())
                        }
                    }
                }
            };
            // One that can't be put back is no reason to leave out the others
            if let Err(e) = one {
                if w.done.wrong.len() < 20 {
                    w.done.wrong.push(e.0);
                }
            }
        }
        // Whatever of it was not read
        std::io::copy(&mut this, &mut std::io::sink()).map_err(|e| damaged(&e))?;
    }
    if !stored.is_empty() {
        if let Err(e) = w.store(&lines, &stored) {
            w.done.wrong.push(e.0);
        }
    }
    if let Ok(f) = File::open(&p.home) {
        let _ = rustix::fs::syncfs(&f);
    }
    Ok(w.done)
}
