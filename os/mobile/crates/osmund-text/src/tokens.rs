//! Text in small pieces: words, numbers, and everything else one by one.

use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Word,
    Digits,
    Space,
    Mark,
}

#[derive(Debug, Clone)]
pub struct Token<'a> {
    pub at: Range<usize>,
    pub text: &'a str,
    pub kind: Kind,
}

impl Token<'_> {
    pub fn is(&self, word: &str) -> bool {
        self.text.eq_ignore_ascii_case(word)
    }
    pub fn capital(&self) -> bool {
        self.kind == Kind::Word && self.text.chars().next().is_some_and(char::is_uppercase)
    }
    pub fn number(&self) -> Option<u32> {
        (self.kind == Kind::Digits)
            .then(|| self.text.parse().ok())
            .flatten()
    }
}

fn kind(c: char) -> Kind {
    if c.is_ascii_digit() {
        Kind::Digits
    } else if c.is_alphabetic() {
        Kind::Word
    } else if c.is_whitespace() {
        Kind::Space
    } else {
        Kind::Mark
    }
}

/// `7pm` is a number and a word, and `don't` is one word.
pub fn tokens(text: &str) -> Vec<Token<'_>> {
    let mut out: Vec<Token> = Vec::new();
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut i = 0;
    while i < chars.len() {
        let (from, c) = chars[i];
        let k = kind(c);
        let mut j = i + 1;
        while j < chars.len() && k != Kind::Mark {
            let inside = kind(chars[j].1) == k;
            let apostrophe = k == Kind::Word
                && matches!(chars[j].1, '\'' | '\u{2019}')
                && chars.get(j + 1).is_some_and(|n| n.1.is_alphabetic());
            if !inside && !apostrophe {
                break;
            }
            j += 1;
        }
        let to = chars.get(j).map_or(text.len(), |n| n.0);
        out.push(Token {
            at: from..to,
            text: &text[from..to],
            kind: k,
        });
        i = j;
    }
    out
}

pub fn before(text: &str, at: usize) -> Option<char> {
    text[..at].chars().next_back()
}

pub fn after(text: &str, at: usize) -> Option<char> {
    text[at..].chars().next()
}

/// Nothing that would make it part of a longer word or number.
pub fn stands_alone(text: &str, at: &Range<usize>) -> bool {
    !before(text, at.start).is_some_and(|c| c.is_alphanumeric() || c == '_')
        && !after(text, at.end).is_some_and(|c| c.is_alphanumeric() || c == '_')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pieces() {
        let t = tokens("Don't at 7pm, café £5");
        let words: Vec<&str> = t
            .iter()
            .filter(|t| t.kind != Kind::Space)
            .map(|t| t.text)
            .collect();
        assert_eq!(words, ["Don't", "at", "7", "pm", ",", "café", "£", "5"]);
        assert_eq!(tokens("").len(), 0);
    }
}
