//! App files that land in Downloads, told when they are whole. The phone's screen then offers to look at one.
//! Nothing is opened here, and it sleeps until the kernel says something changed.

use std::collections::HashMap;
use std::io::Write;
use std::mem::MaybeUninit;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use rustix::fs::inotify;
use serde_json::json;

use crate::{names, places::Places};

const ENDS: [&str; 4] = ["apk", "apks", "xapk", "apkm"];

/// Each file as it was when it was last told.
#[derive(Default)]
pub struct Told(HashMap<PathBuf, (u64, Option<SystemTime>)>);

impl Told {
    /// One line of JSON, or nothing when it is no app file, still empty, or told already. A browser makes an
    /// empty file under the real name first, and puts the whole one in its place at the end.
    pub fn look(&mut self, folder: &Path, name: &Path) -> Option<String> {
        let end = name.extension()?.to_str()?.to_ascii_lowercase();
        let path = folder.join(name);
        let about = path.symlink_metadata().ok()?;
        if !ENDS.contains(&end.as_str()) || !about.is_file() || about.len() == 0 {
            return None;
        }
        let now = (about.len(), about.modified().ok());
        if self.0.insert(path.clone(), now) == Some(now) {
            return None;
        }
        let path = names::tell(&path);
        Some(json!({ "path": path, "name": names::shown(names::last(&path)) }).to_string())
    }
}

pub fn run() -> Result<(), String> {
    let places = Places::here();
    let folder = places
        .folders()
        .into_iter()
        .find(|p| p.id == "downloads")
        .ok_or("no Downloads")?
        .path;
    let wrong = |e: rustix::io::Errno| e.to_string();
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let notes = inotify::init(inotify::CreateFlags::CLOEXEC).map_err(wrong)?;
    let when = inotify::WatchFlags::CLOSE_WRITE | inotify::WatchFlags::MOVED_TO;
    inotify::add_watch(&notes, &folder, when).map_err(wrong)?;
    let mut space = [const { MaybeUninit::uninit() }; 8192];
    let mut reader = inotify::Reader::new(&notes, &mut space);
    let mut told = Told::default();
    loop {
        let name = match reader.next() {
            Ok(event) => event.file_name().map(|n| names_of(n.to_bytes())),
            Err(rustix::io::Errno::INTR) => continue,
            Err(e) => return Err(wrong(e)),
        };
        if let Some(line) = name.and_then(|n| told.look(&folder, &n)) {
            // Nobody listens any more: the screen is gone
            writeln!(std::io::stdout(), "{line}").map_err(|e| e.to_string())?;
        }
    }
}

fn names_of(raw: &[u8]) -> PathBuf {
    use std::os::unix::ffi::OsStrExt;
    PathBuf::from(std::ffi::OsStr::from_bytes(raw))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_whole_app_files_and_only_once() {
        let dir = tempfile::tempdir().unwrap();
        let mut told = Told::default();
        let mut look = |name: &str| told.look(dir.path(), Path::new(name));
        let put = |name: &str, text: &str| std::fs::write(dir.path().join(name), text).unwrap();
        put("a.apk", "");
        assert_eq!(look("a.apk"), None, "a browser's empty place holder");
        put("a.apk", "whole");
        assert!(look("a.apk").unwrap().contains("a.apk"));
        assert_eq!(look("a.apk"), None, "told once");
        put("b.XAPK", "x");
        assert!(look("b.XAPK").is_some());
        put("photo.jpg", "x");
        put("a.apk.part", "x");
        assert_eq!(
            (look("photo.jpg"), look("a.apk.part"), look("gone.apk")),
            (None, None, None)
        );
        std::os::unix::fs::symlink("/etc/hostname", dir.path().join("link.apk")).unwrap();
        assert_eq!(look("link.apk"), None, "a link is not a download");
    }
}
