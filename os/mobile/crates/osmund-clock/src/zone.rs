//! Local time anywhere: reads the system's time zone files (TZif, RFC 9636) and the rule each ends with.
//! Times are seconds since 1970; an offset is how far local time is ahead of UTC.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

pub const DAY: i64 = 86_400;

/// When summer time starts or ends each year.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum When {
    /// `Mm.w.d`: a weekday of a week of a month; week 5 is the last
    Month(i64, i64, i64),
    /// `Jn`: a day of the year that never counts 29 February
    Plain(i64),
    /// `n`: a day of the year from 0 that does
    Leap(i64),
}

/// The day, and the seconds into it.
type Turn = (When, i64);

#[derive(Clone, Debug, PartialEq, Eq)]
struct Rule {
    winter: i64,
    /// Offset, start and end in summer. Start and end are in local time as the clock then stood.
    summer: Option<(i64, Turn, Turn)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Zone {
    pub name: String,
    first: i64,
    /// (from, offset), oldest first
    steps: Vec<(i64, i64)>,
    rule: Option<Rule>,
}

pub fn folder() -> PathBuf {
    env::var_os("OSMUND_ZONEINFO").map_or_else(|| "/usr/share/zoneinfo".into(), PathBuf::from)
}

/// The name of the zone this phone is set to.
pub fn local_name() -> String {
    let link =
        env::var_os("OSMUND_LOCALTIME").map_or_else(|| "/etc/localtime".into(), PathBuf::from);
    let target = fs::read_link(link).unwrap_or_default();
    let target = target.to_string_lossy();
    target
        .split_once("zoneinfo/")
        .map_or_else(|| "UTC".into(), |(_, name)| name.to_string())
}

impl Zone {
    pub fn utc() -> Self {
        Self {
            name: "UTC".into(),
            first: 0,
            steps: vec![],
            rule: None,
        }
    }

    /// A zone by name. A name that is no zone gives nothing, and can't reach outside the folder.
    pub fn load(name: &str) -> Option<Self> {
        let fine = |p: &str| {
            !p.is_empty()
                && p != ".."
                && p.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_+-".contains(&b))
        };
        if !name.split('/').all(fine) {
            return None;
        }
        let bytes = fs::read(folder().join(Path::new(name))).ok()?;
        Self::read(name, &bytes)
    }

    fn read(name: &str, bytes: &[u8]) -> Option<Self> {
        let head = |at: usize| -> Option<[usize; 6]> {
            let h = bytes.get(at..at + 44)?;
            if &h[..4] != b"TZif" {
                return None;
            }
            let mut n = [0; 6];
            for (i, c) in h[20..44].as_chunks::<4>().0.iter().enumerate() {
                n[i] = u32::from_be_bytes(*c) as usize;
            }
            Some(n)
        };
        let size = |n: &[usize; 6], wide: usize| {
            n[3] * (wide + 1) + n[4] * 6 + n[5] + n[2] * (wide + 4) + n[1] + n[0]
        };
        // The first half has 32-bit times and is there for old readers
        let old = head(0)?;
        if *bytes.get(4)? < b'2' {
            return None;
        }
        let at = 44 + size(&old, 4);
        let n = head(at)?;
        let (times, types) = (n[3], n[4]);
        let body = bytes.get(at + 44..at + 44 + size(&n, 8))?;
        let kinds = body.get(times * 9..times * 9 + types * 6)?;
        let offset = |i: usize| -> Option<i64> {
            let b = kinds.get(i * 6..i * 6 + 4)?;
            Some(i64::from(i32::from_be_bytes(b.try_into().ok()?)))
        };
        let mut steps = Vec::with_capacity(times);
        for i in 0..times {
            let from = i64::from_be_bytes(body.get(i * 8..i * 8 + 8)?.try_into().ok()?);
            steps.push((from, offset(usize::from(body[times * 8 + i]))?));
        }
        let tail = bytes.get(at + 44 + size(&n, 8)..)?;
        let tail = std::str::from_utf8(tail).ok()?.trim_matches('\n');
        Some(Self {
            name: name.into(),
            first: offset(0)?,
            steps,
            rule: rule(tail),
        })
    }

    pub fn offset(&self, at: i64) -> i64 {
        let i = self.steps.partition_point(|s| s.0 <= at);
        if i == self.steps.len() {
            if let Some(r) = &self.rule {
                return r.offset(at);
            }
        }
        if i == 0 {
            self.first
        } else {
            self.steps[i - 1].1
        }
    }

    /// The moment a local clock shows `local` (seconds since 1970, as if it were UTC). A time that comes
    /// twice is the first of them. One that the clocks skip is as long after midnight as it always is, so
    /// 01:30 on the night summer time starts is 02:30.
    pub fn at_local(&self, local: i64) -> i64 {
        let before = self.offset(local - DAY);
        let after = self.offset(local + DAY);
        for o in [before, after] {
            if self.offset(local - o) == o {
                return local - o;
            }
        }
        local - before
    }

    /// The next time the offset changes, within about a year.
    pub fn next_change(&self, now: i64) -> Option<i64> {
        let was = self.offset(now);
        let (mut a, mut b) = (now, now);
        for _ in 0..56 {
            b += 7 * DAY;
            if self.offset(b) != was {
                while b - a > 1 {
                    let m = a + (b - a) / 2;
                    if self.offset(m) == was {
                        a = m;
                    } else {
                        b = m;
                    }
                }
                return Some(b);
            }
            a = b;
        }
        None
    }

    /// The day (days since 1970) and the seconds into it, on a local clock.
    pub fn local(&self, at: i64) -> (i64, i64) {
        let l = at + self.offset(at);
        (l.div_euclid(DAY), l.rem_euclid(DAY))
    }

    /// "07:05" on a local clock.
    pub fn clock(&self, at: i64) -> String {
        let s = self.local(at).1;
        format!("{:02}:{:02}", s / 3600, s / 60 % 60)
    }
}

/// 1 is Monday, 7 is Sunday.
pub fn weekday(day: i64) -> u8 {
    u8::try_from((day + 3).rem_euclid(7) + 1).unwrap_or(1)
}

/// Days from 1970 to a date.
pub fn day_of(year: i64, month: i64, day: i64) -> i64 {
    // Years that start in March, so that the leap day is the last one
    let y = if month > 2 { year } else { year - 1 };
    let m = (month + 9) % 12;
    365 * y + y.div_euclid(4) - y.div_euclid(100) + y.div_euclid(400) + (153 * m + 2) / 5 + day
        - 1
        - 719_468
}

fn year_of(day: i64) -> i64 {
    let mut y = 1970 + day.div_euclid(366);
    while day_of(y + 1, 1, 1) <= day {
        y += 1;
    }
    y
}

impl When {
    fn day(self, year: i64) -> i64 {
        let leap = day_of(year, 3, 1) - day_of(year, 2, 28) == 2;
        match self {
            Self::Leap(n) => day_of(year, 1, 1) + n,
            Self::Plain(n) => day_of(year, 1, 1) + n - 1 + i64::from(leap && n >= 60),
            Self::Month(m, week, d) => {
                let first = day_of(year, m, 1);
                let next = if m == 12 {
                    day_of(year + 1, 1, 1)
                } else {
                    day_of(year, m + 1, 1)
                };
                // 0 is Sunday in these rules
                let on = first + (d - i64::from(weekday(first) % 7)).rem_euclid(7);
                let mut at = on + (week - 1) * 7;
                while at >= next {
                    at -= 7;
                }
                at
            }
        }
    }
}

impl Rule {
    fn offset(&self, at: i64) -> i64 {
        let Some((summer, start, end)) = self.summer else {
            return self.winter;
        };
        let year = year_of((at + self.winter).div_euclid(DAY));
        let on = start.0.day(year) * DAY + start.1 - self.winter;
        let off = end.0.day(year) * DAY + end.1 - summer;
        let warm = if on < off {
            at >= on && at < off
        } else {
            at >= on || at < off
        };
        if warm {
            summer
        } else {
            self.winter
        }
    }
}

/// Reads "GMT0BST,M3.5.0/1,M10.5.0".
fn rule(text: &str) -> Option<Rule> {
    let mut p = Reader(text.as_bytes());
    p.name()?;
    let winter = -p.time()?;
    if p.0.is_empty() {
        return Some(Rule {
            winter,
            summer: None,
        });
    }
    p.name()?;
    let summer = if p.0.first() == Some(&b',') {
        winter + 3600
    } else {
        -p.time()?
    };
    let start = p.when()?;
    let end = p.when()?;
    Some(Rule {
        winter,
        summer: Some((summer, start, end)),
    })
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn take(&mut self, b: u8) -> Option<()> {
        let yes = self.0.first() == Some(&b);
        if yes {
            self.0 = &self.0[1..];
        }
        yes.then_some(())
    }
    fn name(&mut self) -> Option<()> {
        let n = if self.0.first() == Some(&b'<') {
            self.0.iter().position(|b| *b == b'>')? + 1
        } else {
            self.0
                .iter()
                .take_while(|b| b.is_ascii_alphabetic())
                .count()
        };
        self.0 = &self.0[n..];
        (n > 0).then_some(())
    }
    fn number(&mut self) -> Option<i64> {
        let n = self.0.iter().take_while(|b| b.is_ascii_digit()).count();
        let v = std::str::from_utf8(&self.0[..n]).ok()?.parse().ok()?;
        self.0 = &self.0[n..];
        Some(v)
    }
    /// `[+-]hh[:mm[:ss]]` in seconds
    fn time(&mut self) -> Option<i64> {
        let sign = if self.take(b'-').is_some() { -1 } else { 1 };
        let _ = self.take(b'+');
        let mut s = self.number()? * 3600;
        for unit in [60, 1] {
            if self.take(b':').is_some() {
                s += self.number()? * unit;
            }
        }
        Some(sign * s)
    }
    fn when(&mut self) -> Option<Turn> {
        self.take(b',')?;
        let day = if self.take(b'M').is_some() {
            let m = self.number()?;
            self.take(b'.')?;
            let w = self.number()?;
            self.take(b'.')?;
            let d = self.number()?;
            if !(1..=12).contains(&m) || !(1..=5).contains(&w) || d > 6 {
                return None;
            }
            When::Month(m, w, d)
        } else if self.take(b'J').is_some() {
            When::Plain(self.number()?)
        } else {
            When::Leap(self.number()?)
        };
        let at = if self.take(b'/').is_some() {
            self.time()?
        } else {
            2 * 3600
        };
        Some((day, at))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utc(y: i64, mo: i64, d: i64, h: i64, mi: i64) -> i64 {
        day_of(y, mo, d) * DAY + h * 3600 + mi * 60
    }

    #[test]
    fn days_and_weekdays() {
        assert_eq!(day_of(1970, 1, 1), 0);
        assert_eq!(day_of(2000, 3, 1), 11_017);
        assert_eq!(weekday(0), 4); // a Thursday
        assert_eq!(weekday(day_of(2026, 12, 31)), 4);
        assert_eq!(weekday(day_of(2027, 1, 3)), 7);
        for d in [-800, -1, 0, 364, 365, 20_000] {
            let y = year_of(d);
            assert!(day_of(y, 1, 1) <= d && d < day_of(y + 1, 1, 1));
        }
    }

    #[test]
    fn british_summer_time() {
        let z = Zone::load("Europe/London").unwrap();
        // 28 March and 31 October 2027, at 01:00 UTC
        for (at, was, is) in [
            (utc(2027, 3, 28, 1, 0), 0, 3600),
            (utc(2027, 10, 31, 1, 0), 3600, 0),
        ] {
            assert_eq!((z.offset(at - 1), z.offset(at)), (was, is));
            assert_eq!(z.next_change(at - 40 * DAY), Some(at));
        }
        // Skipped, then said twice
        assert_eq!(z.at_local(utc(2027, 3, 28, 1, 30)), utc(2027, 3, 28, 1, 30));
        assert_eq!(
            z.at_local(utc(2027, 10, 31, 1, 30)),
            utc(2027, 10, 31, 0, 30)
        );
        assert_eq!(z.at_local(utc(2027, 7, 1, 7, 0)), utc(2027, 7, 1, 6, 0));
        // From the table, long before the rule
        assert_eq!(z.offset(utc(1941, 7, 1, 0, 0)), 7200);
    }

    #[test]
    fn other_places() {
        let off = |n: &str, at| Zone::load(n).unwrap().offset(at);
        let (jan, jul) = (utc(2027, 1, 10, 12, 0), utc(2027, 7, 10, 12, 0));
        assert_eq!(
            (off("Asia/Kolkata", jan), off("Asia/Kolkata", jul)),
            (19_800, 19_800)
        );
        assert_eq!(
            (off("America/New_York", jan), off("America/New_York", jul)),
            (-18_000, -14_400)
        );
        // Summer over the new year, in the south
        assert_eq!(
            (off("Pacific/Auckland", jan), off("Pacific/Auckland", jul)),
            (46_800, 43_200)
        );
        assert_eq!(
            (off("Europe/Dublin", jan), off("Europe/Dublin", jul)),
            (0, 3600)
        );
        assert_eq!(
            (off("America/Nuuk", jan), off("America/Nuuk", jul)),
            (-7200, -3600)
        );
        assert_eq!(off("UTC", jan), 0);
    }

    #[test]
    fn names_stay_in_the_folder() {
        for bad in [
            "",
            "../passwd",
            "/etc/passwd",
            "Europe//London",
            "Europe/Nowhere",
            "zone.tab",
            "Europe",
        ] {
            assert_eq!(Zone::load(bad), None, "{bad}");
        }
    }
}
