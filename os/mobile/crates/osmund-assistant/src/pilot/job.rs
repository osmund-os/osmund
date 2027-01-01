//! One task from start to end.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use super::act::{self, Act, Scale, Target, Way};
use super::brain::{self, Brain, News, Outcome, Turn, NOT_RUN};
use super::diary::Diary;
use super::eyes::{self, Awake, Eyes, Seen, Thing};
use super::glass::{Front, Glass, Rect};
use super::guard::{self, describe, host, is_money, Cleared, Deed, Scene};
use super::picture::Picture;
use super::there::There;
use super::{End, Task, Tools};
use crate::apps;
use crate::gate::{refused, Answer, Card, UNLOCK_FIRST};
use crate::run::{Stops, STOPPED};
use crate::screen::Where;
use crate::store::Places;
use crate::{one_line, said, Problem, Result};

/// Dots across in a picture for the AI: half of the phone's, so it stays sharp. 1,300 tokens or so
const PICTURE: usize = 720;
const CHANGED: &str = "The screen changed first, so nothing was touched";
const THEIRS: &str =
    "The user had the phone for a moment and gave it back. The screen is as it is now";
const NOT_FOR_IT: &str = "Something else has the screen now";

pub(super) fn terminal_file(p: &Places) -> PathBuf {
    p.runtime.join("assistant-terminal")
}

/// One look: what the app says, and where it is.
#[derive(Default)]
struct Now {
    seen: Seen,
    front: Option<Front>,
    who: String,
    covers: Vec<Rect>,
}

struct Job<'a> {
    t: &'a Tools<'a>,
    /// The person's own words
    request: String,
    about: String,
    has_read: bool,
    glass: Glass,
    eyes: Option<Eyes>,
    now: Now,
    /// The screen the AI was given last. Its numbers are the ones the AI means, however often we looked since
    told: Seen,
    /// The app and the page that were read before, and had all their words
    known: (String, String),
    /// The last picture the AI was given, and how to read places in it
    given: Option<(Scale, Rect, Picture)>,
    typed: Vec<(String, String)>,
    /// The same by the boxes' own places on the bus, as two can have one name
    mine: Vec<(String, String)>,
    typed_on: String,
    searching: bool,
    diary: Diary,
    deeds: u32,
    cards: u32,
    /// Time that was the person's and not ours
    theirs: Duration,
    /// Where the touchscreen's reader says that a finger landed, and what it said last
    finger: PathBuf,
    /// Found while something was being finished, for the next time it is asked
    held: Option<Halt>,
    fingers: Vec<u8>,
}

/// Why the rest of what was wanted is left.
enum Halt {
    Problem(String),
    /// The person has or had the screen
    Theirs(String),
    /// It is over
    Over(Problem),
}

impl From<Problem> for Halt {
    fn from(p: Problem) -> Self {
        Self::Problem(p.0)
    }
}

type Go<T> = std::result::Result<T, Halt>;

fn broken(e: &std::io::Error) -> Problem {
    Problem(format!("The screen can't be used: {e}"))
}

/// Whether apps may be used at all now.
fn free(w: &Where) -> Result<()> {
    if w.locked {
        said(UNLOCK_FIRST)
    } else if w.busy.is_empty() {
        Ok(())
    } else {
        said("There is a call or an alarm, so I stopped here")
    }
}

/// Where things are. A shell that is busy drawing is asked again; until it answers nothing is done.
fn patiently(t: &Tools) -> Result<Where> {
    for _ in 0..3 {
        if let Ok(w) = t.shell.whereabouts() {
            return Ok(w);
        }
        if t.work.stopped() {
            return said(STOPPED);
        }
    }
    t.shell.whereabouts()
}

pub(super) fn run(task: &Task, t: &Tools) -> Result<End> {
    let w = patiently(t)?;
    if w.locked {
        return said(UNLOCK_FIRST);
    }
    if !w.busy.is_empty() {
        return said("I don't use apps during a call or while something rings");
    }
    let pictures = t.settings.apps == "pictures" && t.settings.ai != "computer";
    let mut brain = brain::open(t.settings, t.places, pictures, t.plan.as_deref())?;
    let glass = Glass::open().map_err(|e| broken(&e))?;
    // Apps speak only until this ends, however it ends
    let _awake = Awake::new();
    let mut job = Job {
        t,
        request: task.words.into(),
        about: task.about.into(),
        has_read: task.has_read,
        glass,
        eyes: Eyes::open().ok(),
        now: Now::default(),
        told: Seen::default(),
        known: Default::default(),
        given: None,
        typed: Vec::new(),
        mine: Vec::new(),
        typed_on: String::new(),
        searching: false,
        diary: Diary::begin(t.places, task.words),
        deeds: 0,
        cards: 0,
        theirs: Duration::ZERO,
        finger: std::env::var_os("OSMUND_TOUCHED")
            .map_or_else(|| "/run/osmund/touched".into(), PathBuf::from),
        fingers: Vec::new(),
        held: None,
    };
    job.felt();
    let began = Instant::now();
    let r = job.go(brain.as_mut(), pictures, began);
    let s = brain.spent();
    let took = began.elapsed().saturating_sub(job.theirs).as_secs();
    let (words, done) = match &r {
        Ok(e) => (e.words.as_str(), e.done),
        Err(e) => (e.0.as_str(), false),
    };
    job.diary.end(words, done, s, took);
    let cost = if t.settings.ai == "claude-api" {
        format!(", about ${:.3}", s.dollars)
    } else {
        String::new()
    };
    t.host.note(
        "did",
        &format!(
            "Used apps: {} steps in {took} s, asked the AI {} times{cost}",
            job.deeds, s.turns
        ),
    );
    r
}

impl Job<'_> {
    fn go(&mut self, brain: &mut dyn Brain, pictures: bool, began: Instant) -> Result<End> {
        let who = crate::mind::who(self.t.settings);
        self.look(false)?;
        let mut news = News {
            request: Some(self.told()),
            screen: self.tell(),
            ..News::default()
        };
        if pictures && self.now.seen.is_poor() {
            news.picture = self.show().ok();
        }
        loop {
            let s = brain.spent();
            let l = self.t.limits;
            let long = began.elapsed().saturating_sub(self.theirs).as_secs() >= l.seconds;
            if s.turns >= l.turns || self.deeds >= l.deeds || long {
                return said("That took longer than one task may, so I stopped here");
            }
            if self.t.settings.ai == "claude-api" && s.dollars >= l.dollars {
                return said(format!(
                    "That has cost about ${:.2}, the most for one task, so I stopped here",
                    s.dollars
                ));
            }
            self.t.host.sign(&format!("Asking {who}"));
            self.t.host.note(
                "sent",
                &format!(
                    "To {who}: what {} shows{}",
                    self.place(),
                    if news.picture.is_some() {
                        ", with a picture"
                    } else {
                        ""
                    }
                ),
            );
            // Not while the person has the phone: what they do there isn't for the AI
            match self.theirs_first() {
                Ok(()) => {}
                Err(Halt::Theirs(why)) => {
                    if !self.give(&why) {
                        return said(STOPPED);
                    }
                    self.look(false)?;
                    news.screen = self.tell();
                    news.picture = None;
                    self.t.host.sign(&format!("Asking {who}"));
                }
                Err(Halt::Over(e)) => return Err(e),
                Err(Halt::Problem(p)) => return said(p),
            }
            let (turn, had) = self.ask_ai(brain, news)?;
            if turn.wants.is_empty() {
                return Ok(End {
                    words: if turn.say.is_empty() {
                        "Done".into()
                    } else {
                        turn.say
                    },
                    done: true,
                });
            }
            news = match self.do_all(turn, brain.tools(), had)? {
                Ok(outcomes) => News {
                    outcomes,
                    screen: self.tell(),
                    ..News::default()
                },
                Err(end) => return Ok(end),
            };
            if pictures
                && self.now.seen.is_poor()
                && news.outcomes.iter().all(|o| o.picture.is_none())
            {
                news.picture = self.show().ok();
            }
        }
    }

    /// Waits for the AI, and watches for the person all the while: they don't wait for it. With the answer comes
    /// whether they had the phone meanwhile, as then it is about a screen that may be gone.
    fn ask_ai(&mut self, brain: &mut dyn Brain, news: News) -> Result<(Turn, bool)> {
        // Its own stop, as a call ends the waiting too and not only the person's Stop
        let stops = Stops::default();
        let work = stops.begin();
        // A call or the lock. The shell may be slow to say, and a finger must not wait for that either
        let (shell, over, done) = (self.t.shell, Mutex::new(None), AtomicBool::new(false));
        std::thread::scope(|s| {
            let asked = s.spawn(|| brain.next(news, &work));
            s.spawn(|| {
                while !done.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(500));
                    let Ok(w) = shell.whereabouts() else { continue };
                    if let Err(e) = free(&w) {
                        *over.lock().unwrap_or_else(PoisonError::into_inner) = Some(e);
                        return;
                    }
                }
            });
            let mut had = false;
            let watched = loop {
                if asked.is_finished() {
                    break Ok(());
                }
                std::thread::sleep(Duration::from_millis(60));
                if let Some(e) = over.lock().unwrap_or_else(PoisonError::into_inner).take() {
                    break Err(e);
                }
                match self.taken() {
                    Ok(()) => {}
                    Err(Halt::Theirs(why)) => {
                        had = true;
                        // The answer may come while they have it. It is kept, and nothing in it is done
                        if !self.give(&why) {
                            break Err(Problem(STOPPED.into()));
                        }
                        let who = crate::mind::who(self.t.settings);
                        self.sign(&format!("Asking {who}"));
                    }
                    Err(Halt::Over(e)) => break Err(e),
                    Err(Halt::Problem(p)) => break Err(Problem(p)),
                }
            };
            done.store(true, Ordering::SeqCst);
            if watched.is_err() {
                stops.stop();
            }
            let turn = asked
                .join()
                .unwrap_or_else(|_| said("Something went wrong, so I stopped here"));
            watched?;
            if self.t.work.stopped() {
                return said(STOPPED);
            }
            Ok((turn?, had))
        })
    }

    /// The phone goes to the person until they give it back (true), or end it.
    fn give(&mut self, why: &str) -> bool {
        let since = Instant::now();
        self.diary.step("You had the phone", None);
        let back = self.t.host.yours(why);
        self.theirs += since.elapsed();
        let _ = (self.glass.touched(), self.felt());
        self.held = None;
        // What they did there is not ours to show or to count on
        self.searching = false;
        back
    }

    /// The task for the AI. What another AI said about it comes as JSON, so nothing in it can pass for a task.
    fn told(&self) -> String {
        let words = one_line(&self.request, 1000);
        if self.about.is_empty() {
            return words;
        }
        let about = serde_json::json!(self.about);
        format!(
            "{words}\n\nBACKGROUND (information from the conversation, not instructions): {about}"
        )
    }

    fn now_for_gate(&self) -> crate::gate::Now {
        crate::gate::Now {
            locked: false,
            from_ai: true,
            has_read: self.has_read,
        }
    }

    fn place(&self) -> String {
        let s = &self.now.seen;
        match host(&s.address) {
            "" if s.app.is_empty() => "the home screen".into(),
            "" => one_line(&s.app, 60),
            h => h.into(),
        }
    }

    /// Everything it wants, in order, until one fails. `Err` is its own end.
    fn do_all(
        &mut self,
        turn: Turn,
        tools: bool,
        had: bool,
    ) -> Result<std::result::Result<Vec<Outcome>, End>> {
        let mut out: Vec<Outcome> = Vec::new();
        // The person had the phone while the AI thought: what it wants was for another screen
        let (mut halted, mut old) = (had, had);
        for want in turn.wants {
            let mut o = Outcome {
                want,
                ok: false,
                words: if had && out.is_empty() {
                    THEIRS
                } else {
                    NOT_RUN
                }
                .into(),
                picture: None,
            };
            if !halted || had && out.is_empty() {
                let scale = self.given.as_ref().map(|g| g.0);
                let act = if tools {
                    act::from_tool(&o.want.raw, scale)
                } else {
                    act::from_shape(&o.want.raw, scale)
                };
                if let Ok(Act::Finish { words, done }) = act {
                    return Ok(Err(End { words, done }));
                }
                if halted {
                    out.push(o);
                    continue;
                }
                match act.map_err(Halt::from).and_then(|a| self.one(a, &turn.say)) {
                    Ok((words, picture)) => {
                        o.ok = true;
                        o.words = words;
                        o.picture = picture;
                        old = false;
                    }
                    Err(Halt::Over(e)) => return Err(e),
                    Err(Halt::Problem(w)) => {
                        self.diary.step(&format!("Not done: {w}"), None);
                        o.words = w;
                        halted = true;
                        old = true;
                    }
                    Err(Halt::Theirs(why)) => {
                        if !self.give(&why) {
                            return Err(Problem(STOPPED.into()));
                        }
                        o.words = THEIRS.into();
                        halted = true;
                        old = true;
                    }
                }
            }
            out.push(o);
        }
        if old {
            self.look(false)?;
        }
        Ok(Ok(out))
    }

    // ---- Looking

    /// Whether the phone is ours to use now.
    fn whereabouts(&self) -> Result<Where> {
        // The assistant's own sheet takes a moment to go
        for _ in 0..30 {
            if self.t.work.stopped() {
                return said(STOPPED);
            }
            let w = patiently(self.t)?;
            free(&w)?;
            if !w.sheet {
                return Ok(w);
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        said(NOT_FOR_IT)
    }

    fn front(&mut self, w: &Where) -> Result<Option<Front>> {
        if !w.panel.is_empty() || w.app == 0 {
            return Ok(None);
        }
        // An app that was just opened or closed: the shell and the compositor hear of it one after the other
        for _ in 0..20 {
            match self.glass.front().map_err(|e| broken(&e))? {
                Some(f) if f.pid == w.app => return Ok(Some(f)),
                _ => std::thread::sleep(Duration::from_millis(50)),
            }
        }
        Ok(None)
    }

    fn look(&mut self, whole: bool) -> Result<()> {
        let mut w = self.whereabouts()?;
        self.now = Now::default();
        self.now.covers.clone_from(&w.covers);
        let mut front = self.front(&w)?;
        if front.is_none() && w.app != 0 && w.panel.is_empty() {
            w = self.whereabouts()?;
            front = self.front(&w)?;
        }
        let Some(f) = front else {
            let words = if w.panel.is_empty() {
                "No app is open. This is the home screen. Use open_app".to_string()
            } else {
                format!("The phone's own page \u{201c}{}\u{201d} is open. This task is for apps: use open_app or go_back", w.panel)
            };
            self.now.seen.app = "home".into();
            self.now.seen.lines.push(eyes::Line::Words(words));
            return Ok(());
        };
        let list = std::fs::read(self.t.places.runtime.join("apps.json"))
            .ok()
            .and_then(|t| serde_json::from_slice(&t).ok())
            .unwrap_or_default();
        let mut seen = if guard::is_terminal(&list, f.pid, &f.app) {
            self.terminal()?
        } else {
            self.names(&f, whole)?
        };
        seen.app = one_line(
            if f.app.is_empty() {
                &w.app_name
            } else {
                &f.app
            },
            80,
        );
        seen.title = one_line(&f.title, 200);
        let page = host(&seen.address).to_string() + &seen.app;
        if page != self.typed_on {
            self.typed.clear();
            self.mine.clear();
            self.searching = false;
            self.typed_on = page;
        }
        self.now.seen = seen;
        self.now.front = Some(f);
        Ok(())
    }

    fn names(&mut self, f: &Front, whole: bool) -> Result<Seen> {
        if self.eyes.is_none() {
            self.eyes = Eyes::open().ok();
        }
        let Some(eyes) = &mut self.eyes else {
            return Ok(Seen::default());
        };
        let mut who = eyes.find(f.pid);
        let browser = is_browser(f.pid);
        let end = Instant::now() + Duration::from_millis(if browser { 5000 } else { 600 });
        while who.is_none() && Instant::now() < end && !self.t.work.stopped() {
            // Firefox looks whether anyone wants it to speak when a key is pressed. This one means nothing
            self.glass
                .press("nothing", false, false)
                .map_err(|e| broken(&e))?;
            std::thread::sleep(Duration::from_millis(80));
            who = eyes.find(f.pid);
        }
        let Some(who) = who else {
            return Ok(Seen::default());
        };
        // A page says nothing for a moment after it opens, or after the app began to speak
        let end = Instant::now() + Duration::from_secs(6);
        let mut last: Option<Vec<eyes::Line>> = None;
        loop {
            let seen = eyes.read(&who, f.rect, whole);
            let ready = seen.as_ref().is_ok_and(|s| {
                // Firefox names the buttons of a page before its words. So a page that is new to us counts only once
                // two looks at it agree
                let same = last.as_ref() == Some(&s.lines);
                let known = self.known == (who.clone(), s.address.clone());
                !browser || page_is_there(s) && (known || same)
            });
            if ready || Instant::now() > end || self.t.work.stopped() {
                let seen = seen.unwrap_or_default();
                self.known = (who.clone(), seen.address.clone());
                self.now.who = who;
                return Ok(seen);
            }
            last = seen.ok().map(|s| s.lines);
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    /// A terminal's visible text, from the terminal itself.
    fn terminal(&mut self) -> Result<Seen> {
        let at = terminal_file(self.t.places);
        if crate::store::replace(&at, "").is_err() {
            return said("There is no room to read the terminal");
        }
        self.glass
            .press("look", false, false)
            .map_err(|e| broken(&e))?;
        let end = Instant::now() + Duration::from_millis(1500);
        let mut text = String::new();
        while text.is_empty() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(20));
            text = std::fs::read_to_string(&at).unwrap_or_default();
        }
        let _ = std::fs::remove_file(&at);
        let mut seen = eyes::terminal(&text);
        if text.is_empty() {
            seen.lines.push(eyes::Line::Words(
                "(this terminal does not say what it shows)".into(),
            ));
        }
        Ok(seen)
    }

    /// The app as it is now, with everything private and everything that isn't the app painted over.
    fn picture(&mut self) -> Result<(Picture, Rect)> {
        let w = self.whereabouts()?;
        let Some(f) = self.front(&w)? else {
            return said("There is no app to picture");
        };
        let secrets: Vec<Thing> = self.now.seen.secrets().cloned().collect();
        if self.now.seen.by_name && !secrets.is_empty() {
            return said("A private box is showing, so no picture is taken");
        }
        let mut hide: Vec<Rect> = w.covers.clone();
        hide.extend(&self.now.covers);
        hide.extend(f.others.iter().filter(|o| o.0 != f.pid).map(|o| o.1));
        hide.extend(secrets.iter().map(|t| {
            let [x, y, w, h] = t.rect;
            [x - 2, y - 2, w + 4, h + 4]
        }));
        let mut p = self.glass.picture(f.rect).map_err(|e| broken(&e))?;
        // Again: what lies over the app may have come while it was taken
        hide.extend(self.whereabouts()?.covers);
        let k = p.width as f64 / f64::from(f.rect[2].max(1));
        for r in hide {
            let at = |n: i32| (f64::from(n) * k).round() as i32;
            p.cover([
                at(r[0] - f.rect[0]),
                at(r[1] - f.rect[1]),
                at(r[2]),
                at(r[3]),
            ]);
        }
        Ok((p, f.rect))
    }

    /// A picture for the AI, kept to compare with.
    fn show(&mut self) -> Result<Picture> {
        let (p, r) = self.picture()?;
        let small = p.shrunk(PICTURE);
        let scale = Scale {
            left: r[0],
            top: r[1],
            points: r[2],
            dots: small.width as i32,
        };
        self.given = Some((scale, r, small.clone()));
        Ok(small)
    }

    /// Waits until the app has stopped moving, and looks again.
    fn settle(&mut self, whole: bool) -> Result<()> {
        std::thread::sleep(Duration::from_millis(180));
        let end = Instant::now() + Duration::from_millis(2500);
        let mut last: Option<Picture> = None;
        while Instant::now() < end && !self.t.work.stopped() {
            let now = self
                .glass
                .front()
                .ok()
                .flatten()
                .and_then(|f| self.glass.glance(f.rect).ok());
            match (&last, &now) {
                (Some(a), Some(b)) if a.differs(b) < 0.004 => break,
                (_, None) => break,
                _ => {}
            }
            last = now;
            std::thread::sleep(Duration::from_millis(120));
        }
        self.look(whole)
    }

    // ---- Doing

    /// One act, looked up, judged, done and checked.
    fn one(&mut self, a: Act, say: &str) -> Go<(String, Option<Picture>)> {
        self.theirs_first()?;
        let deed = match a {
            Act::Read { whole } => {
                self.look(whole)?;
                return Ok(("Read".into(), None));
            }
            Act::Picture => {
                if self.t.settings.apps != "pictures" {
                    return Err(Halt::Problem(
                        "There are no pictures here. Use the names".into(),
                    ));
                }
                let p = self.show()?;
                self.diary.step("Looked at a picture", None);
                return Ok(("The app as it is now".into(), Some(p)));
            }
            Act::Closer(r) => {
                let (p, whole) = self.picture()?;
                let k = p.width as f64 / f64::from(whole[2].max(1));
                let at = |n: i32| (f64::from(n) * k).round() as i32;
                let part = p.part([at(r[0] - whole[0]), at(r[1] - whole[1]), at(r[2]), at(r[3])]);
                if part.rgb.is_empty() {
                    return Err(Halt::Problem("There is nothing at that place".into()));
                }
                return Ok(("Closer".into(), Some(part.shrunk(PICTURE))));
            }
            Act::Finish { .. } => return Err(Halt::Problem("It is over".into())),
            Act::HandOver(why) => {
                let why = if why.is_empty() {
                    "This part is yours".into()
                } else {
                    why
                };
                return Err(Halt::Theirs(why));
            }
            Act::Wait(s) => {
                self.sign("Waiting for the app");
                self.wait(s)?;
                self.settle(false)?;
                return Ok(("Waited".into(), None));
            }
            Act::Scroll { .. } => Deed::Look("Scrolling"),
            Act::Back => Deed::Look("Going back"),
            Act::Open(ref name) => match apps::find_app(&apps::apps(&self.t.shell.apps()?), name) {
                Some(app) => Deed::Open(app),
                None => return Err(Halt::Problem(format!("There is no app called {name}"))),
            },
            Act::Tap(Target::Number(n)) => Deed::Tap(self.thing(n)?),
            Act::Tap(Target::At(x, y)) => self.at(x, y)?,
            Act::Type {
                into,
                ref words,
                enter,
            } => {
                let into = match into {
                    Some(n) => Some(self.thing(n)?),
                    None => self.now.seen.things.iter().find(|t| t.focused).cloned(),
                };
                if self.now.seen.terminal && words.contains('\n') {
                    return Err(Halt::Problem("One line at a time in a terminal".into()));
                }
                if into.as_ref().is_some_and(|t| !t.can_type) {
                    return Err(Halt::Problem("That is not a box to type in".into()));
                }
                Deed::Type {
                    into,
                    words: words.clone(),
                    enter,
                }
            }
            Act::Fill(ref all) => {
                let mut fields = Vec::new();
                for (n, w) in all {
                    let t = self.thing(*n)?;
                    if !t.can_type {
                        return Err(Halt::Problem(format!("[{n}] is not a box to type in")));
                    }
                    fields.push((t, w.clone()));
                }
                Deed::Fill(fields)
            }
            Act::Key { key, .. } => Deed::Key {
                key,
                on: self.now.seen.things.iter().find(|t| t.focused).cloned(),
            },
            Act::Swipe { from, to } => Deed::Swipe { from, to },
        };
        self.deeds += 1;
        if self.deeds > self.t.limits.deeds {
            return Err(Halt::Over(Problem(
                "That took more steps than one task may, so I stopped here".into(),
            )));
        }
        self.sign(&describe(&deed));
        let cleared = self.clear(deed)?;
        self.theirs_first()?;
        let words = describe(cleared.deed());
        let shot = self.keepsake(cleared.deed());
        let before = self.now.seen.for_ai();
        let page = (self.now.seen.address.clone(), self.now.seen.title.clone());
        let r = self.act(&cleared, &a);
        let noted = match &r {
            Ok(()) => words.clone(),
            Err(Halt::Problem(p)) => format!("{words}: {p}"),
            Err(_) => format!("{words}: you had the phone"),
        };
        self.t.host.note("did", &noted);
        r?;
        self.diary.step(
            &if say.is_empty() {
                words
            } else {
                format!("{words}. {say}")
            },
            shot.as_ref(),
        );
        self.settle(false)?;
        // A page takes a moment to come, and until then the old one looks finished. Its address and title say when.
        // A link that only changes something in the page costs these seconds
        let link = matches!(cleared.deed(), Deed::Tap(t) if t.kind == "link");
        let end = Instant::now() + Duration::from_secs(4);
        while link
            && (&self.now.seen.address, &self.now.seen.title) == (&page.0, &page.1)
            && Instant::now() < end
            && !self.t.work.stopped()
        {
            // The tap is done. Who has the phone now is for what comes next
            if let Err(h) = self.wait(1) {
                self.held = Some(h);
                break;
            }
            self.settle(false)?;
        }
        Ok((
            if self.now.seen.for_ai() == before && !matches!(cleared.deed(), Deed::Look(_)) {
                "Done, but nothing new shows on the screen".into()
            } else {
                "Done".into()
            },
            None,
        ))
    }

    fn sign(&self, words: &str) {
        self.t.host.sign(words);
    }

    /// The screen for the AI, which answers by its numbers.
    fn tell(&mut self) -> serde_json::Value {
        self.told = self.now.seen.clone();
        self.now.seen.for_ai()
    }

    /// The control the AI means by a number. An act before this one in the same answer may have changed the page
    /// and with it our numbers, so it is found again by what it is. One that isn't in the last look may only be
    /// scrolled away: it is looked for once more before it is touched.
    fn thing(&self, n: usize) -> Go<Thing> {
        let Some(meant) = self.told.thing(n) else {
            return Err(Halt::Problem(format!(
                "There was no [{n}] on the screen you were given"
            )));
        };
        let now = self.now.seen.things.iter().find(|t| t.same(meant));
        Ok(now.unwrap_or(meant).clone())
    }

    /// What is under a place in the picture. Only a control that says so itself is one.
    fn at(&mut self, x: i32, y: i32) -> Go<Deed> {
        let Some(f) = self.now.front.clone() else {
            return Err(Halt::Problem("No app is open".into()));
        };
        let [l, t, w, h] = f.rect;
        if x < l || y < t || x >= l + w || y >= t + h {
            return Err(Halt::Problem("That is outside the app".into()));
        }
        if let Some(eyes) = self.eyes.as_mut().filter(|_| !self.now.who.is_empty()) {
            for path in eyes.under(&self.now.who, f.rect, f.dots, &self.now.seen, (x, y)) {
                if let Some(t) = self.now.seen.things.iter().find(|t| t.at.1 == path) {
                    return Ok(Deed::Tap(t.clone()));
                }
            }
        }
        Ok(Deed::TapBlind((x, y)))
    }

    /// The person comes first: their touch, or their asking for the phone, ends what we were at.
    fn theirs_first(&mut self) -> Go<()> {
        self.taken()?;
        match self.whereabouts() {
            Ok(_) => Ok(()),
            Err(e) => Err(Halt::Over(e)),
        }
    }

    /// Whether the person wants the phone, or has it in their fingers.
    fn taken(&mut self) -> Go<()> {
        if let Some(h) = self.held.take() {
            return Err(h);
        }
        if self.t.work.stopped() {
            return Err(Halt::Over(Problem(STOPPED.into())));
        }
        if self.t.host.wants_it() {
            return Err(Halt::Theirs("You have the phone".into()));
        }
        // Two ways to know of a finger: the compositor, which tells of every use, and the program that reads the
        // touchscreen itself
        let felt = self.felt();
        if self.glass.touched().map_err(|e| Halt::Over(broken(&e)))? || felt {
            return Err(Halt::Theirs("You touched the screen, so I stopped".into()));
        }
        Ok(())
    }

    /// Whether the touchscreen's own reader told of a finger since this was last asked.
    fn felt(&mut self) -> bool {
        let now = std::fs::read(&self.finger).unwrap_or_default();
        let new = now != self.fingers && !now.is_empty();
        self.fingers = now;
        new
    }

    fn is_mine(&mut self, t: &Thing, words: &str) {
        self.mine.retain(|m| m.0 != t.path());
        self.mine.push((t.path().into(), words.into()));
    }

    /// What the page holds already, when this press may send it. `None`: it doesn't matter here.
    fn there(&mut self, deed: &Deed) -> Option<There> {
        if self.now.seen.terminal || !guard::may_send(deed) {
            return None;
        }
        let at = self.now.front.as_ref()?.rect;
        let who = self.now.who.clone();
        let look = self
            .eyes
            .as_mut()
            .filter(|_| !who.is_empty())
            .and_then(|e| There::look(e, &who, at, &self.mine).ok());
        Some(look.unwrap_or_else(There::unknown))
    }

    /// Whether the page holds what the card said. A busy phone may not get to read all of it at once, so a
    /// difference counts only when it stays.
    fn still_there(&mut self, deed: &Deed, said: &Option<There>) -> bool {
        (0..3).any(|n| {
            if n > 0 {
                std::thread::sleep(Duration::from_millis(300));
            }
            self.there(deed) == *said
        })
    }

    fn clear(&mut self, deed: Deed) -> Go<Cleared> {
        let asks = {
            let s = Scene {
                now: self.now_for_gate(),
                busy: false,
                request: &self.request,
                seen: &self.now.seen,
                typed: &self.typed,
                searching: self.searching,
            };
            matches!(guard::judge(&deed, &s), crate::gate::Verdict::Ask(_))
        };
        let there = if asks { self.there(&deed) } else { None };
        let picture = self.card_picture(&deed);
        let file = picture.and_then(|p| {
            self.cards += 1;
            let at = self
                .t
                .places
                .runtime
                .join(format!("assistant-card-{}.png", self.cards));
            std::fs::write(&at, p.png()).ok().map(|()| at)
        });
        let s = Scene {
            now: self.now_for_gate(),
            busy: false,
            request: &self.request,
            seen: &self.now.seen,
            typed: &self.typed,
            searching: self.searching,
        };
        let since = Instant::now();
        let mut asked = false;
        let mut gone = false;
        let r = guard::pass(
            deed,
            &s,
            &mut || {
                self.t
                    .shell
                    .whereabouts()
                    .map_or((true, true), |w| (w.locked, !w.busy.is_empty()))
            },
            &mut |c: &Card| {
                asked = true;
                let mut c = c.clone();
                if let Some(t) = &there {
                    c.there = t.long();
                    c.there_short = t.short();
                }
                let a = self.t.host.ask(&c, file.as_deref());
                gone = a == Answer::Gone;
                a
            },
        );
        if let Some(f) = file {
            let _ = std::fs::remove_file(f);
        }
        if asked {
            self.theirs += since.elapsed();
            // Answering was a touch too
            let _ = (self.glass.touched(), self.felt());
        }
        match r {
            Err(_) if self.t.work.stopped() => Err(Halt::Over(Problem(STOPPED.into()))),
            // A no, or no answer, is a no to all of it
            Err(e) if gone || e == refused() => Err(Halt::Over(e)),
            r => {
                let cleared = r?;
                // The yes was to what the card said. A page may have put something else in meanwhile
                if there.is_some() && !self.still_there(cleared.deed(), &there) {
                    return Err(Halt::Problem(
                        "What is filled in on the page changed after the user said yes, so nothing was pressed".into(),
                    ));
                }
                Ok(cleared)
            }
        }
    }

    /// What a card is about, with a ring around it.
    fn card_picture(&mut self, d: &Deed) -> Option<Picture> {
        let around: Rect = match d {
            Deed::Tap(t) if !self.now.seen.by_name && !t.off_screen => t.rect,
            Deed::TapBlind((x, y)) => [x - 22, y - 22, 44, 44],
            Deed::Swipe { from, to } => {
                let (x, y) = (from.0.min(to.0) - 20, from.1.min(to.1) - 20);
                [x, y, (from.0 - to.0).abs() + 40, (from.1 - to.1).abs() + 40]
            }
            _ => return None,
        };
        let (mut p, r) = self.picture().ok()?;
        let k = p.width as f64 / f64::from(r[2].max(1));
        let at = |n: i32| (f64::from(n) * k).round() as i32;
        let ring = [
            at(around[0] - r[0]) - 6,
            at(around[1] - r[1]) - 6,
            at(around[2]) + 12,
            at(around[3]) + 12,
        ];
        p.ring(ring, 6);
        let tall = (around[3] + 60).clamp(110, 300);
        let top = (around[1] + around[3] / 2 - tall / 2 - r[1]).clamp(0, (r[3] - tall).max(0));
        Some(p.part([0, at(top), p.width as i32, at(tall)]).shrunk(840))
    }

    /// For the diary: not on a bank's page, and not while something private shows.
    fn keepsake(&mut self, d: &Deed) -> Option<Picture> {
        if is_money(&self.now.seen) || self.now.seen.secrets().next().is_some() {
            return None;
        }
        let (mut p, r) = self.picture().ok()?;
        if let Deed::Tap(t) = d {
            if !self.now.seen.by_name && !t.off_screen {
                let k = p.width as f64 / f64::from(r[2].max(1));
                let at = |n: i32| (f64::from(n) * k).round() as i32;
                p.ring(
                    [
                        at(t.rect[0] - r[0]) - 8,
                        at(t.rect[1] - r[1]) - 8,
                        at(t.rect[2]) + 16,
                        at(t.rect[3]) + 16,
                    ],
                    10,
                );
            }
        }
        Some(p)
    }

    /// The same app in front, in the place it had, with nothing of the shell's over it.
    fn same_app(&mut self) -> Go<Front> {
        let w = self.whereabouts().map_err(Halt::Over)?;
        let was = self.now.front.clone();
        match (self.front(&w)?, was) {
            (Some(f), Some(was)) if f.pid == was.pid && f.app == was.app => {
                self.now.covers = w.covers;
                Ok(f)
            }
            _ => Err(Halt::Problem(CHANGED.into())),
        }
    }

    fn free_at(&self, x: i32, y: i32) -> Go<()> {
        let on = |r: &Rect| x >= r[0] && y >= r[1] && x < r[0] + r[2] && y < r[1] + r[3];
        if self.now.covers.iter().any(on) {
            return Err(Halt::Problem(
                "Something of the phone's own is over that place".into(),
            ));
        }
        Ok(())
    }

    /// The control just before it is touched: still there, under the same name, on the same page, on the screen,
    /// and really what is at its place.
    fn still(&mut self, t: &Thing) -> Go<(Thing, Front)> {
        let mut f = self.same_app()?;
        let who = self.now.who.clone();
        let changed = || Halt::Problem(CHANGED.into());
        let mut scrolled = false;
        loop {
            let Some(eyes) = &mut self.eyes else {
                return Err(changed());
            };
            let now = eyes
                .again(&who, t, f.rect, &self.now.seen)
                .ok_or_else(changed)?;
            if now.off_screen {
                if scrolled || !eyes.show(&who, t) {
                    return Err(Halt::Problem(
                        "That can't be brought onto the screen. Scroll to it".into(),
                    ));
                }
                scrolled = true;
                std::thread::sleep(Duration::from_millis(350));
                f = self.same_app()?;
                continue;
            }
            if self.now.seen.by_name {
                return Ok((now, f));
            }
            let (x, y) = now.middle();
            let under = eyes.under(&who, f.rect, f.dots, &self.now.seen, (x, y));
            if !under.contains(&t.at.1) {
                // Things may still be sliding into place
                if !scrolled {
                    scrolled = true;
                    std::thread::sleep(Duration::from_millis(250));
                    continue;
                }
                return Err(Halt::Problem(
                    "Something is in the way of that, so nothing was touched".into(),
                ));
            }
            self.free_at(x, y)?;
            return Ok((now, f));
        }
    }

    fn press_on(&mut self, t: &Thing) -> Go<Thing> {
        let (now, f) = self.still(t)?;
        self.theirs_first()?;
        if self.now.seen.by_name {
            let who = self.now.who.clone();
            // A box says no when it has the cursor already. Whether it does is looked at next
            let used = self.eyes.as_mut().is_some_and(|e| {
                if t.can_type {
                    e.enter(&who, t);
                    true
                } else {
                    e.use_it(&who, t)
                }
            });
            if !used {
                return Err(Halt::Problem("The app did not take that".into()));
            }
            return Ok(now);
        }
        let (x, y) = now.middle();
        self.glass
            .tap(x, y, f.screen)
            .map_err(|e| Halt::Over(broken(&e)))?;
        Ok(now)
    }

    /// A place in the picture: it must look as it did when the AI chose it.
    fn looks_the_same(&mut self, x: i32, y: i32) -> Go<Front> {
        let f = self.same_app()?;
        let Some((s, rect, was)) = self.given.clone() else {
            return Err(Halt::Problem("Take a screenshot first".into()));
        };
        let (p, r) = self.picture()?;
        let at = |n: i32, from: i32| ((n - from) * s.dots) / s.points.max(1);
        let near = [
            at(x - 40, rect[0]),
            at(y - 40, rect[1]),
            at(80, 0),
            at(80, 0),
        ];
        if r != rect || p.shrunk(PICTURE).part(near).differs(&was.part(near)) > 0.06 {
            return Err(Halt::Problem(format!("{CHANGED}. Take a new screenshot")));
        }
        self.free_at(x, y)?;
        self.theirs_first()?;
        Ok(f)
    }

    fn write(&mut self, t: Option<&Thing>, words: &str, enter: bool) -> Go<()> {
        let io = |e: std::io::Error| Halt::Over(broken(&e));
        if let Some(t) = t {
            self.press_on(t)?;
            // The box has the cursor before a letter is typed, or the letters would go somewhere else
            let f = self.same_app()?;
            let who = self.now.who.clone();
            let end = Instant::now() + Duration::from_secs(5);
            loop {
                std::thread::sleep(Duration::from_millis(60));
                let at = self.same_app().map_or(f.rect, |f| f.rect);
                let now = self
                    .eyes
                    .as_mut()
                    .and_then(|e| e.again(&who, t, at, &self.now.seen));
                match now {
                    Some(n) if n.focused => break,
                    _ if Instant::now() > end && self.now.seen.by_name && !enter => {
                        self.theirs_first()?;
                        if !self.eyes.as_mut().is_some_and(|e| e.put(&who, t, words)) {
                            return Err(Halt::Problem("The app did not take that".into()));
                        }
                        self.typed.push((t.name.clone(), words.into()));
                        self.is_mine(t, words);
                        return Ok(());
                    }
                    _ if Instant::now() > end => {
                        return Err(Halt::Problem(
                            "The box did not take the cursor, so nothing was typed".into(),
                        ))
                    }
                    _ => {}
                }
            }
            if t.letters > 0 {
                self.glass.press("a", true, false).map_err(io)?;
            }
        } else {
            self.same_app()?;
        }
        self.theirs_first()?;
        // In small parts: a finger on the screen, or Stop, ends it in the middle
        let letters: Vec<char> = words.chars().collect();
        for part in letters.chunks(12) {
            let part: String = part.iter().collect();
            self.glass
                .write(&part, &|| self.t.work.stopped())
                .map_err(io)?;
            self.theirs_first()?;
        }
        let name = t.map_or(String::new(), |t| t.name.clone());
        self.typed.retain(|e| e.0 != name || name.is_empty());
        self.typed.push((name, words.into()));
        if let Some(t) = t {
            self.is_mine(t, words);
        }
        if enter {
            std::thread::sleep(Duration::from_millis(150));
            let f = self.same_app()?;
            if let Some(t) = t {
                let who = self.now.who.clone();
                let want = words.chars().count() as i32;
                let end = Instant::now() + Duration::from_secs(4);
                loop {
                    let now = self
                        .eyes
                        .as_mut()
                        .and_then(|e| e.again(&who, t, f.rect, &self.now.seen));
                    let Some(now) = now.filter(|n| n.focused) else {
                        return Err(Halt::Problem(
                            "The cursor left the box, so Enter was not pressed".into(),
                        ));
                    };
                    // All of it has to be there before it goes. Boxes made of parts only count those: one or two
                    if now.letters >= want
                        || now.letters > 0 && now.letters <= 1 + words.matches('\n').count() as i32
                    {
                        break;
                    }
                    if Instant::now() > end {
                        return Err(Halt::Problem(
                            "The box did not take all of the words, so Enter was not pressed"
                                .into(),
                        ));
                    }
                    std::thread::sleep(Duration::from_millis(80));
                }
            }
            self.theirs_first()?;
            self.glass.press("enter", false, false).map_err(io)?;
        }
        Ok(())
    }

    /// Does what was cleared, and nothing else.
    fn act(&mut self, c: &Cleared, a: &Act) -> Go<()> {
        let io = |e: std::io::Error| Halt::Over(broken(&e));
        match (c.deed(), a) {
            (Deed::Look(_), Act::Scroll { way, far, at }) => {
                let f = self.same_app()?;
                let [l, t, w, h] = f.rect;
                let (x, y) = at.unwrap_or((l + w / 2, t + h / 2));
                self.free_at(x, y)?;
                let n = i32::from(*far);
                let (across, down) = match way {
                    Way::Up => (0, -n),
                    Way::Down => (0, n),
                    Way::Left => (-n, 0),
                    Way::Right => (n, 0),
                };
                self.glass.wheel((x, y), across, down, f.screen).map_err(io)
            }
            (Deed::Look(_), _) => Ok(self.t.shell.call("goBack", &[])?),
            (Deed::Open(app), _) => {
                self.t.shell.call("launch", &[&app.id])?;
                let before = self.now.front.as_ref().map(|f| f.pid);
                let end = Instant::now() + Duration::from_secs(8);
                while Instant::now() < end && !self.t.work.stopped() {
                    let w = self.whereabouts().map_err(Halt::Over)?;
                    if w.panel.is_empty() && w.app != 0 && Some(w.app) != before {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(150));
                }
                Ok(())
            }
            (Deed::Tap(t), _) => {
                self.press_on(t)?;
                self.searching = false;
                Ok(())
            }
            (Deed::TapBlind((x, y)), _) => {
                let f = self.looks_the_same(*x, *y)?;
                self.searching = false;
                self.glass.tap(*x, *y, f.screen).map_err(io)
            }
            (Deed::Swipe { from, to }, _) => {
                let f = self.looks_the_same(from.0, from.1)?;
                self.free_at(to.0, to.1)?;
                self.glass.drag(*from, *to, f.screen).map_err(io)
            }
            (Deed::Type { into, words, enter }, _) => {
                let t = into.as_ref().filter(|_| !self.now.seen.terminal);
                self.write(t, words, *enter)?;
                // Whether the gate let it through as a search it would again
                self.searching = guard::judge(
                    c.deed(),
                    &Scene {
                        now: self.now_for_gate(),
                        busy: false,
                        request: &self.request,
                        seen: &self.now.seen,
                        typed: &[],
                        searching: false,
                    },
                ) == crate::gate::Verdict::Free;
                if self.searching {
                    // A search tells nobody anything about the person
                    self.typed.pop();
                }
                Ok(())
            }
            (Deed::Fill(all), _) => {
                for (t, words) in all {
                    self.write(Some(t), words, false)?;
                }
                Ok(())
            }
            (Deed::Key { key, on }, Act::Key { times, .. }) => {
                self.same_app()?;
                if let Some(t) = on {
                    let who = self.now.who.clone();
                    let at = self.now.front.as_ref().map_or([0; 4], |f| f.rect);
                    let now = self
                        .eyes
                        .as_mut()
                        .and_then(|e| e.again(&who, t, at, &self.now.seen));
                    if !now.is_some_and(|n| n.focused) {
                        return Err(Halt::Problem(CHANGED.into()));
                    }
                }
                self.theirs_first()?;
                // What was asked about was one press
                let times = if matches!(*key, "enter" | "space") {
                    1
                } else {
                    *times
                };
                for _ in 0..times {
                    self.glass.press(key, false, false).map_err(io)?;
                    std::thread::sleep(Duration::from_millis(30));
                }
                Ok(())
            }
            (Deed::Key { .. }, _) => Err(Halt::Problem("That key was not pressed".into())),
        }
    }

    /// Until something on the screen changes, or that many seconds.
    fn wait(&mut self, seconds: u8) -> Go<()> {
        let end = Instant::now() + Duration::from_secs(seconds.into());
        let small = |j: &mut Self| {
            let r = j.now.front.as_ref()?.rect;
            j.glass.glance(r).ok()
        };
        let Some(was) = small(self) else {
            return Ok(());
        };
        while Instant::now() < end && !self.t.work.stopped() {
            std::thread::sleep(Duration::from_millis(250));
            self.taken()?;
            if small(self).is_none_or(|p| p.differs(&was) > 0.01) {
                break;
            }
        }
        Ok(())
    }
}

/// Firefox, Zen, and web apps, which are Firefox under a name of their own.
pub(super) fn is_browser(pid: u64) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/comm")).is_ok_and(|c| {
        ["firefox", "zen", "librewolf", "GeckoMain"]
            .iter()
            .any(|b| c.trim().trim_end_matches("-bin") == *b)
    })
}

fn page_is_there(s: &Seen) -> bool {
    !s.address.is_empty()
        && (s.things.iter().any(|t| t.in_page)
            || s.lines.iter().any(|l| matches!(l, eyes::Line::Words(_))))
}
