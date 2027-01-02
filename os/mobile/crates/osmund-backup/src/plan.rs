//! Backups by themselves: how often, of what, to where, and how many are kept.

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::back;
use crate::make::{make, seconds, Made, ENDING};
use crate::seal::{hex, Key, Reader, Recipe};
use crate::things::Places;
use crate::{said, Problem, Result};

const AUTO: &str = "OSmund automatic backup";
const BY_HAND: &str = "OSmund backup";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Plan {
    /// "off", "day", "week" or "month"
    pub every: String,
    /// How many of its own it keeps
    pub keep: usize,
    pub kinds: Vec<String>,
    pub folders: Vec<String>,
    /// "phone", "drive" or "computer"
    pub to: String,
    /// The drive's folder, or the computer's address
    pub place: String,
    /// What people call that
    pub called: String,
    pub last: i64,
    pub last_path: String,
    pub last_size: u64,
    pub tried: i64,
    pub wrong: String,
    /// What the key was made with. The key itself is in a file of its own
    salt: String,
    memory: u32,
    passes: u32,
}

impl Default for Plan {
    fn default() -> Self {
        Self {
            every: "off".into(),
            keep: 3,
            kinds: [
                "contacts", "calls", "texts", "alarms", "words", "settings", "home", "notes", "ai",
            ]
            .map(String::from)
            .to_vec(),
            folders: vec!["Documents".into(), "Pictures".into()],
            to: "phone".into(),
            place: String::new(),
            called: String::new(),
            last: 0,
            last_path: String::new(),
            last_size: 0,
            tried: 0,
            wrong: String::new(),
            salt: String::new(),
            memory: 0,
            passes: 0,
        }
    }
}

fn unhex<const N: usize>(s: &str) -> Option<[u8; N]> {
    let mut out = [0; N];
    if s.len() != 2 * N || !s.is_ascii() {
        return None;
    }
    for (n, o) in out.iter_mut().enumerate() {
        *o = u8::from_str_radix(&s[2 * n..2 * n + 2], 16).ok()?;
    }
    Some(out)
}

fn write(p: &Places, name: &str, text: &str) -> Result<()> {
    use std::io::Write;
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&p.config)?;
    let (to, part) = (p.config.join(name), p.config.join(format!("{name}.part")));
    let _ = fs::remove_file(&part);
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&part)?;
    f.write_all(text.as_bytes())?;
    f.sync_all()?;
    fs::rename(&part, &to)?;
    Ok(())
}

impl Plan {
    pub fn load(p: &Places) -> Self {
        fs::read(p.config.join("backup.json"))
            .ok()
            .and_then(|t| serde_json::from_slice(&t).ok())
            .unwrap_or_default()
    }
    pub fn save(&self, p: &Places) -> Result<()> {
        write(
            p,
            "backup.json",
            &serde_json::to_string(self).unwrap_or_default(),
        )
    }

    /// The key that backups on this phone are made with. The passphrase is nowhere.
    pub fn key(&self, p: &Places) -> Option<Key> {
        let text = Zeroizing::new(fs::read_to_string(p.config.join("backup.key")).ok()?);
        Some(Key {
            recipe: Recipe {
                salt: unhex(&self.salt)?,
                memory: self.memory,
                passes: self.passes,
                lanes: 1,
            },
            bytes: Zeroizing::new(unhex(text.trim())?),
        })
    }
    pub fn set_pass(&mut self, p: &Places, pass: &str) -> Result<()> {
        if pass.chars().count() < crate::seal::SHORTEST {
            return said(format!(
                "Use at least {} letters. Four words in a row are strong, and easier to keep",
                crate::seal::SHORTEST
            ));
        }
        let key = Key::make(pass, Recipe::new())?;
        self.salt = hex(&key.recipe.salt);
        self.memory = key.recipe.memory;
        self.passes = key.recipe.passes;
        // The key first: a plan without its key asks for a passphrase, the other way round makes what nobody can open
        write(
            p,
            "backup.key",
            &format!("{}\n", *Zeroizing::new(hex(key.bytes.as_ref()))),
        )?;
        self.save(p)
    }
    pub fn is_pass(&self, p: &Places, pass: &str) -> Result<bool> {
        let Some(key) = self.key(p) else {
            return said("No passphrase is set yet");
        };
        Ok(Key::make(pass, key.recipe.clone())?.bytes == key.bytes)
    }

    fn due(&self) -> bool {
        let days = match self.every.as_str() {
            "day" => 1,
            "week" => 7,
            "month" => 30,
            _ => return false,
        };
        let now = seconds();
        // A little early rather than an hour later each day, and after a failure not again for three hours
        (now - self.last > days * 86_400 - 7200 || self.last > now)
            && !(0..3 * 3600).contains(&(now - self.tried))
    }
}

/// The key for a backup somebody wants to read: this phone's own if it fits, or the one from the passphrase.
pub fn key_for(p: &Places, r: &Reader, pass: &str) -> Result<Key> {
    if pass.is_empty() {
        let own = Plan::load(p).key(p).filter(|k| k.recipe == r.recipe());
        return match own {
            Some(k) if r.fits(&k).is_ok() => Ok(k),
            _ => said("passphrase"),
        };
    }
    r.key(pass)
}

fn stamp() -> String {
    let out = Command::new("date").arg("+%Y-%m-%d %H%M").output();
    out.ok().filter(|o| o.status.success()).map_or_else(
        || seconds().to_string(),
        |o| String::from_utf8_lossy(&o.stdout).trim().into(),
    )
}

/// A drive is only a place for a backup while it is there: otherwise it would go into an empty folder on the phone.
fn is_there(place: &Path, p: &Places) -> bool {
    use std::os::unix::fs::MetadataExt;
    let dev = |f: &Path| fs::metadata(f).map(|m| m.dev()).ok();
    place.is_absolute() && dev(place).is_some() && dev(place) != dev(&p.home)
        || std::env::var_os("OSMUND_BACKUP_ANY_DRIVE").is_some() && place.is_dir()
}

/// Makes one the way the plan says.
pub fn now(p: &Places, auto: bool, told: &mut dyn FnMut(&str, f64)) -> Result<Made> {
    let plan = Plan::load(p);
    let Some(key) = plan.key(p) else {
        return said("Choose a passphrase first");
    };
    let dir = match plan.to.as_str() {
        "drive" => {
            let d = PathBuf::from(&plan.place);
            if !is_there(&d, p) {
                return said(format!(
                    "{} isn't connected",
                    if plan.called.is_empty() {
                        "The drive"
                    } else {
                        &plan.called
                    }
                ));
            }
            d.join("OSmund backups")
        }
        "computer" => p.runtime.join("backup-send"),
        _ => p.backups(),
    };
    // The phone's short-lived folder is in memory: a backup for a computer waits on the disk
    let dir = if plan.to == "computer" {
        p.data.join("backup-send")
    } else {
        dir
    };
    let name = format!("{} {}", if auto { AUTO } else { BY_HAND }, stamp());
    let made = make(p, &key, &plan.kinds, &plan.folders, &dir, &name, told)?;
    if plan.to == "computer" {
        told("send", 0.0);
        let sent = send(&made.path, &plan.place);
        let _ = fs::remove_dir_all(&dir);
        sent?;
    } else if auto {
        prune(&dir, &key, plan.keep.clamp(1, 50));
    }
    let mut plan = Plan::load(p);
    plan.last = seconds();
    plan.last_size = made.size;
    plan.last_path = if plan.to == "computer" {
        String::new()
    } else {
        made.path.to_string_lossy().into()
    };
    plan.wrong = String::new();
    plan.save(p)?;
    Ok(made)
}

/// Over Tailscale to one of the person's own computers, where it lands in Downloads.
fn send(file: &Path, to: &str) -> Result<()> {
    if to.is_empty()
        || !to
            .chars()
            .all(|c| c.is_ascii_hexdigit() || c == '.' || c == ':')
    {
        return said("Choose a computer first");
    }
    let good = Command::new("tailscale")
        .args(["file", "cp", "--"])
        .arg(file)
        .arg(format!("{to}:"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if good {
        Ok(())
    } else {
        said("The computer didn't take it. Is it on, and connected to Tailscale?")
    }
}

/// Removes the oldest of its own, and only those: made by itself, on this phone, with this passphrase.
fn prune(dir: &Path, key: &Key, keep: usize) {
    let mut own: Vec<PathBuf> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|f| {
            f.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(AUTO) && n.ends_with(ENDING))
        })
        .filter(|f| {
            File::open(f)
                .ok()
                .and_then(|f| Reader::open(f).ok())
                .is_some_and(|r| r.recipe() == key.recipe)
        })
        .collect();
    // The date is in the name
    own.sort();
    let many = own.len().saturating_sub(keep);
    for f in &own[..many] {
        let _ = fs::remove_file(f);
    }
}

fn charging(p: &Places) -> bool {
    let mut any = false;
    for e in fs::read_dir(p.root.join("sys/class/power_supply"))
        .into_iter()
        .flatten()
        .flatten()
    {
        let read = |n: &str| fs::read_to_string(e.path().join(n)).unwrap_or_default();
        if read("type").trim() == "Battery" {
            any = true;
            if ["Charging", "Full"].contains(&read("status").trim()) {
                return true;
            }
        }
    }
    !any
}

pub fn is_time(p: &Places) -> bool {
    let plan = Plan::load(p);
    plan.due() && charging(p) && plan.key(p).is_some()
}

/// None: it is not time yet.
pub fn round(p: &Places, told: &mut dyn FnMut(&str, f64)) -> Option<Result<Made>> {
    if !is_time(p) {
        return None;
    }
    let mut plan = Plan::load(p);
    plan.tried = seconds();
    let _ = plan.save(p);
    let done = now(p, true, told);
    if let Err(e) = &done {
        let mut plan = Plan::load(p);
        plan.wrong.clone_from(&e.0);
        let _ = plan.save(p);
    }
    Some(done)
}

/// What a page shows about a backup file, if this phone's key opens it.
pub fn look(p: &Places, path: &str, pass: &str) -> Result<serde_json::Value> {
    let f = open(path)?;
    let r = Reader::open(f)?;
    let key = key_for(p, &r, pass)?;
    Ok(back::brief(p, &back::list(p, &r, &key)?))
}

pub fn open(path: &str) -> Result<File> {
    let none = |_| Problem("That file can't be opened".into());
    if !fs::metadata(path).map_err(none)?.is_file() {
        return said("This is not an OSmund backup");
    }
    File::open(path).map_err(none)
}
