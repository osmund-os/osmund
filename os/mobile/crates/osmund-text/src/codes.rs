//! One-time codes and parcel numbers.

use std::ops::Range;

use crate::tokens::stands_alone;

/// Runs of letters and digits, with a hyphen inside allowed: `G-123456`.
fn runs(text: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut from = None;
    for (i, c) in text.char_indices().chain([(text.len(), ' ')]) {
        let inside = c.is_ascii_alphanumeric() || c == '-' && from.is_some();
        match (inside, from) {
            (true, None) => from = Some(i),
            (false, Some(f)) => {
                out.push(f..f + text[f..i].trim_end_matches('-').len());
                from = None;
            }
            _ => {}
        }
    }
    out
}

fn says(lower: &str, words: &[&str]) -> bool {
    words.iter().any(|w| {
        lower
            .match_indices(w)
            .any(|(i, _)| stands_alone(lower, &(i..i + w.len())))
    })
}

pub fn codes(text: &str) -> Vec<Range<usize>> {
    let lower = text.to_ascii_lowercase();
    let secret = says(
        &lower,
        &[
            "code",
            "passcode",
            "otp",
            "pin",
            "verification",
            "one-time",
            "2fa",
            "security code",
            "log in",
            "sign in",
        ],
    );
    let parcel = says(
        &lower,
        &[
            "parcel",
            "tracking",
            "track",
            "delivery",
            "delivered",
            "order",
            "reference",
            "ref",
            "booking",
            "consignment",
        ],
    );
    let mut out = Vec::new();
    for at in runs(text) {
        let t = &text[at.clone()];
        if !stands_alone(text, &at)
            || text[..at.start].ends_with(['£', '$', '€', '.', '/', '+', '@'])
            || text[at.end..].starts_with(['/', '@', '%'])
        {
            continue;
        }
        let digits = t.bytes().filter(u8::is_ascii_digit).count();
        let letters = t.bytes().filter(u8::is_ascii_alphabetic).count();
        let upper = !t.bytes().any(|c| c.is_ascii_lowercase());
        let plain = digits + letters == t.len();
        let one_time = secret
            && upper
            && (letters == 0 && plain && (4..=8).contains(&digits)
                || letters == 1 && t.as_bytes().get(1) == Some(&b'-') && (4..=8).contains(&digits)
                || letters > 0 && plain && digits > 0 && (5..=8).contains(&t.len())
                || letters == 0 && t.len() == 7 && t.as_bytes()[3] == b'-');
        // Royal Mail and other post offices, UPS, and any long one where a parcel is spoken of
        let post = plain
            && t.len() == 13
            && upper
            && t.as_bytes()[..2].iter().all(u8::is_ascii_alphabetic)
            && t.as_bytes()[11..].iter().all(u8::is_ascii_alphabetic)
            && digits == 9;
        let ups = plain && t.len() == 18 && t.starts_with("1Z");
        let long = parcel && upper && digits >= 5 && (8..=24).contains(&t.len());
        if one_time || post || ups || long {
            out.push(at);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds() {
        let f = |t: &str| {
            codes(t)
                .into_iter()
                .map(|c| t[c].to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(f("Your code is 482913. Don't share it."), ["482913"]);
        assert_eq!(f("G-123456 is your Google verification code"), ["G-123456"]);
        assert_eq!(f("123-456 is your code"), ["123-456"]);
        assert_eq!(
            f("Royal Mail: AB123456789GB is on its way"),
            ["AB123456789GB"]
        );
        assert_eq!(
            f("Track your parcel 15501234567890 today"),
            ["15501234567890"]
        );
        assert_eq!(f("UPS 1Z999AA10123456784"), ["1Z999AA10123456784"]);
        for no in [
            "See you in 2027",
            "It is 482913",
            "the code costs £4500",
            "Encode 4",
            "my pin is a badge",
            "order 12",
        ] {
            assert!(f(no).is_empty(), "{no}: {:?}", f(no));
        }
    }
}
