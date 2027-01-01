//! Makes `data/emoji` from Unicode's own lists:
//!
//! ```sh
//! cargo run -p osmund-keys --example make-emoji -- emoji-test.txt annotations/en.xml annotations/en_GB.xml > data/emoji
//! ```
//!
//! One line each: the group's number, `t` if it comes in skin tones, the emoji, and its name and words to find it by.

use std::collections::{BTreeMap, HashSet};
use std::fs;

const GROUPS: [&str; 9] = [
    "Smileys & Emotion",
    "People & Body",
    "Animals & Nature",
    "Food & Drink",
    "Travel & Places",
    "Activities",
    "Objects",
    "Symbols",
    "Flags",
];

fn main() {
    let files: Vec<String> = std::env::args()
        .skip(1)
        .map(|p| fs::read_to_string(p).expect("a file"))
        .collect();
    let bare = |s: &str| s.replace('\u{fe0f}', "");
    let mut words: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for line in files[1..].iter().flat_map(|f| f.lines()) {
        let Some((cp, text)) = line
            .trim()
            .strip_prefix("<annotation cp=\"")
            .and_then(|l| l.split_once('"'))
        else {
            continue;
        };
        let text = text
            .split_once('>')
            .map_or("", |t| t.1)
            .trim_end_matches("</annotation>")
            .replace("&amp;", "&");
        let all = words.entry(bare(cp)).or_default();
        all.extend(
            text.split('|')
                .map(|w| w.trim().to_lowercase())
                .filter(|w| w != "\u{2191}\u{2191}\u{2191}"),
        );
    }
    let tones: Vec<char> = ('\u{1f3fb}'..='\u{1f3ff}').collect();
    let toned: HashSet<String> = files[0]
        .lines()
        .filter_map(|l| {
            l.split_once("# ")
                .map(|x| x.1.split(' ').next().unwrap_or("").to_string())
        })
        .filter(|e| e.contains(tones[0]) && !tones[1..].iter().any(|t| e.contains(*t)))
        .map(|e| bare(&e.replace(tones[0], "")))
        .collect();
    let mut group = None;
    for l in files[0].lines() {
        if let Some(g) = l.strip_prefix("# group: ") {
            group = GROUPS.iter().position(|x| *x == g);
        }
        let (Some(g), true, Some((_, about))) =
            (group, l.contains("; fully-qualified"), l.split_once("# "))
        else {
            continue;
        };
        let mut parts = about.splitn(3, ' ');
        let (Some(e), Some(_), Some(name)) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        if tones.iter().any(|t| e.contains(*t)) {
            continue;
        }
        let mut find = vec![name.to_lowercase()];
        for w in words.get(&bare(e)).into_iter().flatten() {
            if !find[0].contains(w.as_str()) && !find.contains(w) {
                find.push(w.clone());
            }
        }
        println!(
            "{g}\t{}\t{e}\t{}",
            if toned.contains(&bare(e)) { "t" } else { "" },
            find.join("|")
        );
    }
}
