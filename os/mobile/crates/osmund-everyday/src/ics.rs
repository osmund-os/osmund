//! iCalendar files (RFC 5545), read with suspicion and written by the book. A file from somebody else is only ever
//! text to us: nothing in it is fetched, opened or run, and how long, deep and many is limited.

use std::collections::HashMap;

use osmund_clock::commands::local_zone;
use osmund_clock::zone::Zone;

use crate::days::{date, day_of, month_length, weekday};
use crate::{said, Result};

pub const DAY: i64 = 86_400;
/// How large a file, and how much of it, is read.
pub const LARGEST: u64 = 5_000_000;
const MOST_EVENTS: usize = 5000;
const LONGEST_LINE: usize = 20_000;
const DEEPEST: usize = 4;
const MOST_LINES: usize = 200_000;

// ---- Lines and parts

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub name: String,
    pub with: Vec<(String, String)>,
    pub value: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Part {
    pub name: String,
    pub lines: Vec<Line>,
    pub parts: Vec<Part>,
}

impl Line {
    pub fn new(name: &str, value: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            with: vec![],
            value: value.into(),
        }
    }
    fn read(text: &str) -> Option<Self> {
        // The first colon that isn't between quotes ends the name and what goes with it
        let mut quoted = false;
        let at = text.char_indices().find(|(_, c)| {
            quoted ^= *c == '"';
            *c == ':' && !quoted
        })?;
        let (head, value) = (&text[..at.0], &text[at.0 + 1..]);
        let mut quoted = false;
        let mut all = head.split(|c: char| {
            quoted ^= c == '"';
            c == ';' && !quoted
        });
        let name = all.next()?.to_ascii_uppercase();
        if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
            return None;
        }
        let with = all
            .filter_map(|p| p.split_once('='))
            .map(|(k, v)| (k.to_ascii_uppercase(), v.trim_matches('"').to_string()))
            .collect();
        Some(Self {
            name,
            with,
            value: value.into(),
        })
    }
    fn with(&self, name: &str) -> Option<&str> {
        self.with.iter().find(|w| w.0 == name).map(|w| w.1.as_str())
    }
    fn write(&self, out: &mut String) {
        let mut line = self.name.clone();
        for (k, v) in &self.with {
            // A quote can't be written at all
            let v = v.replace('"', "'");
            if v.contains([':', ';', ',']) {
                line += &format!(";{k}=\"{v}\"");
            } else {
                line += &format!(";{k}={v}");
            }
        }
        line.push(':');
        line += &self.value;
        // At most 75 bytes, and never in the middle of a letter
        let mut room = 75;
        for c in line.chars().filter(|c| !matches!(c, '\r' | '\n')) {
            if c.len_utf8() > room {
                out.push_str("\r\n ");
                room = 74;
            }
            room -= c.len_utf8();
            out.push(c);
        }
        out.push_str("\r\n");
    }
}

impl Part {
    pub fn line(&self, name: &str) -> Option<&Line> {
        self.lines.iter().find(|l| l.name == name)
    }
    pub fn words(&self, name: &str) -> String {
        self.line(name).map(|l| plain(&l.value)).unwrap_or_default()
    }
    pub fn put(&mut self, line: Line) {
        let at = self.lines.iter().position(|l| l.name == line.name);
        self.lines.retain(|l| l.name != line.name);
        self.lines.insert(at.unwrap_or(self.lines.len()), line);
    }
    pub fn take(&mut self, name: &str) {
        self.lines.retain(|l| l.name != name);
    }
    fn write(&self, out: &mut String) {
        out.push_str(&format!("BEGIN:{}\r\n", self.name));
        for l in &self.lines {
            l.write(out);
        }
        for p in &self.parts {
            p.write(out);
        }
        out.push_str(&format!("END:{}\r\n", self.name));
    }
}

/// Words out of a value: \n is a new line, \, a comma.
fn plain(value: &str) -> String {
    let mut out = String::new();
    let mut all = value.chars();
    while let Some(c) = all.next() {
        if c == '\\' {
            match all.next() {
                Some('n' | 'N') => out.push('\n'),
                Some(o) => out.push(o),
                None => {}
            }
        } else if !c.is_control() || c == '\t' {
            out.push(c);
        }
    }
    out
}

/// And back in.
pub fn escaped(words: &str) -> String {
    let mut out = String::new();
    for c in words.chars() {
        match c {
            '\n' => out.push_str("\\n"),
            '\\' | ',' | ';' => {
                out.push('\\');
                out.push(c);
            }
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// The events of a file.
pub fn read(bytes: &[u8]) -> Result<Vec<Part>> {
    let text = String::from_utf8_lossy(bytes);
    let text = text.trim_start_matches('\u{feff}');
    // A line that begins with a space goes on from the one before
    let mut lines: Vec<String> = vec![];
    for l in text.split('\n').take(MOST_LINES) {
        let l = l.strip_suffix('\r').unwrap_or(l);
        if let Some(more) = l.strip_prefix([' ', '\t']) {
            if let Some(last) = lines.last_mut() {
                if last.len() + more.len() <= LONGEST_LINE {
                    last.push_str(more);
                }
            }
        } else if !l.trim().is_empty() {
            let mut cut = l.len().min(LONGEST_LINE);
            while !l.is_char_boundary(cut) {
                cut -= 1;
            }
            lines.push(l[..cut].into());
        }
    }
    if !lines
        .first()
        .is_some_and(|l| l.trim().eq_ignore_ascii_case("BEGIN:VCALENDAR"))
    {
        return said("That is not a calendar file");
    }
    let mut events = vec![];
    let mut open: Vec<Part> = vec![];
    for l in &lines {
        let Some(l) = Line::read(l) else { continue };
        if l.name == "BEGIN" {
            if open.len() >= DEEPEST {
                return said("This calendar file is not put together properly");
            }
            open.push(Part {
                name: l.value.trim().to_ascii_uppercase(),
                ..Part::default()
            });
        } else if l.name == "END" {
            let Some(done) = open.pop() else { break };
            match open.last_mut() {
                Some(_) if done.name == "VEVENT" => {
                    if events.len() == MOST_EVENTS {
                        return said("There are too many events in that file");
                    }
                    events.push(done);
                }
                Some(up) => up.parts.push(done),
                None => {}
            }
        } else if let Some(p) = open.last_mut() {
            if p.lines.len() < 2000 {
                p.lines.push(l);
            }
        }
    }
    Ok(events)
}

/// A whole file, with the time zones it speaks of.
pub fn write(events: &[Part]) -> String {
    let mut out = String::from(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//OSmund//Calendar//EN\r\nCALSCALE:GREGORIAN\r\n",
    );
    let mut zones: Vec<(&str, i64)> = vec![];
    for l in events.iter().flat_map(|e| &e.lines) {
        if let Some(z) = l.with("TZID") {
            if !zones.iter().any(|o| o.0 == z) {
                let year = l.value.get(..4).and_then(|y| y.parse().ok());
                zones.push((z, year.unwrap_or(2027)));
            }
        }
    }
    for (name, year) in zones {
        if let Some(z) = Zone::load(name) {
            zone_part(&z, year).write(&mut out);
        }
    }
    for e in events {
        e.write(&mut out);
    }
    out.push_str("END:VCALENDAR\r\n");
    out
}

/// The rules of a time zone, as they are in a year, for programs that don't know it by name.
fn zone_part(zone: &Zone, year: i64) -> Part {
    let offset = |s: i64| {
        let a = s.abs();
        format!(
            "{}{:02}{:02}",
            if s < 0 { '-' } else { '+' },
            a / 3600,
            a / 60 % 60
        )
    };
    let turn = |at: Option<i64>, was: i64, is: i64| {
        let local = at.map_or(0, |a| a + was);
        let mut lines = vec![Line::new("DTSTART", stamp(local))];
        if at.is_some() {
            let day = local.div_euclid(DAY);
            let (y, m, d) = date(day);
            let week = if d + 7 > month_length(y, m) {
                -1
            } else {
                (d - 1) / 7 + 1
            };
            lines.push(Line::new(
                "RRULE",
                format!(
                    "FREQ=YEARLY;BYMONTH={m};BYDAY={week}{}",
                    NAMES[usize::from(weekday(day)) - 1]
                ),
            ));
        }
        lines.push(Line::new("TZOFFSETFROM", offset(was)));
        lines.push(Line::new("TZOFFSETTO", offset(is)));
        Part {
            name: if is > was { "DAYLIGHT" } else { "STANDARD" }.into(),
            lines,
            parts: vec![],
        }
    };
    let (mut at, end) = (day_of(year, 1, 1) * DAY, day_of(year + 1, 1, 1) * DAY);
    let mut parts = vec![];
    while let Some(next) = zone.next_change(at).filter(|n| *n < end) {
        if parts.len() == 4 {
            break;
        }
        parts.push(turn(Some(next), zone.offset(next - 1), zone.offset(next)));
        at = next;
    }
    if parts.is_empty() {
        let o = zone.offset(at);
        parts.push(turn(None, o, o));
    }
    Part {
        name: "VTIMEZONE".into(),
        lines: vec![Line::new("TZID", zone.name.clone())],
        parts,
    }
}

const NAMES: [&str; 7] = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"];

// ---- Times

/// A time as it stands in a file: on the clocks of a place, or a whole day.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct When {
    /// What the clocks there show, as seconds since 1970 as if they showed UTC
    pub local: i64,
    /// Empty is wherever the phone is
    pub zone: String,
    pub all_day: bool,
}

/// Zones that were read already.
pub struct Zones {
    here: Zone,
    had: HashMap<String, Option<Zone>>,
}

impl Zones {
    pub fn new() -> Self {
        Self::at(local_zone())
    }
    pub fn at(here: Zone) -> Self {
        Self {
            here,
            had: HashMap::new(),
        }
    }
    pub fn here(&self) -> &Zone {
        &self.here
    }
    fn get(&mut self, name: &str) -> &Zone {
        if name.is_empty() {
            return &self.here;
        }
        if !self.had.contains_key(name) {
            if self.had.len() > 200 {
                return &self.here;
            }
            // What Outlook calls them, and names with a maker's folder before them
            let known = match name {
                "GMT Standard Time" => "Europe/London",
                "Greenwich Standard Time" | "UTC" | "Etc/UTC" => "UTC",
                "W. Europe Standard Time" => "Europe/Berlin",
                "Romance Standard Time" => "Europe/Paris",
                "Central Europe Standard Time" => "Europe/Budapest",
                "E. Europe Standard Time" | "GTB Standard Time" => "Europe/Athens",
                "Eastern Standard Time" => "America/New_York",
                "Central Standard Time" => "America/Chicago",
                "Mountain Standard Time" => "America/Denver",
                "Pacific Standard Time" => "America/Los_Angeles",
                "India Standard Time" => "Asia/Kolkata",
                "China Standard Time" => "Asia/Shanghai",
                "Tokyo Standard Time" => "Asia/Tokyo",
                "AUS Eastern Standard Time" => "Australia/Sydney",
                n => n,
            };
            let parts: Vec<&str> = known.split('/').filter(|p| !p.is_empty()).collect();
            let found = if known == "UTC" {
                Some(Zone::utc())
            } else {
                (0..parts.len().min(5)).find_map(|n| Zone::load(&parts[n..].join("/")))
            };
            self.had.insert(name.into(), found);
        }
        self.had[name].as_ref().unwrap_or(&self.here)
    }
    /// The moment it is that time there.
    pub fn moment(&mut self, w: &When) -> i64 {
        self.get(&w.zone).at_local(w.local)
    }
}

impl Default for Zones {
    fn default() -> Self {
        Self::new()
    }
}

/// 20270131T140500
pub fn stamp(local: i64) -> String {
    let (y, m, d) = date(local.div_euclid(DAY));
    let s = local.rem_euclid(DAY);
    format!(
        "{y:04}{m:02}{d:02}T{:02}{:02}{:02}",
        s / 3600,
        s / 60 % 60,
        s % 60
    )
}

fn numbers(t: &str) -> Option<i64> {
    t.bytes()
        .all(|b| b.is_ascii_digit())
        .then(|| t.parse().ok())?
}

impl When {
    fn read(value: &str, zone: &str) -> Option<Self> {
        let v = value.trim();
        let (d, rest) = (v.get(..8)?, v.get(8..)?);
        let (y, m, n) = (numbers(&d[..4])?, numbers(&d[4..6])?, numbers(&d[6..])?);
        if !(1601..=9999).contains(&y)
            || !(1..=12).contains(&m)
            || !(1..=month_length(y, m)).contains(&n)
        {
            return None;
        }
        let day = day_of(y, m, n) * DAY;
        if rest.is_empty() {
            return Some(Self {
                local: day,
                zone: String::new(),
                all_day: true,
            });
        }
        let t = rest.strip_prefix('T')?;
        let (h, mi, s) = (
            numbers(t.get(..2)?)?,
            numbers(t.get(2..4)?)?,
            numbers(t.get(4..6)?)?,
        );
        if h > 23 || mi > 59 || s > 60 {
            return None;
        }
        Some(Self {
            local: day + h * 3600 + mi * 60 + s.min(59),
            zone: if t.ends_with('Z') { "UTC" } else { zone }.into(),
            all_day: false,
        })
    }
    fn of(line: &Line) -> Option<Self> {
        Self::read(&line.value, line.with("TZID").unwrap_or(""))
    }
    pub fn line(&self, name: &str) -> Line {
        let text = stamp(self.local);
        let mut l = Line::new(name, text.clone());
        if self.all_day {
            l.value = text[..8].into();
            l.with.push(("VALUE".into(), "DATE".into()));
        } else if self.zone == "UTC" {
            l.value.push('Z');
        } else if !self.zone.is_empty() {
            l.with.push(("TZID".into(), self.zone.clone()));
        }
        l
    }
    pub fn day(&self) -> i64 {
        self.local.div_euclid(DAY)
    }
}

/// "P1DT2H", "-PT15M" in seconds.
fn length(text: &str) -> Option<i64> {
    let t = text.trim();
    let (sign, t) = t
        .strip_prefix('-')
        .map_or((1, t.strip_prefix('+').unwrap_or(t)), |r| (-1, r));
    let (mut total, mut n, mut any) = (0_i64, String::new(), false);
    for c in t.strip_prefix('P')?.chars() {
        if c.is_ascii_digit() && n.len() < 9 {
            n.push(c);
            continue;
        }
        if c == 'T' && n.is_empty() {
            continue;
        }
        let unit = match c {
            'W' => 7 * DAY,
            'D' => DAY,
            'H' => 3600,
            'M' => 60,
            'S' => 1,
            _ => return None,
        };
        total = total.checked_add(n.parse::<i64>().ok()? * unit)?;
        n.clear();
        any = true;
    }
    (any && n.is_empty()).then_some(sign * total)
}

// ---- Repeats

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Every {
    Day,
    Week,
    Month,
    Year,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
    every: Every,
    step: i64,
    count: Option<usize>,
    until: Option<When>,
    /// (which one of them, 0 is all; 1 is Monday)
    days: Vec<(i64, u8)>,
    dates: Vec<i64>,
    months: Vec<i64>,
    picks: Vec<i64>,
    week_from: u8,
}

impl Rule {
    /// A rule, or nothing when it is of a kind that isn't known here.
    pub fn read(text: &str) -> Option<Self> {
        let mut r = Self {
            every: Every::Day,
            step: 1,
            count: None,
            until: None,
            days: vec![],
            dates: vec![],
            months: vec![],
            picks: vec![],
            week_from: 1,
        };
        let day = |t: &str| NAMES.iter().position(|n| *n == t).map(|n| n as u8 + 1);
        let list = |v: &str, least: i64, most: i64| -> Option<Vec<i64>> {
            let all: Option<Vec<i64>> = v
                .split(',')
                .take(400)
                .map(|n| {
                    n.parse()
                        .ok()
                        .filter(|n: &i64| *n != 0 && (least..=most).contains(n))
                })
                .collect();
            all
        };
        let mut every = None;
        for p in text.trim().trim_end_matches(';').split(';') {
            let (k, v) = p.split_once('=')?;
            let v = v.trim().to_ascii_uppercase();
            match k.trim().to_ascii_uppercase().as_str() {
                "FREQ" => {
                    every = Some(match v.as_str() {
                        "DAILY" => Every::Day,
                        "WEEKLY" => Every::Week,
                        "MONTHLY" => Every::Month,
                        "YEARLY" => Every::Year,
                        _ => return None,
                    });
                }
                "INTERVAL" => r.step = v.parse().ok().filter(|n| (1..=1000).contains(n))?,
                "COUNT" => r.count = Some(v.parse().ok().filter(|n| *n > 0)?),
                "UNTIL" => r.until = Some(When::read(&v, "")?),
                "WKST" => r.week_from = day(&v)?,
                "BYMONTHDAY" => r.dates = list(&v, -31, 31)?,
                "BYMONTH" => r.months = list(&v, 1, 12)?,
                "BYSETPOS" => r.picks = list(&v, -366, 366)?,
                "BYDAY" => {
                    for d in v.split(',').take(100) {
                        let at = d
                            .len()
                            .checked_sub(2)
                            .filter(|at| d.is_char_boundary(*at))?;
                        let (n, name) = d.split_at(at);
                        let n = if n.is_empty() {
                            0
                        } else {
                            n.parse().ok().filter(|n| (-53..=53).contains(n))?
                        };
                        r.days.push((n, day(name)?));
                    }
                }
                _ => return None,
            }
        }
        r.every = every?;
        Some(r)
    }

    fn in_months(&self, m: i64) -> bool {
        self.months.is_empty() || self.months.contains(&m)
    }

    /// The days of a stretch that are wanted: the first Tuesday, every Friday, the last day.
    fn named(&self, from: i64, to: i64) -> Vec<i64> {
        let mut out = vec![];
        for (n, d) in &self.days {
            let first = from + (i64::from(*d) - i64::from(weekday(from))).rem_euclid(7);
            let last = to - (i64::from(weekday(to)) - i64::from(*d)).rem_euclid(7);
            match *n {
                0 => out.extend((first..=to).step_by(7)),
                n if n > 0 => out.extend(Some(first + (n - 1) * 7).filter(|x| *x <= to)),
                n => out.extend(Some(last + (n + 1) * 7).filter(|x| *x >= from)),
            }
        }
        out
    }

    fn in_month(&self, y: i64, m: i64, own: i64) -> Vec<i64> {
        let (first, long) = (day_of(y, m, 1), month_length(y, m));
        let dated = |list: &[i64]| -> Vec<i64> {
            list.iter()
                .map(|d| if *d < 0 { long + d + 1 } else { *d })
                .filter(|d| (1..=long).contains(d))
                .map(|d| first + d - 1)
                .collect()
        };
        match (self.dates.is_empty(), self.days.is_empty()) {
            (true, true) => dated(&[own]),
            (false, true) => dated(&self.dates),
            (true, false) => self.named(first, first + long - 1),
            (false, false) => {
                let named = self.named(first, first + long - 1);
                let mut d = dated(&self.dates);
                d.retain(|d| named.contains(d));
                d
            }
        }
    }

    /// The days of the nth time round, in order.
    fn round(&self, start: i64, n: i64) -> Vec<i64> {
        let (y, m, d) = date(start);
        let mut out = match self.every {
            Every::Day => {
                let day = start + n * self.step;
                let (y, m, d) = date(day);
                let long = month_length(y, m);
                let fits = self.in_months(m)
                    && (self.dates.is_empty()
                        || self.dates.contains(&d)
                        || self.dates.contains(&(d - long - 1)))
                    && (self.days.is_empty() || self.days.iter().any(|x| x.1 == weekday(day)));
                if fits {
                    vec![day]
                } else {
                    vec![]
                }
            }
            Every::Week => {
                let from = start
                    - (i64::from(weekday(start)) - i64::from(self.week_from)).rem_euclid(7)
                    + n * 7 * self.step;
                let mut all: Vec<i64> = if self.days.is_empty() {
                    vec![start + n * 7 * self.step]
                } else {
                    self.days
                        .iter()
                        .map(|(_, d)| {
                            from + (i64::from(*d) - i64::from(self.week_from)).rem_euclid(7)
                        })
                        .collect()
                };
                all.retain(|d| self.in_months(date(*d).1));
                all
            }
            Every::Month => {
                let all = y * 12 + m - 1 + n * self.step;
                let (y, m) = (all.div_euclid(12), all.rem_euclid(12) + 1);
                if self.in_months(m) {
                    self.in_month(y, m, d)
                } else {
                    vec![]
                }
            }
            Every::Year => {
                let y = y + n * self.step;
                if self.months.is_empty() && self.dates.is_empty() && !self.days.is_empty() {
                    self.named(day_of(y, 1, 1), day_of(y, 12, 31))
                } else if self.months.is_empty() && !self.dates.is_empty() {
                    (1..=12).flat_map(|m| self.in_month(y, m, d)).collect()
                } else {
                    let months = if self.months.is_empty() {
                        vec![m]
                    } else {
                        self.months.clone()
                    };
                    months
                        .iter()
                        .flat_map(|m| self.in_month(y, *m, d))
                        .collect()
                }
            }
        };
        out.sort_unstable();
        out.dedup();
        if !self.picks.is_empty() {
            let long = out.len() as i64;
            let mut picked: Vec<i64> = self
                .picks
                .iter()
                .map(|p| if *p < 0 { long + p } else { p - 1 })
                .filter(|p| (0..long).contains(p))
                .map(|p| out[p as usize])
                .collect();
            picked.sort_unstable();
            picked.dedup();
            out = picked;
        }
        out
    }

    /// How long the nth time round is at least, in days: to begin near what is asked for.
    fn stretch(&self) -> i64 {
        self.step
            * match self.every {
                Every::Day => 1,
                Every::Week => 7,
                Every::Month => 31,
                Every::Year => 366,
            }
    }

    /// Every day it begins on from `from` to `to`, and the first day whatever the rule says of it.
    fn starts(
        &self,
        start: i64,
        from: i64,
        to: i64,
        before: &mut dyn FnMut(i64) -> bool,
    ) -> Vec<i64> {
        let mut out = vec![];
        let mut seen = 1;
        if start >= from && start <= to {
            out.push(start);
        }
        // With a count every one has to be counted
        let mut n = if self.count.is_some() {
            0
        } else {
            ((from - start) / self.stretch() - 2).max(0)
        };
        for _ in 0..20_000 {
            if day_rounds_past(self, start, n, to) {
                break;
            }
            for d in self.round(start, n) {
                if d <= start {
                    continue;
                }
                if self.count.is_some_and(|c| seen >= c) || !before(d) {
                    return out;
                }
                seen += 1;
                if d > to {
                    return out;
                }
                if d >= from {
                    out.push(d);
                }
            }
            n += 1;
        }
        out
    }
}

/// Nothing of the nth time round can be at or before `to`.
fn day_rounds_past(r: &Rule, start: i64, n: i64, to: i64) -> bool {
    let (y, m, _) = date(start);
    let first = match r.every {
        Every::Day => start + n * r.step,
        Every::Week => start - 6 + n * 7 * r.step,
        Every::Month => {
            let all = y * 12 + m - 1 + n * r.step;
            day_of(all.div_euclid(12), all.rem_euclid(12) + 1, 1)
        }
        Every::Year => day_of(y + n * r.step, 1, 1),
    };
    first > to
}

// ---- Events

/// What an event comes to.
#[derive(Clone, Debug)]
pub struct Event {
    pub uid: String,
    pub title: String,
    pub place: String,
    pub notes: String,
    pub start: When,
    pub end: When,
    pub rule: Option<Rule>,
    /// It repeats in a way that isn't known here, so only the first one shows
    pub odd: bool,
    pub not_on: Vec<When>,
    pub also_on: Vec<When>,
    /// Which one of a repeated event this is instead of
    pub instead: Option<When>,
    /// Minutes before it begins
    pub remind: Vec<i64>,
    pub off: bool,
}

fn cut(t: String, most: usize) -> String {
    if t.chars().count() > most {
        t.chars().take(most).collect()
    } else {
        t
    }
}

impl Event {
    pub fn of(p: &Part) -> Option<Self> {
        let start = When::of(p.line("DTSTART")?)?;
        let end = p
            .line("DTEND")
            .and_then(When::of)
            .filter(|e| e.all_day == start.all_day)
            .or_else(|| {
                let l = length(&p.line("DURATION")?.value).filter(|l| *l >= 0)?;
                Some(When {
                    local: start.local + l,
                    ..start.clone()
                })
            })
            .unwrap_or_else(|| When {
                local: start.local + if start.all_day { DAY } else { 0 },
                ..start.clone()
            });
        // A whole day ends where the next begins
        let end = if start.all_day && end.local <= start.local {
            When {
                local: start.local + DAY,
                ..start.clone()
            }
        } else {
            end
        };
        let times = |name: &str| {
            let lines = p.lines.iter().filter(|l| l.name == name);
            lines
                .flat_map(|l| {
                    l.value
                        .split(',')
                        .filter_map(|v| When::read(v, l.with("TZID").unwrap_or("")))
                        .collect::<Vec<_>>()
                })
                .take(2000)
                .collect::<Vec<_>>()
        };
        let text = p.line("RRULE").map(|l| l.value.clone());
        let rule = text.as_deref().and_then(Rule::read);
        let remind = p
            .parts
            .iter()
            .filter(|a| a.name == "VALARM")
            .filter_map(|a| a.line("TRIGGER"))
            .filter(|t| t.with("RELATED") != Some("END"))
            .filter_map(|t| length(&t.value))
            .filter(|s| (-28 * DAY..=DAY).contains(s))
            .map(|s| -s / 60)
            .take(5)
            .collect();
        Some(Self {
            uid: cut(p.words("UID"), 250),
            title: cut(p.words("SUMMARY").replace(['\n', '\t'], " "), 200),
            place: cut(p.words("LOCATION").replace('\n', ", "), 300),
            notes: cut(p.words("DESCRIPTION"), 10_000),
            odd: text.is_some() && rule.is_none(),
            rule,
            not_on: times("EXDATE"),
            also_on: times("RDATE"),
            instead: p.line("RECURRENCE-ID").and_then(When::of),
            remind,
            off: p.words("STATUS").eq_ignore_ascii_case("CANCELLED"),
            start,
            end,
        })
    }

    /// Each time it is on that touches the days from `from` to `to`, as they are here: when it starts, in its own
    /// place, and the moments it starts and ends. Whole days have the days themselves, times 86400.
    pub fn times(&self, zones: &mut Zones, from: i64, to: i64) -> Vec<(When, i64, i64)> {
        let long = (self.end.local - self.start.local).max(0);
        let same = self.end.zone == self.start.zone;
        let exact = if same {
            long
        } else {
            (zones.moment(&self.end) - zones.moment(&self.start)).max(0)
        };
        // A day either way is what another time zone can make of it
        let (least, most) = (from - 1 - long.max(exact) / DAY - 1, to + 1);
        let (day, time) = (self.start.day(), self.start.local.rem_euclid(DAY));
        let at = |d: i64| When {
            local: d * DAY + time,
            ..self.start.clone()
        };
        let mut starts: Vec<When> = match &self.rule {
            None => vec![self.start.clone()],
            Some(r) => {
                let mut before = |d: i64| match &r.until {
                    None => true,
                    Some(u) if u.all_day || self.start.all_day => d <= u.day(),
                    Some(u) => zones.moment(&at(d)) <= zones.moment(u),
                };
                r.starts(day, least, most, &mut before)
                    .into_iter()
                    .map(at)
                    .collect()
            }
        };
        starts.extend(
            self.also_on
                .iter()
                .filter(|w| w.all_day == self.start.all_day)
                .cloned(),
        );
        starts.retain(|w| !self.not_on.iter().any(|x| x.same(w, zones)));
        let mut out: Vec<(When, i64, i64)> = vec![];
        for w in starts {
            if w.all_day {
                let (a, b) = (w.local, w.local + long.max(DAY));
                if a < (to + 1) * DAY && b > from * DAY {
                    out.push((w, a, b));
                }
                continue;
            }
            let a = zones.moment(&w);
            // By the clocks: from 22:00 to 07:00 ends at 07:00 on the night they change too
            let b = if same {
                zones.moment(&When {
                    local: w.local + long,
                    ..w.clone()
                })
            } else {
                a + exact
            };
            let b = b.max(a);
            let (first, last) = (zones.here.local(a).0, zones.here.local((b - 1).max(a)).0);
            if first <= to && last >= from {
                out.push((w, a, b));
            }
        }
        out.sort_by_key(|o| o.1);
        out.dedup_by_key(|o| o.1);
        out
    }
}

impl When {
    /// The same time, however it was written.
    pub fn same(&self, o: &Self, zones: &mut Zones) -> bool {
        if self.all_day || o.all_day {
            return self.day() == o.day();
        }
        self == o || zones.moment(self) == zones.moment(o)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn london() -> Zones {
        Zones::at(Zone::load("Europe/London").unwrap())
    }
    fn event(lines: &str) -> Event {
        let t = format!("BEGIN:VCALENDAR\nBEGIN:VEVENT\n{lines}\nEND:VEVENT\nEND:VCALENDAR\n");
        Event::of(&read(t.as_bytes()).unwrap()[0]).unwrap()
    }
    /// The days and local times it is on, from one date to another
    fn on(lines: &str, from: (i64, i64, i64), to: (i64, i64, i64)) -> Vec<String> {
        let mut z = london();
        event(lines)
            .times(
                &mut z,
                day_of(from.0, from.1, from.2),
                day_of(to.0, to.1, to.2),
            )
            .iter()
            .map(|(w, a, _)| {
                if w.all_day {
                    stamp(*a)[4..8].to_string()
                } else {
                    let (d, s) = z.here().local(*a);
                    stamp(d * DAY + s)[4..13].to_string()
                }
            })
            .collect()
    }

    #[test]
    fn the_clocks_change_and_the_time_does_not() {
        // Summer time begins on 28 March 2027
        let weekly = "DTSTART;TZID=Europe/London:20270318T090000\nRRULE:FREQ=WEEKLY;COUNT=4";
        assert_eq!(
            on(weekly, (2027, 3, 1), (2027, 5, 1)),
            ["0318T0900", "0325T0900", "0401T0900", "0408T0900"]
        );
        // One that is kept in UTC moves, as it should
        let utc = "DTSTART:20270325T090000Z\nRRULE:FREQ=WEEKLY;COUNT=2";
        assert_eq!(
            on(utc, (2027, 3, 1), (2027, 5, 1)),
            ["0325T0900", "0401T1000"]
        );
        // A night shift ends at 07:00 on that night too
        let mut z = london();
        let night = event("DTSTART;TZID=Europe/London:20270326T220000\nDTEND;TZID=Europe/London:20270327T070000\nRRULE:FREQ=DAILY;COUNT=3");
        let all = night.times(&mut z, day_of(2027, 3, 26), day_of(2027, 3, 30));
        assert_eq!(
            all.iter().map(|o| z.here().clock(o.2)).collect::<Vec<_>>(),
            ["07:00"; 3]
        );
        assert_eq!(
            all.iter().map(|o| (o.2 - o.1) / 3600).collect::<Vec<_>>(),
            [9, 8, 9]
        );
        // 01:30 doesn't exist that night, and exists twice on 31 October
        assert_eq!(
            on(
                "DTSTART;TZID=Europe/London:20270328T013000",
                (2027, 3, 28),
                (2027, 3, 28)
            ),
            ["0328T0230"]
        );
        assert_eq!(
            on(
                "DTSTART;TZID=Europe/London:20271031T013000",
                (2027, 10, 31),
                (2027, 10, 31)
            ),
            ["1031T0130"]
        );
        // New York changes two weeks before London
        let ny = "DTSTART;TZID=America/New_York:20270310T120000\nRRULE:FREQ=WEEKLY;COUNT=4";
        assert_eq!(
            on(ny, (2027, 3, 1), (2027, 5, 1)),
            ["0310T1700", "0317T1600", "0324T1600", "0331T1700"]
        );
    }

    #[test]
    fn rules() {
        let on = |rule: &str, n: usize| {
            let mut v = on(
                &format!("DTSTART;VALUE=DATE:20270105\nRRULE:{rule}"),
                (2027, 1, 1),
                (2032, 12, 31),
            );
            v.truncate(n);
            v
        };
        for (rule, days) in [
            ("FREQ=DAILY;COUNT=3", &["0105", "0106", "0107"][..]),
            (
                "FREQ=DAILY;INTERVAL=10;UNTIL=20270125",
                &["0105", "0115", "0125"],
            ),
            (
                "FREQ=WEEKLY;BYDAY=TU,TH;COUNT=4",
                &["0105", "0107", "0112", "0114"],
            ),
            ("FREQ=WEEKLY;INTERVAL=2;COUNT=3", &["0105", "0119", "0202"]),
            (
                "FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR;COUNT=5",
                &["0105", "0106", "0107", "0108", "0111"],
            ),
            ("FREQ=MONTHLY;BYDAY=1TU;COUNT=3", &["0105", "0202", "0302"]),
            ("FREQ=MONTHLY;BYDAY=-1FR;COUNT=3", &["0105", "0129", "0226"]),
            (
                "FREQ=MONTHLY;BYMONTHDAY=-1;COUNT=3",
                &["0105", "0131", "0228"],
            ),
            (
                "FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1;COUNT=3",
                &["0105", "0129", "0226"],
            ),
            ("FREQ=YEARLY;COUNT=2", &["0105", "0105"]),
            (
                "FREQ=YEARLY;BYMONTH=3;BYDAY=-1SU;COUNT=3",
                &["0105", "0328", "0326"],
            ),
        ] {
            assert_eq!(on(rule, 9), days, "{rule}");
        }
        // The 31st is only in months that have one, and 29 February only in some years
        let m31 = super::tests::on(
            "DTSTART;VALUE=DATE:20270131\nRRULE:FREQ=MONTHLY",
            (2027, 1, 1),
            (2027, 7, 31),
        );
        assert_eq!(m31, ["0131", "0331", "0531", "0731"]);
        let leap = super::tests::on(
            "DTSTART;VALUE=DATE:20240229\nRRULE:FREQ=YEARLY",
            (2024, 1, 1),
            (2033, 1, 1),
        );
        assert_eq!(leap, ["0229", "0229", "0229"]);
        // Long after it began
        let far = super::tests::on(
            "DTSTART;VALUE=DATE:19500614\nRRULE:FREQ=YEARLY",
            (2090, 1, 1),
            (2091, 12, 31),
        );
        assert_eq!(far, ["0614", "0614"]);
        let far = super::tests::on(
            "DTSTART;TZID=Europe/London:19990101T080000\nRRULE:FREQ=WEEKLY;BYDAY=FR",
            (2027, 1, 1),
            (2027, 1, 10),
        );
        assert_eq!(far, ["0101T0800", "0108T0800"]);
        // Not known here: the first one shows, and it says so
        assert!(event("DTSTART:20270105T100000\nRRULE:FREQ=HOURLY").odd);
        assert!(event("DTSTART:20270105T100000\nRRULE:FREQ=DAILY;BYHOUR=3").odd);
    }

    #[test]
    fn some_days_are_left_out_and_others_put_in() {
        let t = "DTSTART;TZID=Europe/London:20270104T100000\nRRULE:FREQ=DAILY;COUNT=4\nEXDATE;TZID=Europe/London:20270105T100000\nEXDATE:20270106T100000Z\nRDATE;TZID=Europe/London:20270120T110000";
        assert_eq!(
            on(t, (2027, 1, 1), (2027, 1, 31)),
            ["0104T1000", "0107T1000", "0120T1100"]
        );
        // One of several days shows on each of them
        let long = "DTSTART;VALUE=DATE:20270129\nDTEND;VALUE=DATE:20270205";
        assert_eq!(on(long, (2027, 2, 3), (2027, 2, 3)), ["0129"]);
        assert!(on(long, (2027, 2, 5), (2027, 2, 9)).is_empty());
    }

    #[test]
    fn written_and_read_again() {
        let mut p = Part {
            name: "VEVENT".into(),
            ..Part::default()
        };
        p.put(Line::new("UID", "a"));
        let words = "Tea, cake; and \\ a very long line that has to be folded, with an é right about here é é é é\nsecond";
        p.put(Line::new("SUMMARY", escaped(words)));
        let w = When {
            local: day_of(2027, 7, 1) * DAY + 36_000,
            zone: "Europe/London".into(),
            all_day: false,
        };
        p.put(w.line("DTSTART"));
        p.put(Line::new("X-KEPT", "as it was"));
        let text = write(&[p.clone()]);
        assert!(text.split("\r\n").all(|l| l.len() <= 75), "{text}");
        assert!(text.contains("BEGIN:VTIMEZONE\r\nTZID:Europe/London\r\n"));
        assert!(text.contains("DTSTART:20270328T010000\r\nRRULE:FREQ=YEARLY;BYMONTH=3;BYDAY=-1SU\r\nTZOFFSETFROM:+0000\r\nTZOFFSETTO:+0100"), "{text}");
        assert!(
            text.contains("DTSTART:20271031T020000\r\nRRULE:FREQ=YEARLY;BYMONTH=10;BYDAY=-1SU\r\n")
        );
        assert_eq!(read(text.as_bytes()).unwrap(), [p.clone()]);
        assert_eq!(p.words("SUMMARY"), words);
        assert_eq!(When::of(p.line("DTSTART").unwrap()).unwrap(), w);
    }

    #[test]
    fn strange_files() {
        for bad in [&b""[..], b"hello", b"<html>", b"BEGIN:VEVENT\nEND:VEVENT"] {
            assert!(read(bad).is_err());
        }
        assert!(read("BEGIN:VCALENDAR\n".repeat(1000).as_bytes()).is_err());
        let many = format!(
            "BEGIN:VCALENDAR\n{}END:VCALENDAR",
            "BEGIN:VEVENT\nEND:VEVENT\n".repeat(5001)
        );
        assert!(read(many.as_bytes()).is_err());
        // Cut off, or ended too often: what there is, and no more
        assert!(read(b"BEGIN:VCALENDAR\nBEGIN:VEVENT\nSUMMARY:x")
            .unwrap()
            .is_empty());
        assert!(read(b"BEGIN:VCALENDAR\nEND:VCALENDAR\nEND:X\nEND:Y")
            .unwrap()
            .is_empty());
        assert_eq!(
            read(
                "BEGIN:VCALENDAR\nBEGIN:VEVENT\nSUMMARY:\n"
                    .replace("SUMMARY:", &format!("SUMMARY:{}", "é".repeat(50_000)))
                    .as_bytes()
            )
            .unwrap()
            .len(),
            0
        );
        for bad in [
            "20271301",
            "20270229",
            "2027010",
            "20270101T2500",
            "20270101T250000",
            "é0270101",
            "20270101Té0000",
        ] {
            assert!(When::read(bad, "").is_none(), "{bad}");
        }
        for bad in [
            "FREQ=DAILY;INTERVAL=0",
            "FREQ=",
            "",
            "x",
            "FREQ=WEEKLY;BYDAY=é",
            "FREQ=MONTHLY;BYDAY=99MO",
            "FREQ=DAILY;COUNT=0",
        ] {
            assert!(Rule::read(bad).is_none(), "{bad}");
        }
        // Nothing keeps the phone busy
        for r in [
            "FREQ=DAILY;BYMONTH=2;BYMONTHDAY=30",
            "FREQ=DAILY;COUNT=999999999",
            "FREQ=YEARLY;INTERVAL=1000",
            "FREQ=MONTHLY;BYMONTHDAY=31;BYMONTH=2",
        ] {
            let _ = on(
                &format!("DTSTART;VALUE=DATE:16010101\nRRULE:{r}"),
                (2027, 1, 1),
                (2027, 12, 31),
            );
        }
        assert_eq!(length("-PT15M"), Some(-900));
        assert_eq!(length("P1W"), Some(604_800));
        for bad in [
            "",
            "P",
            "15M",
            "P5",
            "PT99999999999H",
            "P999999999W999999999W1é",
        ] {
            assert!(length(bad).is_none(), "{bad}");
        }
    }
}
