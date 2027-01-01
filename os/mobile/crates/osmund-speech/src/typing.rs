//! Voice typing: spoken punctuation, and how one piece of speech follows another in a box.

/// What is said, and what is typed for it
const MARKS: [(&[&str], &str); 20] = [
    (&["full", "stop"], "."),
    (&["comma"], ","),
    (&["question", "mark"], "?"),
    (&["exclamation", "mark"], "!"),
    (&["exclamation", "point"], "!"),
    (&["colon"], ":"),
    (&["semicolon"], ";"),
    (&["semi", "colon"], ";"),
    (&["new", "line"], "\n"),
    (&["newline"], "\n"),
    (&["new", "paragraph"], "\n\n"),
    (&["open", "bracket"], "("),
    (&["open", "brackets"], "("),
    (&["close", "bracket"], ")"),
    (&["close", "brackets"], ")"),
    (&["open", "quotes"], "\u{201c}"),
    (&["open", "quote"], "\u{201c}"),
    (&["close", "quotes"], "\u{201d}"),
    (&["close", "quote"], "\u{201d}"),
    (&["hyphen"], "-"),
];

/// After these someone is talking about the thing: "came to a full stop", "the new line"
const ABOUT: [&str; 22] = [
    "a", "an", "the", "this", "that", "your", "my", "his", "her", "our", "their", "each", "every",
    "another", "one", "no", "complete", "brand", "of", "any", "some", "called",
];

/// What has been typed so far, as far as it matters for what comes next
#[derive(Default)]
pub struct Typing {
    /// The box takes more than one line. Where it doesn't, a new line would send or submit
    pub lines: bool,
    last: Option<char>,
}

fn bare(w: &str) -> String {
    w.trim_matches(|c: char| !c.is_alphanumeric())
        .to_lowercase()
}

fn ends(c: char) -> bool {
    matches!(c, '.' | '?' | '!' | '\n')
}

/// Small letter first, unless it looks like a name or a word that is always written large.
fn lower(w: &str, names: &[String]) -> String {
    let plain = w.trim_matches(|c: char| !c.is_alphanumeric());
    let first = plain.split(['\'', '\u{2019}']).next().unwrap_or("");
    let mut c = w.chars();
    match c.next() {
        Some(f)
            if first != "I"
                && !plain.chars().skip(1).any(char::is_uppercase)
                && !names
                    .iter()
                    .any(|n| n.split_whitespace().any(|n| n == first)) =>
        {
            f.to_lowercase().chain(c).collect()
        }
        _ => w.into(),
    }
}

fn upper(w: &str) -> String {
    let mut c = w.chars();
    c.next()
        .map_or_else(String::new, |f| f.to_uppercase().chain(c).collect())
}

impl Typing {
    pub fn new(lines: bool) -> Self {
        Self { lines, last: None }
    }

    /// What to type for these words. `names` keep their large letters.
    pub fn typed(&mut self, words: &str, names: &[String]) -> String {
        let all: Vec<&str> = words.split_whitespace().collect();
        let plain: Vec<String> = all.iter().map(|w| bare(w)).collect();
        let mut out = String::new();
        let mut i = 0;
        // The word before was a mark, and the model had begun a new sentence after it
        let mut small = false;
        while i < all.len() {
            let about = i > 0 && ABOUT.contains(&plain[i - 1].as_str());
            let mark = MARKS
                .iter()
                .find(|m| !about && plain[i..].starts_with_words(m.0));
            let Some((said, mark)) = mark else {
                let last = out.chars().last().or(self.last);
                let w = if small {
                    lower(all[i], names)
                } else if last.is_some_and(ends) {
                    upper(all[i])
                } else {
                    all[i].into()
                };
                if last.is_some_and(|c| !matches!(c, '\n' | '(' | '\u{201c}' | '-')) {
                    out.push(' ');
                }
                out.push_str(&w);
                (small, i) = (false, i + 1);
                continue;
            };
            i += said.len();
            if mark.starts_with('\n') && !self.lines {
                continue;
            }
            let opens = matches!(*mark, "(" | "\u{201c}");
            if !opens && !mark.starts_with('\n') {
                // The model's own guess at the same mark goes
                out.truncate(
                    out.trim_end_matches([',', '.', '?', '!', ':', ';', ' '])
                        .len(),
                );
            }
            if opens && out.chars().last().or(self.last).is_some_and(|c| c != '\n') {
                out.push(' ');
            }
            out.push_str(mark);
            small = matches!(*mark, "," | ":" | ";" | "-");
        }
        self.last = out.chars().last().or(self.last);
        out
    }
}

trait StartsWithWords {
    fn starts_with_words(&self, words: &[&str]) -> bool;
}
impl StartsWithWords for [String] {
    fn starts_with_words(&self, words: &[&str]) -> bool {
        self.len() >= words.len() && self.iter().zip(words).all(|(a, b)| a == b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn once(lines: bool, said: &str) -> String {
        Typing { lines, last: None }.typed(said, &["Sioned Price".into()])
    }

    #[test]
    fn marks_are_typed_and_the_models_own_make_room() {
        for (said, want) in [
            (
                "Hello comma how are you question mark",
                "Hello, how are you?",
            ),
            (
                "Hello, comma, how are you? Question mark.",
                "Hello, how are you?",
            ),
            (
                "See you at six. Full stop. Bring cake.",
                "See you at six. Bring cake.",
            ),
            (
                "Dear Sioned. Comma. Sioned is here. Comma. I'm late.",
                "Dear Sioned, Sioned is here, I'm late.",
            ),
            ("Well hyphen known", "Well-known"),
            (
                "Call me open bracket after six close bracket please",
                "Call me (after six) please",
            ),
            (
                "She said open quotes hello close quotes",
                "She said \u{201c}hello\u{201d}",
            ),
        ] {
            assert_eq!(once(false, said), want, "{said}");
        }
    }

    #[test]
    fn talking_about_a_mark_is_left_alone() {
        for said in [
            "The bus came to a full stop.",
            "He crossed the new line.",
            "Put in another comma there.",
        ] {
            assert_eq!(once(true, said), said);
        }
    }

    #[test]
    fn a_new_line_only_where_there_are_lines() {
        assert_eq!(
            once(true, "Milk. New line. eggs new paragraph bread"),
            "Milk.\nEggs\n\nBread"
        );
        // Enter would send it
        assert_eq!(once(false, "Milk new line eggs"), "Milk eggs");
    }

    #[test]
    fn one_piece_follows_another() {
        let mut t = Typing {
            lines: true,
            last: None,
        };
        assert_eq!(t.typed("I am on the bus.", &[]), "I am on the bus.");
        assert_eq!(t.typed("home soon", &[]), " Home soon");
        assert_eq!(t.typed("full stop", &[]), ".");
        assert_eq!(t.typed("New line", &[]), "\n");
        assert_eq!(t.typed("bye", &[]), "Bye");
        assert_eq!(t.typed("", &[]), "");
    }
}
