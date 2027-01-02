//! Everything of the person that a backup can hold, and where it is. To add a kind, add it here.

use std::fs;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

/// In the order they are written: the small ones first, so that they are found without reading every photo.
pub const KINDS: [&str; 11] = [
    "contacts", "calls", "texts", "alarms", "words", "settings", "home", "secrets", "notes", "ai",
    "files",
];
/// These three are in one store, which gives and takes them itself
pub const STORE: [&str; 3] = ["contacts", "calls", "texts"];

/// What is known to be harmless in ~/.config/osmund. Anything else in there counts as a secret, so that a file that a
/// later version adds is never copied without being asked for.
const SETTINGS: [&str; 13] = [
    "ai-app.json",
    "appearance.json",
    "assistant.json",
    "buttons.json",
    "display-safe-areas.json",
    "files.json",
    "keyboard.json",
    "look",
    "mobile-layout.json",
    "screen-off-after",
    "text.json",
    "apps.json",
    "calendar.json",
];
const HOME: [&str; 2] = ["home-grid.json", "home-came.json"];
/// Not worth keeping, or this program's own
const NEVER: [&str; 4] = [
    "setup-next.json",
    "backup.json",
    "backup.key",
    "mobile-ipc-cmd.json",
];
/// Sign-ins outside that folder: a path from home
const SIGN_INS: [&str; 2] = [".claude/.credentials.json", ".codex/auth.json"];
/// Only right for the one screen it was made on
pub const THIS_SCREEN: &str = "display-safe-areas.json";

pub const MOST_THINGS: usize = 400_000;
/// Anything but the person's own files has to fit in memory
pub const LARGEST_SMALL: u64 = 256 << 20;

#[derive(Clone)]
pub struct Places {
    pub home: PathBuf,
    pub config: PathBuf,
    pub data: PathBuf,
    pub runtime: PathBuf,
    pub telephony: PathBuf,
    pub root: PathBuf,
}

impl Places {
    pub fn from_env() -> Self {
        let var = |n: &str| {
            std::env::var_os(n)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        let home = var("HOME").unwrap_or_else(|| "/".into());
        Self {
            config: var("XDG_CONFIG_HOME")
                .unwrap_or_else(|| home.join(".config"))
                .join("osmund"),
            data: var("XDG_DATA_HOME")
                .unwrap_or_else(|| home.join(".local/share"))
                .join("osmund"),
            runtime: var("XDG_RUNTIME_DIR").unwrap_or_else(|| "/run/osmund-phone".into()),
            telephony: var("OSMUND_TELEPHONY_HELPER")
                .unwrap_or_else(|| "/usr/lib/osmund/telephony".into()),
            root: var("OSMUND_BACKUP_ROOT").unwrap_or_else(|| "/".into()),
            home,
        }
    }
    pub fn notes(&self) -> PathBuf {
        self.home.join("Documents/Notes")
    }
    pub fn backups(&self) -> PathBuf {
        self.home.join("Backups")
    }
    pub fn words(&self) -> PathBuf {
        self.data.join("keyboard/learned.json")
    }
    /// Where a thing of this kind and name belongs, or nothing if no honest backup would say so.
    pub fn target(&self, kind: &str, name: &str) -> Option<PathBuf> {
        if !plain(name) {
            return None;
        }
        let single = !name.contains('/');
        match kind {
            "settings" if is_setting(name) => Some(self.config.join(name)),
            "home" if HOME.contains(&name) => Some(self.config.join(name)),
            "secrets" => match name.strip_prefix("config/") {
                Some(n) if !n.contains('/') && is_secret(n) => Some(self.config.join(n)),
                _ => name
                    .strip_prefix("home/")
                    .filter(|n| SIGN_INS.contains(n))
                    .map(|n| self.home.join(n)),
            },
            "notes" => Some(self.notes().join(name)),
            "ai" if !single && !name.starts_with('.') => Some(self.data.join("ai").join(name)),
            // Nothing hidden at the top: that is where programs keep what they run and trust
            "files" if !single && !name.starts_with('.') && !name.starts_with("Backups/") => {
                Some(self.home.join(name))
            }
            _ => None,
        }
    }
}

fn is_setting(name: &str) -> bool {
    SETTINGS.contains(&name)
        || name
            .strip_prefix("volume/")
            .is_some_and(|n| !n.contains('/') && !n.starts_with('.'))
}

fn is_secret(name: &str) -> bool {
    !name.starts_with('.')
        && !is_setting(name)
        && !HOME.contains(&name)
        && !NEVER.contains(&name)
        && ![".new", ".damaged", ".damaged.json", ".lock", ".part"]
            .iter()
            .any(|e| name.ends_with(e))
}

/// A path that stays below where it starts.
fn plain(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 1000
        && !name.chars().any(char::is_control)
        && !name.starts_with('/')
        && !name.ends_with('/')
        && !name.contains("//")
        && !name.contains("/./")
        && Path::new(name).components().count() <= 40
        && Path::new(name)
            .components()
            .all(|c| matches!(c, Component::Normal(n) if n.len() <= 255))
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Thing {
    pub kind: String,
    pub name: String,
    pub size: u64,
    pub sha256: String,
    /// When it was last changed, in seconds since 1970
    pub at: i64,
    /// How many contacts, calls, texts or alarms are in it
    #[serde(skip_serializing_if = "is_none")]
    pub count: u64,
}

#[allow(clippy::trivially_copy_pass_by_ref)]
fn is_none(n: &u64) -> bool {
    *n == 0
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct List {
    pub made: i64,
    /// Which phone: not its name, only enough to know it again
    pub phone: String,
    /// What people call it
    pub called: String,
    pub things: Vec<Thing>,
}

/// A file that will be copied.
#[derive(Debug, Clone)]
pub struct Found {
    pub kind: &'static str,
    pub name: String,
    pub path: PathBuf,
    pub size: u64,
    pub at: i64,
}

fn found(kind: &'static str, name: String, path: PathBuf) -> Option<Found> {
    use std::os::unix::fs::MetadataExt;
    let m = fs::symlink_metadata(&path).ok()?;
    m.is_file().then(|| Found {
        kind,
        name,
        path,
        size: m.len(),
        at: m.mtime(),
    })
}

/// Every plain file below a folder. Links are never followed, so nothing outside it comes along. `missed` counts
/// what can't be copied.
fn below(
    kind: &'static str,
    top: &Path,
    before: &str,
    skip: &dyn Fn(&Path) -> bool,
    out: &mut Vec<Found>,
    missed: &mut u64,
) {
    let mut all: Vec<_> = fs::read_dir(top).into_iter().flatten().flatten().collect();
    all.sort_by_key(fs::DirEntry::file_name);
    for e in all {
        let path = e.path();
        let Ok(name) = e.file_name().into_string() else {
            *missed += 1;
            continue;
        };
        let (Ok(what), name) = (e.file_type(), format!("{before}{name}")) else {
            continue;
        };
        if skip(&path) || name.ends_with(".osmund-part") {
            continue;
        }
        if what.is_dir() {
            below(kind, &path, &format!("{name}/"), skip, out, missed);
        } else if what.is_file() && plain(&name) {
            out.extend(found(kind, name, path));
        } else {
            *missed += 1;
        }
    }
}

/// The files of these kinds, in the order they are written.
pub fn files(p: &Places, kinds: &[String], folders: &[String]) -> (Vec<Found>, u64) {
    let wanted = |k: &str| kinds.iter().any(|x| x == k);
    let (mut out, mut missed) = (Vec::new(), 0);
    let mut config = Vec::new();
    below("settings", &p.config, "", &|_| false, &mut config, &mut 0);
    for f in config {
        let kind = if HOME.contains(&f.name.as_str()) {
            "home"
        } else if is_setting(&f.name) {
            "settings"
        } else if !f.name.contains('/') && is_secret(&f.name) {
            "secrets"
        } else {
            continue;
        };
        let name = if kind == "secrets" {
            format!("config/{}", f.name)
        } else {
            f.name.clone()
        };
        if wanted(kind) {
            out.push(Found { kind, name, ..f });
        }
    }
    if wanted("secrets") {
        for s in SIGN_INS {
            out.extend(found("secrets", format!("home/{s}"), p.home.join(s)));
        }
    }
    out.sort_by_key(|f| KINDS.iter().position(|k| *k == f.kind));
    if wanted("notes") {
        below("notes", &p.notes(), "", &|_| false, &mut out, &mut missed);
    }
    if wanted("ai") {
        below(
            "ai",
            &p.data.join("ai"),
            "",
            &|_| false,
            &mut out,
            &mut missed,
        );
    }
    if wanted("files") {
        let notes = p.notes();
        let skip = |at: &Path| wanted("notes") && at == notes;
        for f in folders.iter().filter(|f| can_choose(p, f)) {
            below(
                "files",
                &p.home.join(f),
                &format!("{f}/"),
                &skip,
                &mut out,
                &mut missed,
            );
        }
    }
    (out, missed)
}

fn can_choose(p: &Places, folder: &str) -> bool {
    plain(folder)
        && !folder.contains('/')
        && !folder.starts_with('.')
        && p.home.join(folder) != p.backups()
}

/// The folders in home that can be chosen.
pub fn folders(p: &Places) -> Vec<String> {
    let mut all: Vec<String> = fs::read_dir(&p.home)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| can_choose(p, n))
        .collect();
    all.sort_by_key(|n| n.to_lowercase());
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_where_it_belongs() {
        let p = Places {
            home: "/h".into(),
            config: "/h/.config/osmund".into(),
            data: "/h/.local/share/osmund".into(),
            runtime: "/r".into(),
            telephony: "/t".into(),
            root: "/".into(),
        };
        for (kind, name, to) in [
            ("settings", "look", "/h/.config/osmund/look"),
            ("settings", "volume/media", "/h/.config/osmund/volume/media"),
            ("home", "home-grid.json", "/h/.config/osmund/home-grid.json"),
            (
                "secrets",
                "config/assistant.key",
                "/h/.config/osmund/assistant.key",
            ),
            (
                "secrets",
                "home/.claude/.credentials.json",
                "/h/.claude/.credentials.json",
            ),
            ("files", "Pictures/a/b.jpg", "/h/Pictures/a/b.jpg"),
            ("notes", "shopping.md", "/h/Documents/Notes/shopping.md"),
            (
                "ai",
                "t-1/thread.json",
                "/h/.local/share/osmund/ai/t-1/thread.json",
            ),
        ] {
            assert_eq!(p.target(kind, name), Some(to.into()), "{kind} {name}");
        }
        for (kind, name) in [
            ("files", ".bashrc"),
            ("files", ".ssh/authorized_keys"),
            ("files", "x"),
            ("files", "../other/x"),
            ("files", "a/../../x"),
            ("files", "/etc/passwd"),
            ("files", "a//b"),
            ("files", "a/b\n"),
            ("files", "Backups/x"),
            ("files", ""),
            ("settings", "assistant.key"),
            ("settings", "volume/../assistant.key"),
            ("settings", "../autostart/x.desktop"),
            ("home", "look"),
            ("secrets", "config/look"),
            ("secrets", "config/backup.key"),
            ("secrets", "config/a/b"),
            ("secrets", "home/.bashrc"),
            ("notes", "../x"),
            ("ai", "x"),
            ("ai", ".x/y"),
            ("nonsense", "x/y"),
        ] {
            assert_eq!(p.target(kind, name), None, "{kind} {name}");
        }
        assert!(plain("a/".repeat(39).trim_end_matches('/')));
        assert!(!plain("a/".repeat(60).trim_end_matches('/')));
        assert!(!plain(&"a".repeat(300)));
    }
}
