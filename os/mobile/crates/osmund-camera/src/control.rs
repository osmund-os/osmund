//! How the camera app speaks to the running camera: a socket only this user can reach. The
//! phone's shell can start a program and read it, but not write to it later.

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::time::Duration;

fn socket(folder: &Path) -> PathBuf {
    folder.join("control")
}

/// Removes the socket when the camera closes.
pub struct Control(PathBuf);

impl Drop for Control {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Takes commands, one a line, and passes them on.
pub fn listen(folder: &Path, to: Sender<String>) -> Result<Control, String> {
    let path = socket(folder);
    let bad = |e: std::io::Error| format!("{}: {e}", path.display());
    std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o700)).map_err(bad)?;
    if UnixStream::connect(&path).is_ok() {
        return Err("The camera is already open".to_owned());
    }
    // Left by a camera that was cut off
    let _ = std::fs::remove_file(&path);
    let door = UnixListener::bind(&path).map_err(bad)?;
    std::thread::spawn(move || {
        for caller in door.incoming().flatten() {
            let _ = caller.set_read_timeout(Some(Duration::from_secs(1)));
            for line in BufReader::new(caller.take(4096))
                .lines()
                .map_while(Result::ok)
            {
                if to.send(line).is_err() {
                    return;
                }
            }
        }
    });
    Ok(Control(path))
}

pub fn tell(folder: &Path, command: &str) -> Result<(), String> {
    UnixStream::connect(socket(folder))
        .and_then(|mut s| writeln!(s, "{command}"))
        .map_err(|_| "The camera isn't open".to_owned())
}
