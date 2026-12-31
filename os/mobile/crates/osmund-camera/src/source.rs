//! Where frames come from: a real lens, or a saved raw frame when there is no camera.

use crate::develop::Meter;
use crate::exposure::{self, Exposure, Limits};
use crate::lens::{Lens, Nodes};
use crate::raw::{self, Bayer, Raw};
use crate::v4l2::{self, Control, Device, Shape, Stream};
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(3);

pub trait Source {
    fn frame(&mut self) -> Result<Raw, String>;
    /// Sets the exposure for the frames to come from what the last one looked like. True when
    /// it changed something.
    fn adjust(&mut self, m: &Meter, ev: f32) -> Result<bool, String>;
    /// Seconds of light and amplification now
    fn now(&self) -> (f32, f32);
}

/// The device files of a lens.
pub struct Camera {
    sensor: Device,
    receiver: Device,
    video: Device,
    lens: &'static Lens,
}

impl Camera {
    pub fn new(lens: &'static Lens, nodes: &Nodes) -> Self {
        Self {
            sensor: Device::new(&nodes.sensor),
            receiver: Device::new(&nodes.receiver),
            video: Device::new(&nodes.video),
            lens,
        }
    }

    pub fn with_tool(lens: &'static Lens, nodes: &Nodes, tool: &std::path::Path) -> Self {
        let d = |n: &std::path::Path| Device::with_tool(n, tool.to_owned());
        Self {
            sensor: d(&nodes.sensor),
            receiver: d(&nodes.receiver),
            video: d(&nodes.video),
            lens,
        }
    }

    /// Starts it at one of the sensor's sizes, with a light setting carried over from before.
    /// `longest` is the longest a frame may take, in seconds.
    pub fn start(
        &self,
        size: (usize, usize),
        carry: Option<(f32, f32)>,
        longest: f32,
    ) -> Result<Live, String> {
        let l = self.lens;
        self.sensor.set_pad(size, l.bus_code)?;
        self.receiver.set_pad(size, l.bus_code)?;
        let shape = self.video.set_format(size, l.fourcc)?;

        let find = |all: &[Control], id: u32| {
            all.iter()
                .find(|c| c.id == id)
                .cloned()
                .ok_or_else(|| format!("the sensor has no control {id:#x}"))
        };
        let all = self.sensor.controls()?;
        let rate = find(&all, v4l2::PIXEL_RATE)?.value.max(1);
        let line = (size.0 as i64 + find(&all, v4l2::HBLANK)?.value) as f32 / rate as f32;
        // Longer frames leave room for longer exposures
        let blank = find(&all, v4l2::VBLANK)?;
        let mut first = vec![(&blank, (longest / line) as i64 - size.1 as i64)];
        let pattern = find(&all, v4l2::TEST_PATTERN).ok();
        if let Some(p) = &pattern {
            first.push((p, 0));
        }
        self.sensor.set(&first)?;
        // The exposure's limit moved with the frame time
        let all = self.sensor.controls()?;
        let (lines, codes) = (
            find(&all, v4l2::EXPOSURE)?,
            find(&all, v4l2::ANALOGUE_GAIN)?,
        );

        let limits = Limits {
            max_lines: lines.max as f32,
            max_gain: exposure::sony_gain(codes.max as i32),
        };
        let (seconds, gain) = carry.unwrap_or((0.01, 2.0));
        let total = seconds / line * gain;
        let first = total.clamp(lines.min.max(1) as f32, limits.max_lines);
        let now = Exposure {
            lines: first,
            gain: (total / first).clamp(1.0, limits.max_gain),
        };
        let mut live = Live {
            sensor: self.sensor.clone(),
            stream: None,
            shape,
            bayer: l.bayer,
            line,
            now,
            limits,
            lines,
            codes,
        };
        live.apply(now)?;
        live.stream = Some(self.video.stream(shape.bytes)?);
        Ok(live)
    }
}

/// A lens that is sending pictures.
pub struct Live {
    sensor: Device,
    stream: Option<Stream>,
    shape: Shape,
    bayer: Bayer,
    line: f32,
    now: Exposure,
    limits: Limits,
    lines: Control,
    codes: Control,
}

impl Live {
    fn apply(&mut self, e: Exposure) -> Result<(), String> {
        let code = exposure::sony_code(e.gain).into();
        self.sensor
            .set(&[(&self.lines, e.lines.round() as i64), (&self.codes, code)])?;
        self.now = e;
        Ok(())
    }
}

impl Source for Live {
    fn frame(&mut self) -> Result<Raw, String> {
        let bytes = self
            .stream
            .as_mut()
            .ok_or("the camera isn't running")?
            .next(WAIT)?;
        raw::unpack10(
            &bytes,
            self.shape.width,
            self.shape.height,
            self.shape.stride,
            self.bayer,
        )
    }

    fn adjust(&mut self, m: &Meter, ev: f32) -> Result<bool, String> {
        let next = exposure::next(self.now, m, ev, self.limits);
        if next == self.now {
            return Ok(false);
        }
        self.apply(next)?;
        Ok(true)
    }

    fn now(&self) -> (f32, f32) {
        (self.now.lines * self.line, self.now.gain)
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
