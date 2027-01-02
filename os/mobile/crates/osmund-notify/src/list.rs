//! The notifications there are, and who may see what of them. Nothing in here talks to anything: it is told
//! what happens and when, and says what follows.

use std::collections::{BTreeMap, HashMap};

use osmund_clock::zone::Zone;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::quiet::{shown, Quiet};
use crate::who::{App, OWN};
use crate::words::holds_code;

/// So many at most, in all and for one app, and for so long
pub const MOST: usize = 80;
pub const MOST_APP: usize = 20;
pub const AGE: i64 = 7 * 86_400_000;
/// More than this in ten seconds from one app go to the list without a card or a sound
const FLOOD: u32 = 5;
/// How long something that is only for the moment is kept
const MOMENT: i64 = 10_000;
/// How many lines the lock screen gets
const LOCK: usize = 8;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum How {
    #[default]
    On,
    /// In the lists, but no card, no sound and no vibration
    Quiet,
    Off,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Lock {
    All,
    /// Which app, and how many
    #[default]
    Names,
    None,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Known {
    pub name: String,
    #[serde(default)]
    pub icon: String,
    #[serde(default)]
    pub how: How,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub lock: Lock,
    pub quiet: Quiet,
    pub apps: BTreeMap<String, Known>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Note {
    pub id: u32,
    pub key: String,
    pub name: String,
    pub icon: String,
    /// One of the phone's own
    pub own: bool,
    /// What it is about, and its state, in its source's words. The same again is no news
    pub tag: String,
    pub stamp: String,
    pub title: String,
    pub body: String,
    pub count: u32,
    /// Milliseconds since 1970
    pub at: i64,
    pub seq: u64,
    pub urgency: u8,
    pub picture: String,
    /// For one of the phone's own: what to open in the app
    pub opens: String,
    /// Put away by the person while its source still has it
    pub away: bool,
    /// Its source says when it is over
    pub sourced: bool,
    /// It may hold a code to log in with
    pub code: bool,

    // What is gone with the program that sent it
    #[serde(skip)]
    pub actions: Vec<(String, String)>,
    #[serde(skip)]
    pub default: bool,
    #[serde(skip)]
    pub sender: String,
    #[serde(skip)]
    pub family: Vec<u32>,
    #[serde(skip)]
    pub resident: bool,
    #[serde(skip)]
    pub transient: bool,
    #[serde(skip)]
    pub ends: Option<i64>,
    #[serde(skip)]
    pub card: bool,
    #[serde(skip)]
    pub feel: bool,
}

/// One that an app sends.
#[derive(Clone, Debug, Default)]
pub struct New {
    pub app: App,
    pub replaces: u32,
    pub title: String,
    pub body: String,
    pub urgency: u8,
    pub actions: Vec<(String, String)>,
    /// In milliseconds. Less than 1: until someone puts it away
    pub timeout: i64,
    pub resident: bool,
    pub transient: bool,
    pub silent: bool,
    pub sender: String,
    pub family: Vec<u32>,
}

/// One of the phone's own, as its source has it now.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Item {
    pub tag: String,
    pub stamp: String,
    pub title: String,
    pub body: String,
    pub count: u32,
    pub urgency: u8,
    pub opens: String,
    /// Seconds since 1970. 0 is now
    pub at: i64,
}

/// A notification that is over, for the program that sent it. Why: 1 its time is up, 2 the person put it away,
/// 3 the program took it back, 4 anything else.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Closed {
    pub id: u32,
    pub sender: String,
    pub why: u32,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Arrived {
    pub id: u32,
    pub sound: bool,
    pub over: Vec<Closed>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct List {
    pub notes: Vec<Note>,
    pub last: u32,
    pub seq: u64,
    #[serde(skip)]
    pub settings: Settings,
    #[serde(skip)]
    flood: HashMap<String, (i64, u32)>,
}

fn own(
    key: &str,
) -> Option<&'static (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
)> {
    OWN.iter().find(|o| o.0 == key)
}

impl List {
    pub fn how(&self, key: &str) -> How {
        self.settings.apps.get(key).map_or(How::On, |k| k.how)
    }

    /// Settings lists the apps that ever sent something.
    fn meet(&mut self, app: &App) -> bool {
        if let Some(k) = self.settings.apps.get_mut(&app.key) {
            if k.name == app.name && k.icon == app.icon {
                return false;
            }
            k.name.clone_from(&app.name);
            k.icon.clone_from(&app.icon);
            return true;
        }
        if self.settings.apps.len() >= 100 {
            // Names made up by the hundred push out only ones nobody set anything for
            let Some(k) = self
                .settings
                .apps
                .iter()
                .find(|(k, v)| v.how == How::On && !self.notes.iter().any(|n| n.key == **k))
                .map(|(k, _)| k.clone())
            else {
                return false;
            };
            self.settings.apps.remove(&k);
        }
        let known = Known {
            name: app.name.clone(),
            icon: app.icon.clone(),
            how: How::On,
        };
        self.settings.apps.insert(app.key.clone(), known);
        true
    }

    fn next_id(&mut self) -> u32 {
        self.last = self.last.wrapping_add(1).max(1);
        while self.notes.iter().any(|n| n.id == self.last) {
            self.last = self.last.wrapping_add(1).max(1);
        }
        self.last
    }

    fn calm(&mut self, key: &str, now: i64) -> bool {
        let f = self.flood.entry(key.into()).or_insert((now, 0));
        if now - f.0 > 10_000 || now < f.0 {
            *f = (now, 0);
        }
        f.1 += 1;
        f.1 <= FLOOD
    }

    /// Second of the pair: whether the settings changed.
    pub fn arrive(&mut self, new: New, disturb: bool, now: i64) -> (Arrived, bool) {
        let met = self.meet(&new.app);
        let how = self.how(&new.app.key);
        if how == How::Off {
            let id = self.next_id();
            let over = vec![Closed {
                id,
                sender: new.sender,
                why: 4,
            }];
            return (
                Arrived {
                    id,
                    sound: false,
                    over,
                },
                met,
            );
        }
        // Only the same app's. The phone's own can't be replaced from outside
        let old = self
            .notes
            .iter()
            .position(|n| n.id == new.replaces && !n.own && n.key == new.app.key)
            .map(|i| self.notes.remove(i));
        let same = old
            .as_ref()
            .is_some_and(|o| o.title == new.title && o.body == new.body);
        // A bar that moves along: the card changes, and nothing sounds again
        let soon = old.as_ref().is_some_and(|o| now - o.at < 30_000);
        let calm = self.calm(&new.app.key, now);
        let loud = how == How::On && disturb && calm;
        self.seq += 1;
        let id = old.as_ref().map_or_else(|| self.next_id(), |o| o.id);
        let moment = new.transient.then_some(MOMENT);
        let ends = if new.timeout > 0 {
            Some(now + new.timeout.clamp(1000, AGE))
        } else {
            moment.map(|m| now + m)
        };
        let note = Note {
            id,
            code: holds_code(&new.title, &new.body),
            key: new.app.key,
            name: new.app.name,
            icon: new.app.icon,
            title: new.title,
            body: new.body,
            count: 1,
            at: now,
            seq: self.seq,
            urgency: new.urgency.min(2),
            default: new.actions.iter().any(|a| a.0 == "default"),
            actions: new
                .actions
                .into_iter()
                .filter(|a| a.0 != "default" && !a.1.is_empty())
                .take(3)
                .collect(),
            sender: new.sender,
            family: new.family,
            resident: new.resident,
            transient: new.transient,
            ends,
            card: loud && !same,
            feel: loud && !same && !soon,
            ..Note::default()
        };
        let sound = note.feel && !new.silent;
        self.notes.push(note);
        let over = self.trim(now);
        (Arrived { id, sound, over }, met)
    }

    /// What one of the phone's own sources has now: new ones come, changed ones come again, the rest goes.
    /// `fresh` is false when it is only being told what was there already.
    pub fn own(
        &mut self,
        key: &str,
        items: Vec<Item>,
        fresh: bool,
        disturb: bool,
        now: i64,
    ) -> bool {
        let Some(&(key, name, ..)) = own(key) else {
            return false;
        };
        self.notes
            .retain(|n| n.key != key || !n.sourced || items.iter().any(|i| i.tag == n.tag));
        for i in items.into_iter().take(MOST_APP) {
            self.put(key, name, i, true, fresh && disturb, now);
        }
        true
    }

    /// Some more of what only happens once, such as files that arrive.
    pub fn add(&mut self, key: &str, n: u32, disturb: bool, now: i64) -> bool {
        let Some(&(key, name, ..)) = own(key) else {
            return false;
        };
        let had = self
            .notes
            .iter()
            .find(|o| o.key == key && !o.sourced)
            .map_or(0, |o| o.count);
        let count = had.saturating_add(n);
        let i = Item {
            tag: "arrived".into(),
            stamp: format!("{now}"),
            title: if count == 1 {
                "A file has arrived".into()
            } else {
                format!("{count} files have arrived")
            },
            body: "In Downloads".into(),
            count,
            ..Item::default()
        };
        self.put(key, name, i, false, disturb, now);
        true
    }

    fn put(&mut self, key: &str, name: &str, i: Item, sourced: bool, disturb: bool, now: i64) {
        let at = if i.at > 0 {
            (i.at * 1000).min(now)
        } else {
            now
        };
        let old = self
            .notes
            .iter()
            .position(|n| n.key == key && n.tag == i.tag);
        if let Some(n) = old
            .map(|o| &mut self.notes[o])
            .filter(|n| n.stamp == i.stamp)
        {
            n.code = holds_code(&i.title, &i.body);
            (n.title, n.body, n.count, n.opens) = (i.title, i.body, i.count.max(1), i.opens);
            return;
        }
        if let Some(o) = old {
            self.notes.remove(o);
        }
        let loud = disturb && self.how(key) == How::On;
        self.seq += 1;
        let note = Note {
            id: self.next_id(),
            key: key.into(),
            name: name.into(),
            own: true,
            code: holds_code(&i.title, &i.body),
            tag: i.tag,
            stamp: i.stamp,
            title: i.title,
            body: i.body,
            count: i.count.max(1),
            at,
            seq: self.seq,
            urgency: i.urgency.min(2),
            opens: i.opens,
            sourced,
            card: loud,
            feel: loud,
            ..Note::default()
        };
        self.notes.push(note);
    }

    /// Takes the one at `i` out of sight, for good or until its source has news.
    fn lose(&mut self, i: usize, why: u32) -> Option<Closed> {
        if self.notes[i].sourced {
            self.notes[i].away = true;
            self.notes[i].card = false;
            return None;
        }
        let n = self.notes.remove(i);
        (!n.sender.is_empty()).then_some(Closed {
            id: n.id,
            sender: n.sender,
            why,
        })
    }

    pub fn away(&mut self, id: u32) -> Option<Closed> {
        let i = self.notes.iter().position(|n| n.id == id)?;
        self.lose(i, 2)
    }

    /// One app's, or all.
    pub fn clear(&mut self, key: Option<&str>) -> Vec<Closed> {
        let mut over = Vec::new();
        for i in (0..self.notes.len()).rev() {
            if key.is_none_or(|k| k == self.notes[i].key) {
                over.extend(self.lose(i, 2));
            }
        }
        over
    }

    /// A program takes its own back. Another program with the same name may too: a tool starts anew each time.
    pub fn take_back(&mut self, id: u32, key: &str) -> Option<Closed> {
        let i = self
            .notes
            .iter()
            .position(|n| n.id == id && !n.own && n.key == key)?;
        self.lose(i, 3)
    }

    /// A button, or a tap ("default"). The program that gets to hear it, and what is over with that.
    pub fn act(&mut self, id: u32, action: &str) -> Option<(String, Option<Closed>)> {
        let i = self.notes.iter().position(|n| n.id == id)?;
        let n = &self.notes[i];
        let has = if action == "default" {
            n.default
        } else {
            n.actions.iter().any(|a| a.0 == action)
        };
        let to = if has { n.sender.clone() } else { String::new() };
        let over = if n.resident && has {
            None
        } else {
            self.lose(i, 2)
        };
        Some((to, over))
    }

    /// A program has ended: nobody would hear its buttons.
    pub fn gone(&mut self, sender: &str) -> bool {
        let mut any = false;
        for n in self.notes.iter_mut().filter(|n| n.sender == sender) {
            n.sender.clear();
            n.actions.clear();
            n.default = false;
            any = true;
        }
        any
    }

    /// Its time is up: the program is told, and what it said stays in the list, as the person may not have
    /// looked. What was only for the moment goes.
    pub fn expire(&mut self, now: i64) -> Vec<Closed> {
        let mut over = Vec::new();
        for i in (0..self.notes.len()).rev() {
            let n = &mut self.notes[i];
            if n.ends.is_none_or(|e| e > now) {
                continue;
            }
            if n.transient {
                over.extend(self.lose(i, 1));
                continue;
            }
            n.ends = None;
            n.card = false;
            n.default = false;
            n.actions.clear();
            if !n.sender.is_empty() {
                over.push(Closed {
                    id: n.id,
                    sender: std::mem::take(&mut n.sender),
                    why: 1,
                });
            }
        }
        over.extend(self.trim(now));
        over
    }

    fn trim(&mut self, now: i64) -> Vec<Closed> {
        let mut over = Vec::new();
        let mut each: HashMap<String, usize> = HashMap::new();
        let mut all = 0;
        for i in (0..self.notes.len()).rev() {
            let n = &self.notes[i];
            let of = each.entry(n.key.clone()).or_default();
            *of += 1;
            all += 1;
            // What a source still has is its to end
            if !n.sourced && (*of > MOST_APP || all > MOST || n.at + AGE <= now) {
                over.extend(self.lose(i, 4));
            }
        }
        over
    }

    /// When something here is next due.
    pub fn due(&self) -> Option<i64> {
        let old = |n: &Note| (!n.sourced).then_some(n.at + AGE);
        self.notes
            .iter()
            .flat_map(|n| [n.ends, old(n)])
            .flatten()
            .min()
    }

    /// Everything the shell may show. The lock screen has a part of its own, so that it can't show too much.
    pub fn state(&self, zone: &Zone, now: i64, reachable: bool) -> Value {
        let s = &self.settings;
        let mut seen: Vec<&Note> = self
            .notes
            .iter()
            .filter(|n| !n.away && self.how(&n.key) != How::Off)
            .collect();
        seen.sort_by_key(|n| std::cmp::Reverse((n.at, n.seq)));
        let mut groups: Vec<(&str, Vec<&Note>)> = Vec::new();
        for n in &seen {
            match groups.iter_mut().find(|g| g.0 == n.key) {
                Some(g) => g.1.push(n),
                None => groups.push((&n.key, vec![n])),
            }
        }
        let glyph = |n: &Note| {
            if n.own {
                own(&n.key).map_or("bell", |o| o.2)
            } else {
                ""
            }
        };
        let note = |n: &Note| {
            json!({"id": n.id, "key": n.key, "name": n.name, "icon": n.icon, "glyph": glyph(n), "own": n.own,
                "title": n.title, "body": n.body, "count": n.count, "at": n.at, "seq": n.seq, "urgency": n.urgency,
                "picture": n.picture, "opens": n.opens, "card": n.card, "feel": n.feel, "family": n.family,
                "actions": n.actions.iter().map(|a| json!({"id": a.0, "name": a.1})).collect::<Vec<_>>()})
        };
        let rows: Vec<Value> = match s.lock {
            Lock::None => vec![],
            Lock::Names => groups
                .iter()
                .map(|(_, g)| {
                    let n: u32 = g.iter().map(|n| n.count).fold(0, u32::saturating_add);
                    let (one, many) = own(&g[0].key).filter(|_| g[0].own).map_or(("notification", "notifications"), |o| (o.3, o.4));
                    json!({"id": g[0].id, "key": g[0].key, "name": g[0].name, "icon": g[0].icon, "glyph": glyph(g[0]),
                        "title": g[0].name, "line": format!("{n} {}", if n == 1 { one } else { many })})
                })
                .collect(),
            Lock::All => seen
                .iter()
                .map(|n| {
                    let in_title = n.code && holds_code(&n.title, "");
                    json!({"id": n.id, "key": n.key, "name": n.name, "icon": n.icon, "glyph": glyph(n),
                        "title": if in_title { &n.name } else { &n.title },
                        "line": if n.code { "A code. Unlock to see it" } else { n.body.as_str() }})
                })
                .collect(),
        };
        let more = rows.len().saturating_sub(LOCK);
        let secs = now.div_euclid(1000);
        let mut apps: Vec<Value> = OWN
            .iter()
            .map(|o| json!({"key": o.0, "name": o.1, "icon": "", "glyph": o.2, "how": self.how(o.0)}))
            .collect();
        let mut others: Vec<_> = s.apps.iter().filter(|(k, _)| own(k).is_none()).collect();
        others.sort_by_key(|(_, k)| k.name.to_lowercase());
        apps.extend(others.iter().map(|(key, k)| {
            json!({"key": key, "name": k.name, "icon": k.icon, "glyph": "", "how": k.how})
        }));
        json!({
            "apps_heard": reachable,
            "seq": self.seq,
            "quiet": {"on": s.quiet.on(zone, secs), "hours": s.quiet.hours, "from": shown(s.quiet.from), "to": shown(s.quiet.to)},
            "groups": groups.iter().map(|(key, g)| json!({"key": key, "name": g[0].name, "icon": g[0].icon, "glyph": glyph(g[0]),
                "notes": g.iter().map(|n| note(n)).collect::<Vec<_>>()})).collect::<Vec<_>>(),
            "lock": {"how": s.lock, "rows": rows.into_iter().take(LOCK).collect::<Vec<_>>(), "more": more},
            "apps": apps,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(key: &str) -> App {
        App {
            key: key.into(),
            name: key.to_uppercase(),
            icon: String::new(),
        }
    }
    fn new(key: &str, title: &str) -> New {
        New {
            app: app(key),
            title: title.into(),
            sender: format!(":{key}"),
            ..New::default()
        }
    }
    fn text(tag: &str, stamp: &str, body: &str) -> Item {
        Item {
            tag: tag.into(),
            stamp: stamp.into(),
            title: "Sam".into(),
            body: body.into(),
            ..Item::default()
        }
    }
    const NOW: i64 = 1_800_000_000_000;
    fn see(l: &List) -> Value {
        l.state(&Zone::utc(), NOW, true)
    }

    #[test]
    fn replacing_and_taking_back() {
        let mut l = List::default();
        let a = l.arrive(new("a", "one"), true, NOW).0;
        assert!(a.sound && a.id == 1);
        let mut again = new("a", "two");
        again.replaces = a.id;
        let b = l.arrive(again.clone(), true, NOW + 1000).0;
        assert!(
            b.id == a.id && !b.sound,
            "the same one, and not heard again"
        );
        assert!(l.notes.len() == 1 && l.notes[0].card && !l.notes[0].feel);
        again.app = app("b");
        assert_ne!(
            l.arrive(again, true, NOW).0.id,
            a.id,
            "another app's is left alone"
        );
        assert!(l.take_back(a.id, "b").is_none());
        assert_eq!(l.take_back(a.id, "a").unwrap().why, 3);
        l.own("messages", vec![text("t", "1", "hi")], true, true, NOW);
        let id = l.notes.last().unwrap().id;
        assert!(
            l.take_back(id, "messages").is_none(),
            "the phone's own stay"
        );
    }

    #[test]
    fn what_a_source_has() {
        let mut l = List::default();
        l.own("messages", vec![text("t", "1", "hi")], false, true, NOW);
        assert!(!l.notes[0].card, "it was there before");
        l.own("messages", vec![text("t", "2", "ho")], true, true, NOW);
        assert!(l.notes.len() == 1 && l.notes[0].card);
        let (id, seq) = (l.notes[0].id, l.seq);
        assert!(l.away(id).is_none());
        l.own("messages", vec![text("t", "2", "ho")], true, true, NOW);
        assert!(
            l.seq == seq && see(&l)["groups"] == json!([]),
            "put away stays away"
        );
        l.own("messages", vec![text("t", "3", "new")], true, true, NOW);
        assert_eq!(see(&l)["groups"][0]["notes"][0]["body"], "new");
        l.own("messages", vec![], true, true, NOW);
        assert!(l.notes.is_empty());
        assert!(!l.own("firefox", vec![text("t", "1", "x")], true, true, NOW));
        l.add("files", 1, true, NOW);
        l.add("files", 2, true, NOW);
        assert_eq!(l.notes[0].title, "3 files have arrived");
        l.own("files", vec![], true, true, NOW);
        assert_eq!(l.notes.len(), 1);
    }

    #[test]
    fn quiet_off_and_floods() {
        let mut l = List::default();
        assert!(!l.arrive(new("a", "x"), false, NOW).0.sound && !l.notes[0].card);
        l.settings.apps.get_mut("a").unwrap().how = How::Quiet;
        assert!(!l.arrive(new("a", "y"), true, NOW).0.sound);
        assert_eq!(see(&l)["groups"][0]["notes"].as_array().unwrap().len(), 2);
        l.settings.apps.get_mut("a").unwrap().how = How::Off;
        let r = l.arrive(new("a", "z"), true, NOW).0;
        assert!(r.over.len() == 1 && l.notes.len() == 2 && see(&l)["groups"] == json!([]));
        for n in 0..50 {
            let r = l.arrive(new("b", &n.to_string()), true, NOW + n).0;
            assert_eq!(r.sound, n < 5, "{n}");
        }
        assert_eq!(l.notes.iter().filter(|n| n.key == "b").count(), MOST_APP);
        for n in 0..200 {
            l.arrive(new(&format!("k{n}"), "x"), true, NOW);
        }
        assert!(l.notes.len() == MOST && l.settings.apps.len() <= 100);
        assert_eq!(l.settings.apps["a"].how, How::Off, "what was set stays");
    }

    #[test]
    fn times() {
        let mut l = List::default();
        let mut n = new("a", "x");
        n.timeout = 5000;
        n.actions = vec![("go".into(), "Go".into())];
        l.arrive(n.clone(), true, NOW);
        n.transient = true;
        n.app = app("b");
        l.arrive(n, true, NOW);
        assert_eq!(l.due(), Some(NOW + 5000));
        assert!(l.expire(NOW + 4999).is_empty());
        let over = l.expire(NOW + 5000);
        assert!(over.len() == 2 && over.iter().all(|c| c.why == 1));
        assert!(l.notes.len() == 1 && l.notes[0].actions.is_empty() && l.notes[0].key == "a");
        assert_eq!(l.due(), Some(NOW + AGE));
        l.expire(NOW + AGE);
        assert!(l.notes.is_empty());
    }

    #[test]
    fn buttons() {
        let mut l = List::default();
        let mut n = new("a", "x");
        n.actions = ["default", "b", "c", "d", "e"]
            .map(|a| (a.into(), a.into()))
            .into();
        let id = l.arrive(n.clone(), true, NOW).0.id;
        assert_eq!(l.notes[0].actions.len(), 3);
        let (to, over) = l.act(id, "nothing").unwrap();
        assert!(
            to.is_empty() && over.is_some(),
            "a button it doesn't have is not passed on"
        );
        n.resident = true;
        let id = l.arrive(n, true, NOW).0.id;
        let (to, over) = l.act(id, "b").unwrap();
        assert!(to == ":a" && over.is_none() && l.notes.len() == 1);
        assert!(l.gone(":a") && l.act(id, "b").unwrap().0.is_empty());
    }

    #[test]
    fn what_the_lock_screen_gets() {
        let mut l = List::default();
        l.own(
            "messages",
            vec![
                text("t", "1", "Dinner?"),
                text("u", "1", "Your code is 482913"),
            ],
            true,
            true,
            NOW,
        );
        let mut mail = new("mail", "482913 is your login code");
        mail.body = "secret".into();
        l.arrive(mail, true, NOW);
        let lock = |l: &List| see(l)["lock"]["rows"].clone();
        let names = lock(&l).to_string();
        assert!(names.contains("2 messages") && names.contains("1 notification"));
        for private in ["Sam", "Dinner", "482913", "secret", "login"] {
            assert!(!names.contains(private), "{private}");
        }
        l.settings.lock = Lock::All;
        let all = lock(&l).to_string();
        assert!(all.contains("Dinner?") && all.contains("Sam") && all.contains("Unlock to see it"));
        assert!(!all.contains("482913") && !all.contains("secret"));
        l.settings.lock = Lock::None;
        assert_eq!(lock(&l), json!([]));
    }

    #[test]
    fn what_is_kept() {
        let mut l = List::default();
        let mut n = new("a", "x");
        n.actions = vec![("go".into(), "Go".into())];
        l.arrive(n, true, NOW);
        let back: List = serde_json::from_str(&serde_json::to_string(&l).unwrap()).unwrap();
        let n = &back.notes[0];
        assert!(n.title == "x" && n.actions.is_empty() && n.sender.is_empty() && !n.card);
        assert_eq!((back.last, back.seq), (1, 1));
    }
}
