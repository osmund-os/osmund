//! How long each app and each part of the system kept the processor busy, hour by hour, with the screen on and dark.
//!
//! The kernel counts this for every control group. An app has its own group (`phone-apps` makes it), every service
//! has one from systemd. What is left over is the kernel's own work.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::choices::{self, is_app, How};
use crate::places::{number, Places};

const HOUR: i64 = 3600;
/// Hours that are kept
const KEPT: i64 = 48;
/// Hours that are shown
const SHOWN: i64 = 24;

/// Parts of the system people know by what they do. Everything else is "system".
const PARTS: [(&str, &str, &str); 14] = [
    (
        "osmund-modem.service",
        "phone",
        "Calls, texts and mobile data",
    ),
    (
        "osmund-modemd.service",
        "phone",
        "Calls, texts and mobile data",
    ),
    ("NetworkManager.service", "wifi", "Wi-Fi"),
    ("wpa_supplicant.service", "wifi", "Wi-Fi"),
    ("systemd-networkd.service", "wifi", "Wi-Fi"),
    ("tailscaled.service", "tailscale", "Tailscale"),
    ("bluetooth.service", "bluetooth", "Bluetooth"),
    (
        "osmund-speakers.service",
        "speakers",
        "Loudspeaker protection",
    ),
    ("waydroid-container.service", "android", "Android apps"),
    ("osmund-usb-gadget.service", "usb", "USB"),
    ("ssh.service", "remote", "Remote access"),
    ("systemd-journald.service", "log", "The system's log"),
    ("osmund-battery.service", "", ""),
    (
        "osmund-phone.service",
        "screens",
        "OSmund's screens, keyboard and sound",
    ),
];

/// The group that holds all others: the whole processor
const ALL: &str = "";

/// Microseconds for each thing counted since the start: what it belongs to, and how much.
type Counts = BTreeMap<String, (String, u64)>;

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Hour {
    /// When it began, in seconds since 1970
    pub at: i64,
    /// Thousandths of a second, with the screen on and dark
    pub lit: BTreeMap<String, u64>,
    pub dark: BTreeMap<String, u64>,
    pub lit_s: i64,
    pub dark_s: i64,
    /// On battery only: seconds, and what the gauge says went out, in millionths of an amp hour
    pub lit_battery_s: i64,
    pub dark_battery_s: i64,
    pub lit_out: i64,
    pub dark_out: i64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Record {
    boot: String,
    at: i64,
    dark: bool,
    counts: Counts,
    /// What was in the battery, when it was running on it
    charge: Option<i64>,
    pub hours: Vec<Hour>,
}

fn used(group: &Path) -> Option<u64> {
    fs::read_to_string(group.join("cpu.stat"))
        .ok()?
        .lines()
        .find_map(|l| l.strip_prefix("usage_usec "))?
        .trim()
        .parse()
        .ok()
}

fn part(unit: &str) -> &'static str {
    PARTS
        .iter()
        .find(|(name, ..)| *name == unit)
        .map_or(
            "system",
            |(_, id, _)| if id.is_empty() { "system" } else { id },
        )
}

/// The app in each group: what is open now, and what closed since the session began.
fn apps(places: &Places) -> (BTreeMap<String, String>, Counts) {
    let read = |name: &str| -> Value {
        fs::read_to_string(places.session.join(name))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or(Value::Null)
    };
    let mut open = BTreeMap::new();
    for a in read("apps.json")["apps"].as_array().into_iter().flatten() {
        if let (Some(id), Some(app)) = (a["id"].as_u64(), a["app"].as_str().filter(|a| is_app(a))) {
            open.insert(format!("app-{id}"), app.to_owned());
        }
    }
    let mut gone = Counts::new();
    for (id, a) in read("apps-gone.json").as_object().into_iter().flatten() {
        if let (Some(app), Some(n)) = (a["app"].as_str().filter(|a| is_app(a)), a["usec"].as_u64())
        {
            gone.insert(format!("app-{id}"), (format!("app:{app}"), n));
        }
    }
    (open, gone)
}

/// Groups hold groups: the whole session holds the apps, and the slice of the services all services. Each is
/// counted whole here, and `more` takes out what is inside.
fn count(places: &Places) -> Counts {
    let mut all = Counts::new();
    let system = places.groups.join("system.slice");
    for unit in fs::read_dir(&system).into_iter().flatten().flatten() {
        let (Some(name), Some(n)) = (
            unit.file_name().to_str().map(str::to_owned),
            used(&unit.path()),
        ) else {
            continue;
        };
        if name == "osmund-phone.service" {
            let (open, gone) = apps(places);
            all.extend(gone);
            for (group, app) in open {
                if let Some(n) = used(&unit.path().join(&group)) {
                    all.insert(group, (format!("app:{app}"), n));
                }
            }
        }
        all.insert(name.clone(), (part(&name).into(), n));
    }
    for (group, id) in [
        (ALL, "kernel"),
        ("system.slice", ""),
        ("user.slice", "remote"),
        ("init.scope", "system"),
    ] {
        if let Some(n) = used(&places.groups.join(group)) {
            all.insert(group.into(), (id.into(), n));
        }
    }
    all
}

/// What was added between two counts, each thing without what is inside it, in millionths of a second.
fn more(before: &Counts, now: &Counts) -> BTreeMap<String, u64> {
    let mut new: BTreeMap<String, u64> = BTreeMap::new();
    let (mut whole, mut services, mut apps, mut units, mut slices) = (0, 0, 0, 0, 0);
    for (name, (id, n)) in now {
        // A service that started again counts from nothing
        let had = before.get(name).map_or(0, |(_, n)| *n);
        let d = if *n >= had { n - had } else { *n };
        match name.as_str() {
            ALL => whole = d,
            "system.slice" => services = d,
            "user.slice" | "init.scope" => slices += d,
            _ if id.starts_with("app:") => apps += d,
            _ => units += d,
        }
        if !matches!(name.as_str(), ALL | "system.slice") {
            *new.entry(id.clone()).or_default() += d;
        }
    }
    if let Some(n) = new.get_mut("screens") {
        *n = n.saturating_sub(apps);
    }
    // Services that came and went
    *new.entry("system".into()).or_default() += services.saturating_sub(units);
    new.insert("kernel".into(), whole.saturating_sub(services + slices));
    new
}

/// What is in the battery, if the phone is running on it.
fn charge(places: &Places) -> Option<i64> {
    let supply = battery(places)?;
    let status = fs::read_to_string(supply.join("status")).ok()?;
    (status.trim() == "Discharging")
        .then(|| number(&supply.join("charge_now")))
        .flatten()
}

fn battery(places: &Places) -> Option<std::path::PathBuf> {
    fs::read_dir(&places.supplies)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .find(|p| fs::read_to_string(p.join("type")).is_ok_and(|t| t.trim() == "Battery"))
}

impl Record {
    pub fn load(places: &Places) -> Self {
        [places.now(), places.kept.clone()]
            .iter()
            .find_map(|p| serde_json::from_str(&fs::read_to_string(p).ok()?).ok())
            .unwrap_or_default()
    }

    /// Adds what was used since the last time. `dark` is how the screen is from now on.
    pub fn add(&mut self, places: &Places, now: i64, dark: bool) {
        let boot = fs::read_to_string(&places.boot).unwrap_or_default();
        let counts = count(places);
        let charge = charge(places);
        let was_dark = std::mem::replace(&mut self.dark, dark);
        // After a start the counts begin at nothing, and how long the phone was off is not known. A clock that
        // was put right, or a day without this program, would give nonsense too
        let passed = now - self.at;
        if boot.trim() == self.boot && (0..26 * HOUR).contains(&passed) {
            let at = now - now.rem_euclid(HOUR);
            if self.hours.last().is_none_or(|h| h.at != at) {
                self.hours.push(Hour {
                    at,
                    ..Hour::default()
                });
            }
            if let Some(hour) = self.hours.last_mut() {
                let (to, seconds, battery_s, out) = if was_dark {
                    (
                        &mut hour.dark,
                        &mut hour.dark_s,
                        &mut hour.dark_battery_s,
                        &mut hour.dark_out,
                    )
                } else {
                    (
                        &mut hour.lit,
                        &mut hour.lit_s,
                        &mut hour.lit_battery_s,
                        &mut hour.lit_out,
                    )
                };
                *seconds += passed;
                if let (Some(before), Some(left)) = (self.charge, charge) {
                    *battery_s += passed;
                    *out += (before - left).max(0);
                }
                for (id, n) in more(&self.counts, &counts) {
                    if n >= 1000 {
                        *to.entry(id).or_default() += n / 1000;
                    }
                }
            }
        }
        self.hours
            .retain(|h| h.at > now - KEPT * HOUR && h.at <= now);
        self.boot = boot.trim().into();
        self.at = now;
        self.counts = counts;
        self.charge = charge;
    }

    /// For Settings: the last day, the most used first.
    pub fn show(&self, places: &Places, now: i64) -> Value {
        let mut all: BTreeMap<&str, (u64, u64)> = BTreeMap::new();
        let (mut lit_s, mut dark_s, mut lit, mut dark) = (0, 0, (0, 0), (0, 0));
        for h in self.hours.iter().filter(|h| h.at > now - SHOWN * HOUR) {
            lit_s += h.lit_s;
            dark_s += h.dark_s;
            lit = (lit.0 + h.lit_out, lit.1 + h.lit_battery_s);
            dark = (dark.0 + h.dark_out, dark.1 + h.dark_battery_s);
            for (id, n) in &h.lit {
                all.entry(id).or_default().0 += n;
            }
            for (id, n) in &h.dark {
                all.entry(id).or_default().1 += n;
            }
        }
        let chosen = choices::read(places);
        let (open, _) = apps(places);
        let open: Vec<String> = open.values().map(|a| format!("app:{a}")).collect();
        let asked: Vec<String> = chosen.keys().map(|a| format!("app:{a}")).collect();
        // Open apps and those with a choice are there even when they used nothing
        for id in open.iter().chain(&asked) {
            all.entry(id).or_default();
        }
        let total: u64 = all.values().map(|(l, d)| l + d).sum();
        let mut rows: Vec<(u64, Value)> = all
            .iter()
            .map(|(id, (lit, dark))| {
                let app = id.strip_prefix("app:");
                let how = app.map(|a| chosen.get(a).copied().unwrap_or(How::Normal));
                let row = json!({
                    "id": app.unwrap_or(id), "app": app.is_some(), "name": name(places, id), "choice": how,
                    "seconds": (lit + dark) / 1000, "dark_seconds": dark / 1000,
                    "share": ((lit + dark) * 100).checked_div(total).unwrap_or(0),
                });
                (lit + dark, row)
            })
            .collect();
        rows.sort_by_key(|(n, _)| std::cmp::Reverse(*n));
        let full = battery(places).and_then(|b| number(&b.join("charge_full")));
        // Percent of a full battery in an hour, in tenths. Too short a time says nothing
        let rate = |(out, seconds): (i64, i64)| {
            let full = full.filter(|f| *f > 0)?;
            (seconds >= 15 * 60).then(|| {
                (i128::from(out) * 1000 * i128::from(HOUR) / i128::from(full) / i128::from(seconds))
                    as i64
            })
        };
        json!({
            "ok": true, "since": self.hours.iter().map(|h| h.at).filter(|at| *at > now - SHOWN * HOUR).min(),
            "lit_seconds": lit_s, "dark_seconds": dark_s, "lit_rate": rate(lit), "dark_rate": rate(dark),
            "rows": rows.into_iter().map(|(_, r)| r).collect::<Vec<_>>(),
        })
    }
}

/// What people call it.
fn name(places: &Places, id: &str) -> String {
    let Some(app) = id.strip_prefix("app:") else {
        return match id {
            "kernel" => "Linux itself, with its drivers".into(),
            "system" => "Other parts of the system".into(),
            _ => PARTS
                .iter()
                .find(|(_, i, _)| *i == id)
                .map_or(id, |(.., n)| n)
                .into(),
        };
    };
    if matches!(app, "foot" | "footclient") {
        return "Terminal".into();
    }
    // The last part of a name like org.mozilla.firefox may be the file's name too
    let short = app.rsplit('.').next().unwrap_or(app);
    for file in [app, short] {
        for folder in &places.apps {
            let text =
                fs::read_to_string(folder.join(format!("{file}.desktop"))).unwrap_or_default();
            if let Some(name) = text.lines().find_map(|l| l.strip_prefix("Name=")) {
                return name.trim().chars().take(60).collect();
            }
        }
    }
    short.into()
}
