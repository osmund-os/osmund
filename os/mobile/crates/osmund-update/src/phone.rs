//! Looking at the phone: may it be changed now, and does everything still work?

use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::Value;

use crate::place::Places;
use crate::state::seconds;
use crate::{disk, shell};

/// A reason to wait, which the person may set aside.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Wait {
    pub id: &'static str,
    pub words: String,
}

const ALARM_SOON: i64 = 10 * 60;
/// Per cent, without and with the charger
const LOW: i64 = 30;
const LOW_CHARGING: i64 = 15;

fn json(path: &Path) -> Option<Value> {
    serde_json::from_slice(&disk::peek(path, 1 << 20)?).ok()
}

pub fn run(argv: &[&str]) -> bool {
    Command::new(argv[0])
        .args(&argv[1..])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

pub fn told(argv: &[&str]) -> String {
    Command::new(argv[0])
        .args(&argv[1..])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_or(String::new(), |o| {
            String::from_utf8_lossy(&o.stdout).trim().to_string()
        })
}

pub fn runs(unit: &str) -> bool {
    run(&["systemctl", "--quiet", "is-active", unit])
}

pub fn boot_id(p: &Places) -> String {
    fs::read_to_string(p.at("proc/sys/kernel/random/boot_id"))
        .unwrap_or_default()
        .trim()
        .into()
}

/// The kernel that runs.
pub fn kernel(p: &Places) -> String {
    fs::read_to_string(p.at("proc/sys/kernel/osrelease"))
        .unwrap_or_default()
        .trim()
        .into()
}

/// The person this phone belongs to, once it is set up.
pub fn owner(p: &Places) -> Option<String> {
    let name = fs::read_to_string(p.at("var/lib/osmund/setup-user")).ok()?;
    let name = name.trim();
    (!name.is_empty() && !name.starts_with('-') && p.at("var/lib/osmund/setup-done").exists())
        .then(|| name.to_string())
}

/// Per cent and whether it charges. None: no battery, as on a computer.
pub fn battery(p: &Places) -> Option<(i64, bool)> {
    fs::read_dir(p.at("sys/class/power_supply"))
        .ok()?
        .flatten()
        .find_map(|e| {
            let read = |n: &str| fs::read_to_string(e.path().join(n)).ok();
            (read("type")?.trim() == "Battery").then_some(())?;
            let status = read("status").unwrap_or_default();
            Some((
                read("capacity")?.trim().parse().ok()?,
                ["Charging", "Full"].contains(&status.trim()),
            ))
        })
}

/// What speaks against changing the phone now. `apps`: open apps would be closed by it.
pub fn waits(p: &Places, apps: bool) -> Vec<Wait> {
    let mut out = Vec::new();
    let mut add = |id, words: &str| {
        out.push(Wait {
            id,
            words: words.into(),
        });
    };
    let modem = json(&p.at("run/osmund-modem/state.json"));
    let comms = json(&p.phone().join("telephony.json"));
    let on = |v: &Value| {
        v["calls"]
            .as_array()
            .is_some_and(|c| c.iter().any(|c| c["state"] != "terminated"))
    };
    let call = comms.as_ref().map_or(&Value::Null, |v| &v["call"]);
    if call["ringing"] == true {
        add("call", "Someone is ringing");
    } else if modem.as_ref().is_some_and(on) || call.is_object() {
        add("call", "You are in a call");
    } else if modem.is_none() && comms.is_none() && runs("osmund-modemd.service") {
        add("call", "The phone can't tell whether there is a call");
    }
    let clock = json(&p.phone().join("clock.json")).unwrap_or(Value::Null);
    if clock["rings"].as_array().is_some_and(|r| !r.is_empty()) {
        add("ringing", "An alarm or a timer is ringing");
    }
    let next = disk::peek(&p.phone().join("clock-next"), 32)
        .and_then(|t| String::from_utf8(t).ok()?.trim().parse::<i64>().ok());
    if next.is_some_and(|at| (0..=ALARM_SOON).contains(&(at - seconds()))) {
        add("alarm", "An alarm or a timer goes off within ten minutes");
    }
    if let Some((left, charging)) = battery(p) {
        if left < if charging { LOW_CHARGING } else { LOW } {
            add(
                "battery",
                &format!("The battery is at {left}%. Plug the phone in first"),
            );
        }
    }
    if apps {
        let open = json(&p.phone().join("apps.json"))
            .and_then(|v| v["apps"].as_array().map(Vec::len))
            .unwrap_or(0);
        if open > 0 {
            add(
                "apps",
                &format!(
                    "{open} open {} would be closed",
                    if open == 1 { "app" } else { "apps" }
                ),
            );
        }
    }
    out
}

/// At night, charging, on Wi-Fi, with nobody using it.
pub fn asleep(p: &Places) -> bool {
    let hour: i64 = std::env::var("OSMUND_UPDATE_HOUR")
        .unwrap_or_else(|_| told(&["date", "+%H"]))
        .parse()
        .unwrap_or(12);
    let dark = json(&p.run().join("buttons.json")).is_some_and(|b| b["screen_off"] == true);
    (1..5).contains(&hour) && dark && battery(p).is_none_or(|b| b.1) && on_wifi(p)
}

/// The way out to the internet goes over Wi-Fi.
pub fn on_wifi(p: &Places) -> bool {
    routes(p).iter().any(|r| r.starts_with("wl"))
}

fn routes(p: &Places) -> Vec<String> {
    fs::read_to_string(p.at("proc/net/route"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let w: Vec<&str> = l.split_whitespace().collect();
            (w.get(1) == Some(&"00000000")).then(|| w[0].to_string())
        })
        .collect()
}

/// A screen that takes more than one finger.
fn touch(p: &Places) -> bool {
    const MT_X: usize = 0x35;
    fs::read_to_string(p.at("proc/bus/input/devices"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.strip_prefix("B: ABS="))
        .any(|bits| {
            // Words of 64 bits, the highest first
            bits.split_whitespace()
                .next_back()
                .and_then(|w| u64::from_str_radix(w, 16).ok())
                .is_some_and(|w| w >> MT_X & 1 == 1)
        })
}

/// What works now. After an update, all that worked before it must work again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Health {
    pub session: bool,
    /// The one that changes shells answers, and has one up
    pub shell: bool,
    pub modem: bool,
    pub touch: bool,
    pub network: bool,
}

pub fn health(p: &Places) -> Health {
    Health {
        session: runs("osmund-phone.service"),
        shell: shell::up(p),
        modem: json(&p.at("run/osmund-modem/state.json"))
            .is_some_and(|v| v["modem"]["stage"] == "running"),
        touch: touch(p),
        network: !routes(p).is_empty(),
    }
}

impl Health {
    /// What is missing now that was there before.
    pub fn lost(self, now: Self) -> Option<&'static str> {
        [
            (self.session && !now.session, "the screen did not come back"),
            (self.shell && !now.shell, "the lock screen did not come up"),
            (self.touch && !now.touch, "the touchscreen did not answer"),
            (
                self.modem && !now.modem,
                "the phone network did not come back",
            ),
            (
                self.network && !now.network,
                "the internet did not come back",
            ),
        ]
        .into_iter()
        .find_map(|(bad, words)| bad.then_some(words))
    }

    /// Waits until all is there again, and then a moment longer, as a shell that stops does so at once.
    pub fn back(self, p: &Places, most: Duration) -> Result<(), &'static str> {
        let end = Instant::now() + most;
        let pause = Duration::from_millis(if most.as_secs() < 10 { 100 } else { 1000 });
        loop {
            let lost = self.lost(health(p));
            if lost.is_none() {
                sleep(pause * 3);
                if self.lost(health(p)).is_none() {
                    return Ok(());
                }
            }
            if Instant::now() > end {
                return Err(lost.unwrap_or("it did not stay up"));
            }
            sleep(pause);
        }
    }
}
