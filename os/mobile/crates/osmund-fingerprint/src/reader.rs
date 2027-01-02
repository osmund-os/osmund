//! The service behind "finger". It watches the touchscreen, lights the sensor while a finger is on it, and
//! passes both on to Google's service through fp-bridge.
//!
//! It answers only root and the phone's owner, and one of them at a time. Fingers are changed only with the
//! owner's PIN, checked by Ubuntu's own checker. A match only says "this is the owner's finger": the lock
//! screen decides what that opens.
use crate::{fail, say, Result};
use rustix::event::{poll, PollFd, PollFlags};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::os::fd::AsFd;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// The touchscreen driver's name for the screen
const TOUCHSCREEN: &str = "s6sy761";
const PANEL: (i32, i32) = (1440, 3120);
/// How long to wait for a finger. Then the lock screen may ask again.
const PATIENCE: Duration = Duration::from_secs(60);
/// The circle is on the glass two frames after the command, 17 ms at 120 Hz, and must not flicker.
const LIGHT_SETTLES: Duration = Duration::from_millis(50);
/// The panel puts the light out by itself after 3 s, unless told again.
const LIGHT_AGAIN: Duration = Duration::from_secs(2);
/// It is far brighter than the screen: a finger that just stays there gets no more of it.
const LIGHT_LONGEST: Duration = Duration::from_secs(8);
const AFTER_WRONG_PIN: Duration = Duration::from_secs(2);
const TOUCH_GOOD: &str = "1";

pub fn light_file() -> Option<PathBuf> {
    fs::read_dir("/sys/class/backlight")
        .ok()?
        .flatten()
        .map(|e| e.path().join("local_hbm_mode"))
        .find(|f| f.exists())
}

/// The panel driver refuses the light until this is set. It also refuses on a dark screen, and below 120 Hz.
fn allow_light() -> Result<PathBuf> {
    fs::write(
        "/sys/module/panel_samsung_s6e3hc3/parameters/allow_lhbm",
        "1",
    )?;
    match light_file() {
        Some(f) => Ok(f),
        None => fail("the panel's driver has no light for the sensor"),
    }
}

pub fn light_test() -> Result<()> {
    let light = allow_light()?;
    fs::write(&light, "1")
        .map_err(|e| format!("the panel refused ({e}): is the screen on, at 120 Hz?"))?;
    std::thread::sleep(Duration::from_secs(1));
    fs::write(&light, "0")?;
    Ok(())
}

/// Text lines from a socket.
struct Lines {
    from: UnixStream,
    buf: Vec<u8>,
}

impl Lines {
    fn new(from: UnixStream) -> Lines {
        Lines {
            from,
            buf: Vec::new(),
        }
    }
    fn take(&mut self) -> Option<String> {
        let end = self.buf.iter().position(|b| *b == b'\n')?;
        let line = String::from_utf8_lossy(&self.buf[..end]).into_owned();
        self.buf.drain(..=end);
        Some(line)
    }
    fn fill(&mut self) -> Result<()> {
        let mut b = [0; 1024];
        match self.from.read(&mut b)? {
            0 => fail("the other side has gone"),
            n => {
                self.buf.extend_from_slice(&b[..n]);
                Ok(())
            }
        }
    }
    fn next(&mut self, longest: Duration) -> Result<String> {
        let end = Instant::now() + longest;
        loop {
            if let Some(line) = self.take() {
                return Ok(line);
            }
            let left = end.saturating_duration_since(Instant::now());
            if !readable(&[&self.from], left)?[0] {
                return fail("no answer in time");
            }
            self.fill()?;
        }
    }
    fn send(&mut self, line: &str) -> Result<()> {
        Ok(self.from.write_all(format!("{line}\n").as_bytes())?)
    }
}

/// Which of these have something to read, or have closed.
fn readable(from: &[&dyn AsFd], longest: Duration) -> Result<Vec<bool>> {
    let mut fds: Vec<PollFd> = from.iter().map(|f| PollFd::new(f, PollFlags::IN)).collect();
    let time = rustix::event::Timespec {
        tv_sec: longest.as_secs() as i64,
        tv_nsec: longest.subsec_nanos().into(),
    };
    match poll(&mut fds, Some(&time)) {
        Ok(_) | Err(rustix::io::Errno::INTR) => {
            Ok(fds.iter().map(|f| !f.revents().is_empty()).collect())
        }
        Err(e) => Err(e.into()),
    }
}

/// Fingers on the glass, from the kernel's multi-touch events.
#[derive(Default)]
pub struct Touches {
    slot: usize,
    fingers: [Option<(i32, i32)>; 10],
    last: [(i32, i32); 10],
}

impl Touches {
    /// One event: 16 bytes of time, then kind, code and value.
    pub fn event(&mut self, b: &[u8; 24]) {
        const ABSOLUTE: u16 = 3;
        let (kind, code) = (
            u16::from_le_bytes([b[16], b[17]]),
            u16::from_le_bytes([b[18], b[19]]),
        );
        let value = i32::from_le_bytes([b[20], b[21], b[22], b[23]]);
        if kind != ABSOLUTE {
            return;
        }
        match code {
            0x2f => self.slot = usize::try_from(value).unwrap_or(usize::MAX),
            _ if self.slot >= self.fingers.len() => {}
            // A finger's place may come before its number, and is only sent when it changes
            0x35 => self.last[self.slot].0 = value,
            0x36 => self.last[self.slot].1 = value,
            0x39 if value < 0 => self.fingers[self.slot] = None,
            0x39 => self.fingers[self.slot] = Some(self.last[self.slot]),
            _ => {}
        }
        if let Some(f) = self.fingers.get_mut(self.slot).and_then(Option::as_mut) {
            *f = self.last[self.slot];
        }
    }
    /// A finger on the sensor, with a little room around it.
    pub fn on(&self, [x, y, r]: [i32; 3]) -> Option<(i32, i32)> {
        let room = i64::from(r) * 5 / 4;
        self.fingers.iter().flatten().copied().find(|(a, b)| {
            let (dx, dy) = (i64::from(a - x), i64::from(b - y));
            dx * dx + dy * dy <= room * room
        })
    }
}

pub struct Reader {
    pub socket: PathBuf,
    pub bridge: PathBuf,
    pub owner_file: PathBuf,
    pub touchscreen: PathBuf,
    pub light: PathBuf,
    pub pin_checker: PathBuf,
}

/// The conversation with fp-bridge that all questions share.
struct Bridge {
    lines: Lines,
    sensor: [i32; 3],
}

/// One finger's stay on the sensor.
struct Lit {
    at: (i32, i32),
    since: Instant,
    told: Instant,
    on: bool,
}

impl Reader {
    pub fn real() -> Result<Reader> {
        let screen = fs::read_dir("/sys/class/input")?.flatten().find(|e| {
            fs::read_to_string(e.path().join("device/name")).is_ok_and(|n| n.trim() == TOUCHSCREEN)
                && e.file_name().to_string_lossy().starts_with("event")
        });
        let Some(screen) = screen else {
            return fail("there is no touchscreen");
        };
        let paths =
            osmund_core::OsPaths::resolve(osmund_core::OsKind::Linux, "/root", None, None, None);
        Ok(Reader {
            socket: paths.fingerprint_socket(),
            bridge: paths.fingerprint_bridge_socket(),
            owner_file: paths.fingerprint_owner_file(),
            touchscreen: Path::new("/dev/input").join(screen.file_name()),
            light: allow_light()?,
            pin_checker: "/usr/sbin/unix_chkpwd".into(),
        })
    }

    pub fn serve(&self) -> Result<()> {
        // Google's service needs a few seconds before the bridge is there
        let mut tries = 0;
        let mut lines = loop {
            match UnixStream::connect(&self.bridge) {
                Ok(s) => break Lines::new(s),
                Err(e) if tries == 60 => {
                    return fail(format!("the fingerprint service is not there: {e}"))
                }
                Err(_) => std::thread::sleep(Duration::from_secs(1)),
            }
            tries += 1;
        };
        let place: Vec<i32> = lines
            .next(Duration::from_secs(5))?
            .split(' ')
            .filter_map(|n| n.parse().ok())
            .collect();
        let Ok(sensor) = <[i32; 3]>::try_from(place) else {
            return fail("the sensor has no place");
        };
        let mut bridge = Bridge { lines, sensor };

        let _ = fs::remove_file(&self.socket);
        let door = UnixListener::bind(&self.socket)?;
        // Who is asking is checked for every question
        fs::set_permissions(&self.socket, fs::Permissions::from_mode(0o666))?;
        say("the reader is ready");
        for asker in door.incoming() {
            let mut asker = Lines::new(asker?);
            let answer = self.answer(&mut asker, &mut bridge);
            self.dark();
            let line = answer.unwrap_or_else(|e| {
                say(&e);
                format!("error {e}")
            });
            let _ = asker.send(&line);
            self.quiet(&mut bridge)?;
        }
        Ok(())
    }

    fn owner(&self) -> Option<u32> {
        fs::read_to_string(&self.owner_file)
            .ok()?
            .trim()
            .parse()
            .ok()
    }

    fn right_pin(&self, user: &str, pin: &str) -> bool {
        let checker = Command::new(&self.pin_checker)
            .args([user, "nonull"])
            .stdin(Stdio::piped())
            .spawn();
        let Ok(mut checker) = checker else {
            return false;
        };
        let sent = checker
            .stdin
            .take()
            .is_some_and(|mut i| i.write_all(format!("{pin}\0").as_bytes()).is_ok());
        checker.wait().is_ok_and(|s| s.success()) && sent && !pin.is_empty()
    }

    fn answer(&self, asker: &mut Lines, bridge: &mut Bridge) -> Result<String> {
        const SHORT: Duration = Duration::from_secs(5);
        let uid = rustix::net::sockopt::socket_peercred(&asker.from)?
            .uid
            .as_raw();
        let (question, pin) = (asker.next(SHORT)?, asker.next(SHORT)?);
        let mut words = question.split(' ');
        let (what, name) = (words.next().unwrap_or(""), words.next());
        let owner = self.owner();
        let stranger = |uid: u32| uid < 1000 || owner.is_some_and(|o| o != uid);
        if uid != 0 && stranger(uid) {
            return fail("not allowed");
        }
        match what {
            "list" => {
                let n = if owner.is_some() {
                    self.fingers(bridge)?.len()
                } else {
                    0
                };
                let ([x, y, r], (w, h)) = (bridge.sensor, PANEL);
                let hbm = self.light.exists();
                return Ok(format!("{{\"reader\": true, \"enrolled\": {n}, \"x\": {x}, \"y\": {y}, \"r\": {r}, \"w\": {w}, \"h\": {h}, \"hbm\": {hbm}}}"));
            }
            "verify" => {
                if owner.is_none() || self.fingers(bridge)?.is_empty() {
                    return fail("no finger is added");
                }
                bridge.lines.send("auth")?;
                return self.watch(asker, bridge);
            }
            "enroll" | "forget" | "unblock" => {}
            _ => return fail("not understood"),
        }
        // The rest changes something. Root is setup, which has just made the owner
        let user = if uid == 0 {
            name.and_then(user_id).or(owner)
        } else {
            Some(uid)
        };
        let Some(user) = user.filter(|u| !stranger(*u)) else {
            return fail("whose finger?");
        };
        if uid != 0 && !user_name(user).is_some_and(|n| self.right_pin(&n, &pin)) {
            std::thread::sleep(AFTER_WRONG_PIN);
            return fail("wrong PIN");
        }
        match what {
            "enroll" => {
                bridge.lines.send("enroll")?;
                let end = self.watch(asker, bridge)?;
                if end == "enroll-completed" {
                    fs::write(&self.owner_file, format!("{user}\n"))?;
                }
                Ok(end)
            }
            "forget" => {
                for id in self.fingers(bridge)? {
                    bridge.lines.send(&format!("remove {id}"))?;
                    if !bridge.lines.next(SHORT)?.starts_with("removed") {
                        return fail("a finger could not be removed");
                    }
                }
                let _ = fs::remove_file(&self.owner_file);
                Ok("done".into())
            }
            _ => {
                bridge.lines.send("unlock")?;
                match bridge.lines.next(SHORT)?.as_str() {
                    "unlocked" => Ok("done".into()),
                    other => fail(other),
                }
            }
        }
    }

    fn fingers(&self, bridge: &mut Bridge) -> Result<Vec<String>> {
        bridge.lines.send("list")?;
        let line = bridge.lines.next(Duration::from_secs(5))?;
        match line.strip_prefix("list") {
            Some(ids) => Ok(ids.split_whitespace().map(String::from).collect()),
            None => fail(line),
        }
    }

    /// While a finger is wanted: follow it on the glass, light it, and wait for the result.
    fn watch(&self, asker: &mut Lines, bridge: &mut Bridge) -> Result<String> {
        let mut screen = File::open(&self.touchscreen)?;
        let mut touches = Touches::default();
        let mut lit: Option<Lit> = None;
        let mut end = Instant::now() + PATIENCE;
        loop {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok("verify-timeout".into());
            }
            let ready = readable(
                &[&bridge.lines.from, &asker.from, &screen],
                left.min(Duration::from_millis(250)),
            )?;
            if ready[1] {
                asker.fill()?; // it only has something to say by leaving
            }
            if ready[2] {
                let mut b = [0; 24 * 64];
                let n = screen.read(&mut b)?;
                b[..n].as_chunks().0.iter().for_each(|e| touches.event(e));
            }
            self.follow(touches.on(bridge.sensor), &mut lit, asker, bridge)?;
            if ready[0] {
                bridge.lines.fill()?;
            }
            while let Some(line) = bridge.lines.take() {
                let words: Vec<&str> = line.split(' ').collect();
                match words.as_slice() {
                    ["match", _] => return Ok("verify-match".into()),
                    ["nomatch"] => return Ok("verify-no-match".into()),
                    ["blocked", _] => return Ok("verify-blocked".into()),
                    ["progress", _, "0"] => return Ok("enroll-completed".into()),
                    ["progress", _, left] => {
                        end = Instant::now() + PATIENCE;
                        asker.send(&format!("enroll-stage-passed {left}"))?;
                    }
                    ["touch", how, _] if *how != TOUCH_GOOD => {
                        asker.send(&format!("touch-again {how}"))?
                    }
                    ["touch", ..] => {}
                    _ => return fail(line),
                }
            }
        }
    }

    fn follow(
        &self,
        finger: Option<(i32, i32)>,
        lit: &mut Option<Lit>,
        asker: &mut Lines,
        bridge: &mut Bridge,
    ) -> Result<()> {
        let now = Instant::now();
        match (finger, &mut *lit) {
            (Some((x, y)), None) => {
                // Without its light the sensor sees nothing, and each blind look counts as a wrong finger
                fs::write(&self.light, "1")
                    .map_err(|e| format!("the panel refused the light: {e}"))?;
                let _ = asker.send("touch-down");
                *lit = Some(Lit {
                    at: (x, y),
                    since: now,
                    told: now,
                    on: true,
                });
                std::thread::sleep(LIGHT_SETTLES);
                bridge.lines.send(&format!("down {x} {y}"))
            }
            (Some(_), Some(l)) if l.on && now - l.since > LIGHT_LONGEST => {
                l.on = false;
                self.dark();
                let _ = asker.send("touch-up");
                let (x, y) = l.at;
                bridge.lines.send(&format!("up {x} {y}"))
            }
            (Some(_), Some(l)) if l.on && now - l.told > LIGHT_AGAIN => {
                l.told = now;
                Ok(fs::write(&self.light, "1")?)
            }
            (None, Some(l)) => {
                let ((x, y), on) = (l.at, l.on);
                *lit = None;
                if !on {
                    return Ok(());
                }
                self.dark();
                let _ = asker.send("touch-up");
                bridge.lines.send(&format!("up {x} {y}"))
            }
            _ => Ok(()),
        }
    }

    fn dark(&self) {
        let _ = fs::write(&self.light, "0");
    }

    /// Ends whatever still runs, so the next question starts clean. If Google's service doesn't end it, only
    /// a restart of the phone will, and this service gives up.
    fn quiet(&self, bridge: &mut Bridge) -> Result<()> {
        bridge.lines.send("cancel")?;
        bridge.lines.send("list")?;
        let end = Instant::now() + Duration::from_secs(4);
        while Instant::now() < end {
            match bridge.lines.next(Duration::from_secs(4))?.as_str() {
                l if l.starts_with("list") => return Ok(()),
                l if l.starts_with("failed busy") => {
                    std::thread::sleep(Duration::from_millis(50));
                    bridge.lines.send("list")?;
                }
                _ => {}
            }
        }
        fail("the fingerprint service does not stop looking for a finger")
    }
}

fn passwd(find: impl Fn(&str, u32) -> bool) -> Option<(String, u32)> {
    fs::read_to_string("/etc/passwd")
        .ok()?
        .lines()
        .find_map(|l| {
            let mut f = l.split(':');
            let (name, uid) = (f.next()?, f.nth(1)?.parse().ok()?);
            find(name, uid).then(|| (name.to_string(), uid))
        })
}
fn user_id(name: &str) -> Option<u32> {
    passwd(|n, _| n == name).map(|p| p.1)
}
pub(crate) fn user_name(uid: u32) -> Option<String> {
    passwd(|_, u| u == uid).map(|p| p.0)
}
