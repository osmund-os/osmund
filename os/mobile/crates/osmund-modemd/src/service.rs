//! What the phone knows about its modem, and the parts that keep it true: one thread hears the modem's
//! news, one looks after the connection, one follows the calls.

use std::fs::{self, Permissions};
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use osmund_sound::voice::CallSound;
use serde_json::{json, Value};

use crate::at::Typed;
use crate::calls::Call;
use crate::carrier::{Carrier, Settings};
use crate::ids;
use crate::link::{hold, Fault, Link, News};
use crate::net::Route;
use crate::store::Store;
use crate::wire::{self, Bearer, Clock, Registration, Sim, SimState};

/// Opens the sound of a call, this loud from 0 to 100.
pub type SoundMaker = Box<dyn Fn(u8) -> io::Result<Box<dyn CallSound>> + Send + Sync>;

pub struct Service {
    pub link: Arc<Link>,
    pub typed: Typed,
    pub settings: Settings,
    pub route: Box<dyn Route>,
    pub sound: SoundMaker,
    pub store: Mutex<Store>,
    /// Gone at a restart of the phone, as the modem's own state is
    pub run: PathBuf,
    /// Kept for good
    pub keep: PathBuf,
    pub vendor: PathBuf,
    /// How long things may take; the tests are in more of a hurry
    pub pace: Pace,
    state: Mutex<State>,
    changed: Condvar,
    /// One at a time: starting, answering and ending calls
    pub calling: Mutex<()>,
    pub sending: Mutex<()>,
    pub unlocking: Mutex<()>,
}

#[derive(Clone, Copy)]
pub struct Pace {
    /// Between two looks at the modem's state
    pub look: Duration,
    /// Between two looks at a running call
    pub call: Duration,
    /// Between the radio's off and on
    pub breath: Duration,
    /// How long the modem must have been quiet before data starts
    pub quiet: Duration,
    /// How long the carrier profile may take
    pub profile: Duration,
    /// The first wait after data failed
    pub again: Duration,
}

impl Default for Pace {
    fn default() -> Self {
        Self {
            look: Duration::from_secs(30),
            call: Duration::from_secs(1),
            breath: Duration::from_secs(1),
            quiet: Duration::from_secs(3),
            profile: Duration::from_secs(60),
            again: Duration::from_secs(15),
        }
    }
}

/// How far the start has come, for people and the status.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Stage {
    #[default]
    Starting,
    Sim,
    Attach,
    Registering,
    Running,
}

impl Stage {
    fn word(self) -> &'static str {
        match self {
            Self::Starting => "starting",
            Self::Sim => "sim",
            Self::Attach => "attach",
            Self::Registering => "registering",
            Self::Running => "running",
        }
    }
}

#[derive(Default)]
pub struct State {
    /// Goes up with every change that someone may wait for
    pub version: u64,
    pub stage: Stage,
    pub radio: Option<bool>,
    pub sim: Sim,
    pub slots: Vec<bool>,
    pub registration: Registration,
    pub tech: u8,
    pub voice: bool,
    pub operator: String,
    pub signal: u8,
    pub clock: Option<Clock>,
    pub carrier: Option<Carrier>,
    pub profile: Option<u32>,
    /// The modem was told that there is room for texts
    pub room: bool,
    pub data: Option<Bearer>,
    pub data_tries: u32,
    pub data_after: Option<Instant>,
    pub calls: Vec<Call>,
    pub sound: Option<Box<dyn CallSound>>,
    pub sound_failed: String,
    pub sound_tried: Option<Instant>,
    pub muted: bool,
    pub loud: bool,
    /// How loud calls are, from 0 to 100
    pub volume: u8,
    /// Texts waiting for the app
    pub texts: Vec<i64>,
    /// When the modem last said something that matters
    pub heard: Option<Instant>,
    /// Look at the modem now, or at the calls
    pub look: bool,
    pub look_calls: bool,
}

pub struct Parts {
    pub typed: Typed,
    pub settings: Settings,
    pub route: Box<dyn Route>,
    pub sound: SoundMaker,
    pub store: Store,
    pub run: PathBuf,
    pub keep: PathBuf,
    pub vendor: PathBuf,
    pub pace: Pace,
}

impl Service {
    pub fn new(link: Arc<Link>, parts: Parts) -> Arc<Self> {
        Arc::new(Self {
            link,
            typed: parts.typed,
            settings: parts.settings,
            route: parts.route,
            sound: parts.sound,
            store: Mutex::new(parts.store),
            run: parts.run,
            keep: parts.keep,
            vendor: parts.vendor,
            pace: parts.pace,
            state: Mutex::default(),
            changed: Condvar::new(),
            calling: Mutex::default(),
            sending: Mutex::default(),
            unlocking: Mutex::default(),
        })
    }

    pub fn state(&self) -> MutexGuard<'_, State> {
        hold(&self.state)
    }

    /// Changes the state and wakes everyone who waits for a change.
    pub fn change<T>(&self, f: impl FnOnce(&mut State) -> T) -> T {
        let mut s = self.state();
        let result = f(&mut s);
        s.version += 1;
        drop(s);
        self.changed.notify_all();
        result
    }

    /// Waits until `ready` finds what it wants in the state, at most `limit`.
    pub fn wait<T>(
        &self,
        limit: Duration,
        mut ready: impl FnMut(&mut State) -> Option<T>,
    ) -> Option<T> {
        let end = Instant::now() + limit;
        let mut s = self.state();
        loop {
            if let Some(found) = ready(&mut s) {
                return Some(found);
            }
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return None;
            }
            s = self
                .changed
                .wait_timeout(s, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// Starts everything. The returned thread ends when the modem goes away.
    pub fn start(self: &Arc<Self>, news: Receiver<News>) -> io::Result<thread::JoinHandle<()>> {
        self.restore_calls();
        self.state().volume = self.kept_volume();
        self.sort_texts();
        let hears = Arc::clone(self);
        thread::Builder::new()
            .name("modem-news".into())
            .spawn(move || {
                for n in news {
                    hears.hear(&n);
                }
                hears.change(|_| ()); // the line has gone; wake the others
            })?;
        let follows = Arc::clone(self);
        thread::Builder::new()
            .name("modem-calls".into())
            .spawn(move || follows.follow_calls())?;
        let shows = Arc::clone(self);
        thread::Builder::new()
            .name("modem-public".into())
            .spawn(move || shows.show())?;
        let keeps = Arc::clone(self);
        thread::Builder::new()
            .name("modem-keeper".into())
            .spawn(move || {
                keeps.keep();
                keeps.route.clear();
                keeps.change(|s| {
                    s.data = None;
                    s.sound = None;
                });
            })
    }

    /// Keeps `state.json` for the parts of the phone that only want to know whether a call is on. Everyone
    /// may read it, so no number goes in.
    fn show(&self) {
        let path = self.run.join("state.json");
        let fresh = self.run.join("state.new");
        let (mut last, mut seen) = (Value::Null, u64::MAX);
        while !self.link.gone() {
            let mut now = self.status();
            for c in now["calls"].as_array_mut().into_iter().flatten() {
                *c = json!({"state": c["state"], "direction": c["direction"]});
            }
            let now = json!({
                "modem": now["modem"],
                "calls": now["calls"],
                "sms": {"unread": now["sms"]["received"].as_array().map_or(0, Vec::len)},
            });
            if now != last {
                let written = fs::write(&fresh, now.to_string())
                    .and_then(|()| fs::set_permissions(&fresh, Permissions::from_mode(0o644)))
                    .and_then(|()| fs::rename(&fresh, &path));
                if written.is_err() {
                    println!("modem: the public state can't be written");
                }
                last = now;
            }
            let next = self.wait(Duration::from_secs(3600), |s| {
                (s.version != seen || self.link.gone()).then_some(s.version)
            });
            seen = next.unwrap_or(seen);
        }
        let _ = fs::remove_file(path);
    }

    fn keep(&self) {
        while !self.link.gone() {
            self.state().look = false;
            self.look();
            let mut limit = Duration::ZERO;
            if let Err(e) = self.bring_up() {
                println!("modem: the start is stuck: {e}");
                limit = self.pace.look.min(Duration::from_secs(5));
            }
            self.keep_data();
            limit = limit.max(self.until_next_look());
            self.wait(limit, |s| (s.look || self.link.gone()).then_some(()));
        }
    }

    fn until_next_look(&self) -> Duration {
        let s = self.state();
        let mut wait = self.pace.look;
        if s.stage != Stage::Running {
            wait = wait.min(Duration::from_secs(1)).min(self.pace.look);
        }
        if let Some(t) = s.data_after {
            wait = wait.min(t.saturating_duration_since(Instant::now()));
        }
        if s.data.is_some() {
            wait = wait.min(Duration::from_secs(5)); // the route needs looking after
        }
        wait.max(Duration::from_millis(20))
    }

    /// Reads the modem's state. A request that fails leaves what was known.
    fn look(&self) {
        let ask = |id| self.link.ask(id, &[], 5);
        if let Ok(sim) = ask(ids::SIM_STATUS).and_then(|b| wire::sim(&b)) {
            let was = std::mem::replace(&mut self.state().sim, sim.clone());
            if was.state != sim.state {
                println!("modem: SIM: {}", sim.state.word());
            }
        }
        if let Some(slots) = ask(ids::SLOTS).ok().and_then(|b| wire::slots(&b)) {
            self.state().slots = slots;
        }
        if let Some(on) = ask(ids::GET_RADIO).ok().and_then(|b| wire::radio_on(&b)) {
            self.state().radio = Some(on);
        }
        if let Ok((reg, tech)) = ask(ids::DATA_STATE).and_then(|b| wire::data_state(&b)) {
            let mut s = self.state();
            if (s.registration, s.tech) != (reg, tech) {
                println!("modem: network: {} {}", reg.word(), wire::tech_name(tech));
            }
            (s.registration, s.tech) = (reg, tech);
        }
        if let Ok(voice) = ask(ids::VOICE_STATE).and_then(|b| wire::voice_state(&b)) {
            let was = std::mem::replace(&mut self.state().voice, voice.on());
            if was != voice.on() {
                println!("modem: calls and texts: {}", voice.word());
            }
            self.make_room(voice.on());
        }
        if let Some(signal) = ask(ids::SIGNAL).ok().and_then(|b| wire::signal(&b)) {
            self.state().signal = signal;
        }
        let on = {
            let s = self.state();
            s.registration.on() || s.voice
        };
        let named = if on { ask(ids::OPERATOR).ok() } else { None };
        let named = named.map(|b| wire::operator(&b));
        self.change(|s| {
            s.operator = match named {
                Some((_, name)) if !name.is_empty() => name,
                // The home network often leaves its name out
                Some(_) if s.registration != Registration::Roaming => s
                    .carrier
                    .as_ref()
                    .map_or_else(String::new, |c| c.name.clone()),
                Some((number, _)) => number,
                None => String::new(),
            };
        });
    }

    /// Without this the network keeps every text to itself.
    fn make_room(&self, voice: bool) {
        if !voice {
            self.state().room = false;
        } else if !self.state().room {
            let told = self.link.ask(ids::ROOM_FOR_TEXTS, &1_u32.to_le_bytes(), 5);
            self.state().room = told.is_ok();
        }
    }

    fn hear(&self, news: &News) {
        if news.id != ids::SIGNAL_CHANGED && news.id != 0x0742 {
            self.state().heard = Some(Instant::now());
        }
        match news.id {
            ids::NEW_TEXT => self.new_text(&news.body, true),
            ids::TEXT_REPORT => self.new_text(&news.body, false),
            ids::CALL_CHANGED | ids::CALL_RING => self.change(|s| s.look_calls = true),
            ids::SIGNAL_CHANGED => {
                let signal = wire::signal(&news.body).unwrap_or(0);
                if self.state().signal != signal {
                    self.change(|s| s.signal = signal);
                }
            }
            ids::NETWORK_TIME => {
                if let Some(clock) = wire::clock(&news.body) {
                    self.change(|s| s.clock = Some(clock));
                }
            }
            ids::CARRIER_PROFILE_STATUS => {
                let status = wire::profile_status(&news.body);
                println!("modem: carrier profile: {}", status.map_or(-1, i64::from));
                self.change(|s| s.profile = status);
            }
            ids::DATA_LIST_CHANGED => self.data_changed(&news.body),
            ids::MODEM_WANTS_RESET => println!("modem: it asks for a restart; not done"),
            ids::REFUSED_BY_NETWORK => {
                println!("modem: a network turned us down");
                self.change(|s| s.look = true);
            }
            ids::SIM_CHANGED
            | ids::SLOTS_CHANGED
            | ids::NETWORK_CHANGED
            | ids::RADIO_CHANGED
            | ids::CARRIER_PROFILE_WANTED => self.change(|s| s.look = true),
            _ => {}
        }
    }

    pub fn status(&self) -> Value {
        let s = self.state();
        let on = s.registration.on() || s.voice;
        let started = matches!(s.stage, Stage::Registering | Stage::Running);
        let radio = match s.radio {
            _ if on => "on", // it says "off" to one of the two ways of asking, on or not
            Some(true) => "on",
            Some(false) if started => "off",
            _ => "unknown", // off because we haven't come to it yet
        };
        let calls: Vec<Value> = s.calls.iter().map(Call::view).collect();
        let texts: Vec<String> = s.texts.iter().map(i64::to_string).collect();
        json!({
            "modem": {
                "present": true,
                "stage": s.stage.word(),
                "radio": radio,
                "sim": {
                    "state": s.sim.state.word(),
                    "esim": s.sim.esim,
                    "no_plan": s.sim.no_plan,
                    "pin_tries": s.sim.pin_tries,
                    "slots": s.slots,
                },
                "registration": s.registration.word(),
                "voice": s.voice,
                "sms": s.voice,
                "ims": "off",
                "data": s.data.is_some(),
                "operator": s.operator,
                "tech": if on { wire::tech_name(s.tech) } else { "" },
                "signal": if on { s.signal } else { 0 },
                "network_time": s.clock.map(|c| json!({"utc": c.utc, "minutes_east": c.minutes_east})),
            },
            "calls": calls,
            "sms": {"received": texts},
            "audio": {
                "running": s.sound.is_some(),
                "mute": s.muted,
                "speaker_on": s.loud,
                "volume": s.volume,
                "speaker_available": s.sound.is_some(),
                "recording": s.sound.as_ref().is_some_and(|a| a.recording()),
                "record_available": s.sound.is_some(),
                "error": s.sound_failed,
            },
        })
    }

    /// The start is waiting for something only a person can do.
    pub fn sim_ready(&self) -> bool {
        self.state().sim.state == SimState::Ready
    }

    pub fn refused(fault: Fault) -> io::Error {
        io::Error::other(match fault {
            Fault::Refused(_) => "The modem refused that",
            Fault::Forbidden => "That is not allowed",
            _ => "The modem did not answer",
        })
    }
}
