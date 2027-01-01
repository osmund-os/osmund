//! The compositor, and everything here that knows which one it is: the only file to change for another.
//!
//! The Wayland parts (pictures, pointer, keys, and whether the person touched the screen) use protocols that
//! both sway and osmund-wm speak. Which app is in front comes from sway's own socket: see [`sway`].

use std::io::{self, Error};
use std::os::fd::OwnedFd;
use std::time::{Duration, Instant};

use osmund_keys::keymap::{Keymap, ALT, CTRL, SHIFT};
use osmund_keys::wire::{message, Arg, Event, Wire};
use rustix::fs::{ftruncate, memfd_create, MemfdFlags};

use super::picture::Picture;

/// Left, top, width and height in points: a third of the phone's dots
pub type Rect = [i32; 4];

/// The app in front.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Front {
    pub pid: u64,
    /// The program's own name for itself, like `firefox`
    pub app: String,
    pub title: String,
    pub rect: Rect,
    /// Its other windows and those of other apps that can be seen now
    pub others: Vec<(u64, Rect)>,
    pub screen: (i32, i32),
    /// Dots to a point
    pub dots: i32,
}

const DISPLAY: u32 = 1;
const REGISTRY: u32 = 2;
const LISTED: u32 = 3;
const SEAT: u32 = 4;
const SHM: u32 = 5;
const OUTPUT: u32 = 6;
const COPIER: u32 = 7;
const POINTERS: u32 = 8;
const BOARDS: u32 = 9;
const NOTIFIER: u32 = 10;
const POINTER: u32 = 11;
const BOARD: u32 = 12;
const ACTIVITY: u32 = 13;
const FIRST_FREE: u32 = 14;

const WANTED: [(&str, u32); 7] = [
    ("wl_seat", SEAT),
    ("wl_shm", SHM),
    ("wl_output", OUTPUT),
    ("zwlr_screencopy_manager_v1", COPIER),
    ("zwlr_virtual_pointer_manager_v1", POINTERS),
    ("zwp_virtual_keyboard_manager_v1", BOARDS),
    ("ext_idle_notifier_v1", NOTIFIER),
];

const LEFT_BUTTON: u32 = 0x110;
/// One turn of a wheel, as compositors count it
const NOTCH: i32 = 15;

/// What a picture being taken has said so far
#[derive(Default)]
struct Shot {
    frame: u32,
    /// Format, width, height and bytes in a row
    shape: Option<[u32; 4]>,
    upside_down: bool,
    ready: bool,
    failed: bool,
}

pub struct Glass {
    wire: Wire,
    keymap: Keymap,
    names: Vec<(String, u32)>,
    free: u32,
    started: Instant,
    /// The question whose answer is waited for, and whether it came
    waiting: u32,
    synced: bool,
    shot: Shot,
    /// We are using the screen ourselves now
    acting: bool,
    /// Uses of the screen that the compositor told us of while we weren't: the person's
    theirs: u64,
    /// Dots to a point, once known
    dots: i32,
}

fn i(n: i32) -> Arg<'static> {
    Arg::Uint(n.cast_unsigned())
}

impl Glass {
    pub fn open() -> io::Result<Self> {
        let mut g = Self {
            wire: Wire::open()?,
            keymap: Keymap::default(),
            names: Vec::new(),
            free: FIRST_FREE,
            started: Instant::now(),
            waiting: LISTED,
            synced: false,
            shot: Shot::default(),
            acting: false,
            theirs: 0,
            dots: 0,
        };
        g.say(DISPLAY, 1, &[Arg::Uint(REGISTRY)])?;
        g.say(DISPLAY, 0, &[Arg::Uint(LISTED)])?;
        while !g.synced {
            g.read()?;
        }
        for (name, id) in WANTED {
            let n = g
                .names
                .iter()
                .find(|n| n.0 == name)
                .ok_or_else(|| Error::other(format!("this compositor has no {name}")))?
                .1;
            g.say(
                REGISTRY,
                0,
                &[Arg::Uint(n), Arg::Text(name), Arg::Uint(1), Arg::Uint(id)],
            )?;
        }
        g.say(POINTERS, 0, &[Arg::Uint(SEAT), Arg::Uint(POINTER)])?;
        g.say(BOARDS, 0, &[Arg::Uint(SEAT), Arg::Uint(BOARD)])?;
        g.send_keymap()?;
        // Told at once of every use, and never that there was none
        g.say(
            NOTIFIER,
            1,
            &[Arg::Uint(ACTIVITY), Arg::Uint(0), Arg::Uint(SEAT)],
        )?;
        g.sync()?;
        g.theirs = 0;
        Ok(g)
    }

    fn say(&self, object: u32, code: u16, args: &[Arg]) -> io::Result<()> {
        self.wire.send(&message(object, code, args), None)
    }

    fn id(&mut self) -> u32 {
        self.free += 1;
        self.free - 1
    }

    fn read(&mut self) -> io::Result<()> {
        for e in self.wire.read()? {
            self.hear(&e)?;
        }
        Ok(())
    }

    fn hear(&mut self, e: &Event) -> io::Result<()> {
        match (e.from, e.code) {
            (DISPLAY, 0) => {
                return Err(Error::other(format!(
                    "the compositor refused: {}",
                    e.text(8).0
                )))
            }
            (REGISTRY, 0) => self.names.push((e.text(4).0, e.uint(0))),
            // Somebody used the screen
            (ACTIVITY, 1) => self.theirs += u64::from(!self.acting),
            (f, code) if f == self.shot.frame && f != 0 => match code {
                0 => self.shot.shape = Some([0, 4, 8, 12].map(|at| e.uint(at))),
                1 => self.shot.upside_down = e.uint(0) & 1 == 1,
                2 => self.shot.ready = true,
                3 => self.shot.failed = true,
                _ => {}
            },
            // The end of what was asked before it
            (id, 0) if id == self.waiting => self.synced = true,
            _ => {}
        }
        Ok(())
    }

    /// Waits until the compositor has done everything asked so far.
    fn sync(&mut self) -> io::Result<()> {
        let id = self.id();
        self.waiting = id;
        self.synced = false;
        self.say(DISPLAY, 0, &[Arg::Uint(id)])?;
        while !self.synced {
            self.read()?;
        }
        Ok(())
    }

    /// Something we do. The compositor tells of it before it says that it is done, so those tellings are ours. What
    /// it tells at any other time, while a picture is taken too, is the person's.
    fn ours(&mut self, what: impl FnOnce(&mut Self) -> io::Result<()>) -> io::Result<()> {
        self.sync()?;
        self.acting = true;
        let r = what(self).and_then(|()| self.sync());
        self.acting = false;
        r
    }

    /// Whether the person used the screen since this was last asked.
    pub fn touched(&mut self) -> io::Result<bool> {
        self.sync()?;
        Ok(std::mem::take(&mut self.theirs) > 0)
    }

    fn now(&self) -> Arg<'static> {
        Arg::Uint(self.started.elapsed().as_millis() as u32)
    }

    // ---- Pictures

    /// A part of the screen, as it is now, in the screen's own dots.
    pub fn picture(&mut self, rect: Rect) -> io::Result<Picture> {
        self.copy(rect, 1)
    }

    /// One dot in twelve each way: enough to see that something moved, for a hundredth of the work.
    pub fn glance(&mut self, rect: Rect) -> io::Result<Picture> {
        self.copy(rect, 12)
    }

    fn copy(&mut self, rect: Rect, every: usize) -> io::Result<Picture> {
        let frame = self.id();
        self.shot = Shot {
            frame,
            ..Shot::default()
        };
        let [x, y, w, h] = rect;
        // Without the pointer
        let ask = [
            Arg::Uint(frame),
            i(0),
            Arg::Uint(OUTPUT),
            i(x),
            i(y),
            i(w),
            i(h),
        ];
        self.say(COPIER, 1, &ask)?;
        while self.shot.shape.is_none() && !self.shot.failed {
            self.read()?;
        }
        let no = || Error::other("the screen could not be pictured");
        let Some([format, w, h, row]) = self.shot.shape else {
            return Err(no());
        };
        let size = row as usize * h as usize;
        if w == 0 || h == 0 || row < w * 4 || size > 80_000_000 {
            return Err(no());
        }
        let file: OwnedFd = memfd_create("osmund-assistant", MemfdFlags::CLOEXEC)?;
        ftruncate(&file, size as u64)?;
        let (pool, buffer) = (self.id(), self.id());
        self.wire.send(
            &message(SHM, 0, &[Arg::Uint(pool), Arg::Uint(size as u32)]),
            Some(&file),
        )?;
        let shape = [
            Arg::Uint(buffer),
            Arg::Uint(0),
            Arg::Uint(w),
            Arg::Uint(h),
            Arg::Uint(row),
            Arg::Uint(format),
        ];
        self.say(pool, 0, &shape)?;
        self.say(frame, 0, &[Arg::Uint(buffer)])?;
        while !self.shot.ready && !self.shot.failed {
            self.read()?;
        }
        let failed = self.shot.failed;
        let upside_down = self.shot.upside_down;
        self.shot = Shot::default();
        self.say(frame, 1, &[])?;
        self.say(buffer, 0, &[])?;
        self.say(pool, 1, &[])?;
        if failed {
            return Err(no());
        }
        // A line at a time, and only the lines that are wanted
        let mut picture = Picture::default();
        let mut line = vec![0; row as usize];
        for y in (0..h).step_by(every) {
            let y = if upside_down { h - 1 - y } else { y };
            let from = u64::from(y) * u64::from(row);
            let mut at = 0;
            while at < line.len() {
                match rustix::io::pread(&file, &mut line[at..], from + at as u64)? {
                    0 => return Err(no()),
                    n => at += n,
                }
            }
            picture
                .add_line(&line[..w as usize * 4], format, every)
                .ok_or_else(no)?;
        }
        Ok(picture)
    }

    // ---- The pointer

    fn go(&self, x: i32, y: i32, screen: (i32, i32)) -> io::Result<()> {
        let to = [self.now(), i(x), i(y), i(screen.0), i(screen.1)];
        self.say(POINTER, 1, &to)?;
        self.say(POINTER, 4, &[])
    }

    fn button(&self, down: bool) -> io::Result<()> {
        let b = [
            self.now(),
            Arg::Uint(LEFT_BUTTON),
            Arg::Uint(u32::from(down)),
        ];
        self.say(POINTER, 2, &b)?;
        self.say(POINTER, 4, &[])
    }

    pub fn tap(&mut self, x: i32, y: i32, screen: (i32, i32)) -> io::Result<()> {
        self.ours(|g| g.go(x, y, screen))?;
        // Programs look at where the pointer is before they believe a press
        std::thread::sleep(Duration::from_millis(40));
        self.ours(|g| g.button(true))?;
        std::thread::sleep(Duration::from_millis(60));
        self.ours(|g| g.button(false))
    }

    /// Down at one place, along to another, and up.
    pub fn drag(&mut self, from: (i32, i32), to: (i32, i32), screen: (i32, i32)) -> io::Result<()> {
        self.ours(|g| g.go(from.0, from.1, screen))?;
        std::thread::sleep(Duration::from_millis(40));
        self.ours(|g| g.button(true))?;
        for n in 1..=12 {
            std::thread::sleep(Duration::from_millis(20));
            let part = |a: i32, b: i32| a + (b - a) * n / 12;
            let moved = self.ours(|g| g.go(part(from.0, to.0), part(from.1, to.1), screen));
            if moved.is_err() {
                break;
            }
        }
        self.ours(|g| g.button(false))
    }

    /// Turns the wheel over a place: down and right are more than 0.
    pub fn wheel(
        &mut self,
        at: (i32, i32),
        across: i32,
        down: i32,
        screen: (i32, i32),
    ) -> io::Result<()> {
        self.ours(|g| g.go(at.0, at.1, screen))?;
        let (axis, n) = if down == 0 { (1, across) } else { (0, down) };
        for _ in 0..n.abs() {
            self.ours(|g| {
                g.say(POINTER, 5, &[Arg::Uint(0)])?;
                let turn = [
                    g.now(),
                    Arg::Uint(axis),
                    i(n.signum() * NOTCH * 256),
                    i(n.signum()),
                ];
                g.say(POINTER, 7, &turn)?;
                g.say(POINTER, 4, &[])
            })?;
            std::thread::sleep(Duration::from_millis(12));
        }
        Ok(())
    }

    // ---- The keys

    fn send_keymap(&self) -> io::Result<()> {
        let mut text = self.keymap.text().into_bytes();
        text.push(0);
        let file = memfd_create("osmund-assistant-keys", MemfdFlags::CLOEXEC)?;
        let mut at = 0;
        while at < text.len() {
            at += rustix::io::write(&file, &text[at..])?;
        }
        self.wire.send(
            &message(BOARD, 0, &[Arg::Uint(1), Arg::Uint(text.len() as u32)]),
            Some(&file),
        )
    }

    fn stroke(&self, code: u32, with: u32) -> io::Result<()> {
        let held = |m: u32| self.say(BOARD, 2, &[Arg::Uint(m), i(0), i(0), i(0)]);
        if with != 0 {
            held(with)?;
        }
        self.say(BOARD, 1, &[self.now(), Arg::Uint(code), Arg::Uint(1)])?;
        self.say(BOARD, 1, &[self.now(), Arg::Uint(code), Arg::Uint(0)])?;
        if with != 0 {
            held(0)?;
        }
        Ok(())
    }

    /// Types words as keys, the way osmund-keys does, until `stop` says so. A line end is Shift and Enter: Enter
    /// alone often sends, and that is asked for by itself.
    pub fn write(&mut self, words: &str, stop: &dyn Fn() -> bool) -> io::Result<()> {
        for c in words.chars() {
            if stop() {
                return Ok(());
            }
            self.ours(|g| {
                if c == '\n' {
                    return g.stroke(28, SHIFT);
                }
                let (code, shift, new) = g.keymap.key(c);
                if new {
                    g.send_keymap()?;
                }
                g.stroke(code, if shift { SHIFT } else { 0 })
            })?;
            std::thread::sleep(Duration::from_millis(4));
        }
        Ok(())
    }

    /// One key by osmund-keys' name for it, or a letter with Ctrl or Alt.
    pub fn press(&mut self, key: &str, ctrl: bool, alt: bool) -> io::Result<()> {
        let with = if ctrl { CTRL } else { 0 } | if alt { ALT } else { 0 };
        self.ours(|g| match (Keymap::named(key), key.chars().next()) {
            (Some(code), _) => g.stroke(code, with),
            (None, Some(c)) => {
                let code = g.keymap.key(c).0;
                g.stroke(code, with)
            }
            _ => Ok(()),
        })
    }

    pub fn front(&mut self) -> io::Result<Option<Front>> {
        if self.dots == 0 {
            // A picture of one point is as wide as a point has dots
            self.dots = i32::try_from(self.picture([0, 0, 1, 1])?.width).unwrap_or(1);
        }
        Ok(sway::front()?.map(|f| Front {
            dots: self.dots,
            ..f
        }))
    }
}

/// sway's own socket. osmund-wm needs its own version of [`front`], and nothing else.
mod sway {
    use std::io::{self, Error, Read, Write};
    use std::os::unix::net::UnixStream;
    use std::time::Duration;

    use serde_json::Value;

    use super::{Front, Rect};

    fn ask(kind: u32) -> io::Result<Value> {
        let at = std::env::var_os("SWAYSOCK").ok_or_else(|| Error::other("SWAYSOCK is not set"))?;
        let mut s = UnixStream::connect(at)?;
        s.set_read_timeout(Some(Duration::from_secs(3)))?;
        let mut m = b"i3-ipc".to_vec();
        m.extend(0u32.to_ne_bytes());
        m.extend(kind.to_ne_bytes());
        s.write_all(&m)?;
        let mut head = [0; 14];
        s.read_exact(&mut head)?;
        let n = u32::from_ne_bytes([head[6], head[7], head[8], head[9]]) as usize;
        let mut body = vec![0; n.min(20_000_000)];
        s.read_exact(&mut body)?;
        serde_json::from_slice(&body).map_err(Error::other)
    }

    fn rect(v: &Value) -> Rect {
        ["x", "y", "width", "height"].map(|k| {
            v[k].as_i64()
                .and_then(|n| i32::try_from(n).ok())
                .unwrap_or(0)
        })
    }

    fn windows<'a>(v: &'a Value, out: &mut Vec<&'a Value>) {
        let kids = |k: &str| v[k].as_array().map_or(&[][..], Vec::as_slice);
        if v["pid"].is_u64() && kids("nodes").is_empty() {
            out.push(v);
        }
        for k in kids("nodes").iter().chain(kids("floating_nodes")) {
            windows(k, out);
        }
    }

    pub fn front() -> io::Result<Option<Front>> {
        let tree = ask(4)?;
        let mut all = Vec::new();
        windows(&tree, &mut all);
        all.retain(|w| w["visible"] == true);
        // While one of the shell's panels has the keys, no window does
        let Some(w) = all
            .iter()
            .find(|w| w["focused"] == true)
            .or_else(|| all.last())
        else {
            return Ok(None);
        };
        let whole = rect(&tree["rect"]);
        // Its contents, without what the compositor draws around them
        let (out, inner) = (rect(&w["rect"]), rect(&w["window_rect"]));
        let of = |w: &Value| w["pid"].as_u64().unwrap_or(0);
        Ok(Some(Front {
            pid: of(w),
            app: w["app_id"].as_str().unwrap_or("").into(),
            title: w["name"].as_str().unwrap_or("").into(),
            rect: if inner[2] > 0 {
                [out[0] + inner[0], out[1] + inner[1], inner[2], inner[3]]
            } else {
                out
            },
            others: all
                .iter()
                .filter(|o| o["id"] != w["id"])
                .map(|o| (of(o), rect(&o["rect"])))
                .collect(),
            screen: (whole[2], whole[3]),
            dots: 1,
        }))
    }
}
