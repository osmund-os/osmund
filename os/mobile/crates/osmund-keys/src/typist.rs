//! What the keys mean, given what is being typed into. It keeps its own idea of the text before the cursor,
//! so it can guess words and put slips right, and says what to do as `Act`s. No system calls here.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::learned::Learned;
use crate::words::{capital, key_of, Guess, Words};

/// The most text before the cursor that is looked at, in letters
const LOOK: usize = 400;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    #[default]
    Text,
    Name,
    Search,
    Number,
    Phone,
    Email,
    Url,
    Password,
    Pin,
    Date,
    Terminal,
}

/// The box that is typed into
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Field {
    pub kind: Kind,
    /// What Enter does: go, search, send, next, done, or nothing for a new line or when nobody said
    pub enter: String,
    pub lines: bool,
    /// Nothing is guessed, learned or kept
    pub private: bool,
    /// The program asked for small letters, or for no guessing
    pub small: bool,
    pub exact: bool,
    /// The text around the cursor is known, so words in it can be replaced
    pub known: bool,
}

impl Field {
    pub fn guesses(&self) -> bool {
        !self.private && matches!(self.kind, Kind::Text | Kind::Name | Kind::Search)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Act {
    /// Takes away this many letters before the cursor (this text), and puts text there
    Edit { erase: String, text: String },
    /// A key goes down and up, this many times
    Press {
        key: String,
        ctrl: bool,
        alt: bool,
        shift: bool,
        times: u32,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub suggestions: bool,
    pub correction: bool,
    pub capitals: bool,
    pub learning: bool,
    pub full_stop: bool,
    pub swipe: bool,
    pub vibration: bool,
    /// Percent
    pub strength: u32,
    pub sound: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            suggestions: true,
            correction: true,
            capitals: true,
            learning: true,
            full_stop: true,
            swipe: false,
            vibration: true,
            strength: 30,
            sound: false,
        }
    }
}

/// What the keys show
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Shown {
    pub caps: bool,
    pub words: Vec<String>,
    /// The first of `words` is what a space will put in place of what was typed
    pub fixing: bool,
    pub typed: String,
}

/// A slip that was just put right, so Backspace can take that back
#[derive(Clone, Debug)]
struct Fixed {
    typed: String,
    put: String,
}

/// Everything a guess depends on
type About = (String, bool, Option<String>, Field, Settings, u64);

pub struct Typist {
    pub words: Words,
    pub mine: Learned,
    pub set: Settings,
    field: Field,
    before: String,
    /// The cursor stands inside a word, so its first half is not a word
    inside: bool,
    /// How much of the end was typed here since the cursor last moved. Only that is ever changed unasked
    run: usize,
    /// What the text was after each thing typed that the program hasn't shown yet
    unseen: VecDeque<String>,
    /// The program has shown what was typed, so this is no box with hidden text. Firefox calls a password box that a page
    /// opens with plain text; only the dots it shows give it away. Until then nothing typed is guessed at or learned
    shows: bool,
    /// Emoji typed before the box had proved itself, to be remembered if it does
    emoji: Vec<String>,
    /// A finger was in the program and it hasn't said where the cursor is since
    lost: bool,
    /// It showed dots
    hidden: bool,
    /// This program shows its text as it was before the last key
    late: bool,
    last: String,
    fixed: Option<Fixed>,
    /// What else a swipe may have meant
    others: Vec<String>,
    /// A space came with a picked word: a full stop takes its place
    own_space: bool,
    space_at: Option<Duration>,
    /// Put back by hand, so it stays this time
    left: Option<String>,
    guessed: RefCell<Option<(About, Guess)>>,
}

fn is_letter(c: char) -> bool {
    c.is_alphabetic() || c == '\'' || c == '\u{2019}'
}

/// How long the last letter is, with all that belongs to it: marks, and the parts of a joined emoji
pub fn last_letter(s: &str) -> usize {
    let part = |c: char| matches!(c, '\u{300}'..='\u{36f}' | '\u{fe00}'..='\u{fe0f}' | '\u{1f3fb}'..='\u{1f3ff}' | '\u{200d}' | '\u{20e3}');
    let flag = |c: char| ('\u{1f1e6}'..='\u{1f1ff}').contains(&c);
    let mut size = 0;
    let mut chars = s.chars().rev().peekable();
    while let Some(c) = chars.next() {
        size += c.len_utf8();
        let joined = chars.peek() == Some(&'\u{200d}');
        if flag(c) {
            size += chars.next().filter(|n| flag(*n)).map_or(0, char::len_utf8);
            break;
        }
        if !part(c) && !joined {
            break;
        }
    }
    size
}

fn tail(s: &str, letters: usize) -> &str {
    s.char_indices()
        .rev()
        .nth(letters.saturating_sub(1))
        .map_or(s, |(i, _)| &s[i..])
}

impl Typist {
    pub fn new(words: Words, mine: Learned, set: Settings) -> Self {
        Self {
            words,
            mine,
            set,
            field: Field::default(),
            before: String::new(),
            inside: false,
            run: 0,
            unseen: VecDeque::new(),
            shows: false,
            emoji: Vec::new(),
            lost: false,
            hidden: false,
            late: false,
            last: String::new(),
            fixed: None,
            others: Vec::new(),
            own_space: false,
            space_at: None,
            left: None,
            guessed: RefCell::default(),
        }
    }

    pub fn field(&self) -> &Field {
        &self.field
    }

    /// Another box, or the same one again
    pub fn enter(&mut self, field: Field) {
        self.field = field;
        self.shows = false;
        self.hidden = false;
        self.lost = false;
        self.emoji.clear();
        self.before.clear();
        self.inside = false;
        self.run = 0;
        self.unseen.clear();
        self.settle();
        self.left = None;
    }

    pub fn change(&mut self, field: Field) {
        self.field = field;
        self.field.private |= self.hidden;
    }

    /// Backspace no longer takes back what happened before this
    fn settle(&mut self) {
        self.fixed = None;
        self.others.clear();
        self.own_space = false;
        self.space_at = None;
    }

    /// One of the shell's own boxes, which says itself when it is private
    pub fn ours(&mut self) {
        self.shows = true;
    }

    /// The program says what is before and after the cursor. It may be behind: what it shows can be from before the
    /// last few keys, and Firefox is always one behind. Text that never was there means the cursor moved. `quiet`:
    /// nothing was typed for a while, so it isn't something in between. False: ask again when it is quiet.
    pub fn told(&mut self, before: &str, after: &str, quiet: bool) -> bool {
        let same = |ours: &str| tail(ours, 40) == tail(before, 40);
        if !before.is_empty()
            && !same(&self.before)
            && before
                .chars()
                .any(|c| "\u{2022}\u{25cf}\u{2b24}\u{2217}*".contains(c))
        {
            self.hidden = true;
            self.shows = false;
            self.emoji.clear();
            self.field.private = true;
            self.unseen.clear();
            self.settle();
            return true;
        }
        // Proof that it is ordinary text: it shows what was typed, or it had text of its own before anything was
        let ours = same(&self.before) || self.unseen.iter().any(|u| same(u));
        if !before.is_empty() && (ours || self.unseen.is_empty() && self.run == 0) {
            self.shows = true;
            for e in std::mem::take(&mut self.emoji) {
                self.mine.hear_emoji(&e);
            }
        }
        if self.lost {
            // Firefox speaks up at the next key, with the text as it was before that
            self.lost = false;
            self.inside = after.chars().next().is_some_and(is_letter);
            let typed = std::mem::take(&mut self.before);
            self.before = tail(before, LOOK).to_string();
            if !typed.is_empty() && !before.ends_with(&typed) {
                self.before.push_str(&typed);
            }
            self.unseen.clear();
            return true;
        }
        if same(&self.before) {
            self.inside = after.chars().next().is_some_and(is_letter);
            self.unseen.clear();
            self.late = false;
            return true;
        }
        if let Some(i) = self.unseen.iter().position(|u| same(u)) {
            self.late = i + 1 == self.unseen.len();
            return true;
        }
        if !quiet && !self.unseen.is_empty() {
            return false;
        }
        self.inside = after.chars().next().is_some_and(is_letter);
        self.before = tail(before, LOOK).to_string();
        if self.late && !self.unseen.is_empty() {
            self.before.push_str(&self.last);
        }
        self.unseen.clear();
        self.moved();
        true
    }

    /// The text is about to change; the program will show it as it is now for a while yet
    fn unsee(&mut self) {
        self.unseen.push_back(self.before.clone());
        if self.unseen.len() > 64 {
            self.unseen.pop_front();
        }
    }

    /// The cursor may be anywhere now
    pub fn moved(&mut self) {
        self.settle();
        self.run = 0;
    }

    /// A finger was in the program. What it said last may be from before it noticed, so nobody knows where the cursor is
    /// until it says something new, and nothing is offered: a word picked then would take letters away in the wrong
    /// place. The next key gets it to speak at the latest
    pub fn tapped(&mut self) {
        self.moved();
        self.lost = true;
        self.before.clear();
        self.unseen.clear();
    }

    fn edit(&mut self, erase: &str, text: &str) -> Act {
        self.unsee();
        let keep = self.before.len()
            - if self.before.ends_with(erase) {
                erase.len()
            } else {
                0
            };
        self.before.truncate(keep);
        self.before.push_str(text);
        self.last = text.to_string();
        self.run = self.run.saturating_sub(erase.chars().count()) + text.chars().count();
        self.before = tail(&self.before, LOOK).to_string();
        Act::Edit {
            erase: erase.into(),
            text: text.into(),
        }
    }

    /// The word the cursor is at the end of
    fn word(&self) -> &str {
        let start = self
            .before
            .char_indices()
            .rev()
            .take_while(|(_, c)| is_letter(*c))
            .last();
        let word = start.map_or("", |(i, _)| &self.before[i..]);
        // Letters stuck to a number, an address or a tag are not a word of their own
        let glued = self.before[..self.before.len() - word.len()]
            .chars()
            .next_back();
        if glued.is_some_and(|c| c.is_alphanumeric() || "@/\\_#.&=~".contains(c))
            && !word.is_empty()
        {
            return "";
        }
        word.trim_start_matches('\'')
    }

    fn glued(&self) -> bool {
        self.word().is_empty()
            && self
                .before
                .chars()
                .next_back()
                .is_some_and(|c| !c.is_whitespace() && !"\"'([{\u{201c}\u{2018}-".contains(c))
    }

    /// The last two words before the current one, in this sentence
    fn said(&self) -> Vec<String> {
        let rest = &self.before[..self.before.len() - self.word().len()];
        let start = rest.rfind(['.', '!', '?', '\n']);
        let here = start.map_or(rest, |i| &rest[i + 1..]);
        let mut out: Vec<String> = Vec::new();
        // Longer texts are cut off, so their first word is not the start of a sentence
        if start.is_some() || self.before.chars().count() < LOOK {
            out.push("^".into());
        }
        for w in here.split_whitespace() {
            let w = w.trim_matches(|c: char| !c.is_alphanumeric());
            out.push(if w.chars().all(is_letter) {
                key_of(w)
            } else {
                String::new()
            });
        }
        out.split_off(out.len().saturating_sub(2))
    }

    /// Whether the next letter starts a sentence
    fn starting(&self) -> bool {
        let trimmed = self
            .before
            .trim_end_matches([' ', '"', '\'', '(', '\u{201c}', '\u{2018}']);
        trimmed.is_empty()
            || trimmed.ends_with('\n')
            || trimmed.len() < self.before.len()
                && self.before.contains(' ')
                && trimmed.ends_with(['.', '!', '?'])
    }

    pub fn caps(&self) -> bool {
        let f = &self.field;
        if !self.set.capitals || f.private || f.small || !f.known || self.lost {
            return false;
        }
        match f.kind {
            Kind::Text => self.starting(),
            Kind::Name => self.before.is_empty() || self.before.ends_with([' ', '\n', '-']),
            _ => false,
        }
    }

    /// Asked for more than once for a key, so it is kept until something changes
    fn guess(&self) -> Guess {
        let about = (
            self.before.clone(),
            self.inside,
            self.left.clone(),
            self.field.clone(),
            self.set.clone(),
            self.mine.changes(),
        );
        if let Some((was, g)) = &*self.guessed.borrow() {
            if *was == about {
                return g.clone();
            }
        }
        let g = self.guess_anew();
        *self.guessed.borrow_mut() = Some((about, g.clone()));
        g
    }

    fn guess_anew(&self) -> Guess {
        if !self.set.suggestions && !self.set.correction
            || !self.field.guesses()
            || self.inside
            || self.glued()
        {
            return Guess::default();
        }
        let word = self.word();
        // Nothing at all is offered in a box that isn't known to be an ordinary one, or at a cursor that may be elsewhere
        if !self.shows || self.lost {
            return Guess::default();
        }
        // People's names are nobody's slips, and no sentence goes before them
        let name = self.field.kind == Kind::Name;
        if name && word.is_empty() {
            return Guess::default();
        }
        let fixing = !name
            && self.set.correction
            && self.run >= word.chars().count()
            && self.field.known
            && !self.field.exact
            && self.left.as_deref() != Some(word);
        let mut g = self.words.guess(&self.said(), word, &self.mine, fixing);
        if !word.is_empty() && g.fix.is_some() && !g.words.iter().any(|w| w == word) {
            // What was typed is there to be kept, always second
            g.words.insert(1, word.to_string());
            g.words.truncate(3);
        }
        if word.is_empty() && self.caps() {
            g.words = g.words.iter().map(|w| capital(w)).collect();
        }
        g
    }

    pub fn shown(&self) -> Shown {
        let mut g = self.guess();
        if !self.others.is_empty() && self.shows {
            g.words = std::iter::once(self.word().to_string())
                .chain(self.others.iter().cloned())
                .take(3)
                .collect();
            g.fix = None;
        }
        let words = if self.set.suggestions {
            g.words
        } else {
            Vec::new()
        };
        // The word itself only where words are guessed: a password isn't even said to the shell
        let typed = if self.field.guesses() && self.shows {
            self.word().to_string()
        } else {
            String::new()
        };
        Shown {
            caps: self.caps(),
            fixing: g.fix.is_some(),
            words,
            typed,
        }
    }

    /// The word before the cursor is finished
    fn hear(&mut self, kept: bool) {
        if !self.set.learning || !self.field.guesses() || self.inside || !self.shows {
            return;
        }
        let word = self.word().to_string();
        // A slip that was left alone is learned when it is typed again, not before
        if !word.is_empty() && self.mine.times(&key_of(&word)) < 1_000 {
            let said = self.said();
            self.mine.hear(said.last().map(String::as_str), &word, kept);
        }
    }

    /// Text from a key, exactly one letter as a rule
    pub fn text(&mut self, t: &str, now: Duration) -> Vec<Act> {
        let mut out = Vec::new();
        let own_space = std::mem::take(&mut self.own_space);
        let spaced = self
            .space_at
            .take()
            .is_some_and(|at| now.saturating_sub(at) < Duration::from_millis(700));
        self.others.clear();
        self.fixed = None;
        if t.chars().count() != 1 || !" ,.!?;:)\n\"".contains(t) || !self.field.guesses() {
            out.push(self.edit("", t));
            return out;
        }
        if t == " " && spaced && self.set.full_stop && self.before.ends_with(' ') {
            let last = self.before.trim_end().chars().next_back();
            if self.before.trim_end().len() + 1 == self.before.len()
                && last.is_some_and(|c| c.is_alphanumeric() || ")'\"".contains(c))
            {
                out.push(self.edit(" ", ". "));
                return out;
            }
        }
        if own_space && t != " " && t != "\"" && self.before.ends_with(' ') {
            out.push(self.edit(" ", t));
            return out;
        }
        let word = self.word().to_string();
        if !word.is_empty() && t != "\n" {
            if let Some(put) = self.guess().fix {
                out.push(self.edit(&word, &format!("{put}{t}")));
                self.fixed = Some(Fixed {
                    typed: format!("{word}{t}"),
                    put: format!("{put}{t}"),
                });
                if t == " " {
                    self.space_at = Some(now);
                }
                return out;
            }
        }
        self.hear(false);
        out.push(self.edit("", t));
        self.left = None;
        if t == " " {
            self.space_at = Some(now);
        }
        out
    }

    /// A word from the strip
    pub fn pick(&mut self, word: &str) -> Vec<Act> {
        let was = self.word().to_string();
        let kept = was == word;
        self.settle();
        // One change for both, so nothing in between is ever seen
        let _ = self.edit(&was, word);
        self.hear(kept);
        self.unseen.pop_back();
        let _ = self.edit("", " ");
        self.left = None;
        self.own_space = true;
        vec![Act::Edit {
            erase: was,
            text: format!("{word} "),
        }]
    }

    /// Another letter in place of the one just typed: the key was held
    pub fn swap(&mut self, text: &str) -> Vec<Act> {
        self.settle();
        let from = self.before.len() - last_letter(&self.before);
        let gone = self.before[from..].to_string();
        vec![self.edit(&gone, text)]
    }

    /// Text put in whole: from the clipboard, a code from a message, an emoji. Nothing in it is learned.
    /// The box has shown what was typed, or is one of our own, so it doesn't hide it
    pub fn proven(&self) -> bool {
        self.shows && !self.field.private
    }

    /// Words from voice typing, with a space between them and a word before them
    pub fn speak(&mut self, text: &str) -> Vec<Act> {
        let word = text.starts_with(|c: char| c.is_alphanumeric());
        let after = self
            .before
            .ends_with(|c: char| !c.is_whitespace() && !"([{\u{201c}\u{2018}/@#".contains(c));
        if word && after {
            self.put(&format!(" {text}"))
        } else {
            self.put(text)
        }
    }

    pub fn put(&mut self, text: &str) -> Vec<Act> {
        self.settle();
        vec![self.edit("", text)]
    }

    /// From the emoji page. It is among the recent ones only if the box turns out to be ordinary
    pub fn emoji(&mut self, e: &str) -> Vec<Act> {
        if self.set.learning && !self.field.private {
            if self.shows {
                self.mine.hear_emoji(e);
            } else {
                self.emoji.push(e.into());
            }
        }
        self.put(e)
    }

    /// A finger slid over the letters. The first of them was typed when it went down, and makes way for the word
    pub fn swipe(
        &mut self,
        points: &[(f32, f32)],
        keys: &[(char, f32, f32)],
        wide: f32,
    ) -> Vec<Act> {
        if !self.field.guesses() {
            return Vec::new();
        }
        self.settle();
        let from = self.before.len() - last_letter(&self.before);
        let first = self.before[from..].to_string();
        let large = first.chars().next().is_some_and(char::is_uppercase);
        let _ = self.edit(&first, "");
        let found = self
            .words
            .swiped(&self.said(), points, keys, wide, &self.mine);
        let Some(best) = found.first() else {
            return vec![Act::Edit {
                erase: first,
                text: String::new(),
            }];
        };
        let shown = |w: &str| if large { capital(w) } else { w.to_string() };
        // The word before is finished, so there is a space between
        let gap = if self
            .before
            .chars()
            .next_back()
            .is_some_and(|c| c.is_alphanumeric() || ",.!?;:)".contains(c))
        {
            " "
        } else {
            ""
        };
        if !gap.is_empty() {
            self.hear(false);
        }
        let text = format!("{gap}{}", shown(best));
        let _ = self.edit("", &text);
        self.others = found.iter().skip(1).map(|w| shown(w)).collect();
        vec![Act::Edit { erase: first, text }]
    }

    pub fn press(&mut self, key: &str, ctrl: bool, alt: bool, shift: bool, times: u32) -> Vec<Act> {
        let times = times.clamp(1, 100);
        let act = |key: &str, ctrl: bool, times: u32| Act::Press {
            key: key.into(),
            ctrl,
            alt,
            shift,
            times,
        };
        if ctrl || alt {
            self.settle();
            self.before.clear();
            return vec![act(key, ctrl, times)];
        }
        match key {
            "erase" => {
                if let Some(Fixed { typed, put }) = self.fixed.take() {
                    if self.before.ends_with(&put) {
                        let word = typed[..typed.len() - 1].to_string();
                        if self.set.learning && self.field.guesses() && self.shows {
                            self.mine.hear(None, &word, true);
                        }
                        self.left = Some(word);
                        self.space_at = None;
                        return vec![self.edit(&put, &typed)];
                    }
                }
                self.settle();
                for _ in 0..times {
                    self.unsee();
                    let last = last_letter(&self.before);
                    self.before.truncate(self.before.len() - last);
                    self.run = self.run.saturating_sub(1);
                }
                vec![act(key, false, times)]
            }
            "word" => {
                self.settle();
                let kept = self.before.trim_end_matches(' ');
                let word = kept
                    .char_indices()
                    .rev()
                    .take_while(|(_, c)| !c.is_whitespace())
                    .last()
                    .map_or(kept.len(), |(i, _)| i);
                let gone = self.before[word..].to_string();
                if self.run >= gone.chars().count() && !gone.is_empty() {
                    return vec![self.edit(&gone, "")];
                }
                self.before.truncate(word);
                // Terminals know Ctrl+W, other programs Ctrl+Backspace
                let terminal = self.field.kind == Kind::Terminal;
                vec![act(if terminal { "w" } else { "erase" }, true, 1)]
            }
            "enter" => {
                self.hear(false);
                self.settle();
                if self.field.lines {
                    let _ = self.edit("", "\n");
                } else {
                    self.before.clear();
                }
                vec![act(key, false, times)]
            }
            _ => {
                self.settle();
                vec![act(key, false, times)]
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A box in a program that does as it is told, and a hand that types into it
    struct Desk {
        typist: Typist,
        text: String,
        at: u64,
    }

    impl Desk {
        fn new(kind: Kind) -> Self {
            let mut typist = Typist::new(Words::new(), Learned::default(), Settings::default());
            typist.enter(Field {
                kind,
                known: true,
                lines: true,
                private: matches!(kind, Kind::Password | Kind::Pin),
                ..Field::default()
            });
            typist.ours();
            Self {
                typist,
                text: String::new(),
                at: 0,
            }
        }

        fn does(&mut self, acts: Vec<Act>) {
            for a in acts {
                match a {
                    Act::Edit { erase, text } => {
                        assert!(
                            self.text.ends_with(&erase),
                            "{:?} ends with {erase:?}",
                            self.text
                        );
                        self.text.truncate(self.text.len() - erase.len());
                        self.text.push_str(&text);
                    }
                    Act::Press { key, times, .. } if key == "erase" => {
                        self.text
                            .truncate(self.text.len().saturating_sub(times as usize));
                    }
                    Act::Press { key, .. } => assert_eq!(key, "enter"),
                }
            }
        }

        fn types(&mut self, keys: &str) -> &mut Self {
            for c in keys.chars() {
                self.at += 80;
                let acts = match c {
                    '<' => self.typist.press("erase", false, false, false, 1),
                    '\u{2190}' => self.typist.press("word", false, false, false, 1),
                    _ => {
                        // The keys show capitals when told to
                        let c = if self.typist.caps() {
                            c.to_uppercase().next().unwrap()
                        } else {
                            c
                        };
                        self.typist
                            .text(&c.to_string(), Duration::from_millis(self.at))
                    }
                };
                self.does(acts);
            }
            self
        }

        fn waits(&mut self) -> &mut Self {
            self.at += 2_000;
            self
        }
    }

    #[test]
    fn sentences_come_out_right() {
        let mut d = Desk::new(Kind::Text);
        assert_eq!(
            d.types("i dont know teh answer  what about yuo?").text,
            "I don't know the answer. What about you?"
        );
    }

    #[test]
    fn a_correction_is_taken_back_and_stays_back() {
        let mut d = Desk::new(Kind::Text);
        assert_eq!(d.types("see teh ").text, "See the ");
        assert_eq!(d.types("<").text, "See teh ");
        assert_eq!(d.types("<").text, "See teh");
        assert_eq!(d.types(" ").text, "See teh ");
        assert_eq!(d.waits().types("and teh ").text, "See teh and teh ");
    }

    #[test]
    fn a_picked_word_brings_its_space() {
        let mut d = Desk::new(Kind::Text);
        d.types("see you tomor");
        assert!(d.typist.shown().words.contains(&"tomorrow".into()));
        let acts = d.typist.pick("tomorrow");
        d.does(acts);
        assert_eq!(d.text, "See you tomorrow ");
        assert_eq!(d.types(". ok").text, "See you tomorrow. Ok");
    }

    #[test]
    fn slow_spaces_stay_spaces() {
        let mut d = Desk::new(Kind::Text);
        assert_eq!(d.types("one ").waits().types(" two").text, "One  two");
    }

    #[test]
    fn passwords_and_addresses_are_left_alone() {
        for kind in [
            Kind::Password,
            Kind::Pin,
            Kind::Email,
            Kind::Url,
            Kind::Terminal,
            Kind::Number,
        ] {
            let mut d = Desk::new(kind);
            assert_eq!(d.types("teh dont  hunter ").text, "teh dont  hunter ");
            assert_eq!(
                d.typist.shown(),
                Shown {
                    typed: "".into(),
                    ..Shown::default()
                },
                "{kind:?}"
            );
            assert_eq!(d.typist.mine, Learned::default(), "{kind:?}");
        }
        // Nor in an ordinary box that a program marked as private
        let mut d = Desk::new(Kind::Text);
        d.typist.change(Field {
            known: true,
            private: true,
            ..Field::default()
        });
        assert_eq!(d.types("teh hunter ").text, "teh hunter ");
        assert_eq!(
            (d.typist.shown().words.len(), &d.typist.mine),
            (0, &Learned::default())
        );
    }

    #[test]
    fn names_are_left_as_they_are() {
        let mut d = Desk::new(Kind::Name);
        assert_eq!(d.types("jon smyth ").text, "Jon Smyth ");
        assert!(d.typist.shown().words.is_empty());
    }

    #[test]
    fn a_hidden_box_that_says_it_is_plain_text() {
        let mut t = Typist::new(Words::new(), Learned::default(), Settings::default());
        t.enter(Field {
            known: true,
            ..Field::default()
        });
        t.told("", "", true);
        let at = Duration::from_millis;
        for (i, c) in "Hunter tw".chars().enumerate() {
            t.text(&c.to_string(), at(80 * i as u64));
            let s = t.shown();
            assert!(
                s.typed.is_empty()
                    && !s.fixing
                    && s.words.iter().all(|w| !w.to_lowercase().starts_with('h')),
                "{s:?}"
            );
            // One behind, as Firefox is
            t.told(&"\u{2022}".repeat(i), "", false);
        }
        assert!(t.field().private && t.shown().words.is_empty());
        t.change(Field {
            known: true,
            ..Field::default()
        });
        assert!(t.field().private, "it stays private whatever is said later");
        t.press("enter", false, false, false, 1);
        assert_eq!(t.mine, Learned::default());
        t.enter(Field {
            known: true,
            ..Field::default()
        });
        assert!(!t.field().private, "the next box is another one");
    }

    #[test]
    fn nothing_is_offered_or_kept_until_a_box_has_proved_itself() {
        let mut t = Typist::new(Words::new(), Learned::default(), Settings::default());
        t.enter(Field {
            known: true,
            ..Field::default()
        });
        t.told("", "", true);
        assert!(t.shown().words.is_empty());
        t.emoji("\u{1f600}");
        t.text(" ", Duration::ZERO);
        assert!(t.mine.emoji().is_empty() && t.shown().words.is_empty());
        // It shows what was typed
        t.told("\u{1f600}", "", false);
        assert_eq!(t.mine.emoji(), ["\u{1f600}"]);
        t.text("h", Duration::ZERO);
        assert!(!t.shown().words.is_empty());
        // One that had text of its own is ordinary at once, and one that never says what it holds never is
        t.enter(Field {
            known: true,
            ..Field::default()
        });
        t.told("Dear all ", "", true);
        assert!(!t.shown().words.is_empty());
        t.enter(Field::default());
        for c in "hello there ".chars() {
            t.text(&c.to_string(), Duration::ZERO);
        }
        assert!(t.shown().words.is_empty());
        // Dots with the last letter still showing are hidden text too
        t.enter(Field {
            known: true,
            ..Field::default()
        });
        t.emoji("\u{1f355}");
        t.text("s", Duration::ZERO);
        t.told("\u{2022}s", "", false);
        assert!(t.field().private);
        assert_eq!(t.mine.emoji(), ["\u{1f600}"]);
    }

    #[test]
    fn a_swipe_puts_a_word_in_with_its_space() {
        let keys: Vec<(char, f32, f32)> = "qwertyuiop"
            .chars()
            .zip(0..)
            .map(|(c, i)| (c, 24.0 + 48.0 * i as f32, 0.0))
            .collect();
        let way = |w: &str| {
            w.chars()
                .filter_map(|c| keys.iter().find(|k| k.0 == c))
                .map(|k| (k.1, k.2))
                .collect::<Vec<_>>()
        };
        let mut d = Desk::new(Kind::Text);
        for w in ["write", "quite"] {
            d.types(&w[..1]);
            let acts = d.typist.swipe(&way(w), &keys, 48.0);
            d.does(acts);
        }
        assert!(
            d.text == "Write quite" || d.typist.shown().words.len() > 1,
            "{}",
            d.text
        );
        assert_eq!(d.types(".").text.matches(' ').count(), 1);
    }

    #[test]
    fn learns_what_is_used() {
        let mut d = Desk::new(Kind::Text);
        d.types("ask Zorblax. ask Zorblax. ask ");
        assert_eq!(d.typist.shown().words[0], "Zorblax");
        assert_eq!(d.types("zorb").typist.shown().words[0], "Zorblax");
        d.typist.set.learning = false;
        let was = d.typist.mine.clone();
        d.types(" quux quux ");
        assert_eq!(d.typist.mine, was);
    }

    #[test]
    fn one_letter_goes_whole() {
        for (text, last) in [
            ("ab", 1),
            ("caf\u{e9}", 2),
            ("e\u{301}", 3),
            ("\u{1f44d}\u{1f3fd}", 8),
            ("a\u{1f1ec}\u{1f1e7}", 8),
            ("x\u{1f469}\u{200d}\u{1f4bb}", 11),
            ("", 0),
        ] {
            assert_eq!(last_letter(text), last, "{text}");
        }
        let mut d = Desk::new(Kind::Text);
        d.types("cafe");
        let acts = d.typist.swap("\u{e9}");
        d.does(acts);
        assert_eq!(d.text, "Caf\u{e9}");
    }

    #[test]
    fn deletes_whole_words() {
        let mut d = Desk::new(Kind::Text);
        assert_eq!(d.types("one two three \u{2190}").text, "One two ");
        assert_eq!(d.types("\u{2190}\u{2190}").text, "");
    }

    #[test]
    fn a_program_that_is_behind_changes_nothing() {
        let mut d = Desk::new(Kind::Text);
        d.types("hel");
        assert!(d.typist.told("H", "", false));
        assert!(
            d.typist.told("He", "", true),
            "one behind, like Firefox, even when it is quiet"
        );
        assert_eq!(d.typist.word(), "Hel");
        assert!(!d.typist.told("elsewhere", "", false));
        assert!(d.typist.told("elsewhere", "", true));
        assert!(d.typist.word().starts_with("elsewhere"));
        // In the middle of a word nothing is guessed
        d.typist.told("else", "where", true);
        d.typist.told("else", "where", true);
        assert!(d.typist.shown().words.is_empty());
    }

    #[test]
    fn a_tap_in_the_program_loses_the_cursor_until_it_speaks() {
        let mut d = Desk::new(Kind::Text);
        d.types("say teh");
        // Nothing moved, but only the next key tells
        d.typist.tapped();
        assert!(d.typist.shown().words.is_empty() && !d.typist.caps());
        d.typist.told("Say teh", "", false);
        assert!(!d.typist.shown().words.is_empty());
        assert_eq!(d.types(" ").text, "Say teh ");
        d.types("more tex");
        d.typist.tapped();
        assert!(d.typist.shown().words.is_empty() && !d.typist.caps());
        let acts = d.typist.text("a", Duration::ZERO);
        assert_eq!(
            acts,
            [Act::Edit {
                erase: "".into(),
                text: "a".into()
            }]
        );
        d.typist.told("Say ", "teh more tex", false);
        assert_eq!(d.typist.before, "Say a");
        assert!(
            d.typist.shown().words.is_empty(),
            "in front of a word nothing is guessed"
        );
        // At the end of another word, typed on from there: only what was typed since is ever changed
        d.typist.tapped();
        d.typist.text("h", Duration::ZERO);
        d.typist.told("Say te", "", true);
        assert_eq!(d.typist.word(), "teh");
        assert_eq!(
            d.typist.text(" ", Duration::ZERO),
            [Act::Edit {
                erase: "".into(),
                text: " ".into()
            }]
        );
    }

    #[test]
    fn only_what_was_typed_here_is_corrected() {
        let mut d = Desk::new(Kind::Text);
        d.text = "Say teh".into();
        d.typist.told("Say teh", "", true);
        assert_eq!(d.types(" ").text, "Say teh ");
        d.types("teh");
        d.typist.moved();
        assert_eq!(d.types(" ").text, "Say teh teh ");
        assert_eq!(d.types("teh ").text, "Say teh teh the ");
    }
}
