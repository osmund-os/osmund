//! Changes to the disk. Each is whole or not there, and a test can cut the power after any of them.

use std::fs::{self, DirBuilder, File, OpenOptions, Permissions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{symlink, DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use rustix::fs::{renameat_with, OFlags, RenameFlags, CWD};
use sha2::{Digest, Sha256};

/// Where a test may stop everything, as if the power went: after the nth change.
pub fn step() {
    #[cfg(debug_assertions)]
    {
        use std::sync::atomic::{AtomicU32, Ordering};
        static DONE: AtomicU32 = AtomicU32::new(0);
        let n = DONE.fetch_add(1, Ordering::SeqCst) + 1;
        if let Some(log) = std::env::var_os("OSMUND_UPDATE_STEPS") {
            let _ = fs::write(log, n.to_string());
        }
        if std::env::var("OSMUND_UPDATE_CUT").is_ok_and(|v| v == n.to_string()) {
            let me = rustix::process::getpid();
            let _ = rustix::process::kill_process(me, rustix::process::Signal::KILL);
        }
    }
}

pub fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

/// Copies and says what the copy's SHA-256 is.
pub fn pour(from: &mut impl Read, to: &mut impl Write) -> io::Result<(u64, String)> {
    let mut h = Sha256::new();
    let mut n = 0;
    let mut buf = vec![0; 1 << 17];
    loop {
        let got = match from.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        h.update(&buf[..got]);
        to.write_all(&buf[..got])?;
        n += got as u64;
    }
    Ok((n, hex(&h.finalize())))
}

pub fn hash(file: &Path) -> io::Result<String> {
    Ok(pour(&mut File::open(file)?, &mut io::sink())?.1)
}

/// The folder a name is in, on the disk: without this a new name can be gone after the power went.
pub fn settle(path: &Path) -> io::Result<()> {
    match path.parent() {
        Some(p) => File::open(p)?.sync_all(),
        None => Ok(()),
    }
}

/// Everything written to this disk so far is on it when this returns.
pub fn settle_all(at: &Path) -> io::Result<()> {
    rustix::fs::syncfs(File::open(at)?)?;
    step();
    Ok(())
}

pub fn folder(at: &Path, mode: u32) -> io::Result<()> {
    DirBuilder::new().recursive(true).mode(mode).create(at)
}

pub fn beside(path: &Path, what: &str) -> PathBuf {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    path.with_file_name(format!(".{name}.osmund-{what}"))
}

/// Whole, in place of what was there, and on the disk.
pub fn write(path: &Path, bytes: &[u8], mode: u32) -> io::Result<()> {
    let fresh = beside(path, "new");
    let _ = fs::remove_file(&fresh);
    let mut f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&fresh)?;
    f.write_all(bytes)?;
    f.set_permissions(Permissions::from_mode(mode))?;
    f.sync_all()?;
    step();
    fs::rename(&fresh, path)?;
    step();
    settle(path)
}

/// A link in place of a file, another link or nothing.
pub fn link(target: &Path, path: &Path) -> io::Result<()> {
    let fresh = beside(path, "new");
    let _ = fs::remove_file(&fresh);
    symlink(target, &fresh)?;
    step();
    fs::rename(&fresh, path)?;
    step();
    Ok(())
}

/// A link in place of a folder that has something in it: the two change names in one go.
pub fn link_for_folder(target: &Path, path: &Path) -> io::Result<()> {
    let old = beside(path, "old");
    if fs::symlink_metadata(&old).is_ok_and(|m| m.is_symlink()) {
        fs::remove_file(&old)?;
    }
    symlink(target, &old)?;
    step();
    renameat_with(CWD, &old, CWD, path, RenameFlags::EXCHANGE)?;
    step();
    settle(path)?;
    fs::remove_dir_all(&old)?;
    step();
    Ok(())
}

/// A file as it is, mode and all.
pub fn copy(from: &Path, to: &Path) -> io::Result<(u64, String)> {
    let mut src = File::open(from)?;
    let mode = src.metadata()?.permissions().mode() & 0o777;
    let _ = fs::remove_file(to);
    let mut dst = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(to)?;
    let done = pour(&mut src, &mut dst)?;
    dst.set_permissions(Permissions::from_mode(mode))?;
    step();
    Ok(done)
}

/// A small file that somebody else may write: never followed, never waited for, never more than `most`.
pub fn peek(path: &Path, most: u64) -> Option<Vec<u8>> {
    let flags = i32::try_from((OFlags::NOFOLLOW | OFlags::NONBLOCK).bits()).ok()?;
    let f = OpenOptions::new()
        .read(true)
        .custom_flags(flags)
        .open(path)
        .ok()?;
    if !f.metadata().ok()?.is_file() {
        return None;
    }
    let mut out = Vec::new();
    f.take(most).read_to_end(&mut out).ok()?;
    Some(out)
}
