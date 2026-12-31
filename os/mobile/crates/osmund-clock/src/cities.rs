//! The cities the world clock knows: one for each zone in tzdata's own table.

use std::collections::HashMap;
use std::fs;

use serde_json::{json, Value};

use crate::zone::folder;

/// "America/Argentina/Buenos_Aires" is Buenos Aires.
pub fn city(zone: &str) -> String {
    zone.rsplit('/').next().unwrap_or(zone).replace('_', " ")
}

/// Every city: its zone, name, country, and the words it is found by.
pub fn all() -> Vec<Value> {
    let read = |name: &str| fs::read_to_string(folder().join(name)).unwrap_or_default();
    let names = read("iso3166.tab");
    let countries: HashMap<&str, &str> = lines(&names).filter_map(|l| l.split_once('\t')).collect();
    let table = read("zone.tab");
    let mut out: Vec<(String, Value)> = lines(&table)
        .filter_map(|l| {
            let mut parts = l.split('\t');
            let country = countries.get(parts.next()?).copied().unwrap_or("");
            let zone = parts.nth(1)?;
            let part = parts.next().unwrap_or("");
            let name = city(zone);
            // "Britain (UK)" is what tzdata says; people type more than that
            let more = match country {
                "Britain (UK)" => " united kingdom england scotland wales great",
                "United States" => " usa america",
                "United Arab Emirates" => " uae",
                _ => "",
            };
            let find = format!(" {name} {country} {part}{more}").to_lowercase();
            Some((
                name.to_lowercase(),
                json!({"zone": zone, "city": name, "country": country, "find": plain(&find)}),
            ))
        })
        .collect();
    out.push((
        "utc".into(),
        json!({"zone": "UTC", "city": "UTC", "country": "Universal time", "find": " utc universal time gmt"}),
    ));
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out.into_iter().map(|c| c.1).collect()
}

fn lines(text: &str) -> impl Iterator<Item = &str> {
    text.lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
}

/// Letters as a British keyboard has them, so "Reunion" finds Réunion.
fn plain(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            'à'..='å' => 'a',
            'ç' => 'c',
            'è'..='ë' => 'e',
            'ì'..='ï' => 'i',
            'ñ' => 'n',
            'ò'..='ö' | 'ø' => 'o',
            'ù'..='ü' => 'u',
            '(' | ')' | ',' | '-' | '.' | '\'' => ' ',
            c => c,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cities_are_found_by_name_and_country() {
        let all = all();
        assert!(all.len() > 300);
        let found = |word: &str| -> Vec<String> {
            all.iter()
                .filter(|c| c["find"].as_str().unwrap().contains(&format!(" {word}")))
                .map(|c| c["city"].as_str().unwrap().to_string())
                .collect()
        };
        assert_eq!(found("buenos"), ["Buenos Aires"]);
        assert!(found("scotland").contains(&"London".into()));
        assert!(found("japan").contains(&"Tokyo".into()));
        assert!(found("pacific").contains(&"Los Angeles".into()));
        assert!(found("reunion").contains(&"Reunion".into()));
        assert_eq!(found("utc"), ["UTC"]);
    }
}
