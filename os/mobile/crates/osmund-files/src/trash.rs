//! What is in the Trash: seeing it, putting things back, and deleting for good. Flea puts things in;
//! its own way of looking inside needs a desktop service this phone doesn't have.

use std::fs::{self, DirBuilder, OpenOptions};
use std::io::Write;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use rustix::fs::{renameat_with, RenameFlags, CWD};

use crate::names;

/// One Trash: the user's own, or the one on a drive.
#[derive(Clone)]
pub struct Bin {
    pub at: PathBuf,
    /// Paths inside a drive's Trash start here
    pub top: PathBuf,
}

pub struct Gone {
    pub held: PathBuf,
    pub from: PathBuf,
    pub folder: bool,
    pub size: u64,
    /// When it was deleted, as written: 2026-12-31T22:14:00, in local time
    pub deleted: String,
}

pub fn bins(home: &Path, drives: impl IntoIterator<Item = PathBuf>) -> Vec<Bin> {
    let own = std::env::var_os("XDG_DATA_HOME")
        .map_or_else(|| home.join(".local/share"), PathBuf::from)
        .join("Trash");
    let uid = rustix::process::getuid().as_raw();
    let mut all = vec![Bin {
        at: own,
        top: "/".into(),
    }];
    all.extend(drives.into_iter().map(|top| Bin {
        at: top.join(format!(".Trash-{uid}")),
        top,
    }));
    all
}

fn note(bin: &Bin, name: &std::ffi::OsStr) -> PathBuf {
    let mut file = name.to_os_string();
    file.push(".trashinfo");
    bin.at.join("info").join(file)
}

/// Puts one thing in the Trash, for programs of ours that have no Flea. `when` is how it is written: see [`Gone`].
/// Says where it is held, which is what [`restore`] wants.
pub fn put(bin: &Bin, path: &Path, when: &str) -> Result<PathBuf, String> {
    let no = |_| "It can't be put in the Trash. It is still where it was".to_string();
    let name = path.file_name().ok_or("It has no name")?;
    let from = path.strip_prefix(&bin.top).unwrap_or(path);
    let from = if bin.top == Path::new("/") {
        path
    } else {
        from
    };
    fs::symlink_metadata(path).map_err(|_| "It is gone already".to_string())?;
    for part in ["files", "info"] {
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(bin.at.join(part))
            .map_err(no)?;
    }
    let text = format!(
        "[Trash Info]\nPath={}\nDeletionDate={when}\n",
        names::percent(from.as_os_str().as_bytes())
    );
    for n in 1..10_000 {
        let free = if n == 1 {
            name.to_os_string()
        } else {
            numbered(Path::new(name), n).into_os_string()
        };
        // The note first: whoever makes it has the name
        let made = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(note(bin, &free));
        let mut f = match made {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(no(e)),
        };
        let held = bin.at.join("files").join(&free);
        let done = f.write_all(text.as_bytes()).and_then(|()| {
            renameat_with(CWD, path, CWD, &held, RenameFlags::NOREPLACE).map_err(Into::into)
        });
        match done {
            Ok(()) => return Ok(held),
            Err(e) => {
                let _ = fs::remove_file(note(bin, &free));
                if e.kind() != std::io::ErrorKind::AlreadyExists {
                    return Err(no(e));
                }
            }
        }
    }
    Err("There are too many things with that name in the Trash".into())
}

/// Everything in the Trash, newest first.
pub fn list(bins: &[Bin]) -> Vec<Gone> {
    let mut out = Vec::new();
    for bin in bins {
        let Ok(all) = fs::read_dir(bin.at.join("files")) else {
            continue;
        };
        for e in all.flatten() {
            let Ok(m) = e.metadata() else { continue };
            let text = fs::read_to_string(note(bin, &e.file_name())).unwrap_or_default();
            let field = |key: &str| text.lines().find_map(|l| l.strip_prefix(key));
            let from = field("Path=")
                .map(|p| PathBuf::from(std::ffi::OsString::from_vec(names::unpercent(p))));
            out.push(Gone {
                held: e.path(),
                from: from.map_or_else(|| e.path(), |p| bin.top.join(p)),
                folder: m.is_dir(),
                size: m.len(),
                deleted: field("DeletionDate=").unwrap_or("").into(),
            });
        }
    }
    out.sort_by(|a, b| b.deleted.cmp(&a.deleted).then_with(|| a.held.cmp(&b.held)));
    out
}

/// How many things are in the Trash, without looking at each.
pub fn count(bins: &[Bin]) -> usize {
    bins.iter()
        .filter_map(|b| fs::read_dir(b.at.join("files")).ok())
        .map(Iterator::count)
        .sum()
}

/// The Trash something is in. Anything else is refused, so that nothing outside is ever deleted for good.
fn home_of<'a>(bins: &'a [Bin], held: &'a Path) -> Result<(&'a Bin, &'a std::ffi::OsStr), String> {
    let no = || "That isn't in the Trash".to_string();
    let name = held.file_name().ok_or_else(no)?;
    let bin = bins
        .iter()
        .find(|b| held.parent() == Some(b.at.join("files").as_path()))
        .ok_or_else(no)?;
    // The end of the path itself, not of what it was tidied to
    if !held.as_os_str().as_bytes().ends_with(name.as_bytes()) {
        return Err(no());
    }
    Ok((bin, name))
}

/// Puts one thing back where it was, under a new name if its own is taken. Says where it went.
pub fn restore(bins: &[Bin], held: &Path) -> Result<PathBuf, String> {
    let (bin, name) = home_of(bins, held)?;
    let text = fs::read_to_string(note(bin, name))
        .map_err(|_| "Where this came from isn't known. It stays in the Trash".to_string())?;
    let from = text
        .lines()
        .find_map(|l| l.strip_prefix("Path="))
        .ok_or("Where this came from isn't known. It stays in the Trash")?;
    let to = bin.top.join(PathBuf::from(std::ffi::OsString::from_vec(
        names::unpercent(from),
    )));
    let folder = to.parent().ok_or("It has nowhere to go back to")?;
    fs::create_dir_all(folder)
        .map_err(|_| "The folder it came from can't be made again".to_string())?;
    for n in 1..1000 {
        let free = if n == 1 { to.clone() } else { numbered(&to, n) };
        match renameat_with(CWD, held, CWD, &free, RenameFlags::NOREPLACE) {
            Ok(()) => {
                let _ = fs::remove_file(note(bin, name));
                return Ok(free);
            }
            Err(rustix::io::Errno::EXIST) => {}
            Err(rustix::io::Errno::XDEV) => {
                return Err("It came from a drive that isn't here now".into())
            }
            Err(_) => return Err("It can't be put back. It stays in the Trash".into()),
        }
    }
    Err("Too many things have that name already".into())
}

fn numbered(path: &Path, n: u32) -> PathBuf {
    let mut name = path.file_stem().unwrap_or_default().to_os_string();
    name.push(format!(" {n}"));
    if let Some(e) = path.extension() {
        name.push(".");
        name.push(e);
    }
    path.with_file_name(name)
}

/// Deletes one thing for good.
pub fn erase(bins: &[Bin], held: &Path) -> Result<(), String> {
    let (bin, name) = home_of(bins, held)?;
    let folder = fs::symlink_metadata(held).is_ok_and(|m| m.is_dir());
    let done = if folder {
        fs::remove_dir_all(held)
    } else {
        fs::remove_file(held)
    };
    match done {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!(
            "{} can't be deleted",
            names::shown(&name.to_string_lossy())
        )),
        _ => {
            let _ = fs::remove_file(note(bin, name));
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(bin: &Bin, name: &str, from: &str) -> PathBuf {
        fs::create_dir_all(bin.at.join("files")).unwrap();
        fs::create_dir_all(bin.at.join("info")).unwrap();
        fs::write(bin.at.join("files").join(name), "x").unwrap();
        let text = format!(
            "[Trash Info]\nPath={}\nDeletionDate=2026-12-31T10:00:00\n",
            names::percent(from.as_bytes())
        );
        fs::write(note(bin, name.as_ref()), text).unwrap();
        bin.at.join("files").join(name)
    }

    #[test]
    fn things_go_back_and_never_over_others() {
        let d = tempfile::tempdir().unwrap();
        let bin = Bin {
            at: d.path().join("Trash"),
            top: "/".into(),
        };
        let to = d.path().join("gone/a \"b\"\n.txt");
        let held = put(&bin, "a", to.to_str().unwrap());
        let bins = [bin];
        assert_eq!(list(&bins)[0].from, to);
        assert_eq!(restore(&bins, &held).unwrap(), to);
        let held = put(&bins[0], "a", to.to_str().unwrap());
        assert_eq!(
            restore(&bins, &held).unwrap(),
            d.path().join("gone/a \"b\"\n 2.txt")
        );
        assert_eq!(count(&bins), 0);
        assert!(!bins[0].at.join("info/a.trashinfo").exists());
    }

    #[test]
    fn what_is_put_in_comes_out_again() {
        let d = tempfile::tempdir().unwrap();
        let bins = [Bin {
            at: d.path().join("Trash"),
            top: "/".into(),
        }];
        let it = d.path().join("50% off \u{e9}.md");
        for n in 0..3 {
            fs::write(&it, n.to_string()).unwrap();
            super::put(&bins[0], &it, "2027-01-31T10:00:00").unwrap();
        }
        let all = list(&bins);
        assert_eq!((all.len(), &all[0].from), (3, &it));
        assert_eq!(all[0].deleted, "2027-01-31T10:00:00");
        for g in &all {
            restore(&bins, &g.held).unwrap();
        }
        assert_eq!(count(&bins), 0);
        assert!(super::put(&bins[0], &d.path().join("nothing"), "").is_err());
        assert_eq!(fs::read_dir(bins[0].at.join("info")).unwrap().count(), 0);
    }

    #[test]
    fn only_what_is_in_the_trash_is_deleted_for_good() {
        let d = tempfile::tempdir().unwrap();
        let bins = [Bin {
            at: d.path().join("Trash"),
            top: "/".into(),
        }];
        let held = put(&bins[0], "a", "/x/a");
        let safe = d.path().join("safe");
        fs::create_dir(&safe).unwrap();
        fs::write(safe.join("keep"), "x").unwrap();
        for bad in [
            safe.join("keep"),
            bins[0].at.join("files"),
            bins[0].at.join("files/.."),
            bins[0].at.join("files/../../safe"),
            bins[0].at.join("info/a.trashinfo"),
        ] {
            assert!(erase(&bins, &bad).is_err(), "{bad:?}");
        }
        // A link goes, what it leads to stays
        std::os::unix::fs::symlink(&safe, bins[0].at.join("files/link")).unwrap();
        erase(&bins, &bins[0].at.join("files/link")).unwrap();
        erase(&bins, &held).unwrap();
        assert!(safe.join("keep").exists());
        assert_eq!(count(&bins), 0);
    }
}
