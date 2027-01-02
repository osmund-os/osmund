//! Writing a backup: beside its place, read back to the last byte, and only then under its name.

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use osmund_clock::store as clock;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::seal::{damaged, hex, Key, Reader, Writer};
use crate::things::{files, List, Places, Thing, LARGEST_SMALL, MOST_THINGS, STORE};
use crate::{said, wifi, Problem, Result};

pub const ENDING: &str = "osmund-backup";

pub fn seconds() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0))
}

/// Enough to know a phone again, and nothing that says which.
pub fn this_phone(p: &Places) -> String {
    let id = fs::read(p.root.join("etc/machine-id")).unwrap_or_default();
    hex(&Sha256::digest([b"osmund-backup ", id.as_slice()].concat())[..8])
}

/// Contacts, calls and texts, all from one moment: {"texts": (lines, how many)}.
fn from_store(p: &Places, kinds: &[String]) -> Result<BTreeMap<String, (Vec<u8>, u64)>> {
    let wanted: Vec<&String> = kinds
        .iter()
        .filter(|k| STORE.contains(&k.as_str()))
        .collect();
    let mut out: BTreeMap<String, (Vec<u8>, u64)> = BTreeMap::new();
    if wanted.is_empty() {
        return Ok(out);
    }
    let broken =
        || Problem("Contacts, calls and texts could not be copied. Nothing was made".into());
    let mut c = Command::new(&p.telephony)
        .arg("copy")
        .args(&wanted)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|_| broken())?;
    let lines = c.stdout.take().ok_or_else(broken)?;
    for line in BufReader::new(lines).split(b'\n') {
        let mut line = line?;
        let v: Value = serde_json::from_slice(&line).map_err(|_| broken())?;
        line.push(b'\n');
        let part = out
            .entry(v["kind"].as_str().unwrap_or("").into())
            .or_default();
        part.0.extend(line);
        part.1 += 1;
    }
    if !c.wait()?.success() {
        return Err(broken());
    }
    Ok(out)
}

fn alarms() -> Option<(Vec<u8>, u64)> {
    let d = clock::peek(&clock::Places::from_env())?;
    let n = d.alarms.len() as u64;
    (n > 0 || !d.cities.is_empty()).then(|| {
        (
            json!({"alarms": d.alarms, "cities": d.cities})
                .to_string()
                .into_bytes(),
            n,
        )
    })
}

pub struct Made {
    pub path: PathBuf,
    pub size: u64,
    pub list: List,
    /// Files that could not be copied, or were gone by then
    pub missed: u64,
    /// Files that were being written to while they were copied
    pub changed: u64,
}

/// A name that isn't taken.
fn free_name(dir: &Path, name: &str) -> PathBuf {
    (1..)
        .map(|n| {
            dir.join(if n == 1 {
                format!("{name}.{ENDING}")
            } else {
                format!("{name} ({n}).{ENDING}")
            })
        })
        .find(|f| !f.exists())
        .unwrap_or_else(|| dir.join(name))
}

#[allow(clippy::cast_precision_loss)]
pub fn make(
    p: &Places,
    key: &Key,
    kinds: &[String],
    folders: &[String],
    dir: &Path,
    name: &str,
    told: &mut dyn FnMut(&str, f64),
) -> Result<Made> {
    let (found, mut missed) = files(p, kinds, folders);
    if found.len() > MOST_THINGS {
        return said("There are too many files. Choose fewer folders");
    }
    let wanted = |k: &str| kinds.iter().any(|x| x == k);
    let mut small: Vec<(&str, String, Vec<u8>, u64)> = Vec::new();
    for (kind, (bytes, n)) in from_store(p, kinds)? {
        if let Some(k) = STORE.iter().find(|k| **k == kind) {
            small.push((k, format!("{kind}.jsonl"), bytes, n));
        }
    }
    if let Some((bytes, n)) = alarms().filter(|_| wanted("alarms")) {
        small.push(("alarms", "alarms.json".into(), bytes, n));
    }
    if wanted("words") {
        if let Ok(b) = fs::read(p.words()) {
            small.push(("words", "learned.json".into(), b, 0));
        }
    }
    if wanted("secrets") {
        let all = wifi::all();
        if !all.is_empty() {
            let n = all.len() as u64;
            small.push((
                "secrets",
                "wifi.json".into(),
                json!(all).to_string().into_bytes(),
                n,
            ));
        }
    }
    let total = small.iter().map(|s| s.2.len() as u64).sum::<u64>()
        + found.iter().map(|f| f.size).sum::<u64>();
    fs::create_dir_all(dir)?;
    let room = rustix::fs::statvfs(dir).map_err(std::io::Error::from)?;
    if room.f_bavail * room.f_frsize < total + total / 500 + (10 << 20) {
        return said("There isn't enough room there for this backup");
    }

    let path = free_name(dir, name);
    let part = dir.join(format!(".{name}.osmund-part"));
    // What the power cut short the last time
    for e in fs::read_dir(dir)?.flatten() {
        let n = e.file_name();
        let n = n.to_string_lossy();
        if n.starts_with(".OSmund ") && n.ends_with(".osmund-part") {
            let _ = fs::remove_file(e.path());
        }
    }
    let out = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&part)?;
    let result = (|| {
        let mut w = Writer::new(out, key)?;
        let mut list = List {
            made: seconds(),
            phone: this_phone(p),
            called: fs::read_to_string(p.root.join("etc/hostname"))
                .unwrap_or_default()
                .trim()
                .chars()
                .take(60)
                .collect(),
            things: Vec::new(),
        };
        let (mut done, mut changed) = (0, 0);
        for (kind, name, bytes, count) in small {
            let (size, sha256) = w.add(&mut bytes.as_slice(), LARGEST_SMALL)?;
            done += size;
            list.things.push(Thing {
                kind: kind.into(),
                name,
                size,
                sha256,
                at: list.made,
                count,
            });
        }
        for f in &found {
            told("copy", done as f64 / total.max(1) as f64);
            // Opened once, and read to where it ended then. One that is replaced meanwhile is still the old one; one that is
            // written over in place may be a bit of each, and is counted, so that the person knows
            let Ok(mut file) = File::open(&f.path) else {
                missed += 1;
                continue;
            };
            let before = file.metadata()?;
            let most = before.len();
            if f.kind != "files" && most > LARGEST_SMALL {
                missed += 1;
                continue;
            }
            let (size, sha256) = w.add(&mut file, most)?;
            if size != most || file.metadata()?.modified().ok() != before.modified().ok() {
                changed += 1;
            }
            done += size;
            list.things.push(Thing {
                kind: f.kind.into(),
                name: f.name.clone(),
                size,
                sha256,
                at: f.at,
                count: 0,
            });
        }
        if list.things.is_empty() {
            return said("There is nothing to back up in what was chosen");
        }
        w.end(&serde_json::to_vec(&list).unwrap_or_default())?;
        check(&part, key, &list, told)?;
        fs::rename(&part, &path)?;
        File::open(dir)?.sync_all()?;
        Ok(Made {
            size: fs::metadata(&path)?.len(),
            path: path.clone(),
            list,
            missed,
            changed,
        })
    })();
    if result.is_err() {
        let _ = fs::remove_file(&part);
    }
    result
}

/// Reads it all back from the drive, not from memory, and compares.
#[allow(clippy::cast_precision_loss)]
fn check(file: &Path, key: &Key, list: &List, told: &mut dyn FnMut(&str, f64)) -> Result<()> {
    let bad = || {
        Problem(
            "The backup did not arrive whole on that drive. It was removed. Try another drive"
                .into(),
        )
    };
    let f = File::open(file)?;
    let _ = rustix::fs::fadvise(&f, 0, None, rustix::fs::Advice::DontNeed);
    let r = Reader::open(f).map_err(|_| bad())?;
    let there: List =
        serde_json::from_slice(&r.list(key).map_err(|_| bad())?).map_err(|_| bad())?;
    if there != *list {
        return Err(bad());
    }
    let mut body = r.body(key)?;
    let total = list.things.iter().map(|t| t.size).sum::<u64>().max(1);
    let mut done = 0;
    for t in &list.things {
        told("check", done as f64 / total as f64);
        same(&mut body, t).map_err(|_| bad())?;
        done += t.size;
    }
    if body.read(&mut [0]).map_err(|_| bad())? != 0 {
        return Err(bad());
    }
    Ok(())
}

/// The next thing in the body, which has to be what the list says.
pub fn same(body: &mut impl Read, t: &Thing) -> Result<()> {
    let mut h = Sha256::new();
    let mut buf = vec![0; 1 << 17];
    let mut left = t.size;
    while left > 0 {
        let want = usize::try_from(left).unwrap_or(usize::MAX).min(buf.len());
        let n = body.read(&mut buf[..want]).map_err(|e| damaged(&e))?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
        left -= n as u64;
    }
    if left > 0 || hex(&h.finalize()) != t.sha256 {
        return said("This backup is damaged, or not all of it is here");
    }
    Ok(())
}
