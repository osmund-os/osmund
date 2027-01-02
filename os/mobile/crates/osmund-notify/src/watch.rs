//! Stays running with the shell: is the phone's notification service, and keeps `notifications.json` true.
//! It sleeps until an app, the shell or a clock wants something.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::env;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::parent_id;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use osmund_clock::zone::{local_name, Zone};
use rustix::process::{set_parent_process_death_signal, Signal};
use serde_json::{json, Value};

use crate::bus::{self, Kind, Message, Mouth, DAEMON, V};
use crate::list::{Closed, How, Item, List, Lock, New};
use crate::picture::{keep_file, keep_points, Points};
use crate::places::{replace, Places};
use crate::quiet::minutes;
use crate::tone::Tone;
use crate::who::{self, Family};
use crate::words::{line, name, plain, BODY, LABEL, TITLE};
use crate::{said, Problem, Result};

pub const NAME: &str = "org.freedesktop.Notifications";
pub const PATH: &str = "/org/freedesktop/Notifications";
const DAEMON_PATH: &str = "/org/freedesktop/DBus";
const REFUSED: &str = "org.freedesktop.DBus.Error.InvalidArgs";
const ABOUT: &str = r#"<!DOCTYPE node PUBLIC "-//freedesktop//DTD D-BUS Object Introspection 1.0//EN" "http://www.freedesktop.org/standards/dbus/1.0/introspect.dtd">
<node><interface name="org.freedesktop.Notifications">
<method name="Notify"><arg type="s" direction="in"/><arg type="u" direction="in"/><arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="as" direction="in"/><arg type="a{sv}" direction="in"/><arg type="i" direction="in"/><arg type="u" direction="out"/></method>
<method name="CloseNotification"><arg type="u" direction="in"/></method>
<method name="GetCapabilities"><arg type="as" direction="out"/></method>
<method name="GetServerInformation"><arg type="s" direction="out"/><arg type="s" direction="out"/><arg type="s" direction="out"/><arg type="s" direction="out"/></method>
<signal name="NotificationClosed"><arg type="u"/><arg type="u"/></signal>
<signal name="ActionInvoked"><arg type="u"/><arg type="s"/></signal>
</interface></node>"#;

enum Event {
    Bus(Message),
    /// The session's bus has ended, and every app with it
    BusGone,
    Ask(Value, UnixStream),
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

struct Watch {
    places: Places,
    list: List,
    zone: Zone,
    mouth: Option<Mouth>,
    /// Calls that wait until the daemon has said which process they are from
    asked: HashMap<u32, Message>,
    /// Programs whose end we want to hear of
    followed: BTreeSet<String>,
    families: VecDeque<(String, Family)>,
    tone: Tone,
    sounded: Option<Instant>,
    /// What is over, but is said after the answer to the call that ended it
    late: Vec<Closed>,
    said: String,
    kept: String,
    set: String,
    pictures: BTreeSet<String>,
}

pub fn run(places: Places) -> Result<()> {
    let broken = |_| Problem("The phone's storage can't be used. It may be full".into());
    // It ends with the shell. If that went while this began, it has ended already
    let _ = set_parent_process_death_signal(Some(Signal::TERM));
    if parent_id() == 1 {
        return Ok(());
    }
    places.make().map_err(broken)?;
    let lock = File::create(places.runtime.join("notify.lock")).map_err(broken)?;
    let began = Instant::now();
    while lock.try_lock().is_err() {
        // The last shell's may need a moment to go
        if began.elapsed() > Duration::from_secs(4) {
            return said("Something else is already watching");
        }
        thread::sleep(Duration::from_millis(50));
    }
    let _ = fs::remove_file(places.socket());
    let door = UnixListener::bind(places.socket()).map_err(broken)?;
    let (send, events) = channel();
    let mouth = match apps(&send) {
        Ok(m) => Some(m),
        Err(e) => {
            println!("notify: only the phone's own notifications: {e}");
            None
        }
    };
    listen(door, send);
    let mut w = Watch {
        list: load(&places),
        zone: Zone::load(&local_name()).unwrap_or_else(Zone::utc),
        mouth,
        asked: HashMap::new(),
        followed: BTreeSet::new(),
        families: VecDeque::new(),
        tone: Tone::new(&places.runtime, &places.volume),
        sounded: None,
        late: Vec::new(),
        said: String::new(),
        kept: String::new(),
        set: String::new(),
        pictures: BTreeSet::from([String::new()]),
        places,
    };
    w.set = w.settings();
    w.tell()?;
    println!("notify: ready");
    w.go(&events)
}

fn load(places: &Places) -> List {
    let read = |p| fs::read(p).ok();
    let mut list: List = read(places.list())
        .and_then(|t| serde_json::from_slice(&t).ok())
        .unwrap_or_default();
    list.settings = read(places.settings.clone())
        .and_then(|t| serde_json::from_slice(&t).ok())
        .unwrap_or_default();
    list
}

/// Takes the name apps send to, and starts to listen.
fn apps(send: &Sender<Event>) -> Result<Mouth> {
    let address = env::var("DBUS_SESSION_BUS_ADDRESS").unwrap_or_default();
    let (mut ears, mut mouth) = bus::open(&address)?;
    // 4: don't wait in line behind another service
    let args = [V::Str(NAME.into()), V::U32(4)];
    let n = mouth.ask(DAEMON, DAEMON_PATH, DAEMON, "RequestName", "su", &args)?;
    if ears.answer(n)?.first().and_then(V::int) != Some(1) {
        return said("another program takes the apps' notifications");
    }
    ears.patient();
    let send = send.clone();
    thread::spawn(move || {
        while let Ok(m) = ears.hear() {
            if send.send(Event::Bus(m)).is_err() {
                return;
            }
        }
        let _ = send.send(Event::BusGone);
    });
    Ok(mouth)
}

/// The shell's requests, one line of JSON each. The folder is the owner's alone.
fn listen(door: UnixListener, send: Sender<Event>) {
    thread::spawn(move || {
        for s in door.incoming().flatten() {
            let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
            let _ = s.set_write_timeout(Some(Duration::from_secs(2)));
            let mut text = String::new();
            let Ok(r) = s.try_clone() else { continue };
            if BufReader::new(r.take(1_000_000))
                .read_line(&mut text)
                .is_err()
            {
                continue;
            }
            let q = serde_json::from_str(&text).unwrap_or(Value::Null);
            if send.send(Event::Ask(q, s)).is_err() {
                return;
            }
        }
    });
}

/// Passes one request to the service that is running.
pub fn ask(places: &Places, q: &str) -> Result<Value> {
    let none = |_| Problem("Notifications are not running".into());
    let mut s = UnixStream::connect(places.socket()).map_err(none)?;
    s.set_read_timeout(Some(Duration::from_secs(5)))
        .map_err(none)?;
    s.write_all(q.trim().as_bytes())
        .and_then(|()| s.write_all(b"\n"))
        .map_err(none)?;
    let mut text = String::new();
    s.read_to_string(&mut text).map_err(none)?;
    serde_json::from_str(&text).map_err(|_| Problem("Notifications did not answer".into()))
}

impl Watch {
    fn go(&mut self, events: &Receiver<Event>) -> Result<()> {
        loop {
            let first = match self.wait() {
                None => events.recv().map_err(|_| RecvTimeoutError::Disconnected),
                Some(t) => events.recv_timeout(t),
            };
            let mut answers = Vec::new();
            let mut next = match first {
                Ok(e) => Some(e),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
            };
            // Many at once are one change for the shell
            let mut many = 0;
            while let Some(e) = next {
                match e {
                    Event::Bus(m) => self.heard(m)?,
                    Event::BusGone => return Ok(()),
                    Event::Ask(q, s) => answers.push((self.asked_for(&q), s)),
                }
                many += 1;
                next = if many < 100 {
                    events.try_recv().ok()
                } else {
                    None
                };
            }
            let over = self.list.expire(now());
            self.over(over)?;
            self.tone.tidy();
            self.tell()?;
            for (a, mut s) in answers {
                let a = match a {
                    Ok(mut v) => {
                        v["ok"] = json!(true);
                        v
                    }
                    Err(e) => json!({"ok": false, "error": e.to_string()}),
                };
                let _ = writeln!(s, "{a}");
            }
        }
    }

    /// Until something is due. None: until somebody comes.
    fn wait(&mut self) -> Option<Duration> {
        let n = now();
        let turn = self.list.settings.quiet.next(&self.zone, n / 1000);
        let due = [self.list.due(), turn.map(|t| t * 1000)]
            .into_iter()
            .flatten()
            .min()
            .map(|t| Duration::from_millis((t - n).max(0) as u64 + 5));
        // A player that is done is cleared away
        let tidy = self.tone.tidy().then_some(Duration::from_millis(700));
        [due, tidy].into_iter().flatten().min()
    }

    fn disturb(&self) -> bool {
        !self.list.settings.quiet.on(&self.zone, now() / 1000)
    }

    // ---- Apps

    fn heard(&mut self, m: Message) -> Result<()> {
        match m.kind {
            Kind::Answer | Kind::Error => {
                if let Some(call) = self.asked.remove(&m.to) {
                    let pid = m
                        .body
                        .filter(|_| m.kind == Kind::Answer)
                        .and_then(|b| b.first().and_then(V::int));
                    let family = pid.map_or_else(Vec::new, |p| who::family(p as u32));
                    self.families.push_back((call.sender.clone(), family));
                    if self.families.len() > 32 {
                        self.families.pop_front();
                    }
                    self.called(&call)?;
                }
                Ok(())
            }
            Kind::Signal => {
                if m.sender == DAEMON && m.what == "NameOwnerChanged" {
                    let b = m.body.unwrap_or_default();
                    if let (Some(who), Some("")) = (b.first(), b.get(2).map(V::str)) {
                        self.left(who.str())?;
                    }
                }
                Ok(())
            }
            Kind::Call => {
                let known = self.families.iter().any(|f| f.0 == m.sender);
                if known || !matches!(m.what.as_str(), "Notify" | "CloseNotification") {
                    return self.called(&m);
                }
                let args = [V::Str(m.sender.clone())];
                let what = "GetConnectionUnixProcessID";
                if let Some(mouth) = &mut self.mouth {
                    let n = mouth.ask(DAEMON, DAEMON_PATH, DAEMON, what, "s", &args)?;
                    if self.asked.len() < 500 {
                        self.asked.insert(n, m);
                    }
                }
                Ok(())
            }
        }
    }

    fn rule(who: &str) -> [V; 1] {
        [V::Str(format!("type='signal',sender='{DAEMON}',interface='{DAEMON}',member='NameOwnerChanged',arg0='{who}'"))]
    }

    /// Asks to be told when this program ends.
    fn follow(&mut self, who: &str) -> Result<()> {
        if self.followed.insert(who.into()) {
            if let Some(m) = &mut self.mouth {
                m.ask(
                    DAEMON,
                    DAEMON_PATH,
                    DAEMON,
                    "AddMatch",
                    "s",
                    &Self::rule(who),
                )?;
            }
        }
        Ok(())
    }

    fn left(&mut self, who: &str) -> Result<()> {
        self.list.gone(who);
        self.families.retain(|f| f.0 != who);
        if self.followed.remove(who) {
            if let Some(m) = &mut self.mouth {
                let rule = Self::rule(who);
                m.ask(DAEMON, DAEMON_PATH, DAEMON, "RemoveMatch", "s", &rule)?;
            }
        }
        Ok(())
    }

    fn called(&mut self, m: &Message) -> Result<()> {
        let s = |t: &str| V::Str(t.into());
        let answer: (&str, Vec<V>) = match (m.face.as_str(), m.what.as_str()) {
            ("org.freedesktop.DBus.Peer", "Ping") => ("", vec![]),
            ("org.freedesktop.DBus.Introspectable", "Introspect") => ("s", vec![s(ABOUT)]),
            ("" | NAME, "GetServerInformation") => (
                "ssss",
                vec![
                    s("OSmund Mobile"),
                    s("OSmund"),
                    s(env!("CARGO_PKG_VERSION")),
                    s("1.2"),
                ],
            ),
            // No markup: what comes is shown as it is
            ("" | NAME, "GetCapabilities") => (
                "as",
                vec![V::List(
                    ["body", "actions", "persistence", "icon-static"]
                        .map(s)
                        .into(),
                )],
            ),
            ("" | NAME, "CloseNotification") => {
                let id = m.body.as_ref().and_then(|b| b.first()).and_then(V::int);
                let key = self.key_of(m);
                let over = self.list.take_back(id.unwrap_or(0) as u32, &key);
                self.over(over)?;
                ("", vec![])
            }
            ("" | NAME, "Notify") => match self.notify(m)? {
                Some(id) => ("u", vec![V::U32(id)]),
                None => return self.refuse(m, REFUSED, "That is not a notification"),
            },
            _ => {
                let e = "org.freedesktop.DBus.Error.UnknownMethod";
                return self.refuse(m, e, "There is no such thing here");
            }
        };
        if let (true, Some(mouth)) = (m.wants_answer, &mut self.mouth) {
            mouth.reply(m, answer.0, &answer.1)?;
        }
        // Said after the program knows its number
        if m.what == "Notify" {
            let waiting = std::mem::take(&mut self.late);
            self.over(waiting)?;
        }
        Ok(())
    }

    fn refuse(&mut self, m: &Message, error: &str, why: &str) -> Result<()> {
        if let (true, Some(mouth)) = (m.wants_answer, &mut self.mouth) {
            mouth.refuse(m, error, why)?;
        }
        Ok(())
    }

    fn family(&self, sender: &str) -> Family {
        self.families
            .iter()
            .find(|f| f.0 == sender)
            .map_or_else(Vec::new, |f| f.1.clone())
    }

    /// The app that a program taking one back belongs to: the one that this program, or one in the same
    /// window, sent it for.
    fn key_of(&self, m: &Message) -> String {
        let id = m.body.as_ref().and_then(|b| b.first()).and_then(V::int);
        let family = self.family(&m.sender);
        self.list
            .notes
            .iter()
            .find(|n| Some(i64::from(n.id)) == id)
            .filter(|n| {
                n.sender == m.sender || family.iter().take(3).any(|p| n.family.contains(&p.0))
            })
            .map_or_else(String::new, |n| n.key.clone())
    }

    fn notify(&mut self, m: &Message) -> Result<Option<u32>> {
        let Some([called, replaces, icon, title, body, actions, hints, timeout]) =
            m.body.as_deref().filter(|_| m.sig == "susssasa{sv}i")
        else {
            return Ok(None);
        };
        let hint = |n| hints.at(n);
        let word = |n| hint(n).map_or("", V::str);
        let family = self.family(&m.sender);
        let mut app = who::find(word("desktop-entry"), called.str(), &family);
        if app.icon.is_empty() {
            app.icon = name(icon.str()).unwrap_or("").into();
        }
        let mut title = line(title.str(), TITLE);
        let mut body = plain(body.str(), BODY, 8);
        // What foot says when a program in it rings the bell
        if title == "Bell" && body == "Bell in terminal" {
            title.clear();
            body = "It is waiting for you".into();
        }
        if title.is_empty() {
            title.clone_from(&app.name);
        }
        let new = New {
            title,
            body,
            replaces: replaces.int().unwrap_or(0) as u32,
            urgency: hint("urgency").and_then(V::int).unwrap_or(1).clamp(0, 2) as u8,
            actions: actions
                .list()
                .as_chunks::<2>()
                .0
                .iter()
                .take(12)
                .filter(|[id, _]| id.str().len() <= 200)
                .map(|[id, label]| (id.str().into(), line(label.str(), LABEL)))
                .collect(),
            timeout: timeout.int().unwrap_or(-1),
            resident: hint("resident").is_some_and(V::is),
            transient: hint("transient").is_some_and(V::is),
            silent: hint("suppress-sound").is_some_and(V::is),
            sender: m.sender.clone(),
            family: family.iter().map(|p| p.0).collect(),
            app,
        };
        let (got, _) = self.list.arrive(new, self.disturb(), now());
        // Kept even if the sound can't be played
        if let Some(i) = self.list.notes.iter().position(|n| n.id == got.id) {
            let file = format!("{}-{}.png", got.id, self.list.notes[i].seq);
            let to = self.places.pictures().join(&file);
            let sent = ["image-data", "image_data"]
                .into_iter()
                .find_map(hint)
                .or_else(|| hint("icon_data"))
                .and_then(points)
                .is_some_and(|p| keep_points(&p, &to));
            let named = [word("image-path"), word("image_path"), icon.str()];
            if sent || named.iter().any(|n| keep_file(n, &to)) {
                self.list.notes[i].picture = to.to_string_lossy().into();
            }
            self.follow(&m.sender)?;
        }
        if got.sound {
            self.sound();
        }
        self.late = got.over;
        Ok(Some(got.id))
    }

    /// Never in a call, and never one on top of another.
    fn sound(&mut self) {
        let recent = self
            .sounded
            .is_some_and(|t| t.elapsed() < Duration::from_secs(3));
        let phone = fs::read(self.places.runtime.join("telephony.json")).unwrap_or_default();
        let phone: Value = serde_json::from_slice(&phone).unwrap_or_default();
        if !recent && phone["call"].is_null() && self.tone.play() {
            self.sounded = Some(Instant::now());
        }
    }

    /// Tells programs that their notifications are over.
    fn over(&mut self, over: impl IntoIterator<Item = Closed>) -> Result<()> {
        for c in over {
            if let Some(m) = &mut self.mouth {
                let args = [V::U32(c.id), V::U32(c.why)];
                m.signal(&c.sender, PATH, NAME, "NotificationClosed", "uu", &args)?;
            }
        }
        Ok(())
    }

    // ---- The shell

    fn asked_for(&mut self, q: &Value) -> Result<Value> {
        let word = |n: &str| q[n].as_str().unwrap_or("");
        let id = q["id"].as_u64().unwrap_or(0) as u32;
        let disturb = self.disturb();
        let unknown = || said("That is not one of the phone's own");
        match word("cmd") {
            "status" => {
                return Ok(self.list.state(&self.zone, now(), self.mouth.is_some()));
            }
            // The screen is lit again: what came due while the phone slept is looked at by the loop
            "look" => self.zone = Zone::load(&local_name()).unwrap_or_else(Zone::utc),
            "own" => {
                let Ok(items) = serde_json::from_value::<Vec<Item>>(q["items"].clone()) else {
                    return said("That can't be read");
                };
                let items = items
                    .into_iter()
                    .map(|i| Item {
                        title: line(&i.title, TITLE),
                        body: plain(&i.body, BODY, 8),
                        ..i
                    })
                    .collect();
                let fresh = q["fresh"] != false;
                if !self.list.own(word("app"), items, fresh, disturb, now()) {
                    return unknown();
                }
            }
            "add" => {
                let n = q["n"].as_u64().unwrap_or(0).min(10_000) as u32;
                if n > 0 && !self.list.add(word("app"), n, disturb, now()) {
                    return unknown();
                }
            }
            "away" => {
                let over = self.list.away(id);
                self.over(over)?;
            }
            "clear" => {
                let over = self.list.clear(q["app"].as_str());
                self.over(over)?;
            }
            "act" => {
                if q["unlocked"] != true {
                    return said("Unlock the phone first");
                }
                let action = word("action");
                let Some((to, over)) = self.list.act(id, action) else {
                    return said("That notification is gone");
                };
                if let (false, Some(m)) = (to.is_empty(), &mut self.mouth) {
                    let args = [V::U32(id), V::Str(action.into())];
                    m.signal(&to, PATH, NAME, "ActionInvoked", "us", &args)?;
                }
                self.over(over)?;
            }
            "set" => self.choose(word("name"), &q["value"], word("app"))?,
            _ => return said("That is not something notifications do"),
        }
        Ok(json!({}))
    }

    fn choose(&mut self, what: &str, value: &Value, app: &str) -> Result<()> {
        let s = &mut self.list.settings;
        let bad = || said("That can't be chosen");
        match (what, value) {
            ("quiet", Value::Bool(on)) => s.quiet.flipped = Some((*on, now() / 1000)),
            ("hours", Value::Bool(on)) => {
                s.quiet.hours = *on;
                // The hours count from now on, whatever was flipped before
                s.quiet.flipped = None;
            }
            ("from" | "to", Value::String(t)) => {
                let Some(m) = minutes(t) else { return bad() };
                *(if what == "from" {
                    &mut s.quiet.from
                } else {
                    &mut s.quiet.to
                }) = m;
            }
            ("lock", v) => match serde_json::from_value::<Lock>(v.clone()) {
                Ok(l) => s.lock = l,
                Err(_) => return bad(),
            },
            ("app", v) => {
                let Ok(how) = serde_json::from_value::<How>(v.clone()) else {
                    return bad();
                };
                if let Some(o) = who::OWN.iter().find(|o| o.0 == app) {
                    let fresh = crate::list::Known {
                        name: o.1.into(),
                        icon: String::new(),
                        how,
                    };
                    s.apps.insert(app.into(), fresh);
                } else if let Some(k) = s.apps.get_mut(app) {
                    k.how = how;
                    if how == How::Off {
                        let over = self.list.clear(Some(app));
                        self.over(over)?;
                    }
                } else {
                    return bad();
                }
            }
            _ => return bad(),
        }
        Ok(())
    }

    // ---- Files

    fn settings(&self) -> String {
        serde_json::to_string(&self.list.settings).unwrap_or_default()
    }

    /// Writes what changed, and nothing else.
    fn tell(&mut self) -> Result<()> {
        let full = |_| Problem("A file can't be written. The phone's storage may be full".into());
        let state = self
            .list
            .state(&self.zone, now(), self.mouth.is_some())
            .to_string();
        if state != self.said {
            replace(&self.places.state(), &state).map_err(full)?;
            self.said = state;
        }
        // Without these two everything still works until the next start
        let kept = serde_json::to_string(&self.list).unwrap_or_default();
        if kept != self.kept && replace(&self.places.list(), &kept).is_ok() {
            self.kept = kept;
        }
        let set = self.settings();
        if set != self.set && replace(&self.places.settings, &set).is_ok() {
            self.set = set;
        }
        let quiet = self.places.texts_quiet();
        if self.disturb() && self.list.how("messages") == How::On {
            let _ = fs::remove_file(&quiet);
        } else if !quiet.exists() {
            let _ = fs::write(&quiet, "");
        }
        let pictures: BTreeSet<String> = self
            .list
            .notes
            .iter()
            .filter(|n| !n.picture.is_empty())
            .map(|n| n.picture.clone())
            .collect();
        if pictures != self.pictures {
            for f in fs::read_dir(self.places.pictures())
                .into_iter()
                .flatten()
                .flatten()
            {
                if !pictures.contains(f.path().to_string_lossy().as_ref()) {
                    let _ = fs::remove_file(f.path());
                }
            }
            self.pictures = pictures;
        }
        Ok(())
    }
}

/// `(iiibiiay)`, as apps send a picture.
fn points(v: &V) -> Option<Points<'_>> {
    let [w, h, stride, alpha, bits, channels, data] = v.list() else {
        return None;
    };
    let n = |v: &V| v.int().and_then(|n| i32::try_from(n).ok());
    Some(Points {
        width: n(w)?,
        height: n(h)?,
        stride: n(stride)?,
        alpha: alpha.is(),
        bits: n(bits)?,
        channels: n(channels)?,
        data: data.bytes(),
    })
}
