//! Ordinary phone calls. The modem's own list of calls says what is true; we ask for it once a second
//! while there is a call.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use crate::at::{may_dial, Command, Reply};
use crate::ids;
use crate::link::hold;
use crate::recording;
use crate::service::Service;
use crate::store::now;
use crate::wire::{self, CallState, ModemCall};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Call {
    pub id: String,
    pub number: String,
    pub incoming: bool,
    /// `None` is over
    pub state: Option<CallState>,
    pub since: i64,
    pub failed: bool,
    /// The modem's number for it, once it lists the call
    pub index: Option<u8>,
}

/// A new call may take this long to appear in the modem's list, in seconds
const GRACE: i64 = 25;

impl Call {
    fn new(number: &str, incoming: bool, state: CallState, index: Option<u8>) -> Self {
        // Never used twice, also not after a restart: the app keeps calls by this
        let id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        Self {
            id: id.to_string(),
            number: number.into(),
            incoming,
            state: Some(state),
            since: now(),
            failed: false,
            index,
        }
    }

    pub fn view(&self) -> Value {
        json!({
            "id": self.id,
            "number": self.number,
            "direction": if self.incoming { "incoming" } else { "outgoing" },
            "state": self.state.map_or("terminated", CallState::word),
            "since": self.since,
            "reason": if self.failed { "error" } else { "" },
        })
    }

    fn become_(&mut self, state: Option<CallState>) {
        if self.state != state {
            self.state = state;
            self.since = now();
        }
    }
}

fn wrong(what: &str) -> io::Error {
    io::Error::other(what)
}

/// Brings our calls in line with the modem's list.
fn match_up(calls: &mut Vec<Call>, list: &[ModemCall], now: i64) {
    let mut left: Vec<&ModemCall> = list.iter().collect();
    for call in calls.iter_mut().filter(|c| c.state.is_some()) {
        let at = left.iter().position(|m| match call.index {
            Some(i) => m.index == i && m.incoming == call.incoming,
            None => !m.incoming && !call.incoming,
        });
        if let Some(at) = at {
            let m = left.remove(at);
            call.index = Some(m.index);
            call.become_(Some(m.state));
            if call.number.is_empty() {
                call.number.clone_from(&m.number);
            }
        } else if call.index.is_some() || now - call.since >= GRACE {
            call.become_(None);
        }
    }
    for m in left {
        calls.push(Call::new(&m.number, m.incoming, m.state, Some(m.index)));
    }
}

impl Service {
    pub fn live(&self) -> bool {
        self.state().calls.iter().any(|c| c.state.is_some())
    }

    pub fn follow_calls(&self) {
        self.poll_calls(); // there may be one from before a restart
        if !self.live() {
            osmund_sound::voice::tidy();
        }
        while !self.link.gone() {
            let limit = if self.live() {
                self.pace.call
            } else {
                Duration::from_secs(3600)
            };
            self.wait(limit, |s| {
                (std::mem::take(&mut s.look_calls) || self.link.gone()).then_some(())
            });
            self.fit_sound(); // before the list: the modem can be slow to give it just then
            self.poll_calls();
        }
    }

    fn poll_calls(&self) {
        let list = self.link.ask(ids::CALLS, &[], 5);
        let Ok(list) = list.and_then(|b| wire::calls(&b)) else {
            return; // it doesn't always answer while it changes from 4G to 2G for a call
        };
        let (before, after) = self.change(|s| {
            let before = s.calls.clone();
            match_up(&mut s.calls, &list, now());
            if s.calls != before {
                self.keep_calls(&s.calls);
            }
            (before, s.calls.clone())
        });
        for c in &after {
            let was = before.iter().find(|b| b.id == c.id).map(|b| b.state);
            if was != Some(c.state) {
                println!("modem: a call: {}", c.state.map_or("over", CallState::word));
            }
        }
        self.fit_sound();
    }

    /// Notes the calls before anyone hears of a change: after a restart each must still have the name the
    /// app knows it by. Numbers are in this file, so it is private and in memory only.
    fn keep_calls(&self, calls: &[Call]) {
        let list: Vec<Value> = calls
            .iter()
            .filter(|c| c.state.is_some())
            .map(|c| {
                let mut v = c.view();
                v["index"] = json!(c.index);
                v
            })
            .collect();
        let path = self.run.join("calls.json");
        let written = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(path)
            .and_then(|mut f| f.write_all(json!(list).to_string().as_bytes()));
        if written.is_err() {
            println!("modem: the calls could not be noted");
        }
    }

    /// Calls that ran when this service stopped keep their names, or are over.
    pub fn restore_calls(&self) {
        let list = fs::read_to_string(self.run.join("calls.json")).unwrap_or_default();
        let list: Vec<Value> = serde_json::from_str(&list).unwrap_or_default();
        let text = |v: &Value| v.as_str().unwrap_or("").to_string();
        self.state().calls = list
            .iter()
            .map(|v| Call {
                id: text(&v["id"]),
                number: text(&v["number"]),
                incoming: v["direction"] == "incoming",
                state: Some(CallState::Active), // the first look puts this right
                since: v["since"].as_i64().unwrap_or_else(now),
                failed: false,
                index: v["index"].as_u64().map(|i| i as u8),
            })
            .collect();
    }

    /// Sound runs while a call is under way, not while one only rings here. When the speakers' protection
    /// starts again in the middle of a call, the sound card is a new one, and the call gets its sound back
    /// as it was.
    fn fit_sound(&self) {
        let needed = self.state().calls.iter().any(|c| {
            matches!(
                c.state,
                Some(
                    CallState::Active | CallState::Held | CallState::Dialling | CallState::Calling
                )
            )
        });
        // Taken out first: ending it takes a moment, and nobody should wait for the state meanwhile
        let done = {
            let mut s = self.state();
            if s.sound.as_ref().is_some_and(|a| !needed || !a.works()) {
                s.sound.take()
            } else {
                None
            }
        };
        if done.is_some() {
            if needed {
                println!("modem: this call has lost its sound");
            }
            drop(done);
            self.change(|_| ());
        }
        if !needed {
            let mut s = self.state();
            let was = !s.sound_failed.is_empty() || s.muted || s.loud;
            s.sound_failed.clear();
            s.sound_tried = None;
            (s.muted, s.loud) = (false, false);
            drop(s);
            if was {
                self.change(|_| ());
            }
            return;
        }
        let (volume, loud, muted) = {
            let mut s = self.state();
            let again = self.pace.call * 2;
            if s.sound.is_some()
                || !self.settings.call_sound
                || s.sound_tried.is_some_and(|t| t.elapsed() < again)
            {
                return;
            }
            s.sound_tried = Some(Instant::now());
            (s.volume, s.loud, s.muted)
        };
        let made = (self.sound)(volume).and_then(|mut sound| {
            if muted {
                sound.mute(true)?;
            }
            if loud {
                sound.loudness(true, volume)?;
            }
            Ok(sound)
        });
        match made {
            Ok(sound) => self.change(|s| {
                s.sound = Some(sound);
                s.sound_failed.clear();
            }),
            Err(e) => {
                let e = e.to_string();
                if self.state().sound_failed != e {
                    println!("modem: this call has no sound: {e}");
                    self.change(|s| s.sound_failed = e);
                }
            }
        }
    }

    pub fn kept_volume(&self) -> u8 {
        fs::read_to_string(self.keep.join("call-volume"))
            .ok()
            .and_then(|t| t.trim().parse().ok())
            .map_or(100, |v: u8| v.min(100))
    }

    /// For this call and every later one.
    pub fn set_volume(&self, volume: u8) -> io::Result<()> {
        let volume = volume.min(100);
        let path = self.keep.join("call-volume");
        let fresh = path.with_extension("new");
        fs::write(&fresh, volume.to_string())?;
        fs::rename(&fresh, &path)?;
        self.change(|s| {
            s.volume = volume;
            let loud = s.loud;
            match &mut s.sound {
                Some(sound) => sound.loudness(loud, volume),
                None => Ok(()),
            }
        })
    }

    /// `gave_up` tells whether whoever asked has stopped waiting: then the call must not start later.
    pub fn dial(&self, typed: &str, gave_up: &dyn Fn() -> bool) -> io::Result<String> {
        let number: String = typed
            .chars()
            .filter(|c| !" ().-\u{a0}".contains(*c))
            .collect();
        if !may_dial(&number) {
            return Err(wrong("That is not a number this phone can call"));
        }
        let emergency = matches!(number.as_str(), "999" | "112");
        let _one = hold(&self.calling);
        if emergency {
            if self.live() {
                self.typed.send(Command::HangUp);
            }
            self.radio_for_emergency();
        } else if self.live() {
            return Err(wrong("End the call you are in first"));
        } else if !self.state().voice {
            return Err(wrong("No service for calls"));
        }
        // An emergency call goes out however long the radio took to come on
        if !emergency && gave_up() {
            return Err(wrong("Not called"));
        }
        let call = Call::new(&number, false, CallState::Dialling, None);
        let id = call.id.clone();
        self.change(|s| {
            s.calls.push(call);
            self.keep_calls(&s.calls);
        });
        // The call first: setting up its sound would only delay it
        let reply = self.typed.send(Command::Dial(&number));
        if reply == Reply::No {
            self.change(|s| {
                for c in s.calls.iter_mut().filter(|c| c.id == id) {
                    c.become_(None);
                    c.failed = true;
                }
            });
            return Err(wrong("The network did not take the call"));
        }
        // No answer is not a no: the list of calls will tell
        self.change(|s| s.look_calls = true);
        Ok(id)
    }

    fn find(&self, id: &str) -> io::Result<Call> {
        let s = self.state();
        let call = s.calls.iter().find(|c| c.id == id);
        call.cloned()
            .ok_or_else(|| wrong("That call is no longer there"))
    }

    pub fn answer(&self, id: &str) -> io::Result<()> {
        let _one = hold(&self.calling);
        match self.find(id)?.state {
            Some(CallState::Ringing) => self.order(Command::Answer),
            Some(CallState::Waiting) => self.order(Command::SwapCalls),
            Some(CallState::Active) => Ok(()), // answered twice
            _ => Err(wrong("That call is not ringing")),
        }
    }

    pub fn hang_up(&self, id: &str) -> io::Result<()> {
        let _one = hold(&self.calling);
        let call = self.find(id)?;
        let others = self
            .state()
            .calls
            .iter()
            .filter(|c| c.state.is_some())
            .count()
            > 1;
        match call.state {
            None => Ok(()),
            // The plain way would end the call that is being held to the ear
            Some(CallState::Waiting | CallState::Held) if others => self.order(Command::DropOther),
            Some(_) => self.order(Command::HangUp),
        }
    }

    fn order(&self, command: Command) -> io::Result<()> {
        let reply = self.typed.send(command);
        self.change(|s| s.look_calls = true);
        match reply {
            Reply::Ok(_) => Ok(()),
            Reply::Silent => Err(wrong("The modem did not answer")),
            _ => Err(wrong("The modem refused that")),
        }
    }

    pub fn forget_call(&self, id: &str) -> io::Result<()> {
        if self.find(id)?.state.is_some() {
            return Err(wrong("That call is not over"));
        }
        self.change(|s| s.calls.retain(|c| c.id != id));
        Ok(())
    }

    pub fn tones(&self, id: &str, keys: &str) -> io::Result<()> {
        if self.find(id)?.state != Some(CallState::Active) {
            return Err(wrong("There is no call to send tones to"));
        }
        if keys.is_empty() || keys.len() > 32 {
            return Err(wrong("Those are not tones"));
        }
        let gap = if self.pace.call >= Duration::from_secs(1) {
            Duration::from_millis(80)
        } else {
            Duration::from_millis(5)
        };
        for (i, k) in keys.chars().enumerate() {
            if i > 0 {
                std::thread::sleep(gap);
            }
            let reply = match self.typed.send(Command::Tone(k)) {
                Reply::Ok(s) => Reply::Ok(s),
                Reply::No => match self.typed.send(Command::ToneUnquoted(k)) {
                    Reply::Ok(s) => Reply::Ok(s),
                    Reply::No => self.typed.send(Command::ToneBare(k)),
                    other => other,
                },
                other => other,
            };
            if !matches!(reply, Reply::Ok(_)) {
                println!("modem: a DTMF tone was refused");
                return Err(wrong("The modem refused that tone"));
            }
        }
        Ok(())
    }

    /// `user` is who asked, for a recording's place.
    pub fn sound_switch(&self, what: &str, on: bool, user: u32) -> io::Result<()> {
        let mut s = self.state();
        let volume = s.volume;
        let sound = s
            .sound
            .as_mut()
            .ok_or_else(|| wrong("No call has sound now"))?;
        // What is shown is what the sound card has taken, never what was asked
        match what {
            "mute" => {
                let done = sound.mute(on);
                s.muted = done.is_ok() && on;
                done?;
            }
            "speaker" => {
                sound.loudness(on, volume)?;
                s.loud = on;
            }
            "record" if !on => sound.stop_recording(),
            "record" if sound.recording() => {}
            "record" => sound.record(recording::file_for(user)?)?,
            _ => return Err(wrong("That is not a sound switch")),
        }
        drop(s);
        self.change(|_| ());
        Ok(())
    }

    /// Before this service stops: nobody could end the call any more.
    pub fn end_calls(&self) {
        if self.live() {
            self.typed.send(Command::HangUp);
        }
        let sound = self.change(|s| s.sound.take());
        drop(sound);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed(index: u8, state: CallState, incoming: bool) -> ModemCall {
        ModemCall {
            index,
            state,
            incoming,
            number: "+447700900123".into(),
        }
    }

    #[test]
    fn calls_follow_the_modems_list() {
        let mut calls = vec![Call::new("999", false, CallState::Dialling, None)];
        let start = calls[0].since;
        match_up(&mut calls, &[], start + 5);
        assert_eq!(calls[0].state, Some(CallState::Dialling));
        match_up(
            &mut calls,
            &[listed(1, CallState::Active, false)],
            start + 6,
        );
        assert_eq!(
            (calls[0].state, calls[0].index),
            (Some(CallState::Active), Some(1))
        );
        assert_eq!(calls[0].number, "999");
        let both = [
            listed(2, CallState::Waiting, true),
            listed(1, CallState::Active, false),
        ];
        match_up(&mut calls, &both, start + 7);
        assert_eq!((calls.len(), calls[1].incoming), (2, true));
        match_up(&mut calls, &both[..1], start + 8);
        assert_eq!(
            (calls[0].state, calls[1].state),
            (None, Some(CallState::Waiting))
        );
        match_up(&mut calls, &[], start + 9);
        assert!(calls.iter().all(|c| c.state.is_none()));
    }

    #[test]
    fn a_call_that_never_shows_up_ends() {
        let mut calls = vec![Call::new("112", false, CallState::Dialling, None)];
        let later = calls[0].since + GRACE;
        match_up(&mut calls, &[], later);
        assert_eq!(calls[0].state, None);
    }
}
