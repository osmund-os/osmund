//! The loop: keys from the shell, the compositor's events, settings that change, and now and then a word to keep.

use std::collections::VecDeque;
use std::ffi::OsStr;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::Path;
use std::time::{Duration, Instant};

use rustix::event::{poll, PollFd, PollFlags, Timespec};
use rustix::fs::inotify;

use crate::learned::Learned;
use crate::link::{newer, Edit, Local, Op, Places, Press, State};
use crate::method::Method;
use crate::typist::{Act, Field, Typist};
use crate::words::Words;

/// A program that says something this long after the last key isn't catching up any more
const QUIET: Duration = Duration::from_millis(300);
/// The longest a key waits for the program to show what was typed before it
const CATCH_UP: Duration = Duration::from_millis(400);
/// Learned words are written this long after they were typed
const KEEP: Duration = Duration::from_secs(20);

struct Desk {
    typist: Typist,
    method: Method,
    places: Places,
    /// One of the shell's own boxes has the keyboard
    local: bool,
    /// What the shell sent and isn't done yet, and the number of the last thing that came
    held: VecDeque<(u64, Op)>,
    came: u64,
    /// The number of the last thing done
    done: u64,
    started: Instant,
    typed_at: Option<Instant>,
    /// The program said something that didn't fit what was typed. It is looked at again once it is quiet
    unsure: bool,
    keep_at: Option<Instant>,
    said: State,
}

fn say(line: &impl serde::Serialize) -> io::Result<()> {
    let mut text = serde_json::to_vec(line)?;
    text.push(b'\n');
    let mut out = io::stdout().lock();
    out.write_all(&text)?;
    out.flush()
}

impl Desk {
    fn quiet(&self) -> bool {
        self.typed_at.is_none_or(|t| t.elapsed() >= QUIET)
    }

    /// The compositor said something about the box
    fn look(&mut self, fresh: bool) {
        if self.local {
            return;
        }
        let field = self.method.field();
        if fresh {
            self.typist.enter(field);
        } else if *self.typist.field() != field {
            self.typist.change(field);
        }
        self.typist.marked(self.method.marked());
        if let Some((before, after)) = self.method.around() {
            let quiet = fresh || self.quiet();
            self.unsure = !self.typist.told(before, after, quiet);
        }
    }

    fn does(&mut self, op: Op) -> io::Result<()> {
        let now = self.started.elapsed();
        let acts = match op {
            Op::Text { text } => self.typist.text(&text, now),
            Op::Pick { text } => self.typist.pick(&text),
            Op::Swap { text } => self.typist.swap(&text),
            Op::Put { text } => self.typist.put(&text),
            Op::Press { key, ctrl, alt, shift, times } => self.typist.press(&key, ctrl, alt, shift, times),
            Op::Local { field, before, after } => {
                self.local = true;
                self.typist.enter(Field { known: true, ..field });
                self.typist.told(&before, &after, true);
                return Ok(());
            }
            Op::Here { before, after } => {
                if self.local {
                    self.typist.told(&before, &after, true);
                }
                return Ok(());
            }
            Op::Away => {
                if self.local {
                    self.local = false;
                    self.look(true);
                }
                return Ok(());
            }
            Op::Forget => return self.typist.mine.forget(&self.places.learned),
        };
        self.typed_at = Some(Instant::now());
        for a in &acts {
            if self.local {
                say(&match a {
                    Act::Edit { erase, text } => Local { edit: Some(Edit { erase: erase.chars().count(), text }), press: None },
                    Act::Press { key, ctrl, times, .. } => Local { edit: None, press: Some(Press { key, ctrl: *ctrl, times: *times }) },
                })?;
            } else {
                self.method.act(a)?;
            }
        }
        if self.typist.mine.changed && self.keep_at.is_none() {
            self.keep_at = Some(Instant::now() + KEEP);
        }
        Ok(())
    }

    fn take_queue(&mut self) -> io::Result<()> {
        let text = fs::read_to_string(&self.places.queue).unwrap_or_default();
        self.held.extend(newer(&text, &mut self.came));
        Ok(())
    }

    /// The first thing takes letters away, and the program is still busy with the ones before
    fn waits(&self) -> bool {
        let takes = match self.held.front() {
            Some((_, Op::Text { text })) => self.typist.takes(text),
            Some((_, Op::Press { key, .. })) => key == "erase" || key == "word",
            Some((_, Op::Pick { .. } | Op::Swap { .. })) => true,
            _ => false,
        };
        takes && !self.local && !self.typist.seen() && self.typed_at.is_some_and(|t| t.elapsed() < CATCH_UP)
    }

    fn work(&mut self) -> io::Result<()> {
        while !self.waits() {
            let Some((n, op)) = self.held.pop_front() else { break };
            self.does(op)?;
            self.done = n;
        }
        Ok(())
    }

    fn tell(&mut self) -> io::Result<()> {
        let f = self.typist.field().clone();
        let now = State {
            on: self.method.on(),
            asked: self.method.asked,
            local: self.local,
            kind: f.kind,
            enter: f.enter,
            lines: f.lines,
            private: f.private,
            shown: self.typist.shown(),
            done: self.done,
        };
        if now != self.said {
            say(&now)?;
            self.said = now;
        }
        Ok(())
    }

    fn keep(&mut self) {
        self.keep_at = None;
        if self.typist.mine.changed && self.typist.set.learning {
            // Without room or rights the words are only known until the session ends
            let _ = self.typist.mine.save(&self.places.learned);
        }
    }

    fn wait(&self) -> Option<Duration> {
        let quiet = self.unsure.then(|| self.typed_at.map_or(Duration::ZERO, |t| QUIET.saturating_sub(t.elapsed())));
        let keep = self.keep_at.map(|t| t.saturating_duration_since(Instant::now()));
        let held = self.waits().then(|| self.typed_at.map_or(Duration::ZERO, |t| CATCH_UP.saturating_sub(t.elapsed())));
        quiet.into_iter().chain(keep).chain(held).min()
    }
}

fn private_dir(path: &Path) -> io::Result<&Path> {
    let dir = path.parent().unwrap_or(Path::new("/"));
    DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    Ok(dir)
}

/// Runs until the shell or the compositor goes away
pub fn run(places: Places) -> io::Result<()> {
    let notes = inotify::init(inotify::CreateFlags::CLOEXEC | inotify::CreateFlags::NONBLOCK)?;
    let when = inotify::WatchFlags::CLOSE_WRITE | inotify::WatchFlags::MOVED_TO | inotify::WatchFlags::DELETE;
    inotify::add_watch(&notes, private_dir(&places.settings)?, when)?;
    // Empty, and for nobody else, before anything is put in it
    let _ = fs::remove_file(&places.queue);
    OpenOptions::new().write(true).create_new(true).mode(0o600).open(&places.queue)?;
    inotify::add_watch(&notes, &places.queue, inotify::WatchFlags::CLOSE_WRITE)?;

    let typist = Typist::new(Words::new(), Learned::load(&places.learned), places.read_settings());
    let mut desk = Desk {
        typist,
        method: Method::open()?,
        places,
        local: false,
        held: VecDeque::new(),
        came: 0,
        done: 0,
        started: Instant::now(),
        typed_at: None,
        unsure: false,
        keep_at: None,
        said: State::default(),
    };
    desk.typist.enter(desk.method.field());
    say(&desk.said)?;
    let settings = desk.places.settings.file_name().map(OsStr::to_owned).unwrap_or_default();
    let mut names = [std::mem::MaybeUninit::uninit(); 2048];
    loop {
        let wait = desk.wait().map(|d| Timespec { tv_sec: d.as_secs() as i64, tv_nsec: i64::from(d.subsec_nanos()) });
        let out = io::stdout();
        let mut fds = [
            PollFd::from_borrowed_fd(desk.method.fd(), PollFlags::IN),
            PollFd::new(&notes, PollFlags::IN),
            // Nobody reads what we say: the shell has gone
            PollFd::new(&out, PollFlags::empty()),
        ];
        match poll(&mut fds, wait.as_ref()) {
            Ok(_) | Err(rustix::io::Errno::INTR) => {}
            Err(e) => return Err(e.into()),
        }
        let [wayland, noted, gone] = fds.map(|f| f.revents());
        if gone.intersects(PollFlags::ERR | PollFlags::HUP) {
            desk.keep();
            return Ok(());
        }
        if !wayland.is_empty() {
            let asked = desk.method.asked;
            match desk.method.read() {
                Ok(true) => desk.look(desk.method.asked != asked || !desk.method.on()),
                Ok(false) => {}
                Err(e) => {
                    desk.keep();
                    return Err(e);
                }
            }
            if desk.method.refused {
                return Err(io::Error::new(io::ErrorKind::AddrInUse, "another input method is running"));
            }
        }
        if !noted.is_empty() {
            let mut reader = inotify::Reader::new(&notes, &mut names);
            let mut changed = false;
            while let Ok(e) = reader.next() {
                changed |= e.file_name().is_some_and(|n| n.to_bytes() == settings.as_encoded_bytes());
            }
            if changed {
                desk.typist.set = desk.places.read_settings();
            }
            desk.take_queue()?;
        }
        if desk.unsure && desk.quiet() {
            desk.look(false);
        }
        if desk.keep_at.is_some_and(|t| t <= Instant::now()) {
            desk.keep();
        }
        desk.work()?;
        desk.tell()?;
    }
}
