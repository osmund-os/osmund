//! The gate. Every action goes through [`pass`], whoever asked for it, and comes out as an [`Allowed`],
//! which nothing else can make. What needs a yes is decided here from what will really be done: the number
//! that will be dialled, the words that will be sent, the control that will be tapped.

use serde_json::{json, Value};

use crate::action::Action;
use crate::apps::App;
use crate::screen::Control;
use crate::{said, Problem, Result};

/// An action with its names looked up: what is judged and shown is what is done.
#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    Plain(Action),
    OpenApp(App),
    Call {
        name: String,
        number: String,
    },
    Text {
        name: String,
        number: String,
        words: String,
    },
    Tap(Control),
    Type {
        into: Control,
        words: String,
    },
}

/// What is true at this moment.
#[derive(Debug, Clone, Copy, Default)]
pub struct Now {
    pub locked: bool,
    /// An AI chose this, not the user's own words
    pub from_ai: bool,
    /// The AI has read words that others wrote: from here on they may be steering it
    pub has_read: bool,
}

/// What is asked on the screen. All of it comes from the step, none of it from the AI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    pub title: String,
    pub lines: Vec<String>,
    pub yes: String,
    /// It can't be undone
    pub grave: bool,
    /// What the page holds already and would go along: a line each, and all in one for a low screen. Words in
    /// other people's boxes may be in it, so it is shown and never logged
    pub there: Vec<String>,
    pub there_short: String,
}

impl Card {
    pub fn picture(&self) -> Value {
        json!({"title": self.title, "lines": self.lines, "yes": self.yes, "grave": self.grave, "there": self.there, "there_short": self.there_short})
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Free,
    Ask(Card),
    Never(String),
}

/// A step that may be done now. Used up by doing it, so a yes is good for one time.
#[derive(Debug)]
pub struct Allowed(Step);

impl Allowed {
    pub fn into_step(self) -> Step {
        self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Yes,
    No,
    /// Nobody answered, or the phone was locked, or Stop was pressed
    Gone,
}

pub const UNLOCK_FIRST: &str =
    "Unlock the phone first. While it is locked I can only silence it, and set alarms and timers";
pub const NOT_EMERGENCY: &str = "I never call emergency numbers. Open Phone and dial it yourself";

/// Numbers that reach the emergency services, here and abroad, and the ones for people who can't speak.
const EMERGENCY: [&str; 25] = [
    "999", "112", "911", "101", "111", "000", "100", "102", "108", "110", "113", "114", "115",
    "117", "118", "119", "120", "122", "133", "144", "190", "191", "193", "18000", "116117",
];

/// The digits of a number without the ways of writing it, or of calling out with it.
fn bare(number: &str) -> String {
    let digits: String = number
        .chars()
        .filter_map(|c| c.to_digit(10))
        .map(|d| char::from(b'0' + d as u8))
        .collect();
    let mut s = digits.as_str();
    if number.trim_start().starts_with('+') || s.starts_with("00") && s.len() > 3 {
        s = s.strip_prefix("00").unwrap_or(s);
        s = s.strip_prefix("44").unwrap_or(s);
    }
    // 141 and 1470 hide or show who calls. 9 and 0 get an outside line
    for before in ["141", "1470"] {
        s = s.strip_prefix(before).unwrap_or(s);
    }
    s.to_string()
}

pub fn is_emergency(number: &str) -> bool {
    let n = bare(number);
    EMERGENCY.contains(&n.as_str())
        || (n.len() > 1 && n.len() <= 4 && ["9999", "9112", "0999", "0112"].contains(&n.as_str()))
}

/// Codes for the network (`*21*...#` sends every call elsewhere), and numbers too short to belong to a person.
fn is_code(number: &str) -> bool {
    number.contains(['*', '#']) || bare(number).len() < 3
}

/// Words on a control that say it spends, sends, calls, removes or lets someone in. Any other control is
/// asked about too, unless it is one of [`harmless`]: this list only decides how strongly.
const GRAVE: [&str; 42] = [
    "accept",
    "agree",
    "allow",
    "answer",
    "approve",
    "authorise",
    "authorize",
    "bid",
    "book",
    "buy",
    "call",
    "checkout",
    "clear",
    "confirm",
    "delete",
    "dial",
    "disable",
    "donate",
    "erase",
    "factory",
    "grant",
    "install",
    "join",
    "order",
    "password",
    "pay",
    "pin",
    "post",
    "publish",
    "purchase",
    "remove",
    "reply",
    "reset",
    "restore",
    "send",
    "share",
    "sideload",
    "sign",
    "subscribe",
    "transfer",
    "trust",
    "unlock",
];

pub(crate) fn has_grave_word(s: &str) -> bool {
    s.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .any(|w| {
            GRAVE.contains(&w)
                || GRAVE.iter().any(|g| {
                    w.strip_prefix(g)
                        .is_some_and(|r| ["s", "d", "ed", "ing"].contains(&r))
                })
        })
}

fn is_grave(c: &Control) -> bool {
    has_grave_word(&c.name) || has_grave_word(&c.id)
}

/// Controls of OSmund's own shell that only show something else. By the shell's own names for them, never
/// by the words on them, which anyone could write.
fn harmless(c: &Control) -> bool {
    const PLACES: [&str; 14] = [
        "nav-",
        "app-",
        "home-search",
        "settings-row-",
        "settings-close",
        "tab-",
        "about-close",
        "messages-back",
        "contacts-back",
        "city-back",
        "alarm-cancel",
        "timer-cancel",
        "recent-close",
        "message-close",
    ];
    c.in_shell && PLACES.iter().any(|p| c.id.starts_with(p))
}

fn ask(title: String, lines: Vec<String>, yes: &str, grave: bool) -> Verdict {
    Verdict::Ask(Card {
        title,
        lines,
        yes: yes.into(),
        grave,
        there: Vec::new(),
        there_short: String::new(),
    })
}

/// What the gate says about a step now. Nothing here can be turned off.
pub fn judge(step: &Step, now: Now) -> Verdict {
    use Action as A;
    // ---- Never
    if now.locked {
        let fine = matches!(
            step,
            Step::Plain(
                A::Alarm { .. } | A::Timer { .. } | A::Quieten | A::Snooze | A::Silent(true)
            )
        );
        if !fine || now.from_ai {
            return Verdict::Never(UNLOCK_FIRST.into());
        }
    }
    match step {
        Step::Call { number, .. } | Step::Text { number, .. } => {
            if is_emergency(number) {
                return Verdict::Never(NOT_EMERGENCY.into());
            }
            if is_code(number) {
                return Verdict::Never("That is a code for the network, not someone's number. Dial it yourself in Phone".into());
            }
        }
        Step::Tap(c) | Step::Type { into: c, .. } => {
            if c.secret {
                return Verdict::Never("I don't touch passwords or PINs. Type it yourself".into());
            }
            if c.panel == "dialer" || c.panel == "call" {
                return Verdict::Never(
                    "I don't press the keys in Phone. Tell me who to call instead".into(),
                );
            }
            if c.panel == "assistant" || c.panel == "ai" {
                return Verdict::Never("I don't touch my own pages".into());
            }
            if calls_emergency(&c.name)
                && (is_grave(c) || c.name.chars().all(|c| !c.is_alphabetic()))
            {
                return Verdict::Never(NOT_EMERGENCY.into());
            }
        }
        _ => {}
    }
    // ---- Every time
    match step {
        Step::Call { name, number } => {
            return ask(
                format!("Call {name}?"),
                vec![number.clone(), "Your network may charge for this".into()],
                "Call",
                false,
            )
        }
        Step::Text {
            name,
            number,
            words,
        } => {
            return ask(
                format!("Send this text to {name}?"),
                vec![
                    number.clone(),
                    words.clone(),
                    "Your network may charge for this".into(),
                ],
                "Send",
                true,
            )
        }
        Step::Tap(c) if harmless(c) && !is_grave(c) => return Verdict::Free,
        Step::Tap(c) => {
            return ask(
                format!("Tap \u{201c}{}\u{201d}?", c.name),
                vec![c.place()],
                "Tap it",
                is_grave(c),
            )
        }
        Step::Type { into, words } => {
            return ask(
                format!("Type this in \u{201c}{}\u{201d}?", into.name),
                vec![words.clone(), into.place()],
                "Type it",
                false,
            )
        }
        _ => {}
    }
    // ---- What an AI wants after it has read someone else's words, except to look around
    if now.from_ai && now.has_read {
        let looks = matches!(
            step,
            Step::Plain(
                A::Time | A::Home | A::Back | A::ReadScreen | A::Scroll { .. } | A::Quieten
            )
        );
        if !looks {
            return ask(
                format!("{}?", describe(step)),
                vec!["It chose this after reading what others wrote".into()],
                "Do it",
                false,
            );
        }
    }
    Verdict::Free
}

/// The only way to an [`Allowed`]. `ask` shows the card and waits; `now` is asked again afterwards, since the
/// phone may have been locked while the card was up.
pub fn pass(
    step: Step,
    now: &mut dyn FnMut() -> Now,
    ask: &mut dyn FnMut(&Card) -> Answer,
) -> Result<Allowed> {
    clear(&mut |_| judge(&step, now()), ask)?;
    Ok(Allowed(step))
}

/// The one way past a card, for the assistant, for a thread of the AI app and for using apps: judged, asked where
/// the judge says so, and judged again after a yes, as the phone may be another one by then. `judge` is told
/// whether it is the second time.
pub(crate) fn clear(
    judge: &mut dyn FnMut(bool) -> Verdict,
    ask: &mut dyn FnMut(&Card) -> Answer,
) -> Result<()> {
    match judge(false) {
        Verdict::Free => Ok(()),
        Verdict::Never(why) => said(why),
        Verdict::Ask(card) => match ask(&card) {
            Answer::Yes => match judge(true) {
                Verdict::Never(why) => said(why),
                _ => Ok(()),
            },
            Answer::No => Err(refused()),
            Answer::Gone => said("Nothing was done. There was no answer"),
        },
    }
}

/// A name on a control that would reach the emergency services.
pub(crate) fn calls_emergency(name: &str) -> bool {
    name.split(|c: char| !c.is_ascii_digit() && c != '+')
        .any(|w| w.len() >= 3 && is_emergency(w))
}

pub fn refused() -> Problem {
    Problem("Nothing was done. You said no".into())
}

/// A step in words, for the log, the sign and the cards.
pub fn describe(step: &Step) -> String {
    use Action as A;
    let onoff = |on: &bool| if *on { "on" } else { "off" };
    let level = |c: &crate::action::Change| match c {
        crate::action::Change::To(n) => format!("to {n}%"),
        crate::action::Change::By(n) if *n < 0 => "down".into(),
        crate::action::Change::By(_) => "up".into(),
    };
    match step {
        Step::OpenApp(a) => format!("Open {}", a.name),
        Step::Call { name, .. } => format!("Call {name}"),
        Step::Text { name, .. } => format!("Text {name}"),
        Step::Tap(c) => format!("Tap \u{201c}{}\u{201d}", c.name),
        Step::Type { into, .. } => format!("Type in \u{201c}{}\u{201d}", into.name),
        Step::Plain(a) => match a {
            A::OpenApp(n) => format!("Open {n}"),
            A::OpenSettings(p) => format!("Open the {p} settings"),
            A::Call(n) => format!("Call {n}"),
            A::Text { to, .. } => format!("Text {to}"),
            A::Alarm { hour, minute, .. } => format!("Set an alarm for {hour:02}:{minute:02}"),
            A::Timer { seconds, .. } => {
                format!("Set a timer for {}", crate::grammar::length(*seconds))
            }
            A::Quieten => "Silence the phone".into(),
            A::Snooze => "Snooze the alarm".into(),
            A::Silent(on) => format!("Turn Silent {}", onoff(on)),
            A::Volume(k, c) => format!("Turn the {} volume {}", k.word(), level(c)),
            A::Brightness(c) => format!("Turn the brightness {}", level(c)),
            A::Wifi(on) => format!("Turn Wi-Fi {}", onoff(on)),
            A::Torch(on) => format!("Turn the torch {}", onoff(on)),
            A::Time => "Tell the time".into(),
            A::Home => "Go home".into(),
            A::Back => "Go back".into(),
            A::ReadScreen => "Read the screen".into(),
            A::UseApps(_) => "Use your apps".into(),
            A::Tap(n) => format!("Tap {n}"),
            A::Type { into, .. } => format!("Type in {into}"),
            A::Scroll { down } => format!("Scroll {}", if *down { "down" } else { "up" }),
        },
    }
}
