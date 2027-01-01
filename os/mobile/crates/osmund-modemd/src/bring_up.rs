//! From a modem that has just started to a phone on its network, and its data connection after that.
//!
//! The order matters. The carrier's settings and its profile go in with the radio off; only then does the
//! radio start, with one off and on that makes it register for calls as well as data. Without the profile
//! that off and on loses 4G, so then it is left out. And once the radio has started it is never switched
//! off again, however often this service restarts.

use std::fs;
use std::io;
use std::thread::sleep;
use std::time::{Duration, Instant};

use crate::at::{Command, Reply};
use crate::carrier::{choose, name_on_sim, Carrier};
use crate::ids;
use crate::link::Fault;
use crate::service::{Service, Stage};
use crate::wire::{self, Bearer};

/// How far the radio's start came, kept until the phone restarts.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Radio {
    Untouched,
    Starting,
    Started,
}

const INTERNET: u8 = 1;

impl Service {
    fn radio_so_far(&self) -> Radio {
        match fs::read_to_string(self.run.join("radio")).as_deref() {
            Ok("started") => Radio::Started,
            Ok(_) => Radio::Starting,
            Err(_) => Radio::Untouched,
        }
    }

    fn note_radio(&self, word: &str) -> Result<(), Fault> {
        fs::write(self.run.join("radio"), word).map_err(|e| {
            println!("modem: the run folder can't be written: {e}");
            Fault::Forbidden // without the note a restart could switch the radio off
        })
    }

    /// Does what is left of the start. Harmless once all is done.
    pub fn bring_up(&self) -> Result<(), Fault> {
        if self.state().stage == Stage::Running {
            return Ok(());
        }
        if !self.sim_ready() {
            self.stage(Stage::Sim);
            return Ok(());
        }
        let known = self.state().carrier.clone();
        let carrier = match known {
            Some(c) => c,
            None => {
                let c = self.identify()?;
                self.change(|s| s.carrier = Some(c.clone()));
                c
            }
        };
        self.start_radio(&carrier)?;
        self.stage(Stage::Registering);
        if self.state().registration.on() || self.state().voice {
            println!("modem: ready");
            self.stage(Stage::Running);
        }
        Ok(())
    }

    fn stage(&self, stage: Stage) {
        if self.state().stage != stage {
            self.change(|s| s.stage = stage);
        }
    }

    /// Finds the SIM's carrier. What identifies the subscriber stays in here.
    fn identify(&self) -> Result<Carrier, Fault> {
        let application = self.state().sim.application.clone();
        let answer = self
            .link
            .ask(ids::SUBSCRIBER, &wire::named(&application), 10)?;
        let subscriber = wire::subscriber(&answer)?;
        // Some SIMs don't tell, and then the network's own settings are used
        let named = self
            .link
            .ask(ids::SIM_FILE, &ids::carrier_name_file(&application), 10)
            .map(|b| name_on_sim(&b))
            .unwrap_or_default();
        let c = choose(&self.settings, &self.vendor, &subscriber, &named);
        println!(
            "modem: carrier: {}; internet settings: {}; profile: {}",
            if c.name.is_empty() {
                "not one we know"
            } else {
                &c.name
            },
            if c.apn.is_some() {
                "yes"
            } else {
                "none, so no mobile data"
            },
            if c.manifest.is_some() { "yes" } else { "none" },
        );
        Ok(c)
    }

    /// Stays on 4G: 5G registered on this phone but carried nothing. A restart of the modem's own can undo
    /// this, so it is looked at every time.
    fn no_5g(&self) -> Result<(), Fault> {
        if self.link.ask(ids::GET_NR_MODE, &[], 8)?.first() == Some(&0) {
            return Ok(());
        }
        self.link.ask(ids::SET_NR_MODE, &[0], 30).map(|_| ())
    }

    fn start_radio(&self, carrier: &Carrier) -> Result<(), Fault> {
        let so_far = self.radio_so_far();
        if so_far == Radio::Started {
            // Only we restarted. Everything the modem was told still holds
            if let Err(e) = self.no_5g() {
                println!("modem: 5G could not be switched off: {e}");
            }
            return Ok(());
        }
        self.stage(Stage::Attach);
        // An emergency call may have switched it on already
        let was_on = so_far == Radio::Untouched && self.typed.radio() == Some(1);
        let mut in_place = false;
        if so_far == Radio::Untouched {
            if let Some(apn) = &carrier.apn {
                self.link.ask(ids::ATTACH_APN, &wire::attach(apn), 30)?;
                self.link
                    .ask(ids::DATA_PROFILE, &wire::data_profile(apn), 30)?;
            }
            let _ = self.no_5g(); // refused with the radio off on some starts, and then set below
            if let (Some(manifest), false) = (carrier.manifest, was_on) {
                in_place = self.load_profile(manifest);
            }
        }
        // From here on a restart of this service must not switch the radio off again
        self.note_radio("starting")?;
        if !was_on {
            self.radio_on(in_place)?;
        }
        self.allow_data()?;
        if let Err(e) = self.no_5g() {
            println!("modem: 5G could not be switched off: {e}");
        }
        self.note_radio("started")
    }

    /// Gives the modem its profile for this carrier. Returns whether it is in place.
    fn load_profile(&self, manifest: [u8; 20]) -> bool {
        self.state().profile = None;
        let sent = self
            .link
            .ask(ids::CARRIER_PROFILE, &wire::carrier_profile(manifest), 10);
        if let Err(e) = sent {
            println!("modem: the carrier profile was not taken: {e}");
            return false;
        }
        let status = self.wait(self.pace.profile, |s| s.profile);
        if status.is_none() {
            println!("modem: nothing was heard about the carrier profile");
        }
        status == Some(1)
    }

    fn radio_on(&self, profile: bool) -> Result<(), Fault> {
        if self.typed.radio() != Some(1)
            && !matches!(self.typed.send(Command::RadioOn), Reply::Ok(_))
        {
            return Err(Fault::Silent);
        }
        if profile {
            self.link.ask(ids::SET_RADIO, &wire::radio(false), 25)?;
            sleep(self.pace.breath);
            if let Err(e) = self.link.ask(ids::SIM_COUNT, &[1], 8) {
                println!("modem: the number of SIMs stays as it was: {e}");
            }
            self.link.ask(ids::SET_RADIO, &wire::radio(true), 25)?;
        } else if self
            .link
            .ask(ids::GET_RADIO, &[], 8)
            .map(|b| wire::radio_on(&b))
            == Ok(Some(false))
        {
            // A start that broke off between off and on
            self.link.ask(ids::SET_RADIO, &wire::radio(true), 25)?;
        }
        self.change(|s| s.radio = Some(true));
        Ok(())
    }

    fn allow_data(&self) -> Result<(), Fault> {
        self.link.ask(ids::MOBILE_DATA, &[1, 0], 8)?;
        self.link.ask(ids::SET_DATA_SERVICE, &[1], 8)?;
        match self.link.ask(ids::GET_DATA_SERVICE, &[], 8)?.first() {
            Some(1) => Ok(()),
            _ => Err(Fault::Garbled),
        }
    }

    /// An emergency call can't wait for a SIM or a carrier.
    pub fn radio_for_emergency(&self) {
        if self.state().radio != Some(true) && self.typed.radio() != Some(1) {
            println!("modem: switching the radio on for an emergency call");
            let _ = self.typed.send(Command::RadioOn);
        }
    }

    // ---- The data connection -------------------------------------------------------------------------

    fn data_wanted(&self) -> bool {
        let s = self.state();
        self.settings.data
            && s.stage == Stage::Running
            && s.registration.on()
            && (self.settings.roaming || s.registration != wire::Registration::Roaming)
            && s.carrier.as_ref().is_some_and(|c| c.apn.is_some())
    }

    pub fn keep_data(&self) {
        let have = self.state().data.clone();
        if let Some(bearer) = have {
            let roaming = self.state().registration == wire::Registration::Roaming;
            if !self.settings.data || (roaming && !self.settings.roaming) {
                self.stop_data(&bearer, "it is not wanted here");
            } else if !self.route.tend(&bearer) {
                self.stop_data(&bearer, "nothing comes back");
                self.data_later();
            }
            return;
        }
        let due = self.state().data_after.is_none_or(|t| t <= Instant::now());
        if !due || !self.data_wanted() || self.live() {
            return;
        }
        match self.connect() {
            Ok(bearer) => {
                println!("modem: mobile data is up");
                self.change(|s| {
                    s.data = Some(bearer);
                    s.data_tries = 0;
                    s.data_after = None;
                });
            }
            Err(e) => {
                println!("modem: no mobile data: {e}");
                self.data_later();
            }
        }
    }

    /// 15 seconds, then twice as long each time, up to 5 minutes.
    fn data_later(&self) {
        let again = self.pace.again;
        let mut s = self.state();
        let wait = (again * 2_u32.pow(s.data_tries.min(8))).min(Duration::from_secs(300));
        s.data_tries += 1;
        s.data_after = Some(Instant::now() + wait);
    }

    fn stop_data(&self, bearer: &Bearer, why: &str) {
        println!("modem: mobile data stops: {why}");
        let _ = self.link.ask(ids::STOP_DATA, &[bearer.cid, 0], 30);
        self.route.clear();
        self.change(|s| s.data = None);
    }

    fn connect(&self) -> io::Result<Bearer> {
        let ours = |list: Vec<Bearer>| list.into_iter().find(|b| b.cid == INTERNET && b.active);
        let list = self.link.ask(ids::DATA_LIST, &[], 8);
        let list = list
            .and_then(|b| wire::bearers(&b))
            .map_err(Self::refused)?;
        // One that is up already was made before this service restarted: it stays
        let bearer = match ours(list) {
            Some(b) if b.address.is_some() => {
                println!("modem: the data connection from before is still up");
                b
            }
            Some(b) => {
                let _ = self.link.ask(ids::STOP_DATA, &[b.cid, 0], 30);
                return Err(io::Error::other(
                    "a connection without an address was there",
                ));
            }
            None => self.new_connection()?,
        };
        self.route.set(&bearer)?;
        Ok(bearer)
    }

    fn new_connection(&self) -> io::Result<Bearer> {
        // The modem registers again right after data is allowed, and refuses a connection meanwhile
        let quiet = self.pace.quiet;
        self.settle(quiet, quiet * 7);
        let (apn, tech) = {
            let s = self.state();
            (s.carrier.as_ref().and_then(|c| c.apn.clone()), s.tech)
        };
        let apn = apn.ok_or_else(|| io::Error::other("no internet settings for this SIM"))?;
        let answer = self
            .link
            .ask(ids::START_DATA, &wire::start_data(INTERNET, tech, &apn), 45)
            .map_err(Self::refused)?;
        let b = wire::bearer(&answer).map_err(Self::refused)?;
        if b.failed != 0 || !b.active || b.cid != INTERNET || b.address.is_none() {
            return Err(io::Error::other(format!(
                "the network refused it ({})",
                b.failed
            )));
        }
        Ok(b)
    }

    /// Waits until the modem has said nothing that matters for `quiet`, at most `limit`.
    fn settle(&self, quiet: Duration, limit: Duration) {
        let end = Instant::now() + limit;
        loop {
            let now = Instant::now();
            let heard = self.state().heard;
            let left = heard.map_or(Duration::ZERO, |t| {
                (t + quiet).saturating_duration_since(now)
            });
            if left.is_zero() || now >= end {
                return;
            }
            sleep(left.min(end - now));
        }
    }

    pub fn data_changed(&self, body: &[u8]) {
        let (Some(have), Ok(list)) = (self.state().data.clone(), wire::bearers(body)) else {
            return;
        };
        match list.into_iter().find(|b| b.cid == have.cid) {
            Some(b) if b.active && b.address == have.address && b.servers == have.servers => {}
            Some(b) if b.active && b.address.is_some() => {
                println!("modem: the data connection has a new address");
                if self.route.set(&b).is_ok() {
                    self.change(|s| s.data = Some(b));
                }
            }
            _ => {
                println!("modem: the network ended the data connection");
                self.route.clear();
                self.change(|s| {
                    s.data = None;
                    s.data_after = Some(Instant::now() + self.pace.quiet);
                    s.look = true;
                });
            }
        }
    }
}
