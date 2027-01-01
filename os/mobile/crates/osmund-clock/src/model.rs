//! What rings and when. Nothing here reads a clock or a file, so every case can be tested.
//! Moments are milliseconds since 1970 unless they say otherwise.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::cities::city;
use crate::zone::{weekday, Zone, DAY};
use crate::{said, Result};

/// Something that came due while the phone was off still rings if the phone is back within this.
pub const LATE: i64 = 5 * 60_000;
/// Nobody came: it stops, and is reported as missed.
pub const GIVE_UP: i64 = 10 * 60_000;
/// Before this the clock has not been set yet, and no alarm means anything.
const CLOCK_SET: i64 = 1_735_689_600_000;
pub const SOUNDS: [(&str, &str); 4] = [
    ("sunrise", "Sunrise"),
    ("bells", "Bells"),
    ("beacon", "Beacon"),
    ("beeps", "Beeps"),
];
const MOST_TIMERS: usize = 20;
const MOST_ALARMS: usize = 100;
const MOST_REMINDERS: usize = 500;
/// How long a reminder waits when it is put off, in minutes.
const PUT_OFF: i64 = 10;
const LONGEST: i64 = 100 * 3_600_000 - 1000;

/// Now, on both of the phone's clocks: the one people read, which can be set, and the time since it
/// started, which can't. The second means nothing after a restart, which `boot` shows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Moment {
    pub wall: i64,
    pub up: i64,
    pub boot: String,
}

impl Moment {
    /// When this was, or will be, on the clock as it is set now.
    pub fn wall(&self, now: &Self) -> i64 {
        if self.boot == now.boot {
            now.wall + self.up - now.up
        } else {
            self.wall
        }
    }
    pub fn plus(&self, ms: i64) -> Self {
        Self {
            wall: self.wall + ms,
            up: self.up + ms,
            boot: self.boot.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Alarm {
    pub id: u32,
    pub hour: i64,
    pub minute: i64,
    pub label: String,
    /// 1 is Monday. None: the next time it is that time, once.
    pub days: Vec<u8>,
    pub sound: String,
    pub on: bool,
    /// Minutes; 0 is no snooze
    pub snooze: i64,
    /// Times before this are dealt with
    pub since: i64,
    pub snoozed: Option<Moment>,
    /// Worked out from the rest, and kept while it is waited for
    #[serde(skip)]
    pub due: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Timer {
    pub id: u32,
    pub label: String,
    pub length: i64,
    pub ends: Option<Moment>,
    /// While it does not run
    pub left: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Alarm,
    Timer,
    Reminder,
}

/// Something another app wants to be told at one moment: the calendar's events. That app gives the whole list each
/// time, and `key` says which is which.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reminder {
    pub id: u32,
    pub key: String,
    pub at: i64,
    pub label: String,
    /// It has rung, or was missed
    pub done: bool,
    pub snoozed: Option<Moment>,
}

/// Something that rings now.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ring {
    pub kind: Kind,
    pub id: u32,
    pub label: String,
    pub sound: String,
    /// The time it was set for, "07:00"
    pub time: String,
    pub snooze: i64,
    pub began: Moment,
    /// Its sound was turned off, and it waits to be stopped
    pub quiet: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Missed {
    pub kind: Kind,
    pub label: String,
    pub time: String,
    pub at: i64,
    /// False: the phone was off or restarting. True: it rang and nobody came.
    pub rang: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stopwatch {
    pub since: Option<Moment>,
    /// Run before the last start
    pub before: i64,
    /// The total at each lap
    pub laps: Vec<i64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Data {
    /// Counts the changes, so a reader knows its copy is old
    pub rev: u64,
    pub last_id: u32,
    /// The zone the alarms were last worked out in
    pub zone: String,
    pub alarms: Vec<Alarm>,
    pub timers: Vec<Timer>,
    pub reminders: Vec<Reminder>,
    pub stopwatch: Stopwatch,
    pub cities: Vec<String>,
    pub rings: Vec<Ring>,
    pub missed: Vec<Missed>,
}

impl Alarm {
    /// The first time it rings after a moment.
    pub fn after(&self, at: i64, zone: &Zone) -> Option<i64> {
        let from = zone.local(at.div_euclid(1000)).0;
        (from - 1..from + 10)
            .filter(|d| self.days.is_empty() || self.days.contains(&weekday(*d)))
            .map(|d| zone.at_local(d * DAY + self.hour * 3600 + self.minute * 60) * 1000)
            .find(|t| *t > at)
    }

    /// When it rings next, not counting a snooze.
    fn due(&mut self, now: &Moment, zone: &Zone) -> Option<i64> {
        if !self.on || now.wall < CLOCK_SET {
            return None;
        }
        if self.due.is_none() {
            // The clock can be put back past what is dealt with. Then it counts from now, but a small
            // correction must not ring the same alarm twice.
            let from = if self.since > now.wall + 60_000 {
                now.wall
            } else {
                self.since
            };
            self.due = self.after(from, zone);
        }
        self.due
    }

    fn ring(&self, now: &Moment) -> Ring {
        Ring {
            kind: Kind::Alarm,
            id: self.id,
            label: self.label.clone(),
            sound: self.sound.clone(),
            time: format!("{:02}:{:02}", self.hour, self.minute),
            snooze: self.snooze,
            began: now.clone(),
            quiet: false,
        }
    }

    fn miss(&self, at: i64) -> Missed {
        Missed {
            kind: Kind::Alarm,
            label: self.label.clone(),
            time: format!("{:02}:{:02}", self.hour, self.minute),
            at,
            rang: false,
        }
    }

    /// Counts from now on, as if just set.
    pub fn restart(&mut self, now: &Moment) {
        self.since = now.wall;
        self.snoozed = None;
        self.due = None;
    }
}

impl Stopwatch {
    pub fn total(&self, now: &Moment) -> i64 {
        let run = self
            .since
            .as_ref()
            .map_or(0, |s| (now.wall - s.wall(now)).max(0));
        self.before + run
    }
}

impl Data {
    pub fn new_id(&mut self) -> u32 {
        self.last_id += 1;
        self.last_id
    }

    /// Everything that has come due by now starts to ring, or is missed. True if anything changed.
    pub fn tick(&mut self, now: &Moment, zone: &Zone, in_call: bool) -> bool {
        let mut new = vec![];
        let mut missed = vec![];
        for a in &mut self.alarms {
            if let Some(s) = &a.snoozed {
                let at = s.wall(now);
                if at <= now.wall {
                    a.snoozed = None;
                    if now.wall - at <= LATE {
                        new.push(a.ring(now));
                    } else {
                        missed.push(a.miss(at));
                    }
                }
            }
            // The phone may have been off for days: what matters is the last time, and the one before
            let mut past = vec![];
            while let Some(due) = a.due(now, zone).filter(|d| *d <= now.wall) {
                past.push(due);
                a.since = due;
                a.due = None;
                if a.days.is_empty() {
                    a.on = false;
                }
                if past.len() > 2 {
                    past.remove(0);
                }
                if now.wall - due > 60 * DAY * 1000 {
                    a.since = now.wall - 30 * DAY * 1000;
                }
            }
            if let Some(due) = past.pop() {
                a.since = a.since.max(due);
                if now.wall - due <= LATE {
                    a.snoozed = None;
                    new.push(a.ring(now));
                    missed.extend(past.pop().map(|earlier| a.miss(earlier)));
                } else {
                    missed.push(a.miss(due));
                }
            }
        }
        for t in &mut self.timers {
            let Some(at) = t.ends.as_ref().map(|e| e.wall(now)) else {
                continue;
            };
            if at > now.wall {
                continue;
            }
            t.ends = None;
            t.left = t.length;
            let time = zone.clock(at.div_euclid(1000));
            if now.wall - at <= LATE {
                new.push(Ring {
                    kind: Kind::Timer,
                    id: t.id,
                    label: t.label.clone(),
                    sound: "timer".into(),
                    time,
                    snooze: 1,
                    began: now.clone(),
                    quiet: false,
                });
            } else {
                missed.push(Missed {
                    kind: Kind::Timer,
                    label: t.label.clone(),
                    time,
                    at,
                    rang: false,
                });
            }
        }
        for r in &mut self.reminders {
            let late = r.snoozed.as_ref().map(|s| s.wall(now));
            let Some(at) = late.or((!r.done).then_some(r.at)) else {
                continue;
            };
            if at > now.wall || now.wall < CLOCK_SET {
                continue;
            }
            r.done = true;
            r.snoozed = None;
            let time = zone.clock(r.at.div_euclid(1000));
            if now.wall - at <= LATE {
                new.push(Ring {
                    kind: Kind::Reminder,
                    id: r.id,
                    label: r.label.clone(),
                    sound: "bells".into(),
                    time,
                    snooze: PUT_OFF,
                    began: now.clone(),
                    quiet: false,
                });
            } else {
                missed.push(Missed {
                    kind: Kind::Reminder,
                    label: r.label.clone(),
                    time,
                    at,
                    rang: false,
                });
            }
        }
        if !in_call {
            self.rings.retain(|r| {
                let over = now.wall - r.began.wall(now) >= GIVE_UP;
                if over {
                    missed.push(Missed {
                        kind: r.kind,
                        label: r.label.clone(),
                        time: r.time.clone(),
                        at: r.began.wall(now),
                        rang: true,
                    });
                }
                !over
            });
        }
        let any = !new.is_empty() || !missed.is_empty();
        for r in new {
            self.rings.retain(|o| (o.kind, o.id) != (r.kind, r.id));
            self.rings.push(r);
        }
        self.missed.append(&mut missed);
        let extra = self.missed.len().saturating_sub(20);
        self.missed.drain(..extra);
        any
    }

    /// The clock was set: work out again when each alarm is due.
    pub fn clock_set(&mut self) {
        for a in &mut self.alarms {
            a.due = None;
        }
    }

    /// The phone is somewhere else. What was due before now counted in the old zone; the rest is at the
    /// same time of day in the new one.
    pub fn zone_set(&mut self, now: &Moment, name: &str) {
        self.zone = name.into();
        for a in &mut self.alarms {
            a.since = a.since.max(now.wall);
            a.due = None;
        }
    }

    /// When something next rings: what the phone must be awake for.
    pub fn next_ring(&mut self, now: &Moment, zone: &Zone) -> Option<i64> {
        let alarms = self
            .alarms
            .iter_mut()
            .filter_map(|a| soonest(a.due(now, zone), a.snoozed.as_ref().map(|s| s.wall(now))));
        let timers = self
            .timers
            .iter()
            .filter_map(|t| t.ends.as_ref().map(|e| e.wall(now)));
        let reminders = self.reminders.iter().filter_map(|r| {
            let later = r.snoozed.as_ref().map(|s| s.wall(now));
            later.or((!r.done).then_some(r.at))
        });
        alarms.chain(timers).chain(reminders).min()
    }

    /// When [`Self::tick`] next has something to do.
    pub fn wake_at(&mut self, now: &Moment, zone: &Zone, in_call: bool) -> Option<i64> {
        let over = self
            .rings
            .iter()
            .filter(|_| !in_call)
            .map(|r| r.began.wall(now) + GIVE_UP)
            .min();
        soonest(self.next_ring(now, zone), over)
    }

    pub fn alarm(&mut self, id: u32) -> Result<&mut Alarm> {
        match self.alarms.iter_mut().find(|a| a.id == id) {
            Some(a) => Ok(a),
            None => said("That alarm is gone"),
        }
    }

    pub fn timer(&mut self, id: u32) -> Result<&mut Timer> {
        match self.timers.iter_mut().find(|t| t.id == id) {
            Some(t) => Ok(t),
            None => said("That timer is gone"),
        }
    }

    pub fn save_alarm(&mut self, mut a: Alarm, now: &Moment) -> Result<u32> {
        if !(0..24).contains(&a.hour) || !(0..60).contains(&a.minute) {
            return said("That is not a time of day");
        }
        if !SOUNDS.iter().any(|s| s.0 == a.sound) {
            return said("There is no such sound");
        }
        a.snooze = a.snooze.clamp(0, 60);
        a.days.retain(|d| (1..=7).contains(d));
        a.days.sort_unstable();
        a.days.dedup();
        a.restart(now);
        if let Some(at) = self.alarms.iter().position(|o| o.id == a.id) {
            self.rings.retain(|r| (r.kind, r.id) != (Kind::Alarm, a.id));
            self.alarms[at] = a;
            return Ok(self.alarms[at].id);
        }
        if self.alarms.len() >= MOST_ALARMS {
            return said("There are too many alarms. Delete one first");
        }
        a.id = self.new_id();
        self.alarms.push(a);
        Ok(self.last_id)
    }

    pub fn add_timer(&mut self, ms: i64, label: String, now: &Moment) -> Result<u32> {
        if ms < 1000 {
            return said("Choose how long first");
        }
        if ms > LONGEST {
            return said("A timer can be up to 99 hours");
        }
        if self.timers.len() >= MOST_TIMERS {
            return said("There are too many timers. Delete one first");
        }
        let id = self.new_id();
        self.timers.push(Timer {
            id,
            label,
            length: ms,
            ends: Some(now.plus(ms)),
            left: ms,
        });
        Ok(id)
    }

    /// The whole list of reminders, in place of the last one. What is there already stays as it is, and so does one
    /// that rings or was put off.
    pub fn set_reminders(&mut self, list: Vec<(String, i64, String)>, now: &Moment) -> usize {
        let was = std::mem::take(&mut self.reminders);
        let rings = |r: &Reminder| {
            self.rings
                .iter()
                .any(|o| (o.kind, o.id) == (Kind::Reminder, r.id))
        };
        let (busy, was): (Vec<_>, Vec<_>) = was
            .into_iter()
            .partition(|r| r.snoozed.is_some() || rings(r));
        let mut all = busy;
        for (key, at, label) in list.into_iter().take(MOST_REMINDERS) {
            if all.iter().any(|r| r.key == key && r.at == at) {
                continue;
            }
            if let Some(old) = was.iter().find(|r| r.key == key && r.at == at) {
                all.push(Reminder {
                    label,
                    ..old.clone()
                });
            } else if at > now.wall {
                self.last_id += 1;
                all.push(Reminder {
                    id: self.last_id,
                    key,
                    at,
                    label,
                    done: false,
                    snoozed: None,
                });
            }
        }
        self.reminders = all;
        self.reminders.len()
    }

    /// Stops one that rings. False if it did not.
    pub fn stop(&mut self, kind: Kind, id: u32) -> bool {
        let was = self.rings.len();
        self.rings.retain(|r| (r.kind, r.id) != (kind, id));
        self.rings.len() < was
    }

    /// Rings again later: an alarm after its snooze, a timer after one more minute.
    pub fn snooze(&mut self, kind: Kind, id: u32, now: &Moment) -> Result<()> {
        let ringing = self.rings.iter().any(|r| (r.kind, r.id) == (kind, id));
        if !ringing {
            return said("It is not ringing now");
        }
        match kind {
            Kind::Alarm => {
                let a = self.alarm(id)?;
                if a.snooze == 0 {
                    return said("Snooze is off for this alarm");
                }
                a.snoozed = Some(now.plus(a.snooze * 60_000));
            }
            Kind::Timer => {
                self.timer(id)?.ends = Some(now.plus(60_000));
            }
            Kind::Reminder => match self.reminders.iter_mut().find(|r| r.id == id) {
                Some(r) => r.snoozed = Some(now.plus(PUT_OFF * 60_000)),
                None => return said("That reminder is gone"),
            },
        }
        self.stop(kind, id);
        Ok(())
    }

    /// The power button: snooze what can be snoozed, and quieten the rest. Never stops anything.
    pub fn hush(&mut self, now: &Moment) {
        for r in self.rings.clone() {
            if r.kind == Kind::Timer || self.snooze(r.kind, r.id, now).is_err() {
                for o in &mut self.rings {
                    if (o.kind, o.id) == (r.kind, r.id) {
                        o.quiet = true;
                    }
                }
            }
        }
    }

    /// What the shell shows. It works out what is left itself, so nothing here changes by the second.
    pub fn picture(
        &mut self,
        now: &Moment,
        zone: &Zone,
        load: &dyn Fn(&str) -> Option<Zone>,
    ) -> Value {
        let when = |at: i64| -> Value {
            let s = at.div_euclid(1000);
            json!({"at": at, "day": zone.local(s).0, "time": zone.clock(s)})
        };
        let mut next: Option<(i64, Value)> = None;
        let mut alarms = vec![];
        for a in &mut self.alarms {
            let snoozed = a.snoozed.as_ref().map(|s| s.wall(now));
            let at = soonest(a.due(now, zone), snoozed);
            if let Some(at) = at.filter(|at| next.as_ref().is_none_or(|n| *at < n.0)) {
                let mut v = when(at);
                v["label"] = json!(a.label);
                v["snoozed"] = json!(Some(at) == snoozed);
                next = Some((at, v));
            }
            alarms.push(json!({
                "id": a.id, "hour": a.hour, "minute": a.minute, "label": a.label, "days": a.days,
                "sound": a.sound, "snooze": a.snooze, "on": a.on || snoozed.is_some(),
                "snoozed": snoozed.map(when), "next": at.map(when),
            }));
        }
        alarms.sort_by_key(|a| (a["hour"].as_i64(), a["minute"].as_i64(), a["id"].as_i64()));
        let ringing = |kind, id| self.rings.iter().any(|r| (r.kind, r.id) == (kind, id));
        let timers: Vec<Value> = self
            .timers
            .iter()
            .map(|t| {
                let state = if ringing(Kind::Timer, t.id) {
                    "ringing"
                } else if t.ends.is_some() {
                    "running"
                } else if t.left != t.length {
                    "paused"
                } else {
                    "ready"
                };
                json!({"id": t.id, "label": t.label, "length": t.length, "left": t.left,
                       "ends": t.ends.as_ref().map(|e| e.wall(now)), "state": state})
            })
            .collect();
        let s = now.wall.div_euclid(1000);
        let cities: Vec<Value> = self
            .cities
            .iter()
            .map(|name| {
                let offset = load(name).map(|z| z.offset(s));
                json!({"zone": name, "city": city(name), "offset": offset})
            })
            .collect();
        // The newest is in front
        let rings: Vec<Value> = self
            .rings
            .iter()
            .rev()
            .map(|r| json!({"kind": r.kind, "id": r.id, "label": r.label, "time": r.time, "snooze": r.snooze, "quiet": r.quiet}))
            .collect();
        json!({
            "zone": zone.name, "city": city(&zone.name), "offset": zone.offset(s),
            "alarms": alarms, "next": next.map(|n| n.1), "timers": timers,
            "stopwatch": {"since": self.stopwatch.since.as_ref().map(|m| m.wall(now)), "before": self.stopwatch.before, "laps": self.stopwatch.laps},
            "cities": cities, "rings": rings, "missed": self.missed,
            "sounds": SOUNDS.map(|(id, name)| json!({"id": id, "name": name})),
        })
    }
}

fn soonest(a: Option<i64>, b: Option<i64>) -> Option<i64> {
    a.into_iter().chain(b).min()
}
