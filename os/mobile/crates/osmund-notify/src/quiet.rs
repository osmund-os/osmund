//! Do not disturb: one switch, and hours at which it turns itself on and off. Someone who flips it in the
//! middle gets what they asked for until the hours next begin or end.

use osmund_clock::zone::Zone;
use serde::{Deserialize, Serialize};

const DAY: i64 = 86_400;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Quiet {
    /// What the switch was last set to, and when (seconds since 1970)
    pub flipped: Option<(bool, i64)>,
    pub hours: bool,
    /// Minutes after midnight
    pub from: u16,
    pub to: u16,
}

impl Default for Quiet {
    fn default() -> Self {
        Self {
            flipped: None,
            hours: false,
            from: 22 * 60,
            to: 7 * 60,
        }
    }
}

/// "22:00" as minutes after midnight.
pub fn minutes(text: &str) -> Option<u16> {
    let (h, m) = text.split_once(':')?;
    let (h, m): (u16, u16) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60).then_some(h * 60 + m)
}

pub fn shown(minutes: u16) -> String {
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

impl Quiet {
    /// When the hours begin and end, around `now`, oldest first: (when, whether they begin)
    fn turns(&self, zone: &Zone, now: i64) -> Vec<(i64, bool)> {
        if !self.hours || self.from == self.to {
            return vec![];
        }
        let today = zone.local(now).0;
        let mut all: Vec<(i64, bool)> = (today - 1..=today + 2)
            .flat_map(|d| [(self.from, true), (self.to, false)].map(|(m, on)| (d, m, on)))
            .map(|(d, m, on)| (zone.at_local(d * DAY + i64::from(m) * 60), on))
            .collect();
        all.sort_unstable();
        all
    }

    pub fn on(&self, zone: &Zone, now: i64) -> bool {
        let turn = self
            .turns(zone, now)
            .into_iter()
            .rfind(|(at, _)| *at <= now);
        match (self.flipped, turn) {
            (Some((on, at)), Some((turned, _))) if at >= turned && at <= now => on,
            (_, Some((_, on))) => on,
            (Some((on, _)), None) => on,
            (None, None) => false,
        }
    }

    /// The next moment the hours begin or end.
    pub fn next(&self, zone: &Zone, now: i64) -> Option<i64> {
        self.turns(zone, now)
            .into_iter()
            .map(|t| t.0)
            .find(|at| *at > now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(h: i64, m: i64) -> i64 {
        20_000 * DAY + h * 3600 + m * 60
    }

    #[test]
    fn the_switch_alone() {
        let z = Zone::utc();
        let mut q = Quiet::default();
        assert!(!q.on(&z, at(12, 0)) && q.next(&z, at(12, 0)).is_none());
        q.flipped = Some((true, at(12, 0)));
        assert!(q.on(&z, at(12, 0)) && q.on(&z, at(12, 0) + 9 * DAY));
    }

    #[test]
    fn the_hours_go_over_midnight() {
        let z = Zone::utc();
        let mut q = Quiet {
            hours: true,
            ..Quiet::default()
        };
        for (h, on) in [
            (21, false),
            (22, true),
            (23, true),
            (24, true),
            (30, true),
            (31, false),
        ] {
            assert_eq!(q.on(&z, at(h, 0)), on, "{h}");
        }
        assert_eq!(q.next(&z, at(12, 0)), Some(at(22, 0)));
        assert_eq!(q.next(&z, at(22, 0)), Some(at(31, 0)));
        // Turned off in the night: off until the next evening
        q.flipped = Some((false, at(23, 0)));
        assert!(!q.on(&z, at(23, 1)) && !q.on(&z, at(32, 0)) && q.on(&z, at(46, 0)));
        // Turned on in the afternoon: until the morning
        q.flipped = Some((true, at(14, 0)));
        assert!(q.on(&z, at(15, 0)) && q.on(&z, at(23, 0)) && !q.on(&z, at(31, 0)));
        // A clock that was wrong when it was flipped doesn't keep it
        q.flipped = Some((true, at(12, 0) + 400 * DAY));
        assert!(!q.on(&z, at(12, 0)));
        q.to = q.from;
        q.flipped = None;
        assert!(!q.on(&z, at(23, 0)) && q.next(&z, at(23, 0)).is_none());
    }

    #[test]
    fn minutes_and_back() {
        assert_eq!(minutes("07:05").map(shown).as_deref(), Some("07:05"));
        for bad in ["24:00", "7", "07:60", "-1:00", "", "a:b"] {
            assert_eq!(minutes(bad), None, "{bad}");
        }
    }
}
