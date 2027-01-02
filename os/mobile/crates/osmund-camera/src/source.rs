//! Where frames come from: a real lens, or a saved raw frame when there is no camera.

use crate::develop::Look;
use crate::exposure::{self, Exposure, GainCurve, Limits};
use crate::lens::{Found, Lens};
use crate::media;
use crate::raw::{self, Bayer, Packing, Raw};
use crate::sys::Device;
use crate::v4l2::{self, Control, Shape, Stream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_secs(3);
/// Lamps on the UK's mains flicker a hundred times a second
const FLICKER: f32 = 0.01;

pub trait Source {
    fn frame(&mut self) -> Result<Raw, String>;
    /// Gives a frame back whose memory can be used for the next one.
    fn done(&mut self, _: Raw) {}
    /// What the light is set to, and how far it can go. None for a camera that looks after itself.
    fn light(&self) -> Option<(Exposure, Limits)> {
        None
    }
    /// Sets the light for the frames to come.
    fn expose(&mut self, _: Exposure) -> Result<(), String> {
        Ok(())
    }
    /// Seconds of light and amplification now
    fn now(&self) -> (f32, f32);
}

/// What the camera is started for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Half the size, thirty times a second
    Live,
    /// All the sensor has
    Photo,
}

/// Something that can be started again and again: a lens, or a saved frame that stands in for one.
pub trait Eye {
    fn name(&self) -> &str;
    fn look(&self) -> Look {
        Look::default()
    }
    /// It faces you
    fn mirror(&self) -> bool {
        false
    }
    /// Starts it with a light setting carried over from before. `longest` is the longest a frame may take.
    fn start(
        &self,
        kind: Kind,
        light: Option<(f32, f32)>,
        longest: f32,
    ) -> Result<Box<dyn Source + '_>, String>;
}

/// The open parts of a lens.
pub struct Camera {
    media: Device,
    found: Found,
    /// Each part's open device file, video node last
    parts: Vec<(u32, Device)>,
    video: PathBuf,
    lens: Lens,
    /// The sensor's own test picture instead of the room: 0 none, 2 colour bars
    pub pattern: i32,
}

impl Camera {
    pub fn open(lens: &Lens, found: Found) -> Result<Self, String> {
        let open = |p: &Path| Device::open(p).map_err(|e| format!("{}: {e}", p.display()));
        let file = |id: u32| {
            let part = found.graph.part(id).ok_or("a part that isn't there")?;
            let node = part
                .node
                .ok_or_else(|| format!("{} has no device file", part.name))?;
            media::node_file("/sys".as_ref(), "/dev".as_ref(), node)
        };
        let mut parts = Vec::new();
        for l in &found.route {
            parts.push((l.from.0, open(&file(l.from.0)?)?));
        }
        let video = file(found.route.last().ok_or("no way to a video node")?.to.0)?;
        Ok(Self {
            media: open(&found.media)?,
            found,
            parts,
            video,
            lens: lens.clone(),
            pattern: 0,
        })
    }

    /// Starts it at one of the sensor's sizes, with a light setting carried over from before.
    /// `longest` is the longest a frame may take, in seconds.
    pub fn begin(
        &self,
        size: (usize, usize),
        carry: Option<(f32, f32)>,
        longest: f32,
    ) -> Result<Live<'_>, String> {
        let l = &self.lens;
        self.found.graph.connect(&self.media, &self.found.route)?;
        for link in &self.found.route {
            for (id, pad) in [link.from, link.to] {
                if let Some((_, d)) = self.parts.iter().find(|p| p.0 == id) {
                    let name = || self.found.graph.part(id).map_or("?", |p| p.name.as_str());
                    v4l2::set_pad(d, pad, size, l.bus_code)
                        .map_err(|e| format!("{} {e}", name()))?;
                }
            }
        }
        // Opened anew each time: a video node keeps one owner's buffers
        let video =
            Device::open(&self.video).map_err(|e| format!("{}: {e}", self.video.display()))?;
        let bad = |e: String| format!("{} {e}", self.video.display());
        v4l2::check_capture(&video).map_err(bad)?;
        let shape = v4l2::set_video(&video, size, l.fourcc).map_err(bad)?;
        if shape.stride < l.packing.line(size.0) {
            return Err(bad(format!("gives {} bytes a line, too few", shape.stride)));
        }

        let sensor = &self.parts.first().ok_or("no sensor")?.1;
        let light = Light::set_up(sensor, size, carry, longest, l.gain)?;
        if let Ok(Some(p)) = v4l2::control(sensor, v4l2::TEST_PATTERN) {
            v4l2::set(sensor, p, self.pattern).map_err(|e| format!("test picture: {e}"))?;
        }
        let stream = Stream::start(video).map_err(|e| format!("can't start the camera: {e}"))?;
        Ok(Live {
            light,
            stream,
            shape,
            bayer: l.bayer,
            packing: l.packing,
            bytes: Vec::new(),
            old: Vec::new(),
        })
    }
}

impl Eye for Camera {
    fn name(&self) -> &str {
        self.lens.name
    }
    fn look(&self) -> Look {
        Look {
            black: self.lens.black,
            turns: self.lens.turns,
            ..Look::default()
        }
    }
    fn mirror(&self) -> bool {
        self.lens.mirror
    }
    fn start(
        &self,
        kind: Kind,
        light: Option<(f32, f32)>,
        longest: f32,
    ) -> Result<Box<dyn Source + '_>, String> {
        let size = match kind {
            Kind::Live => self.lens.live,
            Kind::Photo => self.lens.photo,
        };
        Ok(Box::new(self.begin(size, light, longest)?))
    }
}

/// How many blank lines make a frame last as long as allowed.
pub fn blank_lines(line: f32, height: usize, longest: f32) -> i32 {
    (longest / line) as i32 - height as i32
}

/// The sensor's shutter and amplifier.
struct Light<'a> {
    sensor: &'a Device,
    line: f32,
    now: Exposure,
    limits: Limits,
    lines: Control,
    codes: Control,
    curve: GainCurve,
}

impl<'a> Light<'a> {
    /// None for a sensor without these settings: it looks after itself.
    fn set_up(
        sensor: &'a Device,
        size: (usize, usize),
        carry: Option<(f32, f32)>,
        longest: f32,
        curve: GainCurve,
    ) -> Result<Option<Self>, String> {
        let bad = |what: &'static str| move |e: std::io::Error| format!("{what}: {e}");
        let find = |id| v4l2::control(sensor, id).map_err(bad("the sensor's settings"));
        let (Some(blank), Some(_), Some(_)) = (
            find(v4l2::VBLANK)?,
            find(v4l2::EXPOSURE)?,
            find(v4l2::ANALOGUE_GAIN)?,
        ) else {
            return Ok(None);
        };
        let rate = sensor
            .wide_value(v4l2::PIXEL_RATE)
            .map_err(bad("pixel rate"))?
            .max(1);
        let gap = sensor.wide_value(v4l2::HBLANK).map_err(bad("line time"))?;
        let line = (size.0 as i64 + gap) as f32 / rate as f32;
        // Longer frames leave room for longer exposures, so the exposure's limit is asked after
        v4l2::set(sensor, blank, blank_lines(line, size.1, longest)).map_err(bad("frame time"))?;
        let (Some(lines), Some(codes)) = (find(v4l2::EXPOSURE)?, find(v4l2::ANALOGUE_GAIN)?) else {
            return Ok(None);
        };

        let limits = Limits {
            max_lines: lines.max as f32,
            max_gain: curve.gain(codes.max),
            flicker: FLICKER / line,
        };
        let (seconds, gain) = carry.unwrap_or((0.01, 2.0));
        let total = seconds / line * gain;
        let now = exposure::split(total.max(lines.min.max(1) as f32), limits);
        let mut light = Self {
            sensor,
            line,
            now,
            limits,
            lines,
            codes,
            curve,
        };
        light.apply(now)?;
        Ok(Some(light))
    }

    fn apply(&mut self, e: Exposure) -> Result<(), String> {
        v4l2::set(self.sensor, self.lines, e.lines.round() as i32)
            .map_err(|e| format!("exposure: {e}"))?;
        v4l2::set(self.sensor, self.codes, self.curve.code(e.gain))
            .map_err(|e| format!("gain: {e}"))?;
        self.now = e;
        Ok(())
    }
}

/// A lens that is sending pictures.
pub struct Live<'a> {
    // First, so that it stops before anything else goes
    stream: Stream,
    light: Option<Light<'a>>,
    shape: Shape,
    bayer: Bayer,
    packing: Packing,
    bytes: Vec<u8>,
    /// The memory of the last frame that was given back
    old: Vec<u16>,
}

impl Source for Live<'_> {
    fn frame(&mut self) -> Result<Raw, String> {
        self.stream
            .next(WAIT, &mut self.bytes)
            .map_err(|e| e.to_string())?;
        let s = self.shape;
        let old = std::mem::take(&mut self.old);
        self.packing
            .unpack(old, &self.bytes, s.width, s.height, s.stride, self.bayer)
    }

    fn done(&mut self, raw: Raw) {
        self.old = raw.data;
    }

    fn light(&self) -> Option<(Exposure, Limits)> {
        self.light.as_ref().map(|l| (l.now, l.limits))
    }

    fn expose(&mut self, e: Exposure) -> Result<(), String> {
        self.light.as_mut().map_or(Ok(()), |l| l.apply(e))
    }

    fn now(&self) -> (f32, f32) {
        self.light
            .as_ref()
            .map_or((0.01, 1.0), |l| (l.now.lines * l.line, l.now.gain))
    }
}

/// One saved raw frame that stands in for a lens. A large one is made half the size for the live picture, as the
/// sensor does.
///
/// With `real`, it is as slow as the phone's sensor and answers like it: time to start, a few frames until a new light
/// setting shows, pictures that get brighter and darker. So the program's waits can be measured without the phone.
pub struct Saved {
    name: String,
    mirror: bool,
    full: Raw,
    live: Raw,
    pause: Duration,
    real: bool,
}

/// The phone's sensor: the time to start it, and frames until a new setting shows
const STARTING: Duration = Duration::from_millis(135);
const LAG: usize = 3;
/// The light the saved frame was taken with, and the time a line takes, as far as a pretended sensor needs them
const TAKEN: f32 = 0.02 * 4.0;
const LINE: f32 = 10e-6;

impl Saved {
    pub fn new(full: Raw, pause: Duration, real: bool) -> Self {
        let live = if full.width > 2016 {
            full.half()
        } else {
            full.clone()
        };
        Self {
            name: "0.7x".to_owned(),
            mirror: false,
            full,
            live,
            pause,
            real,
        }
    }

    pub fn with_lens(mut self, name: impl Into<String>, mirror: bool) -> Self {
        self.name = name.into();
        self.mirror = mirror;
        self
    }

    pub fn read(
        path: &Path,
        size: (usize, usize),
        stride: usize,
        bayer: Bayer,
        real: bool,
    ) -> Result<Self, String> {
        let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let raw = raw::unpack10(&bytes, size.0, size.1, stride, bayer)?;
        Ok(Self::new(raw, Duration::from_micros(33_333), real))
    }
}

impl Eye for Saved {
    fn name(&self) -> &str {
        &self.name
    }
    fn mirror(&self) -> bool {
        self.mirror
    }
    fn start(
        &self,
        kind: Kind,
        light: Option<(f32, f32)>,
        longest: f32,
    ) -> Result<Box<dyn Source + '_>, String> {
        let raw = match kind {
            Kind::Live => &self.live,
            Kind::Photo => &self.full,
        };
        let limits = Limits {
            max_lines: longest / LINE,
            max_gain: 16.0,
            flicker: FLICKER / LINE,
        };
        let (seconds, gain) = light.unwrap_or((0.01, 2.0));
        let now = exposure::split(seconds * gain / LINE, limits);
        if self.real {
            std::thread::sleep(STARTING);
        }
        Ok(Box::new(Replay {
            raw,
            pause: if self.real {
                self.pause.max(Duration::from_secs_f32(longest))
            } else {
                self.pause
            },
            due: Instant::now(),
            real: self.real,
            now,
            limits,
            shown: vec![now.total(); LAG],
            old: Vec::new(),
        }))
    }
}

struct Replay<'a> {
    raw: &'a Raw,
    pause: Duration,
    due: Instant,
    real: bool,
    now: Exposure,
    limits: Limits,
    /// Settings on their way into the picture
    shown: Vec<f32>,
    old: Vec<u16>,
}

impl Source for Replay<'_> {
    fn frame(&mut self) -> Result<Raw, String> {
        // At the sensor's own pace: whoever is too slow misses frames
        self.due += self.pause;
        while self.due < Instant::now() && !self.pause.is_zero() {
            self.due += self.pause;
        }
        std::thread::sleep(self.due.saturating_duration_since(Instant::now()));
        let mut data = std::mem::take(&mut self.old);
        data.clear();
        if self.real {
            self.shown.push(self.now.total());
            let light = (self.shown.remove(0) * LINE / TAKEN * 256.0) as u32;
            let table: Vec<u16> = (0..1024u32)
                .map(|v| (64 + ((v.saturating_sub(64) * light) >> 8)).min(1023) as u16)
                .collect();
            data.extend(self.raw.data.iter().map(|v| table[usize::from(v & 1023)]));
        } else {
            data.extend_from_slice(&self.raw.data);
        }
        Ok(Raw {
            data,
            width: self.raw.width,
            height: self.raw.height,
            bayer: self.raw.bayer,
        })
    }
    fn done(&mut self, raw: Raw) {
        self.old = raw.data;
    }
    fn light(&self) -> Option<(Exposure, Limits)> {
        self.real.then_some((self.now, self.limits))
    }
    fn expose(&mut self, e: Exposure) -> Result<(), String> {
        self.now = e;
        Ok(())
    }
    fn now(&self) -> (f32, f32) {
        (self.now.lines * LINE, self.now.gain)
    }
}
