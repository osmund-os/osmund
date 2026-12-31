//! Stays running: follows the modem, stores what happens, and keeps `telephony.json` true for the shell.

use std::cell::Cell;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::net::UnixDatagram;
use std::os::unix::process::parent_id;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::bell::Bell;
use crate::commands::{alive, ask_outcome};
use crate::modem::{Call, CallState, Modem, Sim, Status};
use crate::store::{Places, Store};
use crate::{Problem, Result};

/// What the modem can do right now, in plain words. `None` is no modem at all.
pub fn service(status: Option<&Status>) -> Value {
    let Some(s) = status else {
        return json!({"present": false, "calls": false, "texts": false, "short": "No modem",
                      "text": "No modem. Calls and texts are not available", "signal": 0});
    };
    let works = s.can_call || s.can_text;
    let wrong = if !s.radio_on {
        Some("The phone's radio is off")
    } else {
        match s.sim {
            Sim::Absent => Some("No SIM card"),
            Sim::NeedsPin => Some("The SIM card is locked with a PIN"),
            Sim::NeedsPuk => Some("The SIM card is blocked and needs its PUK"),
            Sim::Refused => Some("The SIM card does not work in this phone"),
            _ if works || s.registered => None,
            _ if s.starting => Some("The modem is starting"),
            _ => Some("No service"),
        }
    };
    let (short, text) = match (wrong, s.can_call, s.can_text) {
        (Some(w), false, false) => (w.into(), format!("{w}. Calls and texts are not available")),
        (Some(w), ..) => (w.into(), w.into()),
        (None, false, false) => {
            let w = "Connected, but calls and texts are not ready yet";
            (w.into(), w.into())
        }
        (None, false, true) => (
            "Texts only".into(),
            "Texts only. Calls are not ready yet".into(),
        ),
        (None, true, false) => (
            "Calls only".into(),
            "Calls only. Texts are not ready yet".into(),
        ),
        (None, true, true) => {
            let parts = [s.operator.as_str(), s.tech.as_str()];
            let known: Vec<&str> = parts.into_iter().filter(|p| !p.is_empty()).collect();
            let words = if known.is_empty() {
                "Ready".to_string()
            } else {
                known.join(" · ")
            };
            (words.clone(), words)
        }
    };
    json!({"present": true, "calls": s.can_call, "texts": s.can_text, "short": short, "text": text, "signal": s.signal})
}

/// The state file. No message text goes in here: the lock screen reads it too.
fn picture(
    store: &Store,
    status: Option<&Status>,
    arrived: Option<&(i64, String)>,
) -> Result<Value> {
    let mut calls: Vec<&Call> = status.map_or_else(Vec::new, |s| s.live().collect());
    calls.sort_by_key(|c| match c.state {
        CallState::Active => 0,
        CallState::Dialling | CallState::Calling => 1,
        CallState::Held => 2,
        CallState::Ringing => 3,
        _ => 4,
    });
    let view = |c: Option<&&Call>| -> Result<Value> {
        let Some(c) = c else { return Ok(Value::Null) };
        let mut v = store.who(&c.number)?;
        v["id"] = json!(c.id);
        v["incoming"] = json!(c.incoming);
        v["state"] = json!(c.state.word());
        v["ringing"] = json!(c.state.rings_here());
        v["answered"] = json!(store.answered(&c.id)?);
        Ok(v)
    };
    let sound = status.map(|s| s.sound).unwrap_or_default();
    let (unread, missed, rev) = store.counts()?;
    Ok(json!({
        "modem": service(status),
        "call": view(calls.first())?,
        "waiting": view(calls.get(1))?,
        "audio": {"running": sound.running, "muted": sound.muted, "can_mute": sound.can_mute,
                  "speaker": sound.speaker, "can_speaker": sound.can_speaker,
                  "recording": sound.recording, "can_record": sound.can_record},
        "ended": store.last_ended()?,
        "unread": unread,
        "missed": missed,
        "arrived": arrived.map(|(id, name)| json!({"id": id, "name": name})),
        "rev": rev,
    }))
}

enum Event {
    Status(Box<Status>),
    /// The modem has gone, or was never there
    Gone,
    Changed,
    Silence,
}

struct Watch<M> {
    modem: Arc<M>,
    store: Store,
    bell: Bell,
    status: Option<Status>,
    said: Value,
    arrived: Option<(i64, String)>,
    ringing: Option<(String, &'static str)>,
    /// A call whose ringing was turned off
    quiet: Option<String>,
    fetch_again: Option<Instant>,
}

pub fn run<M: Modem + Send + Sync + 'static>(modem: M, places: &Places) -> Result<()> {
    let broken = |what: &str| Problem::Said(format!("{what} can't be used"));
    let lock = File::create(places.runtime.join("telephony.lock"))
        .map_err(|_| broken("The runtime folder"))?;
    if lock.try_lock().is_err() {
        return Err(Problem::Said("Something else is already watching".into()));
    }
    let _ = fs::remove_file(places.wake());
    let wake = UnixDatagram::bind(places.wake()).map_err(|_| broken("The runtime folder"))?;
    let (send, events) = channel();
    let modem = Arc::new(modem);
    listen(wake, send.clone());
    follow(Arc::clone(&modem), send);
    let mut watch = Watch {
        modem,
        store: Store::open(places)?,
        bell: Bell::new(&places.runtime),
        status: None,
        said: Value::Null,
        arrived: None,
        ringing: None,
        quiet: None,
        fetch_again: None,
    };
    watch.go(&events)
}

fn listen(wake: UnixDatagram, send: Sender<Event>) {
    thread::spawn(move || {
        let mut word = [0; 16];
        while let Ok(n) = wake.recv(&mut word) {
            let event = if &word[..n] == b"silence" {
                Event::Silence
            } else {
                Event::Changed
            };
            if send.send(event).is_err() {
                return;
            }
        }
    });
}

/// Keeps a line to the modem open, and opens it again when it drops.
fn follow<M: Modem + Send + Sync + 'static>(modem: Arc<M>, send: Sender<Event>) {
    thread::spawn(move || {
        let heard = Cell::new(true);
        loop {
            let _ = modem.follow(&mut |s| {
                heard.set(true);
                send.send(Event::Status(Box::new(s))).is_ok()
            });
            if heard.replace(false) && send.send(Event::Gone).is_err() {
                return;
            }
            thread::sleep(Duration::from_secs(1));
        }
    });
}

impl<M: Modem> Watch<M> {
    fn go(&mut self, events: &Receiver<Event>) -> Result<()> {
        let parent = parent_id();
        loop {
            // With nothing happening, only a look now and then at whether the shell is still there
            let mut wait = Duration::from_secs(30);
            if let Some(t) = self.fetch_again {
                wait = wait.min(t.saturating_duration_since(Instant::now()));
            }
            if let Some(t) = self.bell.wait() {
                wait = wait.min(t);
            }
            match events.recv_timeout(wait) {
                Ok(Event::Status(s)) => self.heard(*s)?,
                Ok(Event::Gone) => self.gone()?,
                Ok(Event::Changed) => self.tell()?,
                Ok(Event::Silence) => {
                    self.quiet = self.ringing.as_ref().map(|r| r.0.clone());
                    self.tell()?;
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
            }
            self.bell.tick();
            if self.fetch_again.is_some_and(|t| t <= Instant::now()) {
                self.fetch()?;
            }
            if parent_id() != parent {
                return Ok(());
            }
        }
    }

    fn heard(&mut self, status: Status) -> Result<()> {
        let joined = self.status.is_none();
        let texts = status.texts_waiting;
        let over = self.store.note_calls(&status)?;
        self.status = Some(status);
        self.tell()?; // a ringing call shows before anything slower is done
        if joined {
            println!("telephony: following the modem");
            for t in self.store.still_sending()? {
                if !alive(t.sender) {
                    let _ = ask_outcome(&self.store, &*self.modem, &t);
                }
            }
        }
        for id in over {
            // It is in the store. If this fails, the next status lists it again
            let _ = self.modem.forget(&id);
        }
        if texts {
            self.fetch()?;
        }
        Ok(())
    }

    fn gone(&mut self) -> Result<()> {
        if self.status.take().is_some() {
            println!("telephony: the modem has gone");
        }
        self.tell()
    }

    /// Moves texts from the modem to the store: on our disk first, off the modem second. One that was
    /// stored but not removed is known by its id, so it never shows twice.
    fn fetch(&mut self) -> Result<()> {
        self.fetch_again = None;
        let mut new = 0;
        let moved = self.modem.texts().and_then(|texts| {
            for t in &texts {
                new += i32::from(self.store.keep_text(t)?);
                self.modem.drop_text(&t.id)?;
            }
            Ok(())
        });
        if let Err(e) = moved {
            let store = matches!(e, Problem::Store(_));
            if store {
                println!("telephony: a text could not be stored, so the modem keeps it");
            }
            self.fetch_again =
                Some(Instant::now() + Duration::from_secs(if store { 30 } else { 3 }));
        }
        if new > 0 {
            println!("telephony: texts stored: {new}");
            self.arrived = self.store.newest_text()?;
            if self.said["call"].is_null() {
                self.bell.text();
            }
        }
        self.tell()
    }

    fn tell(&mut self) -> Result<()> {
        let state = picture(&self.store, self.status.as_ref(), self.arrived.as_ref())?;
        if state != self.said {
            let path = self.store.places.state();
            let fresh = path.with_extension("new");
            let written = OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(&fresh)
                .and_then(|mut f| writeln!(f, "{state}"))
                .and_then(|()| fs::rename(&fresh, &path));
            if written.is_err() {
                return Err(Problem::Said("The state file can't be written".into()));
            }
            self.said = state;
        }
        self.ring();
        Ok(())
    }

    fn ring(&mut self) {
        let call = &self.said["call"];
        // What should be heard now, and for which call
        let want = call["id"].as_str().and_then(|id| {
            let sound = match call["state"].as_str() {
                _ if call["ringing"] == true => "ring",
                Some("dialling") => "dial",
                Some("calling") => "far",
                _ => return None,
            };
            Some((String::from(id), sound))
        });
        let hushed = want
            .as_ref()
            .is_some_and(|(id, sound)| *sound == "ring" && Some(id) == self.quiet.as_ref());
        if want.is_none() || hushed {
            if self.ringing.take().is_some() {
                self.bell.stop();
            }
        } else if want != self.ringing {
            match want.as_ref().map(|w| w.1) {
                Some("ring") => self.bell.ring(),
                Some("dial") => self.bell.connecting(),
                _ => self.bell.far_ring(),
            }
            self.ringing = want;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modem::Sound;

    #[test]
    fn the_service_line_says_what_is_true() {
        let mut s = Status {
            starting: false,
            radio_on: true,
            sim: Sim::Ready,
            registered: true,
            can_call: true,
            can_text: true,
            operator: "EE".into(),
            tech: "LTE".into(),
            signal: 60,
            calls: vec![],
            sound: Sound::default(),
            texts_waiting: false,
        };
        assert_eq!(service(Some(&s))["text"], "EE · LTE");
        s.can_call = false;
        assert_eq!(
            service(Some(&s))["text"],
            "Texts only. Calls are not ready yet"
        );
        s.can_text = false;
        assert_eq!(
            service(Some(&s))["text"],
            "Connected, but calls and texts are not ready yet"
        );
        s.registered = false;
        assert_eq!(service(Some(&s))["short"], "No service");
        s.sim = Sim::Absent;
        assert_eq!(
            service(Some(&s))["text"],
            "No SIM card. Calls and texts are not available"
        );
        assert_eq!(service(None)["present"], false);
    }
}
