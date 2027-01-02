//! Which of the person's files an app may see, and where they are in the app's own view.
//!
//! An app's storage looks like this:
//!   /...            its own, private to it, in a folder of its own on the phone
//!   /Phone/NAME     what the person shared with it, and with "all", everything in their home folder
//!
//! Nothing here follows a link. What no app may see cannot be shared, and is not shown inside a shared
//! folder either.

use crate::{problem, Problem, Result};
use rustix::fs::{openat2, Mode, OFlags, ResolveFlags};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};

/// The folder in an app's storage that holds the person's files.
pub const PHONE: &str = "Phone";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode3 {
    #[default]
    Own,
    Chosen,
    All,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shared {
    pub path: PathBuf,
    /// What it is called in the app's view.
    pub name: OsString,
    pub folder: bool,
    pub write: bool,
    pub from: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Storage {
    pub mode: Mode3,
    pub write: bool,
    pub shared: Vec<Shared>,
}

fn refuse<T>(message: &str) -> Result<T> {
    problem("refused", message)
}

/// Whether a name is one that no app is shown. Everything hidden is, which covers settings, keys,
/// browser profiles and other apps' data.
pub fn hidden(name: &OsStr) -> bool {
    let b = name.as_bytes();
    let keys = [
        ".pem",
        ".key",
        ".kdbx",
        ".p12",
        ".pfx",
        ".ppk",
        ".keystore",
        ".jks",
    ];
    let lower = name.to_string_lossy().to_ascii_lowercase();
    b.starts_with(b".")
        || lower.starts_with("id_rsa")
        || lower.starts_with("id_ed25519")
        || keys.iter().any(|k| lower.ends_with(k))
}

/// Whole folders in the person's home that no app is shown.
const NEVER: &[&str] = &["Recordings/Calls"];

/// Whether something in the home folder may be seen by an app. `inside` is its path from there.
pub fn visible(inside: &Path) -> bool {
    inside
        .components()
        .all(|c| matches!(c, Component::Normal(n) if !hidden(n)))
        && !NEVER.iter().any(|n| inside.starts_with(n))
}

impl Storage {
    /// Adds a file or folder the person chose, or changes one that is there.
    pub fn share(&mut self, home: &Path, path: &Path, write: bool, from: &str) -> Result<()> {
        let not_there = || Problem {
            error: "not-found",
            message: "That is not there any more.".into(),
        };
        // Where it really is, past any links on the way, which is what the person saw and chose
        let real = path.canonicalize().map_err(|_| not_there())?;
        let home = home.canonicalize().map_err(|_| not_there())?;
        let Ok(inside) = real.strip_prefix(&home) else {
            return refuse("Only files in your own folders can be shared.");
        };
        if inside.as_os_str().is_empty() {
            return refuse("To share everything, choose \"All files\".");
        }
        if !visible(inside) {
            return refuse("This is private to you or the phone: hidden files, keys and call recordings are never shared with apps.");
        }
        let about = real.symlink_metadata().map_err(|_| not_there())?;
        if !about.is_dir() && !about.is_file() {
            return refuse("Only ordinary files and folders can be shared.");
        }
        if let Some(s) = self.shared.iter_mut().find(|s| s.path == real) {
            s.write = write;
        } else {
            let name = self.free_name(real.file_name().unwrap_or_default());
            self.shared.push(Shared {
                path: real,
                name,
                folder: about.is_dir(),
                write,
                from: from.into(),
            });
        }
        if self.mode == Mode3::Own {
            self.mode = Mode3::Chosen;
        }
        Ok(())
    }

    fn free_name(&self, name: &OsStr) -> OsString {
        let taken = |n: &OsStr| self.shared.iter().any(|s| s.name == n);
        if !taken(name) {
            return name.into();
        }
        let p = Path::new(name);
        let (stem, end) = (p.file_stem().unwrap_or(name), p.extension());
        (2..)
            .map(|i| {
                let mut n = stem.to_os_string();
                n.push(format!(" ({i})"));
                if let Some(e) = end {
                    n.push(".");
                    n.push(e);
                }
                n
            })
            .find(|n| !taken(n))
            .expect("there is always a next number")
    }

    pub fn unshare(&mut self, path: &Path) -> Result<()> {
        let before = self.shared.len();
        self.shared.retain(|s| s.path != path);
        if self.shared.len() == before {
            return problem("not-found", "That was not shared.");
        }
        Ok(())
    }

    pub fn to_json(&self) -> Value {
        let mode = match self.mode {
            Mode3::Own => "own",
            Mode3::Chosen => "chosen",
            Mode3::All => "all",
        };
        let one = |s: &Shared| json!({"path": s.path, "folder": s.folder, "write": s.write, "from": s.from, "exists": s.path.symlink_metadata().is_ok()});
        json!({"mode": mode, "write": self.write, "shared": self.shared.iter().map(one).collect::<Vec<_>>()})
    }

    pub fn from_json(v: &Value) -> Self {
        let mut s = Self {
            mode: mode(v["mode"].as_str().unwrap_or("")).unwrap_or_default(),
            write: v["write"] == true,
            shared: vec![],
        };
        for i in v["shared"].as_array().into_iter().flatten() {
            let Some(path) = i["path"].as_str().map(PathBuf::from) else {
                continue;
            };
            let name = s.free_name(path.file_name().unwrap_or_default());
            let from = i["from"].as_str().unwrap_or("person").into();
            s.shared.push(Shared {
                path,
                name,
                folder: i["folder"] == true,
                write: i["write"] == true,
                from,
            });
        }
        s
    }
}

pub fn mode(s: &str) -> Option<Mode3> {
    Some(match s {
        "own" => Mode3::Own,
        "chosen" => Mode3::Chosen,
        "all" => Mode3::All,
        _ => return None,
    })
}

/// What one Android user number may see.
#[derive(Debug, Clone, Default)]
pub struct Who {
    pub package: String,
    pub storage: Storage,
}

impl Rules {
    /// `{"home": ..., "own": ..., "apps": {"10123": {"package": ..., "storage": {...}}}}`
    pub fn from_json(v: &Value) -> Self {
        let path = |k: &str| PathBuf::from(v[k].as_str().unwrap_or("/nonexistent"));
        let one = |(user, a): (&String, &Value)| {
            let package = a["package"]
                .as_str()
                .filter(|p| osmund_android_bridge::link::good_package(p))?;
            Some((
                user.parse().ok()?,
                Who {
                    package: package.into(),
                    storage: Storage::from_json(&a["storage"]),
                },
            ))
        };
        let apps = v["apps"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(one)
            .collect();
        let home = path("home");
        Self {
            home: home.canonicalize().unwrap_or(home),
            own: path("own"),
            apps,
            in_android: false,
        }
    }
}

/// Everything the file server needs to know, replaced whole when anything changes.
#[derive(Debug, Clone, Default)]
pub struct Rules {
    pub home: PathBuf,
    /// Each app's own storage is a folder in here.
    pub own: PathBuf,
    pub apps: HashMap<u32, Who>,
    /// Everything is one folder further in, called "0": Android keeps a storage for each person, and that is
    /// the first.
    pub in_android: bool,
}

/// Where a path in an app's view really is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Real {
    /// The folder that only holds "0".
    People,
    /// The folder "Phone", which is not on any disk.
    Phone,
    /// A path that starts at `from` and may not leave it.
    At {
        from: PathBuf,
        inside: PathBuf,
        write: bool,
        own: bool,
    },
}

impl Rules {
    fn own_of(&self, user: u32) -> PathBuf {
        // Android's own parts share one
        self.own.join(
            self.apps
                .get(&user)
                .map_or("android", |a| a.package.as_str()),
        )
    }

    /// A path in an app's own storage, past the folder "0". None for that folder's parent, and for others
    /// beside it.
    pub fn inner<'a>(&self, path: &'a [OsString]) -> Option<&'a [OsString]> {
        match path.split_first() {
            _ if !self.in_android => Some(path),
            Some((person, rest)) if person == "0" => Some(rest),
            _ => None,
        }
    }

    /// None if there is nothing there for this user.
    pub fn find(&self, user: u32, path: &[OsString]) -> Option<Real> {
        if self.in_android && path.is_empty() {
            return Some(Real::People);
        }
        let path = self.inner(path)?;
        let own = || {
            Some(Real::At {
                from: self.own_of(user),
                inside: path.iter().collect(),
                write: true,
                own: true,
            })
        };
        let Some((first, rest)) = path.split_first() else {
            return own();
        };
        let storage = self
            .apps
            .get(&user)
            .map(|a| &a.storage)
            .filter(|s| s.mode != Mode3::Own);
        let Some(storage) = storage.filter(|_| first == PHONE) else {
            return own();
        };
        let Some((name, rest)) = rest.split_first() else {
            return Some(Real::Phone);
        };
        if let Some(s) = storage.shared.iter().find(|s| s.name == *name) {
            let inside: PathBuf = rest.iter().collect();
            let seen = s
                .path
                .strip_prefix(&self.home)
                .is_ok_and(|p| visible(&p.join(&inside)));
            if !seen || (!s.folder && !rest.is_empty()) {
                return None;
            }
            // The folder above is the start, so that a file can be found by name too
            let (from, last) = (s.path.parent()?.to_path_buf(), s.path.file_name()?);
            // Nothing after the name, not even a "/", which would mean a folder
            let inside = if rest.is_empty() {
                last.into()
            } else {
                Path::new(last).join(inside)
            };
            return Some(Real::At {
                from,
                inside,
                write: s.write,
                own: false,
            });
        }
        let inside: PathBuf = std::iter::once(name).chain(rest).collect();
        (storage.mode == Mode3::All && visible(&inside)).then(|| Real::At {
            from: self.home.clone(),
            inside,
            write: storage.write,
            own: false,
        })
    }

    /// The names in "Phone".
    pub fn phone(&self, user: u32) -> Vec<OsString> {
        let Some(s) = self.apps.get(&user).map(|a| &a.storage) else {
            return vec![];
        };
        let mut out: Vec<OsString> = s.shared.iter().map(|s| s.name.clone()).collect();
        if s.mode == Mode3::All {
            let home = std::fs::read_dir(&self.home)
                .into_iter()
                .flatten()
                .flatten();
            let real = home.filter(|e| {
                e.file_type().is_ok_and(|t| !t.is_symlink()) && visible(Path::new(&e.file_name()))
            });
            out.extend(
                real.map(|e| e.file_name())
                    .filter(|n| !s.shared.iter().any(|s| s.name == *n))
                    .collect::<Vec<_>>(),
            );
        }
        out
    }
}

/// Opens something below `from`. The kernel makes sure that neither "..", a link nor another disk leads
/// out of it, even if somebody swaps a folder for a link at that moment.
pub fn open_below(
    from: &Path,
    inside: &Path,
    flags: OFlags,
    mode: Mode,
) -> std::io::Result<OwnedFd> {
    let base = rustix::fs::open(
        from,
        OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    let inside = if inside.as_os_str().is_empty() {
        Path::new(".")
    } else {
        inside
    };
    let rules = ResolveFlags::BENEATH
        | ResolveFlags::NO_SYMLINKS
        | ResolveFlags::NO_MAGICLINKS
        | ResolveFlags::NO_XDEV;
    Ok(openat2(
        &base,
        inside,
        flags | OFlags::CLOEXEC | OFlags::NOFOLLOW,
        mode,
        rules,
    )?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::symlink;

    fn home() -> tempfile::TempDir {
        let t = tempfile::tempdir().unwrap();
        for d in [
            "Pictures/Trip",
            "Documents",
            ".ssh",
            ".config",
            "Recordings/Calls",
            "Recordings/Notes",
        ] {
            fs::create_dir_all(t.path().join(d)).unwrap();
        }
        for f in [
            "Pictures/a.jpg",
            "Pictures/.hidden",
            "Documents/a.jpg",
            ".ssh/id",
            "Recordings/Calls/1.ogg",
            "work.pem",
        ] {
            fs::write(t.path().join(f), f).unwrap();
        }
        symlink("/etc", t.path().join("Pictures/out")).unwrap();
        symlink(t.path().join(".ssh"), t.path().join("keys")).unwrap();
        t
    }

    fn rules(t: &Path, storage: Storage) -> Rules {
        let who = Who {
            package: "a.b".into(),
            storage,
        };
        Rules {
            home: t.into(),
            own: t.join(".own"),
            apps: [(10001, who)].into(),
            in_android: false,
        }
    }

    fn path(s: &str) -> Vec<OsString> {
        s.split('/')
            .filter(|s| !s.is_empty())
            .map(Into::into)
            .collect()
    }

    fn can_open(r: &Rules, user: u32, p: &str) -> bool {
        match r.find(user, &path(p)) {
            Some(Real::At { from, inside, .. }) => {
                open_below(&from, &inside, OFlags::RDONLY, Mode::empty()).is_ok()
            }
            Some(Real::Phone | Real::People) => true,
            None => false,
        }
    }

    #[test]
    fn private_things_cannot_be_shared() {
        let t = home();
        let mut s = Storage::default();
        for bad in [
            ".ssh",
            ".ssh/id",
            ".config",
            "Recordings/Calls",
            "Recordings/Calls/1.ogg",
            "work.pem",
            "keys",
            "Pictures/out",
            "",
        ] {
            let e = s
                .share(t.path(), &t.path().join(bad), false, "person")
                .unwrap_err();
            assert_eq!(e.error, "refused", "{bad}");
        }
        assert_eq!(
            s.share(t.path(), &t.path().join("gone"), false, "person")
                .unwrap_err()
                .error,
            "not-found"
        );
        assert_eq!(s, Storage::default());
    }

    #[test]
    fn own_shows_nothing_of_the_person() {
        let t = home();
        let r = rules(t.path(), Storage::default());
        assert!(
            matches!(
                r.find(10001, &path("Phone")),
                Some(Real::At { own: true, .. })
            ),
            "an ordinary name of its own"
        );
        assert!(matches!(
            r.find(10001, &path("DCIM/x")),
            Some(Real::At {
                own: true,
                write: true,
                ..
            })
        ));
        assert!(r.phone(10001).is_empty());
    }

    #[test]
    fn chosen_shows_only_what_was_chosen() {
        let t = home();
        let mut s = Storage::default();
        s.share(t.path(), &t.path().join("Pictures"), false, "person")
            .unwrap();
        s.share(t.path(), &t.path().join("Documents/a.jpg"), true, "picker")
            .unwrap();
        s.share(t.path(), &t.path().join("Pictures/a.jpg"), false, "picker")
            .unwrap();
        let r = rules(t.path(), s.clone());
        assert_eq!(r.phone(10001), ["Pictures", "a.jpg", "a (2).jpg"]);
        for good in [
            "Phone",
            "Phone/Pictures/a.jpg",
            "Phone/Pictures/Trip",
            "Phone/a.jpg",
            "Phone/a (2).jpg",
        ] {
            assert!(can_open(&r, 10001, good), "{good}");
        }
        for bad in [
            "Phone/Documents",
            "Phone/Pictures/.hidden",
            "Phone/Pictures/out",
            "Phone/Pictures/out/passwd",
            "Phone/a.jpg/x",
            "Phone/Pictures/../Documents/a.jpg",
            "Phone/Pictures/../../etc",
            "Phone/.ssh",
        ] {
            assert!(!can_open(&r, 10001, bad), "{bad}");
        }
        assert!(!can_open(&r, 10002, "Phone/Pictures/a.jpg"), "another app");
        assert_eq!(Storage::from_json(&s.to_json()), s);
    }

    #[test]
    fn all_still_hides_what_no_app_may_see() {
        let t = home();
        let r = rules(
            t.path(),
            Storage {
                mode: Mode3::All,
                ..Default::default()
            },
        );
        let mut names = r.phone(10001);
        names.sort();
        assert_eq!(names, ["Documents", "Pictures", "Recordings"]);
        assert!(
            can_open(&r, 10001, "Phone/Recordings/Notes")
                && can_open(&r, 10001, "Phone/Documents/a.jpg")
        );
        for bad in [
            "Phone/.ssh/id",
            "Phone/keys",
            "Phone/keys/id",
            "Phone/Recordings/Calls",
            "Phone/Recordings/Calls/1.ogg",
            "Phone/work.pem",
            "Phone/Pictures/out/passwd",
        ] {
            assert!(!can_open(&r, 10001, bad), "{bad}");
        }
        assert!(matches!(
            r.find(10001, &path("Phone/Documents/a.jpg")),
            Some(Real::At { write: false, .. })
        ));
    }

    #[test]
    fn in_android_everything_is_in_folder_0() {
        let t = home();
        let mut s = Storage::default();
        s.share(t.path(), &t.path().join("Pictures"), false, "person")
            .unwrap();
        let r = Rules {
            in_android: true,
            ..rules(t.path(), s)
        };
        assert_eq!(r.find(10001, &[]), Some(Real::People));
        assert!(can_open(&r, 10001, "0/Phone/Pictures/a.jpg"));
        for bad in ["Phone/Pictures/a.jpg", "1", "10/Phone", "0/Phone/Documents"] {
            assert!(r.find(10001, &path(bad)).is_none(), "{bad}");
        }
    }

    #[test]
    fn a_folder_swapped_for_a_link_leads_nowhere() {
        let t = home();
        let mut s = Storage::default();
        s.share(t.path(), &t.path().join("Documents"), true, "person")
            .unwrap();
        let r = rules(t.path(), s);
        fs::remove_dir_all(t.path().join("Documents")).unwrap();
        symlink(t.path().join(".ssh"), t.path().join("Documents")).unwrap();
        assert!(
            !can_open(&r, 10001, "Phone/Documents") && !can_open(&r, 10001, "Phone/Documents/id")
        );
    }
}
