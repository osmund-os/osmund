//! Sensors, receivers and video nodes: their settings, formats and pictures (Video4Linux2).

use crate::sys::{
    self, Buffer, Capability, Device, Format, Mapping, PadFormat, Plain, Query, Value,
};
use std::io;
use std::time::{Duration, Instant};

pub const EXPOSURE: u32 = 0x0098_0911;
pub const VBLANK: u32 = 0x009e_0901;
pub const HBLANK: u32 = 0x009e_0902;
pub const ANALOGUE_GAIN: u32 = 0x009e_0903;
pub const PIXEL_RATE: u32 = 0x009f_0902;
pub const TEST_PATTERN: u32 = 0x009f_0903;

const DISABLED: u32 = 1;
const FIELD_NONE: u32 = 1;
const RAW_COLOURS: u32 = 11;
const ACTIVE: u32 = 1;
const CAN_CAPTURE: u32 = 1;
const CAN_STREAM: u32 = 1 << 26;
const BROKEN: u32 = 0x40;

/// The limits of one setting.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Control {
    pub id: u32,
    pub min: i32,
    pub max: i32,
}

/// The size and line length the driver settled on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shape {
    pub width: usize,
    pub height: usize,
    pub stride: usize,
    pub bytes: usize,
}

/// A setting's limits, or None when the device doesn't have it.
pub fn control(d: &Device, id: u32) -> io::Result<Option<Control>> {
    let mut q = Query {
        id,
        ..Query::zero()
    };
    match d.call(&sys::QUERYCTRL, &mut q) {
        Ok(()) if q.flags & DISABLED != 0 => Ok(None),
        Ok(()) => Ok(Some(Control {
            id,
            min: q.min,
            max: q.max,
        })),
        // Unknown setting, or a part with none at all
        Err(e) if matches!(e.raw_os_error(), Some(libc::EINVAL | libc::ENOTTY)) => Ok(None),
        Err(e) => Err(e),
    }
}

pub fn set(d: &Device, c: Control, value: i32) -> io::Result<()> {
    d.call(
        &sys::S_CTRL,
        &mut Value {
            id: c.id,
            value: value.clamp(c.min, c.max),
        },
    )
}

/// Sets the picture at one pad of a sensor or receiver. The driver must take it as it is.
pub fn set_pad(d: &Device, pad: u16, size: (usize, usize), code: u32) -> Result<(), String> {
    let mut f = PadFormat {
        which: ACTIVE,
        pad: pad.into(),
        width: size.0 as u32,
        height: size.1 as u32,
        code,
        field: FIELD_NONE,
        colorspace: RAW_COLOURS,
        ..PadFormat::zero()
    };
    d.call(&sys::PAD_FORMAT, &mut f)
        .map_err(|e| e.to_string())?;
    if (f.width as usize, f.height as usize, f.code) != (size.0, size.1, code) {
        return Err(format!(
            "offers {}x{} (code {:#x}), not {}x{} ({code:#x})",
            f.width, f.height, f.code, size.0, size.1
        ));
    }
    Ok(())
}

/// Is this a node pictures can be read from?
pub fn check_capture(d: &Device) -> Result<(), String> {
    let mut c = Capability::zero();
    d.call(&sys::QUERYCAP, &mut c).map_err(|e| e.to_string())?;
    if c.here & (CAN_CAPTURE | CAN_STREAM) != CAN_CAPTURE | CAN_STREAM {
        return Err("doesn't give pictures".to_owned());
    }
    Ok(())
}

pub fn set_video(d: &Device, size: (usize, usize), fourcc: [u8; 4]) -> Result<Shape, String> {
    let want = Format {
        width: size.0 as u32,
        height: size.1 as u32,
        fourcc: u32::from_le_bytes(fourcc),
        field: FIELD_NONE,
        // The same as at the pads: some drivers refuse to start when the two ends differ
        colorspace: RAW_COLOURS,
        ..Format::zero()
    };
    let got = d.set_format(want).map_err(|e| e.to_string())?;
    let s = Shape {
        width: got.width as usize,
        height: got.height as usize,
        stride: got.stride as usize,
        bytes: got.bytes as usize,
    };
    if got.fourcc != want.fourcc || (s.width, s.height) != size {
        let name = String::from_utf8_lossy(&got.fourcc.to_le_bytes()).into_owned();
        return Err(format!(
            "offers {}x{} as {name}, not {}x{}",
            s.width, s.height, size.0, size.1
        ));
    }
    if s.stride == 0 || s.bytes < s.stride * s.height || s.bytes > 256 << 20 {
        return Err(format!(
            "{} bytes for {} lines of {} makes no sense",
            s.bytes, s.height, s.stride
        ));
    }
    Ok(s)
}

/// Pictures arriving. Dropping it stops the camera and gives the buffers back.
pub struct Stream {
    device: Device,
    maps: Vec<Mapping>,
}

impl Stream {
    pub fn start(device: Device) -> io::Result<Self> {
        let count = device.buffers(4)?;
        let mut s = Self {
            device,
            maps: Vec::new(),
        };
        for i in 0..count {
            s.maps.push(s.device.map(i)?);
            s.device.lend(i)?;
        }
        if s.maps.len() < 2 {
            return Err(io::Error::other("the driver has no room for pictures"));
        }
        s.device.run(true)?;
        Ok(s)
    }

    fn map(&self, b: &Buffer) -> io::Result<&Mapping> {
        self.maps
            .get(b.index as usize)
            .ok_or_else(|| io::Error::other("a buffer we don't have"))
    }

    /// Copies the newest whole picture into `out` and gives its number. Older ones still waiting,
    /// and those the driver marks as broken, go straight back.
    pub fn next(&mut self, wait: Duration, out: &mut Vec<u8>) -> io::Result<u32> {
        let until = Instant::now() + wait;
        let mut newest: Option<Buffer> = None;
        loop {
            while let Some(b) = self.device.take()? {
                let back = if b.flags & BROKEN == 0 {
                    newest.replace(b)
                } else {
                    Some(b)
                };
                if let Some(old) = back {
                    self.device.lend(old.index)?;
                }
            }
            if let Some(b) = newest {
                self.map(&b)?.copy(b.used as usize, out);
                self.device.lend(b.index)?;
                return Ok(b.sequence);
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "the camera sent no picture",
                ));
            }
            self.device.ready(left)?;
        }
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        let _ = self.device.run(false);
        self.maps.clear();
        let _ = self.device.buffers(0);
    }
}
