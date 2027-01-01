//! The phone's own threads, in the AI Hub's format: a thread is a list of events that only grows, as in
//! `ai/hub/lib/ai/tasks/store.py`, with the types of `osmund-ai-core`. Each has a folder of its own that only
//! its owner can open, with `thread.json` and the files that were attached. Deleting one deletes the folder,
//! and nothing about it is anywhere else. A thread that isn't to be kept lives in memory, with its files where
//! a restart clears them.

use std::fs::{self, DirBuilder};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub use osmund_ai_core::{Attachment, Rule};
use osmund_ai_core::{Event, EventKind, Thread, TokenCount};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::store::{replace, Places};
use crate::{one_line, said, Result};

/// Who answers in a thread: the hub's provider and account, a model, and how hard it thinks.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Way {
    pub provider: String,
    pub account: String,
    pub model: String,
    pub effort: String,
}

/// A thread with what the phone adds to the hub's format.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Held {
    #[serde(flatten)]
    pub t: Thread,
    pub auto_resumes: u32,
    /// Its owner gave it the name
    pub named: bool,
    /// The word that marks an action in this thread. No text from elsewhere can know it
    pub tag: String,
    /// Words that others wrote are in it: from then on every change is asked about
    pub stranger: bool,
    #[serde(skip)]
    pub kept: bool,
}

pub fn seconds() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0))
}

/// "2026-12-31T14:05:00Z", as the hub writes it.
pub fn stamp(at: i64) -> String {
    let (y, m, d) = date_of(at.div_euclid(86_400));
    let s = at.rem_euclid(86_400);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        s / 3600,
        s / 60 % 60,
        s % 60
    )
}

/// Year, month and day from days since 1970, with years that start in March.
pub fn date_of(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (
        yoe + era * 400 + i64::from(m <= 2),
        m,
        doy - (153 * mp + 2) / 5 + 1,
    )
}

/// Letters nobody can guess, from the kernel.
pub fn chance(bytes: usize) -> String {
    use std::io::Read;
    let mut b = vec![0; bytes];
    if fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut b))
        .is_err()
    {
        let n = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        b = n.to_le_bytes().to_vec();
    }
    b.iter().map(|b| format!("{b:02x}")).collect()
}

/// The hub's four states, from its words for how a thread is.
pub fn state_of(status: &str) -> &'static str {
    match status {
        "preparing" | "starting" | "running" | "handing_off" => "running",
        "done" => "done",
        "failed" => "failed",
        _ => "waiting",
    }
}

impl Held {
    pub fn new(prompt: &str, way: &Way, kept: bool) -> Self {
        let now = stamp(seconds());
        let mut h = Self {
            tag: format!("phone-{}", chance(6)),
            kept,
            ..Self::default()
        };
        h.t.summary.id = format!("{:x}-{}", seconds(), chance(4));
        h.t.summary.title = title_of(prompt);
        h.t.summary.created_at.clone_from(&now);
        h.t.summary.updated_at = now;
        h.set_way(way);
        h
    }

    pub fn id(&self) -> &str {
        &self.t.summary.id
    }
    pub fn way(&self) -> Way {
        let s = &self.t.summary;
        Way {
            provider: s.provider.clone(),
            account: s.account.clone(),
            model: s.model.clone(),
            effort: s.effort.clone(),
        }
    }
    pub fn set_way(&mut self, w: &Way) {
        let s = &mut self.t.summary;
        s.provider.clone_from(&w.provider);
        s.account.clone_from(&w.account);
        s.model.clone_from(&w.model);
        s.effort.clone_from(&w.effort);
    }

    pub fn seq(&self) -> u64 {
        self.t.events.last().map_or(0, |e| e.seq)
    }
    pub fn add(&mut self, kind: EventKind, text: impl Into<String>, data: Value) -> u64 {
        let seq = self.seq() + 1;
        self.t.summary.last_seq = seq;
        let ts = stamp(seconds());
        self.t.summary.updated_at.clone_from(&ts);
        self.t.events.push(Event {
            seq,
            ts,
            kind,
            text: text.into(),
            data,
        });
        seq
    }
    pub fn event(&mut self, seq: u64) -> Option<&mut Event> {
        self.t.events.iter_mut().rev().find(|e| e.seq == seq)
    }
    pub fn set_status(&mut self, status: &str, reason: &str) {
        let s = &mut self.t.summary;
        s.status = status.into();
        s.state = state_of(status).into();
        s.reason = reason.into();
        s.updated_at = stamp(seconds());
    }
    pub fn status(&self) -> &str {
        &self.t.summary.status
    }
    /// It is working, or about to
    pub fn active(&self) -> bool {
        matches!(self.status(), "queued" | "running")
    }
    pub fn add_tokens(&mut self, into: u64, out: u64) {
        let k = &mut self.t.summary.tokens;
        *k = TokenCount {
            input: k.input + into,
            out: k.out + out,
            estimated: k.estimated,
        };
    }
    /// Messages and reports the AI has not seen
    pub fn pending(&self) -> bool {
        self.t.events.iter().any(|e| e.data["pending"] == true)
    }

    pub fn folder(&self, p: &Places) -> PathBuf {
        if self.kept {
            home(p).join(self.id())
        } else {
            p.runtime.join(format!("ai-{}", self.id()))
        }
    }

    /// The last thing that was said, in one line.
    pub fn last_text(&self) -> String {
        last_text(&self.t.events)
    }

    /// On disk, if it is one that is kept. Its rules are looked up afresh each time.
    pub fn save(&self, p: &Places) -> Result<()> {
        if !self.kept {
            return Ok(());
        }
        let mut c = self.clone();
        for e in &mut c.t.events {
            // What was on the screen is for that one answer
            if e.data["result"].get("screen").is_some() {
                e.data["result"] =
                    json!({"result": "It was read. What it said is no longer known"});
            }
        }
        let text = serde_json::to_string(&c).unwrap_or_default();
        let at = self.folder(p);
        folder(&at)
            .and_then(|()| replace(&at.join("thread.json"), &text))
            .or_else(|_| said("This thread could not be saved. The phone's storage may be full"))
    }

    pub fn load(p: &Places, id: &str) -> Option<Self> {
        if !is_id(id) {
            return None;
        }
        let mut h: Self =
            serde_json::from_slice(&fs::read(home(p).join(id).join("thread.json")).ok()?).ok()?;
        h.t.summary.id = id.into();
        h.kept = true;
        if h.tag.is_empty() {
            h.tag = format!("phone-{}", chance(6));
        }
        // The phone was turned off in the middle
        if h.active() {
            h.set_status("failed", CUT_OFF);
            for e in &mut h.t.events {
                if e.data["state"] == "writing" {
                    e.data["state"] = json!("cut");
                }
                if e.data["pending"] == true {
                    e.data["pending"] = json!(false);
                }
            }
            h.add(EventKind::Error, CUT_OFF, json!({"fix": "retry"}));
        }
        Some(h)
    }

    pub fn delete(&self, p: &Places) -> Result<()> {
        gone(&self.folder(p))
    }
}

const CUT_OFF: &str = "The phone was turned off before this was finished";

pub fn last_text(events: &[Event]) -> String {
    let last = events
        .iter()
        .rev()
        .find(|e| matches!(e.kind, EventKind::Assistant | EventKind::User) && !e.text.is_empty());
    last.map_or(String::new(), |e| {
        let start: String = e.text.chars().take(400).collect();
        one_line(&crate::blocks::plain(&start), 120)
    })
}

pub fn title_of(prompt: &str) -> String {
    let line = prompt.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
    let all = one_line(line, 300);
    if all.chars().count() <= 60 {
        return all;
    }
    let cut: String = all.chars().take(60).collect();
    format!(
        "{}\u{2026}",
        cut.rsplit_once(' ').map_or(cut.as_str(), |c| c.0)
    )
}

pub fn gone(at: &Path) -> Result<()> {
    match fs::remove_dir_all(at) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => said("It could not be deleted"),
        _ => Ok(()),
    }
}

pub fn folder(at: &Path) -> std::io::Result<()> {
    DirBuilder::new().recursive(true).mode(0o700).create(at)
}

fn home(p: &Places) -> PathBuf {
    p.data.join("ai")
}

pub fn is_id(id: &str) -> bool {
    !id.is_empty() && id.len() < 80 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// Every thread on this phone, newest first.
pub fn all(p: &Places) -> Vec<Held> {
    let mut out: Vec<Held> = fs::read_dir(home(p))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| Held::load(p, &e.file_name().into_string().ok()?))
        .collect();
    out.sort_by(|a, b| b.t.summary.updated_at.cmp(&a.t.summary.updated_at));
    out
}

pub fn delete_all(p: &Places) -> Result<()> {
    gone(&home(p))
}

/// What threads that weren't kept left in memory.
pub fn sweep(p: &Places) {
    for e in fs::read_dir(&p.runtime).into_iter().flatten().flatten() {
        if e.file_name()
            .to_string_lossy()
            .strip_prefix("ai-")
            .is_some_and(is_id)
        {
            let _ = fs::remove_dir_all(e.path());
        }
    }
}

// ---- The app's own choices

/// Another plan of the same provider, signed in to apart from the first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Plan {
    pub slug: String,
    pub label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Choices {
    /// Threads are kept on this phone
    pub keep: bool,
    pub rules: Vec<Rule>,
    /// More Claude plans than the one the phone is signed in to
    pub plans: Vec<Plan>,
    /// What a new thread starts with
    pub way: Way,
}

impl Default for Choices {
    fn default() -> Self {
        Self {
            keep: true,
            rules: Vec::new(),
            plans: Vec::new(),
            way: Way::default(),
        }
    }
}

impl Choices {
    pub fn load(p: &Places) -> Self {
        fs::read(p.config.join("ai-app.json"))
            .ok()
            .and_then(|t| serde_json::from_slice(&t).ok())
            .unwrap_or_default()
    }
    pub fn save(&self, p: &Places) -> Result<()> {
        replace(
            &p.config.join("ai-app.json"),
            &(json!(self).to_string() + "\n"),
        )
        .or_else(|_| said("It could not be saved. The phone's storage may be full"))
    }
    /// An empty text removes the rule.
    pub fn set_rule(&mut self, scope: &str, target: &str, text: &str) -> Result<()> {
        if !["global", "group", "thread"].contains(&scope)
            || (scope == "global") != target.is_empty()
        {
            return said("That is not something rules can be for");
        }
        let text = text.trim();
        if text.chars().count() > 8000 {
            return said("These rules are too long. 8,000 letters is the most");
        }
        self.rules
            .retain(|r| r.scope != scope || r.target != target);
        if !text.is_empty() {
            self.rules.push(Rule {
                scope: scope.into(),
                target: target.into(),
                text: text.into(),
                updated_at: stamp(seconds()),
            });
        }
        Ok(())
    }
    /// The rules for a thread, outermost first. `line` is the thread and those it came from, itself last.
    pub fn rules_for(&self, group: &str, line: &[String]) -> Vec<Rule> {
        let one = |scope: &str, target: &str| {
            self.rules
                .iter()
                .find(|r| r.scope == scope && r.target == target)
                .cloned()
        };
        let mut out: Vec<Rule> = one("global", "").into_iter().collect();
        if !group.is_empty() {
            out.extend(one("group", group));
        }
        out.extend(line.iter().filter_map(|id| one("thread", id)));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stamps_are_the_hubs() {
        assert_eq!(stamp(1_798_725_900), "2026-12-31T14:05:00Z");
        for at in [0, 951_825_600, 1_709_164_799, 1_798_725_900] {
            assert_eq!(osmund_ai_core::parse_ts(&stamp(at)), Some(at));
        }
    }

    #[test]
    fn a_thread_is_the_hubs_thread() {
        let mut h = Held::new(
            "Fix the shed\nplease",
            &Way {
                provider: "claude-sub".into(),
                model: "m".into(),
                ..Way::default()
            },
            true,
        );
        h.add(EventKind::User, "Fix the shed", json!({"pending": true}));
        h.set_status("queued", "");
        let text = serde_json::to_string(&h).unwrap();
        let t: Thread = serde_json::from_str(&text).unwrap();
        assert_eq!(
            (
                t.summary.title.as_str(),
                t.summary.state.as_str(),
                t.events.len()
            ),
            ("Fix the shed", "waiting", 1)
        );
        let mut back: Held = serde_json::from_str(&text).unwrap();
        back.kept = true;
        assert_eq!(back, h);
    }

    #[test]
    fn rules_from_the_outside_in() {
        let mut c = Choices::default();
        c.set_rule("thread", "a", "for a").unwrap();
        c.set_rule("global", "", "be brief").unwrap();
        c.set_rule("group", "Home", "no jokes").unwrap();
        let t = |c: &Choices, g: &str, l: &[&str]| -> Vec<String> {
            c.rules_for(g, &l.iter().map(|s| (*s).to_string()).collect::<Vec<_>>())
                .into_iter()
                .map(|r| r.text)
                .collect()
        };
        assert_eq!(
            t(&c, "Home", &["a", "b"]),
            ["be brief", "no jokes", "for a"]
        );
        assert_eq!(t(&c, "", &["b"]), ["be brief"]);
        c.set_rule("global", "", " ").unwrap();
        assert_eq!(t(&c, "", &["b"]), Vec::<String>::new());
        assert!(c.set_rule("group", "", "x").is_err() && c.set_rule("other", "x", "x").is_err());
    }
}
