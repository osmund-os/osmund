//! The calendar: a folder of .ics files, one for each event, which any other calendar can read. What is in a file
//! and isn't known here stays in it. Reminders are given to osmund-clock, which rings them like its alarms.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use osmund_clock::commands::run;
use osmund_clock::store::now;
use osmund_files::trash;
use serde_json::{json, Value};

use crate::ask::{words, Places};
use crate::days::{bank_holidays, date, day_of, weekday, Part as Country};
use crate::files;
use crate::ics::{self, escaped, stamp, Event, Line, Part, When, Zones, DAY};
use crate::{said, Problem, Result};

const MOST_FILES: usize = 20_000;
/// Reminders are set this many days ahead, and set again long before they run out.
const AHEAD: i64 = 60;

fn folder(p: &Places) -> PathBuf {
    p.home.join("Documents/Calendar")
}

struct Held {
    file: String,
    n: usize,
    event: Event,
}

fn is_ours(name: &str) -> bool {
    files::plain_name(name) && name.to_ascii_lowercase().ends_with(".ics")
}

fn parts(p: &Places, file: &str) -> Result<(PathBuf, Vec<Part>)> {
    if !is_ours(file) {
        return said("That is not an event");
    }
    let at = folder(p).join(file);
    let Some(bytes) = files::read(&at, ics::LARGEST) else {
        return said("That event is gone");
    };
    Ok((at, ics::read(&bytes)?))
}

fn all(p: &Places) -> Vec<Held> {
    let mut out = vec![];
    let there = fs::read_dir(folder(p)).into_iter().flatten().flatten();
    for e in there.take(MOST_FILES) {
        let Ok(file) = e.file_name().into_string() else {
            continue;
        };
        let Ok((_, parts)) = parts(p, &file) else {
            continue;
        };
        for (n, event) in parts.iter().enumerate() {
            if let Some(event) = Event::of(event).filter(|e| !e.off) {
                out.push(Held {
                    file: file.clone(),
                    n,
                    event,
                });
            }
        }
    }
    // One that is instead of a day of another takes that day's place
    let instead: Vec<(String, When)> = out
        .iter()
        .filter_map(|h| Some((h.event.uid.clone(), h.event.instead.clone()?)))
        .collect();
    for h in out.iter_mut().filter(|h| h.event.instead.is_none()) {
        let mine = instead.iter().filter(|i| i.0 == h.event.uid);
        h.event.not_on.extend(mine.map(|i| i.1.clone()));
    }
    out
}

fn settings(p: &Places) -> Value {
    let text = files::read(&p.data.join("calendar.json"), 100_000).unwrap_or_default();
    let v: Value = serde_json::from_slice(&text).unwrap_or(Value::Null);
    let holidays = v["holidays"].as_str().unwrap_or("england");
    json!({ "holidays": holidays })
}

/// Every time anything is on, from one day to another.
fn span(p: &Places, zones: &mut Zones, from: i64, to: i64, find: &str) -> Vec<Value> {
    let wants: Vec<String> = find
        .to_lowercase()
        .split_whitespace()
        .map(String::from)
        .collect();
    let mut out = vec![];
    for h in all(p) {
        let e = &h.event;
        if !wants.is_empty() {
            let text = format!("{} {} {}", e.title, e.place, e.notes).to_lowercase();
            if !wants.iter().all(|w| text.contains(w.as_str())) {
                continue;
            }
        }
        for (w, a, b) in e.times(zones, from, to) {
            let here = zones.here();
            let (day, last, start, end) = if w.all_day {
                (
                    a / DAY,
                    (b - 1).div_euclid(DAY),
                    String::new(),
                    String::new(),
                )
            } else {
                let last = here.local((b - 1).max(a)).0;
                (here.local(a).0, last, here.clock(a), here.clock(b))
            };
            out.push(json!({
                "file": h.file, "n": h.n, "key": stamp(w.local), "day": day, "last": last, "start": start,
                "end": end, "at": if w.all_day { a } else { here.local(a).0 * DAY + here.local(a).1 }, "all": w.all_day,
                "title": if e.title.is_empty() { "No title" } else { &e.title }, "place": e.place,
                "repeats": e.rule.is_some(), "odd": e.odd, "remind": !e.remind.is_empty(),
            }));
        }
    }
    out.sort_by_key(|o| {
        (
            o["day"].as_i64(),
            !(o["all"] == true),
            o["at"].as_i64(),
            o["title"].as_str().map(String::from),
        )
    });
    out
}

fn holidays(p: &Places, from: i64, to: i64) -> Vec<Value> {
    let set = settings(p);
    let Some(country) = Country::named(words(&set, "holidays")) else {
        return vec![];
    };
    (date(from).0..=date(to).0)
        .flat_map(|y| bank_holidays(y, country))
        .filter(|h| (from..=to).contains(&h.0))
        .map(|h| json!({"day": h.0, "name": h.1}))
        .collect()
}

// ---- Repeats as a person picks them

fn rule_for(every: &str, start: &When, until: Option<i64>, zones: &mut Zones) -> Result<String> {
    let day = start.day();
    let (_, _, d) = date(day);
    let names = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"];
    let name = names[usize::from(weekday(day)) - 1];
    let mut rule = match every {
        "day" => "FREQ=DAILY".to_string(),
        "weekdays" => "FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR".into(),
        "week" => "FREQ=WEEKLY".into(),
        "fortnight" => "FREQ=WEEKLY;INTERVAL=2".into(),
        "month" => "FREQ=MONTHLY".into(),
        // The fifth Friday of a month isn't in every month: then it is the last one
        "monthday" if d > 28 => format!("FREQ=MONTHLY;BYDAY=-1{name}"),
        "monthday" => format!("FREQ=MONTHLY;BYDAY={}{name}", (d - 1) / 7 + 1),
        "year" => "FREQ=YEARLY".into(),
        _ => return said("That is not a way to repeat"),
    };
    if let Some(u) = until {
        if u < day {
            return said("It can’t stop before it begins");
        }
        let (y, m, d) = date(u);
        rule += &if start.all_day {
            format!(";UNTIL={y:04}{m:02}{d:02}")
        } else {
            let last = zones.moment(&When {
                local: u * DAY + DAY - 1,
                ..start.clone()
            });
            format!(";UNTIL={}Z", stamp(last))
        };
    }
    Ok(rule)
}

/// What a person would have picked for a rule, and the day it stops. "keep" is none of those.
fn picked(part: &Part, e: &Event, zones: &mut Zones) -> (String, Option<i64>) {
    let Some(text) = part.line("RRULE").map(|l| l.value.to_ascii_uppercase()) else {
        return (String::new(), None);
    };
    let mut until = None;
    let mut rest: Vec<&str> = vec![];
    for k in text.trim().trim_end_matches(';').split(';') {
        if let Some(u) = k.strip_prefix("UNTIL=") {
            until = Some(u);
        } else if k != "INTERVAL=1" && !k.starts_with("WKST=") {
            rest.push(k);
        }
    }
    let rest = rest.join(";");
    let until = until.and_then(|u| {
        let line = Line::new("X", u);
        let mut p = Part::default();
        p.put(Line {
            name: "DTSTART".into(),
            ..line
        });
        let w = Event::of(&p)?.start;
        Some(if w.all_day {
            w.day()
        } else {
            let at = zones.moment(&w);
            zones.here().local(at).0
        })
    });
    let day = weekday(e.start.day());
    let name = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"][usize::from(day) - 1];
    if rest == format!("FREQ=WEEKLY;BYDAY={name}") {
        return ("week".into(), until);
    }
    for every in [
        "day",
        "weekdays",
        "week",
        "fortnight",
        "month",
        "monthday",
        "year",
    ] {
        if rule_for(every, &e.start, None, zones).is_ok_and(|r| r == rest) {
            return (every.into(), until);
        }
    }
    ("keep".into(), until)
}

// ---- One event

fn event(p: &Places, zones: &mut Zones, q: &Value) -> Result<Value> {
    let (_, parts) = parts(p, words(q, "file"))?;
    let part = number(q, "n")
        .and_then(|n| parts.get(usize::try_from(n).ok()?))
        .ok_or_else(|| Problem("That event is gone".into()))?;
    let e = Event::of(part).ok_or_else(|| Problem("That event can’t be read".into()))?;
    let (every, until) = picked(part, &e, zones);
    let (start, end) = one_time(&e, zones, words(q, "key"));
    Ok(json!({
        "file": q["file"], "n": q["n"], "key": q["key"], "title": e.title, "place": e.place, "notes": e.notes,
        "all": e.start.all_day, "day": start.0, "minute": start.1, "last": end.0, "until_minute": end.1,
        "every": every, "until": until, "remind": e.remind, "odd": e.odd,
        // Somewhere else, where the clocks may say something else
        "zone": if e.start.zone.is_empty() || e.start.zone == zones.here().name { "" } else { &e.start.zone },
    }))
}

/// Which one of a repeated event is meant, as the clocks here show it: the day and minute it begins and ends.
fn one_time(e: &Event, zones: &mut Zones, key: &str) -> ((i64, i64), (i64, i64)) {
    let first = e.start.day();
    let asked = day_from(key).unwrap_or(first);
    let all = e.times(zones, asked - 1, asked + 1);
    let hit = all.iter().find(|t| stamp(t.0.local) == key).or(all.first());
    let (a, b) = hit.map_or((e.start.local, e.end.local), |t| (t.1, t.2));
    if e.start.all_day {
        return ((a / DAY, 0), (b / DAY - 1, 0));
    }
    let at = |t: i64| {
        let (d, s) = zones.here().local(t);
        (d, s / 60)
    };
    (at(a), at(b))
}

fn day_from(key: &str) -> Option<i64> {
    let n = |a: usize, b: usize| key.get(a..b)?.parse::<i64>().ok();
    let (y, m, d) = (n(0, 4)?, n(4, 6)?, n(6, 8)?);
    ((1..=12).contains(&m) && (1..=31).contains(&d)).then(|| day_of(y, m, d))
}

fn number(q: &Value, name: &str) -> Option<i64> {
    q[name]
        .as_i64()
        .or_else(|| q[name].as_f64().map(|f| f as i64))
}

fn new_uid() -> String {
    let mut b = [0_u8; 16];
    let _ = fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b));
    b.iter().map(|b| format!("{b:02x}")).collect()
}

/// Puts what was filled in into an event, and leaves the rest of it as it was.
fn fill(part: &mut Part, q: &Value, zones: &mut Zones, keep_rule: bool) -> Result<()> {
    let clip = |name: &str, most: usize| words(q, name).chars().take(most).collect::<String>();
    let title = clip("title", 200);
    if title.trim().is_empty() {
        return said("Give it a name first");
    }
    let all_day = q["all"] == true;
    let (Some(day), Some(last)) = (number(q, "day"), number(q, "last")) else {
        return said("Choose the day first");
    };
    let known = day_of(1900, 1, 1)..day_of(2200, 1, 1);
    if !known.contains(&day) || !known.contains(&last) {
        return said("That day is too far away");
    }
    let minute = |name: &str| number(q, name).unwrap_or(0).clamp(0, 1439) * 60;
    let zone = if all_day {
        String::new()
    } else {
        zones.here().name.clone()
    };
    let (start, end) = if all_day {
        (day * DAY, (last + 1) * DAY)
    } else {
        (
            day * DAY + minute("minute"),
            last * DAY + minute("until_minute"),
        )
    };
    if end < start || (all_day && last < day) {
        return said("It ends before it begins");
    }
    let start = When {
        local: start,
        zone: zone.clone(),
        all_day,
    };
    let end = When {
        local: end,
        zone,
        all_day,
    };
    let was = Event::of(part);
    part.put(start.line("DTSTART"));
    part.take("DURATION");
    part.put(end.line("DTEND"));
    part.put(Line::new("SUMMARY", escaped(title.trim())));
    for (name, text) in [
        ("LOCATION", clip("place", 300)),
        ("DESCRIPTION", clip("notes", 10_000)),
    ] {
        if text.trim().is_empty() {
            part.take(name);
        } else {
            part.put(Line::new(name, escaped(text.trim())));
        }
    }
    let every = words(q, "every");
    if every.is_empty() {
        for l in ["RRULE", "EXDATE", "RDATE"] {
            part.take(l);
        }
    } else if !keep_rule || every != "keep" {
        part.put(Line::new(
            "RRULE",
            rule_for(every, &start, number(q, "until"), zones)?,
        ));
    }
    // Days that were left out move with the event
    if let Some(was) = was.filter(|w| !w.not_on.is_empty() && !every.is_empty()) {
        let by = start.local - was.start.local;
        part.take("EXDATE");
        for x in &was.not_on {
            let local = if x.all_day || was.start.zone == x.zone {
                x.local
            } else {
                let at = zones.moment(x);
                let (d, s) = zones.here().local(at);
                d * DAY + s
            };
            part.lines.push(
                When {
                    local: local + by,
                    ..start.clone()
                }
                .line("EXDATE"),
            );
        }
    }
    part.parts.retain(|a| a.name != "VALARM");
    for m in q["remind"].as_array().into_iter().flatten().take(5) {
        let Some(m) = m.as_i64().filter(|m| (-1440..=40_320).contains(m)) else {
            continue;
        };
        let sign = if m > 0 { "-" } else { "" };
        part.parts.push(Part {
            name: "VALARM".into(),
            lines: vec![
                Line::new("ACTION", "DISPLAY"),
                Line::new("DESCRIPTION", escaped(title.trim())),
                Line::new("TRIGGER", format!("{sign}PT{}M", m.abs())),
            ],
            parts: vec![],
        });
    }
    touched(part);
    Ok(())
}

/// Other calendars tell a newer version by these.
fn touched(part: &mut Part) {
    let at = format!("{}Z", stamp(now().wall / 1000));
    part.put(Line::new("DTSTAMP", at.clone()));
    part.put(Line::new("LAST-MODIFIED", at));
    let n: u32 = part.words("SEQUENCE").parse().unwrap_or(0);
    part.put(Line::new("SEQUENCE", n.saturating_add(1).to_string()));
}

fn fresh(q: &Value, zones: &mut Zones) -> Result<Part> {
    let mut part = Part {
        name: "VEVENT".into(),
        lines: vec![Line::new("UID", new_uid())],
        parts: vec![],
    };
    fill(&mut part, q, zones, false)?;
    part.put(Line::new("SEQUENCE", "0"));
    Ok(part)
}

fn write_new(p: &Places, parts: &[Part]) -> Result<String> {
    let title = parts
        .first()
        .map(|e| e.words("SUMMARY"))
        .unwrap_or_default();
    files::write_new(
        &folder(p),
        &files::name_for(&title, "Event"),
        ".ics",
        ics::write(parts).as_bytes(),
    )
}

/// Leaves one day of a repeated event out.
fn leave_out(part: &mut Part, key: &str, zones: &mut Zones) -> Result<()> {
    let e = Event::of(part).ok_or_else(|| Problem("That event can’t be read".into()))?;
    let day = day_from(key).ok_or_else(|| Problem("That day is not one of them".into()))?;
    let all = e.times(zones, day - 1, day + 1);
    let Some(t) = all.iter().find(|t| stamp(t.0.local) == key) else {
        return said("That day is not one of them");
    };
    part.lines.push(t.0.line("EXDATE"));
    touched(part);
    Ok(())
}

fn save(p: &Places, zones: &mut Zones, q: &Value) -> Result<Value> {
    let _lock = files::hold(&p.data, "calendar.lock")?;
    let file = words(q, "file");
    if file.is_empty() {
        let name = write_new(p, &[fresh(q, zones)?])?;
        return Ok(json!({ "file": name }));
    }
    let (at, mut parts) = parts(p, file)?;
    let n = number(q, "n").and_then(|n| usize::try_from(n).ok());
    let n = n.filter(|n| *n < parts.len());
    let Some(n) = n else {
        return said("That event is gone");
    };
    let was = Event::of(&parts[n]).ok_or_else(|| Problem("That event can’t be read".into()))?;
    if was.rule.is_some() && words(q, "how") == "one" {
        // This one becomes an event of its own, in a file of its own
        let mut q = q.clone();
        q["every"] = json!("");
        let new = fresh(&q, zones)?;
        leave_out(&mut parts[n], words(&q, "key"), zones)?;
        let name = write_new(p, &[new])?;
        files::write(&at, ics::write(&parts).as_bytes())?;
        return Ok(json!({ "file": name }));
    }
    let mut q = q.clone();
    if was.rule.is_some() {
        // The one that was opened moved by so much, and so does the first
        let ((day, _), _) = one_time(&was, zones, words(&q, "key"));
        let ((first, _), _) = one_time(&was, zones, &stamp(was.start.local));
        for name in ["day", "last"] {
            if let Some(d) = number(&q, name) {
                q[name] = json!(d - day + first);
            }
        }
    }
    fill(&mut parts[n], &q, zones, true)?;
    files::write(&at, ics::write(&parts).as_bytes())?;
    Ok(json!({ "file": file }))
}

fn delete(p: &Places, zones: &mut Zones, q: &Value) -> Result<Value> {
    let _lock = files::hold(&p.data, "calendar.lock")?;
    let file = words(q, "file");
    let (at, mut parts) = parts(p, file)?;
    let n = usize::try_from(number(q, "n").unwrap_or(-1)).unwrap_or(usize::MAX);
    if n >= parts.len() {
        return said("That event is gone");
    }
    let before = ics::write(&parts);
    match words(q, "how") {
        "one" => leave_out(&mut parts[n], words(q, "key"), zones)?,
        "after" => {
            let e = Event::of(&parts[n]);
            let e = e.ok_or_else(|| Problem("That event can’t be read".into()))?;
            let day = day_from(words(q, "key")).unwrap_or(e.start.day());
            if day > e.start.day() {
                let line = parts[n].line("RRULE").map(|l| l.value.clone());
                let rule = line.unwrap_or_default();
                let kept: Vec<&str> = rule
                    .split(';')
                    .filter(|k| !k.starts_with("UNTIL") && !k.starts_with("COUNT"))
                    .collect();
                let end = if e.start.all_day {
                    stamp((day - 1) * DAY)[..8].to_string()
                } else {
                    let last = zones.moment(&When {
                        local: day * DAY - 1,
                        ..e.start.clone()
                    });
                    format!("{}Z", stamp(last))
                };
                parts[n].put(Line::new(
                    "RRULE",
                    format!("{};UNTIL={end}", kept.join(";")),
                ));
                touched(&mut parts[n]);
            } else {
                parts.remove(n);
            }
        }
        _ => {
            // With it, what stands instead of some of its days
            let uid = parts[n].words("UID");
            if parts[n].line("RECURRENCE-ID").is_some() {
                parts.remove(n);
            } else {
                parts.retain(|e| e.words("UID") != uid);
            }
        }
    }
    if parts.is_empty() {
        let held = trash::put(&p.bins()[0], &at, &p.now_words()).map_err(Problem)?;
        return Ok(json!({ "held": held.to_string_lossy() }));
    }
    files::write(&at, ics::write(&parts).as_bytes())?;
    Ok(json!({"file": file, "was": before}))
}

fn undo(p: &Places, q: &Value) -> Result<Value> {
    let _lock = files::hold(&p.data, "calendar.lock")?;
    if q["held"].is_string() {
        trash::restore(&p.bins(), Path::new(words(q, "held"))).map_err(Problem)?;
    } else {
        let (at, _) = parts(p, words(q, "file"))?;
        let was = ics::read(words(q, "was").as_bytes())?;
        files::write(&at, ics::write(&was).as_bytes())?;
    }
    Ok(json!({}))
}

// ---- Files from others

/// An event with only what a calendar needs. Attachments, who was asked, and what would be fetched or played stay out.
fn cleaned(part: &Part) -> Option<Part> {
    let e = Event::of(part)?;
    let keep = [
        "UID",
        "DTSTART",
        "DTEND",
        "DURATION",
        "RRULE",
        "EXDATE",
        "RDATE",
        "RECURRENCE-ID",
        "STATUS",
        "SEQUENCE",
        "DTSTAMP",
        "CATEGORIES",
    ];
    let mut out = Part {
        name: "VEVENT".into(),
        ..Part::default()
    };
    for l in part
        .lines
        .iter()
        .filter(|l| keep.contains(&l.name.as_str()))
    {
        let mut l = l.clone();
        l.with
            .retain(|w| ["TZID", "VALUE", "RANGE"].contains(&w.0.as_str()));
        out.lines.push(l);
    }
    if e.uid.is_empty() {
        out.put(Line::new("UID", new_uid()));
    }
    for (name, text) in [
        ("SUMMARY", &e.title),
        ("LOCATION", &e.place),
        ("DESCRIPTION", &e.notes),
    ] {
        if !text.is_empty() {
            out.put(Line::new(name, escaped(text)));
        }
    }
    for m in &e.remind {
        let sign = if *m > 0 { "-" } else { "" };
        out.parts.push(Part {
            name: "VALARM".into(),
            lines: vec![
                Line::new("ACTION", "DISPLAY"),
                Line::new("DESCRIPTION", escaped(&e.title)),
                Line::new("TRIGGER", format!("{sign}PT{}M", m.abs())),
            ],
            parts: vec![],
        });
    }
    Some(out)
}

fn from_others(path: &str) -> Result<Vec<Part>> {
    let Some(bytes) = files::read(Path::new(path), ics::LARGEST) else {
        return said("That file can’t be opened, or is too large");
    };
    let all: Vec<Part> = ics::read(&bytes)?.iter().filter_map(cleaned).collect();
    if all.is_empty() {
        return said("There are no events in that file");
    }
    Ok(all)
}

fn peek(zones: &mut Zones, q: &Value) -> Result<Value> {
    let all = from_others(words(q, "path"))?;
    let first: Vec<Value> = all
        .iter()
        .filter_map(Event::of)
        .take(50)
        .map(|e| {
            let ((day, minute), _) = one_time(&e, zones, &stamp(e.start.local));
            json!({"title": e.title, "day": day, "minute": minute, "all": e.start.all_day, "repeats": e.rule.is_some(), "place": e.place})
        })
        .collect();
    let rings = all.iter().filter(|e| !e.parts.is_empty()).count();
    Ok(json!({"count": all.len(), "first": first, "reminders": rings}))
}

fn take(p: &Places, q: &Value) -> Result<Value> {
    let new = from_others(words(q, "path"))?;
    let _lock = files::hold(&p.data, "calendar.lock")?;
    let had: std::collections::HashSet<String> = all(p).into_iter().map(|h| h.event.uid).collect();
    let (mut added, mut known) = (0, 0);
    // In the order they came in, and what has one name together in one file
    let mut groups: Vec<(String, Vec<Part>)> = vec![];
    let mut place = std::collections::HashMap::new();
    for e in new {
        let uid = e.words("UID");
        if had.contains(&uid) {
            known += 1;
            continue;
        }
        let at = *place.entry(uid.clone()).or_insert_with(|| {
            groups.push((uid, vec![]));
            groups.len() - 1
        });
        groups[at].1.push(e);
    }
    for (_, g) in &groups {
        write_new(p, g)?;
        added += g.len();
    }
    Ok(json!({"added": added, "known": known}))
}

/// Everything in one file, in Downloads, for another calendar.
fn give(p: &Places, q: &Value) -> Result<Value> {
    let only = words(q, "file");
    let (mut out, mut name) = (vec![], "Calendar".to_string());
    if only.is_empty() {
        for e in fs::read_dir(folder(p))
            .into_iter()
            .flatten()
            .flatten()
            .take(MOST_FILES)
        {
            if let Ok((_, mut more)) = parts(p, &e.file_name().to_string_lossy()) {
                out.append(&mut more);
            }
        }
    } else {
        out = parts(p, only)?.1;
        name = files::name_for(
            &out.first().map(|e| e.words("SUMMARY")).unwrap_or_default(),
            "Event",
        );
    }
    if out.is_empty() {
        return said("There is nothing in the calendar yet");
    }
    let to = p.home.join("Downloads");
    let name = files::write_new(&to, &name, ".ics", ics::write(&out).as_bytes())?;
    Ok(json!({"name": name, "path": to.join(&name).to_string_lossy(), "count": out.len()}))
}

// ---- Reminders

/// What the clock should ring for from now on.
fn reminders(p: &Places, zones: &mut Zones) -> Vec<Value> {
    let wall = now().wall;
    let today = zones.here().local(wall / 1000).0;
    let mut out = vec![];
    for h in all(p) {
        let e = &h.event;
        let Some(early) = e.remind.iter().max().copied() else {
            continue;
        };
        for (w, a, _) in e.times(zones, today - 1, today + AHEAD + early / 1440 + 1) {
            let begins = if w.all_day {
                zones.here().at_local(a)
            } else {
                a
            };
            let (day, _) = zones.here().local(begins);
            for m in &e.remind {
                // Whole days count from midnight by the clocks, so that 9 o'clock is 9 o'clock
                let at = if w.all_day {
                    zones.here().at_local(a - m * 60)
                } else {
                    begins - m * 60
                } * 1000;
                if at <= wall || at > wall + AHEAD * DAY * 1000 {
                    continue;
                }
                let on = zones.here().local(at / 1000).0;
                let when = match (day - on, w.all_day) {
                    (0, true) => "today".to_string(),
                    (1, true) => "tomorrow".into(),
                    (0, false) => zones.here().clock(begins),
                    (1, false) => format!("tomorrow {}", zones.here().clock(begins)),
                    (_, all) => {
                        let (_, mo, d) = date(day);
                        let months = [
                            "January",
                            "February",
                            "March",
                            "April",
                            "May",
                            "June",
                            "July",
                            "August",
                            "September",
                            "October",
                            "November",
                            "December",
                        ];
                        let name = format!("{d} {}", months[mo as usize - 1]);
                        if all {
                            name
                        } else {
                            format!("{name}, {}", zones.here().clock(begins))
                        }
                    }
                };
                let title: String = e.title.chars().take(50).collect();
                out.push(json!({"key": format!("{} {} {m}", e.uid, stamp(w.local)), "at": at, "label": format!("{title}, {when}")}));
            }
        }
    }
    out.sort_by_key(|r| r["at"].as_i64());
    out.truncate(500);
    out
}

fn remind(p: &Places, zones: &mut Zones) -> Result<Value> {
    let list = reminders(p, zones);
    run(
        "reminders",
        &json!({ "list": list }),
        &osmund_clock::store::Places::from_env(),
    )
}

pub fn answer(q: &Value, p: &Places) -> Result<Value> {
    let mut zones = Zones::new();
    let z = &mut zones;
    let changes = |r: Result<Value>, z: &mut Zones| {
        // What was changed is kept whether or not the clock can be told now
        let mut r = r?;
        if let Err(e) = remind(p, z) {
            r["warning"] = json!(format!("The reminder may not ring. {e}"));
        }
        Ok(r)
    };
    match words(q, "cmd") {
        "span" => {
            let from = number(q, "from").unwrap_or(0).clamp(-25_000, 84_000);
            let to = number(q, "to").unwrap_or(from).clamp(from, from + 1200);
            let today = z.here().local(now().wall / 1000).0;
            Ok(json!({
                "from": from, "to": to, "today": today, "events": span(p, z, from, to, words(q, "find")),
                "holidays": if words(q, "find").is_empty() { holidays(p, from, to) } else { vec![] },
                "settings": settings(p),
            }))
        }
        "event" => event(p, z, q),
        "save" => {
            let r = save(p, z, q);
            changes(r, z)
        }
        "delete" => {
            let r = delete(p, z, q);
            changes(r, z)
        }
        "undo" => changes(undo(p, q), z),
        "peek" => peek(z, q),
        "take" => changes(take(p, q), z),
        "give" => give(p, q),
        "remind" => remind(p, z),
        "set" => {
            let h = words(q, "holidays");
            if h != "off" && Country::named(h).is_none() {
                return said("That is not a part of the UK");
            }
            files::folder(&p.data)?;
            files::write(
                &p.data.join("calendar.json"),
                json!({ "holidays": h }).to_string().as_bytes(),
            )?;
            Ok(json!({}))
        }
        _ => said("That is not something the calendar does"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use osmund_clock::zone::Zone;

    struct Phone {
        d: tempfile::TempDir,
        p: Places,
        z: Zones,
    }
    fn phone() -> Phone {
        let d = tempfile::tempdir().unwrap();
        let p = Places {
            home: d.path().into(),
            data: d.path().join("data/osmund"),
            cache: d.path().join("cache"),
        };
        Phone {
            d,
            p,
            z: Zones::at(Zone::load("Europe/London").unwrap()),
        }
    }
    impl Phone {
        fn titles(&mut self, from: (i64, i64, i64), to: (i64, i64, i64)) -> Vec<String> {
            span(
                &self.p,
                &mut self.z,
                day_of(from.0, from.1, from.2),
                day_of(to.0, to.1, to.2),
                "",
            )
            .iter()
            .map(|e| {
                let (_, m, d) = date(e["day"].as_i64().unwrap());
                format!("{d}/{m} {} {}", words(e, "start"), words(e, "title"))
            })
            .collect()
        }
        fn first(&mut self, day: (i64, i64, i64)) -> Value {
            let d = day_of(day.0, day.1, day.2);
            span(&self.p, &mut self.z, d, d, "")[0].clone()
        }
    }
    fn form(day: (i64, i64, i64), more: Value) -> Value {
        let d = day_of(day.0, day.1, day.2);
        let mut q = json!({"title": "Swimming", "day": d, "last": d, "minute": 540, "until_minute": 600, "every": "", "remind": []});
        for (k, v) in more.as_object().unwrap() {
            q[k] = v.clone();
        }
        q
    }

    #[test]
    fn one_of_many_changed_left_out_and_brought_back() {
        let mut h = phone();
        save(
            &h.p,
            &mut h.z,
            &form((2027, 3, 23), json!({"every": "week"})),
        )
        .unwrap();
        let three = [
            "23/3 09:00 Swimming",
            "30/3 09:00 Swimming",
            "6/4 09:00 Swimming",
        ];
        assert_eq!(h.titles((2027, 3, 1), (2027, 4, 12)), three);
        // One of them at another time
        let e = h.first((2027, 3, 30));
        let mut q = form(
            (2027, 3, 31),
            json!({"how": "one", "title": "Pool closed", "every": "week"}),
        );
        for k in ["file", "n", "key"] {
            q[k] = e[k].clone();
        }
        save(&h.p, &mut h.z, &q).unwrap();
        let now = [
            "23/3 09:00 Swimming",
            "31/3 09:00 Pool closed",
            "6/4 09:00 Swimming",
        ];
        assert_eq!(h.titles((2027, 3, 1), (2027, 4, 12)), now);
        // All of them an hour later, from one in the middle
        let e = h.first((2027, 4, 6));
        let mut q = form(
            (2027, 4, 6),
            json!({"how": "all", "every": "week", "minute": 600, "until_minute": 660}),
        );
        for k in ["file", "n", "key"] {
            q[k] = e[k].clone();
        }
        save(&h.p, &mut h.z, &q).unwrap();
        let now = [
            "23/3 10:00 Swimming",
            "31/3 09:00 Pool closed",
            "6/4 10:00 Swimming",
        ];
        assert_eq!(
            h.titles((2027, 3, 1), (2027, 4, 12)),
            now,
            "and the day that was left out stays out"
        );
        // No more of them after one, and back
        let e = h.first((2027, 4, 6));
        let mut q = e.clone();
        q["how"] = json!("after");
        let gone = delete(&h.p, &mut h.z, &q).unwrap();
        assert_eq!(h.titles((2027, 4, 1), (2027, 12, 31)).len(), 0);
        undo(&h.p, &gone).unwrap();
        assert_eq!(h.titles((2027, 4, 1), (2027, 4, 12)).len(), 1);
        q["how"] = json!("all");
        let gone = delete(&h.p, &mut h.z, &q).unwrap();
        assert_eq!(
            h.titles((2027, 1, 1), (2027, 12, 31)),
            ["31/3 09:00 Pool closed"]
        );
        undo(&h.p, &gone).unwrap();
        assert_eq!(h.titles((2027, 3, 1), (2027, 4, 12)).len(), 3);
        drop(h.d);
    }

    #[test]
    fn what_was_picked_is_shown_again() {
        let mut h = phone();
        for (every, until) in [
            ("", None),
            ("day", Some(day_of(2027, 2, 1))),
            ("weekdays", None),
            ("week", Some(day_of(2027, 6, 30))),
            ("fortnight", None),
            ("month", None),
            ("monthday", None),
            ("year", None),
        ] {
            let r = save(&h.p, &mut h.z, &form((2027, 1, 12), json!({"every": every, "until": until, "remind": [10, 1440], "place": "Hall, back door", "notes": "a\nb"}))).unwrap();
            let e = event(
                &h.p,
                &mut h.z,
                &json!({"file": r["file"], "n": 0, "key": "20270112T090000"}),
            )
            .unwrap();
            assert_eq!(
                (&e["every"], &e["until"]),
                (&json!(every), &json!(until)),
                "{every}"
            );
            assert_eq!(
                (&e["minute"], &e["until_minute"], &e["remind"]),
                (&json!(540), &json!(600), &json!([10, 1440]))
            );
            assert_eq!(
                (&e["place"], &e["notes"]),
                (&json!("Hall, back door"), &json!("a\nb"))
            );
        }
        for bad in [
            json!({"title": " "}),
            json!({"last": 0}),
            json!({"until_minute": 500}),
            json!({"every": "week", "until": 0}),
            json!({"day": 9_999_999}),
        ] {
            assert!(save(&h.p, &mut h.z, &form((2027, 1, 12), bad)).is_err());
        }
    }

    const THEIRS: &str = "BEGIN:VCALENDAR\r\nPRODID:x\r\nMETHOD:REQUEST\r\nBEGIN:VEVENT\r\nUID:one@example.com\r\nSUMMARY:Board\\, and dinner\r\nDTSTART;TZID=\"GMT Standard Time\":20270701T100000\r\nDTEND;TZID=\"GMT Standard Time\":20270701T113000\r\nRRULE:FREQ=MONTHLY;BYDAY=1TH;COUNT=3\r\nATTACH:https://example.com/track.png\r\nORGANIZER:mailto:a@example.com\r\nBEGIN:VALARM\r\nACTION:AUDIO\r\nATTACH:https://example.com/x.wav\r\nTRIGGER:-PT15M\r\nEND:VALARM\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nUID:one@example.com\r\nRECURRENCE-ID;TZID=\"GMT Standard Time\":20270805T100000\r\nSUMMARY:Board\\, moved\r\nDTSTART;TZID=\"GMT Standard Time\":20270806T140000\r\nDTEND;TZID=\"GMT Standard Time\":20270806T150000\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nSUMMARY:No name of its own\r\nDTSTART;VALUE=DATE:20270704\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";

    #[test]
    fn files_from_others_and_for_others() {
        let mut h = phone();
        let path = h.d.path().join("invite.ics");
        fs::write(&path, THEIRS).unwrap();
        let q = json!({ "path": path });
        let seen = peek(&mut h.z, &q).unwrap();
        assert_eq!(
            (
                &seen["count"],
                &seen["reminders"],
                &seen["first"][0]["minute"]
            ),
            (&json!(3), &json!(1), &json!(600))
        );
        assert!(!folder(&h.p).exists(), "looking adds nothing");
        assert_eq!(take(&h.p, &q).unwrap()["added"], 3);
        let all = [
            "1/7 10:00 Board, and dinner",
            "4/7  No name of its own",
            "6/8 14:00 Board, moved",
            "2/9 10:00 Board, and dinner",
        ];
        assert_eq!(h.titles((2027, 7, 1), (2027, 12, 31)), all);
        for f in fs::read_dir(folder(&h.p)).unwrap() {
            let text = fs::read_to_string(f.unwrap().path()).unwrap();
            assert!(
                !text.contains("example.com/") && !text.contains("ORGANIZER"),
                "{text}"
            );
        }
        // The same file again adds only what has no name to know it by
        assert_eq!(take(&h.p, &q).unwrap()["known"], 2);
        let out = give(&h.p, &json!({})).unwrap();
        assert_eq!(out["count"], 4);
        let mut other = phone();
        take(&other.p, &out).unwrap();
        assert_eq!(other.titles((2027, 7, 1), (2027, 12, 31)).len(), 5);
        for (name, bytes) in [
            ("a.ics", &b"hello"[..]),
            ("b.ics", b"BEGIN:VCALENDAR\nEND:VCALENDAR"),
        ] {
            let f = h.d.path().join(name);
            fs::write(&f, bytes).unwrap();
            assert!(take(&h.p, &json!({ "path": f })).is_err());
        }
        assert!(take(&h.p, &json!({"path": "/dev/zero"})).is_err());
        for bad in ["../../invite.ics", "/etc/passwd", "x", ""] {
            assert!(parts(&h.p, bad).is_err());
        }
    }

    #[test]
    fn reminders_are_for_what_is_to_come() {
        let mut h = phone();
        let today = h.z.here().local(now().wall / 1000).0;
        let on = |d: i64, more: Value| form(date(today + d), more);
        save(&h.p, &mut h.z, &on(2, json!({"remind": [30]}))).unwrap();
        save(&h.p, &mut h.z, &on(-3, json!({"remind": [30]}))).unwrap();
        save(
            &h.p,
            &mut h.z,
            &on(
                3,
                json!({"all": true, "title": "Bins", "remind": [-540, 300]}),
            ),
        )
        .unwrap();
        save(&h.p, &mut h.z, &on(4, json!({"title": "Quiet"}))).unwrap();
        let all = reminders(&h.p, &mut h.z);
        let said: Vec<_> = all.iter().map(|r| words(r, "label").to_string()).collect();
        assert_eq!(said, ["Swimming, 09:00", "Bins, tomorrow", "Bins, today"]);
        let clock: Vec<_> = all
            .iter()
            .map(|r| h.z.here().clock(r["at"].as_i64().unwrap() / 1000))
            .collect();
        assert_eq!(clock, ["08:30", "19:00", "09:00"]);
    }
}
