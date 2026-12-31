//! Makes `data/en-GB.words` and `data/en-GB.next` from open word lists and sentences:
//!
//! ```sh
//! cargo run --release -p osmund-keys --example make-words -- SCOWL_DIR eng_sentences.tsv data
//! ```
//!
//! `SCOWL_DIR` holds british-english, british-english-small and american-english. The sentences are only
//! counted: none of them, and no part of one longer than three words, ends up in the files.
//! See data/README.md for where both come from and what they allow.

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::{env, fs, io};

/// Names in the example sentences that hardly anyone types as often
const OVERUSED: [&str; 14] = [
    "tom",
    "tom's",
    "mary",
    "mary's",
    "boston",
    "john",
    "ziri",
    "yanni",
    "sami",
    "layla",
    "algeria",
    "berber",
    "kabyle",
    "esperanto",
];

/// Left out of suggestions by the keyboard, so they needn't be guessed either
const RUDE: &str = include_str!("../data/not-suggested");

fn words_of(line: &str) -> impl Iterator<Item = (bool, String)> + '_ {
    // (starts a sentence, word). An odd token, such as a number, breaks the run: it gives an empty word.
    let mut fresh = true;
    line.split_whitespace().map(move |raw| {
        let end = raw.ends_with(['.', '!', '?']);
        let word = raw
            .replace('\u{2019}', "'")
            .trim_matches(|c: char| !c.is_ascii_alphabetic())
            .to_ascii_lowercase();
        let good = !word.is_empty() && word.bytes().all(|b| b.is_ascii_lowercase() || b == b'\'');
        let out = (fresh, if good { word } else { String::new() });
        fresh = end;
        out
    })
}

fn main() -> io::Result<()> {
    let args: Vec<String> = env::args().skip(1).collect();
    let [lists, sentences, out] = args.as_slice() else {
        eprintln!("make-words SCOWL_DIR SENTENCES.tsv OUT_DIR");
        std::process::exit(2);
    };
    let read = |name: &str| fs::read_to_string(format!("{lists}/{name}"));

    // How a word is written, and whether it is British
    let mut spelt: BTreeMap<String, (String, bool)> = BTreeMap::new();
    let plain = |w: &str| w.len() < 25 && w.bytes().all(|b| b.is_ascii_alphabetic() || b == b'\'');
    let mut add = |text: &str, british: bool, owned: bool| {
        // "dog's" can be made of any word, so the lists' own are left out
        for w in text.lines().filter(|w| {
            plain(w) && (owned || !w.ends_with("'s")) && (w.len() > 1 || ["a", "I"].contains(w))
        }) {
            // Initials and codes would be guessed all the time
            if w.len() > 1 && w.bytes().all(|b| b.is_ascii_uppercase()) && w.len() < 3 {
                continue;
            }
            let e = spelt
                .entry(w.to_ascii_lowercase())
                .or_insert_with(|| (w.to_string(), british));
            // "march" and "March": lower case unless a name is all it is
            if w.bytes().all(|b| b.is_ascii_lowercase() || b == b'\'') {
                e.0 = w.to_string();
            }
        }
    };
    add(&read("british-english")?, true, false);
    add(&read("american-english")?, false, false);
    add("it's\nthat's\nwhat's\nhe's\nshe's\nthere's\nwho's\nwhere's\nhow's\nlet's\nhere's\nemail\nemails\nok\nonline\nwifi\napp\napps\nselfie\ngoogle\nyoutube\nhaha\nlol\nhmm\nhey\nyeah\nyep\nnope\nbye\nthx\npls\nwhen's\nwhy's\nsomeone's\neveryone's\ntoday's\ntomorrow's", true, true);
    let everyday: std::collections::HashSet<String> = read("british-english-small")?
        .lines()
        .map(str::to_ascii_lowercase)
        .collect();

    let text = fs::read_to_string(sentences)?;
    let mut count: HashMap<String, u32> = HashMap::new();
    let mut pairs: HashMap<String, HashMap<String, u32>> = HashMap::new();
    for line in text.lines() {
        let line = line.rsplit('\t').next().unwrap_or("");
        let (mut two, mut one) = (String::new(), String::new());
        for (fresh, w) in words_of(line) {
            if fresh {
                two = String::new();
                one = "^".into();
            }
            let odd = w.is_empty() || !spelt.contains_key(&w) || OVERUSED.contains(&w.as_str());
            if odd {
                (two, one) = (String::new(), String::new());
                continue;
            }
            *count.entry(w.clone()).or_default() += 1;
            if !one.is_empty() {
                *pairs
                    .entry(one.clone())
                    .or_default()
                    .entry(w.clone())
                    .or_default() += 1;
            }
            if !two.is_empty() {
                *pairs
                    .entry(format!("{two} {one}"))
                    .or_default()
                    .entry(w.clone())
                    .or_default() += 1;
            }
            two = std::mem::replace(&mut one, w);
        }
    }

    // How common, from 0 (known, never guessed) to 200: ten times the logarithm of the count
    let mut words = String::new();
    for (key, (word, british)) in &spelt {
        let n = count.get(key).copied().unwrap_or(0) + u32::from(everyday.contains(key));
        let common = if n == 0 {
            0
        } else {
            (f64::from(n).log2() * 10.0) as u32 + 1
        };
        // American spellings are known, so they are left alone, but come after ours
        let common = if *british { common } else { common / 3 };
        let _ = writeln!(words, "{word}\t{common}");
    }
    let mut next = String::new();
    let mut heads: Vec<_> = pairs.into_iter().collect();
    heads.sort_by(|a, b| a.0.cmp(&b.0));
    for (head, after) in heads {
        let two = head.contains(' ');
        let all: u32 = after.values().sum();
        let mut best: Vec<_> = after
            .into_iter()
            .filter(|(w, n)| {
                *n >= if two { 14 } else { 6 } && *n * 60 >= all && !RUDE.lines().any(|r| r == w)
            })
            .collect();
        best.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        best.truncate(if two { 4 } else { 10 });
        if !best.is_empty() {
            let best: Vec<_> = best.into_iter().map(|b| b.0).collect();
            let _ = writeln!(next, "{head}\t{}", best.join(" "));
        }
    }
    fs::write(format!("{out}/en-GB.words"), &words)?;
    fs::write(format!("{out}/en-GB.next"), &next)?;
    println!(
        "{} words, {} bytes; {} beginnings, {} bytes",
        spelt.len(),
        words.len(),
        next.lines().count(),
        next.len()
    );
    Ok(())
}
