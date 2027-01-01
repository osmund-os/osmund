//! Where things are kept. Folders are for the owner only, and so is every file.

use std::env;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

#[derive(Clone)]
pub struct Places {
    /// The list, and pictures that belong to it
    pub kept: PathBuf,
    pub settings: PathBuf,
    /// For what is gone after a restart
    pub runtime: PathBuf,
    /// Where /usr/lib/osmund/volume keeps what was chosen
    pub volume: PathBuf,
}

impl Places {
    pub fn from_env() -> Self {
        let var = |name| {
            env::var_os(name)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        let home = var("HOME").unwrap_or_else(|| "/".into());
        let config = var("XDG_CONFIG_HOME")
            .unwrap_or_else(|| home.join(".config"))
            .join("osmund");
        let kept = var("XDG_STATE_HOME")
            .unwrap_or_else(|| home.join(".local/state"))
            .join("osmund/notifications");
        Self {
            runtime: var("XDG_RUNTIME_DIR").unwrap_or_else(|| kept.clone()),
            settings: config.join("notifications.json"),
            volume: config.join("volume"),
            kept,
        }
    }
    pub fn list(&self) -> PathBuf {
        self.kept.join("list.json")
    }
    pub fn pictures(&self) -> PathBuf {
        self.kept.join("pictures")
    }
    /// What the shell shows
    pub fn state(&self) -> PathBuf {
        self.runtime.join("notifications.json")
    }
    pub fn socket(&self) -> PathBuf {
        self.runtime.join("notify.socket")
    }
    /// There while a new text should make no sound: telephony looks for it
    pub fn texts_quiet(&self) -> PathBuf {
        self.runtime.join("texts-quiet")
    }
    pub fn make(&self) -> io::Result<()> {
        for d in [
            Some(self.kept.as_path()),
            Some(&self.pictures()),
            self.settings.parent(),
        ]
        .into_iter()
        .flatten()
        {
            DirBuilder::new().recursive(true).mode(0o700).create(d)?;
        }
        Ok(())
    }
}

/// A new file in place of the old one, whole or not at all.
pub fn replace(path: &Path, text: &str) -> io::Result<()> {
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
