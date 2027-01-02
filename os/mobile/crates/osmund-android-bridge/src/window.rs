//! One Android app as one window. One process each, because the phone's list of open apps, its
//! switcher and its freezer all go by process.

use crate::keys::Keyboard;
use crate::link::{self, FromApp, Reader, ToApp, Touch};
use crate::wayland::{Display, Event, Request, Words};
use osmund_android_sandbox::sys;
use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Error, ErrorKind, Result, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::fs::{DirBuilderExt, FileExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

/// Shown until the app has drawn something: OSmund's dark blue.
const START: [u8; 4] = [0x1c, 0x0b, 0x04, 0xff];
/// Android's own order of colours, by the name the compositor knows it.
const ANDROID_COLOURS: u32 = 0x3432_4258;
const PLAIN_COLOURS: u32 = 1;
const MOST_BUFFERS: usize = 8;
const LARGEST: u32 = 8192;

const BACK_WAIT: Duration = Duration::from_secs(1);
const FREEZE_WAIT: Duration = Duration::from_secs(2);
const CLOSE_WAIT: Duration = Duration::from_secs(3);

enum Said {
    Compositor(Result<Option<Event>>, Vec<OwnedFd>),
    App(Result<Option<FromApp>>),
    /// The phone's session asks something, and waits on this socket.
    Phone(String, UnixStream),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Thing {
    Registry,
    Shm,
    Base,
    Seat,
    Surface,
    XdgSurface,
    Toplevel,
    Touch,
    Pointer,
    Keyboard,
    Writing,
    NextFrame,
    /// A buffer of the app's, by the app's number for it.
    Buffer(u32),
    Start,
    Sync,
}

struct Buffer {
    wl: u32,
    width: u32,
    height: u32,
    held: bool,
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum Wait {
    Back,
    Freeze,
}

struct Window {
    display: Display,
    app: UnixStream,
    things: HashMap<u32, Thing>,
    compositor: u32,
    shm: u32,
    base: u32,
    surface: u32,
    xdg: u32,
    toplevel: u32,
    can_colours: bool,
    asked_twice: bool,
    asked: (u32, u32),
    size: (u32, u32, u32),
    scale: u32,
    buffers: HashMap<u32, Buffer>,
    drawn: bool,
    next_asked: bool,
    pointer: (i32, i32),
    pressed: bool,
    busy: String,
    seat: u32,
    /// The compositor's part for typing, if it has one, and where text goes now.
    typing: u32,
    text: u32,
    entered: bool,
    wants_text: bool,
    writing: bool,
    keys: Keyboard,
    fds: Vec<OwnedFd>,
    waiting: Vec<(Wait, UnixStream, Instant)>,
    closing: Option<Instant>,
}

fn wrong(what: &str) -> Error {
    Error::new(ErrorKind::InvalidData, what)
}

/// Where the phone's session finds the window with this process number.
pub fn control(pid: u32) -> PathBuf {
    let run =
        PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").unwrap_or("/run/osmund-phone".into()));
    run.join("osmund-android").join(pid.to_string())
}

fn listen(to: Sender<Said>) -> Result<PathBuf> {
    let path = control(std::process::id());
    fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(path.parent().expect("has a folder"))?;
    // One left by an older process that had our number
    let _ = fs::remove_file(&path);
    let l = UnixListener::bind(&path)?;
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            let _ = s.set_read_timeout(Some(Duration::from_millis(500)));
            let mut line = String::new();
            if BufReader::new(&s).read_line(&mut line).is_ok() {
                let _ = to.send(Said::Phone(line.trim().into(), s));
            }
        }
    });
    Ok(path)
}

/// Shows the app on the other end of `app` until it, or its window, is closed.
pub fn run(app: UnixStream) -> Result<()> {
    let mut reader = Reader::new(app.try_clone()?);
    let (package, label) = match reader.from_app()? {
        Some(FromApp::Hello {
            version: link::VERSION,
            package,
            label,
        }) if link::good_package(&package) => (package, label),
        Some(FromApp::Hello { .. }) => return Err(wrong("wrong version or package name")),
        _ => return Err(wrong("the app did not say who it is")),
    };
    let (to, said) = channel();
    let path = listen(to.clone())?;

    let mut w = Window::new(Display::open()?, app);
    let mut events = w.display.events()?;
    let t = to.clone();
    std::thread::spawn(move || loop {
        let e = events.next_event();
        let last = !matches!(e, Ok(Some(_)));
        let fds = events.descriptors();
        if t.send(Said::Compositor(e, fds)).is_err() || last {
            return;
        }
    });
    let mut reader = Some((reader, to));
    let mut run = || -> Result<()> {
        loop {
            w.display.flush()?;
            let next = w.waiting.iter().map(|w| w.2).chain(w.closing).min();
            let wait = next.map_or(Duration::from_secs(3600), |t| {
                t.saturating_duration_since(Instant::now())
            });
            match said.recv_timeout(wait) {
                Ok(Said::Compositor(e, fds)) => {
                    w.fds.extend(fds);
                    let Some(e) = e? else { return Ok(()) };
                    w.heard(e)?;
                }
                Ok(Said::App(m)) => match m? {
                    None | Some(FromApp::Closed) => return Ok(()),
                    Some(m) => w.app_said(m)?,
                },
                Ok(Said::Phone(what, s)) => w.phone_asked(&what, s)?,
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
            }
            w.late();
            if w.closing.is_some_and(|t| Instant::now() >= t) {
                return Ok(());
            }
            if w.surface == 0 && w.ready() {
                w.show(&package, &label);
                w.write();
                // The app is heard only from now on, when there is something to draw on
                if let Some((mut r, t)) = reader.take() {
                    std::thread::spawn(move || loop {
                        let m = r.from_app();
                        let last = !matches!(m, Ok(Some(_)));
                        if t.send(Said::App(m)).is_err() || last {
                            return;
                        }
                    });
                }
            }
        }
    };
    let r = run();
    let _ = fs::remove_file(path);
    r
}

impl Window {
    fn new(mut display: Display, app: UnixStream) -> Self {
        let registry = display.new_id();
        display.ask(Request::new(1, 1).u32(registry));
        let sync = display.new_id();
        display.ask(Request::new(1, 0).u32(sync));
        Self {
            display,
            app,
            things: HashMap::from([(registry, Thing::Registry), (sync, Thing::Sync)]),
            compositor: 0,
            shm: 0,
            base: 0,
            surface: 0,
            xdg: 0,
            toplevel: 0,
            can_colours: false,
            asked_twice: false,
            asked: (0, 0),
            size: (0, 0, 0),
            scale: 1,
            buffers: HashMap::new(),
            drawn: false,
            next_asked: false,
            pointer: (0, 0),
            pressed: false,
            busy: String::new(),
            seat: 0,
            typing: 0,
            text: 0,
            entered: false,
            wants_text: false,
            writing: false,
            keys: Keyboard::default(),
            fds: vec![],
            waiting: vec![],
            closing: None,
        }
    }

    fn make(&mut self, t: Thing) -> u32 {
        let id = self.display.new_id();
        self.things.insert(id, t);
        id
    }

    fn ready(&self) -> bool {
        self.compositor != 0 && self.shm != 0 && self.base != 0 && self.can_colours
    }

    fn show(&mut self, package: &str, label: &str) {
        self.surface = self.make(Thing::Surface);
        self.display
            .ask(Request::new(self.compositor, 0).u32(self.surface));
        self.xdg = self.make(Thing::XdgSurface);
        self.display
            .ask(Request::new(self.base, 2).u32(self.xdg).u32(self.surface));
        self.toplevel = self.make(Thing::Toplevel);
        self.display
            .ask(Request::new(self.xdg, 1).u32(self.toplevel));
        self.display
            .ask(Request::new(self.toplevel, 3).text(&format!("android.{package}")));
        let label: String = label.chars().filter(|c| !c.is_control()).take(80).collect();
        self.display
            .ask(Request::new(self.toplevel, 2).text(if label.is_empty() {
                package
            } else {
                &label
            }));
        self.display.ask(Request::new(self.surface, 6));
    }

    fn heard(&mut self, e: Event) -> Result<()> {
        let mut f = Words(&e.body);
        if e.object == 1 {
            match e.code {
                0 => {
                    let (on, code) = (f.u32()?, f.u32()?);
                    return Err(wrong(&format!("compositor: {} ({on}, {code})", f.text()?)));
                }
                _ => {
                    let id = f.u32()?;
                    self.things.remove(&id);
                    self.display.let_go(id);
                }
            }
            return Ok(());
        }
        let Some(thing) = self.things.get(&e.object).copied() else {
            return Ok(());
        };
        match (thing, e.code) {
            (Thing::Registry, 0) => {
                let (name, kind, version) = (f.u32()?, f.text()?, f.u32()?);
                self.found(e.object, name, &kind, version);
            }
            (Thing::Sync, 0) if self.compositor == 0 || self.shm == 0 || self.base == 0 => {
                return Err(wrong("this compositor cannot show windows"));
            }
            // Asked once more, because the colours are only told after the first round
            (Thing::Sync, 0) if !self.can_colours && !self.asked_twice => {
                self.asked_twice = true;
                let id = self.make(Thing::Sync);
                self.display.ask(Request::new(1, 0).u32(id));
            }
            (Thing::Sync, 0) if !self.can_colours => {
                return Err(wrong("this compositor does not know Android's colours"));
            }
            (Thing::Shm, 0) => self.can_colours |= f.u32()? == ANDROID_COLOURS,
            (Thing::Base, 0) => {
                let serial = f.u32()?;
                self.display.ask(Request::new(self.base, 3).u32(serial));
            }
            (Thing::Seat, 0) => self.seat(e.object, f.u32()?),
            (Thing::Surface, 2) => {
                self.scale = f.u32()?.clamp(1, 8);
                self.display
                    .ask(Request::new(self.surface, 8).u32(self.scale));
                self.resize()?;
            }
            (Thing::Toplevel, 0) => self.asked = (f.u32()?, f.u32()?),
            (Thing::Toplevel, 1) => {
                ToApp::Close.send(&self.app)?;
                self.closing = Some(Instant::now() + CLOSE_WAIT);
            }
            (Thing::XdgSurface, 0) => {
                let serial = f.u32()?;
                self.display.ask(Request::new(self.xdg, 4).u32(serial));
                self.resize()?;
                self.display.ask(Request::new(self.surface, 6));
            }
            (Thing::NextFrame, 0) => {
                self.next_asked = false;
                ToApp::Next.send(&self.app)?;
            }
            (Thing::Buffer(id), 0) => {
                if let Some(b) = self.buffers.get_mut(&id) {
                    b.held = false;
                    ToApp::Release { id }.send(&self.app)?;
                }
            }
            (Thing::Start, 0) => self.display.ask(Request::new(e.object, 0)),
            (Thing::Keyboard, code) => self.keyed(code, f)?,
            (Thing::Writing, code) => self.written(code, f)?,
            (Thing::Touch, code) => self.touched(code, f)?,
            (Thing::Pointer, code) => self.pointed(code, f)?,
            _ => {}
        }
        Ok(())
    }

    fn found(&mut self, registry: u32, name: u32, kind: &str, version: u32) {
        let (thing, most) = match kind {
            "wl_compositor" => (None, 6),
            "wl_shm" => (Some(Thing::Shm), 1),
            "xdg_wm_base" => (Some(Thing::Base), 1),
            "wl_seat" => (Some(Thing::Seat), 5),
            "zwp_text_input_manager_v3" => (None, 1),
            _ => return,
        };
        let version = version.min(most);
        let id = match thing {
            Some(t) => self.make(t),
            None => self.display.new_id(),
        };
        self.display.ask(
            Request::new(registry, 0)
                .u32(name)
                .text(kind)
                .u32(version)
                .u32(id),
        );
        match kind {
            "wl_compositor" => self.compositor = id,
            "wl_shm" => self.shm = id,
            "xdg_wm_base" => self.base = id,
            "wl_seat" => self.seat = id,
            "zwp_text_input_manager_v3" => self.typing = id,
            _ => {}
        }
    }

    /// Fingers and mice come and go. When the last one goes, what we had is dead, and a new one has
    /// to be asked for when they return.
    fn seat(&mut self, seat: u32, can: u32) {
        for (bit, thing, get, release) in [
            (1, Thing::Pointer, 0, 1),
            (2, Thing::Keyboard, 1, 0),
            (4, Thing::Touch, 2, 0),
        ] {
            let have = self
                .things
                .iter()
                .find(|(_, t)| **t == thing)
                .map(|(id, _)| *id);
            match (can & bit != 0, have) {
                (true, None) => {
                    let id = self.make(thing);
                    self.display.ask(Request::new(seat, get).u32(id));
                }
                (false, Some(id)) => {
                    self.things.remove(&id);
                    self.display.ask(Request::new(id, release));
                }
                _ => {}
            }
        }
    }

    fn keyed(&mut self, code: u16, mut f: Words) -> Result<()> {
        match code {
            0 => {
                let (kind, size) = (f.u32()?, f.u32()?);
                if self.fds.is_empty() {
                    return Err(wrong("a keyboard without its description"));
                }
                let from = fs::File::from(self.fds.remove(0));
                let mut b = vec![0; size.min(1 << 20) as usize];
                if kind == 1 && from.read_exact_at(&mut b, 0).is_ok() {
                    self.keys = Keyboard::read(&String::from_utf8_lossy(&b));
                }
            }
            3 => {
                f.u32()?;
                f.u32()?;
                if let Some(m) = self.keys.press(f.u32()?, f.u32()? != 0) {
                    m.send(&self.app)?;
                }
            }
            4 => {
                f.u32()?;
                let (pressed, latched, locked) = (f.u32()?, f.u32()?, f.u32()?);
                self.keys.held(pressed | latched, locked);
            }
            _ => {}
        }
        Ok(())
    }

    /// From the phone's keyboard: whole pieces of text, or "remove so much before the cursor".
    fn written(&mut self, code: u16, mut f: Words) -> Result<()> {
        match code {
            0 | 1 => {
                self.entered = code == 0;
                // Leaving switches it off by itself
                self.writing &= self.entered;
                self.write();
            }
            3 => {
                let text = f.text()?;
                if !text.is_empty() {
                    ToApp::Text { text }.send(&self.app)?;
                }
            }
            4 => {
                for _ in 0..f.u32()?.min(1000) {
                    for down in [true, false] {
                        ToApp::Key { code: 67, down }.send(&self.app)?;
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// Brings the phone's keyboard up or away, as the app wants.
    fn write(&mut self) {
        if self.text == 0 && self.typing != 0 && self.seat != 0 {
            self.text = self.make(Thing::Writing);
            let r = Request::new(self.typing, 1).u32(self.text).u32(self.seat);
            self.display.ask(r);
        }
        let on = self.wants_text && self.entered;
        if self.text != 0 && on != self.writing {
            self.writing = on;
            self.display
                .ask(Request::new(self.text, if on { 1 } else { 2 }));
            self.display.ask(Request::new(self.text, 7));
        }
    }

    /// Tells the app how big to be, and fills the window ourselves until it has drawn.
    fn resize(&mut self) -> Result<()> {
        let pick = |n: u32, or: u32| {
            if n == 0 {
                or
            } else {
                n.min(LARGEST / self.scale)
            }
        };
        let size = (
            pick(self.asked.0, 480) * self.scale,
            pick(self.asked.1, 960) * self.scale,
            self.scale,
        );
        if size == self.size {
            return Ok(());
        }
        self.size = size;
        let (width, height, scale) = size;
        ToApp::Size {
            width,
            height,
            scale,
        }
        .send(&self.app)?;
        if !self.drawn {
            let memory = sys::shared_memory("osmund-start", (width * height * 4) as u64)?;
            let row = START.repeat((width * height) as usize);
            memory.write_all_at(&row, 0)?;
            let wl = self.wrap(
                memory.as_raw_fd(),
                width,
                height,
                width * 4,
                PLAIN_COLOURS,
                Thing::Start,
            )?;
            self.put(wl);
        }
        Ok(())
    }

    fn wrap(
        &mut self,
        fd: i32,
        width: u32,
        height: u32,
        stride: u32,
        colours: u32,
        t: Thing,
    ) -> Result<u32> {
        // A pool's number is gone as soon as we are done with it, so it is not kept
        let pool = self.display.new_id();
        self.display
            .ask_with(Request::new(self.shm, 0).u32(pool).u32(stride * height), fd)?;
        let id = self.make(t);
        let r = Request::new(pool, 0)
            .u32(id)
            .u32(0)
            .u32(width)
            .u32(height)
            .u32(stride)
            .u32(colours);
        self.display.ask(r);
        self.display.ask(Request::new(pool, 1));
        Ok(id)
    }

    fn put(&mut self, buffer: u32) {
        self.display
            .ask(Request::new(self.surface, 1).u32(buffer).u32(0).u32(0));
        self.display.ask(
            Request::new(self.surface, 2)
                .u32(0)
                .u32(0)
                .i32(i32::MAX)
                .i32(i32::MAX),
        );
        self.display.ask(Request::new(self.surface, 6));
    }

    fn app_said(&mut self, m: FromApp) -> Result<()> {
        match m {
            FromApp::Hello { .. } => return Err(wrong("said hello twice")),
            FromApp::Buffer {
                id,
                width,
                height,
                stride,
                memory,
            } => self.take(id, width, height, stride, memory)?,
            FromApp::Forget { id } => {
                if let Some(b) = self.buffers.remove(&id) {
                    self.display.ask(Request::new(b.wl, 0));
                }
            }
            FromApp::Frame { id } => {
                let b = self
                    .buffers
                    .get_mut(&id)
                    .ok_or_else(|| wrong("no such buffer"))?;
                if b.held {
                    return Err(wrong("buffer is still on the glass"));
                }
                // Drawn for an older size of window, in a way the compositor would not take
                if !b.width.is_multiple_of(self.scale) || !b.height.is_multiple_of(self.scale) {
                    ToApp::Release { id }.send(&self.app)?;
                    return ToApp::Next.send(&self.app);
                }
                b.held = true;
                let wl = b.wl;
                self.drawn = true;
                if !self.next_asked {
                    self.next_asked = true;
                    let id = self.make(Thing::NextFrame);
                    self.display.ask(Request::new(self.surface, 3).u32(id));
                }
                self.put(wl);
            }
            FromApp::BackDone { handled } => {
                self.answer(Wait::Back, if handled { "handled" } else { "home" })
            }
            FromApp::Frozen { frozen: true } => self.answer(Wait::Freeze, "frozen"),
            FromApp::Frozen { frozen: false } => {}
            FromApp::Busy { why } => {
                self.busy = why
                    .chars()
                    .filter(|c| c.is_alphanumeric())
                    .take(20)
                    .collect()
            }
            FromApp::Typing { on } => {
                self.wants_text = on;
                self.write();
            }
            FromApp::Closed => unreachable!("handled by the caller"),
        }
        Ok(())
    }

    fn take(
        &mut self,
        id: u32,
        width: u32,
        height: u32,
        stride: u32,
        memory: OwnedFd,
    ) -> Result<()> {
        let good = (1..=LARGEST).contains(&width)
            && (1..=LARGEST).contains(&height)
            && (width * 4..=LARGEST * 8).contains(&stride)
            && stride.is_multiple_of(4)
            && self.buffers.len() < MOST_BUFFERS
            && !self.buffers.contains_key(&id);
        // Memory that could shrink would let an app trip up the compositor
        if !good || !sys::cannot_shrink(&memory) {
            return Err(wrong("buffer is not acceptable"));
        }
        let memory = fs::File::from(memory);
        if memory.metadata()?.len() < stride as u64 * height as u64 {
            return Err(wrong("buffer is smaller than it says"));
        }
        let wl = self.wrap(
            memory.as_raw_fd(),
            width,
            height,
            stride,
            ANDROID_COLOURS,
            Thing::Buffer(id),
        )?;
        self.buffers.insert(
            id,
            Buffer {
                wl,
                width,
                height,
                held: false,
            },
        );
        Ok(())
    }

    fn touched(&mut self, code: u16, mut f: Words) -> Result<()> {
        let scale = self.scale as i64;
        // Places come in 256ths
        let place = |n: i32| (n as i64 * scale / 256) as i32;
        let m = match code {
            0 => {
                let (_, time, _, finger) = (f.u32()?, f.u32()?, f.u32()?, f.i32()?);
                ToApp::Touch {
                    what: Touch::Down,
                    finger,
                    x: place(f.i32()?),
                    y: place(f.i32()?),
                    time,
                }
            }
            1 => {
                let (_, time, finger) = (f.u32()?, f.u32()?, f.i32()?);
                ToApp::Touch {
                    what: Touch::Up,
                    finger,
                    x: 0,
                    y: 0,
                    time,
                }
            }
            2 => {
                let (time, finger) = (f.u32()?, f.i32()?);
                ToApp::Touch {
                    what: Touch::Move,
                    finger,
                    x: place(f.i32()?),
                    y: place(f.i32()?),
                    time,
                }
            }
            3 => ToApp::TouchDone,
            4 => ToApp::TouchCancel,
            _ => return Ok(()),
        };
        m.send(&self.app)
    }

    /// A mouse is a finger that touches while its button is down.
    fn pointed(&mut self, code: u16, mut f: Words) -> Result<()> {
        let scale = self.scale as i64;
        let place = |n: i32| (n as i64 * scale / 256) as i32;
        let (what, time) = match code {
            0 => {
                f.u32()?;
                f.u32()?;
                self.pointer = (place(f.i32()?), place(f.i32()?));
                return Ok(());
            }
            2 => {
                let time = f.u32()?;
                self.pointer = (place(f.i32()?), place(f.i32()?));
                if !self.pressed {
                    return Ok(());
                }
                (Touch::Move, time)
            }
            3 => {
                let (_, time, button, down) = (f.u32()?, f.u32()?, f.u32()?, f.u32()? == 1);
                if button != 0x110 {
                    return Ok(());
                }
                self.pressed = down;
                (if down { Touch::Down } else { Touch::Up }, time)
            }
            _ => return Ok(()),
        };
        let (x, y) = self.pointer;
        ToApp::Touch {
            what,
            finger: 0,
            x,
            y,
            time,
        }
        .send(&self.app)?;
        ToApp::TouchDone.send(&self.app)
    }

    /// `back`, `freeze`, `thaw` and `busy`, one line each, from the phone's session.
    fn phone_asked(&mut self, what: &str, mut s: UnixStream) -> Result<()> {
        match what {
            "back" => {
                ToApp::Back.send(&self.app)?;
                self.waiting
                    .push((Wait::Back, s, Instant::now() + BACK_WAIT));
            }
            "freeze" => {
                ToApp::Freeze { frozen: true }.send(&self.app)?;
                self.waiting
                    .push((Wait::Freeze, s, Instant::now() + FREEZE_WAIT));
            }
            "thaw" => {
                ToApp::Freeze { frozen: false }.send(&self.app)?;
                let _ = s.write_all(b"ok\n");
            }
            "busy" => drop(s.write_all(format!("{}\n", self.busy).as_bytes())),
            _ => drop(s.write_all(b"unknown\n")),
        }
        Ok(())
    }

    fn answer(&mut self, which: Wait, text: &str) {
        if let Some(i) = self.waiting.iter().position(|w| w.0 == which) {
            let _ = self
                .waiting
                .remove(i)
                .1
                .write_all(format!("{text}\n").as_bytes());
        }
    }

    /// An app that does not answer must not hold up the phone: Back goes home, and it is not frozen.
    fn late(&mut self) {
        let now = Instant::now();
        self.waiting.retain_mut(|(which, s, until)| {
            if now < *until {
                return true;
            }
            let _ = s.write_all(if *which == Wait::Back {
                b"home\n"
            } else {
                b"late\n"
            });
            false
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A window with a finger on it, and Android's end of the socket.
    fn touchable(scale: u32) -> (Window, Reader, u32, UnixStream) {
        let (compositor, ours) = UnixStream::pair().unwrap();
        let (app, android) = UnixStream::pair().unwrap();
        let mut w = Window::new(Display::on(ours), app);
        w.scale = scale;
        let id = w.make(Thing::Touch);
        (w, Reader::new(android), id, compositor)
    }

    fn event(object: u32, code: u16, words: &[i32]) -> Event {
        let body = words.iter().flat_map(|n| n.to_ne_bytes()).collect();
        Event { object, code, body }
    }

    #[test]
    fn two_fingers_arrive_in_real_pixels() {
        let (mut w, mut android, id, _c) = touchable(3);
        for e in [
            event(id, 0, &[1, 50, 9, 0, 10 * 256 + 128, 20 * 256]), // down at 10.5, 20
            event(id, 0, &[2, 50, 9, 1, 0, 100 * 256]),
            event(id, 3, &[]),
            event(id, 2, &[60, 1, 5 * 256, 90 * 256]),
            event(id, 3, &[]),
            event(id, 1, &[3, 70, 0]),
            event(id, 4, &[]),
        ] {
            w.heard(e).unwrap();
        }
        let t = |what, finger, x, y, time| ToApp::Touch {
            what,
            finger,
            x,
            y,
            time,
        };
        for want in [
            t(Touch::Down, 0, 31, 60, 50),
            t(Touch::Down, 1, 0, 300, 50),
            ToApp::TouchDone,
            t(Touch::Move, 1, 15, 270, 60),
            ToApp::TouchDone,
            t(Touch::Up, 0, 0, 0, 70),
            ToApp::TouchCancel,
        ] {
            assert_eq!(android.to_app().unwrap(), Some(want));
        }
        assert!(w.heard(event(id, 0, &[1])).is_err(), "cut short");
    }

    #[test]
    fn touch_comes_back_after_it_was_lost() {
        let (mut w, _a, first, _c) = touchable(1);
        let seat = w.make(Thing::Seat);
        w.heard(event(seat, 0, &[0])).unwrap();
        assert!(!w.things.contains_key(&first));
        w.heard(event(seat, 0, &[4])).unwrap();
        assert!(w
            .things
            .iter()
            .any(|(id, t)| *t == Thing::Touch && *id != first));
    }

    #[test]
    fn a_buffer_on_the_glass_cannot_be_drawn_again() {
        let (mut w, _a, _, _c) = touchable(1);
        let memory = sys::shared_memory("t", 400).unwrap().into();
        w.app_said(FromApp::Buffer {
            id: 1,
            width: 10,
            height: 10,
            stride: 40,
            memory,
        })
        .unwrap();
        w.app_said(FromApp::Frame { id: 1 }).unwrap();
        assert!(w.app_said(FromApp::Frame { id: 1 }).is_err());
        let wl = w.buffers[&1].wl;
        w.heard(event(wl, 0, &[])).unwrap();
        w.app_said(FromApp::Frame { id: 1 }).unwrap();
        assert!(w.app_said(FromApp::Frame { id: 2 }).is_err(), "never made");
    }
}
