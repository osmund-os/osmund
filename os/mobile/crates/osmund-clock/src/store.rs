//! Alarms, timers and the rest in one JSON file that only its owner can read.

use std::env;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::os::unix::net::UnixDatagram;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use rustix::time::{clock_gettime, ClockId};

use crate::model::{Data, Moment};
use crate::{said, Problem, Result};

/// Where things are kept.
#[derive(Clone)]
pub struct Places {
    data: PathBuf,
    /// For what is gone after a restart: the state file, the watcher's lock and its sounds
    pub runtime: PathBuf,
}

impl Places {
    pub fn from_env() -> Self {
        let var = |name| {
            env::var_os(name)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        let home = var("HOME").unwrap_or_else(|| "/".into());
        let data = var("OSMUND_CLOCK_STATE_DIR").unwrap_or_else(|| {
            var("XDG_DATA_HOME")
                .unwrap_or_else(|| home.join(".local/share"))
                .join("osmund")
        });
        let runtime = var("XDG_RUNTIME_DIR").unwrap_or_else(|| data.clone());
        Self { data, runtime }
    }
    pub fn file(&self) -> PathBuf {
        self.data.join("clock.json")
    }
    pub fn state(&self) -> PathBuf {
        self.runtime.join("clock.json")
    }
    pub fn wake(&self) -> PathBuf {
        self.runtime.join("clock.wake")
    }
    /// For the root helper: when the phone must be awake
    pub fn rtc(&self) -> PathBuf {
        self.runtime.join("clock-next")
    }
}

pub fn now() -> Moment {
    let up = clock_gettime(ClockId::Boottime);
    let wall = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    Moment {
        wall: i64::try_from(wall).unwrap_or(0),
        up: up.tv_sec * 1000 + up.tv_nsec / 1_000_000,
        boot: fs::read_to_string("/proc/sys/kernel/random/boot_id")
            .unwrap_or_default()
            .trim()
            .into(),
    }
}

/// A new file in place of the old one, whole or not at all.
pub fn replace(path: &Path, text: &str, sure: bool) -> std::io::Result<()> {
    let fresh = path.with_extension("new");
    let mut f = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&fresh)?;
    f.write_all(text.as_bytes())?;
    if sure {
        f.sync_all()?;
    }
    fs::rename(&fresh, path)
}

/// The store, held so that nobody else changes it until this goes.
pub struct Store {
    pub data: Data,
    was: Data,
    places: Places,
    _lock: File,
}

/// The file as it is, whoever holds the store: it is only ever replaced whole.
pub fn peek(places: &Places) -> Option<Data> {
    serde_json::from_slice(&fs::read(places.file()).ok()?).ok()
}

impl Store {
    pub fn open(places: &Places) -> Result<Self> {
        Self::take(places, true)?.map_or_else(|| said("The clock is busy"), Ok)
    }

    /// The store, or nothing if someone else holds it now.
    pub fn try_open(places: &Places) -> Result<Option<Self>> {
        Self::take(places, false)
    }

    fn take(places: &Places, wait: bool) -> Result<Option<Self>> {
        let broken = |_| Problem("The phone's storage can't be used. It may be full".into());
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&places.data)
            .map_err(broken)?;
        let lock = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(places.data.join("clock.lock"))
            .map_err(broken)?;
        if wait {
            lock.lock().map_err(broken)?;
        } else if lock.try_lock().is_err() {
            return Ok(None);
        }
        let path = places.file();
        let data = match fs::read(&path) {
            Ok(text) => serde_json::from_slice(&text).unwrap_or_else(|_| {
                // Kept for someone to look at, and the clock works again
                eprintln!("clock: the clock's file was damaged. It is kept as clock.damaged");
                let _ = fs::rename(&path, path.with_extension("damaged"));
                Data::default()
            }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Data::default(),
            Err(_) => return said("The clock's file can't be read"),
        };
        Ok(Some(Self {
            was: data.clone(),
            data,
            places: places.clone(),
            _lock: lock,
        }))
    }

    /// Goes on from what is already known, when the file has not changed since.
    pub fn go_on_from(&mut self, known: Data) {
        if known.rev == self.data.rev {
            self.data = known;
        }
    }

    pub fn save(&mut self) -> Result<()> {
        // When each alarm is due is not stored, and not a change
        let same =
            |a: &Data, b: &Data| serde_json::to_value(a).ok() == serde_json::to_value(b).ok();
        if same(&self.data, &self.was) {
            return Ok(());
        }
        self.data.rev += 1;
        let text = serde_json::to_string(&self.data).unwrap_or_default();
        if replace(&self.places.file(), &text, true).is_err() {
            // What is in memory still follows from what is on the disk
            self.data.rev -= 1;
            return said("It could not be saved. The phone's storage may be full");
        }
        self.was = self.data.clone();
        Ok(())
    }
}

/// Tells a running watcher to look again, or to do something. Nobody watching is fine.
pub fn nudge(places: &Places, word: &str) {
    if let Ok(s) = UnixDatagram::unbound() {
        let _ = s.set_nonblocking(true);
        let _ = s.send_to(word.as_bytes(), places.wake());
    }
}
