//! Where frames come from: a real lens, or a saved raw frame when there is no camera.

use crate::develop::Meter;
use crate::exposure::{self, Exposure, Limits};
use crate::lens::{Found, Lens};
use crate::media;
use crate::raw::{self, Bayer, Packing, Raw};
use crate::sys::Device;
use crate::v4l2::{self, Control, Shape, Stream};
use std::path::{Path, PathBuf};
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(3);

pub trait Source {
    fn frame(&mut self) -> Result<Raw, String>;
    /// Gives a frame back whose memory can be used for the next one.
    fn done(&mut self, _: Raw) {}
    /// Sets the exposure for the frames to come from what the last one looked like. True when
    /// it changed something.
    fn adjust(&mut self, m: &Meter, ev: f32) -> Result<bool, String>;
    /// Seconds of light and amplification now
    fn now(&self) -> (f32, f32);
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
    pub fn start(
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
        let light = Light::set_up(sensor, size, carry, longest)?;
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
}

impl<'a> Light<'a> {
    /// None for a sensor without these settings: it looks after itself.
    fn set_up(
        sensor: &'a Device,
        size: (usize, usize),
        carry: Option<(f32, f32)>,
        longest: f32,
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
            max_gain: exposure::sony_gain(codes.max),
        };
        let (seconds, gain) = carry.unwrap_or((0.01, 2.0));
        let total = seconds / line * gain;
        let first = total.clamp(lines.min.max(1) as f32, limits.max_lines);
        let now = Exposure {
            lines: first,
            gain: (total / first).clamp(1.0, limits.max_gain),
        };
        let mut light = Self {
            sensor,
            line,
            now,
            limits,
            lines,
            codes,
        };
        light.apply(now)?;
        Ok(Some(light))
    }

    fn apply(&mut self, e: Exposure) -> Result<(), String> {
        v4l2::set(self.sensor, self.lines, e.lines.round() as i32)
            .map_err(|e| format!("exposure: {e}"))?;
        v4l2::set(self.sensor, self.codes, exposure::sony_code(e.gain))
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

    fn adjust(&mut self, m: &Meter, ev: f32) -> Result<bool, String> {
        let Some(light) = &mut self.light else {
            return Ok(false);
        };
        let next = exposure::next(light.now, m, ev, light.limits);
        if next == light.now {
            return Ok(false);
        }
        light.apply(next)?;
        Ok(true)
    }

    fn now(&self) -> (f32, f32) {
        self.light
            .as_ref()
            .map_or((0.01, 1.0), |l| (l.now.lines * l.line, l.now.gain))
    }
}

/// Shows one saved raw frame again and again.
pub struct Saved {
    pub raw: Raw,
    pub pause: Duration,
}

impl Saved {
    pub fn read(
        path: &std::path::Path,
        size: (usize, usize),
        stride: usize,
        bayer: Bayer,
    ) -> Result<Self, String> {
        let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(Self {
            raw: raw::unpack10(&bytes, size.0, size.1, stride, bayer)?,
            pause: Duration::from_millis(33),
        })
    }
}

impl Source for Saved {
    fn frame(&mut self) -> Result<Raw, String> {
        std::thread::sleep(self.pause);
        Ok(self.raw.clone())
    }
    fn adjust(&mut self, _: &Meter, _: f32) -> Result<bool, String> {
        Ok(false)
    }
    fn now(&self) -> (f32, f32) {
        (0.01, 1.0)
    }
}
