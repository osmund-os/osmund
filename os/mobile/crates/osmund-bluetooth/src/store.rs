//! Where things are, and what the owner chose.

use std::env;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

#[derive(Clone)]
pub struct Places {
    pub runtime: PathBuf,
    pub config: PathBuf,
    /// The folder with the phone's other helpers
    pub helpers: PathBuf,
}

impl Places {
    pub fn from_env() -> Self {
        let home = PathBuf::from(env::var_os("HOME").unwrap_or_default());
        Self {
            runtime: env::var_os("XDG_RUNTIME_DIR")
                .map_or_else(|| "/run/osmund-phone".into(), PathBuf::from),
            config: env::var_os("XDG_CONFIG_HOME")
                .map_or_else(|| home.join(".config"), PathBuf::from),
            helpers: env::var_os("OSMUND_HELPERS")
                .map_or_else(|| "/usr/lib/osmund".into(), PathBuf::from),
        }
    }
    pub fn socket(&self) -> PathBuf {
        self.runtime.join("bluetooth.sock")
    }
    pub fn state(&self) -> PathBuf {
        self.runtime.join("bluetooth.json")
    }
    fn chosen(&self) -> PathBuf {
        self.config.join("osmund/bluetooth.json")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chosen {
    /// The play button on headphones answers a phone that rings
    pub answers: bool,
    /// The on-screen keyboard stays while a real one is connected
    pub keys_too: bool,
    /// Tell headsets about calls. Off until it has been tried on the phone: docs/BLUETOOTH.md
    pub calls: bool,
}

impl Chosen {
    pub fn read(p: &Places) -> Self {
        let v: Value = fs::read(p.chosen())
            .ok()
            .and_then(|t| serde_json::from_slice(&t).ok())
            .unwrap_or(Value::Null);
        Self {
            answers: v["answers"].as_bool().unwrap_or(true),
            keys_too: v["keys_too"].as_bool().unwrap_or(false),
            calls: v["calls"].as_bool().unwrap_or(false),
        }
    }
    pub fn keep(&self, p: &Places) -> std::io::Result<()> {
        let path = p.chosen();
        fs::create_dir_all(path.parent().unwrap_or(&p.config))?;
        let v = json!({"answers": self.answers, "keys_too": self.keys_too, "calls": self.calls});
        replace(&path, &format!("{v}\n"))
    }
}

/// The whole file or none of it, for its owner only.
pub fn replace(path: &Path, text: &str) -> std::io::Result<()> {
    let fresh = path.with_extension("new");
    let mut f = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&fresh)?;
    f.write_all(text.as_bytes())?;
    fs::rename(&fresh, path)
}

/// A state file another of the phone's programs keeps.
pub fn peek(p: &Places, name: &str) -> Value {
    fs::read(p.runtime.join(name))
        .ok()
        .and_then(|t| serde_json::from_slice(&t).ok())
        .unwrap_or(Value::Null)
}
