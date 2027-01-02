//! The service: one at a time, it hears a request, understands it, asks where it must, does it, and keeps
//! the state file the shell shows. The shell and the buttons talk to it over a socket only its owner can open.

mod using;

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::action::{from_ai, Action};
use crate::ears;
use crate::gate::{self, describe, Answer, Card, Now, Step};
use crate::grammar::{self, Heard, Here};
use crate::hands::{date, minute, Hands};
use crate::mind::{self, Talk};
use crate::pilot::Task;
use crate::run::{Stops, Work, STOPPED};
use crate::screen::{self, Reading};
use crate::store::{self, clear_log, lines, note, replace, set_key, Places, Settings, MODELS};
use crate::{one_line, said, Problem, Result};

#[path = "hand.rs"]
pub(crate) mod hand;

/// How long a card waits for an answer. No answer is a no.
const CARD: Duration = Duration::from_secs(60);
/// A yes sooner than this was meant for what was there before the card
const TOO_SOON: Duration = Duration::from_millis(400);
const TURNING: &str = "Turning it into words";
/// What one request may take an AI
const MOST_STEPS: usize = 14;

#[derive(Default)]
struct Shown {
    /// idle, listening, hearing, thinking, acting, asking or done
    phase: &'static str,
    words: String,
    answer: String,
    /// What it is doing, for the sign
    sign: String,
    problem: bool,
    /// It is using the screen, so the sheet must be out of the way
    working: bool,
    /// What was asked for is on the screen now, so the sheet can go
    away: bool,
    level: f32,
    card: Option<(u64, Card, Instant)>,
    reply: Option<Answer>,
    cards: u64,
    locked: bool,
    settings: Settings,
    using: using::Using,
    /// A thread of the AI app is acting, and shows the rest itself
    thread: bool,
}

pub struct Service {
    p: Places,
    hands: Hands,
    stops: Stops,
    shown: Mutex<Shown>,
    changed: Condvar,
    finish: AtomicBool,
    aloud: crate::aloud::Aloud,
    pub(crate) ai: crate::threads::Hub,
}

/// How a request ended.
struct End {
    words: String,
    away: bool,
}

impl From<crate::pilot::End> for End {
    /// What it says matters more here than what is on the screen
    fn from(e: crate::pilot::End) -> Self {
        Self::say(e.words)
    }
}

impl End {
    fn say(words: impl Into<String>) -> Self {
        Self {
            words: words.into(),
            away: false,
        }
    }
}

/// Whether what it opens is the answer.
fn leads_away(step: &Step) -> bool {
    matches!(
        step,
        Step::OpenApp(_)
            | Step::Call { .. }
            | Step::Tap(_)
            | Step::Plain(Action::OpenSettings(_) | Action::Home | Action::Back)
    )
}

fn uses_screen(a: &Action) -> bool {
    matches!(
        a,
        Action::Tap(_)
            | Action::Type { .. }
            | Action::Scroll { .. }
            | Action::ReadScreen
            | Action::Home
            | Action::Back
    )
}

impl Service {
    pub fn new(p: Places) -> Arc<Self> {
        let shown = Shown {
            phase: "idle",
            locked: true,
            settings: Settings::load(&p),
            ..Shown::default()
        };
        Arc::new(Self {
            ai: crate::threads::Hub::new(&p),
            hands: Hands::new(&p),
            p,
            stops: Stops::default(),
            shown: Mutex::new(shown),
            changed: Condvar::new(),
            finish: AtomicBool::new(false),
            aloud: crate::aloud::Aloud::default(),
        })
    }

    fn lock(&self) -> MutexGuard<'_, Shown> {
        self.shown.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn note(&self, kind: &str, words: &str) {
        note(&self.p, kind, words);
    }

    fn picture(&self, s: &Shown) -> Value {
        let mut v = json!({
            "phase": s.phase, "words": s.words, "answer": s.answer, "sign": s.sign, "problem": s.problem,
            "working": s.working, "away": s.away, "level": (s.level * 100.0).round() / 100.0,
            "card": s.card.as_ref().map(|(id, c, _)| { let mut v = c.picture(); v["id"] = json!(id); v }),
            "settings": s.settings, "engines": ears::engines(&self.p), "voices": crate::aloud::voices(&self.p),
            "key": store::key(&self.p).is_some(), "claude": mind::claude(&self.p).is_some(),
            "thread": s.thread, "ai": self.ai.brief(),
            "models": MODELS.iter().map(|m| json!({"id": m.0, "name": m.1})).collect::<Vec<_>>(),
        });
        s.using.tell(&mut v);
        v
    }

    fn tell(&self, s: &Shown) {
        let _ = replace(&self.p.state(), &(self.picture(s).to_string() + "\n"));
    }

    /// Changes what is shown, unless this work was stopped: then it has nothing more to say.
    fn show(&self, work: &Work, change: impl FnOnce(&mut Shown)) {
        let mut s = self.lock();
        if !work.stopped() {
            change(&mut s);
            self.tell(&s);
        }
    }

    fn act_sign(&self, work: &Work, phase: &'static str, sign: String) {
        self.show(work, |s| {
            s.phase = phase;
            s.sign = sign;
        });
    }

    fn settings(&self) -> Settings {
        self.lock().settings.clone()
    }

    /// Ends whatever is going on: the microphone, an AI's answer, a card, a program.
    fn stop(&self, words: &str) {
        self.stops.stop();
        self.aloud.hush();
        let mut s = self.lock();
        let was = s.phase;
        s.card = None;
        s.working = false;
        s.away = false;
        s.sign.clear();
        s.using = using::Using::default();
        s.level = 0.0;
        if !matches!(was, "idle" | "done") {
            note(&self.p, "stop", words);
            s.answer = words.into();
            s.problem = false;
            s.phase = "done";
        }
        self.tell(&s);
        self.changed.notify_all();
    }

    fn begin(&self, phase: &'static str, words: &str) -> Work {
        self.begin_as(phase, words, false)
    }

    fn begin_as(&self, phase: &'static str, words: &str, thread: bool) -> Work {
        self.stops.stop();
        self.aloud.hush();
        let mut s = self.lock();
        let work = self.stops.begin();
        *s = Shown {
            phase,
            words: words.into(),
            locked: s.locked,
            settings: s.settings.clone(),
            cards: s.cards,
            thread,
            ..Shown::default()
        };
        self.tell(&s);
        self.changed.notify_all();
        work
    }

    fn end(&self, work: &Work, r: Result<End>) {
        let (words, away, problem) = match r {
            Ok(e) => (e.words, e.away, false),
            Err(Problem(p)) => (p, false, true),
        };
        let at = self.aloud.now();
        let said = (!work.stopped() && !self.lock().thread).then(|| words.clone());
        if !work.stopped() {
            note(&self.p, if problem { "problem" } else { "said" }, &words);
        }
        self.show(work, |s| {
            s.phase = "done";
            s.answer = words;
            s.problem = problem;
            s.away = away;
            s.working = false;
            s.card = None;
            s.sign.clear();
            s.level = 0.0;
        });
        // The request is over, and this thread has nothing else to do
        if let Some(words) = said {
            self.aloud.say(&self.p, &self.settings(), &words, at);
        }
    }

    // ---- Asking

    /// Shows a card and waits. Only a tap on the screen answers it: never a word, never the AI.
    fn ask(&self, work: &Work, card: &Card) -> Answer {
        note(
            &self.p,
            "asked",
            &format!("{} {}", card.title, card.lines.join(" ")),
        );
        let mut s = self.lock();
        if work.stopped() {
            return Answer::Gone;
        }
        s.cards += 1;
        let id = s.cards;
        let was = s.phase;
        s.phase = "asking";
        s.reply = None;
        s.card = Some((id, card.clone(), Instant::now()));
        self.tell(&s);
        let end = Instant::now() + CARD;
        let mine = |s: &Shown| s.card.as_ref().is_some_and(|c| c.0 == id);
        while mine(&s) && s.reply.is_none() && !work.stopped() {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            s = self
                .changed
                .wait_timeout(s, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        let a = if mine(&s) && !work.stopped() {
            s.reply.take().unwrap_or(Answer::Gone)
        } else {
            Answer::Gone
        };
        if mine(&s) {
            s.card = None;
            s.phase = was;
            self.tell(&s);
        }
        drop(s);
        note(
            &self.p,
            "answered",
            if a == Answer::Yes { "Yes" } else { "No" },
        );
        a
    }

    fn confirm(&self, id: u64, yes: bool) -> Result<()> {
        let mut s = self.lock();
        let Some((_, _, at)) = s.card.as_ref().filter(|c| c.0 == id) else {
            return said("That question is gone");
        };
        if s.reply.is_some() {
            return said("That was answered already");
        }
        if yes && at.elapsed() < TOO_SOON {
            return said("That was too quick. Tap again");
        }
        s.reply = Some(if yes { Answer::Yes } else { Answer::No });
        self.changed.notify_all();
        Ok(())
    }

    /// Through the gate, and then done.
    fn do_step(&self, work: &Work, step: Step, from_ai: bool, has_read: bool) -> Result<String> {
        let words = describe(&step);
        self.act_sign(work, "acting", words.clone());
        let mut now = || Now {
            locked: self.hands.whereabouts().locked,
            from_ai,
            has_read,
        };
        let mut ask = |c: &Card| self.ask(work, c);
        let allowed = gate::pass(step, &mut now, &mut ask)?;
        self.act_sign(work, "acting", words.clone());
        let r = self.hands.act(allowed, work);
        note(
            &self.p,
            "did",
            &format!(
                "{words}: {}",
                r.as_ref().map_or_else(|e| e.0.as_str(), String::as_str)
            ),
        );
        r
    }

    // ---- Understanding

    fn answer(&self, work: &Work, text: &str) -> Result<End> {
        note(&self.p, "heard", text);
        let people = || {
            self.hands
                .people(work)
                .into_iter()
                .map(|p| p.name)
                .collect()
        };
        let heard = grammar::parse(
            text,
            &Here {
                minute: minute(),
                people: &people,
            },
        );
        let locked = self.hands.whereabouts().locked;
        let s = self.settings();
        match heard {
            Heard::Stop => Ok(End::say("Stopped")),
            Heard::Say(w) => Ok(End::say(w)),
            Heard::Do(Action::ReadScreen) => {
                self.show(work, |s| s.working = true);
                self.act_sign(work, "acting", "Read the screen".into());
                screen::read(&self.hands.shell).map(|r| End::say(aloud(&r)))
            }
            Heard::Do(a) => {
                let opens = matches!(a, Action::OpenApp(_));
                if uses_screen(&a) {
                    self.show(work, |s| s.working = true);
                }
                // Looking someone up while locked would say who is in Contacts
                if locked && matches!(a, Action::OpenApp(_) | Action::Call(_) | Action::Text { .. } | Action::Tap(_) | Action::Type { .. }) {
                    return said(gate::UNLOCK_FIRST);
                }
                let step = match self.hands.look_up(a, None, work) {
                    // "Open the thing I was reading" is for the AI
                    Err(_) if opens && s.ai != "off" => return self.think(work, text, "", &s),
                    r => r?,
                };
                let away = leads_away(&step);
                self.do_step(work, step, false, false).map(|words| End { words, away })
            }
            Heard::Other if locked => said(gate::UNLOCK_FIRST),
            Heard::Other if s.ai == "off" => {
                said("I don't know that one. I can open apps, call, text, set alarms and timers, and change the sound, screen and Wi-Fi. For more, turn on AI in Settings, Assistant")
            }
            Heard::Other => self.think(work, text, "", &s),
        }
    }

    /// A question about picked text is for the AI: no simple command is about a text.
    fn answer_about(&self, work: &Work, text: &str, about: &str) -> Result<End> {
        note(&self.p, "heard", text);
        if self.hands.whereabouts().locked {
            return said(gate::UNLOCK_FIRST);
        }
        let s = self.settings();
        if s.ai == "off" {
            return said(
                "Questions about a text need AI. You can turn it on in Settings, Assistant",
            );
        }
        self.think(work, text, about, &s)
    }

    /// The AI and the phone in turn, until one of them is done.
    fn think(&self, work: &Work, text: &str, about: &str, s: &Settings) -> Result<End> {
        mind::ready(s, &self.p)?;
        let who = mind::who(s);
        let mut talk = Talk {
            turns: vec![(mind::first(&date(), text, about), None)],
        };
        let mut last: Option<Reading> = None;
        // Words of a stranger, as those on a screen: what the AI wants after them is asked about more strictly
        let mut has_read = !about.is_empty();
        let mut sent = if about.is_empty() {
            "your words"
        } else {
            "your words and the text you picked"
        };
        for _ in 0..MOST_STEPS {
            if self.hands.whereabouts().locked {
                return said(gate::UNLOCK_FIRST);
            }
            self.act_sign(work, "thinking", format!("Asking {who}"));
            note(&self.p, "sent", &format!("To {who}: {sent}"));
            let r = mind::ask(s, &self.p, &talk, work)?;
            if work.stopped() {
                return said(STOPPED);
            }
            if let Some(t) = talk.turns.last_mut() {
                t.1 = Some(r.raw.clone());
            }
            if !r.say.is_empty() {
                self.show(work, |s| s.answer.clone_from(&r.say));
            }
            sent = "how it went";
            let result = match from_ai(&r.wants) {
                Err(e) => json!({"problem": e.0}),
                Ok(None) => {
                    return Ok(End::say(if r.say.is_empty() {
                        "Done".into()
                    } else {
                        r.say
                    }))
                }
                Ok(Some(Action::UseApps(_))) if s.apps == "off" => {
                    json!({"problem": "The user has not allowed apps to be used. It is a choice in Settings, Assistant"})
                }
                // With the person's own words, not the AI's
                Ok(Some(Action::UseApps(about))) => {
                    let task = Task {
                        words: text,
                        about: &about,
                        has_read,
                    };
                    return self.use_apps(work, &task, None).map(End::from);
                }
                Ok(Some(Action::ReadScreen)) if !s.screen => {
                    json!({"problem": "The user has not allowed the screen to be read. It is a switch in Settings, Assistant"})
                }
                Ok(Some(Action::ReadScreen)) => {
                    self.show(work, |s| s.working = true);
                    self.act_sign(work, "acting", "Read the screen".into());
                    has_read = true;
                    match screen::read(&self.hands.shell) {
                        Ok(seen) => {
                            note(&self.p, "did", &format!("Read the screen: {}", seen.place));
                            sent = "the names and words on the screen";
                            let v = json!({"screen": seen.for_ai()});
                            last = Some(seen);
                            v
                        }
                        Err(e) => json!({"problem": e.0}),
                    }
                }
                Ok(Some(a)) => {
                    let touch = matches!(a, Action::Tap(_) | Action::Type { .. });
                    if touch && last.is_none() {
                        talk.turns.push((
                            format!("RESULT: {}", json!({"problem": "Read the screen first"})),
                            None,
                        ));
                        continue;
                    }
                    if uses_screen(&a) {
                        self.show(work, |s| s.working = true);
                    }
                    let private = matches!(a, Action::Call(_) | Action::Text { .. });
                    let step = match self.hands.look_up(a, last.as_ref(), work) {
                        Ok(step) => step,
                        // Who is in Contacts is not for the AI to know
                        Err(e) if private => return Err(e),
                        Err(e) => {
                            talk.turns
                                .push((format!("RESULT: {}", json!({"problem": e.0})), None));
                            continue;
                        }
                    };
                    let away = leads_away(&step);
                    match self.do_step(work, step, true, has_read) {
                        Ok(words) if r.done => {
                            return Ok(End {
                                words: if r.say.is_empty() { words } else { r.say },
                                away,
                            })
                        }
                        Ok(_) => {
                            last = None;
                            json!({"result": "done"})
                        }
                        // A no is a no to all of it
                        Err(e) if r.done || e == gate::refused() || work.stopped() => {
                            return Err(e)
                        }
                        Err(e) => json!({"problem": e.0}),
                    }
                }
            };
            talk.turns.push((format!("RESULT: {result}"), None));
        }
        said("That took too many steps, so I stopped")
    }

    // ---- Listening

    fn listen(self: &Arc<Self>) -> Result<()> {
        // A second press ends the words
        if self.lock().phase == "listening" {
            self.finish.store(true, Ordering::SeqCst);
            return Ok(());
        }
        let work = self.begin("listening", "");
        self.finish.store(false, Ordering::SeqCst);
        let me = self.clone();
        thread::spawn(move || {
            let r = me.hear(&work);
            me.end(&work, r);
        });
        Ok(())
    }

    fn hear(&self, work: &Work) -> Result<End> {
        let s = self.settings();
        ears::ready(&s, &self.p)?;
        if self.hands.whereabouts().busy == "call" {
            return said("I don't listen during a call");
        }
        note(&self.p, "listen", "The microphone was on");
        let text = if ears::is_live(&s, &self.p) {
            ears::live(&s, &self.p, work, &self.finish, &mut |now| match now {
                ears::Now::Level(l) => self.show(work, |s| s.level = (l * 6.0).min(1.0)),
                ears::Now::SoFar(t) => self.show(work, |s| s.words = t),
                ears::Now::Closed => self.act_sign(work, "hearing", TURNING.into()),
            })?
        } else {
            let pcm = ears::record(work, &self.finish, &mut |l| {
                self.show(work, |s| s.level = (l * 6.0).min(1.0))
            })?;
            let sign = if s.speech == "computer" {
                "Your computer is turning it into words"
            } else {
                TURNING
            };
            self.act_sign(work, "hearing", sign.into());
            ears::words(&s, &self.p, &pcm, work)?
        };
        self.show(work, |s| {
            s.words.clone_from(&text);
            s.phase = "acting";
        });
        self.answer(work, &text)
    }

    /// `about` is text the person picked somewhere: a message, a web page. Whoever wrote it, it is information.
    fn say(self: &Arc<Self>, text: &str, about: &str) -> Result<()> {
        let text = one_line(text, 1000);
        let about: String = about
            .chars()
            .filter(|c| !crate::is_hidden(*c))
            .take(4000)
            .collect();
        if text.is_empty() {
            return said("Say or type something first");
        }
        let work = self.begin("acting", &text);
        let me = self.clone();
        thread::spawn(move || {
            let r = if about.trim().is_empty() {
                me.answer(&work, &text)
            } else {
                me.answer_about(&work, &text, &about)
            };
            me.end(&work, r);
        });
        Ok(())
    }

    fn use_now(self: &Arc<Self>, text: &str) -> Result<()> {
        let text = one_line(text, 1000);
        if text.is_empty() {
            return said("Say or type something first");
        }
        let work = self.begin("acting", &text);
        let me = self.clone();
        thread::spawn(move || {
            note(&me.p, "heard", &text);
            let task = Task {
                words: &text,
                ..Task::default()
            };
            let r = me.use_apps(&work, &task, None).map(End::from);
            me.end(&work, r);
        });
        Ok(())
    }

    // ---- Requests

    fn request(self: &Arc<Self>, q: &Value) -> Result<Value> {
        if let Some(r) = self.request_apps(q) {
            return r;
        }
        match q["cmd"].as_str().unwrap_or("") {
            "status" => return Ok(self.picture(&self.lock())),
            "say" => self.say(
                q["text"].as_str().unwrap_or(""),
                q["about"].as_str().unwrap_or(""),
            )?,
            // Straight to using apps, for whoever knows already that this is what is wanted
            "use" => self.use_now(q["text"].as_str().unwrap_or(""))?,
            "listen" => self.listen()?,
            "listen-end" => self.finish.store(true, Ordering::SeqCst),
            "stop" => self.stop(STOPPED),
            // A button, or the keyboard is about to listen
            "hush" => self.aloud.hush(),
            "confirm" => self.confirm(q["id"].as_u64().unwrap_or(0), q["yes"] == true)?,
            // The sheet was put away: nothing of the last request stays on show
            "close" => {
                self.stop(STOPPED);
                let _ = self.begin("idle", "");
            }
            "locked" => {
                let on = q["on"] != false;
                let was = std::mem::replace(&mut self.lock().locked, on);
                if on && !was {
                    self.stop("The phone was locked, so I stopped");
                }
            }
            "set" => {
                self.stop("A setting changed, so I stopped");
                let mut s = self.lock();
                let mut fresh = s.settings.clone();
                let name = q["name"].as_str().unwrap_or("");
                fresh.set(name, &q["value"], &ears::engines(&self.p))?;
                fresh.save(&self.p)?;
                s.settings = fresh;
                self.tell(&s);
                note(
                    &self.p,
                    "setting",
                    &format!("{name}: {}", q["value"].to_string().trim_matches('"')),
                );
            }
            "key" => {
                self.stop("A setting changed, so I stopped");
                let typed = q["value"].as_str().unwrap_or("");
                set_key(&self.p, typed)?;
                note(
                    &self.p,
                    "setting",
                    if typed.trim().is_empty() {
                        "The API key was removed"
                    } else {
                        "An API key was added"
                    },
                );
                self.tell(&self.lock());
            }
            "ai" => {
                let r = crate::threads::request(self, q);
                self.retell();
                return r;
            }
            "log" => return Ok(json!({"lines": lines(&self.p, 200)})),
            "log-clear" => clear_log(&self.p)?,
            _ => return said("That is not something the assistant does. See assistant --help"),
        }
        Ok(json!({}))
    }

    fn serve_one(self: &Arc<Self>, s: UnixStream) {
        let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
        let _ = s.set_write_timeout(Some(Duration::from_secs(5)));
        let mut line = String::new();
        let Ok(from) = s.try_clone() else { return };
        // A long question, or a page of text that was picked
        if BufReader::new(from.take(400_000))
            .read_line(&mut line)
            .is_err()
        {
            return;
        }
        let q: Value = serde_json::from_str(&line).unwrap_or(Value::Null);
        // The page stays on the line and is told of everything as it happens
        if q["cmd"] == "ai-watch" {
            crate::threads::watch(self, s);
            return;
        }
        let reply = match self.request(&q) {
            Ok(mut v) => {
                v["ok"] = json!(true);
                v
            }
            Err(e) => json!({"ok": false, "error": e.0}),
        };
        let mut to = s;
        let _ = to.write_all(format!("{reply}\n").as_bytes());
    }
}

/// The screen for someone who asked what is on it.
fn aloud(r: &Reading) -> String {
    let mut all: Vec<&str> = r
        .controls
        .iter()
        .filter(|c| !c.secret && !c.id.starts_with("nav-"))
        .map(|c| c.name.as_str())
        .collect();
    all.extend(r.words.iter().map(String::as_str));
    let more = all.len().saturating_sub(14);
    let mut out = format!(
        "On {}: {}",
        if r.place == "home" {
            "the home screen"
        } else {
            &r.place
        },
        all.iter().take(14).copied().collect::<Vec<_>>().join(". ")
    );
    if more > 0 {
        out += &format!(". And {more} more");
    }
    out
}

/// Asks the running service one thing.
pub fn send(p: &Places, q: &Value) -> Result<Value> {
    let go = || -> std::io::Result<Vec<u8>> {
        let mut s = UnixStream::connect(p.socket())?;
        s.set_read_timeout(Some(Duration::from_secs(20)))?;
        s.write_all(format!("{q}\n").as_bytes())?;
        let mut out = Vec::new();
        s.take(2_000_000).read_to_end(&mut out)?;
        Ok(out)
    };
    go().ok()
        .and_then(|o| serde_json::from_slice(&o).ok())
        .map_or_else(|| said("The assistant is not running"), Ok)
}

pub fn serve(p: Places) -> Result<()> {
    // It ends with the shell that started it: the next shell brings its own
    let _ = rustix::process::set_parent_process_death_signal(Some(rustix::process::Signal::TERM));
    let socket = p.socket();
    if send(&p, &json!({"cmd": "status"})).is_ok() {
        return said("The assistant is running already");
    }
    let _ = fs::remove_file(&socket);
    let Ok(l) = UnixListener::bind(&socket) else {
        return said("The assistant's socket can't be made");
    };
    let _ = fs::set_permissions(&socket, fs::Permissions::from_mode(0o600));
    // What a crash left behind: a recording, a request
    for name in [
        "assistant-speech.wav",
        "assistant-request.json",
        "assistant-terminal",
    ] {
        let _ = fs::remove_file(p.runtime.join(name));
    }
    crate::keep::sweep(&p);
    let me = Service::new(p);
    {
        let s = me.lock();
        me.tell(&s);
    }
    for s in l.incoming().flatten() {
        let me = me.clone();
        thread::spawn(move || me.serve_one(s));
    }
    Ok(())
}
