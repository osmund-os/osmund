//! A note on disk while something risky runs. If the phone hangs in there, the next start finds the note
//! and leaves that part off until a person has looked.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

fn path(root: &Path, name: &str) -> PathBuf {
    root.join("var/lib/osmund-sound").join(name)
}

fn sync(path: &Path) -> io::Result<()> {
    File::open(path.parent().unwrap_or(path))?.sync_all()
}

pub fn begin(root: &Path, name: &str, retry: bool) -> io::Result<()> {
    let path = path(root, name);
    if path.exists() && !retry {
        return Err(io::Error::other(format!(
            "the last start never finished; look at the log of that boot, then start once with --retry ({name})"
        )));
    }
    fs::create_dir_all(path.parent().unwrap_or(root))?;
    let mut f = File::create(&path)?;
    writeln!(f, "started")?;
    f.sync_all()?;
    sync(&path)
}

pub fn end(root: &Path, name: &str) -> io::Result<()> {
    let path = path(root, name);
    match fs::remove_file(&path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => sync(&path),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unfinished_start_is_not_repeated() {
        let dir = tempfile::tempdir().unwrap();
        begin(dir.path(), "x", false).unwrap();
        assert!(begin(dir.path(), "x", false).is_err());
        begin(dir.path(), "x", true).unwrap();
        end(dir.path(), "x").unwrap();
        end(dir.path(), "x").unwrap();
        begin(dir.path(), "x", false).unwrap();
    }
}
