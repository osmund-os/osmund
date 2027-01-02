//! One app, its display and its window.

use crate::java::{Env, Object, Result, Value};
use crate::ndk::{now, Arrived, Screen};
use crate::{say, window, Android};
use osmund_android_bridge::link::{FromApp, Reader, ToApp, Touch, VERSION};
use osmund_android_sandbox::sys;
use std::fs::File;
use std::io::Write;
use std::os::unix::fs::FileExt;
use std::os::unix::net::UnixStream;
use std::process::{Command, Stdio};
use std::ptr::null_mut;
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::time::Duration;

/// Its display: it shows only this app, takes touches, has a focus of its own, is never locked, and what
/// is on it ends with it.
const DISPLAY: i32 = 1 | 1 << 3 | 1 << 6 | 1 << 8 | 1 << 10 | 1 << 11 | 1 << 12 | 1 << 13 | 1 << 14;
const NEW_TASK: i32 = 0x1000_0000;
const TOUCHSCREEN: i32 = 0x1002;
const KEYBOARD: i32 = 0x101;
const BACK: i32 = 4;
const PASTE: i32 = 279;

enum Said {
    Phone(ToApp),
    Picture,
    Gone,
}

impl From<Arrived> for Said {
    fn from(_: Arrived) -> Self {
        Said::Picture
    }
}

struct Buffer {
    id: u32,
    memory: File,
    free: bool,
}

struct App {
    env: Env,
    a: Android,
    package: String,
    phone: UnixStream,
    to: Sender<Said>,
    display: Object,
    number: i32,
    screen: Option<Screen>,
    buffers: Vec<Buffer>,
    last: u32,
    /// There is a picture nobody has seen yet.
    fresh: bool,
    /// The phone is ready for the next one.
    wanted: bool,
    fingers: Vec<(i32, f32, f32)>,
    moved: bool,
    down: i64,
    typing: bool,
    /// Look again whether something wants text, this many more times.
    look: u32,
}

fn io(e: std::io::Error) -> String {
    e.to_string()
}

pub fn run(a: Android, package: &str, mut asked: UnixStream) {
    let env = a.machine.here();
    let mut told = false;
    let r = open(env, a, package).and_then(|(mut app, said)| {
        told = true;
        let _ = asked.write_all(b"ok\n");
        drop(asked.shutdown(std::net::Shutdown::Both));
        let r = app.serve(&said);
        app.end();
        r
    });
    if let Err(e) = r {
        say(format!("{package}: {e}"));
        if !told {
            let _ = asked.write_all(format!("{e}\n").as_bytes());
        }
    }
}

fn open(env: Env, a: Android, package: &str) -> Result<(App, std::sync::mpsc::Receiver<Said>)> {
    let pm = env.get(a.context, "getPackageManager", "()Landroid/content/pm/PackageManager;", &[])?;
    let name = env.string(package);
    let info = env.get(pm, "getApplicationInfo", "(Ljava/lang/String;I)Landroid/content/pm/ApplicationInfo;", &[name.into(), 0.into()])?;
    let label = env.get(pm, "getApplicationLabel", "(Landroid/content/pm/ApplicationInfo;)Ljava/lang/CharSequence;", &[info.into()])?;
    let label = env.text(env.get(label, "toString", "()Ljava/lang/String;", &[])?);

    let phone = window().map_err(|e| format!("the phone's window service: {e}"))?;
    FromApp::Hello { version: VERSION, package: package.into(), label }.send(&phone).map_err(io)?;
    let (to, said) = channel();
    let (t, mut r) = (to.clone(), Reader::new(phone.try_clone().map_err(io)?));
    std::thread::spawn(move || {
        while let Ok(Some(m)) = r.to_app() {
            if t.send(Said::Phone(m)).is_err() {
                return;
            }
        }
        let _ = t.send(Said::Gone);
    });
    let app = App {
        env,
        a,
        package: package.into(),
        phone,
        to,
        display: null_mut(),
        number: -1,
        screen: None,
        buffers: vec![],
        last: 0,
        fresh: false,
        wanted: true,
        fingers: vec![],
        moved: false,
        down: 0,
        typing: false,
        look: 0,
    };
    Ok((app, said))
}

impl App {
    fn serve(&mut self, said: &std::sync::mpsc::Receiver<Said>) -> Result<()> {
        loop {
            let next = if self.look > 0 { said.recv_timeout(Duration::from_millis(250)) } else { said.recv().map_err(Into::into) };
            match next {
                Ok(Said::Phone(ToApp::Close)) => {
                    FromApp::Closed.send(&self.phone).map_err(io)?;
                    return Ok(());
                }
                Ok(Said::Phone(m)) => self.env.short(|| self.heard(m))?,
                Ok(Said::Picture) => {
                    self.fresh = true;
                    self.show()?;
                }
                Err(RecvTimeoutError::Timeout) => {
                    self.look -= 1;
                    self.env.short(|| self.text_wanted())?;
                }
                Ok(Said::Gone) | Err(_) => return Ok(()),
            }
        }
    }

    fn heard(&mut self, m: ToApp) -> Result<()> {
        match m {
            ToApp::Size { width, height, scale } => self.size(width, height, scale)?,
            ToApp::Release { id } => {
                self.buffers.iter_mut().filter(|b| b.id == id).for_each(|b| b.free = true);
                self.show()?;
            }
            ToApp::Next => {
                self.wanted = true;
                self.show()?;
            }
            ToApp::Touch { what, finger, x, y, .. } => self.touch(what, finger, x as f32, y as f32)?,
            ToApp::TouchDone => {
                if std::mem::take(&mut self.moved) {
                    self.send_touch(2)?;
                }
            }
            ToApp::TouchCancel => {
                if !self.fingers.is_empty() {
                    self.send_touch(3)?;
                }
                self.fingers.clear();
            }
            ToApp::Back => {
                self.look = 4;
                let handled = self.back()?;
                FromApp::BackDone { handled }.send(&self.phone).map_err(io)?;
            }
            ToApp::Text { text } => self.write(&text)?,
            ToApp::Key { code, down } => self.key(code, if down { 0 } else { 1 })?,
            ToApp::Freeze { frozen } => {
                if self.freeze(frozen) {
                    FromApp::Frozen { frozen }.send(&self.phone).map_err(io)?;
                }
            }
            ToApp::Close => {}
        }
        Ok(())
    }

    fn size(&mut self, width: u32, height: u32, scale: u32) -> Result<()> {
        let env = self.env;
        let screen = Screen::new(env, width, height, self.to.clone())?;
        let (w, h, dots) = (width as i32, height as i32, 160 * scale as i32);
        if self.display.is_null() {
            let dm = self.service("display")?;
            let d = env.get(
                dm,
                "createVirtualDisplay",
                "(Ljava/lang/String;IIILandroid/view/Surface;I)Landroid/hardware/display/VirtualDisplay;",
                &[env.string(&self.package).into(), w.into(), h.into(), dots.into(), screen.surface().into(), DISPLAY.into()],
            )?;
            self.display = env.keep(d);
            let d = env.get(d, "getDisplay", "()Landroid/view/Display;", &[])?;
            self.number = env.int(d, "getDisplayId", "()I", &[])?;
            // Android needs a moment until it knows the new display
            let mut left = 40;
            while let Err(e) = self.start() {
                left -= 1;
                if left == 0 || !e.contains("did not open") {
                    return Err(e);
                }
                std::thread::sleep(Duration::from_millis(150));
            }
        } else {
            env.act(self.display, "resize", "(III)V", &[w.into(), h.into(), dots.into()])?;
            env.act(self.display, "setSurface", "(Landroid/view/Surface;)V", &[screen.surface().into()])?;
        }
        if let Some(old) = self.screen.replace(screen) {
            old.end(env);
        }
        for b in self.buffers.drain(..) {
            FromApp::Forget { id: b.id }.send(&self.phone).map_err(io)?;
        }
        for _ in 0..3 {
            self.last += 1;
            let memory = sys::shared_memory("osmund-app", width as u64 * height as u64 * 4).map_err(io)?;
            let sent = memory.try_clone().map_err(io)?.into();
            FromApp::Buffer { id: self.last, width, height, stride: width * 4, memory: sent }.send(&self.phone).map_err(io)?;
            self.buffers.push(Buffer { id: self.last, memory, free: true });
        }
        (self.fresh, self.wanted) = (true, true);
        self.show()
    }

    /// Passes the newest picture on, if there is one, the phone wants it, and there is room.
    fn show(&mut self) -> Result<()> {
        if !self.fresh || !self.wanted {
            return Ok(());
        }
        let (Some(screen), Some(b)) = (&self.screen, self.buffers.iter_mut().find(|b| b.free)) else { return Ok(()) };
        let line = screen.width as usize * 4;
        let mut all = vec![0; line * screen.height as usize];
        self.fresh = false;
        if !screen.newest(|y, l| all[y * line..][..line].copy_from_slice(l)) {
            return Ok(());
        }
        b.memory.write_all_at(&all, 0).map_err(io)?;
        (b.free, self.wanted) = (false, false);
        FromApp::Frame { id: b.id }.send(&self.phone).map_err(io)
    }

    /// Android brings its own keyboard up, on a display nobody sees, when something wants text. Then the
    /// phone shows its keyboard.
    fn text_wanted(&mut self) -> Result<()> {
        let im = self.service("input_method")?;
        let on = self.env.int(im, "getInputMethodWindowVisibleHeight", "()I", &[])? > 0;
        if on != self.typing {
            self.typing = on;
            FromApp::Typing { on }.send(&self.phone).map_err(io)?;
        }
        Ok(())
    }

    fn service(&self, name: &str) -> Result<Object> {
        let n = self.env.string(name).into();
        self.env.get(self.a.context, "getSystemService", "(Ljava/lang/String;)Ljava/lang/Object;", &[n])
    }

    /// Opens the app on its display, or brings it back there.
    fn start(&self) -> Result<()> {
        let env = self.env;
        let pm = env.get(self.a.context, "getPackageManager", "()Landroid/content/pm/PackageManager;", &[])?;
        let n = env.string(&self.package).into();
        let intent = env.get(pm, "getLaunchIntentForPackage", "(Ljava/lang/String;)Landroid/content/Intent;", &[n])?;
        if intent.is_null() {
            return Err("this app has nothing to open".into());
        }
        env.get(intent, "addFlags", "(I)Landroid/content/Intent;", &[NEW_TASK.into()])?;
        let o = env.of("android/app/ActivityOptions", "makeBasic", "()Landroid/app/ActivityOptions;", &[])?;
        env.get(o, "setLaunchDisplayId", "(I)Landroid/app/ActivityOptions;", &[self.number.into()])?;
        let o = env.get(o, "toBundle", "()Landroid/os/Bundle;", &[])?;
        // Asked of the service itself, as Android's own tools do: we are no app that it knows
        let service = env.of("android/app/ActivityTaskManager", "getService", "()Landroid/app/IActivityTaskManager;", &[])?;
        let none = Value::from(null_mut());
        let shape = "(Landroid/app/IApplicationThread;Ljava/lang/String;Ljava/lang/String;Landroid/content/Intent;Ljava/lang/String;\
            Landroid/os/IBinder;Ljava/lang/String;IILandroid/app/ProfilerInfo;Landroid/os/Bundle;I)I";
        let us = env.string("android").into();
        let a = [none, us, none, intent.into(), none, none, none, 0.into(), 0.into(), none, o.into(), 0.into()];
        match env.int(service, "startActivityAsUser", shape, &a)? {
            0..100 => Ok(()),
            n => Err(format!("Android did not open it ({n})")),
        }
    }

    fn touch(&mut self, what: Touch, finger: i32, x: f32, y: f32) -> Result<()> {
        let at = self.fingers.iter().position(|f| f.0 == finger);
        match (what, at) {
            (Touch::Down, None) if self.fingers.len() < 10 => {
                self.fingers.push((finger, x, y));
                let n = self.fingers.len() as i32 - 1;
                if n == 0 {
                    self.down = now();
                }
                self.send_touch(if n == 0 { 0 } else { 5 | n << 8 })
            }
            (Touch::Move, Some(i)) => {
                (self.fingers[i].1, self.fingers[i].2) = (x, y);
                self.moved = true;
                Ok(())
            }
            (Touch::Up, Some(i)) => {
                let last = self.fingers.len() == 1;
                self.send_touch(if last { 1 } else { 6 | (i as i32) << 8 })?;
                self.fingers.remove(i);
                self.look = 6;
                Ok(())
            }
            _ => Ok(()),
        }
    }

    fn send_touch(&self, action: i32) -> Result<()> {
        let env = self.env;
        let (mut who, mut places) = (vec![], vec![]);
        for (id, x, y) in &self.fingers {
            let p = env.new("android/view/MotionEvent$PointerProperties", "()V", &[])?;
            env.set(p, "id", *id, "I")?;
            env.set(p, "toolType", 1, "I")?;
            who.push(p);
            let c = env.new("android/view/MotionEvent$PointerCoords", "()V", &[])?;
            for (name, v) in [("x", *x), ("y", *y), ("pressure", 1.0), ("size", 1.0)] {
                env.set(c, name, v, "F")?;
            }
            places.push(c);
        }
        let who = env.list("android/view/MotionEvent$PointerProperties", &who)?;
        let places = env.list("android/view/MotionEvent$PointerCoords", &places)?;
        let a: [Value; 14] = [
            self.down.into(),
            now().into(),
            action.into(),
            (self.fingers.len() as i32).into(),
            who.into(),
            places.into(),
            0.into(),
            0.into(),
            1.0f32.into(),
            1.0f32.into(),
            0.into(),
            0.into(),
            TOUCHSCREEN.into(),
            0.into(),
        ];
        let shape = "(JJII[Landroid/view/MotionEvent$PointerProperties;[Landroid/view/MotionEvent$PointerCoords;IIFFIIII)Landroid/view/MotionEvent;";
        let e = env.of("android/view/MotionEvent", "obtain", shape, &a)?;
        self.inject(e, false)
    }

    /// Gives an event to Android as if it came from this display's own screen or keyboard.
    fn inject(&self, event: Object, wait: bool) -> Result<()> {
        let env = self.env;
        env.act(event, "setDisplayId", "(I)V", &[self.number.into()])?;
        let im = env.of("android/hardware/input/InputManagerGlobal", "getInstance", "()Landroid/hardware/input/InputManagerGlobal;", &[])?;
        let how = if wait { 2 } else { 0 };
        env.yes(im, "injectInputEvent", "(Landroid/view/InputEvent;I)Z", &[event.into(), how.into()]).map(drop)
    }

    fn key(&self, code: i32, action: i32) -> Result<()> {
        let t = now();
        let a: [Value; 10] =
            [t.into(), t.into(), action.into(), code.into(), 0.into(), 0.into(), (-1).into(), 0.into(), 0.into(), KEYBOARD.into()];
        let e = self.env.new("android/view/KeyEvent", "(JJIIIIIIII)V", &a)?;
        self.inject(e, action == 1)
    }

    fn write(&self, text: &str) -> Result<()> {
        let env = self.env;
        // What has no key, such as £ or é, goes in by pasting
        let mut rest = String::new();
        for c in text.chars() {
            if c == '\n' {
                self.paste(&mut rest)?;
                self.key(66, 0)?;
                self.key(66, 1)?;
                continue;
            }
            let map = env.of("android/view/KeyCharacterMap", "load", "(I)Landroid/view/KeyCharacterMap;", &[(-1).into()])?;
            let s = env.string(&c.to_string());
            let s = env.get(s, "toCharArray", "()[C", &[])?;
            let events = env.get(map, "getEvents", "([C)[Landroid/view/KeyEvent;", &[s.into()])?;
            if events.is_null() {
                rest.push(c);
                continue;
            }
            self.paste(&mut rest)?;
            let all = env.of("java/util/Arrays", "asList", "([Ljava/lang/Object;)Ljava/util/List;", &[events.into()])?;
            for i in 0..env.int(all, "size", "()I", &[])? {
                let e = env.get(all, "get", "(I)Ljava/lang/Object;", &[i.into()])?;
                self.inject(e, false)?;
            }
        }
        self.paste(&mut rest)
    }

    fn paste(&self, text: &mut String) -> Result<()> {
        if text.is_empty() {
            return Ok(());
        }
        let env = self.env;
        let board = self.service("clipboard")?;
        let t = env.string(text).into();
        text.clear();
        let shape = "(Ljava/lang/CharSequence;Ljava/lang/CharSequence;)Landroid/content/ClipData;";
        let clip = env.of("android/content/ClipData", "newPlainText", shape, &[t, t])?;
        env.act(board, "setPrimaryClip", "(Landroid/content/ClipData;)V", &[clip.into()])?;
        self.key(PASTE, 0)?;
        self.key(PASTE, 1)?;
        // It is the app's to read for just that moment
        std::thread::sleep(Duration::from_millis(120));
        env.act(board, "clearPrimaryClip", "()V", &[])
    }

    fn tasks(&self) -> Result<i32> {
        let env = self.env;
        let m = env.of("android/app/ActivityTaskManager", "getInstance", "()Landroid/app/ActivityTaskManager;", &[])?;
        let l = env.get(m, "getTasks", "(IZZI)Ljava/util/List;", &[9.into(), false.into(), false.into(), self.number.into()])?;
        let (n, mut shown) = (env.int(l, "size", "()I", &[])?, 0);
        for i in 0..n {
            let t = env.get(l, "get", "(I)Ljava/lang/Object;", &[i.into()])?;
            shown += env.yes(t, "isVisible", "()Z", &[])? as i32;
        }
        Ok(shown)
    }

    /// Android's own Back. If that left the display empty, there was nothing to go back to: the app is
    /// put back, ready for when it is opened again, and the phone goes home.
    fn back(&self) -> Result<bool> {
        self.key(BACK, 0)?;
        self.key(BACK, 1)?;
        std::thread::sleep(Duration::from_millis(250));
        if self.tasks()? > 0 {
            return Ok(true);
        }
        self.start()?;
        Ok(false)
    }

    /// Android's own way to stop an app, which makes sure that no call to it is lost.
    fn freeze(&self, frozen: bool) -> bool {
        let what = if frozen { "freeze" } else { "unfreeze" };
        let mut c = Command::new("/system/bin/cmd");
        c.args(["activity", what, "--sticky", &self.package]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        c.status().is_ok_and(|s| s.success())
    }

    fn end(&mut self) {
        if !self.display.is_null() {
            let _ = self.env.act(self.display, "release", "()V", &[]);
            self.env.unkeep(self.display);
        }
        if let Some(s) = self.screen.take() {
            s.end(self.env);
        }
    }
}
