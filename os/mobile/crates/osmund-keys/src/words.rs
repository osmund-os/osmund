//! Guessing words: how one ends, what comes next, and what a mistyped one was meant to be. All of it from
//! the lists in `data/` and what this phone's owner typed before.

use crate::learned::Learned;
use crate::swipe::{Drawn, Keys};

/// One word of the list
struct Entry {
    key: &'static str,
    /// How it is written: "london" is "London"
    shown: &'static str,
    /// Ten times the logarithm of how often it occurs. 0: known, but never offered
    common: u8,
}

pub struct Words {
    /// In order of `key`
    all: Vec<Entry>,
    next: Vec<(&'static str, &'static str)>,
    rude: Vec<&'static str>,
}

/// What the strip over the keys shows
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Guess {
    /// The best first
    pub words: Vec<String>,
    /// What a space turns the word into, if it looks mistyped
    pub fix: Option<String>,
}

/// Where each letter sits, in half keys, to tell a slip of the finger from another word
const ROWS: [(&str, i32); 3] = [("qwertyuiop", 0), ("asdfghjkl", 1), ("zxcvbnm", 3)];

fn place(c: u8) -> Option<(i32, i32)> {
    ROWS.iter().zip(0..).find_map(|((keys, shift), row)| {
        Some((keys.bytes().position(|k| k == c)? as i32 * 2 + shift, row))
    })
}

/// What it costs to have typed `typed` for `meant`
fn slip(typed: u8, meant: u8) -> f32 {
    match (place(typed), place(meant)) {
        (Some(a), Some(b)) if (a.0 - b.0).abs() <= 2 && (a.1 - b.1).abs() <= 1 => 0.65,
        _ => 1.15,
    }
}

/// Words are keyed by plain small letters; anything else is not in the list
pub fn key_of(word: &str) -> String {
    word.replace('\u{2019}', "'").to_lowercase()
}

/// `word` with its letters as large as those of `typed`
fn in_case_of(typed: &str, word: &str) -> String {
    let mut letters = typed.chars().filter(|c| c.is_alphabetic());
    let first = letters.next().is_some_and(char::is_uppercase);
    let rest = letters.clone().next().is_some() && letters.all(char::is_uppercase);
    if first && rest {
        word.to_uppercase()
    } else if first {
        capital(word)
    } else {
        word.to_string()
    }
}

/// `word` with a capital first letter
pub fn capital(word: &str) -> String {
    let mut c = word.chars();
    c.next()
        .map_or_else(String::new, |f| f.to_uppercase().chain(c).collect())
}

impl Default for Words {
    fn default() -> Self {
        Self::new()
    }
}

impl Words {
    pub fn new() -> Self {
        let keys = include_str!("../data/en-GB.words");
        // The list is in order of the small letters, so the keys needn't be stored twice where they are the same
        let all = keys
            .lines()
            .filter_map(|l| {
                let (shown, common) = l.split_once('\t')?;
                let key = if shown.bytes().any(|b| b.is_ascii_uppercase()) {
                    &*Box::leak(shown.to_ascii_lowercase().into_boxed_str())
                } else {
                    shown
                };
                Some(Entry {
                    key,
                    shown,
                    common: common.parse().ok()?,
                })
            })
            .collect();
        Self {
            all,
            next: include_str!("../data/en-GB.next")
                .lines()
                .filter_map(|l| l.split_once('\t'))
                .collect(),
            rude: include_str!("../data/not-suggested").lines().collect(),
        }
    }

    fn find(&self, key: &str) -> Option<&Entry> {
        self.all
            .binary_search_by(|e| e.key.cmp(key))
            .ok()
            .map(|i| &self.all[i])
    }

    pub fn knows(&self, key: &str) -> bool {
        self.find(key).is_some()
    }

    fn after(&self, head: &str) -> impl Iterator<Item = &'static str> {
        let at = self.next.binary_search_by(|e| e.0.cmp(head));
        at.ok()
            .map_or("", |i| self.next[i].1)
            .split(' ')
            .filter(|w| !w.is_empty())
    }

    fn offered(&self, key: &str) -> bool {
        self.rude.binary_search(&key).is_err()
    }

    /// `said` is what comes before, the last word last; "^" is the start of a sentence.
    /// `typed` is the word so far, empty between words.
    pub fn guess(&self, said: &[String], typed: &str, mine: &Learned, fixing: bool) -> Guess {
        let one = said.last().map_or("", String::as_str);
        let two = said
            .len()
            .checked_sub(2)
            .map(|i| format!("{} {one}", said[i]));
        let mut best = Best::default();

        // What tends to follow, from the list and from this person
        let mut likely: Vec<(&str, f32)> = Vec::new();
        for (i, w) in two.iter().flat_map(|t| self.after(t)).enumerate() {
            likely.push((w, 9.0 - i as f32));
        }
        for (i, w) in self.after(one).enumerate() {
            match likely.iter_mut().find(|l| l.0 == w) {
                Some(l) => l.1 += 2.0,
                None => likely.push((w, 6.0 - 0.5 * i as f32)),
            }
        }
        for (w, n) in mine.after(one) {
            let more = 5.0 + 4.0 * (1.0 + n as f32).log2();
            match likely.iter_mut().find(|l| l.0 == w) {
                Some(l) => l.1 += more,
                None => likely.push((w, more)),
            }
        }

        let key = key_of(typed);
        if key.is_empty() {
            for (w, score) in likely {
                best.put(self.shown(w, mine), score);
            }
            return Guess {
                words: best.top(3),
                fix: None,
            };
        }

        // Words that begin like this
        let bonus = |w: &str| likely.iter().find(|l| l.0 == w).map_or(0.0, |l| l.1);
        let from = self.all.partition_point(|e| e.key < key.as_str());
        for e in self.all[from..]
            .iter()
            .take_while(|e| e.key.starts_with(&key))
        {
            if e.common == 0 && e.key != key || !self.offered(e.key) {
                continue;
            }
            let more = (e.key.len() - key.len()) as f32;
            let whole = if more == 0.0 { 3.0 } else { 0.0 };
            let known = 2.0 * (1.0 + mine.times(e.key) as f32).log2();
            best.put(
                e.shown,
                f32::from(e.common) / 10.0 + bonus(e.key) + whole + known - 0.25 * more,
            );
        }
        for (w, n) in mine.starting(&key) {
            if !self.knows(w) {
                best.put(
                    mine.shown(w),
                    9.0 + 2.0 * (1.0 + n as f32).log2() + bonus(w),
                );
            }
        }

        let plain = key.bytes().all(|b| b.is_ascii_lowercase() || b == b'\'');
        let mut fix = None;
        if plain && key.len() < 24 {
            let near = self.near(&key);
            for (e, cost) in &near {
                if self.offered(e.key) {
                    best.put(
                        e.shown,
                        f32::from(e.common) / 10.0 + bonus(e.key) - 6.0 * cost - 1.0,
                    );
                }
            }
            if fixing {
                fix = self.fix(typed, &key, mine, &near, &bonus);
            }
        }
        let mut words: Vec<String> = best.top(4);
        if let Some(f) = &fix {
            words.retain(|w| w != f);
            words.insert(0, f.clone());
        }
        let mut words: Vec<String> = words.iter().map(|w| in_case_of(typed, w)).collect();
        words.dedup();
        words.truncate(3);
        Guess {
            words,
            fix: fix.map(|w| in_case_of(typed, &w)).filter(|w| w != typed),
        }
    }

    /// What a finger drew by sliding from letter to letter, the likeliest first
    pub fn swiped(
        &self,
        said: &[String],
        points: &[(f32, f32)],
        keys: &[(char, f32, f32)],
        wide: f32,
        mine: &Learned,
    ) -> Vec<String> {
        let keys = Keys::new(keys, wide);
        let Some(drawn) = Drawn::new(points, wide) else {
            return Vec::new();
        };
        let one = said.last().map_or("", String::as_str);
        let two = said
            .len()
            .checked_sub(2)
            .map(|i| format!("{} {one}", said[i]));
        let likely: Vec<&str> = two
            .iter()
            .flat_map(|t| self.after(t))
            .chain(self.after(one))
            .collect();
        let ends = keys.near(drawn.last, 1.1);
        let starts: Vec<(char, String)> = keys
            .near(drawn.first, 1.1)
            .into_iter()
            .map(|c| (c, c.to_string()))
            .collect();
        let mut best = Best::default();
        for (first, start) in &starts {
            let first = *first;
            let from = self.all.partition_point(|e| e.key < start.as_str());
            let listed = self.all[from..]
                .iter()
                .take_while(|e| e.key.starts_with(first))
                .map(|e| (e.key, e.shown, e.common));
            let own = mine
                .starting(start)
                .filter(|(w, _)| !self.knows(w))
                .map(|(w, n)| (w, mine.shown(w), 80 + n.min(60) as u8));
            for (key, shown, common) in listed.chain(own) {
                if common < 12
                    || !key.ends_with(|c| ends.contains(&c))
                    || key.len() < 2
                    || !self.offered(key)
                {
                    continue;
                }
                let Some(way) = keys.way(key) else { continue };
                let follows = if likely.contains(&key) { 0.18 } else { 0.0 };
                let used = 0.04 * (1.0 + mine.times(key) as f32).log2();
                let score = f32::from(common) / 330.0 + follows + used - drawn.unlike(&way);
                if score > -1.6 {
                    best.put(shown, score);
                }
            }
        }
        best.top(3)
    }

    fn shown<'a>(&self, key: &'a str, mine: &'a Learned) -> &'a str {
        self.find(key).map_or_else(|| mine.shown(key), |e| e.shown)
    }

    /// What `typed` was meant to be, if that is clear enough to change it unasked
    fn fix(
        &self,
        typed: &str,
        key: &str,
        mine: &Learned,
        near: &[(&Entry, f32)],
        bonus: &dyn Fn(&str) -> f32,
    ) -> Option<String> {
        // Capitals inside a word were meant
        if typed.chars().skip(1).any(char::is_uppercase) || mine.kept(key) {
            return None;
        }
        let there = self.find(key);
        // "cant", "im": the same letters without the apostrophe
        let twin = near
            .iter()
            .filter(|(e, _)| e.key.len() == key.len() + 1 && e.key.replace('\'', "") == key);
        if let Some((e, _)) = twin.max_by_key(|(e, _)| e.common) {
            if e.common > 60 && there.is_none_or(|t| t.common < 60 && t.common + 40 < e.common) {
                return Some(e.shown.to_string());
            }
        }
        if let Some(e) = there {
            // "i", "london": right but for the capital
            return (e.shown != key).then(|| e.shown.to_string());
        }
        // One or two letters say too little
        if key.len() < 3 || !self.offered(key) {
            return None;
        }
        let far = match key.len() {
            3 => 0.7,
            4 => 1.0,
            5 => 1.2,
            6 | 7 => 1.4,
            _ => 1.9,
        };
        let score =
            |e: &Entry, cost: f32| f32::from(e.common) / 20.0 + 0.6 * bonus(e.key) - 8.0 * cost;
        near.iter()
            .filter(|(e, cost)| *cost <= far && e.common >= 25 && self.offered(e.key))
            .max_by(|a, b| score(a.0, a.1).total_cmp(&score(b.0, b.1)))
            .filter(|(e, cost)| score(e, *cost) > if key.len() > 5 { -12.0 } else { -1.0 })
            .map(|(e, _)| e.shown.to_string())
    }

    /// How many words from `from` on begin with `start`, found in ever longer steps
    fn skip(&self, from: usize, start: &[u8]) -> usize {
        let rest = &self.all[from..];
        let begins = |e: &Entry| e.key.as_bytes().starts_with(start);
        let mut step = 1;
        while rest.get(step - 1).is_some_and(begins) {
            step *= 2;
        }
        let known = step / 2;
        known + rest[known..rest.len().min(step)].partition_point(begins)
    }

    /// Words at most a couple of slips away. The list is in order, so what neighbours begin with in common is
    /// worked out once, and whole stretches that can't fit are passed over.
    fn near(&self, typed: &str) -> Vec<(&Entry, f32)> {
        const WIDE: usize = 26;
        let t = typed.as_bytes();
        let most: f32 = match t.len() {
            0 | 1 => 0.2,
            2 => 0.7,
            3 | 4 => 1.3,
            _ => 2.0,
        };
        let mut rows = [[0.0f32; WIDE]; WIDE];
        for (i, cost) in rows[0].iter_mut().enumerate() {
            *cost = i as f32 * 0.9;
        }
        let mut out = Vec::new();
        let mut last: &[u8] = &[];
        // Letters of `last` whose row is right
        let mut good = 0usize;
        let mut i = 0;
        while let Some(e) = self.all.get(i) {
            let w = e.key.as_bytes();
            let same = w.iter().zip(last).take_while(|(a, b)| a == b).count();
            last = w;
            good = good.min(same);
            i += 1;
            if w.len() >= WIDE {
                continue;
            }
            let mut dead = false;
            while good < w.len() {
                let (r, c) = (good + 1, w[good]);
                // A letter left out. An apostrophe always is; a doubled one often
                let skip = match c {
                    b'\'' => 0.15,
                    _ if good > 0 && w[good - 1] == c => 0.3,
                    _ => 0.9,
                };
                rows[r][0] = rows[r - 1][0] + skip;
                let mut least = rows[r][0];
                for i in 1..=t.len() {
                    let swap = if t[i - 1] == c {
                        0.0
                    } else {
                        slip(t[i - 1], c) + if r == 1 && i == 1 { 0.3 } else { 0.0 }
                    };
                    let twice = if i > 1 && t[i - 1] == t[i - 2] {
                        0.4
                    } else {
                        0.9
                    };
                    let mut v = (rows[r - 1][i - 1] + swap)
                        .min(rows[r - 1][i] + skip)
                        .min(rows[r][i - 1] + twice);
                    if r > 1 && i > 1 && t[i - 1] == w[good - 1] && t[i - 2] == c && t[i - 1] != c {
                        v = v.min(rows[r - 2][i - 2] + 0.6);
                    }
                    rows[r][i] = v;
                    least = least.min(v);
                }
                good += 1;
                if least > most
                    && rows[r - 1]
                        .iter()
                        .take(t.len() + 1)
                        .copied()
                        .fold(f32::MAX, f32::min)
                        > most - 0.6
                {
                    // Nothing that begins like this can fit: on to the first word that doesn't
                    let start = &w[..good];
                    i += self.skip(i, start);
                    dead = true;
                    break;
                }
            }
            if !dead && e.common > 0 && rows[w.len()][t.len()] <= most && w != t {
                out.push((e, rows[w.len()][t.len()]));
            }
        }
        out
    }
}

/// The few best, each once
#[derive(Default)]
struct Best<'a>(Vec<(&'a str, f32)>);

impl<'a> Best<'a> {
    fn put(&mut self, word: &'a str, score: f32) {
        match self.0.iter_mut().find(|b| b.0 == word) {
            Some(b) => b.1 = b.1.max(score),
            None => self.0.push((word, score)),
        }
        if self.0.len() > 12 {
            self.0.sort_by(|a, b| b.1.total_cmp(&a.1));
            self.0.truncate(6);
        }
    }

    fn top(mut self, n: usize) -> Vec<String> {
        self.0.sort_by(|a, b| b.1.total_cmp(&a.1));
        self.0.truncate(n);
        self.0.into_iter().map(|b| b.0.to_string()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn guess(said: &[&str], typed: &str) -> Guess {
        let said: Vec<String> = said.iter().map(ToString::to_string).collect();
        Words::new().guess(&said, typed, &Learned::default(), true)
    }

    #[test]
    fn the_list_is_in_order() {
        let w = Words::new();
        assert!(w.all.is_sorted_by(|a, b| a.key < b.key));
        assert!(w.next.is_sorted_by(|a, b| a.0 < b.0));
        assert!(w.rude.is_sorted());
    }

    #[test]
    fn slips_are_put_right() {
        for (typed, meant) in [
            ("teh", "the"),
            ("becuase", "because"),
            ("dont", "don't"),
            ("im", "I'm"),
            ("cant", "can't"),
            ("i", "I"),
            ("london", "London"),
            ("tomorow", "tomorrow"),
            ("definately", "definitely"),
            ("recieve", "receive"),
            ("Teh", "The"),
            ("wprld", "world"),
            ("helo", "hello"),
            ("thsi", "this"),
            ("adn", "and"),
            ("yuo", "you"),
            ("seperate", "separate"),
            ("freind", "friend"),
            ("whats", "what's"),
            ("thats", "that's"),
            ("Its", "Its"),
        ] {
            assert_eq!(
                guess(&[], typed).fix.as_deref().unwrap_or(typed),
                meant,
                "{typed}"
            );
        }
    }

    #[test]
    fn words_that_are_right_stay() {
        for w in [
            "the",
            "colour",
            "color",
            "its",
            "ill",
            "well",
            "were",
            "Jordan",
            "NHS",
            "OSmund",
            "kg",
            "hte2",
            "xq",
            "favourite",
            "realise",
        ] {
            assert_eq!(guess(&[], w).fix, None, "{w}");
        }
    }

    #[test]
    fn words_end_and_follow() {
        assert_eq!(guess(&["how", "are"], "").words[0], "you");
        assert!(guess(&["^"], "").words.contains(&"I".to_string()));
        assert!(guess(&["thank"], "y").words[0] == "you");
        assert!(guess(&[], "tomor").words.contains(&"tomorrow".to_string()));
        assert!(guess(&[], "Tomor").words.contains(&"Tomorrow".to_string()));
        assert!(guess(&[], "favour")
            .words
            .iter()
            .any(|w| w.starts_with("favourite")));
        assert!(guess(&[], "fuc")
            .words
            .iter()
            .all(|w| !w.starts_with("fuck")));
    }
}
