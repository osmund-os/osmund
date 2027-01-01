//! What the shell and the command line can ask for. Each takes a JSON object and gives one back.

use serde_json::{json, Value};

use crate::cities;
use crate::model::{Alarm, Data, Kind, Moment, SOUNDS};
use crate::store::{now, nudge, Places, Store};
use crate::zone::{local_name, Zone};
use crate::{said, Result};

pub const HELP: &str = "Alarms, timers, a stopwatch and world times for OSmund's phone.

  clock status                                everything, as the shell sees it
  clock watch                                 stay running: ring on time, keep clock.json true
  clock alarm-save <07:30> [days] [label]     days are 1 to 7 from Monday, like 1,2,3,4,5. - is once
  clock alarm-set <id> on|off                 clock alarm-delete <id>
  clock snooze <alarm|timer|reminder> <id>    clock stop <alarm|timer|reminder> <id>
  clock hush                                  snooze what rings, or quieten it. Nothing is stopped
  clock timer-add <seconds> [label]           start a new timer
  clock timer-pause <id>                      clock timer-resume <id>    clock timer-reset <id>
  clock timer-more <id> [seconds]             clock timer-delete <id>
  clock stopwatch-start                       clock stopwatch-stop
  clock stopwatch-lap                         clock stopwatch-reset
  clock cities                                every city the world clock knows
  clock city-add <Asia/Tokyo>                 clock city-delete <zone>   clock city-move <zone> <place>
  clock sound-try <sound>                     clock sound-stop
  clock reminders                             by ask only: the whole list of what the calendar reminds of
  clock missed-seen                           forget the missed alarms
  clock arm-rtc                               as root: set the phone's wake-up for the next ring
  clock ask                                   one request as JSON on stdin: {\"cmd\": \"alarm-save\", ...}.
                                              The shell uses this, so labels stay out of the process list";

/// The names of a command's arguments on the command line, or `None` for a command that isn't one.
pub fn arguments(cmd: &str) -> Option<&'static [&'static str]> {
    Some(match cmd {
        "status" | "hush" | "cities" | "reminders" | "sound-stop" | "missed-seen"
        | "stopwatch-start" | "stopwatch-stop" | "stopwatch-lap" | "stopwatch-reset" => &[],
        "alarm-save" => &["time", "days", "label"],
        "alarm-set" => &["id", "on"],
        "alarm-delete" | "timer-pause" | "timer-resume" | "timer-reset" | "timer-delete" => &["id"],
        "timer-more" => &["id", "seconds"],
        "snooze" | "stop" => &["kind", "id"],
        "timer-add" => &["seconds", "label"],
        "city-add" | "city-delete" => &["zone"],
        "city-move" => &["zone", "to"],
        "sound-try" => &["sound"],
        _ => return None,
    })
}

/// One field of a request. The command line gives words, the shell gives numbers.
struct Ask<'a>(&'a Value);

impl Ask<'_> {
    fn text(&self, name: &str) -> &str {
        self.0[name].as_str().unwrap_or("").trim()
    }
    fn number(&self, name: &str) -> Option<i64> {
        let v = &self.0[name];
        v.as_i64()
            .or_else(|| v.as_f64().map(|f| f as i64))
            .or_else(|| v.as_str()?.trim().parse().ok())
    }
    fn id(&self) -> u32 {
        self.number("id")
            .and_then(|n| u32::try_from(n).ok())
            .unwrap_or(0)
    }
    fn on(&self, name: &str) -> bool {
        self.0[name] == true || self.0[name] == "on"
    }
    fn label(&self) -> String {
        let one_line = |c: char| if c.is_control() { ' ' } else { c };
        self.text("label").chars().map(one_line).take(80).collect()
    }
    fn kind(&self) -> Result<Kind> {
        kind(self.text("kind"))
    }
    fn days(&self) -> Vec<u8> {
        let day = |n: i64| u8::try_from(n).ok();
        match &self.0["days"] {
            Value::Array(d) => d.iter().filter_map(|v| day(v.as_i64()?)).collect(),
            Value::String(s) => s
                .split(',')
                .filter_map(|d| day(d.trim().parse().ok()?))
                .collect(),
            _ => vec![],
        }
    }
    /// The moment of a tap, which was a little before the shell could ask.
    fn moment(&self, now: Moment) -> Moment {
        match self.number("at") {
            Some(at) if (0..5000).contains(&(now.wall - at)) => now.plus(at - now.wall),
            _ => now,
        }
    }
}

fn kind(word: &str) -> Result<Kind> {
    match word {
        "alarm" => Ok(Kind::Alarm),
        "timer" => Ok(Kind::Timer),
        "reminder" => Ok(Kind::Reminder),
        _ => said("Say alarm, timer or reminder"),
    }
}

/// "stop alarm 3", from a command that could not save it.
pub fn by_word(data: &mut Data, words: &str, now: &Moment) {
    let w: Vec<&str> = words.split(' ').collect();
    let id = w.last().and_then(|n| n.parse().ok()).unwrap_or(0);
    match (w[0], w.get(1).and_then(|k| kind(k).ok())) {
        ("stop", Some(k)) => {
            data.stop(k, id);
        }
        ("snooze", Some(k)) => {
            let _ = data.snooze(k, id, now);
        }
        ("hush", _) => data.hush(now),
        _ => {}
    }
}

/// The zone this phone is in, or UTC when it can't be read.
pub fn local_zone() -> Zone {
    Zone::load(&local_name()).unwrap_or_else(Zone::utc)
}

pub fn run(cmd: &str, request: &Value, places: &Places) -> Result<Value> {
    let q = Ask(request);
    match cmd {
        "cities" => return Ok(json!({ "cities": cities::all() })),
        "sound-try" => {
            let Some(s) = SOUNDS.iter().find(|s| s.0 == q.text("sound")) else {
                return said("There is no such sound");
            };
            nudge(places, &format!("try {}", s.0));
            return Ok(json!({}));
        }
        "sound-stop" => {
            nudge(places, "quiet");
            return Ok(json!({}));
        }
        _ => {}
    }
    // Before the store, which may have to be waited for: a timer starts when it was asked for
    let (now, zone) = (now(), local_zone());
    let mut store = Store::open(places)?;
    let reply = act(cmd, &q, &mut store.data, &now, &zone);
    if cmd == "status" {
        return reply;
    }
    let saved = if reply.is_ok() { store.save() } else { Ok(()) };
    drop(store);
    // A full disk must not keep an alarm ringing, so the watcher is told these in words too
    if matches!(cmd, "stop" | "snooze" | "hush") {
        nudge(places, &format!("{cmd} {} {}", q.text("kind"), q.id()));
        return reply;
    }
    nudge(places, "look");
    saved.and(reply)
}

fn act(cmd: &str, q: &Ask, data: &mut Data, now: &Moment, zone: &Zone) -> Result<Value> {
    let id = q.id();
    match cmd {
        "status" => return Ok(data.picture(now, zone, &Zone::load)),
        "alarm-save" => return save_alarm(q, data, now, zone),
        "alarm-set" => {
            let on = q.on("on");
            let a = data.alarm(id)?;
            a.on = on;
            a.restart(now);
            let at = if on { a.after(now.wall, zone) } else { None };
            data.stop(Kind::Alarm, id);
            return Ok(json!({ "at": at }));
        }
        "alarm-delete" => {
            data.alarm(id)?;
            data.alarms.retain(|a| a.id != id);
            data.stop(Kind::Alarm, id);
        }
        "snooze" => data.snooze(q.kind()?, id, now)?,
        "stop" => {
            data.stop(q.kind()?, id);
        }
        "hush" => data.hush(now),
        "timer-add" => {
            let ms = q.number("seconds").unwrap_or(0).saturating_mul(1000);
            return Ok(json!({ "id": data.add_timer(ms, q.label(), &q.moment(now.clone()))? }));
        }
        "timer-pause" => {
            let t = data.timer(id)?;
            if let Some(e) = t.ends.take() {
                t.left = (e.wall(now) - now.wall).max(1);
            }
        }
        "timer-resume" => {
            data.stop(Kind::Timer, id);
            let t = data.timer(id)?;
            if t.ends.is_none() {
                t.ends = Some(now.plus(t.left));
            }
        }
        "timer-reset" => {
            data.stop(Kind::Timer, id);
            let t = data.timer(id)?;
            t.ends = None;
            t.left = t.length;
        }
        "timer-more" => {
            let ms = q.number("seconds").unwrap_or(60).clamp(1, 3600) * 1000;
            data.stop(Kind::Timer, id);
            let t = data.timer(id)?;
            match &t.ends {
                Some(e) => t.ends = Some(e.plus(ms)),
                None if t.left != t.length => t.left += ms,
                None => t.ends = Some(now.plus(ms)),
            }
        }
        "timer-delete" => {
            data.timer(id)?;
            data.timers.retain(|t| t.id != id);
            data.stop(Kind::Timer, id);
        }
        "stopwatch-start" => {
            let s = &mut data.stopwatch;
            if s.since.is_none() {
                s.since = Some(q.moment(now.clone()));
            }
        }
        "stopwatch-stop" => {
            let s = &mut data.stopwatch;
            if s.since.is_some() {
                s.before = s.total(&q.moment(now.clone()));
                s.since = None;
            }
        }
        "stopwatch-lap" => {
            let s = &mut data.stopwatch;
            if s.since.is_none() {
                return said("The stopwatch is not running");
            }
            if s.laps.len() < 500 {
                s.laps.push(s.total(&q.moment(now.clone())));
            }
        }
        "stopwatch-reset" => data.stopwatch = Default::default(),
        "city-add" => {
            let name = q.text("zone");
            if Zone::load(name).is_none() {
                return said("That city is not known");
            }
            if !data.cities.iter().any(|c| c == name) {
                data.cities.push(name.into());
            }
        }
        "city-delete" => data.cities.retain(|c| c != q.text("zone")),
        "city-move" => {
            if let Some(at) = data.cities.iter().position(|c| c == q.text("zone")) {
                let c = data.cities.remove(at);
                let to = usize::try_from(q.number("to").unwrap_or(0)).unwrap_or(0);
                data.cities.insert(to.min(data.cities.len()), c);
            }
        }
        "reminders" => {
            // Only by JSON: {"list": [{"key", "at", "label"}]}
            let list = q.0["list"].as_array().map_or(&[][..], Vec::as_slice);
            let list = list
                .iter()
                .filter_map(|r| {
                    let at = r["at"].as_i64().filter(|at| *at > 0)?;
                    let key = r["key"].as_str()?.chars().take(200).collect();
                    Some((key, at, Ask(r).label()))
                })
                .collect();
            return Ok(json!({ "count": data.set_reminders(list, now) }));
        }
        "missed-seen" => data.missed.clear(),
        _ => return said("That is not something the clock does"),
    }
    Ok(json!({}))
}

fn save_alarm(q: &Ask, data: &mut Data, now: &Moment, zone: &Zone) -> Result<Value> {
    let typed = q.text("time").split_once(':');
    let part = |name, typed: Option<&str>| {
        typed
            .and_then(|t| t.parse().ok())
            .or_else(|| q.number(name))
            .unwrap_or(-1)
    };
    let mut sound = q.text("sound");
    if sound.is_empty() {
        sound = SOUNDS[0].0;
    }
    let id = data.save_alarm(
        Alarm {
            id: q.id(),
            hour: part("hour", typed.map(|t| t.0)),
            minute: part("minute", typed.map(|t| t.1)),
            label: q.label(),
            days: q.days(),
            sound: sound.into(),
            on: true,
            snooze: q.number("snooze").unwrap_or(10),
            since: 0,
            snoozed: None,
            due: None,
        },
        now,
    )?;
    if data.zone.is_empty() {
        data.zone = zone.name.clone();
    }
    let at = data.alarm(id)?.after(now.wall, zone);
    Ok(json!({ "id": id, "at": at }))
}
