//! Where things are on this phone: the user's folders, free space, recent files, and memory cards and
//! USB drives. The phone's own partitions are never among them.

use std::collections::BinaryHeap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::UNIX_EPOCH;

use serde_json::{json, Value};

use crate::names;

pub struct Places {
    pub home: PathBuf,
    /// `/`, or a stand-in for tests
    pub root: PathBuf,
}

/// One of the folders on the start page.
pub struct Place {
    pub id: &'static str,
    pub name: &'static str,
    pub path: PathBuf,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Drive {
    /// The kernel's name for it, such as sda1
    pub id: String,
    pub name: String,
    pub card: bool,
    pub path: Option<PathBuf>,
}

impl Places {
    pub fn here() -> Self {
        let home = std::env::var_os("HOME").map_or_else(|| "/".into(), PathBuf::from);
        let root = std::env::var_os("OSMUND_FILES_ROOT").map_or_else(|| "/".into(), PathBuf::from);
        Self { home, root }
    }

    fn named(&self, key: &str, usual: &str) -> PathBuf {
        let list = fs::read_to_string(self.home.join(".config/user-dirs.dirs")).unwrap_or_default();
        let found = list
            .lines()
            .filter_map(|l| {
                l.trim()
                    .strip_prefix(key)?
                    .strip_prefix("=\"$HOME/")?
                    .strip_suffix('"')
            })
            .rfind(|p| !p.is_empty() && !p.contains(".."));
        self.home.join(found.unwrap_or(usual))
    }

    pub fn folders(&self) -> Vec<Place> {
        let pictures = self.named("XDG_PICTURES_DIR", "Pictures");
        let place = |id, name, path| Place { id, name, path };
        vec![
            place(
                "downloads",
                "Downloads",
                self.named("XDG_DOWNLOAD_DIR", "Downloads"),
            ),
            place("pictures", "Pictures", pictures.clone()),
            place("recordings", "Recordings", self.home.join("Recordings")),
            place(
                "documents",
                "Documents",
                self.named("XDG_DOCUMENTS_DIR", "Documents"),
            ),
            place("screenshots", "Screenshots", pictures.join("Screenshots")),
        ]
    }

    /// Free and total bytes where the user's files are.
    pub fn space(&self) -> (u64, u64) {
        rustix::fs::statvfs(&self.home).map_or((0, 0), |s| {
            (s.f_bavail * s.f_frsize, s.f_blocks * s.f_frsize)
        })
    }

    /// Memory cards and USB drives that are plugged in.
    pub fn drives(&self) -> Vec<Drive> {
        let mounts = fs::read_to_string(self.root.join("proc/self/mountinfo")).unwrap_or_default();
        let labels = self.links("dev/disk/by-label");
        let known = self.links("dev/disk/by-uuid");
        let mut out = Vec::new();
        let Ok(all) = fs::read_dir(self.root.join("sys/class/block")) else {
            return out;
        };
        for e in all.flatten() {
            let id = e.file_name().to_string_lossy().into_owned();
            let Ok(at) = fs::canonicalize(e.path()) else {
                continue;
            };
            let disk = if at.join("partition").exists() {
                at.parent().map_or_else(|| at.clone(), Path::to_path_buf)
            } else {
                at.clone()
            };
            let says = |file: &str, what: &str| {
                fs::read_to_string(disk.join(file)).is_ok_and(|t| t.trim() == what)
            };
            let way = at.to_string_lossy().into_owned();
            let card = says("device/type", "SD");
            // The phone's own storage hangs on ufs or is a soldered MMC
            if way.contains("/ufs") || way.contains("ufshc") || way.contains("/virtual/") {
                continue;
            }
            if !card && !way.contains("/usb") && !says("removable", "1") {
                continue;
            }
            let device = format!("/dev/{id}");
            let path = mounts.lines().find_map(|l| {
                let (front, back) = l.split_once(" - ")?;
                (back.split(' ').nth(1)? == device)
                    .then(|| front.split(' ').nth(4).map(unescape))?
            });
            // One without a file system is an empty reader, or the disk around its partitions
            if path.is_none() && !known.iter().any(|(_, d)| *d == id) {
                continue;
            }
            let label = labels
                .iter()
                .find(|(_, d)| *d == id)
                .map(|(l, _)| l.clone());
            let usual = if card { "Memory card" } else { "USB drive" };
            out.push(Drive {
                id,
                name: label.unwrap_or_else(|| usual.into()),
                card,
                path,
            });
        }
        out.sort_by(|a, b| a.id.cmp(&b.id));
        out
    }

    fn links(&self, folder: &str) -> Vec<(String, String)> {
        let Ok(all) = fs::read_dir(self.root.join(folder)) else {
            return vec![];
        };
        all.flatten()
            .filter_map(|e| {
                let to = fs::read_link(e.path()).ok()?;
                let name = e.file_name().to_string_lossy().replace("\\x20", " ");
                Some((name, to.file_name()?.to_string_lossy().into_owned()))
            })
            .collect()
    }

    /// Whether a folder is the user's, rather than the system's. Hidden folders are the system's too.
    pub fn mine(&self, path: &Path) -> bool {
        let real = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let home = fs::canonicalize(&self.home).unwrap_or_else(|_| self.home.clone());
        let inside = |top: &Path| {
            real.strip_prefix(top).is_ok_and(|rest| {
                !rest
                    .components()
                    .any(|c| c.as_os_str().to_string_lossy().starts_with('.'))
            })
        };
        inside(&home)
            || self
                .drives()
                .iter()
                .filter_map(|d| d.path.as_deref())
                .any(inside)
    }

    /// The files that changed last, newest first.
    pub fn recent(&self, most: usize) -> Vec<(PathBuf, u64, i64)> {
        let mut newest = BinaryHeap::new();
        let mut todo: Vec<(PathBuf, u8)> =
            self.folders().into_iter().map(|p| (p.path, 0)).collect();
        for (key, usual) in [
            ("XDG_VIDEOS_DIR", "Videos"),
            ("XDG_MUSIC_DIR", "Music"),
            ("XDG_DESKTOP_DIR", "Desktop"),
        ] {
            todo.push((self.named(key, usual), 0));
        }
        // Screenshots is in Pictures; a folder is looked at once
        let mut seen = std::collections::HashSet::new();
        let mut looked = 0;
        while let Some((folder, deep)) = todo.pop() {
            if folder == self.home || !seen.insert(folder.clone()) {
                continue;
            }
            let Ok(all) = fs::read_dir(&folder) else {
                continue;
            };
            for e in all.flatten() {
                looked += 1;
                if looked > 50_000 {
                    break;
                }
                if e.file_name().to_string_lossy().starts_with('.') {
                    continue;
                }
                let Ok(kind) = e.file_type() else { continue };
                if kind.is_dir() && deep < 8 {
                    todo.push((e.path(), deep + 1));
                } else if kind.is_file() {
                    let Ok(m) = e.metadata() else { continue };
                    let at = changed(&m);
                    newest.push((std::cmp::Reverse(at), e.path(), m.len()));
                    if newest.len() > most {
                        newest.pop();
                    }
                }
            }
        }
        newest
            .into_sorted_vec()
            .into_iter()
            .map(|(at, path, size)| (path, size, at.0))
            .collect()
    }
}

pub fn changed(m: &fs::Metadata) -> i64 {
    m.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs() as i64)
}

/// `/proc` writes a space in a path as \040.
fn unescape(text: &str) -> PathBuf {
    let mut out = String::new();
    let mut rest = text;
    while let Some(i) = rest.find('\\') {
        out.push_str(&rest[..i]);
        match rest
            .get(i + 1..i + 4)
            .and_then(|o| u8::from_str_radix(o, 8).ok())
        {
            Some(b) => {
                out.push(char::from(b));
                rest = &rest[i + 4..];
            }
            None => {
                out.push('\\');
                rest = &rest[i + 1..];
            }
        }
    }
    out.push_str(rest);
    out.into()
}

/// Asks the system's drive service to make a drive usable, or safe to unplug.
pub fn udisks(what: &str, id: &str) -> Result<(), String> {
    let device = format!("/dev/{id}");
    let out = Command::new("udisksctl")
        .args([what, "--no-user-interaction", "-b", &device])
        .output()
        .map_err(|_| "This phone can't open drives yet: udisks2 isn't installed".to_string())?;
    if out.status.success() {
        return Ok(());
    }
    let why = String::from_utf8_lossy(&out.stderr);
    Err(match what {
        _ if why.contains("busy") => "Something is still using this drive".into(),
        "mount" => "This drive can't be opened".into(),
        _ => "This drive can't be removed safely now".into(),
    })
}

impl Drive {
    pub fn tell(&self) -> Value {
        let path = self.path.as_deref().map(names::tell).unwrap_or_default();
        json!({ "id": self.id, "name": self.name, "card": self.card, "path": path })
    }
}
