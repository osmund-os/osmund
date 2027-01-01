//! Days: dates, months, Easter, and the UK's bank holidays, all by rule. A day is a number, days since 1970,
//! as in osmund-clock.

pub use osmund_clock::zone::{day_of, weekday};

/// The date of a day: year, month, day of the month.
pub fn date(day: i64) -> (i64, i64, i64) {
    let mut y = 1970 + day.div_euclid(366);
    while day_of(y + 1, 1, 1) <= day {
        y += 1;
    }
    while day_of(y, 1, 1) > day {
        y -= 1;
    }
    let mut m = 1;
    while m < 12 && day_of(y, m + 1, 1) <= day {
        m += 1;
    }
    (y, m, day - day_of(y, m, 1) + 1)
}

pub fn month_length(y: i64, m: i64) -> i64 {
    let next = if m == 12 {
        day_of(y + 1, 1, 1)
    } else {
        day_of(y, m + 1, 1)
    };
    next - day_of(y, m, 1)
}

/// Easter Sunday, by the rule in the Calendar (New Style) Act 1750: the Sunday after the full moon, as the Church
/// reckons it, on or after 21 March.
pub fn easter(y: i64) -> i64 {
    let golden = y % 19;
    let century = y / 100;
    // How old the moon is: the Gregorian corrections for leap years left out and for the moon's own drift
    let drift = (8 * century + 13) / 25;
    let mut epact = (19 * golden + century - century / 4 - drift + 15) % 30;
    if epact == 29 || (epact == 28 && golden > 10) {
        epact -= 1;
    }
    let moon = day_of(y, 3, 21) + epact;
    // The Sunday after it, never the same day
    moon + 7 - i64::from(weekday(moon)) % 7
}

/// Where in the UK. Each has bank holidays of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    England,
    Scotland,
    NorthernIreland,
}

impl Part {
    pub fn named(word: &str) -> Option<Self> {
        Some(match word {
            "england" => Self::England,
            "scotland" => Self::Scotland,
            "ni" => Self::NorthernIreland,
            _ => return None,
        })
    }
}

/// The one-off changes that were made by royal proclamation: (what moved, or what was added).
const MOVED: [(i64, &str, (i64, i64)); 3] = [
    (2020, "Early May bank holiday", (5, 8)),
    (2022, "Spring bank holiday", (6, 2)),
    (2012, "Spring bank holiday", (6, 4)),
];
const ADDED: [(i64, i64, i64, &str); 5] = [
    (2011, 4, 29, "Royal wedding"),
    (2012, 6, 5, "Diamond Jubilee"),
    (2022, 6, 3, "Platinum Jubilee"),
    (2022, 9, 19, "State funeral of Queen Elizabeth II"),
    (2023, 5, 8, "Coronation of King Charles III"),
];

/// The bank holidays of a year, in order: the day, and its name. One that falls on a weekend gives the next free
/// weekday instead, as the law has it, and says so.
pub fn bank_holidays(y: i64, part: Part) -> Vec<(i64, String)> {
    let first_monday = |m: i64| {
        let d = day_of(y, m, 1);
        d + (8 - i64::from(weekday(d))) % 7
    };
    let last_monday = |m: i64| {
        let d = day_of(y, m, month_length(y, m));
        d - i64::from(weekday(d)) + 1
    };
    let easter = easter(y);
    let scotland = part == Part::Scotland;
    let mut all: Vec<(i64, String)> = vec![];
    // Days with a date of their own. Two that are next to each other must not both go to the same Monday
    let mut dated = |days: &[(i64, i64, &str)]| {
        let own: Vec<i64> = days.iter().map(|d| day_of(y, d.0, d.1)).collect();
        for (day, (_, _, name)) in own.iter().zip(days) {
            if weekday(*day) < 6 {
                all.push((*day, (*name).into()));
                continue;
            }
            let mut free = day + 1;
            while weekday(free) > 5 || own.contains(&free) || all.iter().any(|a| a.0 == free) {
                free += 1;
            }
            all.push((free, format!("{name} (substitute day)")));
        }
    };
    if scotland {
        dated(&[(1, 1, "New Year’s Day"), (1, 2, "2 January")]);
        dated(&[(11, 30, "St Andrew’s Day")]);
    } else {
        dated(&[(1, 1, "New Year’s Day")]);
    }
    if part == Part::NorthernIreland {
        dated(&[(3, 17, "St Patrick’s Day")]);
        dated(&[(7, 12, "Battle of the Boyne (Orangemen’s Day)")]);
    }
    dated(&[(12, 25, "Christmas Day"), (12, 26, "Boxing Day")]);
    all.push((easter - 2, "Good Friday".into()));
    if !scotland {
        all.push((easter + 1, "Easter Monday".into()));
    }
    for (day, name) in [
        (first_monday(5), "Early May bank holiday"),
        (last_monday(5), "Spring bank holiday"),
        (
            if scotland {
                first_monday(8)
            } else {
                last_monday(8)
            },
            "Summer bank holiday",
        ),
    ] {
        let moved = MOVED.iter().find(|m| (m.0, m.1) == (y, name));
        all.push((
            moved.map_or(day, |m| day_of(y, m.2 .0, m.2 .1)),
            name.into(),
        ));
    }
    for (_, m, d, name) in ADDED.iter().filter(|a| a.0 == y) {
        all.push((day_of(y, *m, *d), (*name).into()));
    }
    all.sort();
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_there_and_back() {
        for d in -40_000..60_000 {
            let (y, m, n) = date(d);
            assert_eq!(day_of(y, m, n), d);
            assert!((1..=12).contains(&m) && n >= 1 && n <= month_length(y, m));
        }
    }

    #[test]
    fn easter_sundays() {
        for (y, m, d) in [
            (1818, 3, 22),
            (1943, 4, 25),
            (1954, 4, 18),
            (1981, 4, 19),
            (2000, 4, 23),
            (2019, 4, 21),
            (2024, 3, 31),
            (2025, 4, 20),
            (2026, 4, 5),
            (2027, 3, 28),
            (2028, 4, 16),
            (2029, 4, 1),
            (2030, 4, 21),
            (2038, 4, 25),
            (2049, 4, 18),
            (2076, 4, 19),
        ] {
            assert_eq!(date(easter(y)), (y, m, d));
        }
        for y in 1800..2300 {
            assert_eq!(weekday(easter(y)), 7);
            assert!((day_of(y, 3, 22)..=day_of(y, 4, 25)).contains(&easter(y)));
        }
    }

    fn is(y: i64, part: Part, days: &[(i64, i64)]) {
        let all: Vec<_> = bank_holidays(y, part)
            .iter()
            .map(|d| (date(d.0).1, date(d.0).2))
            .collect();
        assert_eq!(all, days, "{y} {part:?}");
    }

    /// As gov.uk has them.
    #[test]
    fn england_and_wales() {
        use Part::England as E;
        is(
            2020,
            E,
            &[
                (1, 1),
                (4, 10),
                (4, 13),
                (5, 8),
                (5, 25),
                (8, 31),
                (12, 25),
                (12, 28),
            ],
        );
        is(
            2021,
            E,
            &[
                (1, 1),
                (4, 2),
                (4, 5),
                (5, 3),
                (5, 31),
                (8, 30),
                (12, 27),
                (12, 28),
            ],
        );
        is(
            2022,
            E,
            &[
                (1, 3),
                (4, 15),
                (4, 18),
                (5, 2),
                (6, 2),
                (6, 3),
                (8, 29),
                (9, 19),
                (12, 26),
                (12, 27),
            ],
        );
        is(
            2023,
            E,
            &[
                (1, 2),
                (4, 7),
                (4, 10),
                (5, 1),
                (5, 8),
                (5, 29),
                (8, 28),
                (12, 25),
                (12, 26),
            ],
        );
        is(
            2026,
            E,
            &[
                (1, 1),
                (4, 3),
                (4, 6),
                (5, 4),
                (5, 25),
                (8, 31),
                (12, 25),
                (12, 28),
            ],
        );
        is(
            2027,
            E,
            &[
                (1, 1),
                (3, 26),
                (3, 29),
                (5, 3),
                (5, 31),
                (8, 30),
                (12, 27),
                (12, 28),
            ],
        );
        is(
            2028,
            E,
            &[
                (1, 3),
                (4, 14),
                (4, 17),
                (5, 1),
                (5, 29),
                (8, 28),
                (12, 25),
                (12, 26),
            ],
        );
    }

    #[test]
    fn scotland_and_northern_ireland() {
        use Part::{NorthernIreland as N, Scotland as S};
        is(
            2022,
            S,
            &[
                (1, 3),
                (1, 4),
                (4, 15),
                (5, 2),
                (6, 2),
                (6, 3),
                (8, 1),
                (9, 19),
                (11, 30),
                (12, 26),
                (12, 27),
            ],
        );
        is(
            2026,
            S,
            &[
                (1, 1),
                (1, 2),
                (4, 3),
                (5, 4),
                (5, 25),
                (8, 3),
                (11, 30),
                (12, 25),
                (12, 28),
            ],
        );
        is(
            2027,
            S,
            &[
                (1, 1),
                (1, 4),
                (3, 26),
                (5, 3),
                (5, 31),
                (8, 2),
                (11, 30),
                (12, 27),
                (12, 28),
            ],
        );
        is(
            2026,
            N,
            &[
                (1, 1),
                (3, 17),
                (4, 3),
                (4, 6),
                (5, 4),
                (5, 25),
                (7, 13),
                (8, 31),
                (12, 25),
                (12, 28),
            ],
        );
        is(
            2024,
            N,
            &[
                (1, 1),
                (3, 18),
                (3, 29),
                (4, 1),
                (5, 6),
                (5, 27),
                (7, 12),
                (8, 26),
                (12, 25),
                (12, 26),
            ],
        );
    }

    #[test]
    fn substitutes_say_so() {
        let all = bank_holidays(2027, Part::England);
        assert_eq!(all[6].1, "Christmas Day (substitute day)");
        assert_eq!(all[7].1, "Boxing Day (substitute day)");
    }
}
