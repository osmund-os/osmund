//! The loop: keys from the shell, the compositor's events, settings that change, and now and then a word to keep.

use std::ffi::OsStr;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::Path;
use std::time::{Duration, Instant};

use rustix::event::{poll, PollFd, PollFlags, Timespec};
use rustix::fs::inotify;

use crate::clip::Clip;
use crate::emoji::Emoji;
use crate::feel::Feel;
use crate::learned::Learned;
use crate::link::{newer, Clips, Edit, Found, Local, Op, Page, Places, Press, State};
use crate::method::Method;
use crate::talk::{self, Said, Talk};
use crate::typist::{last_letter, Act, Field, Kind, Typist};
use crate::words::Words;

/// A program that says something this long after the last key isn't catching up any more
const QUIET: Duration = Duration::from_millis(300);
/// A box that says what is in it has shown a letter by then
const PROOF: Duration = Duration::from_millis(1200);
/// Learned words are written this long after they were typed
const KEEP: Duration = Duration::from_secs(20);

struct Desk {
    typist: Typist,
    method: Method,
    feel: Feel,
    emoji: Emoji,
    places: Places,
    /// One of the shell's own boxes has the keyboard
    local: bool,
    /// The number of the last thing done
    done: u64,
    started: Instant,
    typed_at: Option<Instant>,
    /// The program said something that didn't fit what was typed. It is looked at again once it is quiet
    unsure: bool,
    keep_at: Option<Instant>,
    covers: u32,
    talk: Option<Talk>,
    /// Spoken words that wait until the box has shown their first letter, since when, and which box
    held: Option<(String, Instant, talk::Box)>,
    /// A speech engine is there. Looked up when a box begins
    talks: bool,
    trouble: String,
    said: State,
    noted: Option<(bool, u32)>,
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

    fn this_box(&self) -> talk::Box {
        talk::Box {
            asked: self.method.asked,
            local: self.local,
            kind: self.typist.field().kind,
        }
    }

    /// Voice typing ends with its box
    fn mind_talk(&mut self) -> io::Result<()> {
        let (now, field) = (self.this_box(), self.typist.field());
        if self.talk.as_ref().is_some_and(|t| !t.belongs(now, field)) {
            self.talk = None;
        }
        let Some((rest, since, at)) = self.held.take() else {
            return Ok(());
        };
        if at != now && !(field.private && at.asked == now.asked && at.local == now.local) {
            // Another box: what was for the last one is gone
        } else if self.typist.proven() {
            let acts = self.typist.put(&rest);
            self.acts(&acts)?;
        } else if field.private || since.elapsed() >= PROOF && field.known {
            self.take_back()?;
            self.trouble = "This box hides what is typed, so voice typing stays out of it".into();
        } else if since.elapsed() >= PROOF {
            // This program never says what is in its boxes, and called this one ordinary
            let acts = self.typist.put(&rest);
            self.acts(&acts)?;
        } else {
            self.held = Some((rest, since, at));
        }
        Ok(())
    }

    /// The one letter that was to show whether the box hides it
    fn take_back(&mut self) -> io::Result<()> {
        self.talk = None;
        self.held = None;
        let acts = self.typist.press("erase", false, false, false, 1);
        self.acts(&acts)
    }

    fn speak(&mut self, text: &str) -> io::Result<()> {
        if let Some((rest, ..)) = &mut self.held {
            rest.push_str(text);
            return Ok(());
        }
        let first = text.chars().next().map_or(0, char::len_utf8);
        let now = if self.typist.proven() {
            text
        } else {
            &text[..first]
        };
        if now.len() < text.len() {
            self.held = Some((text[now.len()..].into(), Instant::now(), self.this_box()));
        }
        let acts = self.typist.speak(now);
        self.acts(&acts)
    }

    fn hear_talk(&mut self) -> io::Result<()> {
        let all = self.talk.as_mut().map(Talk::read).unwrap_or_default();
        for said in all {
            // Each time: typing can show that the box was private after all
            self.mind_talk()?;
            if self.talk.is_none() {
                break;
            }
            match said {
                Said::Put(text) => {
                    self.speak(&text)?;
                }
                Said::Over(why) => {
                    self.talk = None;
                    self.trouble = why;
                }
            }
        }
        Ok(())
    }

    /// The compositor said something about the box
    fn look(&mut self, fresh: bool) {
        if self.local {
            return;
        }
        let field = self.method.field();
        if fresh {
            self.talks = talk::engine(&self.places.settings).is_some();
            self.typist.enter(field);
        } else {
            self.typist.change(field);
        }
        if let Some((before, after)) = self.method.around() {
            let quiet = fresh || self.quiet();
            self.unsure = !self.typist.told(before, after, quiet);
            self.method.hidden = self.typist.field().private;
        }
    }

    fn does(&mut self, op: Op) -> io::Result<()> {
        let now = self.started.elapsed();
        let acts = match op {
            Op::Text { text } => self.typist.text(&text, now),
            Op::Pick { text } => self.typist.pick(&text),
            Op::Swap { text } => self.typist.swap(&text),
            Op::Put { text } => self.typist.put(&text),
            Op::Emoji { text } if self.emoji.known(&text) => self.typist.emoji(&text),
            Op::Emoji { .. } => return Ok(()),
            Op::Emojis => {
                let (emoji, groups) = self.emoji.list();
                return say(&Page {
                    emoji,
                    groups,
                    recent: self.typist.mine.emoji(),
                });
            }
            Op::Find { text } => {
                let found = self
                    .emoji
                    .find(&text, 12)
                    .into_iter()
                    .map(String::from)
                    .collect();
                return say(&Found { found, asked: text });
            }
            Op::Tones { text } => {
                return say(&Found {
                    found: self.emoji.tones(&text),
                    asked: text,
                })
            }
            Op::Swipe { points, keys, wide } if self.typist.set.swipe && wide > 1.0 => {
                self.typist.swipe(&points, &keys, wide)
            }
            Op::Swipe { .. } => return Ok(()),
            Op::Press {
                key,
                ctrl,
                alt,
                shift,
                times,
            } => self.typist.press(&key, ctrl, alt, shift, times),
            Op::Local {
                field,
                before,
                after,
            } => {
                self.local = true;
                self.talks = talk::engine(&self.places.settings).is_some();
                self.typist.enter(Field {
                    known: true,
                    ..field
                });
                self.typist.ours();
                self.typist.told(&before, &after, true);
                return Ok(());
            }
            Op::Here { before, after } => {
                if self.local {
                    self.typist.told(&before, &after, true);
                }
                return Ok(());
            }
            Op::Copy { text, secret } => return self.method.copy(text, secret),
            Op::Unclip => {
                if let Some(c) = &mut self.method.clip {
                    c.forget();
                }
                return Ok(());
            }
            Op::Covers { points } => {
                self.covers = points;
                return Ok(());
            }
            Op::Paste { text } => {
                if let Some(text) = text {
                    self.method.copy(text, false)?;
                }
                if self.local {
                    let text = self
                        .method
                        .clip
                        .as_ref()
                        .map_or("", |c| c.now())
                        .to_string();
                    self.typist.put(&text)
                } else {
                    // The program's own paste: a terminal then knows it is one, and runs none of its lines
                    self.typist.press(
                        "v",
                        true,
                        false,
                        self.typist.field().kind == Kind::Terminal,
                        1,
                    )
                }
            }
            Op::Down => {
                let set = &self.typist.set;
                self.feel.key(set.vibration, set.strength, set.sound);
                return Ok(());
            }
            Op::Buzz { ms, strength } => {
                self.feel.buzz(ms, strength);
                return Ok(());
            }
            Op::Moved => {
                if !self.local {
                    self.typist.tapped();
                }
                return Ok(());
            }
            Op::Talk { on: true } => {
                self.trouble.clear();
                let f = self.typist.field();
                if self.talk.is_none() && talk::fits(f) {
                    if let Some(e) = talk::engine(&self.places.settings) {
                        match Talk::start(&e, f.lines, self.this_box()) {
                            Ok(t) => self.talk = Some(t),
                            Err(_) => self.trouble = "The speech engine didn't start".into(),
                        }
                    }
                }
                return Ok(());
            }
            Op::Talk { on: false } => {
                if let Some(t) = &mut self.talk {
                    t.finish();
                }
                return Ok(());
            }
            Op::Hush => {
                self.talk = None;
                self.trouble.clear();
                if self.held.is_some() {
                    self.take_back()?;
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
        self.acts(&acts)
    }

    fn acts(&mut self, acts: &[Act]) -> io::Result<()> {
        self.typed_at = Some(Instant::now());
        for a in acts {
            if self.local {
                say(&match a {
                    Act::Edit { erase, text } => Local {
                        edit: Some(Edit {
                            erase: letters(erase),
                            text,
                        }),
                        press: None,
                    },
                    Act::Press {
                        key, ctrl, times, ..
                    } => Local {
                        edit: None,
                        press: Some(Press {
                            key,
                            ctrl: *ctrl,
                            times: *times,
                        }),
                    },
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
        let mut came = self.done;
        for (n, op) in newer(&text, &mut came) {
            self.does(op)?;
            self.done = n;
        }
        self.done = came;
        Ok(())
    }

    fn tell(&mut self) -> io::Result<()> {
        if let Some(c) = self.method.clip.as_mut().filter(|c| c.changed) {
            c.changed = false;
            say(&Clips {
                clips: c.recent().collect(),
                clip: c.now(),
            })?;
        }
        let note = Some((self.method.on(), self.covers));
        if note != self.noted {
            self.noted = note;
            let (wanted, covers) = (self.method.on(), self.covers);
            let new = self.places.wanted.with_extension("new");
            fs::write(
                &new,
                format!("{{\"wanted\": {wanted}, \"covers\": {covers}}}\n"),
            )?;
            fs::rename(&new, &self.places.wanted)?;
        }
        let f = self.typist.field().clone();
        let now = State {
            on: self.method.on(),
            asked: self.method.asked,
            local: self.local,
            kind: f.kind,
            enter: f.enter,
            lines: f.lines,
            private: f.private,
            feel: self.typist.set.sound || self.typist.set.vibration && self.feel.there(),
            talks: self.talk.is_some() || self.talks && talk::fits(self.typist.field()),
            talk: self.talk.as_ref().map(|t| t.sign.clone()),
            trouble: self.trouble.clone(),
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

    fn wait(&mut self) -> Option<Duration> {
        let clip = self.method.clip.as_mut().and_then(Clip::tidy);
        let quiet = self.unsure.then(|| {
            self.typed_at
                .map_or(Duration::ZERO, |t| QUIET.saturating_sub(t.elapsed()))
        });
        let keep = self
            .keep_at
            .map(|t| t.saturating_duration_since(Instant::now()));
        quiet
            .into_iter()
            .chain(keep)
            .chain(clip)
            .chain(self.feel.tidy())
            .chain(
                self.held
                    .as_ref()
                    .map(|h| PROOF.saturating_sub(h.1.elapsed())),
            )
            .min()
    }
}

/// How many letters there are, a flag or a joined emoji being one
fn letters(mut text: &str) -> usize {
    let mut n = 0;
    while !text.is_empty() {
        text = &text[..text.len() - last_letter(text)];
        n += 1;
    }
    n
}

fn private_dir(path: &Path) -> io::Result<&Path> {
    let dir = path.parent().unwrap_or(Path::new("/"));
    DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    Ok(dir)
}

/// Runs until the shell or the compositor goes away
pub fn run(places: Places) -> io::Result<()> {
    let notes = inotify::init(inotify::CreateFlags::CLOEXEC | inotify::CreateFlags::NONBLOCK)?;
    let when = inotify::WatchFlags::CLOSE_WRITE
        | inotify::WatchFlags::MOVED_TO
        | inotify::WatchFlags::DELETE;
    inotify::add_watch(&notes, private_dir(&places.settings)?, when)?;
    // Empty, and for nobody else, before anything is put in it
    let _ = fs::remove_file(&places.queue);
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&places.queue)?;
    // The shell puts a new file in its place each time, so it is the folder that is watched
    inotify::add_watch(&notes, private_dir(&places.queue)?, when)?;

    let typist = Typist::new(
        Words::new(),
        Learned::load(&places.learned),
        places.read_settings(),
    );
    let mut desk = Desk {
        typist,
        method: Method::open()?,
        emoji: Emoji::new(),
        feel: Feel::new(
            private_dir(&places.queue)?.to_path_buf(),
            places.volume.clone(),
        ),
        places,
        local: false,
        done: 0,
        started: Instant::now(),
        typed_at: None,
        unsure: false,
        keep_at: None,
        covers: 0,
        talk: None,
        held: None,
        talks: false,
        trouble: String::new(),
        said: State::default(),
        noted: None,
    };
    desk.typist.enter(desk.method.field());
    say(&desk.said)?;
    let settings = desk
        .places
        .settings
        .file_name()
        .map(OsStr::to_owned)
        .unwrap_or_default();
    let mut names = [std::mem::MaybeUninit::uninit(); 2048];
    loop {
        let wait = desk.wait().map(|d| Timespec {
            tv_sec: d.as_secs() as i64,
            tv_nsec: i64::from(d.subsec_nanos()),
        });
        let out = io::stdout();
        let coming = desk.method.clip.as_ref().and_then(Clip::fd);
        let mut fds = vec![
            PollFd::from_borrowed_fd(desk.method.fd(), PollFlags::IN),
            PollFd::new(&notes, PollFlags::IN),
            // Nobody reads what we say: the shell has gone
            PollFd::new(&out, PollFlags::empty()),
        ];
        fds.extend(coming.map(|c| PollFd::from_borrowed_fd(c, PollFlags::IN)));
        let talk_at = desk.talk.as_ref().map(|t| {
            fds.push(PollFd::from_borrowed_fd(t.fd(), PollFlags::IN));
            fds.len() - 1
        });
        let has_clip = coming.is_some();
        match poll(&mut fds, wait.as_ref()) {
            Ok(_) | Err(rustix::io::Errno::INTR) => {}
            Err(e) => return Err(e.into()),
        }
        let got = |i: usize| fds.get(i).map_or(PollFlags::empty(), PollFd::revents);
        let (wayland, noted, gone) = (got(0), got(1), got(2));
        let clip = if has_clip { got(3) } else { PollFlags::empty() };
        let talked = talk_at.is_some_and(|i| !got(i).is_empty());
        if !clip.is_empty() {
            if let Some(c) = &mut desk.method.clip {
                c.read();
            }
        }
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
                return Err(io::Error::new(
                    io::ErrorKind::AddrInUse,
                    "another input method is running",
                ));
            }
        }
        if !noted.is_empty() {
            let mut reader = inotify::Reader::new(&notes, &mut names);
            let mut changed = false;
            while let Ok(e) = reader.next() {
                changed |= e
                    .file_name()
                    .is_some_and(|n| n.to_bytes() == settings.as_encoded_bytes());
            }
            if changed {
                desk.typist.set = desk.places.read_settings();
            }
            desk.take_queue()?;
        }
        desk.mind_talk()?;
        // After the compositor's news and the shell's, so that words never go to a box that has gone
        if talked && desk.talk.is_some() {
            desk.hear_talk()?;
        }
        if desk.unsure && desk.quiet() {
            desk.look(false);
        }
        if desk.keep_at.is_some_and(|t| t <= Instant::now()) {
            desk.keep();
        }
        desk.tell()?;
    }
}
