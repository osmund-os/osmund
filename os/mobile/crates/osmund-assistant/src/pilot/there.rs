//! What a page holds already when something is about to be sent: boxes with words in them and ticks that the
//! assistant didn't put there. They would go along, so the card names them, whether or not they are on the
//! screen at that moment.
//!
//! What is in a box is for the person's eyes on the card alone: never for an AI, the log or the diary.

use super::eyes::{Eyes, Seen, Thing};
use super::glass::Rect;
use super::guard::{has_card_number, is_private};
use crate::{one_line, Result};

const MOST: usize = 12;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Filled {
    name: String,
    /// Empty when it isn't shown
    says: String,
    letters: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct There {
    filled: Vec<Filled>,
    ticked: Vec<String>,
    /// The page was too big to see all of it, or couldn't be read
    unsure: bool,
}

fn called(t: &Thing) -> String {
    let n = one_line(&t.name, 40);
    if n.is_empty() {
        "a box with no name".into()
    } else {
        n
    }
}

/// Words the same but for the way they are spaced.
fn same_words(a: &str, b: &str) -> bool {
    a.split_whitespace().eq(b.split_whitespace())
}

impl There {
    /// When nothing could be read: the person is told that much.
    pub fn unknown() -> Self {
        Self {
            unsure: true,
            ..Self::default()
        }
    }

    /// `mine` is what the assistant typed, by the box's own place on the bus.
    pub fn look(eyes: &mut Eyes, who: &str, at: Rect, mine: &[(String, String)]) -> Result<Self> {
        let seen = eyes.read(who, at, true)?;
        let mut contents = |t: &Thing| eyes.contents(who, t);
        Ok(Self::from(&seen, mine, &mut contents))
    }

    fn from(
        seen: &Seen,
        mine: &[(String, String)],
        contents: &mut dyn FnMut(&Thing) -> String,
    ) -> Self {
        let mut out = Self {
            unsure: seen.cut,
            ..Self::default()
        };
        let page = !seen.address.is_empty();
        // The browser's own boxes and switches go nowhere with a page
        for t in seen.things.iter().filter(|t| t.in_page || !page) {
            if t.on == Some(true) {
                out.ticked.push(one_line(&t.name, 40));
                continue;
            }
            let choice = t.kind == "combo box" && !t.can_type || t.kind == "slider";
            if !choice && (!t.can_type || t.letters <= 0) {
                continue;
            }
            // GTK doesn't mark its password boxes, so what is in those apps' boxes is never shown
            let hidden = is_private(t) || seen.by_name;
            let words = if hidden { String::new() } else { contents(t) };
            if !hidden && words.trim().is_empty() {
                // An empty editor still counts a letter for its line
                if choice || t.letters <= 1 {
                    continue;
                }
            }
            if let Some((_, typed)) = mine.iter().find(|m| m.0 == t.path()) {
                if hidden || same_words(typed, &words) {
                    continue;
                }
            }
            let shown = if has_card_number(&words) || super::eyes::veil(&words) != words {
                String::new()
            } else {
                one_line(&words, 60)
            };
            out.filled.push(Filled {
                name: called(t),
                says: shown,
                letters: t.letters,
            });
        }
        out
    }

    /// For a card with room: a line for each box, and one for the ticks.
    pub fn long(&self) -> Vec<String> {
        let mut out = Vec::new();
        if !self.filled.is_empty() {
            out.push("Already there, not typed by me:".into());
        }
        for f in self.filled.iter().take(MOST) {
            out.push(if f.says.is_empty() {
                format!("{}: something I don't show", f.name)
            } else {
                format!("{}: \u{201c}{}\u{201d}", f.name, f.says)
            });
        }
        if self.filled.len() > MOST {
            out.push(format!("And {} more boxes", self.filled.len() - MOST));
        }
        out.extend(self.ticks());
        out.extend(self.doubt());
        out
    }

    /// For a low screen: the names only.
    pub fn short(&self) -> String {
        let mut out = Vec::new();
        if !self.filled.is_empty() {
            let names = self.filled.iter().map(|f| f.name.as_str());
            out.push(format!(
                "Already there: {}",
                names_of(names, self.filled.len())
            ));
        }
        out.extend(self.ticks());
        out.extend(self.doubt());
        out.join(". ")
    }

    fn ticks(&self) -> Option<String> {
        let names = self
            .ticked
            .iter()
            .map(|t| if t.is_empty() { "one with no name" } else { t });
        (!self.ticked.is_empty()).then(|| format!("Ticked: {}", names_of(names, self.ticked.len())))
    }

    fn doubt(&self) -> Option<String> {
        self.unsure
            .then(|| "I couldn't see all of the page, so more may go along".into())
    }
}

fn names_of<'a>(names: impl Iterator<Item = &'a str>, all: usize) -> String {
    let some = names.take(MOST).collect::<Vec<_>>().join(", ");
    if all > MOST {
        format!("{some} and {} more", all - MOST)
    } else {
        some
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, letters: i32) -> Thing {
        Thing {
            kind: "entry".into(),
            name: name.into(),
            can_type: true,
            in_page: true,
            letters,
            at: (String::new(), format!("/{name}")),
            ..Thing::default()
        }
    }
    fn tick(name: &str, on: bool) -> Thing {
        Thing {
            kind: "check box".into(),
            name: name.into(),
            in_page: true,
            on: Some(on),
            ..Thing::default()
        }
    }
    fn page(things: Vec<Thing>) -> Seen {
        Seen {
            address: "https://shop.example/".into(),
            things,
            ..Seen::default()
        }
    }

    #[test]
    fn what_goes_along_is_named() {
        let bar = Thing {
            in_page: false,
            ..entry("address", 20)
        };
        let seen = page(vec![
            bar,
            entry("Name", 6),
            entry("Note", 9),
            entry("Empty", 0),
            entry("Editor", 1),
            entry("Amount", 3),
            entry("PIN", 4),
            entry("Token", 30),
            tick("Send me offers", true),
            tick("Gift wrap", false),
            Thing {
                kind: "combo box".into(),
                name: "Plan".into(),
                in_page: true,
                ..Thing::default()
            },
        ]);
        let mine = [
            ("/Name".to_string(), "Jordan".to_string()),
            ("/Amount".to_string(), "20".to_string()),
        ];
        let mut asked = Vec::new();
        let t = There::from(&seen, &mine, &mut |t| {
            asked.push(t.name.clone());
            match t.name.as_str() {
                "Name" => "Jordan ".into(),
                "Note" => "old words".into(),
                // The page changed what was typed
                "Amount" => "500".into(),
                "Token" => format!("ghp_{}", "x".repeat(30)),
                "Plan" => "Yearly".into(),
                _ => String::new(),
            }
        });
        assert_eq!(
            t.long(),
            [
                "Already there, not typed by me:",
                "Note: \u{201c}old words\u{201d}",
                "Amount: \u{201c}500\u{201d}",
                "PIN: something I don't show",
                "Token: something I don't show",
                "Plan: \u{201c}Yearly\u{201d}",
                "Ticked: Send me offers",
            ]
        );
        assert_eq!(
            t.short(),
            "Already there: Note, Amount, PIN, Token, Plan. Ticked: Send me offers"
        );
        // What is private isn't even read
        assert!(!asked.contains(&"PIN".to_string()) && !asked.contains(&"address".to_string()));
    }

    #[test]
    fn many_are_counted_and_doubt_is_said() {
        let t = There::from(
            &page((0..40).map(|n| entry(&format!("b{n}"), 2)).collect()),
            &[],
            &mut |_| "xx".into(),
        );
        assert!(t.long().contains(&"And 28 more boxes".to_string()));
        assert!(t.short().ends_with("and 28 more"));
        assert_eq!(There::default().long(), Vec::<String>::new());
        assert_eq!(There::default().short(), "");
        assert!(There::unknown().short().contains("couldn't see all"));
    }
}
