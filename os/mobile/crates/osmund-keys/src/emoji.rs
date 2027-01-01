//! The emoji page: every emoji in Unicode's order, found by its name or a word for it.

pub struct Emoji {
    all: Vec<One>,
}

struct One {
    group: usize,
    toned: bool,
    is: &'static str,
    name: &'static str,
}

impl Default for Emoji {
    fn default() -> Self {
        Self::new()
    }
}

impl Emoji {
    pub fn new() -> Self {
        let one = |l: &'static str| {
            let mut p = l.split('\t');
            Some(One {
                group: p.next()?.parse().ok()?,
                toned: p.next()? == "t",
                is: p.next()?,
                name: p.next()?,
            })
        };
        Self {
            all: include_str!("../data/emoji")
                .lines()
                .filter_map(one)
                .collect(),
        }
    }

    /// All of them, and where each group begins
    pub fn list(&self) -> (Vec<&'static str>, Vec<usize>) {
        let mut starts = Vec::new();
        for (i, e) in self.all.iter().enumerate() {
            if e.group == starts.len() {
                starts.push(i);
            }
        }
        (self.all.iter().map(|e| e.is).collect(), starts)
    }

    pub fn known(&self, e: &str) -> bool {
        let plain = without_tone(e);
        self.all
            .iter()
            .any(|x| x.is == e || without_tone(x.is) == plain)
    }

    /// The same one in each skin tone, or nothing where there is only one
    pub fn tones(&self, e: &str) -> Vec<String> {
        let plain = without_tone(e);
        let Some(one) = self
            .all
            .iter()
            .find(|x| x.toned && without_tone(x.is) == plain)
        else {
            return Vec::new();
        };
        let mut out = vec![one.is.to_string()];
        for tone in '\u{1f3fb}'..='\u{1f3ff}' {
            // The tone goes after the first part, in place of the sign that asks for a picture
            let mut c = one.is.chars();
            let first = c.next().unwrap_or_default();
            let rest = c.as_str().trim_start_matches('\u{fe0f}');
            out.push(format!("{first}{tone}{rest}"));
        }
        out
    }

    /// Those with every word asked for, the likeliest first
    pub fn find(&self, asked: &str, most: usize) -> Vec<&'static str> {
        let asked = asked.to_lowercase();
        let words: Vec<&str> = asked.split_whitespace().collect();
        if words.is_empty() {
            return Vec::new();
        }
        let mut found: Vec<(u32, usize)> = Vec::new();
        for (i, e) in self.all.iter().enumerate() {
            let mut score = 0;
            let fits = words.iter().all(|w| {
                let best = e
                    .name
                    .split('|')
                    .enumerate()
                    .flat_map(|(at, phrase)| {
                        phrase
                            .split([' ', '-', ':', ','])
                            .map(move |p| (at, phrase, p))
                    })
                    .filter(|(_, _, p)| p.starts_with(w))
                    .map(|(at, phrase, p)| {
                        u32::from(p != *w) * 4 + u32::from(at > 0) * 2 + u32::from(phrase != *w)
                    })
                    .min();
                score += best.unwrap_or(0);
                best.is_some()
            });
            if fits {
                found.push((score, i));
            }
        }
        found.sort_unstable();
        found.truncate(most);
        found.into_iter().map(|f| self.all[f.1].is).collect()
    }
}

fn without_tone(e: &str) -> String {
    e.chars()
        .filter(|c| !('\u{1f3fb}'..='\u{1f3ff}').contains(c) && *c != '\u{fe0f}')
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn found_by_name_and_by_word() {
        let e = Emoji::new();
        let (all, starts) = e.list();
        assert!(
            all.len() > 1800 && starts.len() == 9,
            "{} {starts:?}",
            all.len()
        );
        assert_eq!(e.find("pizza", 5)[0], "\u{1f355}");
        assert!(e.find("laugh", 8).contains(&"\u{1f602}"));
        assert!(e.find("thumbs up", 3).contains(&"\u{1f44d}"));
        assert_eq!(e.find("united king", 3)[0], "\u{1f1ec}\u{1f1e7}");
        assert!(e.find("heart", 30).contains(&"\u{2764}\u{fe0f}"));
        assert!(e.find("", 5).is_empty() && e.find("qqqq", 5).is_empty());
    }

    #[test]
    fn skin_tones() {
        let e = Emoji::new();
        let t = e.tones("\u{1f44d}");
        assert_eq!((t.len(), t[3].as_str()), (6, "\u{1f44d}\u{1f3fd}"));
        assert_eq!(
            e.tones("\u{1f469}\u{200d}\u{1f4bb}")[5],
            "\u{1f469}\u{1f3ff}\u{200d}\u{1f4bb}"
        );
        assert!(e.tones("\u{1f355}").is_empty());
        assert!(e.known("\u{1f44d}\u{1f3fd}") && !e.known("pizza"));
    }
}
