//! Using apps, as the service offers it: starting a task, the person's side of it, and what was done before.

use std::path::Path;
use std::sync::PoisonError;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::Service;
use crate::gate::{Answer, Card};
use crate::keep::Way;
use crate::pilot::{self, diary, Host, Limits, Task, Tools};
use crate::run::Work;
use crate::{said, ways, Result};

/// How long the person may keep the phone in the middle of a task before it ends
const THEIRS: Duration = Duration::from_secs(300);

/// Who has the phone during a task.
#[derive(Debug, Default, Clone)]
pub(super) struct Using {
    /// A task is going on
    on: bool,
    /// Why the person has the phone now. Empty while the assistant has it
    yours: String,
    /// They asked for it, and the task hasn't noticed yet
    wanted: bool,
    /// They gave it back
    back: bool,
    /// What the card is about
    picture: String,
}

impl Using {
    pub(super) fn tell(&self, v: &mut Value) {
        v["using"] = json!(self.on);
        v["yours"] = json!(self.yours);
        if v["card"].is_object() {
            v["card"]["picture"] = json!(self.picture);
        }
    }
}

struct Person<'a> {
    s: &'a Service,
    work: &'a Work,
}

impl Host for Person<'_> {
    fn sign(&self, words: &str) {
        self.s.show(self.work, |s| {
            if s.using.yours.is_empty() {
                s.phase = "acting";
            }
            s.sign = words.into();
        });
    }

    fn ask(&self, card: &Card, picture: Option<&Path>) -> Answer {
        self.s.show(self.work, |s| {
            s.using.picture = picture.map_or(String::new(), |p| p.display().to_string());
        });
        let a = self.s.ask(self.work, card);
        self.s.show(self.work, |s| s.using.picture.clear());
        a
    }

    fn yours(&self, why: &str) -> bool {
        self.s.note("yours", why);
        let mut s = self.s.lock();
        if self.work.stopped() {
            return false;
        }
        s.phase = "yours";
        s.using.wanted = false;
        s.using.yours = why.into();
        self.s.tell(&s);
        let end = Instant::now() + THEIRS;
        while !s.using.back && !self.work.stopped() {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            s = self
                .s
                .changed
                .wait_timeout(s, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        if self.work.stopped() {
            return false;
        }
        let back = std::mem::take(&mut s.using.back);
        s.using.yours.clear();
        s.phase = "acting";
        self.s.tell(&s);
        back
    }

    fn wants_it(&self) -> bool {
        self.s.lock().using.wanted
    }

    fn note(&self, kind: &str, words: &str) {
        self.s.note(kind, words);
    }
}

/// For the tests, which can't wait ten minutes: turns, deeds, seconds, cents.
fn limits() -> Limits {
    let usual = Limits::default();
    let set = std::env::var("OSMUND_ASSISTANT_LIMITS").unwrap_or_default();
    let n: Vec<u32> = set.split(',').filter_map(|n| n.parse().ok()).collect();
    match n[..] {
        [turns, deeds, seconds, cents] => Limits {
            turns: turns.min(usual.turns),
            deeds: deeds.min(usual.deeds),
            seconds: u64::from(seconds).min(usual.seconds),
            dollars: (f64::from(cents) / 100.0).min(usual.dollars),
        },
        _ => usual,
    }
}

impl Service {
    /// Does what the person said in the apps on the phone. `way` is the AI of a thread, which may be
    /// another than the assistant's.
    pub(super) fn use_apps(
        &self,
        work: &Work,
        task: &Task,
        way: Option<&Way>,
    ) -> Result<pilot::End> {
        let mut settings = self.settings();
        let mut plan = None;
        // A thread has an AI of its own
        if let Some(w) = way {
            settings.ai = match w.provider.as_str() {
                ways::PLAN if ways::PLAN_OFFERED => "claude-code",
                ways::KEY => "claude-api",
                ways::LOCAL => "computer",
                _ => "off",
            }
            .into();
            if w.provider == ways::LOCAL {
                settings.computer.clone_from(&w.account);
                settings.computer_model.clone_from(&w.model);
            }
            plan = ways::plan_folder(&self.p, &w.account);
        }
        // Asked at every step, so it is a choice of its own
        settings.model.clone_from(&settings.apps_model);
        if settings.ai == "off" {
            return said("Using apps needs AI. You can turn it on in Settings, Assistant");
        }
        if settings.apps == "off" {
            return said(
                "I'm not allowed to use your apps yet. It is a choice in Settings, Assistant",
            );
        }
        self.show(work, |s| {
            s.working = true;
            s.phase = "acting";
            s.sign = "Looking at the app".into();
            s.using = Using {
                on: true,
                ..Using::default()
            };
        });
        let host = Person { s: self, work };
        let r = pilot::run(
            task,
            &Tools {
                places: &self.p,
                settings: &settings,
                shell: &self.hands.shell,
                work,
                host: &host,
                limits: limits(),
                plan,
            },
        );
        self.show(work, |s| s.using = Using::default());
        r
    }

    /// What the shell asks about using apps. `None`: it isn't about that.
    pub(super) fn request_apps(&self, q: &Value) -> Option<Result<Value>> {
        Some(match q["cmd"].as_str()? {
            // The person takes the phone. It is theirs at once, whatever the AI is thinking about
            "take-over" => {
                let mut s = self.lock();
                if !s.using.on || s.card.is_some() {
                    return Some(said("Nothing is using the phone"));
                }
                if s.using.yours.is_empty() {
                    s.using.wanted = true;
                    s.using.back = false;
                    s.using.yours = "You have the phone".into();
                    s.phase = "yours";
                    self.tell(&s);
                }
                Ok(json!({}))
            }
            "carry-on" => {
                let mut s = self.lock();
                if s.using.yours.is_empty() {
                    return Some(said("The assistant has the phone already"));
                }
                s.using.back = true;
                s.using.yours.clear();
                s.phase = "acting";
                s.sign = "Looking at the app".into();
                self.tell(&s);
                self.changed.notify_all();
                Ok(json!({}))
            }
            "tasks" => Ok(json!({"tasks": diary::list(&self.p)})),
            "task-delete" => {
                diary::forget(&self.p, q["id"].as_str().unwrap_or("-")).map(|()| json!({}))
            }
            _ => return None,
        })
    }
}
