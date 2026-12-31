//! One process that owns the camera while the camera app is open. It takes one JSON command a
//! line and answers with one JSON event a line. See os/mobile/camera/INTERFACE.md.

use crate::avi::Avi;
use crate::develop::{self, Look, Picture};
use crate::jpeg;
use crate::png;
use crate::source::Source;
use serde_json::{json, Value};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Instant;

/// Live pictures left lying for a shell that is slow to open them
const KEEP: u64 = 6;

/// Throws away live pictures from this run or one that was cut off.
pub fn tidy(live: &Path) {
    for e in std::fs::read_dir(live).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with("live-") && (name.ends_with(".png") || name.ends_with(".part")) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// Why the live loop stopped.
#[derive(Debug, PartialEq)]
pub enum Next {
    Photo(Option<PathBuf>),
    Lens(String),
    Quit,
}

pub struct Serve<'a, W: Write> {
    pub out: &'a mut W,
    /// Where the live pictures go: memory, not the disk
    pub live: PathBuf,
    pub photos: PathBuf,
    pub ev: f32,
    pub count: u64,
    /// How many of the sensor's 2x2 cells make one live dot, across: 1 is sharp, 2 is light
    pub step: usize,
    /// The Camera switch: asked again and again while pictures run
    pub allowed: fn() -> Result<(), String>,
}

pub fn write_whole(path: &Path, bytes: &[u8]) -> Result<(), String> {
    // Whoever reads it sees the old picture or the new one, never half of one
    let part = path.with_extension("part");
    std::fs::write(&part, bytes)
        .and_then(|()| std::fs::rename(&part, path))
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// A name nobody has used: the date, the time and, if need be, a number.
pub fn fresh_name(dir: &Path, kind: &str, ending: &str) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let (y, m, d) = date(secs / 86_400);
    let t = secs % 86_400;
    let stamp = format!(
        "{kind}_{y:04}{m:02}{d:02}_{:02}{:02}{:02}",
        t / 3600,
        t / 60 % 60,
        t % 60
    );
    (0..1000)
        .map(|n| {
            dir.join(if n == 0 {
                format!("{stamp}.{ending}")
            } else {
                format!("{stamp}_{n}.{ending}")
            })
        })
        .find(|p| !p.exists())
        .ok_or_else(|| "no free file name".to_owned())
}

/// Year, month and day of a day counted from 1 January 1970.
pub fn date(day: u64) -> (u64, u64, u64) {
    let leap = |y: u64| y.is_multiple_of(4) && (!y.is_multiple_of(100) || y.is_multiple_of(400));
    let (mut y, mut left) = (1970, day);
    while left >= 365 + u64::from(leap(y)) {
        left -= 365 + u64::from(leap(y));
        y += 1;
    }
    let mut m = 1;
    for days in [
        31,
        28 + u64::from(leap(y)),
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ] {
        if left < days {
            break;
        }
        left -= days;
        m += 1;
    }
    (y, m, left + 1)
}

impl<W: Write> Serve<'_, W> {
    pub fn say(&mut self, v: &Value) -> Result<(), String> {
        writeln!(self.out, "{v}")
            .and_then(|()| self.out.flush())
            .map_err(|_| "nobody is listening".to_owned())
    }

    fn show(&mut self, p: &Picture) -> Result<(), String> {
        // A new name each time: the shell remembers pictures by name
        let name = |n: u64| self.live.join(format!("live-{n}.png"));
        let path = name(self.count);
        write_whole(&path, &png::encode(p))?;
        if self.count >= KEEP {
            let _ = std::fs::remove_file(name(self.count - KEEP));
        }
        self.count += 1;
        self.say(&json!({"event": "frame", "path": path, "width": p.width, "height": p.height}))
    }

    /// Shows live pictures, and records them when asked, until a command needs something else.
    pub fn run(
        &mut self,
        source: &mut dyn Source,
        look: &Look,
        commands: &Receiver<String>,
    ) -> Result<Next, String> {
        let mut film: Option<(Avi, PathBuf, Instant)> = None;
        let ended = self.watch(source, look, commands, &mut film);
        // However it ended, a recording is closed properly
        if let Some((avi, path, since)) = film.take() {
            self.close(avi, &path, since)?;
        }
        ended
    }

    fn close(&mut self, avi: Avi, path: &Path, since: Instant) -> Result<(), String> {
        let (seconds, frames) = (since.elapsed().as_secs_f64(), avi.frames());
        if frames == 0 {
            drop(avi);
            let _ = std::fs::remove_file(path);
            return self.say(&json!({"event": "error", "message": "Nothing was recorded"}));
        }
        avi.finish(seconds)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        self.say(&json!({"event": "video", "path": path, "seconds": (seconds * 10.0).round() / 10.0, "frames": frames}))
    }

    fn watch(
        &mut self,
        source: &mut dyn Source,
        look: &Look,
        commands: &Receiver<String>,
        film: &mut Option<(Avi, PathBuf, Instant)>,
    ) -> Result<Next, String> {
        let (mut skip, mut balance) = (0, None);
        loop {
            loop {
                let line = match commands.try_recv() {
                    Ok(l) => l,
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => return Ok(Next::Quit),
                };
                let v: Value = serde_json::from_str(&line).unwrap_or_default();
                match (v["do"].as_str().unwrap_or_default(), film.is_some()) {
                    ("photo", false) => {
                        return Ok(Next::Photo(v["path"].as_str().map(PathBuf::from)))
                    }
                    ("lens", false) => {
                        return Ok(Next::Lens(
                            v["lens"].as_str().unwrap_or_default().to_owned(),
                        ))
                    }
                    ("photo" | "lens", true) => {
                        self.say(&json!({"event": "error", "message": "Stop the video first"}))?;
                    }
                    ("quit", _) => return Ok(Next::Quit),
                    ("ev", _) => {
                        self.ev = v["value"].as_f64().unwrap_or(0.0).clamp(-3.0, 3.0) as f32
                    }
                    ("record", false) => {
                        let first = source.frame()?;
                        let (mut w, mut h) = (first.width / 2, first.height / 2);
                        if look.turns % 2 == 1 {
                            std::mem::swap(&mut w, &mut h);
                        }
                        let path = fresh_name(&self.photos, "VID", "avi")?;
                        let avi = Avi::create(&path, w, h)
                            .map_err(|e| format!("{}: {e}", path.display()))?;
                        *film = Some((avi, path.clone(), Instant::now()));
                        self.say(&json!({"event": "recording", "path": path}))?;
                    }
                    ("stop", true) => {
                        if let Some((avi, path, since)) = film.take() {
                            self.close(avi, &path, since)?;
                        }
                    }
                    ("record", true) | ("stop", false) => {}
                    _ => self
                        .say(&json!({"event": "error", "message": "I don't know that command"}))?,
                }
            }

            if self.count.is_multiple_of(8) {
                (self.allowed)()?;
            }
            let raw = source.frame()?;
            let m = develop::meter(&raw, look.black);
            // A new exposure shows a few frames later (the driver holds four): wait, or it overshoots
            if skip > 0 {
                skip -= 1;
            } else if source.adjust(&m, self.ev)? {
                skip = 6;
            }
            // Colours drift to the new balance instead of jumping
            let ease = |was: f32, new: f32| was + (new - was) * 0.15;
            let b = match balance {
                Some((r, b)) => (ease(r, m.red_gain), ease(b, m.blue_gain)),
                None => (m.red_gain, m.blue_gain),
            };
            balance = Some(b);
            let look = Look {
                balance: Some(b),
                ..*look
            };
            let small = (film.is_none() || self.step > 1)
                .then(|| develop::develop_small(&raw, &look, self.step));
            let mut sharp = None;
            if let Some((avi, path, _)) = film.as_mut() {
                let picture = develop::develop_small(&raw, &look, 1);
                let bytes = jpeg::encode(&picture, 82)?;
                avi.add(&bytes)
                    .map_err(|e| format!("{}: {e}", path.display()))?;
                sharp = Some(picture);
                if avi.is_full() {
                    if let Some((avi, path, since)) = film.take() {
                        self.close(avi, &path, since)?;
                    }
                }
            }
            if let Some(p) = small.or(sharp) {
                self.show(&p)?;
            }
        }
    }
}
