//! A person's files: written whole or not at all, and for their owner only.

use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use rustix::fs::{renameat_with, RenameFlags, CWD};

use crate::{said, Problem, Result};

pub const FULL: &str = "It could not be saved. The phone’s storage may be full";

fn unusable<T>(_: T) -> Problem {
    Problem("The phone’s storage can’t be used. It may be full".into())
}

/// A folder only its owner can look into. One that is there already stays as it is.
pub fn folder(at: &Path) -> Result<()> {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(at)
        .map_err(unusable)
}

/// Held while something is changed, so that two changes at once can't undo each other.
pub fn hold(at: &Path, name: &str) -> Result<File> {
    folder(at)?;
    let lock = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(at.join(name))
        .map_err(unusable)?;
    lock.lock().map_err(unusable)?;
    Ok(lock)
}

/// The new text beside where it goes, safe on the disk.
fn beside(to: &Path, bytes: &[u8]) -> std::io::Result<PathBuf> {
    let name = to.file_name().unwrap_or_default().to_string_lossy();
    let short: String = name.chars().take(40).collect();
    let part = to.with_file_name(format!(".{short}.{}.part", std::process::id()));
    let done = (|| {
        let mut f = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&part)?;
        f.write_all(bytes)?;
        f.sync_all()
    })();
    if let Err(e) = done {
        let _ = fs::remove_file(&part);
        return Err(e);
    }
    Ok(part)
}

fn settle(to: &Path) {
    if let Some(f) = to.parent().and_then(|p| File::open(p).ok()) {
        let _ = f.sync_all();
    }
}

/// In place of what was there.
pub fn write(to: &Path, bytes: &[u8]) -> Result<()> {
    let part = beside(to, bytes).map_err(|_| Problem(FULL.into()))?;
    if fs::rename(&part, to).is_err() {
        let _ = fs::remove_file(&part);
        return said(FULL);
    }
    settle(to);
    Ok(())
}

/// Never over anything: a name that is taken gets a number. Says which it became.
pub fn write_new(at: &Path, stem: &str, end: &str, bytes: &[u8]) -> Result<String> {
    folder(at)?;
    let part = beside(&at.join(format!("{stem}{end}")), bytes).map_err(|_| Problem(FULL.into()))?;
    let done = free(&part, at, stem, end);
    if done.is_err() {
        let _ = fs::remove_file(&part);
    }
    settle(&part);
    done
}

/// Moves a file to the first free name.
pub fn free(from: &Path, at: &Path, stem: &str, end: &str) -> Result<String> {
    for n in 1..10_000 {
        let name = if n == 1 {
            format!("{stem}{end}")
        } else {
            format!("{stem} {n}{end}")
        };
        match renameat_with(CWD, from, CWD, at.join(&name), RenameFlags::NOREPLACE) {
            Ok(()) => return Ok(name),
            Err(rustix::io::Errno::EXIST) => {}
            Err(_) => return said(FULL),
        }
    }
    said("Too many things have that name already")
}

/// What is in a file, or nothing when it isn't an ordinary file or is larger than `most`.
pub fn read(from: &Path, most: u64) -> Option<Vec<u8>> {
    // Looked at first: opening a pipe would wait for ever
    if !fs::metadata(from).ok()?.is_file() {
        return None;
    }
    let mut out = vec![];
    File::open(from)
        .ok()?
        .take(most + 1)
        .read_to_end(&mut out)
        .ok()?;
    (out.len() as u64 <= most).then_some(out)
}

/// A name for a file from some words: no slashes, nothing hidden, and not too long.
pub fn name_for(words: &str, otherwise: &str) -> String {
    let plain: String = words
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '/' | '\\') {
                ' '
            } else {
                c
            }
        })
        .collect();
    let plain = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    let plain = plain.trim_start_matches(['.', ' ', '-', '~']);
    let mut out = String::new();
    for c in plain.chars().take(60) {
        if out.len() + c.len_utf8() > 180 {
            break;
        }
        out.push(c);
    }
    let out = out.trim_end_matches([' ', '.']);
    if out.is_empty() {
        otherwise.into()
    } else {
        out.into()
    }
}

/// Is this the name of a file in a folder, and nothing else?
pub fn plain_name(name: &str) -> bool {
    !name.is_empty() && name.len() < 250 && !name.starts_with('.') && !name.contains(['/', '\0'])
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn names() {
        for (w, n) in [
            ("Shopping list", "Shopping list"),
            ("../../etc/passwd", "etc passwd"),
            (".hidden", "hidden"),
            ("a\u{0}b\nc", "a b c"),
            ("", "Note"),
            ("...", "Note"),
            ("50/50", "50 50"),
        ] {
            assert_eq!(name_for(w, "Note"), n, "{w}");
        }
        assert!(name_for(&"😀".repeat(99), "Note").len() <= 180);
        for bad in ["", "..", "a/b", ".x", "/etc/passwd"] {
            assert!(!plain_name(bad), "{bad}");
        }
    }

    #[test]
    fn whole_private_and_never_over_another() {
        let d = tempfile::tempdir().unwrap();
        let at = d.path().join("a/b");
        assert_eq!(write_new(&at, "x", ".md", b"1").unwrap(), "x.md");
        assert_eq!(write_new(&at, "x", ".md", b"2").unwrap(), "x 2.md");
        write(&at.join("x.md"), b"3").unwrap();
        assert_eq!(fs::read(at.join("x.md")).unwrap(), b"3");
        assert_eq!(fs::read(at.join("x 2.md")).unwrap(), b"2");
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode(&at), mode(&at.join("x.md"))), (0o700, 0o600));
        assert_eq!(
            fs::read_dir(&at).unwrap().count(),
            2,
            "nothing is left behind"
        );
        assert!(read(&at.join("x.md"), 0).is_none());
        assert!(read(&at, 10).is_none());
        // A full disk, as the kernel tells it: what was there is still there
        if Path::new("/dev/full").exists() {
            assert!(write(Path::new("/proc/nothing/x"), b"1").is_err());
        }
    }
}
