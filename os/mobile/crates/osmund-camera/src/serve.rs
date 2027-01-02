//! One process that owns the camera while the camera app is open. It takes one JSON command a
//! line and answers with one JSON event a line. See os/mobile/camera/INTERFACE.md.
//!
//! The loop here only does what the next live picture needs. Photos are developed by `shots`, videos packed by
//! `film`, each on threads of their own.

use crate::computational::Stabiliser;
use crate::cores;
use crate::develop::{self, Look, Meter, Picture};
use crate::exposure::{self, Auto, Exposure, Step};
use crate::film::Film;
use crate::fine;
use crate::fit;
use crate::frame::FrameFile;
use crate::level::Horizon;
use crate::live;
use crate::panorama::Panorama;
use crate::png;
use crate::raw::{Part, Raw};
use crate::scan::{self, Detection};
use crate::shots::{Darkroom, Extras, Places, Shot};
use crate::source::{Eye, Kind, Source};
use crate::sys;
use crate::torch::Torch;
use crate::wish::{Ask, Metering, Mode, Wish};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant, SystemTime};

/// Live pictures left lying for a shell that is slow to open them
const KEEP: u64 = 6;

/// Two threads make a live picture in time, with less processor work and heat than four
const FEW: usize = 2;
const MANY: usize = 4;
/// Three pictures that took longer than this, and it goes over to the many
const LATE: Duration = Duration::from_millis(24);
/// Light a scene needs (seconds times amplification) from which on it is called dark: a flash on auto goes off
const DARK: f32 = 0.27;
/// The smallest room on the disk a video is begun with, and the one it is ended at
const ROOM: (u64, u64) = (300 << 20, 120 << 20);
/// A video's picture is a little nearer than the whole width of the sensor's, so that its pixels are the sensor's own
const FILM_ZOOM: f32 = 1.05;
/// Extra crop margin when Electronic Image Stabilisation (EIS) is active
const EIS_ZOOM: f32 = 1.12;
/// Ring buffer depth for Motion / Live Photo frames
const MOTION_KEEP: usize = 12;
/// Frames stacked in Night mode
const NIGHT_FRAMES: usize = 5;
/// Frames stacked in HDR+ mode
const HDR_FRAMES: usize = 3;

/// What the camera keeps from one frame to the next, and from one start to the next.
struct Studio {
    auto: Auto,
    balance: Option<(f32, f32)>,
    lift: f32,
    meter: Option<Meter>,
    zoom: f32,
    dark: Option<bool>,
    late: u32,
    whole: Vec<[u8; 4]>,
    room: Vec<[u8; 4]>,
    cut: Vec<u16>,
    /// Frames the flash has been on for, when it is
    flash: Option<u32>,
    /// A photo that waits for the flash
    wanted: Option<Option<PathBuf>>,
    pace: Pace,
    stabiliser: Stabiliser,
    horizon: Horizon,
    last_angle: Option<f32>,
    last_scan: Option<Detection>,
    scan_misses: u8,
    /// Recent upright live frames for Motion Photo
    motion_ring: VecDeque<(usize, usize, Vec<[u8; 4]>)>,
    /// Scratch upright BGRX buffer for live analysis (QR/document scan, horizon, panorama)
    live_bgrx: Vec<u8>,
    live_dim: (usize, usize),
}

/// How well it keeps up, for whoever asks with --timing.
struct Pace {
    since: Instant,
    frames: u32,
    spent: Duration,
    worst: Duration,
}

impl Pace {
    fn new() -> Self {
        Self {
            since: Instant::now(),
            frames: 0,
            spent: Duration::ZERO,
            worst: Duration::ZERO,
        }
    }
}

/// Throws away live pictures from this run or one that was cut off.
pub fn tidy(live: &Path) {
    for e in std::fs::read_dir(live).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if (name.starts_with("live-") || name.starts_with("shot-"))
            && (name.ends_with(".png") || name.ends_with(".part"))
        {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// Why the camera stopped.
#[derive(Debug, PartialEq)]
pub enum Next {
    Lens(String),
    Quit,
}

enum Stop {
    Photo(Option<PathBuf>),
    /// The sensor has to start again, at another pace
    Again,
    End(Next),
}

pub struct Serve<'a, W: Write> {
    pub out: &'a mut W,
    /// The one file the live picture is written into. Without it, each is a new PNG in `live`
    pub frame: Option<FrameFile>,
    /// The exact size the frame file's picture is wanted in; None leaves it as it is made
    pub fit: Option<(usize, usize)>,
    /// Where live PNGs go: memory, not the disk
    pub live: PathBuf,
    pub photos: PathBuf,
    pub count: u64,
    /// How many of the sensor's 2x2 cells make one dot of a live PNG, across: 1 is sharp, 2 is light
    pub step: usize,
    /// The Camera switch: asked again and again while pictures run
    pub allowed: fn() -> Result<(), String>,
    pub wish: Wish,
    pub torch: Torch,
    /// Says every two seconds how long the live pictures take
    pub timing: bool,
    pub began: Instant,
    shots: Darkroom,
    taken: u64,
    film: Option<Film>,
    pano: Option<Panorama>,
    studio: Studio,
}

pub fn write_whole(path: &Path, bytes: &[u8]) -> Result<(), String> {
    // Whoever reads it sees the old picture or the new one, never half of one
    let part = path.with_extension("part");
    std::fs::write(&part, bytes)
        .and_then(|()| std::fs::rename(&part, path))
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// A name nobody has used: the date, the time and, if need be, a number.
pub fn fresh_name(
    dir: &Path,
    kind: &str,
    ending: &str,
    when: SystemTime,
) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let secs = when
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let [y, mo, d, h, mi, s] = sys::local_time(secs as i64).unwrap_or_else(|| {
        let ((y, m, d), t) = (date(secs / 86_400), secs % 86_400);
        [y, m, d, t / 3600, t / 60 % 60, t % 60].map(|v| v as i32)
    });
    let stamp = format!("{kind}_{y:04}{mo:02}{d:02}_{h:02}{mi:02}{s:02}");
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

/// Where a point of the upright picture is on the sensor's, both 0 to 1 across and down.
pub fn on_sensor((x, y): (f32, f32), turns: u8, mirror: bool) -> (f32, f32) {
    let x = if mirror { 1.0 - x } else { x };
    match turns % 4 {
        0 => (x, y),
        1 => (y, 1.0 - x),
        2 => (1.0 - x, 1.0 - y),
        _ => (1.0 - y, x),
    }
}

/// Lets the light settle on live pictures, then takes one photo in full size. For one photo without the app.
pub fn single(eye: &dyn Eye, wish: &Wish) -> Result<(Raw, Meter, (f32, f32)), String> {
    let black = eye.look().black;
    let mut auto = Auto::default();
    let mut source = eye.start(Kind::Live, None, 1.0 / 30.0)?;
    let mut last = None;
    for _ in 0..60 {
        let raw = source.frame()?;
        let m = develop::meter(&raw, black);
        source.done(raw);
        last = Some(m);
        let Some((now, limits)) = source.light() else {
            break;
        };
        if let Step::Set(e) = auto.step(now, &m, wish.ev, limits) {
            source.expose(e)?;
        }
        if auto.settled() {
            break;
        }
    }
    let light = source.now();
    drop(source);
    let need = last.map_or(1.0, |m| needs(&m, wish.ev));
    let (raw, m, light) = catch(
        &mut *start_photo(eye, light.0 * light.1 * need, wish)?,
        black,
        wish.ev,
        2,
    )?;
    Ok((raw, m, light))
}

/// How many times the light of now a scene needs, when the live picture could not get enough.
fn needs(m: &Meter, ev: f32) -> f32 {
    let more = exposure::aim(ev) / m.mean.max(0.002);
    if more > 1.15 {
        more.min(8.0)
    } else {
        1.0
    }
}

fn start_photo<'e>(
    eye: &'e dyn Eye,
    total: f32,
    wish: &Wish,
) -> Result<Box<dyn Source + 'e>, String> {
    let (mut time, mut gain) = exposure::by_hand(total);
    if wish.mode == Mode::Night {
        // Night mode allows longer handheld exposure up to 1/6s before boosting gain
        time = (total / 3.0).clamp(1.0 / 30.0, 1.0 / 6.0);
        gain = (total / time).max(1.0);
    }
    if let Some(s) = wish.shutter {
        time = s;
    }
    if let Some(iso) = wish.iso {
        gain = (iso as f32 / 100.0).max(1.0);
    }
    eye.start(Kind::Photo, Some((time, gain)), time.max(1.0 / 30.0))
}

/// The `nth` frame, or a later one if that is far too dark or too bright.
fn catch(
    full: &mut dyn Source,
    black: u16,
    ev: f32,
    nth: u32,
) -> Result<(Raw, Meter, (f32, f32)), String> {
    for _ in 1..nth {
        let raw = full.frame()?;
        full.done(raw);
    }
    let mut auto = Auto::default();
    for left in (0..10).rev() {
        let raw = full.frame()?;
        let m = develop::meter(&raw, black);
        let off = (exposure::aim(ev) / m.mean.max(0.002)).log2();
        if let (true, true, Some((now, limits))) = (left > 0, off.abs() > 1.3, full.light()) {
            match auto.step(now, &m, ev, limits) {
                Step::Set(e) => full.expose(e)?,
                Step::Stay => return Ok((raw, m, full.now())),
                Step::Wait | Step::Arrived(_) => {}
            }
            full.done(raw);
            continue;
        }
        return Ok((raw, m, full.now()));
    }
    Err("the camera sent no usable picture".to_owned())
}

impl<'a, W: Write> Serve<'a, W> {
    pub fn new(
        out: &'a mut W,
        live: PathBuf,
        photos: PathBuf,
        last: Option<PathBuf>,
        allowed: fn() -> Result<(), String>,
    ) -> Self {
        let places = Places {
            live: live.clone(),
            photos: photos.clone(),
            last,
        };
        Self {
            out,
            frame: None,
            fit: None,
            live,
            photos,
            count: 0,
            step: 2,
            allowed,
            wish: Wish::default(),
            torch: Torch::none(),
            timing: false,
            began: Instant::now(),
            shots: Darkroom::open(places),
            taken: 0,
            film: None,
            pano: None,
            studio: Studio {
                auto: Auto::default(),
                balance: None,
                lift: 1.0,
                meter: None,
                zoom: 1.0,
                dark: None,
                late: 0,
                whole: Vec::new(),
                room: Vec::new(),
                cut: Vec::new(),
                flash: None,
                wanted: None,
                pace: Pace::new(),
                stabiliser: Stabiliser::default(),
                horizon: Horizon::new(),
                last_angle: None,
                last_scan: None,
                scan_misses: 0,
                motion_ring: VecDeque::with_capacity(MOTION_KEEP + 1),
                live_bgrx: Vec::new(),
                live_dim: (0, 0),
            },
        }
    }

    pub fn say(&mut self, v: &Value) -> Result<(), String> {
        writeln!(self.out, "{v}")
            .and_then(|()| self.out.flush())
            .map_err(|_| "nobody is listening".to_owned())
    }

    fn complain(&mut self, e: &str) -> Result<(), String> {
        self.say(&json!({"event": "error", "message": e}))
    }

    /// Runs one lens: live pictures, photos and videos, until it is to be another or none.
    pub fn run(&mut self, eye: &dyn Eye, commands: &Receiver<String>) -> Result<Next, String> {
        self.studio.auto.look_again();
        self.studio.balance = None;
        self.studio.meter = None;
        self.studio.dark = None;
        self.studio.late = 0;
        self.studio.motion_ring.clear();
        self.studio.last_scan = None;
        self.studio.scan_misses = 0;
        self.studio.live_bgrx.clear();
        self.studio.live_dim = (0, 0);
        self.studio.zoom = self.wish.zoom;
        self.studio.stabiliser.reset();
        let mut light = None;
        let end = loop {
            let mut source = match eye.start(Kind::Live, light, 1.0 / self.wish.rate() as f32) {
                Ok(s) => s,
                Err(e) => break Err(e),
            };
            let stop = self.watch(&mut *source, eye, commands);
            let now = source.now();
            light = Some(now);
            drop(source);
            match stop {
                Ok(Stop::Photo(path)) => {
                    if let Err(e) = self.take(eye, now, path, commands) {
                        break Err(e);
                    }
                }
                Ok(Stop::Again) => {}
                Ok(Stop::End(next)) => break Ok(next),
                Err(e) => break Err(e),
            }
        };
        // However it ended, a recording is closed properly and no light stays on
        self.torch.set(false);
        self.studio.flash = None;
        self.pano = None;
        let closed = self.close_film();
        end.and_then(|n| closed.map(|()| n))
    }

    /// Says what became of the photos that are still being developed.
    pub fn finish(&mut self) -> Result<(), String> {
        while let Some(v) = self.shots.wait() {
            self.say(&v)?;
        }
        Ok(())
    }

    fn close_film(&mut self) -> Result<(), String> {
        let Some(film) = self.film.take() else {
            return Ok(());
        };
        let path = film.path.clone();
        let made = film.finish()?;
        if made.frames == 0 {
            let _ = std::fs::remove_file(path);
            return self.complain("Nothing was recorded");
        }
        self.say(
            &json!({"event": "video", "path": path, "seconds": (made.seconds * 10.0).round() / 10.0,
                         "frames": made.frames, "missed": made.missed}),
        )
    }

    fn open_film(&mut self) -> Result<(), String> {
        std::fs::create_dir_all(&self.photos)
            .map_err(|e| format!("{}: {e}", self.photos.display()))?;
        if sys::room(&self.photos).is_some_and(|r| r < ROOM.0) {
            return self.complain("There is too little space left for a video");
        }
        let path = fresh_name(&self.photos, "VID", "avi", SystemTime::now())?;
        self.studio.stabiliser.reset();
        self.film = Some(Film::start(&path, self.wish.film, self.wish.rate())?);
        self.say(&json!({"event": "recording", "path": path, "width": self.wish.film.0, "height": self.wish.film.1}))
    }

    fn start_pano(&mut self) -> Result<(), String> {
        self.pano = Some(Panorama::new());
        self.say(&json!({"event": "pano", "active": true, "frames": 0, "progress": 0.0, "shift_x": 0.0, "drift_y": 0.0}))
    }

    fn stop_pano(&mut self) -> Result<(), String> {
        let Some(pano) = self.pano.take() else {
            return Ok(());
        };
        self.say(&json!({"event": "pano", "active": false, "frames": pano.count()}))?;
        if pano.is_empty() {
            return self.complain("Nothing was captured for the panorama");
        }
        let since = Instant::now();
        let (w, h, pixels) = pano.stitch()?;
        self.taken += 1;
        let id = self.taken;
        self.shots
            .add_panorama(id, w, h, pixels, SystemTime::now(), since)?;
        self.say(&json!({"event": "shutter", "photo": id, "mode": "panorama", "took_ms": since.elapsed().as_millis() as u64}))
    }

    /// Everything that was asked since the last frame. What is only a setting is done here.
    fn hear(&mut self, commands: &Receiver<String>) -> Result<Vec<Ask>, String> {
        let mut todo = Vec::new();
        loop {
            let line = match commands.try_recv() {
                Ok(l) => l,
                Err(TryRecvError::Empty) => return Ok(todo),
                Err(TryRecvError::Disconnected) => {
                    todo.push(Ask::Quit);
                    return Ok(todo);
                }
            };
            let v: Value = serde_json::from_str(&line).unwrap_or_default();
            if v["do"] == "size" {
                match fit::parse(v["size"].as_str().unwrap_or_default()) {
                    Ok(size) => self.fit = Some(size),
                    Err(e) => self.complain(&e)?,
                }
                continue;
            }
            match self.wish.hear(&v) {
                Ok(Some(ask)) => todo.push(ask),
                Ok(None) => {}
                Err(e) => self.complain(&e)?,
            }
        }
    }

    /// The part of the sensor's picture that is wanted.
    fn part(&self, size: (usize, usize), turns: u8, zoom: f32) -> Part {
        if self.wish.mode == Mode::Video {
            let base_zoom = if self.wish.eis { EIS_ZOOM } else { FILM_ZOOM };
            return Part::middle(size, turns, (9, 16), zoom * base_zoom);
        }
        Part::middle(size, turns, self.wish.shape, zoom)
    }

    /// The chosen spot, as a place in that part.
    fn spot(&self, part: Part, size: (usize, usize)) -> Option<(f32, f32)> {
        if self.wish.metering == Metering::Centre && self.wish.spot.is_none() {
            return Some((0.5, 0.5));
        }
        let (x, y) = self.wish.spot?;
        Some((
            (x * size.0 as f32 - part.x as f32) / part.width as f32,
            (y * size.1 as f32 - part.y as f32) / part.height as f32,
        ))
    }

    /// Effective look with user shadow, warmth, HDR+, and manual WB applied.
    /// `capture` is true for full-resolution photos (where HDR+ tone mapping applies) and false
    /// for live/video frames so viewfinder pacing stays allocation-free.
    fn styled_look(
        &self,
        base: Look,
        balance: Option<(f32, f32)>,
        gain: Option<f32>,
        capture: bool,
    ) -> Look {
        let manual_wb = self.wish.wb.map(develop::kelvin_gains);
        let hdr = capture
            && match self.wish.mode {
                Mode::Photo => self.wish.hdr,
                Mode::Night => true,
                _ => false,
            };
        let shadow = if self.wish.mode == Mode::Night {
            (self.wish.shadow + 0.35).clamp(-1.0, 1.0)
        } else {
            self.wish.shadow
        };
        Look {
            balance: manual_wb.or(balance),
            gain,
            shadow,
            warmth: self.wish.warmth,
            hdr,
            ..base
        }
    }

    /// Takes photos in the sensor's full size: one, and every other one that is asked for before it is back.
    fn take(
        &mut self,
        eye: &dyn Eye,
        now: (f32, f32),
        path: Option<PathBuf>,
        commands: &Receiver<String>,
    ) -> Result<(), String> {
        (self.allowed)()?;
        let look = eye.look();
        let ev = self.wish.ev;
        let seen = self.studio.meter;
        let need = match seen {
            Some(m) if !self.wish.locked => needs(&m, ev),
            _ => 1.0,
        };
        let mut full = start_photo(eye, now.0 * now.1 * need, &self.wish)?;
        let (mut path, mut nth) = (path, 2);
        let burst_target = match self.wish.mode {
            Mode::Night => NIGHT_FRAMES,
            Mode::Photo if self.wish.hdr && self.studio.flash.is_none() => HDR_FRAMES,
            _ => 1,
        };
        let mode_name = match self.wish.mode {
            Mode::Photo => "photo",
            Mode::Portrait => "portrait",
            Mode::Night => "night",
            Mode::Video => "video",
            Mode::Panorama => "panorama",
            Mode::Pro => "pro",
        };
        loop {
            let since = Instant::now();
            let (raw, _, light) = catch(&mut *full, look.black, ev, nth)?;
            let size = (raw.width, raw.height);
            let part = self.part(size, look.turns, self.studio.zoom);
            let spot = self.spot(part, size);
            let crop = |r: Raw| {
                if (part.width, part.height) == size {
                    r
                } else {
                    r.part(part, Vec::new())
                }
            };
            let raw = crop(raw);

            // Capture additional burst frames for Night mode or HDR+ stacking
            let mut burst = Vec::new();
            if burst_target > 1 {
                if self.wish.mode == Mode::Night {
                    self.say(&json!({"event": "progress", "mode": "night", "step": 1, "total": burst_target}))?;
                }
                for step in 2..=burst_target {
                    if let Ok(extra) = full.frame() {
                        burst.push(crop(extra));
                    }
                    if self.wish.mode == Mode::Night {
                        self.say(&json!({"event": "progress", "mode": "night", "step": step, "total": burst_target}))?;
                    }
                }
            }

            let m = develop::meter_at(&raw, look.black, spot);
            let lift = match seen {
                // As bright as it was on the screen
                Some(live) if self.wish.locked => {
                    (self.studio.lift * live.mean / m.mean.max(0.002)).clamp(1.0, 6.0)
                }
                _ => {
                    let base_lift = develop::lift(&m, ev, spot.is_some());
                    if self.wish.mode == Mode::Night {
                        (base_lift * 1.35).clamp(1.0, 6.0)
                    } else {
                        base_lift
                    }
                }
            };
            let portrait = if self.wish.mode == Mode::Portrait {
                let focus = spot.unwrap_or((0.5, 0.45));
                Some((focus, self.wish.aperture))
            } else {
                None
            };
            let motion = if self.wish.motion && self.wish.mode == Mode::Photo {
                self.studio.motion_ring.iter().cloned().collect()
            } else {
                Vec::new()
            };

            self.taken += 1;
            let id = self.taken;
            self.shots.add(Shot {
                id,
                raw,
                look: self.styled_look(look, self.studio.balance, Some(lift), true),
                meter: m,
                path: path.take(),
                when: SystemTime::now(),
                since,
                extras: Extras {
                    mode: mode_name,
                    burst,
                    portrait,
                    save_dng: self.wish.raw_dng,
                    motion,
                },
            })?;
            self.say(
                &json!({"event": "shutter", "photo": id, "mode": mode_name, "seconds_of_light": light.0,
                             "amplification": light.1, "took_ms": since.elapsed().as_millis() as u64}),
            )?;
            // Pressed again meanwhile: the sensor is still at full size
            let mut more = false;
            for ask in self.hear(commands)? {
                match ask {
                    Ask::Photo(p) if !more => (more, path) = (true, p),
                    other => self.wish.later.push(other),
                }
            }
            if !more || self.studio.flash.is_some() || burst_target > 1 {
                break;
            }
            while self.shots.is_full() {
                match self.shots.wait() {
                    Some(v) => self.say(&v)?,
                    None => break,
                }
            }
            nth = 1;
        }
        drop(full);
        // The flash has done its work
        if self.studio.flash.take().is_some() {
            self.torch.set(false);
            self.studio.auto.look_again();
        }
        Ok(())
    }

    fn show(&mut self, p: &Picture) -> Result<(), String> {
        // A new name each time: the shell remembers pictures by name
        let name = |n: u64| self.live.join(format!("live-{n}.png"));
        let path = name(self.count);
        write_whole(&path, &png::encode(p))?;
        if self.count >= KEEP {
            let _ = std::fs::remove_file(name(self.count - KEEP));
        }
        self.say(&json!({"event": "frame", "path": path, "width": p.width, "height": p.height}))
    }

    /// Light and colour for this frame, eased so that nobody sees the camera think.
    fn look_at(
        &mut self,
        source: &mut dyn Source,
        m: Meter,
        look: Look,
        spot: bool,
    ) -> Result<Look, String> {
        let s = &mut self.studio;
        let flash = s.flash.is_some();
        let manual_exp = self.wish.iso.is_some() || self.wish.shutter.is_some();
        if manual_exp {
            if let Some((now, limits)) = source.light() {
                let lines = self
                    .wish
                    .shutter
                    .map(|secs| {
                        let line_time = (source.now().0 / now.lines.max(1.0)).max(1e-6);
                        (secs / line_time).clamp(1.0, limits.max_lines)
                    })
                    .unwrap_or(now.lines);
                let gain = self
                    .wish
                    .iso
                    .map(|iso| (iso as f32 / 100.0).clamp(1.0, limits.max_gain))
                    .unwrap_or(now.gain);
                let target = Exposure { lines, gain };
                if (target.lines - now.lines).abs() > 1.0 || (target.gain - now.gain).abs() > 0.05 {
                    source.expose(target)?;
                }
            }
            s.lift = 1.0;
        } else if !self.wish.locked || flash {
            let mut known = 1.0;
            if let Some((now, limits)) = source.light() {
                match s.auto.step(now, &m, self.wish.ev, limits) {
                    Step::Set(e) => source.expose(e)?,
                    // The sensor's own step isn't the room's: taken out again at once
                    Step::Arrived(by) => known = by,
                    Step::Stay | Step::Wait => {}
                }
            }
            let want = develop::lift(&m, self.wish.ev, spot);
            s.lift = if s.meter.is_none() {
                want
            } else {
                let was = (s.lift / known).clamp(1.0, 6.0);
                was + (want - was) * 0.22
            };
        }
        if !self.wish.locked || flash {
            // Colours drift to the new balance instead of jumping
            let part = if flash { 0.5 } else { 0.12 };
            let ease = |was: f32, new: f32| was + (new - was) * part;
            s.balance = Some(match s.balance {
                Some((r, b)) => (ease(r, m.red_gain), ease(b, m.blue_gain)),
                None => (m.red_gain, m.blue_gain),
            });
        }
        s.meter = Some(m);
        let (bal, lift) = (s.balance, s.lift);
        Ok(self.styled_look(look, bal, Some(lift), false))
    }

    /// Makes the live picture and, with a video running, the video's.
    fn picture(&mut self, raw: &Raw, look: &Look, m: &Meter, mirror: bool) -> Result<(), String> {
        let since = Instant::now();
        let s = &mut self.studio;
        let threads = cores::threads(if s.late < 3 && self.film.is_none() {
            FEW
        } else {
            MANY
        });
        let sharp = fine::size(raw, look.turns);
        // The video's own pixels first: the live picture is made from them
        let mut reel = None;
        if let Some(film) = &self.film {
            if !film.is_paused() {
                let mut room = film.room();
                if sharp == film.size {
                    fine::develop(raw, look, m, &mut s.room, &mut room, threads);
                } else {
                    s.whole.resize(sharp.0 * sharp.1, [0; 4]);
                    fine::develop(raw, look, m, &mut s.room, &mut s.whole, threads);
                    fit::fill(
                        sharp,
                        s.whole.as_flattened(),
                        film.size,
                        room.as_flattened_mut(),
                        threads,
                    );
                }
                reel = Some((film.size, room));
            }
        }
        let (w, h) = live::size(raw, look.turns);
        let new = self.fit.unwrap_or((w, h));
        let need_analysis = self.pano.is_some()
            || self.wish.motion
            || (self.wish.scan && self.count.is_multiple_of(6))
            || (self.wish.level && self.count.is_multiple_of(4));

        if let Some(file) = &mut self.frame {
            file.write(new.0, new.1, |pixels| {
                if let Some((size, reel)) = &reel {
                    fit::fill(*size, reel.as_flattened(), new, pixels, threads);
                } else if new == (w, h) {
                    live::develop(raw, look, m, pixels, threads);
                } else {
                    // Half the detail is plenty, unless the picture is enlarged
                    let small = w * 10 < new.0 * 7;
                    let from = if small { sharp } else { (w, h) };
                    s.whole.resize(from.0 * from.1, [0; 4]);
                    if small {
                        fine::develop(raw, look, m, &mut s.room, &mut s.whole, threads);
                    } else {
                        live::develop(raw, look, m, s.whole.as_flattened_mut(), threads);
                    }
                    fit::fill(from, s.whole.as_flattened(), new, pixels, threads);
                }
                if need_analysis {
                    s.live_bgrx.clear();
                    s.live_bgrx.extend_from_slice(pixels);
                    s.live_dim = new;
                }
                if mirror {
                    live::mirror(new.0, pixels);
                }
            })?;
        } else {
            let mut p = develop::develop_metered(raw, look, m, self.step);
            if need_analysis {
                s.live_bgrx.clear();
                s.live_bgrx.reserve(p.width * p.height * 4);
                for rgb in p.rgb.as_chunks::<3>().0 {
                    s.live_bgrx
                        .extend_from_slice(&[rgb[2], rgb[1], rgb[0], 255]);
                }
                s.live_dim = (p.width, p.height);
            }
            if mirror {
                p.mirror_horizontal();
            }
            self.show(&p)?;
        }

        // Motion Photo ring buffer (store compact upright frames when enabled)
        if self.wish.motion && self.wish.mode == Mode::Photo && !self.studio.live_bgrx.is_empty() {
            let (lw, lh) = self.studio.live_dim;
            let pix: Vec<[u8; 4]> = self
                .studio
                .live_bgrx
                .as_chunks::<4>()
                .0
                .iter()
                .map(|c| [c[0], c[1], c[2], 255])
                .collect();
            if self.studio.motion_ring.len() >= MOTION_KEEP {
                self.studio.motion_ring.pop_front();
            }
            self.studio.motion_ring.push_back((lw, lh, pix));
        }

        let took = since.elapsed();
        if took > LATE {
            self.studio.late = self.studio.late.saturating_add(1);
        }
        if let (Some(film), Some((_, room))) = (&mut self.film, reel) {
            film.add(room)?;
        }
        self.count += 1;
        Ok(())
    }

    /// Runs live panorama sweep, QR/document scan, and horizon level telemetry on the latest frame.
    fn analyse_live(&mut self) -> Result<(), String> {
        let (lw, lh) = self.studio.live_dim;
        if lw == 0 || lh == 0 || self.studio.live_bgrx.len() < lw * lh * 4 {
            return Ok(());
        }

        // 1. Active Panorama sweep tracking
        if let Some(pano) = &mut self.pano {
            let prog = pano.push(lw, lh, &self.studio.live_bgrx);
            self.say(&json!({
                "event": "pano",
                "active": true,
                "frames": prog.frames,
                "progress": (prog.progress * 100.0).round() / 100.0,
                "shift_x": (prog.shift_x * 100.0).round() / 100.0,
                "drift_y": (prog.drift_y * 100.0).round() / 100.0
            }))?;
            if prog.full {
                self.stop_pano()?;
            }
            return Ok(());
        }

        // 2. Live horizon level reading every 4 frames
        if self.wish.level && self.count.is_multiple_of(4) {
            let r = self.studio.horizon.update(lw, lh, &self.studio.live_bgrx);
            let changed = self
                .studio
                .last_angle
                .is_none_or(|prev| (prev - r.angle).abs() >= 0.4);
            if changed {
                self.studio.last_angle = Some(r.angle);
                self.say(&json!({"event": "level", "angle": r.angle, "source": r.source}))?;
            }
        }

        // 3. Live QR / Document scanner every 6 frames (not during video recording)
        if self.wish.scan && self.film.is_none() && self.count.is_multiple_of(6) {
            let found = scan::inspect(lw, lh, &self.studio.live_bgrx);
            match found {
                Some(det) => {
                    self.studio.scan_misses = 0;
                    if self.studio.last_scan.as_ref() != Some(&det) {
                        let ev = match &det {
                            Detection::Qr { text, bounds } => json!({
                                "event": "scan",
                                "kind": "qr",
                                "text": text,
                                "label": text,
                                "bounds": bounds
                            }),
                            Detection::Document { bounds } => json!({
                                "event": "scan",
                                "kind": "document",
                                "label": "Document detected",
                                "bounds": bounds
                            }),
                        };
                        self.studio.last_scan = Some(det);
                        self.say(&ev)?;
                    }
                }
                None => {
                    if self.studio.last_scan.is_some() {
                        self.studio.scan_misses = self.studio.scan_misses.saturating_add(1);
                        if self.studio.scan_misses >= 3 {
                            self.studio.last_scan = None;
                            self.studio.scan_misses = 0;
                            self.say(&json!({"event": "scan", "kind": "none"}))?;
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// Shows live pictures, and records them when asked, until a command needs something else.
    fn watch(
        &mut self,
        source: &mut dyn Source,
        eye: &dyn Eye,
        commands: &Receiver<String>,
    ) -> Result<Stop, String> {
        let (look, mirror, rate) = (eye.look(), eye.mirror(), self.wish.rate());
        let mut told = false;
        self.studio.pace = Pace::new();
        loop {
            let mut asks = std::mem::take(&mut self.wish.later);
            asks.extend(self.hear(commands)?);
            let mut photo = None;
            for ask in asks {
                match (ask, self.film.is_some()) {
                    (Ask::Quit, _) => return Ok(Stop::End(Next::Quit)),
                    (Ask::Lens(name), false) => return Ok(Stop::End(Next::Lens(name))),
                    (Ask::Lens(_), true) => self.complain("Stop the video first")?,
                    (Ask::PanoStart, false) => {
                        if self.pano.is_none() {
                            self.start_pano()?;
                        }
                    }
                    (Ask::PanoStop, false) => {
                        if self.pano.is_some() {
                            self.stop_pano()?;
                        }
                    }
                    (Ask::Photo(path), _) => {
                        if self.wish.mode == Mode::Panorama && self.film.is_none() {
                            if self.pano.is_some() {
                                self.stop_pano()?;
                            } else {
                                self.start_pano()?;
                            }
                        } else {
                            photo = photo.or(Some(path));
                        }
                    }
                    (Ask::Record, false) => self.open_film()?,
                    (Ask::Pause, true) => {
                        if let Some(film) = &mut self.film {
                            film.pause();
                            self.say(&json!({"event": "paused", "paused": true}))?;
                        }
                    }
                    (Ask::Resume, true) => {
                        if let Some(film) = &mut self.film {
                            film.resume();
                            self.say(&json!({"event": "paused", "paused": false}))?;
                        }
                    }
                    (Ask::Stop, true) => self.close_film()?,
                    (Ask::Stop, false) => {
                        if self.pano.is_some() {
                            self.stop_pano()?;
                        }
                    }
                    (Ask::Record, true)
                    | (Ask::Pause, false)
                    | (Ask::Resume, false)
                    | (Ask::PanoStart, true)
                    | (Ask::PanoStop, true) => {}
                }
            }
            while let Some(v) = self.shots.news() {
                self.say(&v)?;
            }
            if self.film.is_none() && self.pano.is_none() {
                if let Some(path) = photo.take() {
                    if !self.wish.wants_flash(self.studio.dark) || !self.torch.there {
                        return Ok(Stop::Photo(path));
                    }
                    if self.studio.wanted.is_none() {
                        self.studio.wanted = Some(path);
                        self.studio.flash = Some(0);
                        self.torch.set(true);
                        self.studio.auto.look_again();
                    }
                }
                if self.wish.rate() != rate {
                    return Ok(Stop::Again);
                }
            }
            if self.studio.flash.is_none() {
                let on = self.wish.wants_torch();
                if on != self.torch.is_on() {
                    self.torch.set(on);
                }
            }
            if self.count.is_multiple_of(8) {
                (self.allowed)()?;
            }

            let raw = source.frame()?;
            let since = Instant::now();
            let size = (raw.width, raw.height);
            // Nearer and further in small steps, whatever the finger does
            let (was, want) = (self.studio.zoom, self.wish.zoom);
            self.studio.zoom = if (want / was).ln().abs() < 0.01 {
                want
            } else {
                was * (want / was).powf(0.4)
            };
            let mut part = self.part(size, look.turns, self.studio.zoom);
            // Real-time Electronic Image Stabilisation (EIS) during video mode
            if self.wish.mode == Mode::Video && self.wish.eis {
                part = self.studio.stabiliser.stabilise(&raw, look.black, part);
            }
            if let Some(at) = self.wish.touched.take() {
                let (x, y) = on_sensor(at, look.turns, mirror);
                self.wish.spot = Some((
                    (part.x as f32 + x * part.width as f32) / size.0 as f32,
                    (part.y as f32 + y * part.height as f32) / size.1 as f32,
                ));
                self.studio.auto.look_again();
            }
            let cut = ((part.width, part.height) != size)
                .then(|| raw.part(part, std::mem::take(&mut self.studio.cut)));
            let seen = cut.as_ref().unwrap_or(&raw);
            let spot = self.spot(part, size);
            let m = develop::meter_at(seen, look.black, spot);
            let here = self.look_at(source, m, look, spot.is_some())?;
            self.tell_dark(source)?;
            self.picture(seen, &here, &m, mirror)?;
            if !told {
                told = true;
                if let Some(path) = self.frame.as_ref().map(|f| f.path().to_owned()) {
                    let ms = self.began.elapsed().as_millis() as u64;
                    self.say(&json!({"event": "live", "path": path, "after_ms": ms}))?;
                }
            }
            self.analyse_live()?;

            if let (Some(path), true) = (photo, self.film.is_some()) {
                // A photo out of a running video has the video's pixels: the video goes on
                if self.shots.is_full() {
                    self.complain("One moment: the last photos are still being saved")?;
                } else {
                    self.taken += 1;
                    self.shots.add(Shot {
                        id: self.taken,
                        raw: seen.clone(),
                        look: here,
                        meter: m,
                        path,
                        when: SystemTime::now(),
                        since,
                        extras: Extras {
                            mode: "video",
                            ..Extras::default()
                        },
                    })?;
                    self.say(&json!({"event": "shutter", "photo": self.taken, "took_ms": 0}))?;
                }
            }
            // Their memory, for the next
            if let Some(cut) = cut {
                self.studio.cut = cut.data;
            }
            source.done(raw);
            self.look_after_film()?;
            self.tell_pace(since.elapsed())?;
            if let Some(n) = self.studio.flash {
                self.studio.flash = Some(n + 1);
                // The lamp is in the picture and the light has settled, or it never will
                if n >= 5 && self.studio.auto.settled() || n >= 30 {
                    return Ok(Stop::Photo(self.studio.wanted.take().flatten()));
                }
            }
        }
    }

    fn look_after_film(&mut self) -> Result<(), String> {
        let Some(film) = &self.film else {
            return Ok(());
        };
        if film.is_full() {
            // The next part follows at once
            self.close_film()?;
            return self.open_film();
        }
        if self.count.is_multiple_of(32) && sys::room(&self.photos).is_some_and(|r| r < ROOM.1) {
            self.close_film()?;
            return self.complain("The phone is full, so the video ended here");
        }
        Ok(())
    }

    /// Says when it becomes dark or light: an automatic flash shows that it would go off.
    fn tell_dark(&mut self, source: &dyn Source) -> Result<(), String> {
        let (Some(m), true) = (self.studio.meter, self.studio.flash.is_none()) else {
            return Ok(());
        };
        let (seconds, gain) = source.now();
        let need = seconds * gain * needs(&m, self.wish.ev);
        let dark = match self.studio.dark {
            Some(true) => need > DARK * 0.7,
            _ => need > DARK,
        };
        if source.light().is_some() && self.studio.auto.settled() && self.studio.dark != Some(dark)
        {
            self.studio.dark = Some(dark);
            return self.say(&json!({"event": "light", "dark": dark}));
        }
        Ok(())
    }

    fn tell_pace(&mut self, took: Duration) -> Result<(), String> {
        let p = &mut self.studio.pace;
        p.frames += 1;
        p.spent += took;
        p.worst = p.worst.max(took);
        let all = p.since.elapsed();
        if !self.timing || all < Duration::from_secs(2) {
            return Ok(());
        }
        let ms = |d: Duration| (d.as_secs_f64() * 1e4).round() / 10.0;
        let v = json!({"event": "pace", "a_second": (f64::from(p.frames) / all.as_secs_f64() * 10.0).round() / 10.0,
                       "each_ms": ms(p.spent / p.frames), "worst_ms": ms(p.worst), "zoom": self.studio.zoom,
                       "exposure": self.studio.meter.map(|m| m.mean), "lift": self.studio.lift});
        self.studio.pace = Pace::new();
        self.say(&v)
    }
}
