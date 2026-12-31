//! Phone numbers: one spelling to compare them by, one to dial, one to read.

use crate::{said, Result};

/// Always dialled exactly as typed.
pub const EMERGENCY: [&str; 4] = ["999", "112", "101", "111"];

struct Country {
    id: &'static str,
    code: &'static str,
    /// What is dialled before another country's code
    abroad: &'static str,
    /// What is dialled before a number at home, and dropped from abroad
    trunk: &'static str,
    /// How many digits follow the trunk
    sizes: &'static [usize],
}

const fn country(
    id: &'static str,
    code: &'static str,
    abroad: &'static str,
    trunk: &'static str,
    sizes: &'static [usize],
) -> Country {
    Country {
        id,
        code,
        abroad,
        trunk,
        sizes,
    }
}

static COUNTRIES: [Country; 20] = [
    country("GB", "44", "00", "0", &[10, 9]),
    country("AT", "43", "00", "0", &[10, 11]),
    country("AU", "61", "0011", "0", &[9]),
    country("BE", "32", "00", "0", &[9, 8]),
    country("CA", "1", "011", "1", &[10]),
    country("CH", "41", "00", "0", &[9]),
    country("DE", "49", "00", "0", &[11, 10]),
    country("DK", "45", "00", "", &[8]),
    country("ES", "34", "00", "", &[9]),
    country("FR", "33", "00", "0", &[9]),
    country("IE", "353", "00", "0", &[9]),
    country("IN", "91", "00", "0", &[10]),
    country("IT", "39", "00", "", &[10, 9]),
    country("NL", "31", "00", "0", &[9]),
    country("NO", "47", "00", "", &[8]),
    country("NZ", "64", "00", "0", &[9, 8]),
    country("PL", "48", "00", "", &[9]),
    country("PT", "351", "00", "", &[9]),
    country("SE", "46", "00", "0", &[9]),
    country("US", "1", "011", "1", &[10]),
];

fn find(home: &str) -> &'static Country {
    COUNTRIES
        .iter()
        .find(|c| c.id == home)
        .unwrap_or(&COUNTRIES[0])
}

pub fn known_country(id: &str) -> bool {
    COUNTRIES.iter().any(|c| c.id == id)
}

pub fn countries() -> Vec<&'static str> {
    COUNTRIES.iter().map(|c| c.id).collect()
}

fn has_letters(s: &str) -> bool {
    s.chars().any(char::is_alphabetic)
}

/// One spelling for every way of writing a number: +44 7..., 0044 7... and 07... are the same.
/// Short numbers (999, 101) and senders with a name (HMRC) stay as they are.
pub fn key(raw: &str, home: &str) -> String {
    let raw = raw.trim();
    if has_letters(raw) {
        return raw
            .to_lowercase()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
    }
    let mut plus = raw.starts_with('+');
    // +44 (0)7700...: the 0 is only for callers at home
    let raw = if plus || raw.starts_with("00") {
        raw.replace("(0)", "")
    } else {
        raw.to_string()
    };
    let mut s: String = raw
        .chars()
        .filter(|c| c.is_ascii_digit() || matches!(c, '*' | '#'))
        .collect();
    if s.is_empty() || s.contains(['*', '#']) || (s.len() <= 6 && !plus) {
        return s;
    }
    let c = find(home);
    if !plus {
        if let Some(rest) = s.strip_prefix(c.abroad) {
            s = rest.to_string();
            plus = true;
        }
    }
    if plus {
        // +44 07...: a common slip
        if c.trunk == "0" {
            if let Some(rest) = s.strip_prefix(c.code).and_then(|r| r.strip_prefix('0')) {
                s = format!("{}{rest}", c.code);
            }
        }
        return format!("+{s}");
    }
    if let Some(rest) = s.strip_prefix(c.trunk).filter(|_| !c.trunk.is_empty()) {
        if c.trunk == "0" || c.sizes.contains(&rest.len()) {
            return format!("+{}{rest}", c.code);
        }
    }
    if c.sizes.contains(&s.len()) {
        return format!("+{}{s}", c.code);
    }
    if s.strip_prefix(c.code)
        .is_some_and(|rest| c.sizes.contains(&rest.len()))
    {
        return format!("+{s}");
    }
    s
}

/// As people at home write it: 07700900123.
pub fn home_form(raw: &str, home: &str) -> String {
    let k = key(raw, home);
    let c = find(home);
    match k.strip_prefix('+').and_then(|r| r.strip_prefix(c.code)) {
        Some(rest) if c.trunk == "0" => format!("0{rest}"),
        Some(rest) => rest.to_string(),
        None => k,
    }
}

/// Spaced for reading.
pub fn shown(raw: &str, home: &str) -> String {
    if has_letters(raw) {
        return raw.trim().to_string();
    }
    let n = home_form(raw, home);
    if home != "GB" || !n.starts_with('0') || !n.is_ascii() {
        return n;
    }
    match (n.len(), &n[..2]) {
        (11, "02") => format!("{} {} {}", &n[..3], &n[3..7], &n[7..]),
        (11, "03" | "08" | "09") => format!("{} {} {}", &n[..4], &n[4..7], &n[7..]),
        (10 | 11, _) => format!("{} {}", &n[..5], &n[5..]),
        _ => n,
    }
}

/// What goes to the modem. Emergency and short numbers go exactly as typed.
pub fn dialable(raw: &str, home: &str) -> Result<String> {
    let s = raw.trim();
    let fine = |c: char| c.is_ascii_digit() || c.is_whitespace() || "+*#().-".contains(c);
    if s.len() > 40 || !s.chars().all(fine) || !s.contains(|c: char| c.is_ascii_digit()) {
        return said("That is not a phone number");
    }
    Ok(key(s, home))
}

/// Whether a text can be sent to it.
pub fn textable(key: &str) -> bool {
    let digits = key.strip_prefix('+').unwrap_or(key);
    (3..=15).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    const MO: &str = "+447700900123"; // Ofcom keeps these numbers for drama

    #[test]
    fn every_way_of_writing_a_number_matches() {
        for same in [
            "+44 7700 900123",
            "0044 7700 900123",
            "07700 900123",
            "07700900123",
            "+44 (0)7700 900123",
            "+4407700900123",
            "447700900123",
            "(07700) 900-123",
            "7700900123",
        ] {
            assert_eq!(key(same, "GB"), MO, "{same}");
        }
        assert_ne!(key("+44 7700 900124", "GB"), MO);
        assert_eq!(key("020 7946 0123", "GB"), "+442079460123");
        assert_eq!(key("0800 1111", "GB"), "+448001111");
        assert_eq!(key("HMRC", "GB"), key("hmrc ", "GB"));
    }

    #[test]
    fn short_and_emergency_numbers_stay_as_typed() {
        for n in ["999", "112", "101", "111", "60777", "*#06#"] {
            assert_eq!(key(n, "GB"), n);
            assert_eq!(key(n, "US"), n);
            assert_eq!(dialable(n, "GB").unwrap(), n);
        }
    }

    #[test]
    fn other_countries() {
        let us = "+12025550123";
        assert_eq!(key("+1 202 555 0123", "GB"), us);
        assert_eq!(key("001 202 555 0123", "GB"), us);
        assert_eq!(key("(202) 555-0123", "US"), us);
        assert_eq!(key("1 202 555 0123", "US"), us);
        assert_eq!(key("011 44 7700 900123", "US"), MO);
        assert_eq!(key("06 12 34 56 78", "FR"), "+33612345678");
        assert_eq!(key("612 345 678", "ES"), "+34612345678");
    }

    #[test]
    fn numbers_read_well() {
        assert_eq!(shown(MO, "GB"), "07700 900123");
        assert_eq!(shown("+442079460123", "GB"), "020 7946 0123");
        assert_eq!(shown("+33612345678", "GB"), "+33612345678");
        assert_eq!(shown("999", "GB"), "999");
        assert_eq!(home_form(us(), "US"), "2025550123");
        assert!(dialable("not-a-number!", "GB").is_err() && dialable("+", "GB").is_err());
        assert!(textable("60777") && textable(MO) && !textable("hmrc") && !textable("*100#"));
    }

    fn us() -> &'static str {
        "+1 202 555 0123"
    }
}
