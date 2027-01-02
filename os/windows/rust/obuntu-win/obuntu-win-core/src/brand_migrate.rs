#![forbid(unsafe_code)]
//! One-time move from the old product name: folders are merged by copying, never by moving.
//!
//! The new folder always wins. An old file that differs is kept under `backup`, and the old folder
//! is left untouched, so it stays a complete fallback until the user agrees to remove it.

use std::fs;
use std::path::{Path, PathBuf};

/// Written into the new folder after a complete merge. Without it a second run would bring back
/// files the user has deleted since.
pub const MERGE_MARKER: &str = ".migrated-from-previous-name";

/// Parts of the per-user data folder that are programs, caches or live state. They are installed or
/// rebuilt, so copying them would only bring old versions back.
pub const STATE_SKIP: &[&str] = &[
    "bin", "linux-bin", "quickshell", "share", "cache", "tmp", "run", "runtime", "flea-ipc", "index",
];

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct MergeReport {
    pub copied: usize,
    pub identical: usize,
    /// Old files that differed from the new copy and were saved under the backup folder.
    pub kept_in_backup: usize,
    pub errors: Vec<String>,
    /// The merge had already been completed, or there was no old folder.
    pub nothing_to_do: bool,
}

/// Merges `old` into `new`. Safe to run again after being interrupted.
pub fn merge_folder(old: &Path, new: &Path, backup: &Path, skip: &[&str], dry_run: bool) -> MergeReport {
    let mut r = MergeReport::default();
    if !old.is_dir() || new.join(MERGE_MARKER).is_file() {
        r.nothing_to_do = true;
        return r;
    }
    walk(old, new, backup, skip, dry_run, &mut r);
    if r.errors.is_empty() && !dry_run {
        if let Err(e) = fs::create_dir_all(new).and_then(|()| fs::write(new.join(MERGE_MARKER), b"1\n")) {
            r.errors.push(format!("{}: {e}", new.display()));
        }
    }
    r
}

fn walk(old: &Path, new: &Path, backup: &Path, skip: &[&str], dry_run: bool, r: &mut MergeReport) {
    let entries = match fs::read_dir(old) {
        Ok(e) => e,
        Err(e) => return r.errors.push(format!("{}: {e}", old.display())),
    };
    for entry in entries {
        let entry = match entry {
            Ok(e) => e,
            Err(e) => {
                r.errors.push(format!("{}: {e}", old.display()));
                continue;
            }
        };
        let name = entry.file_name();
        if skip.iter().any(|s| name.to_string_lossy().eq_ignore_ascii_case(s)) {
            continue;
        }
        let (from, to, saved) = (entry.path(), new.join(&name), backup.join(&name));
        // `file_type` does not follow links, so a link or junction can never lead the copy elsewhere.
        match entry.file_type() {
            Ok(t) if t.is_dir() => walk(&from, &to, &saved, &[], dry_run, r),
            Ok(t) if t.is_file() => {
                if let Err(e) = merge_file(&from, &to, &saved, dry_run, r) {
                    r.errors.push(format!("{}: {e}", from.display()));
                }
            }
            Ok(_) => {}
            Err(e) => r.errors.push(format!("{}: {e}", from.display())),
        }
    }
}

fn merge_file(from: &Path, to: &Path, saved: &Path, dry_run: bool, r: &mut MergeReport) -> std::io::Result<()> {
    let taken = fs::symlink_metadata(to).is_ok();
    if taken && to.is_file() && same_content(from, to)? {
        r.identical += 1;
        return Ok(());
    }
    if !dry_run {
        copy_whole(from, if taken { saved } else { to })?;
    }
    if taken {
        r.kept_in_backup += 1;
    } else {
        r.copied += 1;
    }
    Ok(())
}

fn same_content(a: &Path, b: &Path) -> std::io::Result<bool> {
    if fs::metadata(a)?.len() != fs::metadata(b)?.len() {
        return Ok(false);
    }
    Ok(fs::read(a)? == fs::read(b)?)
}

/// Copies to a temporary name first, so an interruption never leaves half a file under the real one.
fn copy_whole(from: &Path, to: &Path) -> std::io::Result<()> {
    if let Some(dir) = to.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut tmp = to.as_os_str().to_owned();
    tmp.push(".migrating");
    let tmp = PathBuf::from(tmp);
    fs::copy(from, &tmp)?;
    fs::rename(&tmp, to)
}

/// The sign-in command with the old shell program replaced, or `None` if it is not our old shell.
///
/// Anything else in that setting belongs to someone else and must not be changed.
pub fn renamed_shell_command(current: &str, new_shell: &Path) -> Option<String> {
    let cur = current.trim();
    let (exe, rest) = match cur.strip_prefix('"') {
        Some(q) => q.split_once('"')?,
        None => cur.split_once(char::is_whitespace).unwrap_or((cur, "")),
    };
    let file = exe.rsplit(['\\', '/']).next()?;
    if !file.eq_ignore_ascii_case("obuntu-win-shell.exe") {
        return None;
    }
    Some(format!("\"{}\" {}", new_shell.display(), rest.trim()).trim_end().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(p: PathBuf, text: &str) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
    fn get(p: PathBuf) -> String {
        fs::read_to_string(p).unwrap()
    }
    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("osmund-migrate-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn merge_keeps_the_new_copy_backs_up_the_old_and_leaves_the_old_folder_whole() {
        let d = scratch("merge");
        let (old, new, bak) = (d.join("old"), d.join("new"), d.join("bak"));
        put(old.join("notes.md"), "old notes");
        put(old.join("same.json"), "{}");
        put(old.join("current/theme.json"), "old theme");
        put(old.join("voice/bin/keep.txt"), "nested bin is data");
        put(old.join("Bin/tool.exe"), "old program");
        put(new.join("same.json"), "{}");
        put(new.join("current/theme.json"), "new theme");

        let dry = merge_folder(&old, &new, &bak, STATE_SKIP, true);
        assert_eq!((dry.copied, dry.identical, dry.kept_in_backup), (2, 1, 1));
        assert!(!new.join("notes.md").exists() && !bak.exists());

        let r = merge_folder(&old, &new, &bak, STATE_SKIP, false);
        assert_eq!((r.copied, r.identical, r.kept_in_backup, r.errors.len()), (2, 1, 1, 0));
        assert_eq!(get(new.join("notes.md")), "old notes");
        assert_eq!(get(new.join("current/theme.json")), "new theme");
        assert_eq!(get(bak.join("current/theme.json")), "old theme");
        assert_eq!(get(new.join("voice/bin/keep.txt")), "nested bin is data");
        assert!(!new.join("Bin").exists() && !new.join("bin").exists());
        assert_eq!(get(old.join("notes.md")), "old notes");

        // Deleted since: a later run must not bring it back.
        fs::remove_file(new.join("notes.md")).unwrap();
        assert!(merge_folder(&old, &new, &bak, STATE_SKIP, false).nothing_to_do);
        assert!(!new.join("notes.md").exists());
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn an_interrupted_or_failed_merge_is_finished_by_the_next_run() {
        let d = scratch("again");
        let (old, new, bak) = (d.join("old"), d.join("new"), d.join("bak"));
        put(old.join("a/one.txt"), "1");
        put(old.join("b.txt"), "2");
        // A file where a folder is needed makes part of the copy fail.
        put(new.join("a"), "in the way");
        let r = merge_folder(&old, &new, &bak, &[], false);
        assert_eq!((r.copied, r.errors.len()), (1, 1));
        assert!(!new.join(MERGE_MARKER).exists());
        fs::remove_file(new.join("a")).unwrap();
        // Left over from a copy that was cut off.
        put(new.join("a/one.txt.migrating"), "half");
        let r = merge_folder(&old, &new, &bak, &[], false);
        assert_eq!((r.copied, r.identical, r.errors.len()), (1, 1, 0));
        assert_eq!(get(new.join("a/one.txt")), "1");
        assert!(!new.join("a/one.txt.migrating").exists());
        fs::remove_dir_all(d).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn links_are_not_followed() {
        let d = scratch("links");
        put(d.join("outside/secret.txt"), "x");
        fs::create_dir_all(d.join("old")).unwrap();
        std::os::unix::fs::symlink(d.join("outside"), d.join("old/link")).unwrap();
        let r = merge_folder(&d.join("old"), &d.join("new"), &d.join("bak"), &[], false);
        assert_eq!((r.copied, r.errors.len()), (0, 0));
        assert!(!d.join("new/link").exists());
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn only_our_own_sign_in_shell_is_renamed() {
        let new = Path::new(r"C:\Users\J\AppData\Local\OSmund\bin\osmund-win-shell.exe");
        let want = r#""C:\Users\J\AppData\Local\OSmund\bin\osmund-win-shell.exe" --supervisor"#;
        for old in [
            r#""C:\Users\J\AppData\Local\OSmund\bin\obuntu-win-shell.exe" --supervisor"#,
            r#"C:\Obuntu\bin\OBUNTU-WIN-SHELL.EXE --supervisor"#,
        ] {
            assert_eq!(renamed_shell_command(old, new).as_deref(), Some(want));
        }
        for other in ["explorer.exe", "", want, r#""C:\Kiosk\app.exe" obuntu-win-shell.exe"#, r#""unclosed"#] {
            assert_eq!(renamed_shell_command(other, new), None, "{other}");
        }
    }
}
