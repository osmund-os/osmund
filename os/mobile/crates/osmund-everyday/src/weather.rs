//! The weather for places a person typed in. Places are looked up in a list on the phone. A source of forecasts is only
//! ever told where, rounded to about a kilometre, and is asked only when its last answer has run out.
//!
//! Which source is a matter of its terms and of who answers for them, so it is set for the phone and not here: see
//! os/mobile/docs/WEATHER.md. Until one is set the forecast is made up, and says so.

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use osmund_clock::store::now;
use osmund_clock::zone::{day_of, Zone};
use serde_json::{json, Value};

use crate::ask::{words, Places};
use crate::days::date;
use crate::files;
use crate::{said, Problem, Result};

const LIST: &str = include_str!("../data/places.txt");
const MOST_PLACES: usize = 20;
const LARGEST: u64 = 4_000_000;
const HOUR: i64 = 3600;
/// However soon an answer runs out, it isn't asked for again before this.
const LEAST: i64 = 30 * 60;

// ---- Places

#[derive(Clone, Debug, PartialEq)]
struct Place {
    id: String,
    name: String,
    of: String,
    lat: f64,
    lon: f64,
    zone: String,
}

impl Place {
    fn read(line: &str) -> Option<Self> {
        let mut f = line.split('\t');
        let (name, of) = (f.next()?, f.next()?);
        let (lat, lon) = (f.next()?, f.next()?);
        let zone = f
            .next()
            .filter(|z| !z.is_empty())
            .unwrap_or("Europe/London");
        Some(Self {
            id: format!("{lat},{lon}"),
            name: name.into(),
            of: of.into(),
            lat: lat.parse().ok()?,
            lon: lon.parse().ok()?,
            zone: zone.into(),
        })
    }
    fn tell(&self) -> Value {
        json!({"id": self.id, "name": self.name, "of": self.of})
    }
}

/// Letters as people type them: no capitals, accents, apostrophes or hyphens, and "st" for "saint".
fn plain(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars().flat_map(char::to_lowercase) {
        match c {
            'à'..='å' | 'ā' | 'ă' | 'ą' => out.push('a'),
            'ç' | 'ć' | 'č' => out.push('c'),
            'è'..='ë' | 'ē' | 'ę' | 'ě' => out.push('e'),
            'ì'..='ï' | 'ī' | 'ı' => out.push('i'),
            'ñ' | 'ń' | 'ň' => out.push('n'),
            'ò'..='ö' | 'ø' | 'ō' | 'ő' => out.push('o'),
            'ù'..='ü' | 'ū' | 'ů' | 'ű' => out.push('u'),
            'ŵ' => out.push('w'),
            'ý' | 'ŷ' => out.push('y'),
            'ß' => out.push_str("ss"),
            'ś' | 'š' | 'ş' | 'ș' => out.push('s'),
            'ź' | 'ż' | 'ž' => out.push('z'),
            '\'' | '’' | '‘' | '.' | '\u{300}'..='\u{36f}' => {}
            c if c.is_alphanumeric() => out.push(c),
            _ if out.ends_with(' ') || out.is_empty() => {}
            _ => out.push(' '),
        }
    }
    let out = out.trim_end();
    out.split(' ')
        .map(|w| if w == "saint" { "st" } else { w })
        .collect::<Vec<_>>()
        .join(" ")
}

fn find(text: &str) -> Vec<Value> {
    // "Newport, Essex": what follows the comma is where it is
    let (name, of) = text.split_once(',').unwrap_or((text, ""));
    let (name, of) = (plain(name), plain(of));
    if name.is_empty() || text.len() > 200 {
        return vec![];
    }
    let (mut same, mut begins) = (vec![], vec![]);
    for line in LIST.lines() {
        let Some((n, rest)) = line.split_once('\t') else {
            continue;
        };
        // Most lines are no match: the first letter tells
        let n = plain(n);
        if !n.starts_with(&name) {
            continue;
        }
        if !of.is_empty() && !plain(rest).contains(&of) {
            continue;
        }
        let list = if n.len() == name.len() {
            &mut same
        } else {
            &mut begins
        };
        if list.len() < 40 {
            list.extend(Place::read(line));
        }
    }
    same.append(&mut begins);
    same.truncate(40);
    same.iter().map(Place::tell).collect()
}

/// A place by its id. It has to be one of the list, so that nothing else can ever be asked about.
fn listed(id: &str, name: &str) -> Option<Place> {
    let all = || LIST.lines().filter_map(Place::read).filter(|p| p.id == id);
    all().find(|p| p.name == name).or_else(|| all().next())
}

fn kept(p: &Places) -> Vec<Place> {
    let text = files::read(&p.data.join("weather.json"), LARGEST).unwrap_or_default();
    let v: Value = serde_json::from_slice(&text).unwrap_or(Value::Null);
    let all = v["places"].as_array().cloned().unwrap_or_default();
    all.iter()
        .filter_map(|v| listed(words(v, "id"), words(v, "name")))
        .take(MOST_PLACES)
        .collect()
}

fn keep(p: &Places, all: &[Place]) -> Result<()> {
    files::folder(&p.data)?;
    let all: Vec<Value> = all.iter().map(Place::tell).collect();
    files::write(
        &p.data.join("weather.json"),
        json!({ "places": all }).to_string().as_bytes(),
    )
}

// ---- Sources

/// One hour, or the first of six, of a forecast.
#[derive(Clone, Debug, PartialEq)]
struct Step {
    at: i64,
    /// How many hours the rain and the sky are for
    hours: i64,
    temp: f64,
    /// Metres a second, and where it comes from
    wind: f64,
    from: f64,
    rain: f64,
    sky: String,
}

#[derive(Clone, Debug, PartialEq)]
struct Source {
    id: String,
    /// What the source asks to be told about who asks
    agent: String,
}

/// Set by whoever makes the phone, who has read the source's terms: {"source": "met-norway", "agent": "..."}
fn source() -> Source {
    let at = std::env::var_os("OSMUND_WEATHER_SOURCE")
        .map_or_else(|| "/etc/osmund/mobile/weather.json".into(), PathBuf::from);
    let text = files::read(&at, 10_000).unwrap_or_default();
    let v: Value = serde_json::from_slice(&text).unwrap_or(Value::Null);
    let agent = words(&v, "agent").trim();
    // MET Norway blocks who doesn't say who they are and how to reach them, and so do we
    let fine = agent.len() >= 8
        && agent.len() <= 200
        && agent.contains(['@', '.'])
        && agent
            .bytes()
            .all(|b| (b' '..=b'~').contains(&b) && b != b'"' && b != b'\\');
    if words(&v, "source") == "met-norway" && fine {
        return Source {
            id: "met-norway".into(),
            agent: agent.into(),
        };
    }
    Source {
        id: "pretend".into(),
        agent: String::new(),
    }
}

fn about(s: &Source) -> Value {
    let (name, text) = match s.id.as_str() {
        "met-norway" => (
            "MET Norway",
            "Forecast based on data from MET Norway (the Norwegian Meteorological Institute), licence CC BY 4.0. It is told the place, rounded to about a kilometre, and which app is asking. Like any website it sees this phone’s internet address. It is asked only while this page shows, and about once an hour at most.",
        ),
        _ => (
            "Pretend weather",
            "This weather is made up. No weather service has been chosen for this phone yet, and nobody is asked or told anything.",
        ),
    };
    json!({"id": s.id, "name": name, "text": text, "places": "Places from GeoNames, licence CC BY 4.0. They are looked up on the phone, so nobody is told what you type."})
}

/// Made up, and always the same for a place and an hour, so that the page can be built and tried.
fn pretend(p: &Place, from: i64) -> Vec<Step> {
    let noise = |n: i64, salt: i64| {
        let mut h = (n.wrapping_mul(6_364_136_223_846_793_005) ^ salt)
            .wrapping_add((p.lat * 100.0) as i64 * 7919 + (p.lon * 100.0) as i64);
        h ^= h >> 31;
        h = h.wrapping_mul(1_181_783_497_276_652_981);
        h ^= h >> 29;
        (h.rem_euclid(1000)) as f64 / 1000.0
    };
    let from = from - from.rem_euclid(HOUR);
    (0..9 * 24)
        .map(|n| {
            let at = from + n * HOUR;
            let (day, hour) = (at.div_euclid(86_400), at.rem_euclid(86_400) / HOUR);
            let (_, m, d) = date(day);
            let year = ((m - 1) * 30 + d) as f64 / 365.0;
            let turn = std::f64::consts::TAU;
            let summer = -(turn * (year - 0.05)).cos() * p.lat.signum();
            let noon = -(turn * (hour as f64 - 3.0) / 24.0).cos();
            let base = 26.0 - p.lat.abs() * 0.3 + summer * 7.0 + (noise(day, 1) - 0.5) * 6.0;
            // Showers last a few hours
            let wet = noise(at / (3 * HOUR), 2);
            let rain = if wet > 0.72 { (wet - 0.72) * 9.0 } else { 0.0 };
            let temp = base + noon * 3.5 - if rain > 0.0 { 1.5 } else { 0.0 };
            let sky = match (rain > 0.0, temp < 0.5, noise(at / (4 * HOUR), 3)) {
                (true, true, _) => "snow",
                (true, _, _) if rain > 1.8 => "heavyrain",
                (true, ..) => "lightrain",
                (_, _, c) if c < 0.3 => "clearsky",
                (_, _, c) if c < 0.55 => "fair",
                (_, _, c) if c < 0.8 => "partlycloudy",
                _ => "cloudy",
            };
            Step {
                at,
                hours: 1,
                temp,
                wind: 2.0 + noise(day, 4) * 7.0 + noise(at / HOUR, 5) * 2.0,
                from: 180.0 + noise(day, 6) * 120.0,
                rain,
                sky: sky.into(),
            }
        })
        .collect()
}

/// "2027-01-31T14:00:00Z"
fn utc(text: &str) -> Option<i64> {
    let n = |a: usize, b: usize| text.get(a..b)?.parse::<i64>().ok();
    let (y, m, d, h, mi) = (n(0, 4)?, n(5, 7)?, n(8, 10)?, n(11, 13)?, n(14, 16)?);
    let fine = (2000..2200).contains(&y)
        && (1..=12).contains(&m)
        && (1..=31).contains(&d)
        && h < 24
        && mi < 60;
    (fine && text.ends_with('Z')).then(|| day_of(y, m, d) * 86_400 + h * HOUR + mi * 60)
}

/// Locationforecast 2.0 of MET Norway.
fn met_norway(body: &[u8]) -> Option<Vec<Step>> {
    let v: Value = serde_json::from_slice(body).ok()?;
    let all = v["properties"]["timeseries"].as_array()?;
    let out: Vec<Step> = all
        .iter()
        .take(400)
        .filter_map(|t| {
            let d = &t["data"];
            let now = &d["instant"]["details"];
            // By the hour for two or three days, then by six
            let (hours, next) = [(1, "next_1_hours"), (6, "next_6_hours")]
                .into_iter()
                .find(|(_, k)| d[*k].is_object())
                .map(|(h, k)| (h, &d[k]))?;
            let sane = |v: &Value, least: f64, most: f64| {
                v.as_f64().filter(|f| (least..=most).contains(f))
            };
            Some(Step {
                at: utc(t["time"].as_str()?)?,
                hours,
                temp: sane(&now["air_temperature"], -95.0, 65.0)?,
                wind: sane(&now["wind_speed"], 0.0, 130.0).unwrap_or(0.0),
                from: sane(&now["wind_from_direction"], 0.0, 360.0).unwrap_or(0.0),
                rain: sane(&next["details"]["precipitation_amount"], 0.0, 1000.0).unwrap_or(0.0),
                sky: next["summary"]["symbol_code"]
                    .as_str()?
                    .chars()
                    .take(60)
                    .collect(),
            })
        })
        .collect();
    (!out.is_empty()).then_some(out)
}

struct Got {
    /// Nothing when it has not changed
    body: Option<Vec<u8>>,
    until: i64,
    changed: String,
}

/// One request. The address goes to curl on its input, so that no place is in the process list.
fn fetch(s: &Source, p: &Place, since: &str, at: i64) -> Result<Got> {
    let no = || Problem("The weather can’t be reached now".into());
    let curl = std::env::var_os("OSMUND_CURL").unwrap_or_else(|| "curl".into());
    let mut setup = format!(
        "url = \"https://api.met.no/weatherapi/locationforecast/2.0/compact?lat={:.2}&lon={:.2}\"\nuser-agent = \"{}\"\n",
        p.lat, p.lon, s.agent
    );
    if !since.is_empty()
        && since
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b" ,:-".contains(&b))
    {
        setup += &format!("header = \"If-Modified-Since: {since}\"\n");
    }
    let mut child = Command::new(curl)
        .args([
            "--disable",
            "--silent",
            "--include",
            "--proto",
            "=https",
            "--http1.1",
            "--max-time",
            "20",
            "--max-filesize",
            "4000000",
            "--config",
            "-",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| no())?;
    if let Some(mut to) = child.stdin.take() {
        let _ = to.write_all(setup.as_bytes());
    }
    let out = child.wait_with_output().map_err(|_| no())?;
    if !out.status.success() || out.stdout.len() as u64 > LARGEST {
        return Err(no());
    }
    let end = out
        .stdout
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(no)?;
    let head = String::from_utf8_lossy(&out.stdout[..end]).into_owned();
    let mut lines = head.lines();
    let code = lines.next().and_then(|l| l.split(' ').nth(1)).unwrap_or("");
    let field = |name: &str| {
        head.lines()
            .filter_map(|l| l.split_once(':'))
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map_or("", |(_, v)| v.trim())
            .to_string()
    };
    let until = http_date(&field("expires")).unwrap_or(0);
    let until = until.clamp(at + LEAST, at + 12 * HOUR);
    match code {
        "200" | "203" => Ok(Got {
            body: Some(out.stdout[end + 4..].to_vec()),
            until,
            changed: field("last-modified"),
        }),
        "304" => Ok(Got {
            body: None,
            until,
            changed: since.into(),
        }),
        "403" | "429" => said("The weather service refused. It will be asked again later"),
        _ => Err(no()),
    }
}

/// "Fri, 01 Jan 2027 10:30:00 GMT"
fn http_date(t: &str) -> Option<i64> {
    let mut f = t.split(' ').skip(1);
    let d: i64 = f.next()?.parse().ok()?;
    let months = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let name = f.next()?;
    let m = months.iter().position(|m| *m == name)? as i64 + 1;
    let y: i64 = f
        .next()?
        .parse()
        .ok()
        .filter(|y| (2000..2200).contains(y))?;
    let n: Vec<i64> = f
        .next()?
        .split(':')
        .filter_map(|p| p.parse().ok())
        .collect();
    let [h, mi, s] = n[..] else { return None };
    Some(day_of(y, m, d.clamp(1, 31)) * 86_400 + h * HOUR + mi * 60 + s)
}

// ---- What the page shows

/// The picture and the words for a sky.
fn sky(code: &str, night: bool) -> (&'static str, &'static str) {
    let base = code.split('_').next().unwrap_or("");
    let has = |w: &str| base.contains(w);
    if has("thunder") {
        return ("storm", "Thunder");
    }
    if has("sleet") {
        return ("snow", "Sleet");
    }
    if has("snow") {
        return (
            "snow",
            if has("heavy") {
                "Heavy snow"
            } else if has("light") {
                "Light snow"
            } else {
                "Snow"
            },
        );
    }
    if has("rain") {
        return match (has("heavy"), has("light"), has("showers")) {
            (true, ..) => ("rain", "Heavy rain"),
            (_, true, true) => ("drizzle", "Light showers"),
            (_, true, _) => ("drizzle", "Light rain"),
            (_, _, true) => ("rain", "Showers"),
            _ => ("rain", "Rain"),
        };
    }
    match (base, night) {
        ("clearsky", true) => ("dark", "Clear"),
        ("clearsky", _) => ("sun", "Sunny"),
        ("fair", true) => ("mooncloud", "Mostly clear"),
        ("fair", _) => ("suncloud", "Mostly sunny"),
        ("partlycloudy", true) => ("mooncloud", "Some cloud"),
        ("partlycloudy", _) => ("suncloud", "Some cloud"),
        ("fog", _) => ("fog", "Fog"),
        _ => ("cloud", "Cloudy"),
    }
}

/// Is the sun down? By where it stands, within a few minutes: the sources don't all say.
fn night(p: &Place, at: i64) -> bool {
    let day = at.div_euclid(86_400);
    let (y, _, _) = date(day);
    let turn = std::f64::consts::TAU;
    let n = (day - day_of(y, 1, 1)) as f64 + 1.0;
    let tilt = (-23.44_f64).to_radians() * (turn * (n + 10.0) / 365.25).cos();
    // What the sun is ahead or behind the clock, in hours
    let b = turn * (n - 81.0) / 364.0;
    let ahead = (9.87 * (2.0 * b).sin() - 7.53 * b.cos() - 1.5 * b.sin()) / 60.0;
    let hour = at.rem_euclid(86_400) as f64 / 3600.0 + p.lon / 15.0 + ahead;
    let angle = turn * (hour - 12.0) / 24.0;
    let lat = p.lat.to_radians();
    lat.sin() * tilt.sin() + lat.cos() * tilt.cos() * angle.cos() < (-0.83_f64).to_radians().sin()
}

fn wind_from(deg: f64) -> &'static str {
    [
        "north",
        "north-east",
        "east",
        "south-east",
        "south",
        "south-west",
        "west",
        "north-west",
    ][((deg / 45.0).round() as usize) % 8]
}

fn page(p: &Place, steps: &[Step], at: i64) -> Option<Value> {
    let zone = Zone::load(&p.zone).unwrap_or_else(Zone::utc);
    let steps: Vec<&Step> = steps
        .iter()
        .filter(|s| s.at + s.hours * HOUR > at)
        .collect();
    let first = steps.first()?;
    let mph = |ms: f64| (ms * 2.236_94).round();
    let drop = |mm: f64| (mm * 10.0).round() / 10.0;
    let today = zone.local(at).0;
    let hours: Vec<Value> = steps
        .iter()
        .filter(|s| s.hours == 1)
        .take(36)
        .map(|s| {
            let (icon, text) = sky(&s.sky, night(p, s.at));
            let (day, _) = zone.local(s.at);
            json!({"day": day - today, "time": zone.clock(s.at), "temp": s.temp.round(), "rain": drop(s.rain), "icon": icon, "text": text, "wind": mph(s.wind)})
        })
        .collect();
    let mut by_day: BTreeMap<i64, Vec<&Step>> = BTreeMap::new();
    for s in &steps {
        by_day.entry(zone.local(s.at).0).or_default().push(s);
    }
    let days: Vec<Value> = by_day
        .iter()
        .filter(|(d, all)| **d == today || all.iter().map(|s| s.hours).sum::<i64>() >= 18)
        .take(8)
        .map(|(d, all)| {
            let low = all.iter().map(|s| s.temp).fold(f64::MAX, f64::min);
            let high = all.iter().map(|s| s.temp).fold(f64::MIN, f64::max);
            let rain: f64 = all.iter().map(|s| s.rain).sum();
            // Rain or snow that matters is what one wants to know; otherwise what the sky does most by day
            let wet: Vec<_> = all.iter().filter(|s| s.rain > 0.0).collect();
            let light: Vec<_> = all.iter().filter(|s| !night(p, s.at + s.hours * HOUR / 2)).collect();
            let count = match (rain >= 2.0 && !wet.is_empty(), light.is_empty()) {
                (true, _) => wet,
                (_, false) => light,
                _ => all.iter().collect(),
            };
            let mut seen: BTreeMap<(&str, &str), i64> = BTreeMap::new();
            for s in count {
                *seen.entry(sky(&s.sky, false)).or_default() += s.hours;
            }
            let (icon, text) = seen.iter().max_by_key(|(_, n)| **n).map_or(("cloud", "Cloudy"), |(k, _)| *k);
            json!({"day": d, "low": low.round(), "high": high.round(), "rain": drop(rain), "icon": icon, "text": text})
        })
        .collect();
    let (icon, text) = sky(&first.sky, night(p, at));
    Some(json!({
        "temp": first.temp.round(), "icon": icon, "text": text, "wind": mph(first.wind), "from": wind_from(first.from),
        "rain": drop(first.rain), "today": today, "time": zone.clock(at), "hours": hours, "days": days,
        "away": zone.offset(at) != osmund_clock::commands::local_zone().offset(at),
    }))
}

fn forecast(p: &Places, id: &str, s: &Source, at: i64) -> Result<Value> {
    let Some(place) = kept(p).into_iter().find(|k| k.id == id) else {
        return said("That place is not in your list");
    };
    let mut reply = json!({"place": place.tell(), "source": about(s), "old": false, "error": ""});
    if s.id == "pretend" {
        reply["weather"] = page(&place, &pretend(&place, at), at).unwrap_or(Value::Null);
        reply["got"] = json!(at);
        return Ok(reply);
    }
    // One at a time, or two pages that open at once would ask twice
    let _lock = files::hold(&p.cache, "weather.lock")?;
    let (body, about) = (
        p.cache.join(format!("weather {id}.json")),
        p.cache.join(format!("weather {id}.about")),
    );
    let had: Value = files::read(&about, 10_000)
        .and_then(|t| serde_json::from_slice(&t).ok())
        .unwrap_or(Value::Null);
    let steps = || met_norway(&files::read(&body, LARGEST)?);
    let mut known = steps();
    let (until, tried) = (
        had["until"].as_i64().unwrap_or(0),
        had["tried"].as_i64().unwrap_or(0),
    );
    let mut got = had["got"].as_i64().unwrap_or(0);
    // A clock that was put back must not keep an old answer for ever
    let fresh = known.is_some() && at < until && got <= at;
    if !fresh && !(0..120).contains(&(at - tried)) {
        let since = if known.is_some() {
            words(&had, "changed")
        } else {
            ""
        };
        let note = |until: i64, got: i64, changed: &str| {
            let v = json!({"until": until, "got": got, "tried": at, "changed": changed});
            files::write(&about, v.to_string().as_bytes())
        };
        match fetch(s, &place, since, at) {
            Ok(g) => {
                if let Some(b) = g.body {
                    match met_norway(&b) {
                        Some(new) => {
                            files::write(&body, &b)?;
                            known = Some(new);
                            got = at;
                        }
                        None => {
                            reply["error"] =
                                json!("The weather service sent something that can’t be read")
                        }
                    }
                } else {
                    got = at;
                }
                note(g.until, got, &g.changed)?;
            }
            Err(e) => {
                reply["error"] = json!(e.0);
                note(until, got, words(&had, "changed"))?;
            }
        }
    }
    reply["weather"] = known
        .and_then(|k| page(&place, &k, at))
        .unwrap_or(Value::Null);
    reply["got"] = json!(got);
    reply["old"] = json!(at - got > 6 * HOUR);
    if reply["weather"].is_null() && reply["error"] == "" {
        reply["error"] = json!("The weather can’t be reached now");
    }
    Ok(reply)
}

pub fn answer(q: &Value, p: &Places) -> Result<Value> {
    let id = words(q, "id");
    match words(q, "cmd") {
        "places" => {
            let all: Vec<Value> = kept(p).iter().map(Place::tell).collect();
            Ok(json!({"places": all, "source": about(&source())}))
        }
        "find" => Ok(json!({ "found": find(words(q, "text")) })),
        "add" | "remove" | "first" => {
            let _lock = files::hold(&p.data, "weather.lock")?;
            let mut all = kept(p);
            let was = all.iter().position(|k| k.id == id).map(|at| all.remove(at));
            match words(q, "cmd") {
                "add" => {
                    let Some(new) = listed(id, words(q, "name")) else {
                        return said("That place is not known");
                    };
                    if all.len() >= MOST_PLACES {
                        return said("There are too many places. Remove one first");
                    }
                    all.push(new);
                }
                "first" => all.splice(0..0, was).for_each(drop),
                _ => {
                    for end in ["json", "about"] {
                        if was.is_some() {
                            let _ = fs::remove_file(p.cache.join(format!("weather {id}.{end}")));
                        }
                    }
                }
            }
            keep(p, &all)?;
            Ok(json!({ "places": all.iter().map(Place::tell).collect::<Vec<_>>() }))
        }
        "forecast" => forecast(p, id, &source(), now().wall / 1000),
        _ => said("That is not something the weather does"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_as_people_type_them() {
        let first = |t: &str| {
            let all = find(t);
            all.first()
                .map(|p| format!("{}, {}", words(p, "name"), words(p, "of")))
                .unwrap_or_default()
        };
        for (t, a) in [
            ("london", "London, Greater London, England"),
            ("LEEDS", "Leeds, City and Borough of Leeds, England"),
            ("newport, essex", "Newport, Essex, England"),
            ("zurich", "Zürich, Switzerland"),
            ("paris", "Paris, France"),
        ] {
            assert!(
                first(t).starts_with(a.split(',').next().unwrap()),
                "{t}: {}",
                first(t)
            );
            if t.contains(',') || t == "paris" {
                assert_eq!(first(t), a);
            }
        }
        assert!(first("st ives").contains("Ives"));
        assert!(find("king's lynn")
            .iter()
            .any(|p| words(p, "of").contains("Norfolk")));
        for t in ["", "  ", "xqzzy", "'", &"a".repeat(500)] {
            assert!(find(t).is_empty(), "{t}");
        }
        for l in LIST.lines() {
            let p = Place::read(l).unwrap();
            assert!(p.lat.abs() <= 90.0 && p.lon.abs() <= 180.0);
            // About a kilometre, and never closer
            assert!(
                p.id.split(',')
                    .all(|n| n.split_once('.').unwrap().1.len() == 2),
                "{l}"
            );
        }
    }

    fn body(from: i64) -> String {
        let steps: Vec<Value> = (0..60)
            .map(|n| {
                let at = from + n * HOUR;
                let (y, m, d) = date(at.div_euclid(86_400));
                json!({"time": format!("{y:04}-{m:02}-{d:02}T{:02}:00:00Z", at.rem_euclid(86_400) / HOUR), "data": {
                    "instant": {"details": {"air_temperature": 4.6, "wind_speed": 5.0, "wind_from_direction": 225.0}},
                    "next_1_hours": {"summary": {"symbol_code": "rain"}, "details": {"precipitation_amount": 0.4}}}})
            })
            .collect();
        json!({"properties": {"timeseries": steps}}).to_string()
    }

    fn place(t: &str) -> Place {
        let f = &find(t)[0];
        listed(words(f, "id"), words(f, "name")).unwrap()
    }

    #[test]
    fn a_page_in_uk_units() {
        let at = day_of(2027, 7, 1) * 86_400 + 9 * HOUR;
        let w = page(
            &place("leeds"),
            &met_norway(body(at).as_bytes()).unwrap(),
            at + 600,
        )
        .unwrap();
        assert_eq!(
            (&w["temp"], &w["wind"], &w["from"], &w["icon"]),
            (
                &json!(5.0),
                &json!(11.0),
                &json!("south-west"),
                &json!("rain")
            )
        );
        // By the clocks there, which are an hour on in summer
        assert_eq!(
            (&w["hours"][0]["time"], w["hours"].as_array().unwrap().len()),
            (&json!("10:00"), 36)
        );
        assert_eq!(w["days"][1]["rain"], 9.6);
        for bad in [
            "",
            "{}",
            "[]",
            "{\"properties\":{\"timeseries\":[{}]}}",
            "{\"properties\":{\"timeseries\":[{\"time\":\"x\",\"data\":{}}]}}",
        ] {
            assert!(met_norway(bad.as_bytes()).is_none(), "{bad}");
        }
    }

    #[test]
    fn day_and_night() {
        let p = place("leeds");
        let on =
            |m, d, h: i64, mi: i64| night(&p, day_of(2027, m, d) * 86_400 + h * HOUR + mi * 60);
        // Leeds: 1 January 08:23 to 15:54, and 21 June 03:35 to 20:41, in UTC
        assert!(on(1, 1, 8, 5) && !on(1, 1, 8, 40) && !on(1, 1, 15, 40) && on(1, 1, 16, 10));
        assert!(on(6, 21, 3, 20) && !on(6, 21, 3, 50) && !on(6, 21, 20, 25) && on(6, 21, 21, 0));
    }

    #[test]
    fn made_up_weather_says_so_and_asks_nobody() {
        let d = tempfile::tempdir().unwrap();
        let p = Places {
            home: d.path().into(),
            data: d.path().join("data"),
            cache: d.path().join("cache"),
        };
        let leeds = place("leeds");
        keep(&p, std::slice::from_ref(&leeds)).unwrap();
        let s = Source {
            id: "pretend".into(),
            agent: String::new(),
        };
        let r = forecast(&p, &leeds.id, &s, 1_800_000_000).unwrap();
        assert!(words(&r["source"], "text").contains("made up"));
        assert_eq!(r, forecast(&p, &leeds.id, &s, 1_800_000_000).unwrap());
        assert!(r["weather"]["days"].as_array().unwrap().len() >= 7);
        assert!(!p.cache.exists());
        assert!(
            forecast(&p, "0.00,0.00", &s, 1_800_000_000).is_err(),
            "only places in the list"
        );
    }

    #[test]
    fn dates_of_the_web() {
        assert_eq!(
            http_date("Fri, 01 Jan 2027 10:30:05 GMT"),
            utc("2027-01-01T10:30:00Z").map(|t| t + 5)
        );
        for bad in [
            "",
            "x",
            "Fri, 01 Foo 2027 10:30:05 GMT",
            "Fri, 01 Jan 2027 10:30 GMT",
        ] {
            assert_eq!(http_date(bad), None);
        }
    }

    #[test]
    fn a_source_is_asked_seldom_and_told_little() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let p = Places {
            home: d.path().into(),
            data: d.path().join("data"),
            cache: d.path().join("cache"),
        };
        let leeds = place("leeds");
        keep(&p, std::slice::from_ref(&leeds)).unwrap();
        let at = day_of(2027, 1, 1) * 86_400 + 9 * HOUR;
        let (log, curl) = (d.path().join("log"), d.path().join("curl"));
        let expires = "Fri, 01 Jan 2027 10:00:00 GMT";
        fs::write(d.path().join("body"), format!("HTTP/1.1 200 OK\r\nExpires: {expires}\r\nLast-Modified: Fri, 01 Jan 2027 08:50:00 GMT\r\n\r\n{}", body(at))).unwrap();
        fs::write(
            &curl,
            format!(
                "#!/bin/sh\necho \"args $*\" >> {0}\ncat >> {0}\ncat {1}/body\n",
                log.display(),
                d.path().display()
            ),
        )
        .unwrap();
        fs::set_permissions(&curl, fs::Permissions::from_mode(0o755)).unwrap();
        std::env::set_var("OSMUND_CURL", &curl);
        let s = Source {
            id: "met-norway".into(),
            agent: "test.example/1".into(),
        };
        let asked = || {
            fs::read_to_string(&log)
                .unwrap_or_default()
                .matches("args")
                .count()
        };
        let r = forecast(&p, &leeds.id, &s, at).unwrap();
        assert_eq!((&r["weather"]["temp"], asked()), (&json!(5.0), 1));
        let said = fs::read_to_string(&log).unwrap();
        assert!(
            said.contains(&format!("lat={:.2}&lon={:.2}\"", leeds.lat, leeds.lon)),
            "{said}"
        );
        assert!(
            !said.lines().next().unwrap().contains("lat="),
            "no place in the process list"
        );
        // Not again until it has run out, and then only if it changed
        forecast(&p, &leeds.id, &s, at + 1800).unwrap();
        assert_eq!(asked(), 1);
        fs::write(d.path().join("body"), "HTTP/1.1 304 Not Modified\r\n\r\n").unwrap();
        let r = forecast(&p, &leeds.id, &s, at + 3700).unwrap();
        assert_eq!(
            (asked(), &r["weather"]["temp"], &r["error"]),
            (2, &json!(5.0), &json!(""))
        );
        assert!(fs::read_to_string(&log)
            .unwrap()
            .contains("If-Modified-Since: Fri, 01 Jan 2027 08:50:00 GMT"));
        // Refused: the last one shows, it says so, and it isn't asked again at once
        fs::write(d.path().join("body"), "HTTP/1.1 403 Forbidden\r\n\r\n").unwrap();
        let r = forecast(&p, &leeds.id, &s, at + 9 * HOUR).unwrap();
        assert!(
            words(&r, "error").contains("refused")
                && r["old"] == true
                && r["weather"]["temp"] == 5.0
        );
        forecast(&p, &leeds.id, &s, at + 9 * HOUR + 60).unwrap();
        assert_eq!(asked(), 3);
    }
}
