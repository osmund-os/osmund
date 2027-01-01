//! One process that owns the camera while the camera app is open. It takes one JSON command a
//! line and answers with one JSON event a line. See os/mobile/camera/INTERFACE.md.

use crate::avi::Avi;
use crate::cores;
use crate::develop::{self, Look, Meter, Picture};
use crate::fit;
use crate::frame::FrameFile;
use crate::jpeg;
use crate::live;
use crate::png;
use crate::raw::Raw;
use crate::source::Source;
use serde_json::{json, Value};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

/// Live pictures left lying for a shell that is slow to open them
const KEEP: u64 = 6;

/// Two threads make a live picture in time, with less processor work and heat than four
const FEW: usize = 2;
const MANY: usize = 4;
/// Three pictures that took longer than this, and it goes over to the many
const LATE: Duration = Duration::from_millis(24);

/// What the live picture needs from one frame to the next.
#[derive(Default)]
struct Studio {
    /// The picture before it is made to fit
    whole: Vec<u8>,
    late: u32,
}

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
    /// The one file the live picture is written into. Without it, each is a new PNG in `live`
    pub frame: Option<FrameFile>,
    /// Left and right swapped in the frame file, for a camera that faces you. Never in what is saved
    pub mirror: bool,
    /// The exact size the frame file's picture is wanted in; None leaves it as it is made
    pub fit: Option<(usize, usize)>,
    /// Where live PNGs go: memory, not the disk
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

    /// The live picture for the frame file. Gives back the same one for a video's JPEG, if wanted.
    fn stream(
        &mut self,
        frame: &mut FrameFile,
        raw: &Raw,
        look: &Look,
        m: &Meter,
        film: bool,
        studio: &mut Studio,
    ) -> Result<Option<Picture>, String> {
        let since = Instant::now();
        let (w, h) = live::size(raw, look.turns);
        let new = self.fit.unwrap_or((w, h));
        let threads = cores::threads(if studio.late < 3 { FEW } else { MANY });
        let mut kept = None;
        frame.write(new.0, new.1, |pixels| {
            if new == (w, h) {
                live::develop(raw, look, m, pixels, threads);
                kept = film.then(|| live::picture(w, h, pixels));
            } else {
                studio.whole.resize(w * h * 4, 0);
                live::develop(raw, look, m, &mut studio.whole, threads);
                kept = film.then(|| live::picture(w, h, &studio.whole));
                fit::fill((w, h), &studio.whole, new, pixels, threads);
            }
            if self.mirror {
                live::mirror(new.0, pixels);
            }
        })?;
        if since.elapsed() > LATE {
            studio.late = studio.late.saturating_add(1);
        }
        self.count += 1;
        Ok(kept)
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
        let mut frame = self.frame.take();
        let ended = self.watch(source, look, commands, &mut film, frame.as_mut());
        self.frame = frame;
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
        mut frame: Option<&mut FrameFile>,
    ) -> Result<Next, String> {
        let (mut skip, mut balance) = (0, None);
        let (mut told, mut studio) = (false, Studio::default());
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
                    ("size", _) => match fit::parse(v["size"].as_str().unwrap_or_default()) {
                        Ok(size) => self.fit = Some(size),
                        Err(e) => self.say(&json!({"event": "error", "message": e}))?,
                    },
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
            let (mut small, mut sharp) = (None, None);
            if let Some(f) = frame.as_deref_mut() {
                sharp = self.stream(f, &raw, &look, &m, film.is_some(), &mut studio)?;
                if !told {
                    told = true;
                    self.say(&json!({"event": "live", "path": f.path()}))?;
                }
            } else if film.is_none() || self.step > 1 {
                small = Some(develop::develop_small(&raw, &look, self.step));
            }
            if let Some((avi, path, _)) = film.as_mut() {
                let picture = sharp.unwrap_or_else(|| develop::develop_small(&raw, &look, 1));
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
            if frame.is_none() {
                if let Some(p) = small.or(sharp) {
                    self.show(&p)?;
                }
            }
            source.done(raw);
        }
    }
}
