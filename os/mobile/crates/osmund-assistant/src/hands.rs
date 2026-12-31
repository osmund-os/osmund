//! Doing things: the phone's own programs for calls, alarms, sound and the rest, and the shell for what is
//! on the screen. [`Hands::act`] takes only what the gate let through.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use osmund_clock::commands::local_zone;
use osmund_clock::store::now;
use serde_json::{json, Value};

use crate::action::{Action, Change, Volume};
use crate::apps::{self, Person};
use crate::gate::{Allowed, Step};
use crate::run::{run, Work};
use crate::screen::{self, Reading, Shell, Where};
use crate::store::Places;
use crate::{grammar, said, Result};

pub struct Hands {
    helpers: PathBuf,
    leds: PathBuf,
    pub shell: Shell,
}

/// The time here, in minutes since midnight.
pub fn minute() -> u32 {
    let s = local_zone().local(now().wall / 1000).1;
    u32::try_from(s / 60).unwrap_or(0)
}

/// Date and time for an AI, which has no clock.
pub fn date() -> String {
    let (day, s) = local_zone().local(now().wall / 1000);
    let name = [
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
        "Sunday",
    ];
    let d = usize::from(osmund_clock::zone::weekday(day)) - 1;
    format!("{} {:02}:{:02}", name[d.min(6)], s / 3600, s / 60 % 60)
}

impl Hands {
    pub fn new(p: &Places) -> Self {
        Self {
            helpers: p.helpers.clone(),
            leds: std::env::var_os("OSMUND_LEDS")
                .map_or_else(|| "/sys/class/leds".into(), PathBuf::from),
            shell: Shell::new(p.runtime.clone()),
        }
    }

    /// Where things are. A shell that doesn't answer counts as a locked phone.
    pub fn whereabouts(&self) -> Where {
        self.shell.whereabouts().unwrap_or(Where {
            locked: true,
            ..Where::default()
        })
    }

    fn helper(
        &self,
        name: &str,
        args: &[&str],
        input: String,
        work: &Work,
    ) -> Result<crate::run::Done> {
        let mut c = Command::new(self.helpers.join(name));
        c.args(args);
        run(
            c,
            input.into_bytes(),
            Duration::from_secs(30),
            work,
            2_000_000,
        )
    }

    /// One request to telephony or the clock, on stdin so that names and words stay out of the process list.
    fn ask(&self, name: &str, request: &Value, work: &Work) -> Result<Value> {
        let r = self.helper(name, &["ask"], format!("{request}\n"), work)?;
        let v: Value = serde_json::from_slice(&r.out).unwrap_or(Value::Null);
        if v["ok"] == true {
            Ok(v)
        } else {
            said(v["error"].as_str().unwrap_or("The phone did not answer"))
        }
    }

    fn plain(&self, name: &str, args: &[&str], work: &Work) -> Result<String> {
        let r = self.helper(name, args, String::new(), work)?;
        if r.ok {
            Ok(String::from_utf8_lossy(&r.out).trim().to_string())
        } else {
            said(if r.err.is_empty() {
                format!("{name} did not work")
            } else {
                r.err
            })
        }
    }

    pub fn people(&self, work: &Work) -> Vec<Person> {
        self.ask("telephony", &json!({"cmd": "contacts"}), work)
            .map(|v| apps::people(&v))
            .unwrap_or_default()
    }

    /// An action with its names looked up. `last` is the last reading, for its numbers.
    pub fn look_up(&self, a: Action, last: Option<&Reading>, work: &Work) -> Result<Step> {
        Ok(match a {
            Action::OpenApp(name) => {
                match apps::find_app(&apps::apps(&self.shell.apps()?), &name) {
                    Some(app) => Step::OpenApp(app),
                    None => return said(format!("There is no app called {name}")),
                }
            }
            Action::Call(to) => {
                let (name, number, show) = apps::find_person(&self.people(work), &to, false)?;
                Step::Call {
                    name,
                    number: show_or(&show, &number),
                }
            }
            Action::Text { to, words } => {
                let (name, number, show) = apps::find_person(&self.people(work), &to, true)?;
                Step::Text {
                    name,
                    number: show_or(&show, &number),
                    words,
                }
            }
            Action::Tap(name) => Step::Tap(self.reading(last)?.find(&name, false)?),
            Action::Type { into, words } => Step::Type {
                into: self.reading(last)?.find(&into, true)?,
                words,
            },
            other => Step::Plain(other),
        })
    }

    fn reading(&self, last: Option<&Reading>) -> Result<Reading> {
        last.map_or_else(|| screen::read(&self.shell), |r| Ok(r.clone()))
    }

    /// Does it, and says what happened.
    pub fn act(&self, allowed: Allowed, work: &Work) -> Result<String> {
        if work.stopped() {
            return said(crate::run::STOPPED);
        }
        match allowed.into_step() {
            Step::OpenApp(app) => {
                self.shell.call("launch", &[&app.id])?;
                Ok(format!("Opened {}", app.name))
            }
            Step::Call { name, number } => {
                self.ask("telephony", &json!({"cmd": "dial", "number": number}), work)?;
                Ok(format!("Calling {name}"))
            }
            Step::Text {
                name,
                number,
                words,
            } => {
                let v = self.ask(
                    "telephony",
                    &json!({"cmd": "sms-send", "number": number, "text": words}),
                    work,
                )?;
                match v["message"]["state"].as_str() {
                    Some("failed") => said(
                        v["message"]["error"]
                            .as_str()
                            .unwrap_or("The text was not sent"),
                    ),
                    Some("sent") => Ok(format!("Sent to {name}")),
                    // The modem takes its time. Messages shows how it ends
                    _ => Ok(format!("Sending to {name}")),
                }
            }
            Step::Tap(c) => {
                screen::tap(&self.shell, &c)?;
                Ok(format!("Tapped {}", c.name))
            }
            Step::Type { into, words } => {
                screen::write(&self.shell, &into, &words)?;
                Ok(format!("Typed in {}", into.name))
            }
            Step::Plain(a) => self.simple(a, work),
        }
    }

    fn simple(&self, a: Action, work: &Work) -> Result<String> {
        let onoff = |on: bool| if on { "on" } else { "off" };
        Ok(match a {
            Action::OpenSettings(page) => {
                self.shell.call("page", &[page])?;
                "Here it is".into()
            }
            Action::Alarm {
                hour,
                minute,
                days,
                label,
            } => {
                let q = json!({"cmd": "alarm-save", "hour": hour, "minute": minute, "days": days, "label": label});
                let v = self.ask("clock", &q, work)?;
                format!(
                    "Alarm set for {hour:02}:{minute:02}{}",
                    when(&days, v["at"].as_i64())
                )
            }
            Action::Timer { seconds, label } => {
                self.ask(
                    "clock",
                    &json!({"cmd": "timer-add", "seconds": seconds, "label": label}),
                    work,
                )?;
                format!("Timer set for {}", grammar::length(seconds))
            }
            Action::Quieten => {
                let rings = self.rings(work);
                let ringing = self.whereabouts().busy == "ringing";
                if rings.is_empty() && !ringing {
                    self.plain("volume", &["silent", "on"], work)?;
                    return Ok("Silent is on. Alarms still sound".into());
                }
                if ringing {
                    self.ask("telephony", &json!({"cmd": "silence"}), work)?;
                }
                for (kind, id) in rings {
                    self.ask(
                        "clock",
                        &json!({"cmd": "stop", "kind": kind, "id": id}),
                        work,
                    )?;
                }
                "Quiet now".into()
            }
            Action::Snooze => {
                let Some((kind, id)) = self.rings(work).into_iter().find(|r| r.0 == "alarm") else {
                    return said("No alarm is ringing");
                };
                self.ask(
                    "clock",
                    &json!({"cmd": "snooze", "kind": kind, "id": id}),
                    work,
                )?;
                "Snoozed".into()
            }
            Action::Silent(on) => {
                self.plain("volume", &["silent", onoff(on)], work)?;
                if on {
                    "Silent is on. Alarms still sound".into()
                } else {
                    "Silent is off".into()
                }
            }
            Action::Volume(kind, c) => {
                let to = self.level(c, || {
                    let v: Value = serde_json::from_str(&self.plain("volume", &["get"], work)?)
                        .unwrap_or(Value::Null);
                    Ok(v[kind.word()].as_i64().unwrap_or(50))
                })?;
                // An alarm that can't be heard is no alarm
                let to = if kind == Volume::Alarm {
                    to.max(30)
                } else {
                    to
                };
                self.plain("volume", &["set", kind.word(), &to.to_string()], work)?;
                format!("The {} volume is {to}%", kind.word())
            }
            Action::Brightness(c) => {
                let to = self.level(c, || {
                    Ok(self
                        .plain("brightness", &["get"], work)?
                        .parse()
                        .unwrap_or(50))
                })?;
                self.plain("brightness", &["set", &to.to_string()], work)?;
                format!("Brightness is {to}%")
            }
            Action::Wifi(on) => {
                let mut c = Command::new("nmcli");
                c.args(["radio", "wifi", onoff(on)]);
                if !run(c, Vec::new(), Duration::from_secs(10), work, 10_000)?.ok {
                    return said("Wi-Fi did not change");
                }
                format!("Wi-Fi is {}", onoff(on))
            }
            Action::Torch(on) => {
                let Some(light) = torch(&self.leds) else {
                    return said("This phone's torch doesn't work yet");
                };
                let full =
                    std::fs::read_to_string(light.join("max_brightness")).unwrap_or_default();
                if std::fs::write(light.join("brightness"), if on { full.trim() } else { "0" })
                    .is_err()
                {
                    return said("The torch did not change");
                }
                format!("The torch is {}", onoff(on))
            }
            Action::Time => {
                let m = minute();
                format!("It is {:02}:{:02}", m / 60, m % 60)
            }
            Action::Home => {
                self.shell.call("goHome", &[])?;
                "Home".into()
            }
            Action::Back => {
                self.shell.call("goBack", &[])?;
                "Went back".into()
            }
            Action::Scroll { down } => {
                screen::scroll(&self.shell, down)?;
                "Scrolled".into()
            }
            // The rest have been looked up into steps of their own, or are for the service
            _ => return said("That is not something I can do"),
        })
    }

    fn level(&self, c: Change, is: impl Fn() -> Result<i64>) -> Result<i64> {
        Ok(match c {
            Change::To(n) => n.into(),
            Change::By(n) => (is()? + i64::from(n)).clamp(0, 100),
        })
    }

    fn rings(&self, work: &Work) -> Vec<(String, i64)> {
        let v = self
            .ask("clock", &json!({"cmd": "status"}), work)
            .unwrap_or(Value::Null);
        v["rings"].as_array().map_or_else(Vec::new, |r| {
            r.iter()
                .filter_map(|r| Some((r["kind"].as_str()?.to_string(), r["id"].as_i64()?)))
                .collect()
        })
    }
}

fn show_or(show: &str, number: &str) -> String {
    if show.is_empty() {
        number.into()
    } else {
        show.into()
    }
}

fn torch(leds: &Path) -> Option<PathBuf> {
    let mut all: Vec<PathBuf> = std::fs::read_dir(leds)
        .ok()?
        .filter_map(|e| Some(e.ok()?.path()))
        .collect();
    all.sort();
    let named = |p: &PathBuf, w: &str| {
        p.file_name()
            .is_some_and(|n| n.to_string_lossy().to_lowercase().contains(w))
    };
    all.iter()
        .find(|p| named(p, "torch"))
        .or_else(|| all.iter().find(|p| named(p, "flash")))
        .cloned()
}

fn when(days: &[u8], at: Option<i64>) -> String {
    match days {
        [] => {}
        [1, 2, 3, 4, 5] => return " on weekdays".into(),
        [6, 7] => return " at weekends".into(),
        d if d.len() == 7 => return " every day".into(),
        _ => return " on those days".into(),
    }
    let Some(at) = at else { return String::new() };
    let z = local_zone();
    if z.local(at / 1000).0 == z.local(now().wall / 1000).0 {
        " today".into()
    } else {
        " tomorrow".into()
    }
}
