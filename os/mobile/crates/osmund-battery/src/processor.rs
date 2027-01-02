//! The processor and the display while the screen is dark, from one file: /etc/osmund/mobile/battery.conf.
//!
//! Only speeds the kernel itself offers, and never below half of the fastest. No voltages and no temperature limits:
//! the kernel's own protection works beside this and is not touched. Without the file nothing is changed at all.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::places::{number, replace, Places};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Settings {
    /// The fastest the larger cores may go in the dark, in percent of what they can
    pub fastest: Option<i64>,
    /// How long the kernel waits between two changes of speed, in millionths of a second
    pub steady: Option<i64>,
    /// What the display's driver does when it is switched off
    pub screen: Option<i64>,
}

impl Settings {
    /// Anything out of bounds or not understood counts as not there.
    pub fn read(text: &str) -> Self {
        let mut all = Self::default();
        let mut off = false;
        for line in text.lines() {
            let Some((name, value)) = line.split('#').next().and_then(|l| l.split_once('=')) else {
                continue;
            };
            let (name, value) = (name.trim(), value.trim());
            let within = |from, to| value.parse().ok().filter(|n| (from..=to).contains(n));
            match name {
                "dark_fastest" => all.fastest = within(50, 99),
                "dark_steady" => all.steady = within(1000, 20_000),
                "screen" => off = value == "off",
                "screen_off" => all.screen = within(0, 2),
                _ => {}
            }
        }
        if !off {
            all.screen = None;
        }
        all
    }
}

/// Where the speed limits are, without the small cores: those are left alone.
fn larger(places: &Places) -> Vec<PathBuf> {
    let Ok(all) = fs::read_dir(&places.processor) else {
        return vec![];
    };
    let mut found: Vec<(u32, PathBuf)> = all
        .flatten()
        .filter_map(|e| {
            let n = e
                .file_name()
                .to_str()?
                .strip_prefix("policy")?
                .parse()
                .ok()?;
            Some((n, e.path()))
        })
        .collect();
    found.sort();
    found.into_iter().skip(1).map(|(_, p)| p).collect()
}

/// The fastest speed the kernel offers that is not above this share of the most.
fn limit(policy: &Path, percent: i64) -> Option<i64> {
    let most = number(&policy.join("cpuinfo_max_freq"))? * percent / 100;
    fs::read_to_string(policy.join("scaling_available_frequencies"))
        .ok()?
        .split_whitespace()
        .filter_map(|f| f.parse().ok())
        .filter(|f| *f <= most)
        .max()
}

/// What was there before, so it can be put back even by another run of this program.
fn was(places: &Places) -> PathBuf {
    places.run.join("processor-was.json")
}

pub fn dark(places: &Places, set: &Settings) {
    let mut before: BTreeMap<PathBuf, String> = BTreeMap::new();
    let mut now = vec![];
    if let Some(percent) = set.fastest {
        for policy in larger(places) {
            let most = fs::read_to_string(policy.join("cpuinfo_max_freq"));
            if let (Some(to), Ok(most)) = (limit(&policy, percent), most) {
                // Back to all it can do, not to what is read now: that may be the kernel keeping it cool
                let file = policy.join("scaling_max_freq");
                before.insert(file.clone(), most.trim().into());
                now.push((file, to));
            }
        }
    }
    let file = places.processor.join("schedutil/rate_limit_us");
    if let (Some(to), Some(had)) = (set.steady, number(&file)) {
        if to > had {
            before.insert(file.clone(), had.to_string());
            now.push((file, to));
        }
    }
    if now.is_empty() || was(places).exists() {
        return;
    }
    let text = serde_json::to_string(&before).unwrap_or_default();
    // Without a way back nothing is changed
    if replace(&was(places), &text, None).is_ok() {
        for (file, to) in now {
            let _ = fs::write(file, to.to_string());
        }
    }
}

pub fn light(places: &Places) {
    let Ok(text) = fs::read_to_string(was(places)) else {
        return;
    };
    let before: BTreeMap<PathBuf, String> = serde_json::from_str(&text).unwrap_or_default();
    let mut all = true;
    for (file, had) in before {
        // Only what this program could have changed
        if file.starts_with(&places.processor) {
            all &= fs::write(file, had).is_ok();
        }
    }
    if all {
        let _ = fs::remove_file(was(places));
    }
}

/// Once, at the start: how far the display goes when the shell switches it off.
pub fn display(places: &Places, set: &Settings) {
    if let Some(how) = set.screen.filter(|_| places.display.exists()) {
        let _ = fs::write(&places.display, how.to_string());
    }
}
