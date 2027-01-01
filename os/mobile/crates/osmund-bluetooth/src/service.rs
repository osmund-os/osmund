//! Stays running beside the shell: the agent that `BlueZ` asks, and `bluetooth.json` for the shell to read.
//!
//! One thread waits for everything at once, so that nothing wakes the phone in between. What takes long (pairing,
//! connecting) is asked of `BlueZ` without waiting, and the answer finds its way back by its number.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::fd::OwnedFd;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::parent_id;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use osmund_bus::{Bus, Caller, Kind, Msg, DBUS, PROPERTIES, V};
use rustix::event::{poll, PollFd, PollFlags, Timespec};
use rustix::fs::inotify;
use rustix::process::{pidfd_open, Pid, PidfdFlags};
use serde_json::{json, Value};

use crate::book::{Book, Device, ADAPTER, DEVICE};
use crate::buttons::{players, Buttons, Press};
use crate::hands_free::{self, Act, Calls, Talk};
use crate::store::{peek, replace, Chosen, Places};
use crate::{names, said, sound, Result};

const BLUEZ: &str = "org.bluez";
const ROOT: &str = "/org/bluez";
const AGENT: &str = "/uk/osmund/bluetooth/agent";
const HANDS_FREE: &str = "/uk/osmund/bluetooth/handsfree";
const OBJECTS: &str = "org.freedesktop.DBus.ObjectManager";
const REJECTED: &str = "org.bluez.Error.Rejected";
/// `BlueZ` gives up on a question after a minute
const PATIENCE: Duration = Duration::from_secs(55);
/// How long the phone stays to be found if this program should end without tidying up, in seconds. While the page is
/// open it is said again
const FOUND_FOR: u32 = 180;
const AGAIN: Duration = Duration::from_secs(4);

/// What was asked of `BlueZ`, to know what an answer is about.
enum Job {
    Quiet,
    Objects,
    Power(bool),
    Search,
    Name,
    Pair(String),
    Connect(String, bool),
    Disconnect(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Doing {
    Pairing,
    Connecting,
    Disconnecting,
}

impl Doing {
    fn word(self) -> &'static str {
        match self {
            Self::Pairing => "pairing",
            Self::Connecting => "connecting",
            Self::Disconnecting => "disconnecting",
        }
    }
}

/// What the person at the phone is asked. There is one at a time.
struct Question {
    id: u64,
    /// pair, confirm, allow, pin, passkey or show
    kind: &'static str,
    path: String,
    code: String,
    /// How much of a shown code has been typed on the other side
    typed: u32,
    /// `BlueZ` waits for this. Without it the question is our own, or only shows something
    caller: Option<Caller>,
    /// It wasn't this phone that began
    theirs: bool,
    until: Instant,
}

/// A headset that talks about calls.
struct Link {
    path: String,
    file: File,
    talk: Talk,
}

struct Service {
    p: Places,
    chosen: Chosen,
    bus: Option<Bus>,
    /// When to try the system's bus again
    retry: Option<Instant>,
    /// The name of `BlueZ`'s own connection, so that nobody else can ask in its place
    bluez: String,
    book: Book,
    /// The page is open on an unlocked phone whose screen is on
    page: bool,
    searching: bool,
    jobs: HashMap<u32, Job>,
    doing: HashMap<String, Doing>,
    question: Option<Question>,
    count: u64,
    note: String,
    note_id: u64,
    /// What was last asked for, and when: not again at once
    tried: HashMap<&'static str, (bool, Instant)>,
    /// Said yes to, and trusted once they are paired
    agreed: Vec<String>,
    /// Said no to, so its failure needs no words
    refused: Vec<String>,
    was: HashMap<String, Device>,
    played: HashMap<String, Instant>,
    buttons: Buttons,
    /// When to look for buttons and places for sound again: they come a little after the device
    looks: Vec<Instant>,
    /// Just connected: these get the sound
    fresh: Vec<String>,
    outputs: Vec<sound::Output>,
    links: Vec<Link>,
    batteries: HashMap<String, u32>,
    calls: Calls,
    ring_at: Option<Instant>,
    said: Value,
}

/// One request to the service, and its answer.
pub fn send(p: &Places, q: &Value) -> Result<Value> {
    let go = || -> std::io::Result<Vec<u8>> {
        let mut s = UnixStream::connect(p.socket())?;
        s.set_read_timeout(Some(Duration::from_secs(10)))?;
        s.write_all(format!("{q}\n").as_bytes())?;
        let mut out = Vec::new();
        s.take(1_000_000).read_to_end(&mut out)?;
        Ok(out)
    };
    go().ok()
        .and_then(|o| serde_json::from_slice(&o).ok())
        .map_or_else(|| said("Bluetooth is not running"), Ok)
}

pub fn serve(p: Places) -> Result<()> {
    let parent = parent_id();
    let shell = i32::try_from(parent)
        .ok()
        .and_then(Pid::from_raw)
        .and_then(|p| pidfd_open(p, PidfdFlags::empty()).ok());
    // It can have ended before we could look
    if parent_id() != parent {
        return Ok(());
    }
    if send(&p, &json!({"cmd": "get"})).is_ok() {
        return said("Something else is already running Bluetooth");
    }
    let _ = fs::remove_file(p.socket());
    let Ok(door) = UnixListener::bind(p.socket()) else {
        return said("The runtime folder can't be used");
    };
    let _ = fs::set_permissions(p.socket(), fs::Permissions::from_mode(0o600));
    let _ = door.set_nonblocking(true);
    let mut s = Service {
        chosen: Chosen::read(&p),
        p,
        bus: None,
        retry: Some(Instant::now()),
        bluez: String::new(),
        book: Book::default(),
        page: false,
        searching: false,
        jobs: HashMap::new(),
        doing: HashMap::new(),
        question: None,
        count: 0,
        note: String::new(),
        note_id: 0,
        tried: HashMap::new(),
        agreed: Vec::new(),
        refused: Vec::new(),
        was: HashMap::new(),
        played: HashMap::new(),
        buttons: Buttons::default(),
        looks: Vec::new(),
        fresh: Vec::new(),
        outputs: Vec::new(),
        links: Vec::new(),
        batteries: HashMap::new(),
        calls: Calls::default(),
        ring_at: None,
        said: Value::Null,
    };
    s.run(&door, shell.as_ref())
}

/// Tells when the telephone's state file is replaced.
fn telephone_changes(p: &Places) -> Option<OwnedFd> {
    let fd = inotify::init(inotify::CreateFlags::NONBLOCK | inotify::CreateFlags::CLOEXEC).ok()?;
    inotify::add_watch(&fd, &p.runtime, inotify::WatchFlags::MOVED_TO).ok()?;
    Some(fd)
}

fn s(t: &str) -> V {
    V::Str(t.into())
}

fn pairs(all: &[(&str, V)]) -> V {
    V::List(
        all.iter()
            .map(|(k, v)| V::List(vec![s(k), v.clone()]))
            .collect(),
    )
}

/// Runs one of the phone's helpers and doesn't wait for it, but doesn't leave it behind either.
fn helper(p: &Places, name: &str, args: &[&str]) {
    let begun = Command::new(p.helpers.join(name))
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    if let Ok(mut c) = begun {
        thread::spawn(move || c.wait());
    }
}

impl Service {
    fn run(&mut self, door: &UnixListener, shell: Option<&OwnedFd>) -> Result<()> {
        // Only a headset that talks about calls needs to hear of every change
        let telephone = self
            .chosen
            .calls
            .then(|| telephone_changes(&self.p))
            .flatten();
        loop {
            self.on_time();
            self.sync();
            self.notice();
            self.tell();
            let ready = {
                let mut fds = vec![PollFd::new(door, PollFlags::IN)];
                fds.extend(shell.map(|f| PollFd::new(f, PollFlags::IN)));
                fds.extend(telephone.iter().map(|f| PollFd::new(f, PollFlags::IN)));
                fds.extend(self.bus.iter().map(|b| PollFd::new(b, PollFlags::IN)));
                fds.extend(
                    self.buttons
                        .open
                        .iter()
                        .map(|(_, f)| PollFd::new(f, PollFlags::IN)),
                );
                fds.extend(
                    self.links
                        .iter()
                        .map(|l| PollFd::new(&l.file, PollFlags::IN)),
                );
                let wait = self.wait().map(|d| Timespec {
                    tv_sec: i64::try_from(d.as_secs()).unwrap_or(0),
                    tv_nsec: i64::from(d.subsec_nanos()),
                });
                match poll(&mut fds, wait.as_ref()) {
                    Ok(_) | Err(rustix::io::Errno::INTR) => {}
                    Err(_) => return said("Waiting failed"),
                }
                fds.iter()
                    .map(|f| !f.revents().is_empty())
                    .collect::<Vec<_>>()
            };
            let mut ready = ready.into_iter();
            let mut next = || ready.next() == Some(true);
            let asked = next();
            if shell.is_some() && next() {
                self.page = false;
                self.close_question(false);
                self.sync();
                return Ok(());
            }
            let call_news = telephone.is_some() && next();
            // Also what came while something else was waited for
            let kept = self.bus.as_ref().is_some_and(Bus::has_kept);
            let bus = self.bus.is_some() && next() || kept;
            let pressed: Vec<bool> = self.buttons.open.iter().map(|_| next()).collect();
            let spoke: Vec<bool> = self.links.iter().map(|_| next()).collect();
            // From the back: one that is gone is taken out of its list
            for n in (0..spoke.len()).rev().filter(|n| spoke[*n]) {
                self.hear_headset(n);
            }
            for n in (0..pressed.len()).rev().filter(|n| pressed[*n]) {
                for p in self.buttons.read(n) {
                    self.press(p);
                }
            }
            if call_news {
                let mut old = [0; 4096];
                while telephone
                    .as_ref()
                    .is_some_and(|t| rustix::io::read(t, &mut old).is_ok_and(|n| n > 0))
                {
                }
                self.call_news();
            }
            if bus {
                self.hear_bus();
            }
            if asked {
                while let Ok((c, _)) = door.accept() {
                    self.serve_one(c);
                }
            }
        }
    }

    /// How long until [`Self::on_time`] has something to do. None is for ever.
    fn wait(&self) -> Option<Duration> {
        if self.bus.as_ref().is_some_and(Bus::has_kept) {
            return Some(Duration::ZERO);
        }
        let again = self
            .tried
            .iter()
            .filter(|(what, (want, _))| {
                self.wants(what) == Some(*want) && self.has(what) != Some(*want)
            })
            .map(|(_, (_, at))| *at + AGAIN);
        self.looks
            .iter()
            .copied()
            .chain(again)
            .chain(self.retry)
            .chain(self.ring_at)
            .chain(self.question.as_ref().map(|q| q.until))
            .min()
            .map(|t| t.saturating_duration_since(Instant::now()) + Duration::from_millis(1))
    }

    fn on_time(&mut self) {
        let now = Instant::now();
        if self.retry.is_some_and(|t| t <= now) {
            self.retry = None;
            if self.connect().is_err() {
                self.bus = None;
                self.retry = Some(now + Duration::from_secs(20));
            }
        }
        if self.question.as_ref().is_some_and(|q| q.until <= now) {
            self.close_question(true);
        }
        if self.ring_at.is_some_and(|t| t <= now) {
            self.ring();
        }
        if self.looks.iter().any(|t| *t <= now) {
            self.looks.retain(|t| *t > now);
            self.buttons.look();
            self.look_at_sound();
        }
    }

    fn look_soon(&mut self) {
        let now = Instant::now();
        self.looks = [300, 1500, 4000]
            .map(|ms| now + Duration::from_millis(ms))
            .to_vec();
    }

    // ---- BlueZ

    fn connect(&mut self) -> Result<()> {
        let mut b = Bus::system()?;
        b.listen();
        b.signals("type='signal',sender='org.bluez'")?;
        b.signals("type='signal',sender='org.freedesktop.DBus',member='NameOwnerChanged',arg0='org.bluez'")?;
        self.bus = Some(b);
        self.ask_objects();
        Ok(())
    }

    fn ask_objects(&mut self) {
        self.post(Job::Objects, "/", OBJECTS, "GetManagedObjects", "", &[]);
    }

    fn post(&mut self, job: Job, path: &str, face: &str, what: &str, sig: &str, args: &[V]) {
        let Some(b) = &mut self.bus else { return };
        match b.post(BLUEZ, path, face, what, sig, args) {
            Ok(n) => {
                self.jobs.insert(n, job);
            }
            Err(_) => self.lost_bus(),
        }
    }

    fn set(&mut self, job: Job, path: &str, face: &str, name: &str, v: V) {
        self.post(job, path, PROPERTIES, "Set", "ssv", &[s(face), s(name), v]);
    }

    fn lost_bus(&mut self) {
        self.bus = None;
        self.retry = Some(Instant::now() + Duration::from_secs(3));
        self.gone();
    }

    /// `BlueZ` has ended, and with it everything it was doing.
    fn gone(&mut self) {
        self.book.clear();
        self.jobs.clear();
        self.doing.clear();
        self.tried.clear();
        self.links.clear();
        self.question = None;
        self.searching = false;
        self.bluez.clear();
    }

    /// `BlueZ` is there: it gets to know who to ask.
    fn came(&mut self) {
        let agent = [s(AGENT), s("KeyboardDisplay")];
        self.post(
            Job::Quiet,
            ROOT,
            "org.bluez.AgentManager1",
            "RegisterAgent",
            "os",
            &agent,
        );
        self.post(
            Job::Quiet,
            ROOT,
            "org.bluez.AgentManager1",
            "RequestDefaultAgent",
            "o",
            &agent[..1],
        );
        if self.chosen.calls {
            let how = pairs(&[
                ("Name", V::text("Calls")),
                ("Version", V::Var("q".into(), Box::new(V::U32(0x0107)))),
                ("Features", V::Var("q".into(), Box::new(V::U32(0)))),
                ("RequireAuthentication", V::yes(true)),
                ("RequireAuthorization", V::yes(false)),
            ]);
            self.post(
                Job::Quiet,
                ROOT,
                "org.bluez.ProfileManager1",
                "RegisterProfile",
                "osa{sv}",
                &[s(HANDS_FREE), s(hands_free::UUID), how],
            );
        }
        self.came_adapter();
    }

    /// If this program should ever end without tidying up, `BlueZ` does it.
    fn came_adapter(&mut self) {
        if let Some(a) = self.book.adapter() {
            for name in ["DiscoverableTimeout", "PairableTimeout"] {
                let v = V::Var("u".into(), Box::new(V::U32(FOUND_FOR)));
                self.set(Job::Quiet, &a, ADAPTER, name, v);
            }
        }
        self.look_soon();
    }

    /// What should be so now. None while it can't be.
    fn wants(&self, what: &str) -> Option<bool> {
        let a = self.book.adapter()?;
        if !self.book.is(&a, "Powered") {
            return None;
        }
        // Searching gets in the way of pairing and connecting
        Some(self.page && (what != "Search" || self.doing.is_empty()))
    }

    fn has(&self, what: &str) -> Option<bool> {
        if what == "Search" {
            return Some(self.searching);
        }
        Some(self.book.is(&self.book.adapter()?, what))
    }

    /// Makes what is so into what should be so: to be found, to take requests and to search go with the page.
    fn sync(&mut self) {
        for what in ["Discoverable", "Pairable", "Search"] {
            let (Some(want), Some(a)) = (self.wants(what), self.book.adapter()) else {
                if what == "Search" {
                    self.searching = false;
                }
                continue;
            };
            if self.has(what) == Some(want) {
                self.tried.remove(what);
                continue;
            }
            let now = Instant::now();
            if self
                .tried
                .get(what)
                .is_some_and(|(w, at)| *w == want && *at + AGAIN > now)
            {
                continue;
            }
            self.tried.insert(what, (want, now));
            match (what, want) {
                ("Search", true) => {
                    let filter = pairs(&[
                        ("Transport", V::text("auto")),
                        ("DuplicateData", V::yes(false)),
                    ]);
                    self.post(
                        Job::Quiet,
                        &a,
                        ADAPTER,
                        "SetDiscoveryFilter",
                        "a{sv}",
                        &[filter],
                    );
                    self.post(Job::Search, &a, ADAPTER, "StartDiscovery", "", &[]);
                    self.searching = true;
                }
                ("Search", false) => {
                    self.post(Job::Quiet, &a, ADAPTER, "StopDiscovery", "", &[]);
                    self.searching = false;
                }
                _ => self.set(Job::Quiet, &a, ADAPTER, what, V::yes(want)),
            }
        }
    }

    fn hear_bus(&mut self) {
        let Some(b) = &mut self.bus else { return };
        let Ok(m) = b.read() else {
            self.lost_bus();
            return;
        };
        match m.kind {
            Kind::Answer | Kind::Refusal => {
                if let Some(job) = self.jobs.remove(&m.answers) {
                    self.done(job, &m);
                }
            }
            Kind::Call => self.called(m),
            Kind::Signal => self.signal(&m),
        }
    }

    fn signal(&mut self, m: &Msg) {
        match m.what.as_str() {
            "NameOwnerChanged" if m.sender == DBUS => {
                self.gone();
                if !m.at(2).str().is_empty() {
                    self.ask_objects();
                }
            }
            _ if m.sender != self.bluez => {}
            "InterfacesAdded" => {
                let had = self.book.adapter().is_some();
                self.book.add(m.first().str(), m.at(1));
                if !had && self.book.adapter().is_some() {
                    self.came_adapter();
                }
            }
            "InterfacesRemoved" => self.book.remove(m.first().str(), m.at(1)),
            "PropertiesChanged" => self.book.change(&m.path, m.first().str(), m.at(1), m.at(2)),
            _ => {}
        }
    }

    fn done(&mut self, job: Job, m: &Msg) {
        let ok = m.kind == Kind::Answer;
        match job {
            Job::Quiet => {}
            Job::Objects if ok => {
                self.bluez.clone_from(&m.sender);
                self.book.take_all(m.first());
                self.came();
            }
            Job::Objects => {}
            Job::Power(on) => {
                if !ok {
                    self.say(if on {
                        "Bluetooth didn't turn on"
                    } else {
                        "Bluetooth didn't turn off"
                    });
                }
            }
            Job::Search => {
                if !ok {
                    self.searching = false;
                }
            }
            Job::Name => {
                if !ok {
                    self.say("The name couldn't be changed");
                }
            }
            Job::Pair(path) => {
                self.doing.remove(&path);
                self.question = self.question.take().filter(|q| q.path != path);
                let no = self
                    .refused
                    .iter()
                    .position(|p| *p == path)
                    .map(|n| self.refused.swap_remove(n));
                if ok || m.error == "org.bluez.Error.AlreadyExists" {
                    self.set(Job::Quiet, &path, DEVICE, "Trusted", V::yes(true));
                    self.reach(&path, true);
                } else if no.is_none() {
                    let who = self.called_(&path);
                    self.say(&match m.error.as_str() {
                        "org.bluez.Error.AuthenticationFailed" => format!(
                            "{who} and this phone didn't agree. Check the code and try again"
                        ),
                        "org.bluez.Error.AuthenticationRejected"
                        | "org.bluez.Error.AuthenticationCanceled" => format!("{who} said no"),
                        "org.bluez.Error.AuthenticationTimeout" => {
                            format!("{who} took too long. Try again")
                        }
                        _ => format!("Couldn't pair with {who}. Is it near, and ready to pair?"),
                    });
                }
            }
            Job::Connect(path, paired) => {
                self.doing.remove(&path);
                let here = self.book.device(&path).is_some_and(|d| d.connected);
                if !ok && !here {
                    let who = self.called_(&path);
                    self.say(&if paired {
                        format!("{who} is paired, but didn't connect")
                    } else {
                        format!("Couldn't connect to {who}. Is it on, and near?")
                    });
                }
            }
            Job::Disconnect(path) => {
                self.doing.remove(&path);
                if !ok {
                    let who = self.called_(&path);
                    self.say(&format!("{who} didn't disconnect"));
                }
            }
        }
    }

    fn called_(&self, path: &str) -> String {
        self.book
            .device(path)
            .map_or_else(|| "The device".into(), |d| d.name)
    }

    fn say(&mut self, words: &str) {
        self.note_id += 1;
        self.note = words.into();
    }

    // ---- What BlueZ asks

    fn called(&mut self, mut m: Msg) {
        let caller = Caller::from(&m);
        if m.sender != self.bluez || self.bluez.is_empty() {
            self.refuse(&caller);
            return;
        }
        match (m.path.as_str(), m.face.as_str()) {
            (AGENT, "org.bluez.Agent1") => self.agent(&m, caller),
            (HANDS_FREE, "org.bluez.Profile1") => {
                let path = m.first().str().to_string();
                match m.what.as_str() {
                    "NewConnection" if self.chosen.calls && !m.files.is_empty() => {
                        self.links.retain(|l| l.path != path);
                        let file = m.files.swap_remove(0);
                        let _ = rustix::io::ioctl_fionbio(&file, true);
                        self.links.push(Link {
                            path,
                            file: file.into(),
                            talk: Talk::default(),
                        });
                        self.calls = Calls::read(&peek(&self.p, "telephony.json"));
                    }
                    "RequestDisconnection" => self.links.retain(|l| l.path != path),
                    _ => {}
                }
                self.reply(&caller, "", &[]);
            }
            _ => self.refuse(&caller),
        }
    }

    fn reply(&mut self, to: &Caller, sig: &str, args: &[V]) {
        if self
            .bus
            .as_mut()
            .is_some_and(|b| b.reply(to, sig, args).is_err())
        {
            self.lost_bus();
        }
    }

    fn refuse(&mut self, to: &Caller) {
        if self
            .bus
            .as_mut()
            .is_some_and(|b| b.refuse(to, REJECTED, "No").is_err())
        {
            self.lost_bus();
        }
    }

    fn agent(&mut self, m: &Msg, caller: Caller) {
        let path = m.first().str().to_string();
        let ours = self.doing.get(&path) == Some(&Doing::Pairing);
        let kind = match m.what.as_str() {
            "Release" => return self.reply(&caller, "", &[]),
            "Cancel" => {
                if self.question.as_ref().is_some_and(|q| q.kind != "pair") {
                    self.question = None;
                }
                return self.reply(&caller, "", &[]);
            }
            // Something this phone is paired with wants to do what it is for. Nobody else may
            "AuthorizeService" => {
                return if self.book.device(&path).is_some_and(|d| d.known) {
                    self.reply(&caller, "", &[]);
                } else {
                    self.refuse(&caller);
                };
            }
            "RequestConfirmation" => "confirm",
            "RequestAuthorization" => "allow",
            "RequestPinCode" => "pin",
            "RequestPasskey" => "passkey",
            "DisplayPinCode" | "DisplayPasskey" => "show",
            _ => return self.refuse(&caller),
        };
        // Nobody looks: nothing pairs
        if !self.page || self.book.device(&path).is_none() {
            return self.refuse(&caller);
        }
        // This phone began, and its owner has said yes to just this. There is no number to compare
        if kind == "allow" && ours {
            return self.reply(&caller, "", &[]);
        }
        if let Some(q) = &mut self.question {
            if kind == "show" && q.kind == "show" && q.path == path {
                q.typed = m.at(2).u32();
                return self.reply(&caller, "", &[]);
            }
            // One after the other, and never a second question under a finger that is about to answer the first
            return self.refuse(&caller);
        }
        let code = match m.what.as_str() {
            "RequestConfirmation" | "DisplayPasskey" => {
                format!("{:06}", m.at(1).u32().min(999_999))
            }
            "DisplayPinCode" => names::clean(m.at(1).str(), 16),
            _ => String::new(),
        };
        let waits = if kind == "show" {
            self.reply(&caller, "", &[]);
            None
        } else {
            Some(caller)
        };
        self.put_question(kind, path, code, waits, !ours);
        if let Some(q) = &mut self.question {
            q.typed = m.at(2).u32();
        }
    }

    fn put_question(
        &mut self,
        kind: &'static str,
        path: String,
        code: String,
        caller: Option<Caller>,
        theirs: bool,
    ) {
        self.count += 1;
        self.question = Some(Question {
            id: self.count,
            kind,
            path,
            code,
            typed: 0,
            caller,
            theirs,
            until: Instant::now() + PATIENCE,
        });
    }

    /// Takes the question away with a no.
    fn close_question(&mut self, late: bool) {
        let Some(q) = self.question.take() else {
            return;
        };
        if let Some(c) = &q.caller {
            self.refuse(c);
        }
        if q.kind == "pair" {
            return;
        }
        if self.doing.get(&q.path) == Some(&Doing::Pairing) {
            if !late {
                self.refused.push(q.path.clone());
            }
            self.post(Job::Quiet, &q.path, DEVICE, "CancelPairing", "", &[]);
        }
    }

    // ---- What the person at the phone asks

    fn serve_one(&mut self, c: UnixStream) {
        let _ = c.set_nonblocking(false);
        let _ = c.set_read_timeout(Some(Duration::from_secs(1)));
        let _ = c.set_write_timeout(Some(Duration::from_secs(1)));
        let mut line = String::new();
        if BufReader::new((&c).take(8000))
            .read_line(&mut line)
            .is_err()
        {
            return;
        }
        let q: Value = serde_json::from_str(&line).unwrap_or(Value::Null);
        let reply = match self.asked(&q) {
            Ok(v) => v,
            Err(e) => json!({"ok": false, "error": e.0}),
        };
        let _ = (&c).write_all(format!("{reply}\n").as_bytes());
    }

    fn known(&self, q: &Value) -> Result<Device> {
        self.book
            .find(q["id"].as_str().unwrap_or(""))
            .map_or_else(|| said("That device isn't there any more"), Ok)
    }

    fn adapter(&self) -> Result<String> {
        self.book
            .adapter()
            .map_or_else(|| said("This phone's Bluetooth wasn't found"), Ok)
    }

    fn asked(&mut self, q: &Value) -> Result<Value> {
        let done = Ok(json!({"ok": true}));
        let on = q["on"] == true;
        match q["cmd"].as_str().unwrap_or("") {
            "get" => {
                let mut v = self.picture();
                v["ok"] = json!(true);
                return Ok(v);
            }
            "power" => {
                let a = self.adapter()?;
                if on {
                    // Flight mode's own switch. It is quick, and without it BlueZ can't
                    let _ = Command::new("rfkill")
                        .args(["unblock", "bluetooth"])
                        .stdin(Stdio::null())
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .status();
                }
                self.set(Job::Power(on), &a, ADAPTER, "Powered", V::yes(on));
            }
            "page" => {
                if on != self.page {
                    self.page = on;
                    self.tried.clear();
                    if on {
                        self.note.clear();
                        self.look_soon();
                    } else {
                        self.leave();
                    }
                }
            }
            "name" => {
                let name = names::clean(q["name"].as_str().unwrap_or(""), names::MOST);
                if name.is_empty() {
                    return said("It needs a name");
                }
                let a = self.adapter()?;
                self.set(Job::Name, &a, ADAPTER, "Alias", V::text(name));
            }
            "pair" => {
                let d = self.known(q)?;
                if !self.page {
                    return said("Open the Bluetooth page to pair");
                }
                if d.known {
                    self.reach(&d.path, false);
                } else if self.question.is_some() || !self.doing.is_empty() {
                    return said("One at a time");
                } else {
                    self.note.clear();
                    self.put_question("pair", d.path, String::new(), None, false);
                }
            }
            "answer" => return self.answer(q),
            "connect" => {
                let d = self.known(q)?;
                if !d.known {
                    return said("It isn't paired with this phone");
                }
                self.reach(&d.path, false);
            }
            "disconnect" => {
                let d = self.known(q)?;
                self.doing.insert(d.path.clone(), Doing::Disconnecting);
                self.post(
                    Job::Disconnect(d.path.clone()),
                    &d.path,
                    DEVICE,
                    "Disconnect",
                    "",
                    &[],
                );
            }
            "forget" => {
                let (d, a) = (self.known(q)?, self.adapter()?);
                self.batteries.remove(&d.path);
                self.post(Job::Quiet, &a, ADAPTER, "RemoveDevice", "o", &[s(&d.path)]);
            }
            "output" => {
                let id = q["id"].as_u64().unwrap_or(0);
                if !self.outputs.iter().any(|o| o.id == id) || !sound::choose(id) {
                    self.look_at_sound();
                    return said("Sound couldn't be sent there");
                }
                for o in &mut self.outputs {
                    o.current = o.id == id;
                }
                self.looks.push(Instant::now() + Duration::from_millis(700));
            }
            "look" => self.look_soon(),
            "set" => {
                match q["name"].as_str().unwrap_or("") {
                    "answers" => self.chosen.answers = on,
                    "keys_too" => self.chosen.keys_too = on,
                    _ => return said("There is no such setting"),
                }
                if self.chosen.keep(&self.p).is_err() {
                    return said("That couldn't be kept");
                }
            }
            _ => return said("That is not something Bluetooth does. See bluetooth --help"),
        }
        done
    }

    /// The page is closed, the phone locked or its screen dark: whatever was going on is off.
    fn leave(&mut self) {
        self.close_question(false);
        let pairing: Vec<String> = self
            .doing
            .iter()
            .filter(|(_, d)| **d == Doing::Pairing)
            .map(|(p, _)| p.clone())
            .collect();
        for p in pairing {
            self.refused.push(p.clone());
            self.post(Job::Quiet, &p, DEVICE, "CancelPairing", "", &[]);
        }
    }

    fn reach(&mut self, path: &str, paired: bool) {
        if self.doing.contains_key(path) {
            return;
        }
        self.note.clear();
        self.doing.insert(path.into(), Doing::Connecting);
        self.post(
            Job::Connect(path.into(), paired),
            path,
            DEVICE,
            "Connect",
            "",
            &[],
        );
    }

    fn answer(&mut self, q: &Value) -> Result<Value> {
        let done = Ok(json!({"ok": true}));
        let yes = q["yes"] == true;
        // Only an answer to what is on the screen counts
        let Some(ask) = self.question.take_if(|a| q["ask"] == a.id) else {
            return said("That question is gone");
        };
        if !yes {
            self.question = Some(ask);
            self.close_question(false);
            return done;
        }
        let code = q["code"].as_str().unwrap_or("").trim();
        match (ask.kind, &ask.caller) {
            ("pair", _) => {
                self.refused.retain(|p| *p != ask.path);
                self.doing.insert(ask.path.clone(), Doing::Pairing);
                // Before it, not after: a search that runs makes pairing slow, or fail
                self.sync();
                self.post(
                    Job::Pair(ask.path.clone()),
                    &ask.path,
                    DEVICE,
                    "Pair",
                    "",
                    &[],
                );
            }
            ("confirm" | "allow", Some(c)) => {
                self.agreed.push(ask.path.clone());
                self.reply(c, "", &[]);
            }
            ("pin", Some(c)) => {
                if code.is_empty() || code.len() > 16 || !code.bytes().all(|b| b.is_ascii_graphic())
                {
                    self.question = Some(ask);
                    return said("A code has 1 to 16 letters or numbers");
                }
                self.agreed.push(ask.path.clone());
                self.reply(c, "s", &[s(code)]);
            }
            ("passkey", Some(c)) => {
                let Some(n) = code
                    .parse::<u32>()
                    .ok()
                    .filter(|n| *n <= 999_999 && code.len() <= 6)
                else {
                    self.question = Some(ask);
                    return said("The code is a number of up to 6 digits");
                };
                self.agreed.push(ask.path.clone());
                self.reply(c, "u", &[V::U32(n)]);
            }
            _ => self.question = Some(ask),
        }
        done
    }

    // ---- What follows from a change

    fn notice(&mut self) {
        let now: HashMap<String, Device> = self
            .book
            .devices()
            .into_iter()
            .filter(|d| d.known || d.connected)
            .map(|d| (d.path.clone(), d))
            .collect();
        let was = std::mem::replace(&mut self.was, now);
        let mut look = false;
        for (path, d) in &self.was {
            let old = was.get(path);
            if d.known && !d.trusted {
                if let Some(n) = self.agreed.iter().position(|p| p == path) {
                    self.agreed.swap_remove(n);
                    let args = [s(DEVICE), s("Trusted"), V::yes(true)];
                    if let Some(b) = &mut self.bus {
                        let _ = b.post(BLUEZ, path, PROPERTIES, "Set", "ssv", &args);
                    }
                }
            }
            if d.sound && !old.is_some_and(|o| o.sound) {
                self.fresh.push(d.address.clone());
                look = true;
            }
            look |= d.connected && !old.is_some_and(|o| o.connected);
            if d.playing {
                self.played.insert(path.clone(), Instant::now());
            }
        }
        let mut hush = false;
        for (path, old) in &was {
            let d = self.was.get(path);
            let here = d.is_some_and(|d| d.connected);
            if old.playing && !d.is_some_and(|d| d.playing) {
                self.played.insert(path.clone(), Instant::now());
            }
            if old.connected && !here {
                look = true;
                self.batteries.remove(path);
                // What was in someone's ears must not go on for the whole room
                hush |= self
                    .played
                    .remove(path)
                    .is_some_and(|t| t.elapsed() < Duration::from_secs(5));
            }
        }
        if hush {
            thread::spawn(|| players(Press::Pause));
        }
        if look {
            self.look_soon();
        }
        // A question about something that has gone away
        if self
            .question
            .as_ref()
            .is_some_and(|q| self.book.device(&q.path).is_none())
        {
            self.close_question(true);
        }
    }

    fn look_at_sound(&mut self) {
        let there = self.was.values().any(|d| d.sound);
        if !there && !self.page {
            self.outputs.clear();
            self.fresh.clear();
            return;
        }
        self.outputs = sound::outputs();
        // What was just connected gets the sound, also when the speakers were chosen the last time
        let new = self
            .outputs
            .iter()
            .position(|o| !o.address.is_empty() && self.fresh.contains(&o.address));
        if let Some(n) = new {
            let (id, address) = (self.outputs[n].id, self.outputs[n].address.clone());
            self.fresh.retain(|a| *a != address);
            if !self.outputs[n].current && sound::choose(id) {
                for (i, o) in self.outputs.iter_mut().enumerate() {
                    o.current = i == n;
                }
            }
        }
    }

    fn press(&mut self, p: Press) {
        match p {
            Press::Louder => helper(&self.p, "volume", &["step", "up"]),
            Press::Quieter => helper(&self.p, "volume", &["step", "down"]),
            _ => {
                let calls = Calls::read(&peek(&self.p, "telephony.json"));
                // Only "play" answers. "Pause" is also what earphones say when they are taken out, and a call isn't
                // ended by either
                if calls.rings() {
                    if self.chosen.answers && matches!(p, Press::Play | Press::Toggle) {
                        helper(&self.p, "telephony", &["accept", &calls.id]);
                    }
                } else if !calls.active && calls.setup == 0 {
                    thread::spawn(move || players(p));
                }
            }
        }
    }

    // ---- Headsets that talk about calls

    fn hear_headset(&mut self, n: usize) {
        let mut raw = [0; 1024];
        let Some(l) = self.links.get_mut(n) else {
            return;
        };
        let len = match l.file.read(&mut raw) {
            Ok(len) if len > 0 => len,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => return,
            _ => {
                self.links.remove(n);
                return;
            }
        };
        let acts = l.talk.hear(&raw[..len], &self.calls);
        // In one piece: some headsets don't wait for the rest of an answer
        let mut words = String::new();
        for a in acts {
            match a {
                Act::Say(t) => words.push_str(&t),
                Act::Answer => helper(&self.p, "telephony", &["accept", &self.calls.id]),
                Act::End => helper(&self.p, "telephony", &["hangup", &self.calls.id]),
                Act::Battery(v) => {
                    self.batteries.insert(self.links[n].path.clone(), v);
                }
            }
        }
        let _ = self.links[n].file.write_all(words.as_bytes());
    }

    fn call_news(&mut self) {
        let now = Calls::read(&peek(&self.p, "telephony.json"));
        if now == self.calls {
            return;
        }
        self.calls = now;
        for l in &mut self.links {
            for t in l.talk.news(&self.calls) {
                let _ = l.file.write_all(t.as_bytes());
            }
        }
        self.ring_at = (self.calls.rings() && !self.links.is_empty())
            .then(|| Instant::now() + Duration::from_secs(4));
    }

    fn ring(&mut self) {
        for l in &mut self.links {
            if let Some(t) = l.talk.ring(&self.calls) {
                let _ = l.file.write_all(t.as_bytes());
            }
        }
        self.ring_at = (self.calls.rings() && !self.links.is_empty())
            .then(|| Instant::now() + Duration::from_secs(4));
    }

    // ---- What the shell sees

    fn picture(&self) -> Value {
        let a = self.book.adapter();
        let on = a.as_ref().is_some_and(|a| self.book.is(a, "Powered"));
        let all = self.book.devices();
        let row = |d: &Device| {
            json!({
                "id": d.id(), "name": d.name, "kind": d.kind, "known": d.known, "connected": d.connected,
                "battery": d.battery.or_else(|| self.batteries.get(&d.path).copied()),
                "sound": d.sound, "playing": d.playing,
                "doing": self.doing.get(&d.path).map_or("", |d| d.word()),
                // Two with the same name are told apart by the end of their addresses
                "twin": if all.iter().any(|o| o.path != d.path && o.name == d.name) { d.address.get(12..).unwrap_or("") } else { "" },
            })
        };
        let known: Vec<Value> = all.iter().filter(|d| d.known).map(row).collect();
        let near: Vec<Value> = if on && self.page {
            all.iter().filter(|d| !d.known).take(40).map(row).collect()
        } else {
            Vec::new()
        };
        let ask = self.question.as_ref().map(|q| {
            let d = self.book.device(&q.path);
            json!({
                "id": q.id, "kind": q.kind, "code": q.code, "typed": q.typed, "theirs": q.theirs,
                "name": self.called_(&q.path), "what": d.map_or("other", |d| d.kind),
            })
        });
        let outputs: Vec<Value> = self
            .outputs
            .iter()
            .map(|o| json!({"id": o.id, "name": self.label(o, &all), "current": o.current, "bluetooth": !o.address.is_empty()}))
            .collect();
        // Where a ring and an alarm also go while music is in someone's ears
        let speakers = self
            .outputs
            .iter()
            .find(|o| o.is_phone())
            .filter(|_| self.outputs.iter().any(|o| !o.address.is_empty()))
            .map(|o| json!({"id": o.id, "node": o.node}));
        json!({
            "present": a.is_some(), "on": on,
            "name": a.as_ref().map_or(String::new(), |a| self.book.own_name(a)),
            "page": self.page, "searching": self.searching, "devices": known, "near": near,
            "ask": ask, "note": {"id": self.note_id, "text": self.note},
            "playing": all.iter().any(|d| d.playing),
            "keyboard": on && all.iter().any(|d| d.known && d.connected && d.kind == "keyboard"),
            "outputs": outputs, "speakers": speakers,
            "set": {"answers": self.chosen.answers, "keys_too": self.chosen.keys_too},
        })
    }

    fn label(&self, o: &sound::Output, all: &[Device]) -> String {
        all.iter()
            .find(|d| !o.address.is_empty() && d.address == o.address)
            .map_or_else(|| o.label.clone(), |d| d.name.clone())
    }

    fn tell(&mut self) {
        let now = self.picture();
        if now != self.said && replace(&self.p.state(), &format!("{now}\n")).is_ok() {
            self.said = now;
        }
    }
}
