//! What a thread of the AI app may do on the phone. It has no way of its own: every action goes through the
//! same names, gate, cards, sign and log as the assistant's.

use std::thread::sleep;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::{leads_away, uses_screen, Service, Shown};
use crate::action::Action;
use crate::grammar::{self, Heard, Here};
use crate::hands::minute;
use crate::keep::Way;
use crate::pilot::Task;
use crate::run::{Work, STOPPED};
use crate::screen::{self, Reading};
use crate::store::note;
use crate::{said, Problem, Result};

/// What using apps needs to know of the thread that asks for it.
#[derive(Default)]
pub(crate) struct Asker {
    /// The person's last message, in their own words
    pub words: String,
    pub way: Way,
}

impl Service {
    /// A simple command, understood on the phone.
    pub(crate) fn understand(&self, text: &str, work: &Work) -> Heard {
        let people = || {
            self.hands
                .people(work)
                .into_iter()
                .map(|p| p.name)
                .collect()
        };
        grammar::parse(
            text,
            &Here {
                minute: minute(),
                people: &people,
            },
        )
    }

    /// One action for a thread: what to show, and what the AI is told.
    pub(crate) fn for_thread(
        &self,
        a: Action,
        asker: &Asker,
        last: &mut Option<Reading>,
        from_ai: bool,
        has_read: bool,
    ) -> Result<(String, Value)> {
        // One thing at a time: the person may be talking to the assistant right now
        let end = Instant::now() + Duration::from_secs(60);
        while !matches!(self.lock().phase, "idle" | "done") {
            if Instant::now() > end {
                return said("The assistant was busy with something else");
            }
            sleep(Duration::from_millis(100));
        }
        let work = self.begin_as("acting", "", true);
        let r = self.thread_step(&work, a, asker, last, from_ai, has_read);
        if work.stopped() {
            return said(STOPPED);
        }
        let away = matches!(&r, Ok((_, _, true)));
        self.show(&work, |s| {
            // What was asked for is on the screen now: it is told in a line over it
            *s = Shown {
                phase: if away { "done" } else { "idle" },
                answer: if away {
                    r.as_ref().map_or(String::new(), |r| r.0.clone())
                } else {
                    String::new()
                },
                away,
                thread: true,
                locked: s.locked,
                settings: s.settings.clone(),
                cards: s.cards,
                ..Shown::default()
            };
        });
        r.map(|(words, v, _)| (words, v))
    }

    fn thread_step(
        &self,
        work: &Work,
        a: Action,
        asker: &Asker,
        last: &mut Option<Reading>,
        from_ai: bool,
        has_read: bool,
    ) -> Result<(String, Value, bool)> {
        // The same way in as the assistant's own, with its cards, limits, bar and Stop
        if let Action::UseApps(about) = &a {
            let task = Task {
                words: &asker.words,
                about,
                has_read,
            };
            let end = self.use_apps(work, &task, Some(&asker.way))?;
            // Written by an AI that read what others wrote
            let v = json!({"finished": end.done, "it_said": end.words});
            return Ok((end.words, v, false));
        }
        if matches!(a, Action::ReadScreen) {
            if !self.settings().screen {
                return said(
                    "Reading the screen is switched off. It is a switch in Settings, Assistant",
                );
            }
            if self.hands.whereabouts().locked {
                return said(crate::gate::UNLOCK_FIRST);
            }
            self.show(work, |s| s.working = true);
            self.act_sign(work, "acting", "Read the screen".into());
            let seen = screen::read(&self.hands.shell)?;
            let place = seen.place.clone();
            note(&self.p, "did", &format!("Read the screen: {place}"));
            let v = json!({"screen": seen.for_ai()});
            *last = Some(seen);
            return Ok((format!("Read the screen: {place}"), v, false));
        }
        if matches!(a, Action::Tap(_) | Action::Type { .. }) && last.is_none() {
            return said("Read the screen first");
        }
        if uses_screen(&a) {
            self.show(work, |s| s.working = true);
        }
        if self.hands.whereabouts().locked
            && matches!(
                a,
                Action::OpenApp(_) | Action::Call(_) | Action::Text { .. }
            )
        {
            return said(crate::gate::UNLOCK_FIRST);
        }
        let private = matches!(a, Action::Call(_) | Action::Text { .. });
        // Who is in Contacts is not for the AI to know: a person sees which name it was, the AI only that it failed
        let step = self.hands.look_up(a, last.as_ref(), work).map_err(|e| {
            if private && from_ai {
                Problem(format!("{PRIVATE}{}", e.0))
            } else {
                e
            }
        })?;
        let away = leads_away(&step);
        let words = self.do_step(work, step, from_ai, has_read)?;
        *last = None;
        Ok((words, json!({"result": "done"}), away))
    }

    /// Ends an action of a thread that is being asked about or done.
    pub(crate) fn stop_thread_step(&self) {
        let ours = {
            let s = self.lock();
            s.thread && !matches!(s.phase, "idle" | "done")
        };
        if ours {
            self.stop(STOPPED);
        }
    }

    pub(crate) fn chosen(&self) -> crate::store::Settings {
        self.settings()
    }
    /// Tells the shell again, when something of the app's changed that it shows
    pub(crate) fn retell(&self) {
        self.ai.note_brief();
        self.tell(&self.lock());
    }
    pub(crate) fn is_locked(&self) -> bool {
        self.lock().locked
    }
}

/// Marks words that are for the person and not for the AI.
pub(crate) const PRIVATE: &str = "\u{1}";
