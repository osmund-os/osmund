//! Everything that can be found in a text, none over another.

use std::ops::Range;

use crate::web::Link;
use crate::when::When;
use crate::{address, codes, phone, web, when, MOST};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum What {
    Link(Link),
    Email(String),
    Phone(String),
    Address(String),
    When(When),
    Code(String),
}

#[derive(Debug, Clone)]
pub struct Found {
    pub at: Range<usize>,
    pub what: What,
}

/// The start of a text, up to the most that is looked at.
pub fn start(text: &str) -> &str {
    let mut to = text.len().min(MOST);
    while !text.is_char_boundary(to) {
        to -= 1;
    }
    &text[..to]
}

/// In the order they stand. The surest kinds come first when two want the same words.
pub fn find(text: &str) -> Vec<Found> {
    let text = start(text);
    let mut out: Vec<Found> = Vec::new();
    let mut add = |at: Range<usize>, what: What| {
        if !out
            .iter()
            .any(|f| f.at.start < at.end && at.start < f.at.end)
        {
            out.push(Found { at, what });
        }
    };
    for (at, l) in web::links(text) {
        add(at, What::Link(l));
    }
    for (at, e) in web::emails(text) {
        add(at, What::Email(e));
    }
    for at in address::addresses(text) {
        // On one line, as a map wants it
        let lines: Vec<&str> = text[at.clone()]
            .lines()
            .map(|l| l.trim().trim_end_matches(','))
            .filter(|l| !l.is_empty())
            .collect();
        add(at, What::Address(lines.join(", ")));
    }
    for (at, n) in phone::numbers(text) {
        add(at, What::Phone(n));
    }
    for (at, w) in when::whens(text) {
        add(at, What::When(w));
    }
    for at in codes::codes(text) {
        let c = text[at.clone()].to_string();
        add(at, What::Code(c));
    }
    out.sort_by_key(|f| f.at.start);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn together() {
        let t = "Hi! Dinner at 7.30pm, 10 Downing Street, London SW1A 2AA. Ring 07700 900123, see https://osmund.uk/x?code=12345 or jo@osmund.uk. Your code is 482913 £";
        let got: Vec<&str> = find(t).into_iter().map(|f| &t[f.at]).collect();
        assert_eq!(
            got,
            [
                "7.30pm",
                "10 Downing Street, London SW1A 2AA",
                "07700 900123",
                "https://osmund.uk/x?code=12345",
                "jo@osmund.uk",
                "482913"
            ]
        );
    }

    #[test]
    fn nothing_breaks_it() {
        // Every cut of a text with everything in it, and letters of every size
        let t = "£é😀 1/2 (0) +44(0)20 7946 0958 SW1A 2AA 5'10\" 🇬🇧 http://é.uk/ä?x=%2 a@b.co, ''\u{200d}. 7:30 p.m. 20% of £5 (((((+ 1Z xn--";
        let ends: Vec<usize> = t.char_indices().map(|c| c.0).chain([t.len()]).collect();
        for a in &ends {
            for b in ends.iter().filter(|b| *b >= a) {
                let _ = find(&t[*a..*b]);
                let _ = crate::sums::answer(&t[*a..*b]);
            }
        }
        // A long one is cut and not slow
        let long = "+0 (0 1 High a.b@ http".repeat(2000);
        assert!(start(&long).len() <= MOST);
        let from = std::time::Instant::now();
        find(&long);
        assert!(from.elapsed().as_secs() < 5, "{:?}", from.elapsed());
    }
}
