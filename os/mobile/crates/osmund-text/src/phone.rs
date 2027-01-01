//! Phone numbers: the UK's ways of writing them, and others that start with +.

use std::ops::Range;

use crate::tokens::{after, before};

/// How many digits a UK number has after its 0, by how it starts.
fn uk(d: &str) -> bool {
    match d.as_bytes().first() {
        // A few places still have one digit fewer
        Some(b'1') => d.len() == 10 || d.len() == 9,
        Some(b'2' | b'3' | b'5' | b'7' | b'9') => d.len() == 10,
        Some(b'8') => d.len() == 10 || d.len() == 9 || d == "8001111",
        _ => false,
    }
}

/// The number as a phone dials it, or nothing if it isn't one.
fn dials(written: &str) -> Option<String> {
    let plus = written.trim_start_matches('(').starts_with('+');
    let digits: String = written.chars().filter(char::is_ascii_digit).collect();
    let abroad = if plus {
        Some(digits.as_str())
    } else {
        digits.strip_prefix("00")
    };
    if let Some(d) = abroad {
        if let Some(n) = d.strip_prefix("44") {
            // +44 (0)20 7946 0000
            let n = n.strip_prefix('0').unwrap_or(n);
            return uk(n).then(|| format!("+44{n}"));
        }
        return ((8..=15).contains(&d.len()) && !d.starts_with('0')).then(|| format!("+{d}"));
    }
    digits
        .strip_prefix('0')
        .filter(|n| uk(n))
        .map(|_| digits.clone())
}

pub fn numbers(text: &str) -> Vec<(Range<usize>, String)> {
    let mut out: Vec<(Range<usize>, String)> = Vec::new();
    let b = text.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if !matches!(b[i], b'+' | b'0' | b'(')
            || before(text, i).is_some_and(|c| {
                c.is_alphanumeric()
                    || matches!(c, '.' | '£' | '$' | '€' | '-' | '/' | '+' | '_' | '#' | '=')
            })
        {
            i += 1;
            continue;
        }
        // As far as it could go, then back to where it is a number
        let mut stops = Vec::new();
        let mut j = i;
        while j < b.len() {
            match b[j] {
                b'0'..=b'9' => {
                    j += 1;
                    if !b.get(j).is_some_and(u8::is_ascii_digit) {
                        stops.push(j);
                    }
                    continue;
                }
                b'+' if j == i || b[i] == b'(' && j == i + 1 => {}
                b'(' | b')' | b' ' | b'-' | b'.' => {
                    // Two signs may follow each other, as in ") "
                    let so_far = &b[i..j];
                    if so_far.len() > 1
                        && so_far[so_far.len() - 2..]
                            .iter()
                            .all(|c| !c.is_ascii_digit() && *c != b'+')
                    {
                        break;
                    }
                }
                _ => break,
            }
            j += 1;
        }
        let hit = stops.iter().rev().find_map(|to| {
            let next = after(text, *to);
            let more = next
                .is_some_and(|c| c.is_alphanumeric() || matches!(c, '/' | '%' | '_' | ':'))
                || matches!(next, Some('.' | '-' | ','))
                    && b.get(to + 1).is_some_and(u8::is_ascii_digit);
            (!more)
                .then(|| dials(&text[i..*to]).map(|n| (*to, n)))
                .flatten()
        });
        if let Some((to, n)) = hit {
            // Without a bracket that opens and never closes
            let from = if b[i] == b'(' && !text[i..to].contains(')') {
                i + 1
            } else {
                i
            };
            out.push((from..to, n));
            i = to;
        } else {
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uk_ways() {
        for (t, n) in [
            ("Ring 07700 900123 now", "07700900123"),
            ("(020) 7946 0958", "02079460958"),
            ("+44 (0)20 7946 0958.", "+442079460958"),
            ("+44 7700 900 123", "+447700900123"),
            ("0044 161 496 0000", "+441614960000"),
            ("0161-496-0000", "01614960000"),
            ("0800 1111", "08001111"),
            ("(call 0345 600 9006)", "03456009006"),
            ("016977 3123", "0169773123"),
            ("01204 58 58 58, ask for Jo", "01204585858"),
            ("+1 415 555 2671", "+14155552671"),
            ("(+33 1 42 68 53 00)", "+33142685300"),
        ] {
            let f = numbers(t);
            assert_eq!(f.len(), 1, "{t}: {f:?}");
            assert_eq!(f[0].1, n, "{t}");
        }
        let two = numbers("07700 900123 or 07700 900456");
        assert_eq!(
            two.iter().map(|n| n.1.as_str()).collect::<Vec<_>>(),
            ["07700900123", "07700900456"]
        );
        assert_eq!(
            &"(call 0345 600 9006)"[numbers("(call 0345 600 9006)")[0].0.clone()],
            "0345 600 9006"
        );
    }

    #[test]
    fn not_numbers() {
        for t in [
            "01/02/2027",
            "2027-01-02 10:30",
            "12-34-56",
            "4929 1234 5678 9012",
            "£07700900123",
            "0.5",
            "00",
            "order 0770090",
            "077009001234567",
            "x07700900123",
            "0123 456",
            "07700 900123456",
            "10:07700",
        ] {
            assert!(numbers(t).is_empty(), "{t}: {:?}", numbers(t));
        }
    }
}
