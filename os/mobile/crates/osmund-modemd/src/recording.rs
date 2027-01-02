//! Keeps a recorded call in the user's own folder. A helper that runs as the user writes the file, so
//! this service, which is root, never touches anything in there.

use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};

use nix::unistd::{Uid, User};
use osmund_sound::voice::KEPT;

struct Helper {
    child: Child,
    to: Option<ChildStdin>,
}

impl Write for Helper {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        match &mut self.to {
            Some(to) => to.write(data),
            None => Err(io::ErrorKind::BrokenPipe.into()),
        }
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        self.to = None; // the end of its input: it finishes the file
        let _ = self.child.wait();
    }
}

/// The one person this phone was set up for
const OWNER: &str = "/var/lib/osmund/setup-user";

/// A new file for whoever asked, or for the phone's owner when that is root.
pub fn file_for(user: u32) -> io::Result<Box<dyn Write + Send>> {
    let user = if user == 0 {
        User::from_name(fs::read_to_string(OWNER).unwrap_or_default().trim())?
    } else {
        User::from_uid(Uid::from_raw(user))?
    };
    let user = user.ok_or_else(|| io::Error::other("Nobody to keep the recording for"))?;
    let mut child = Command::new(std::env::current_exe()?)
        .arg("keep-recording")
        .env_clear()
        .env("HOME", &user.dir)
        .env("PATH", "/usr/bin:/bin")
        .uid(user.uid.as_raw())
        .gid(user.gid.as_raw())
        .current_dir("/")
        .stdin(Stdio::piped())
        .spawn()?;
    let to = child.stdin.take();
    Ok(Box::new(Helper { child, to }))
}

/// The helper: writes what it is given to a new file under `home`.
pub fn keep(home: &Path, name: &str, mut from: impl Read) -> io::Result<()> {
    let folder = home.join("Recordings/Calls");
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&folder)?;
    let mut f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(folder.join(format!("{name}.wav")))?;
    let mut size = 0_u32;
    f.write_all(&header(0))?;
    let mut raw = vec![0; 64 * 1024];
    let mut noted = 0;
    loop {
        let n = from.read(&mut raw)?;
        f.write_all(&raw[..n])?;
        size = size.saturating_add(n as u32);
        // Every five seconds, so that a file cut short still plays
        if n == 0 || size - noted > 5 * KEPT.rate * KEPT.channels * 2 {
            note(&mut f, size)?;
            noted = size;
        }
        if n == 0 {
            return f.sync_all();
        }
    }
}

fn note(f: &mut File, size: u32) -> io::Result<()> {
    f.seek(SeekFrom::Start(0))?;
    f.write_all(&header(size))?;
    f.seek(SeekFrom::End(0)).map(|_| ())
}

/// The front of a WAV file with 16-bit sound.
fn header(size: u32) -> Vec<u8> {
    let frame = KEPT.channels as u16 * 2;
    let mut h = b"RIFF".to_vec();
    h.extend(size.saturating_add(36).to_le_bytes());
    h.extend(b"WAVEfmt ");
    h.extend(16_u32.to_le_bytes());
    h.extend(1_u16.to_le_bytes());
    h.extend((KEPT.channels as u16).to_le_bytes());
    h.extend(KEPT.rate.to_le_bytes());
    h.extend((KEPT.rate * u32::from(frame)).to_le_bytes());
    h.extend(frame.to_le_bytes());
    h.extend(16_u16.to_le_bytes());
    h.extend(b"data");
    h.extend(size.to_le_bytes());
    h
}

/// By the clock on the wall, and without the number: file names end up in all sorts of places.
pub fn name() -> String {
    let out = Command::new("date").arg("+Call %Y-%m-%d %H.%M.%S").output();
    let text = out.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
    text.ok()
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| format!("Call {}", crate::store::now()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn a_recording_is_a_private_file_that_plays() {
        let dir = tempfile::tempdir().unwrap();
        let sound = vec![7; 1_000_000];
        keep(dir.path(), "Call x", &sound[..]).unwrap();
        let folder = dir.path().join("Recordings/Calls");
        let raw = fs::read(folder.join("Call x.wav")).unwrap();
        assert_eq!(raw.len(), 1_000_044);
        assert_eq!(&raw[40..44], &1_000_000_u32.to_le_bytes());
        assert_eq!(&raw[4..8], &1_000_036_u32.to_le_bytes());
        assert_eq!(
            (mode(&folder), mode(&folder.join("Call x.wav"))),
            (0o700, 0o600)
        );
        assert!(keep(dir.path(), "Call x", &sound[..]).is_err()); // never over an old one
    }
}
