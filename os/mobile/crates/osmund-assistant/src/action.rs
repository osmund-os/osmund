//! Everything the assistant can be asked to do. There is no action for anything else: no command to run,
//! no address to fetch, no file to open.

use serde_json::{json, Value};

use crate::{is_hidden, one_line, said, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    To(u8),
    By(i8),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Volume {
    Media,
    Ringer,
    Alarm,
    Call,
}

impl Volume {
    pub fn word(self) -> &'static str {
        match self {
            Self::Media => "media",
            Self::Ringer => "ringer",
            Self::Alarm => "alarm",
            Self::Call => "call",
        }
    }
    pub fn from_word(word: &str) -> Option<Self> {
        Some(match word {
            "media" | "music" | "sound" | "" => Self::Media,
            "ringer" | "ring" | "ringtone" => Self::Ringer,
            "alarm" => Self::Alarm,
            "call" => Self::Call,
            _ => return None,
        })
    }
}

/// The settings pages there are: what it is called here, what people say, and where the shell keeps it.
pub const PAGES: [(&str, &[&str]); 11] = [
    ("root", &["settings", "all settings"]),
    ("wifi", &["wifi", "hotspot", "network", "internet"]),
    ("bluetooth", &["bluetooth", "headphones"]),
    ("display", &["display", "screen", "brightness", "layout"]),
    ("sounds", &["sounds", "sound", "volume", "ringer"]),
    ("privacy", &["privacy", "security"]),
    ("developer", &["developer", "debugging"]),
    ("assistant", &["assistant", "voice", "ai"]),
    ("about", &["about", "about phone", "update", "updates"]),
    ("clock", &["alarm", "alarms", "timer", "timers"]),
    ("tailscale", &["tailscale", "vpn"]),
];

pub fn page(said: &str) -> Option<&'static str> {
    let w = said.trim().to_lowercase();
    PAGES
        .iter()
        .find(|p| p.0 == w || p.1.contains(&w.as_str()))
        .map(|p| p.0)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    OpenApp(String),
    OpenSettings(&'static str),
    Call(String),
    Text {
        to: String,
        words: String,
    },
    Alarm {
        hour: u8,
        minute: u8,
        days: Vec<u8>,
        label: String,
    },
    Timer {
        seconds: u32,
        label: String,
    },
    /// Stop whatever rings. With nothing ringing, turn Silent on
    Quieten,
    Snooze,
    Silent(bool),
    Volume(Volume, Change),
    Brightness(Change),
    Wifi(bool),
    Torch(bool),
    Time,
    Home,
    Back,
    ReadScreen,
    /// Do the whole of what was asked in the apps on the phone: see [`crate::pilot`]
    /// The words are what an AI says it must know from the conversation: information, never the task
    UseApps(String),
    /// The number of a control from the last reading, or its name
    Tap(String),
    Type {
        into: String,
        words: String,
    },
    Scroll {
        down: bool,
    },
}

/// The names an AI may use, each with how its three fields are read. This is all it is told it can do.
pub const FOR_AI: [(&str, &str); 21] = [
    ("none", "nothing to do, or nothing more"),
    ("open_app", "target: the app's name"),
    ("open_settings", "target: wifi, bluetooth, display, sounds, privacy, developer, assistant, about, clock, tailscale or root"),
    ("call", "target: a contact's name, or a number the user said"),
    ("send_text", "target: a contact's name, or a number the user said. text: the whole message"),
    ("set_alarm", "value: HH:MM, 24 hour. target: days as 1 to 7 from Monday, like 1,2,3, or empty for once. text: a label"),
    ("set_timer", "value: seconds. text: a label"),
    ("quieten", "stop what rings"),
    ("snooze", "snooze the alarm that rings"),
    ("silent", "value: on or off"),
    ("volume", "target: media, ringer, alarm or call. value: 0 to 100, or a change like +15 or -15"),
    ("brightness", "value: 0 to 100, or a change like +15 or -15"),
    ("wifi", "value: on or off"),
    ("torch", "value: on or off"),
    ("time", "tell the time"),
    ("home", "go to the home screen"),
    ("back", "go back"),
    ("use_apps", "for anything that has to be done inside an app or on a web page: finding, reading, filling in, booking, replying. It gets the user's own message and does all of it. text: only what it must know from earlier in this conversation, like a name or a date. Empty if nothing"),
    ("read_screen", "get the named controls and words on the screen"),
    ("tap", "target: the number of a control from the last reading"),
    ("type", "target: the number of a control from the last reading. text: what to type"),
];

const SCROLL: &str = "scroll";

fn switch(value: &str) -> Result<bool> {
    match value.trim().to_lowercase().as_str() {
        "on" | "true" | "1" => Ok(true),
        "off" | "false" | "0" => Ok(false),
        _ => said("That needs on or off"),
    }
}

fn change(value: &str) -> Result<Change> {
    let v = value.trim().trim_end_matches('%');
    let n: i32 = match v.parse() {
        Ok(n) if (-100..=100).contains(&n) => n,
        _ => return said("That needs a level from 0 to 100"),
    };
    let n = i8::try_from(n).unwrap_or(0);
    Ok(if v.starts_with(['+', '-']) {
        Change::By(n)
    } else {
        Change::To(n.unsigned_abs())
    })
}

/// A message as it will be sent: the lines stay, what can't be seen goes.
pub fn message(text: &str) -> String {
    text.trim()
        .chars()
        .filter(|c| (!c.is_control() || *c == '\n') && !is_hidden(*c))
        .take(1600)
        .collect()
}

pub fn alarm(hour: i64, minute: i64, days: Vec<u8>, label: &str) -> Result<Action> {
    match (u8::try_from(hour), u8::try_from(minute)) {
        (Ok(hour), Ok(minute))
            if hour < 24 && minute < 60 && days.iter().all(|d| (1..=7).contains(d)) =>
        {
            Ok(Action::Alarm {
                hour,
                minute,
                days,
                label: one_line(label, 80),
            })
        }
        _ => said("That is not a time"),
    }
}

pub fn timer(seconds: i64, label: &str) -> Result<Action> {
    match u32::try_from(seconds) {
        Ok(s) if (1..=86_400).contains(&s) => Ok(Action::Timer {
            seconds: s,
            label: one_line(label, 80),
        }),
        _ => said("A timer can be from one second to 24 hours"),
    }
}

/// An action an AI asked for, or why it can't be one. `None` is "nothing".
pub fn from_ai(v: &Value) -> Result<Option<Action>> {
    let f = |k: &str| v[k].as_str().unwrap_or("").trim().to_string();
    let (target, text, value) = (f("target"), f("text"), f("value"));
    let named = |s: String| {
        if s.is_empty() {
            said("It did not say which")
        } else {
            Ok(one_line(&s, 120))
        }
    };
    Ok(Some(match f("action").as_str() {
        "" | "none" => return Ok(None),
        "open_app" => Action::OpenApp(named(target)?),
        "open_settings" => match page(&target) {
            Some(p) => Action::OpenSettings(p),
            None => return said("There is no such settings page"),
        },
        "call" => Action::Call(named(target)?),
        "send_text" => {
            let words = message(&text);
            if words.is_empty() {
                return said("The message is empty");
            }
            Action::Text {
                to: named(target)?,
                words,
            }
        }
        "set_alarm" => {
            let (h, m) = value.split_once(':').unwrap_or(("", ""));
            let days = target.split(',').filter(|d| !d.trim().is_empty());
            let days: std::result::Result<Vec<u8>, _> = days.map(|d| d.trim().parse()).collect();
            let n = |s: &str| s.parse().unwrap_or(-1);
            alarm(
                n(h),
                n(m),
                days.or_else(|_| said("Those are not days"))?,
                &text,
            )?
        }
        "set_timer" => timer(value.parse().unwrap_or(0), &text)?,
        "quieten" => Action::Quieten,
        "snooze" => Action::Snooze,
        "silent" => Action::Silent(switch(&value)?),
        "volume" => match Volume::from_word(&target.to_lowercase()) {
            Some(k) => Action::Volume(k, change(&value)?),
            None => return said("There is no such volume"),
        },
        "brightness" => Action::Brightness(change(&value)?),
        "wifi" => Action::Wifi(switch(&value)?),
        "torch" => Action::Torch(switch(&value)?),
        "time" => Action::Time,
        "home" => Action::Home,
        "back" => Action::Back,
        "use_apps" => Action::UseApps(message(&text)),
        "read_screen" => Action::ReadScreen,
        "tap" => Action::Tap(named(target)?),
        "type" => Action::Type {
            into: named(target)?,
            words: one_line(&text, 500),
        },
        SCROLL => Action::Scroll {
            down: value != "up",
        },
        _ => return said("That is not something the assistant can do"),
    }))
}

/// The shape every AI must answer in.
pub fn shape() -> Value {
    let mut names: Vec<&str> = FOR_AI.iter().map(|a| a.0).collect();
    names.push(SCROLL);
    let s = |d: &str| json!({"type": "string", "description": d});
    json!({
        "type": "object",
        "properties": {
            "say": s("What to tell the user, in one or two short sentences of plain UK English. Empty if there is nothing to say yet"),
            "action": {"type": "string", "enum": names, "description": "The one thing to do now"},
            "target": s("See the action. Empty if not used"),
            "text": s("See the action. Empty if not used"),
            "value": s("See the action. Empty if not used"),
            "done": {"type": "boolean", "description": "True when nothing is left to do after this action"}
        },
        "required": ["say", "action", "target", "text", "value", "done"],
        "additionalProperties": false
    })
}

/// The list of actions, for the instructions.
pub fn menu() -> String {
    let mut out: Vec<String> = FOR_AI
        .iter()
        .map(|(n, how)| format!("- {n}: {how}"))
        .collect();
    out.push(format!("- {SCROLL}: value: down or up"));
    out.join("\n")
}
