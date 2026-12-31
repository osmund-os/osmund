//! The kernel's camera interface (Video4Linux2), through Ubuntu's `v4l2-ctl` program. OSmund's
//! phone code has no unsafe blocks, and Rust can't make these kernel calls without them.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

pub const EXPOSURE: u32 = 0x0098_0911;
pub const VBLANK: u32 = 0x009e_0901;
pub const HBLANK: u32 = 0x009e_0902;
pub const ANALOGUE_GAIN: u32 = 0x009e_0903;
pub const PIXEL_RATE: u32 = 0x009f_0902;
pub const TEST_PATTERN: u32 = 0x009f_0903;

/// A camera device file.
#[derive(Clone, Debug)]
pub struct Device {
    tool: PathBuf,
    node: PathBuf,
}

/// A setting of the sensor: its name in `v4l2-ctl`, its limits and its value.
#[derive(Clone, Debug, PartialEq)]
pub struct Control {
    pub id: u32,
    pub name: String,
    pub min: i64,
    pub max: i64,
    pub value: i64,
}

/// The size and line length the driver settled on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shape {
    pub width: usize,
    pub height: usize,
    pub stride: usize,
    pub bytes: usize,
}

/// The text after `label :` on the first line that starts with it.
fn field<'a>(text: &'a str, label: &str) -> Option<&'a str> {
    text.lines().find_map(|l| {
        l.trim()
            .strip_prefix(label)?
            .trim_start()
            .strip_prefix(':')
            .map(str::trim)
    })
}

fn sizes(text: &str) -> Option<(usize, usize)> {
    let (w, h) = field(text, "Width/Height")?.split_once('/')?;
    Some((w.parse().ok()?, h.parse().ok()?))
}

/// Reads `v4l2-ctl --list-ctrls`.
pub fn read_controls(text: &str) -> Vec<Control> {
    text.lines()
        .filter_map(|l| {
            let mut words = l.split_whitespace();
            let name = words.next()?.to_owned();
            let id = u32::from_str_radix(words.next()?.strip_prefix("0x")?, 16).ok()?;
            let number = |key: &str| {
                l.split_whitespace()
                    .find_map(|w| w.strip_prefix(key)?.parse::<i64>().ok())
            };
            let value = number("value=")?;
            Some(Control {
                id,
                name,
                min: number("min=").unwrap_or(value),
                max: number("max=").unwrap_or(value),
                value,
            })
        })
        .collect()
}

impl Device {
    pub fn new(node: &Path) -> Self {
        let tool =
            std::env::var_os("OSMUND_V4L2_CTL").map_or_else(|| "v4l2-ctl".into(), PathBuf::from);
        Self::with_tool(node, tool)
    }

    pub fn with_tool(node: &Path, tool: PathBuf) -> Self {
        Self {
            tool,
            node: node.to_owned(),
        }
    }

    fn command(&self) -> Command {
        let mut c = Command::new(&self.tool);
        c.arg("-d").arg(&self.node).stdin(Stdio::null());
        c
    }

    fn ask(&self, args: &[&str]) -> Result<String, String> {
        let out = self
            .command()
            .args(args)
            .output()
            .map_err(|e| match e.kind() {
                std::io::ErrorKind::NotFound => "v4l2-ctl is missing: install v4l-utils".to_owned(),
                _ => format!("v4l2-ctl: {e}"),
            })?;
        if !out.status.success() {
            let why = String::from_utf8_lossy(&out.stderr);
            return Err(format!(
                "{}: {}",
                self.node.display(),
                why.trim().lines().last().unwrap_or("the camera refused")
            ));
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    pub fn controls(&self) -> Result<Vec<Control>, String> {
        self.ask(&["--list-ctrls"]).map(|t| read_controls(&t))
    }

    /// Sets several at once, in this order.
    pub fn set(&self, values: &[(&Control, i64)]) -> Result<(), String> {
        let list: Vec<String> = values
            .iter()
            .map(|(c, v)| format!("{}={}", c.name, (*v).clamp(c.min, c.max)))
            .collect();
        self.ask(&["--set-ctrl", &list.join(",")]).map(drop)
    }

    /// Sets what a sensor or a receiver sends at its pad 0, and checks it was taken as asked.
    pub fn set_pad(&self, size: (usize, usize), bus_code: u32) -> Result<(), String> {
        let want = format!(
            "pad=0,width={},height={},code={bus_code:#x}",
            size.0, size.1
        );
        self.ask(&["--set-subdev-fmt", &want])?;
        let got = self.ask(&["--get-subdev-fmt", "pad=0"])?;
        let code = field(&got, "Mediabus Code")
            .and_then(|c| c.split_whitespace().next())
            .unwrap_or_default()
            .to_owned();
        let same = u32::from_str_radix(code.trim_start_matches("0x"), 16) == Ok(bus_code);
        if sizes(&got) != Some(size) || !same {
            return Err(format!(
                "{} doesn't do {}x{} (code {bus_code:#x})",
                self.node.display(),
                size.0,
                size.1
            ));
        }
        Ok(())
    }

    /// Sets the picture format of a video node.
    pub fn set_format(&self, size: (usize, usize), fourcc: &str) -> Result<Shape, String> {
        self.ask(&[
            "--set-fmt-video",
            &format!("width={},height={},pixelformat={fourcc}", size.0, size.1),
        ])?;
        let got = self.ask(&["--get-fmt-video"])?;
        let number = |label: &str| {
            field(&got, label)?
                .split_whitespace()
                .next()?
                .parse::<usize>()
                .ok()
        };
        let shape = sizes(&got).zip(number("Bytes per Line").zip(number("Size Image")));
        let Some(((width, height), (stride, bytes))) = shape else {
            return Err("v4l2-ctl's answer about the format makes no sense".to_owned());
        };
        if (width, height) != size
            || !field(&got, "Pixel Format").is_some_and(|f| f.contains(fourcc))
        {
            return Err(format!(
                "the driver offers {width}x{height}, not {}x{} as {fourcc}",
                size.0, size.1
            ));
        }
        if stride == 0 || bytes < stride * height || bytes > 256 << 20 {
            return Err(format!(
                "{bytes} bytes for {height} lines of {stride} makes no sense"
            ));
        }
        Ok(Shape {
            width,
            height,
            stride,
            bytes,
        })
    }

    /// Starts the pictures.
    pub fn stream(&self, bytes: usize) -> Result<Stream, String> {
        let mut child = self
            .command()
            .args(["--stream-mmap=4", "--stream-to=-"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("v4l2-ctl: {e}"))?;
        let mut pipe = child.stdout.take().ok_or("v4l2-ctl gave no output")?;
        let shared = Arc::new(Shared::default());
        let ours = Arc::clone(&shared);
        std::thread::spawn(move || {
            let mut spare = vec![0; bytes];
            loop {
                let ok = pipe.read_exact(&mut spare).is_ok();
                let Ok(mut slot) = ours.slot.lock() else {
                    return;
                };
                if ok {
                    // Only the newest counts; an older one nobody took is written over
                    let old = slot.frame.replace(std::mem::take(&mut spare));
                    spare = old.unwrap_or_else(|| vec![0; bytes]);
                } else {
                    slot.ended = true;
                }
                ours.news.notify_all();
                if !ok {
                    return;
                }
            }
        });
        Ok(Stream { child, shared })
    }
}

#[derive(Default)]
struct Slot {
    frame: Option<Vec<u8>>,
    ended: bool,
}

#[derive(Default)]
struct Shared {
    slot: Mutex<Slot>,
    news: Condvar,
}

/// Pictures arriving. Dropping it stops the sensor.
pub struct Stream {
    child: Child,
    shared: Arc<Shared>,
}

impl Stream {
    /// The newest whole frame not seen yet.
    pub fn next(&mut self, wait: Duration) -> Result<Vec<u8>, String> {
        let until = Instant::now() + wait;
        let mut slot = self
            .shared
            .slot
            .lock()
            .map_err(|_| "the camera reader failed")?;
        loop {
            if let Some(f) = slot.frame.take() {
                return Ok(f);
            }
            if slot.ended {
                return Err("the camera stopped".to_owned());
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err("the camera sent no picture".to_owned());
            }
            slot = self
                .shared
                .news
                .wait_timeout(slot, left)
                .map_err(|_| "the camera reader failed")?
                .0;
        }
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        // The kernel stops the sensor when the program's files close
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
