//! Keeps the shell running, and changes it for another without closing the session.
//!
//! The compositor starts `osmund-update shell`, which starts the shell. Asked to change it, it starts the new shell
//! first. That one begins locked, over the whole screen, and only when its lock screen is on the glass does the old
//! one go. So there is never a moment without a lock screen, no app is closed, and a new shell that doesn't come up
//! is never seen: the old one is still there. When the shell ends by itself this ends too, and the compositor
//! with it, as always.
//!
//! No compositor we use says which windows of a shell are on the glass, so this looks: the new lock screen has four
//! small squares in a corner, in colours made up for this one change, and they have to be in a picture of the screen.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

use rustix::process::{kill_process_group, Pid, Signal};
use serde_json::{json, Value};

use crate::place::Places;
use crate::{said, Problem, Result};

const SCREENS: &str = "usr/share/osmund/mobile/quickshell";
const PROGRAM: &str = "usr/local/bin/osmund-shell";

enum Event {
    /// A shell ended
    Gone(u32),
    Asked(UnixStream),
}

fn runtime() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR").map_or_else(|| "/run/osmund-phone".into(), PathBuf::from)
}

fn socket(dir: &Path) -> PathBuf {
    dir.join("shell-keeper.sock")
}

/// The shell of the version in use, by its real name: what runs must not change under it when `now` does.
fn start(p: &Places, tell: &Sender<Event>, mark: Option<&Mark>) -> Result<Running> {
    let program = std::env::var_os("OSMUND_SHELL").map_or_else(
        || fs::canonicalize(p.at(PROGRAM)).unwrap_or_else(|_| "osmund-shell".into()),
        PathBuf::from,
    );
    let screens_dir = fs::canonicalize(p.at(SCREENS))
        .map_err(|_| Problem("The phone's screens are missing".into()))?;
    let unified = screens_dir.join("shell.qml");
    let page = if unified.exists() {
        unified
    } else {
        screens_dir.join("phone-session.qml")
    };
    let mut child: Child = Command::new(&program)
        .arg("--enable-processes")
        .arg("-p")
        .arg(&page)
        .env("OSMUND_FORM", "phone")
        .env("OSMUND_SHELL_MARK", mark.map_or("", |m| m.told.as_str()))
        // A group of its own, so that what it started goes with it. Apps are the compositor's, and stay
        .process_group(0)
        .spawn()
        .map_err(|e| Problem(format!("The shell can't be started ({e})")))?;
    let (pid, tell) = (child.id(), tell.clone());
    thread::spawn(move || {
        let _ = child.wait();
        let _ = tell.send(Event::Gone(pid));
    });
    Ok(Running { pid, program, page })
}

struct Running {
    pid: u32,
    program: PathBuf,
    page: PathBuf,
}

fn end(pid: u32, how: Signal) {
    if let Some(g) = i32::try_from(pid).ok().and_then(Pid::from_raw) {
        let _ = kill_process_group(g, how);
    }
}

/// Four colours that are on no screen by chance: what the new shell is told, and what to look for.
struct Mark {
    told: String,
    colours: [[u8; 3]; 4],
}

impl Mark {
    fn new() -> Result<Self> {
        let mut raw = [0; 12];
        fs::File::open("/dev/urandom")?.read_exact(&mut raw)?;
        let mut colours = [[0; 3]; 4];
        for (n, c) in colours.iter_mut().enumerate() {
            c.copy_from_slice(&raw[n * 3..n * 3 + 3]);
            // Never the same as its neighbour
            c[0] = (c[0] & 0x7f) | if n % 2 == 0 { 0x80 } else { 0 };
        }
        Ok(Self {
            told: crate::disk::hex(colours.as_flattened()),
            colours,
        })
    }

    /// In this picture: some of the first, then some of the second, and so on, in one row. `grim` gives a PPM.
    fn is_in(&self, ppm: &[u8]) -> Option<bool> {
        let (wide, at) = header(ppm)?;
        let points = ppm.get(at..)?.as_chunks::<3>().0;
        Some(points.chunks(wide).any(|row| {
            let mut from = 0;
            while let Some(n) = row[from..].iter().position(|p| *p == self.colours[0]) {
                from += n;
                let mut x = from;
                let all = self.colours.iter().all(|c| {
                    let run = row[x..].iter().take_while(|p| *p == c).count();
                    x += run;
                    run > 0
                });
                if all {
                    return true;
                }
                from += 1;
            }
            false
        }))
    }
}

/// How wide a PPM is, and where its points begin.
fn header(ppm: &[u8]) -> Option<(usize, usize)> {
    let mut at = 0;
    let mut words = Vec::new();
    while words.len() < 4 {
        let n = ppm[at..]
            .iter()
            .take(20)
            .position(u8::is_ascii_whitespace)?;
        words.push(std::str::from_utf8(&ppm[at..at + n]).ok()?);
        at += n + 1;
    }
    (words[0] == "P6" && words[3] == "255").then_some(())?;
    Some((words[1].parse().ok().filter(|w| *w > 0)?, at))
}

fn picture() -> Option<Vec<u8>> {
    let out = Command::new("grim")
        .args(["-t", "ppm", "-"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    (out.status.success() && header(&out.stdout).is_some()).then_some(out.stdout)
}

struct Keeper<'a> {
    p: &'a Places,
    tell: Sender<Event>,
    hear: Receiver<Event>,
    shell: Running,
    patience: Duration,
}

impl Keeper<'_> {
    fn change(&mut self) -> Result<()> {
        if picture().is_none() {
            return said("The screen can't be changed while it is in use");
        }
        let mark = Mark::new()?;
        let fresh = start(self.p, &self.tell, Some(&mark))?;
        let until = Instant::now() + self.patience;
        // Seen twice: it stays there, and did not stop after its first picture
        let mut seen = 0;
        while seen < 2 {
            match self.hear.recv_timeout(Duration::from_millis(150)) {
                Ok(Event::Gone(pid)) if pid == fresh.pid => return said("the new shell stopped"),
                Ok(Event::Gone(pid)) if pid == self.shell.pid => {
                    // The old one went by itself, and there may be no lock screen now
                    end(fresh.pid, Signal::KILL);
                    // So that whoever waits for this one hears it too, and ends the session
                    let _ = self.tell.send(Event::Gone(pid));
                    return said("the shell ended by itself");
                }
                Ok(Event::Asked(s)) => answer(s, &json!({"ok": false, "error": "busy"})),
                _ => {}
            }
            if picture().and_then(|p| mark.is_in(&p)) == Some(true) {
                seen += 1;
            } else {
                seen = 0;
            }
            if Instant::now() > until {
                end(fresh.pid, Signal::KILL);
                self.gone(fresh.pid, Duration::from_secs(5));
                return said("the new lock screen did not appear");
            }
        }
        let old = std::mem::replace(&mut self.shell, fresh);
        end(old.pid, Signal::TERM);
        self.gone(old.pid, Duration::from_secs(2));
        // What it started may not have listened
        end(old.pid, Signal::KILL);
        // The squares can go. If this isn't heard they go by themselves
        let _ = Command::new(&self.shell.program)
            .arg("-p")
            .arg(&self.shell.page)
            .args(["ipc", "call", "keeper", "seen"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .and_then(|mut c| c.wait());
        Ok(())
    }

    /// Waits until this one has ended.
    fn gone(&self, pid: u32, most: Duration) {
        let until = Instant::now() + most;
        while let Some(left) = until.checked_duration_since(Instant::now()) {
            match self.hear.recv_timeout(left) {
                Ok(Event::Gone(p)) if p == pid => return,
                Ok(Event::Gone(p)) if p == self.shell.pid => {
                    // Not to be missed
                    let _ = self.tell.send(Event::Gone(p));
                    return;
                }
                Ok(Event::Asked(s)) => answer(s, &json!({"ok": false, "error": "busy"})),
                Ok(Event::Gone(_)) => {}
                Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => return,
            }
        }
    }
}

fn answer(mut s: UnixStream, what: &Value) {
    let _ = writeln!(s, "{what}");
}

/// For the compositor: returns when the shell has ended by itself.
pub fn keep(p: &Places) -> Result<()> {
    let at = socket(&runtime());
    let _ = fs::remove_file(&at);
    let door = UnixListener::bind(&at)?;
    fs::set_permissions(&at, fs::Permissions::from_mode(0o600))?;
    let (tell, hear) = channel();
    let knock = tell.clone();
    thread::spawn(move || {
        for s in door.incoming().flatten() {
            let _ = knock.send(Event::Asked(s));
        }
    });
    let shell = start(p, &tell, None)?;
    let patience = std::env::var("OSMUND_SHELL_PATIENCE")
        .ok()
        .and_then(|s| s.parse().ok());
    let mut k = Keeper {
        p,
        tell,
        hear,
        shell,
        patience: Duration::from_secs(patience.unwrap_or(60)),
    };
    while let Ok(e) = k.hear.recv() {
        match e {
            Event::Gone(pid) if pid == k.shell.pid => break,
            Event::Gone(_) => {}
            Event::Asked(s) => {
                let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
                let mut line = String::new();
                let _ = BufReader::new((&s).take(1000)).read_line(&mut line);
                let reply = match line.trim() {
                    "change" => match k.change() {
                        Ok(()) => json!({"ok": true}),
                        Err(e) => json!({"ok": false, "error": e.to_string()}),
                    },
                    "how" => json!({"ok": true}),
                    "can" => json!({"ok": picture().is_some()}),
                    _ => json!({"ok": false, "error": "That is not something this does"}),
                };
                answer(s, &reply);
            }
        }
    }
    end(k.shell.pid, Signal::KILL);
    let _ = fs::remove_file(&at);
    Ok(())
}

fn ask_in(dir: &Path, what: &str, wait: Duration) -> Result<Value> {
    let none = |_| Problem("The phone's screen does not answer".into());
    let mut s = UnixStream::connect(socket(dir)).map_err(none)?;
    s.set_read_timeout(Some(wait)).map_err(none)?;
    writeln!(s, "{what}").map_err(none)?;
    let mut text = String::new();
    let _ = BufReader::new(s.take(4000)).read_line(&mut text);
    serde_json::from_str(&text).map_err(|_| Problem("The phone's screen does not answer".into()))
}

pub fn up(p: &Places) -> bool {
    ask_in(&p.phone(), "how", Duration::from_secs(5)).is_ok_and(|v| v["ok"] == true)
}

/// Whether the shell can be changed with the session open.
pub fn can(p: &Places) -> bool {
    ask_in(&p.phone(), "can", Duration::from_secs(10)).is_ok_and(|v| v["ok"] == true)
}

pub fn change(p: &Places) -> Result<()> {
    changed(&ask_in(&p.phone(), "change", Duration::from_secs(150))?)
}

/// The same for the person's own programs, such as a backup that put settings back.
pub fn change_mine() -> Result<()> {
    changed(&ask_in(&runtime(), "change", Duration::from_secs(150))?)
}

fn changed(v: &Value) -> Result<()> {
    if v["ok"] == true {
        return Ok(());
    }
    let words: String = v["error"]
        .as_str()
        .unwrap_or("it did not work")
        .chars()
        .filter(|c| !c.is_control())
        .take(200)
        .collect();
    said(words)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mark_is_found_in_a_picture() {
        let m = Mark::new().unwrap();
        let mut ppm = b"P6\n40 3\n255\n".to_vec();
        let at = ppm.len();
        ppm.resize(at + 40 * 3 * 3, 9);
        assert_eq!(m.is_in(&ppm), Some(false));
        for (n, c) in m.colours.iter().enumerate() {
            for x in 0..3 {
                let p = at + (40 + 5 + n * 3 + x) * 3;
                ppm[p..p + 3].copy_from_slice(c);
            }
        }
        assert_eq!(m.is_in(&ppm), Some(true));
        let p = at + (40 + 5 + 9) * 3;
        ppm[p..p + 9].fill(1);
        assert_eq!(m.is_in(&ppm), Some(false), "three of four");
        assert_eq!(m.is_in(b"P6\n"), None);
        assert_eq!(m.is_in(b""), None);
    }
}
