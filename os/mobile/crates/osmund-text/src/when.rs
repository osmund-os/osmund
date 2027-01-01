//! Times of day and lengths of time.

use std::ops::Range;

use crate::tokens::{stands_alone, tokens, Kind, Token};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum When {
    /// A time of day. `dated` when another day than today or tomorrow is named beside it, which an alarm can't have
    Time { hour: u32, minute: u32, dated: bool },
    /// A length of time, in seconds
    Length(u32),
}

const DAYS: &[&str] = &[
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
    "mon",
    "tue",
    "tues",
    "wed",
    "thu",
    "thurs",
    "fri",
    "sat",
    "sun",
];
const MONTHS: &[&str] = &[
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
    "jan",
    "feb",
    "mar",
    "apr",
    "jun",
    "jul",
    "aug",
    "sep",
    "sept",
    "oct",
    "nov",
    "dec",
];

fn one_of(t: &Token, words: &[&str]) -> bool {
    words.iter().any(|w| t.is(w))
}

fn unit(t: &Token) -> Option<u32> {
    if one_of(t, &["hour", "hours", "hr", "hrs"]) {
        Some(3600)
    } else if one_of(t, &["minute", "minutes", "min", "mins"]) {
        Some(60)
    } else if one_of(t, &["second", "seconds", "sec", "secs"]) {
        Some(1)
    } else {
        None
    }
}

/// The next token that isn't a space.
fn next<'a>(t: &'a [Token<'a>], mut i: usize) -> Option<(usize, &'a Token<'a>)> {
    while t
        .get(i)
        .is_some_and(|x| x.kind == Kind::Space && !x.text.contains('\n'))
    {
        i += 1;
    }
    t.get(i).map(|x| (i, x))
}

/// Some other day named close by: a weekday, a month, or a date in numbers.
fn dated(t: &[Token], at: usize) -> bool {
    let near = &t[at.saturating_sub(10)..(at + 12).min(t.len())];
    near.iter()
        .any(|x| one_of(x, DAYS) || x.capital() && one_of(x, MONTHS))
        || near.windows(5).any(|w| {
            w[0].kind == Kind::Digits
                && w[2].kind == Kind::Digits
                && w[4].kind == Kind::Digits
                && matches!(w[1].text, "/" | "-" | ".")
                && w[1].text == w[3].text
        })
}

pub fn whens(text: &str) -> Vec<(Range<usize>, When)> {
    let t = tokens(text);
    let mut out: Vec<(Range<usize>, When)> = Vec::new();
    let mut i = 0;
    while i < t.len() {
        if let Some((to, w)) = length(&t, i).or_else(|| time(text, &t, i)) {
            let at = t[i].at.start..t[to].at.end;
            if stands_alone(text, &at) {
                out.push((at, w));
                i = to + 1;
                continue;
            }
        }
        i += 1;
    }
    out
}

/// "1 hour 20 minutes", "1 hour and 20 minutes", "90 secs"
fn length(t: &[Token], from: usize) -> Option<(usize, When)> {
    let (mut i, mut sum, mut last, mut smallest) = (from, 0_u32, None, u32::MAX);
    if from > 0 && matches!(t[from - 1].text, "." | "," | "-" | "/" | ":" | "£") {
        return None;
    }
    while let Some(n) = t.get(i).and_then(Token::number) {
        let (u_at, u) = next(t, i + 1)?;
        let Some(s) = unit(u).filter(|s| *s < smallest) else {
            break;
        };
        sum = sum.checked_add(n.checked_mul(s)?)?;
        smallest = s;
        last = Some(u_at);
        let Some((mut k, x)) = next(t, u_at + 1) else {
            break;
        };
        if x.is("and") || x.text == "," {
            k = next(t, k + 1).map_or(k, |n| n.0);
        }
        i = k;
    }
    let last = last?;
    // As long as a timer can be
    (sum > 0 && sum < 100 * 3600).then_some((last, When::Length(sum)))
}

/// "7pm", "7.30 pm", "19:45", "noon"
fn time(text: &str, t: &[Token], i: usize) -> Option<(usize, When)> {
    let when = |to: usize, hour, minute| {
        Some((
            to,
            When::Time {
                hour,
                minute,
                dated: dated(t, i),
            },
        ))
    };
    if t[i].is("noon") || t[i].is("midday") {
        return when(i, 12, 0);
    }
    if t[i].is("midnight") {
        return when(i, 0, 0);
    }
    let hour = t[i].number().filter(|h| *h < 24 && t[i].text.len() < 3)?;
    if i > 0
        && matches!(
            t[i - 1].text,
            "." | ":" | "/" | "-" | "£" | "$" | "€" | "," | "+" | "#"
        )
        && !(t[i - 1].text == "," || t[i - 1].text == "-")
    {
        return None;
    }
    let (mut to, mut minute, mut sign) = (i, 0, "");
    if let (Some(s), Some(m)) = (t.get(i + 1), t.get(i + 2)) {
        if matches!(s.text, ":" | ".") && m.text.len() == 2 && m.number().is_some_and(|m| m < 60) {
            // 1:02:03 is a length and 10.30.12.1 is no time at all
            if t.get(i + 3).is_some_and(|x| matches!(x.text, ":" | "."))
                && t.get(i + 4).is_some_and(|x| x.kind == Kind::Digits)
            {
                return None;
            }
            (to, minute, sign) = (i + 2, m.number()?, s.text);
        }
    }
    // pm, p.m.
    if let Some((k, x)) = next(t, to + 1) {
        let half = if x.is("am") || x.is("a") {
            Some(0)
        } else if x.is("pm") || x.is("p") {
            Some(12)
        } else {
            None
        };
        if let Some(half) = half {
            let dots = x.text.len() == 1;
            let end = if dots { k + 2 } else { k };
            let whole = !dots
                || t.get(k + 1).is_some_and(|d| d.text == ".")
                    && t.get(k + 2).is_some_and(|m| m.is("m"));
            if whole && (1..=12).contains(&hour) {
                return when(end, hour % 12 + half, minute);
            }
        }
    }
    let said = text[..t[i].at.start].trim_end().to_ascii_lowercase();
    let at = said.ends_with(" at")
        || said == "at"
        || said.ends_with(" by")
        || said.ends_with(" until")
        || said.ends_with(" from");
    // 7.30 could be anything, so "at" has to say it is a time
    if sign == ":" || sign == "." && at {
        return when(to, hour, minute);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(t: &str) -> Option<When> {
        let w = whens(t);
        assert!(w.len() < 2, "{t}: {w:?}");
        w.first().map(|w| w.1)
    }
    fn at(hour: u32, minute: u32) -> Option<When> {
        Some(When::Time {
            hour,
            minute,
            dated: false,
        })
    }

    #[test]
    fn times() {
        for (t, w) in [
            ("Dinner at 7pm?", at(19, 0)),
            ("at 7.30", at(7, 30)),
            ("7.30 pm", at(19, 30)),
            ("19:45", at(19, 45)),
            ("12am", at(0, 0)),
            ("12 p.m.", at(12, 0)),
            ("tomorrow at noon", at(12, 0)),
            ("8:05 a.m. sharp", at(8, 5)),
            ("It cost 7.30", None),
            ("£7.30", None),
            ("25:00", None),
            ("10:61", None),
            ("13pm", None),
            ("v1.10.30", None),
            ("1:02:03", None),
            ("7 apples", None),
            ("7 am", at(7, 0)),
        ] {
            assert_eq!(one(t), w, "{t}");
        }
        for t in [
            "Friday at 7pm",
            "7pm on 3 January",
            "03/01/2027 at 19:00",
            "2027-01-03 19:00",
        ] {
            assert!(
                matches!(
                    whens(t).last(),
                    Some((
                        _,
                        When::Time {
                            hour: 19,
                            dated: true,
                            ..
                        }
                    ))
                ),
                "{t}: {:?}",
                whens(t)
            );
        }
    }

    #[test]
    fn lengths() {
        for (t, s) in [
            ("bake for 25 minutes", 1500),
            ("1 hour and 20 minutes", 4800),
            ("1 hr 5 mins 3 secs", 3903),
            ("90 seconds.", 90),
            ("2 hours, 5 minutes", 7500),
        ] {
            assert_eq!(one(t), Some(When::Length(s)), "{t}");
        }
        for t in ["0 minutes", "1.5 hours", "200 hours", "4 minutiae"] {
            assert_eq!(one(t), None, "{t}");
        }
    }
}
