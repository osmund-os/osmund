//! Simple commands, understood here with no AI and no network. Anything this is not sure of it leaves
//! alone, so that a wrong guess never does something.

use crate::action::{self, Action, Change, Volume};

#[derive(Debug, Clone, PartialEq)]
pub enum Heard {
    Stop,
    Do(Action),
    /// It was understood, and can't be done: say this
    Say(String),
    /// Not a simple command
    Other,
}

/// What the grammar needs to know: the time here, and who there is to call.
pub struct Here<'a> {
    /// Minutes since midnight
    pub minute: u32,
    pub people: &'a dyn Fn() -> Vec<String>,
}

/// A word as compared, and where it starts in what was said.
struct Word {
    w: String,
    at: usize,
}

fn split(text: &str) -> Vec<Word> {
    let mut out: Vec<Word> = Vec::new();
    let mut at = None;
    let mut push = |a: usize, b: usize| {
        let mut w = text[a..b].to_lowercase().replace('\u{2019}', "'");
        w = w
            .trim_matches(|c: char| !c.is_alphanumeric() && c != '+' && c != '%')
            .to_string();
        // a.m. and p.m., wi-fi, five-minute
        if matches!(w.as_str(), "a.m" | "p.m") {
            w = w.replace('.', "");
        }
        if w == "wi-fi" {
            w = "wifi".into();
        }
        let hyphen = w.contains('-')
            && w.split('-')
                .all(|p| !p.is_empty() && p.chars().all(char::is_alphabetic));
        if hyphen {
            out.extend(w.split('-').map(|p| Word { w: p.into(), at: a }));
        } else if !w.is_empty() {
            out.push(Word { w, at: a });
        }
    };
    for (i, c) in text.char_indices() {
        match (c.is_whitespace(), at) {
            (false, None) => at = Some(i),
            (true, Some(a)) => {
                push(a, i);
                at = None;
            }
            _ => {}
        }
    }
    if let Some(a) = at {
        push(a, text.len());
    }
    out
}

const POLITE: [&[&str]; 13] = [
    &["hey", "osmund"],
    &["ok", "osmund"],
    &["okay", "osmund"],
    &["osmund"],
    &["please"],
    &["can", "you"],
    &["could", "you"],
    &["would", "you"],
    &["will", "you"],
    &["i", "want", "you", "to"],
    &["i'd", "like", "you", "to"],
    &["just"],
    &["now"],
];

fn number(w: &str) -> Option<u32> {
    const ONES: [&str; 20] = [
        "zero",
        "one",
        "two",
        "three",
        "four",
        "five",
        "six",
        "seven",
        "eight",
        "nine",
        "ten",
        "eleven",
        "twelve",
        "thirteen",
        "fourteen",
        "fifteen",
        "sixteen",
        "seventeen",
        "eighteen",
        "nineteen",
    ];
    const TENS: [&str; 8] = [
        "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety",
    ];
    if !w.is_empty() && w.len() <= 5 && w.bytes().all(|b| b.is_ascii_digit()) {
        return w.parse().ok();
    }
    let at = |list: &[&str]| {
        list.iter()
            .position(|o| *o == w)
            .and_then(|i| u32::try_from(i).ok())
    };
    at(&ONES)
        .or_else(|| at(&TENS).map(|i| (i + 2) * 10))
        .or((w == "hundred").then_some(100))
}

/// A number at the start of these words, and how many it took: "twenty five", "a hundred", "25".
fn count(w: &[&str]) -> Option<(u32, usize)> {
    let first = *w.first()?;
    if (first == "a" || first == "one") && w.get(1) == Some(&"hundred") {
        return Some((100, 2));
    }
    let n = number(first)?;
    if (20..=90).contains(&n) && n % 10 == 0 && !first.starts_with(|c: char| c.is_ascii_digit()) {
        if let Some(one) = w
            .get(1)
            .and_then(|o| number(o))
            .filter(|o| (1..10).contains(o) && w[1].len() > 1)
        {
            return Some((n + one, 2));
        }
    }
    Some((n, 1))
}

/// How long, in seconds: "an hour and a half", "2 minutes 30 seconds", "half an hour".
fn span(w: &[&str]) -> Option<(u32, usize)> {
    let unit = |s: &str| {
        Some(match s {
            "second" | "seconds" | "sec" | "secs" => 1,
            "minute" | "minutes" | "min" | "mins" => 60,
            "hour" | "hours" | "hr" | "hrs" => 3600,
            _ => return None,
        })
    };
    let mut i = 0;
    let (mut total, mut last) = (0_u32, 0);
    loop {
        let r = &w[i..];
        let skip = usize::from(total > 0 && r.first() == Some(&"and"));
        let r = &r[skip..];
        let half = |r: &[&str]| r.len() >= 2 && r[0] == "a" && r[1] == "half";
        if total > 0 && half(r) && last > 1 {
            // "an hour and a half"
            total += last / 2;
            i += skip + 2;
            break;
        }
        let (n, took) = if r.starts_with(&["half", "a"]) || r.starts_with(&["half", "an"]) {
            (0.5, 2)
        } else if matches!(r.first(), Some(&("a" | "an")))
            && r.get(1).and_then(|u| unit(u)).is_some()
        {
            (1.0, 1)
        } else if let Some((n, took)) = count(r) {
            if r.get(took) == Some(&"and") && half(&r[took + 1..]) {
                (f64::from(n) + 0.5, took + 3)
            } else {
                (f64::from(n), took)
            }
        } else {
            break;
        };
        let Some(u) = r.get(took).and_then(|u| unit(u)) else {
            break;
        };
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let s = (n * f64::from(u)) as u32;
        total = total.checked_add(s)?;
        last = u;
        i += skip + took + 1;
    }
    (total > 0).then_some((total, i))
}

/// How long, in words.
pub fn length(seconds: u32) -> String {
    let part = |n: u32, word: &str| match n {
        0 => String::new(),
        1 => format!("1 {word}"),
        _ => format!("{n} {word}s"),
    };
    [
        part(seconds / 3600, "hour"),
        part(seconds / 60 % 60, "minute"),
        part(seconds % 60, "second"),
    ]
    .into_iter()
    .filter(|p| !p.is_empty())
    .collect::<Vec<_>>()
    .join(" ")
}

/// A time of day, in minutes since midnight. Without "am" or "pm" it is the next one there is.
fn time(w: &[&str], now: u32) -> Option<(u32, usize)> {
    let hour_word = |s: &str| match s {
        "noon" | "midday" => Some(12 * 60),
        "midnight" => Some(0),
        _ => None,
    };
    if let Some(m) = w.first().and_then(|s| hour_word(s)) {
        return Some((m, 1));
    }
    let mut suffix = None;
    let (mut h, m, mut i, mut exact);
    let to_hour = |w: &[&str]| count(w).filter(|(h, _)| (1..=12).contains(h));
    if w.first() == Some(&"half") {
        let past = usize::from(w.get(1) == Some(&"past"));
        let (hh, took) = to_hour(w.get(1 + past..)?)?;
        (h, m, i, exact) = (hh, 30, 1 + past + took, false);
    } else if let Some((mins, took)) = if w.first() == Some(&"quarter") {
        Some((15, 1))
    } else if w.first() == Some(&"a") && w.get(1) == Some(&"quarter") {
        Some((15, 2))
    } else {
        count(w).filter(|(n, _)| *n < 60)
    }
    .map(|(n, t)| {
        (
            n,
            t + usize::from(matches!(w.get(t), Some(&("minutes" | "minute")))),
        )
    })
    .filter(|(_, t)| matches!(w.get(*t), Some(&("past" | "to"))))
    {
        let (hh, more) = to_hour(w.get(took + 1..)?)?;
        let to = w[took] == "to";
        (h, m, i, exact) = if to {
            ((hh + 11) % 12, 60 - mins, took + 1 + more, false)
        } else {
            (hh, mins, took + 1 + more, false)
        };
        if to && h == 0 {
            h = 12;
        }
    } else {
        let mut first = (*w.first()?).to_string();
        for s in ["am", "pm"] {
            if let Some(r) = first.strip_suffix(s).filter(|r| !r.is_empty()) {
                suffix = Some(s == "pm");
                first = r.to_string();
                break;
            }
        }
        if let Some((a, b)) = first.split_once([':', '.']) {
            if b.len() != 2 {
                return None;
            }
            (h, m, i) = (number(a)?, number(b)?, 1);
            exact = a.len() == 2 && a.starts_with('0') || h > 12;
        } else if first.len() == 4 && first.bytes().all(|b| b.is_ascii_digit()) {
            (h, m, i, exact) = (first[..2].parse().ok()?, first[2..].parse().ok()?, 1, true);
        } else {
            let (n, took) = if suffix.is_some() {
                (number(&first)?, 1)
            } else {
                count(w)?
            };
            h = n;
            i = took;
            exact = h > 12;
            // "seven thirty", "seven oh five", never "7 5"
            let (more, took) = if matches!(w.get(i), Some(&("oh" | "o"))) {
                let (n, t) = count(w.get(i + 1..)?)?;
                (n, t + 1)
            } else {
                count(&w[i..]).filter(|(n, _)| *n >= 10).unwrap_or((0, 0))
            };
            m = more;
            i += took;
        }
    }
    if h > 23 || m > 59 {
        return None;
    }
    if w.get(i) == Some(&"o'clock") {
        i += 1;
    }
    if suffix.is_none() {
        let rest = &w[i..];
        for (say, pm) in [
            (&["am"][..], false),
            (&["pm"], true),
            (&["in", "the", "morning"], false),
            (&["this", "morning"], false),
            (&["tomorrow", "morning"], false),
            (&["in", "the", "afternoon"], true),
            (&["this", "afternoon"], true),
            (&["in", "the", "evening"], true),
            (&["this", "evening"], true),
            (&["tonight"], true),
            (&["at", "night"], true),
            (&["tomorrow", "afternoon"], true),
            (&["tomorrow", "evening"], true),
        ] {
            if rest.starts_with(say) {
                suffix = Some(pm);
                // "tomorrow" is still to be read
                i += if say[0] == "tomorrow" { 0 } else { say.len() };
                break;
            }
        }
    }
    match suffix {
        Some(pm) if h <= 12 => {
            h = h % 12 + if pm { 12 } else { 0 };
            exact = true;
        }
        _ => {}
    }
    let at = h * 60 + m;
    if exact || h == 0 {
        return Some((at, i));
    }
    let early = h % 12 * 60 + m;
    let late = early + 720;
    let wait = |t: u32| (t + 1440 - now - 1) % 1440;
    Some((
        if wait(early) <= wait(late) {
            early
        } else {
            late
        },
        i,
    ))
}

/// Days that come round again: "every weekday", "on weekends", "every Monday and Friday".
fn days(w: &[&str]) -> Option<(Vec<u8>, usize)> {
    const NAMES: [&str; 7] = [
        "monday",
        "tuesday",
        "wednesday",
        "thursday",
        "friday",
        "saturday",
        "sunday",
    ];
    let mut i = usize::from(matches!(w.first(), Some(&("on" | "every"))));
    let every = w.first() == Some(&"every");
    let d = *w.get(i)?;
    let fixed: Option<Vec<u8>> = match d {
        "day" | "days" if every => Some((1..=7).collect()),
        "weekday" | "weekdays" => Some((1..=5).collect()),
        "weekend" | "weekends" => Some(vec![6, 7]),
        "morning" if every => Some((1..=7).collect()),
        _ => None,
    };
    if let Some(f) = fixed {
        return Some((f, i + 1));
    }
    let mut out = Vec::new();
    while let Some(s) = w.get(i) {
        if *s == "and" && !out.is_empty() {
            i += 1;
            continue;
        }
        // "on Monday" is once, which the clock can't do. "Mondays" and "every Monday" come round
        let one = NAMES
            .iter()
            .position(|n| n == s && every || s.strip_suffix('s') == Some(n));
        let Some(n) = one.and_then(|n| u8::try_from(n).ok()) else {
            break;
        };
        out.push(n + 1);
        i += 1;
    }
    (!out.is_empty()).then_some((out, i))
}

fn percent(w: &[&str]) -> Option<u8> {
    let w = match w {
        [a @ .., "percent"] => a,
        a => a,
    };
    match w {
        ["half"] => return Some(50),
        ["full" | "max" | "maximum"] => return Some(100),
        ["off" | "minimum"] => return Some(0),
        _ => {}
    }
    if let [one] = w {
        if let Some(n) = one.strip_suffix('%') {
            return number(n)
                .filter(|n| *n <= 100)
                .and_then(|n| u8::try_from(n).ok());
        }
    }
    count(w)
        .filter(|(n, took)| *took == w.len() && *n <= 100)
        .and_then(|(n, _)| u8::try_from(n).ok())
}

/// What was said, once the politeness is off it.
pub fn parse(text: &str, here: &Here<'_>) -> Heard {
    let words = split(text);
    let mut from = 0;
    let all: Vec<&str> = words.iter().map(|w| w.w.as_str()).collect();
    while let Some(p) = POLITE
        .iter()
        .find(|p| all[from..].starts_with(p) && all.len() > from + p.len())
    {
        from += p.len();
    }
    let mut to = all.len();
    while to > from + 1 && matches!(all[to - 1], "please" | "thanks" | "now") {
        to -= 1;
    }
    if to > from + 2 && all[to - 2..to] == ["thank", "you"] {
        to -= 2;
    }
    let w = &all[from..to];
    if w.is_empty() {
        return Heard::Other;
    }
    if let Some(h) = fixed(w) {
        return h;
    }
    if let Some(h) = clock(w, here.minute) {
        return h;
    }
    if let Some(a) = switches(w) {
        return Heard::Do(a);
    }
    // These keep the words as they were said
    let tail = |i: usize| words.get(from + i).map_or("", |w| text[w.at..].trim());
    people(w, &tail, here)
        .or_else(|| places(w, &tail))
        .unwrap_or(Heard::Other)
}

fn fixed(w: &[&str]) -> Option<Heard> {
    use Action as A;
    Some(Heard::Do(match w.join(" ").as_str() {
        "stop" | "cancel" | "never mind" | "nevermind" | "forget it" | "stop it"
        | "stop listening" | "abort" => return Some(Heard::Stop),
        "quiet"
        | "be quiet"
        | "silence"
        | "silence it"
        | "shut up"
        | "hush"
        | "silence the phone"
        | "stop ringing"
        | "stop the alarm"
        | "stop the timer"
        | "stop alarm"
        | "stop timer"
        | "stop that noise"
        | "turn off that alarm" => A::Quieten,
        "snooze" | "snooze it" | "snooze the alarm" | "snooze that" | "five more minutes"
        | "ten more minutes" => A::Snooze,
        "silent"
        | "silent mode"
        | "go silent"
        | "silent on"
        | "turn on silent"
        | "turn silent on"
        | "turn on silent mode"
        | "turn silent mode on"
        | "silent mode on"
        | "put the phone on silent"
        | "put my phone on silent" => A::Silent(true),
        "silent off"
        | "turn off silent"
        | "turn silent off"
        | "turn off silent mode"
        | "turn silent mode off"
        | "silent mode off"
        | "ringer on"
        | "turn the ringer on" => A::Silent(false),
        "what time is it" | "what's the time" | "what is the time" | "tell me the time"
        | "time" => A::Time,
        "home" | "go home" | "go to home" | "home screen" | "go to the home screen" => A::Home,
        "back" | "go back" => A::Back,
        "read the screen"
        | "read my screen"
        | "read this"
        | "what's on the screen"
        | "what's on my screen"
        | "what is on the screen"
        | "what is on my screen" => A::ReadScreen,
        "scroll down" | "scroll" => A::Scroll { down: true },
        "scroll up" => A::Scroll { down: false },
        "louder" | "turn it up" | "volume up" => A::Volume(Volume::Media, Change::By(15)),
        "quieter" | "turn it down" | "volume down" => A::Volume(Volume::Media, Change::By(-15)),
        "mute" | "mute it" | "mute the sound" | "mute the music" => {
            A::Volume(Volume::Media, Change::To(0))
        }
        "brighter" | "make it brighter" | "brightness up" => A::Brightness(Change::By(15)),
        "dimmer" | "darker" | "make it dimmer" | "make it darker" | "dim the screen"
        | "brightness down" => A::Brightness(Change::By(-15)),
        _ => return None,
    }))
}

/// The label after "for", "called" or "named", or none. Anything else left over means this wasn't it.
fn label(w: &[&str]) -> Option<String> {
    match w {
        [] => Some(String::new()),
        ["for" | "called" | "named" | "labelled", rest @ ..] if !rest.is_empty() => {
            Some(rest.join(" "))
        }
        ["to", rest @ ..] if !rest.is_empty() => Some(rest.join(" ")),
        _ => None,
    }
}

fn clock(w: &[&str], now: u32) -> Option<Heard> {
    // ---- Timers: "set a timer for 5 minutes", "5 minute timer", "start a 10 minute timer for eggs"
    let mut r = w;
    if matches!(
        r.first(),
        Some(&("set" | "start" | "make" | "create" | "add"))
    ) {
        r = &r[1..];
    }
    let bare = if matches!(r.first(), Some(&("a" | "an" | "the"))) {
        &r[1..]
    } else {
        r
    };
    if let ["timer", "for" | "of", rest @ ..] = bare {
        let (s, took) = span(rest)?;
        return Some(made(action::timer(s.into(), &label(&rest[took..])?)));
    }
    for r in [r, bare] {
        if let Some((s, took)) = span(r) {
            if let ["timer", rest @ ..] = &r[took..] {
                return Some(made(action::timer(s.into(), &label(rest)?)));
            }
        }
    }
    // ---- Alarms: "wake me up at 7", "alarm for half past six on weekdays called gym"
    let rest = if let ["wake", "me", rest @ ..] = w {
        let rest = rest.strip_prefix(&["up"]).unwrap_or(rest);
        rest.strip_prefix(&["at"]).unwrap_or(rest)
    } else if let ["alarm", rest @ ..] = bare {
        match rest {
            ["for" | "at", rest @ ..] => rest,
            _ => rest,
        }
    } else {
        return None;
    };
    // The day may come first: "alarm for tomorrow at 7", "alarm every weekday at 7"
    let (mut tomorrow, mut on, mut i) = (false, Vec::new(), 0);
    let mut at = None;
    while i < rest.len() {
        let r = &rest[i..];
        if matches!(r[0], "at" | "for") && at.is_none() {
            i += 1;
        } else if r[0] == "tomorrow" && !tomorrow {
            tomorrow = true;
            i += 1;
            if at.is_some() && matches!(rest.get(i), Some(&("morning" | "afternoon" | "evening"))) {
                i += 1;
            }
        } else if let Some((d, took)) = days(r).filter(|_| on.is_empty()) {
            on = d;
            i += took;
        } else if let Some((t, took)) = time(r, now).filter(|_| at.is_none()) {
            at = Some(t);
            i += took;
        } else {
            break;
        }
    }
    let at = at?;
    let name = label(&rest[i..])?;
    // An alarm rings at the next time there is. "Tomorrow" is only true if that is not today
    if tomorrow && at > now {
        return Some(Heard::Say(format!(
            "The clock would ring today at {:02}:{:02}, not tomorrow. Ask me again after that time",
            at / 60,
            at % 60
        )));
    }
    Some(made(action::alarm(
        (at / 60).into(),
        (at % 60).into(),
        on,
        &name,
    )))
}

fn made(a: crate::Result<Action>) -> Heard {
    match a {
        Ok(a) => Heard::Do(a),
        Err(e) => Heard::Say(e.0),
    }
}

fn switches(w: &[&str]) -> Option<Action> {
    // "turn on the torch", "turn the torch on", "torch on"
    let rest = match w {
        ["turn" | "switch", rest @ ..] => rest,
        _ => w,
    };
    let (thing, on): (&[&str], bool) = match rest {
        ["on", t @ ..] | [t @ .., "on"] => (t, true),
        ["off", t @ ..] | [t @ .., "off"] => (t, false),
        _ => return level(w),
    };
    let thing = match thing {
        ["the" | "my", t @ ..] => t,
        t => t,
    };
    match thing {
        ["wifi"] => Some(Action::Wifi(on)),
        ["torch" | "flashlight" | "light"] => Some(Action::Torch(on)),
        _ => level(w),
    }
}

fn level(w: &[&str]) -> Option<Action> {
    let w = match w {
        ["turn" | "set" | "make" | "put", rest @ ..] => rest,
        _ => w,
    };
    let w: Vec<&str> = w
        .iter()
        .copied()
        .filter(|s| !matches!(*s, "the" | "my"))
        .collect();
    // "up" and "down" may come first: "turn up the volume"
    let (way, w) = match w.as_slice() {
        ["up", r @ ..] => (Some(15), r),
        ["down", r @ ..] => (Some(-15), r),
        r => (None, r),
    };
    let (kind, rest) = match w {
        ["volume", r @ ..] => (Some(Volume::Media), r),
        [k, "volume", r @ ..] => (Some(Volume::from_word(k)?), r),
        ["music" | "sound", r @ ..] => (Some(Volume::Media), r),
        ["ringer", r @ ..] => (Some(Volume::Ringer), r),
        ["brightness", r @ ..] | ["screen", "brightness", r @ ..] => (None, r),
        _ => return None,
    };
    let change = match (way, rest) {
        (Some(by), []) => Change::By(by),
        (None, ["up"]) => Change::By(15),
        (None, ["down"]) => Change::By(-15),
        (_, ["to" | "at", r @ ..] | ["up" | "down", "to", r @ ..]) => Change::To(percent(r)?),
        (None, r) if !r.is_empty() => Change::To(percent(r)?),
        _ => return None,
    };
    Some(kind.map_or(Action::Brightness(change), |k| Action::Volume(k, change)))
}

/// How many words at the start are someone's name, the longest that fits.
fn who(w: &[&str], here: &Here<'_>) -> Option<usize> {
    let names: Vec<Vec<String>> = (here.people)()
        .iter()
        .map(|n| split(n).into_iter().map(|w| w.w).collect())
        .collect();
    let fits = |n: &[String], take: usize| {
        take <= n.len() && w.len() >= take && n[..take].iter().zip(w).all(|(a, b)| a == b)
    };
    names
        .iter()
        .filter_map(|n| {
            (fits(n, n.len()) && !n.is_empty())
                .then_some(n.len())
                .or_else(|| fits(n, 1).then_some(1))
        })
        .max()
}

fn is_number(w: &[&str]) -> bool {
    let all: String = w.concat();
    let digits = all.bytes().filter(u8::is_ascii_digit).count();
    digits >= 3
        && all
            .chars()
            .all(|c| c.is_ascii_digit() || "+-()".contains(c))
}

type Tail<'a> = &'a dyn Fn(usize) -> &'a str;

fn people(w: &[&str], tail: Tail<'_>, here: &Here<'_>) -> Option<Heard> {
    if let ["call" | "ring" | "phone" | "dial", rest @ ..] = w {
        if rest.is_empty() {
            return None;
        }
        // Someone who isn't known is still a call that was asked for: say so, never guess
        if is_number(rest) || who(rest, here) == Some(rest.len()) || rest.len() <= 3 {
            return Some(Heard::Do(Action::Call(rest.join(" "))));
        }
        return None;
    }
    let start = match w {
        ["text" | "message", ..] => 1,
        ["send", "a", "text" | "message", "to", ..] => 4,
        ["send", "a", "text" | "message", ..] => 3,
        ["send", "text" | "message", "to", ..] => 3,
        // "send Sam a message saying..."
        ["send", rest @ ..] => {
            let n = who(rest, here)?;
            if !matches!(rest.get(n..n + 2), Some(["a", "text" | "message"])) {
                return None;
            }
            return write(&w[1..1 + n], n + 3, w, tail);
        }
        _ => return None,
    };
    let rest = &w[start..];
    let n = if let Some(n) = who(rest, here) {
        n
    } else {
        // A number, or a name that ends at "saying"
        let digits = rest.iter().take_while(|s| is_part_of_number(s)).count();
        if is_number(&rest[..digits]) {
            digits
        } else {
            rest.iter()
                .position(|s| *s == "saying")
                .filter(|n| *n > 0)?
        }
    };
    write(&rest[..n], start + n, w, tail)
}

fn is_part_of_number(s: &str) -> bool {
    s.chars().all(|c| c.is_ascii_digit() || "+-()".contains(c))
}

/// The message, as it was said. It starts at word `from`, after any "saying".
fn write(to: &[&str], from: usize, w: &[&str], tail: Tail<'_>) -> Option<Heard> {
    let skip = match w.get(from..)? {
        ["saying" | "that", ..] => 1,
        ["to", "say", ..] => 2,
        [] => {
            return Some(Heard::Say(format!(
                "What should the text to {} say? Say it all in one go",
                to.join(" ")
            )))
        }
        _ => 0,
    };
    let words = action::message(tail(from + skip));
    if words.is_empty() || w.len() <= from + skip {
        return None;
    }
    let mut c = words.chars();
    let words = c
        .next()
        .map_or_else(String::new, |f| f.to_uppercase().chain(c).collect());
    Some(Heard::Do(Action::Text {
        to: to.join(" "),
        words,
    }))
}

fn places(w: &[&str], tail: Tail<'_>) -> Option<Heard> {
    let (verb, rest) = w.split_first()?;
    let rest = match rest {
        ["the" | "my", r @ ..] => r,
        r => r,
    };
    if rest.is_empty() || (rest.len() > 5 && *verb != "type") {
        return None;
    }
    match *verb {
        "open" | "launch" | "start" | "show" => {
            if let [p @ .., "settings"] = rest {
                if p.is_empty() {
                    return Some(Heard::Do(Action::OpenSettings("root")));
                }
                if let Some(page) = action::page(&p.join(" ")) {
                    return Some(Heard::Do(Action::OpenSettings(page)));
                }
            }
            if let ["me", ..] = rest {
                return None;
            }
            let name = rest
                .strip_suffix(&["app"])
                .filter(|r| !r.is_empty())
                .unwrap_or(rest);
            Some(Heard::Do(Action::OpenApp(name.join(" "))))
        }
        "tap" | "press" => Some(Heard::Do(Action::Tap(
            rest.strip_prefix(&["on"]).unwrap_or(rest).join(" "),
        ))),
        "type" => {
            // The box is after the last "in" or "into"
            let at = w
                .iter()
                .rposition(|s| matches!(*s, "in" | "into"))
                .filter(|i| *i > 1 && i + 1 < w.len())?;
            let into = w[at + 1..]
                .iter()
                .copied()
                .filter(|s| *s != "the")
                .collect::<Vec<_>>()
                .join(" ");
            let (all, after) = (tail(1), tail(at));
            let words = all.strip_suffix(after)?.trim();
            Some(Heard::Do(Action::Type {
                into,
                words: words.into(),
            }))
        }
        _ => None,
    }
}
