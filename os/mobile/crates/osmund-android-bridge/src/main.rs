//! osmund-android-bridge: listens for Android's apps, and gives each its own window process.

use osmund_android_bridge::window;
use osmund_android_sandbox::sys;
use std::io::{BufRead, BufReader, Result, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::process::{Command, Stdio};

const USAGE: &str = "Usage:
  osmund-android-bridge serve SOCKET USER    make SOCKET, and open a window for each app USER brings
  osmund-android-bridge window               show the app on the socket that is standard input
  osmund-android-bridge ask PID back|freeze|thaw|busy";

fn serve(path: &str, user: u32) -> Result<()> {
    let _ = std::fs::remove_file(path);
    let l = UnixListener::bind(path)?;
    // Nobody else can even knock
    std::fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
    if let Err(e) = std::os::unix::fs::chown(path, Some(user), Some(user)) {
        eprintln!("osmund-android-bridge: {path} stays ours: {e}");
    }
    let me = std::env::current_exe()?;
    for s in l.incoming() {
        let s = s?;
        // Android's own window service, not any app that finds the socket
        let who = sys::peer_user(&s)?;
        if who != user {
            eprintln!("osmund-android-bridge: refused user {who}");
            continue;
        }
        let mut child = Command::new(&me)
            .arg("window")
            .stdin(Stdio::from(OwnedFd::from(s)))
            .spawn()?;
        std::thread::spawn(move || child.wait());
    }
    Ok(())
}

fn ask(pid: &str, what: &str) -> Result<()> {
    let pid = pid.parse().map_err(|_| std::io::Error::other(USAGE))?;
    let mut s = UnixStream::connect(window::control(pid))?;
    s.write_all(format!("{what}\n").as_bytes())?;
    let mut line = String::new();
    BufReader::new(s).read_line(&mut line)?;
    print!("{line}");
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let r = match args[..] {
        ["serve", path, user] if user.parse::<u32>().is_ok() => {
            serve(path, user.parse().expect("just checked"))
        }
        ["window"] => std::io::stdin()
            .as_fd()
            .try_clone_to_owned()
            .and_then(|f| window::run(f.into())),
        ["ask", pid, what] => ask(pid, what),
        _ => {
            eprintln!("{USAGE}");
            std::process::exit(2);
        }
    };
    if let Err(e) = r {
        eprintln!("osmund-android-bridge: {e}");
        std::process::exit(1);
    }
}
