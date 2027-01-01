//! Stays running: rings on time, and keeps `clock.json` true for the shell.
//!
//! It sleeps on a kernel timer set for the very next thing due, so nothing wakes the phone in between.
//! That timer also goes off when somebody sets the clock. Other things that wake it: a request, a new
//! time zone, and the shell ending.

use std::fs::{self, File};
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixDatagram;
use std::os::unix::process::parent_id;
use std::time::Duration;

use rustix::event::{poll, PollFd, PollFlags, Timespec};
use rustix::fs::inotify;
use rustix::process::{pidfd_open, Pid, PidfdFlags};
use rustix::time::{
    timerfd_create, timerfd_settime, Itimerspec, TimerfdClockId, TimerfdFlags, TimerfdTimerFlags,
};
use serde_json::Value;

use crate::commands::{by_word, local_zone};
use crate::model::{Data, Moment};
use crate::sound::Bell;
use crate::store::{now, peek, replace, Places, Store};
use crate::zone::{local_name, Zone};
use crate::{Problem, Result};

/// While something rings, how often to look whether a call has started or ended.
const LOOK: Duration = Duration::from_secs(1);

struct Watch {
    places: Places,
    bell: Bell,
    data: Data,
    zone: Zone,
    said: Value,
    /// The last time given to the root helper, in seconds
    next: Option<i64>,
    /// Which rings have had their one note during a call
    whispered: Vec<(crate::model::Kind, u32)>,
    in_call: bool,
    /// The clock minus the time since the start. Kept, so that rounding never looks like a change
    skew: i64,
}

pub fn run(places: &Places) -> Result<()> {
    let broken = |what: &str| Problem(format!("{what} can't be used"));
    let runtime = || broken("The runtime folder");
    let lock = File::create(places.runtime.join("clock.lock")).map_err(|_| runtime())?;
    if lock.try_lock().is_err() {
        return Err(Problem("Something else is already watching".into()));
    }
    let _ = fs::remove_file(places.wake());
    let wake = UnixDatagram::bind(places.wake()).map_err(|_| runtime())?;
    wake.set_nonblocking(true).map_err(|_| runtime())?;
    let timer = timerfd_create(
        TimerfdClockId::Realtime,
        TimerfdFlags::NONBLOCK | TimerfdFlags::CLOEXEC,
    )
    .map_err(|_| broken("The kernel's timer"))?;
    let places_changed = zone_changes();
    let parent = parent_id();
    let shell = i32::try_from(parent)
        .ok()
        .and_then(Pid::from_raw)
        .and_then(|p| pidfd_open(p, PidfdFlags::empty()).ok());
    // It can have ended before we could look
    if parent_id() != parent {
        return Ok(());
    }
    let mut watch = Watch {
        places: places.clone(),
        bell: Bell::new(&places.runtime),
        data: Data::default(),
        zone: Zone::utc(),
        said: Value::Null,
        next: None,
        whispered: vec![],
        in_call: false,
        skew: 0,
    };
    watch.data.rev = u64::MAX;
    watch.go(&wake, &timer, places_changed.as_ref(), shell.as_ref())
}

/// Tells when /etc/localtime is replaced, which is how the time zone is set.
fn zone_changes() -> Option<OwnedFd> {
    let fd = inotify::init(inotify::CreateFlags::NONBLOCK | inotify::CreateFlags::CLOEXEC).ok()?;
    let link = std::env::var_os("OSMUND_LOCALTIME").unwrap_or_else(|| "/etc/localtime".into());
    let folder = std::path::Path::new(&link).parent()?.to_path_buf();
    let what = inotify::WatchFlags::CREATE | inotify::WatchFlags::MOVED_TO;
    inotify::add_watch(&fd, &folder, what).ok()?;
    Some(fd)
}

impl Watch {
    fn go(
        &mut self,
        wake: &UnixDatagram,
        timer: &OwnedFd,
        zones: Option<&OwnedFd>,
        shell: Option<&OwnedFd>,
    ) -> Result<()> {
        loop {
            let at = self.look()?;
            // With nothing due it still waits for something, or it would not hear the clock being set
            let at = at.unwrap_or_else(|| self.time().wall + 30 * 86_400_000);
            let when = Itimerspec {
                it_interval: span(0),
                it_value: span(at.max(1)),
            };
            let flags = TimerfdTimerFlags::ABSTIME | TimerfdTimerFlags::CANCEL_ON_SET;
            timerfd_settime(timer, flags, &when)
                .map_err(|_| Problem("The kernel's timer can't be set".into()))?;

            let mut wait = self.bell.wait();
            if !self.data.rings.is_empty() {
                wait = Some(wait.map_or(LOOK, |w| w.min(LOOK)));
            }
            let wait = wait.map(|d| span(i64::try_from(d.as_millis()).unwrap_or(0) + 1));
            let mut fds = vec![
                PollFd::new(wake, PollFlags::IN),
                PollFd::new(timer, PollFlags::IN),
            ];
            fds.extend(shell.map(|f| PollFd::new(f, PollFlags::IN)));
            fds.extend(zones.map(|f| PollFd::new(f, PollFlags::IN)));
            match poll(&mut fds, wait.as_ref()) {
                Ok(_) | Err(rustix::io::Errno::INTR) => {}
                Err(_) => return Err(Problem("Waiting failed".into())),
            }
            if shell.is_some() && !fds[2].revents().is_empty() {
                return Ok(());
            }
            let mut old = [0; 4096];
            if rustix::io::read(timer, &mut old[..8]) == Err(rustix::io::Errno::CANCELED) {
                self.data.clock_set();
                self.skew = 0;
            }
            if let Some(z) = zones {
                while rustix::io::read(z, &mut old).is_ok_and(|n| n > 0) {}
            }
            let mut word = [0; 32];
            while let Ok(n) = wake.recv(&mut word) {
                let word = String::from_utf8_lossy(&word[..n]).into_owned();
                let now = self.time();
                by_word(&mut self.data, &word, &now);
                if self.bell.rings() {
                    continue;
                }
                match word.strip_prefix("try ") {
                    Some(sound) => self.bell.sample(sound),
                    None if word == "quiet" => self.bell.stop(),
                    None => {}
                }
            }
            self.bell.tick();
        }
    }

    fn time(&mut self) -> Moment {
        let mut t = now();
        if (t.wall - t.up - self.skew).abs() > 50 {
            self.skew = t.wall - t.up;
        }
        t.up = t.wall - self.skew;
        t
    }

    /// Does what is due, tells the shell, and gives the next time to look.
    fn look(&mut self) -> Result<Option<i64>> {
        let was_in_call = self.in_call;
        let now = self.time();
        if let Some(d) = peek(&self.places).filter(|d| d.rev != self.data.rev) {
            self.data = d;
        }
        // A request can hold the store while it waits for a slow disk. An alarm does not wait for that
        let Some(mut store) = Store::try_open(&self.places)? else {
            self.ring_ahead(&now);
            let at = self.data.wake_at(&now, &self.zone, self.in_call);
            let soon = now.wall + 50;
            return Ok(Some(at.map_or(soon, |a| a.clamp(now.wall + 1, soon))));
        };
        store.go_on_from(std::mem::take(&mut self.data));
        let name = local_name();
        if self.zone.name != name {
            self.zone = local_zone();
        }
        let data = &mut store.data;
        if data.zone != self.zone.name {
            if let Some(old) = Zone::load(&data.zone) {
                data.tick(&now, &old, false);
            }
            data.zone_set(&now, &self.zone.name);
        }
        data.tick(&now, &self.zone, was_in_call);
        // Only asked while it matters
        self.in_call = !data.rings.is_empty() && on_call(&self.places);
        if was_in_call && !self.in_call {
            // The call is over: now it rings properly, for as long as any other
            for r in &mut data.rings {
                r.began = now.clone();
            }
        }
        // The sound and the screen first: a slow disk must not make an alarm late
        self.data = store.data.clone();
        self.sound();
        self.tell(&now);
        // Ringing matters more than a full disk; the next look tries again
        if let Err(e) = store.save() {
            eprintln!("clock: {e}");
        }
        self.data.rev = store.data.rev;
        drop(store);
        let at = self.data.wake_at(&now, &self.zone, self.in_call);
        let zones = self.data.cities.iter().filter_map(|c| Zone::load(c));
        let s = now.wall.div_euclid(1000);
        // World times in the state file are right until one of them changes
        let change = zones
            .chain([self.zone.clone()])
            .filter_map(|z| z.next_change(s))
            .min()
            .map(|c| c * 1000);
        Ok(at.into_iter().chain(change).min())
    }

    /// Rings and tells from what is known, and leaves the storing for later.
    fn ring_ahead(&mut self, now: &Moment) {
        let mut ahead = self.data.clone();
        if data_is_here(&ahead, &self.zone) {
            ahead.tick(now, &self.zone, self.in_call);
        }
        self.in_call = !ahead.rings.is_empty() && on_call(&self.places);
        let known = std::mem::replace(&mut self.data, ahead);
        self.sound();
        self.tell(now);
        self.data = known;
    }

    fn sound(&mut self) {
        let front = self.data.rings.iter().rev().find(|r| !r.quiet);
        let rings: Vec<_> = self.data.rings.iter().map(|r| (r.kind, r.id)).collect();
        self.whispered.retain(|w| rings.contains(w));
        match front {
            None => {
                if self.bell.rings() {
                    self.bell.stop();
                }
            }
            Some(_) if self.in_call => {
                if self.bell.rings() {
                    self.bell.stop();
                }
                if rings.iter().any(|r| !self.whispered.contains(r)) {
                    self.whispered = rings;
                    self.bell.whisper();
                }
            }
            Some(r) => self.bell.ring(&r.sound),
        }
    }

    fn tell(&mut self, now: &Moment) {
        let state = self.data.picture(now, &self.zone, &Zone::load);
        if state != self.said {
            if replace(&self.places.state(), &format!("{state}\n"), false).is_ok() {
                self.said = state;
            } else {
                eprintln!("clock: the state file can't be written");
            }
        }
        let next = self.data.next_ring(now, &self.zone).unwrap_or(0) / 1000;
        if self.next != Some(next)
            && replace(&self.places.rtc(), &format!("{next}\n"), false).is_ok()
        {
            self.next = Some(next);
        }
    }
}

/// Alarms worked out in another zone wait until that is settled.
fn data_is_here(data: &Data, zone: &Zone) -> bool {
    data.zone == zone.name
}

fn span(ms: i64) -> Timespec {
    Timespec {
        tv_sec: ms / 1000,
        tv_nsec: ms % 1000 * 1_000_000,
    }
}

/// Whether there is a call, from the state file `telephony watch` keeps.
fn on_call(places: &Places) -> bool {
    fs::read(places.runtime.join("telephony.json"))
        .ok()
        .and_then(|t| serde_json::from_slice::<Value>(&t).ok())
        .is_some_and(|s| s["call"].is_object())
}
