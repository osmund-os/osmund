//! Contacts as vCard files: 3.0 and 4.0 (RFC 2426, RFC 6350) both ways, and enough of 2.1 to read what
//! older phones export.

use crate::numbers::dialable;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Number {
    /// Mobile, Home, Work or Other
    pub label: String,
    pub number: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Card {
    pub name: String,
    pub email: String,
    pub notes: String,
    pub favourite: bool,
    pub numbers: Vec<Number>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Version {
    V3,
    V4,
}

/// Joins lines that were folded to keep them short.
fn unfold(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in text.replace("\r\n", "\n").replace('\r', "\n").split('\n') {
        if let Some(last) = out.last_mut() {
            if let Some(rest) = line.strip_prefix([' ', '\t']) {
                last.push_str(rest);
                continue;
            }
            let quoted = last.split(':').next().is_some_and(is_quoted);
            if quoted && last.ends_with('=') {
                last.pop();
                last.push_str(line);
                continue;
            }
        }
        out.push(line.to_string());
    }
    out
}

fn is_quoted(head: &str) -> bool {
    head.to_uppercase().contains("QUOTED-PRINTABLE")
}

fn unquote(value: &str) -> String {
    let raw = value.as_bytes();
    let (mut out, mut i) = (Vec::with_capacity(raw.len()), 0);
    while i < raw.len() {
        let byte = value
            .get(i + 1..i + 3)
            .filter(|_| raw[i] == b'=')
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        out.push(byte.unwrap_or(raw[i]));
        i += if byte.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Splits at `by`, but not at an escaped one, and takes the escapes away.
fn fields(value: &str, by: Option<char>) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if Some(c) == by {
            out.push(String::new());
            continue;
        }
        let c = match c {
            '\\' => match chars.next() {
                Some('n' | 'N') => '\n',
                Some(other) => other,
                None => break,
            },
            c => c,
        };
        if let Some(last) = out.last_mut() {
            last.push(c);
        }
    }
    out
}

fn plain(value: &str) -> String {
    fields(value, None).concat().trim().to_string()
}

fn one_line<'a>(parts: impl IntoIterator<Item = &'a str>) -> String {
    parts
        .into_iter()
        .flat_map(str::split_whitespace)
        .collect::<Vec<_>>()
        .join(" ")
}

/// The name and parameters before a line's colon, and the value after it.
fn split_line(line: &str) -> Option<(String, String, &str)> {
    let mut quoted = false;
    let colon = line.find(|c| {
        quoted ^= c == '"';
        c == ':' && !quoted
    })?;
    let (head, value) = (&line[..colon], &line[colon + 1..]);
    let (name, params) = head.split_once(';').unwrap_or((head, ""));
    // "item1.TEL" is a TEL
    let name = name.rsplit('.').next()?.trim().to_uppercase();
    Some((name, params.replace('"', "").to_uppercase(), value))
}

fn strip_scheme<'a>(value: &'a str, scheme: &str) -> &'a str {
    match value.get(..scheme.len()) {
        Some(start) if start.eq_ignore_ascii_case(scheme) => &value[scheme.len()..],
        _ => value,
    }
}

#[derive(Default)]
struct Draft {
    card: Card,
    parts: String,
    company: String,
    emails: Vec<String>,
    notes: Vec<String>,
}

impl Draft {
    fn take(&mut self, name: &str, params: &str, value: &str) {
        match name {
            "FN" if self.card.name.is_empty() => {
                self.card.name = one_line([plain(value).as_str()]);
            }
            "N" => {
                let mut f = fields(value, Some(';'));
                f.resize(5, String::new());
                self.parts = one_line([3, 1, 2, 0, 4].map(|i: usize| f[i].as_str()));
            }
            "ORG" => {
                let f = fields(value, Some(';'));
                self.company = one_line(f.iter().map(String::as_str));
            }
            "EMAIL" => self
                .emails
                .push(strip_scheme(&plain(value), "mailto:").to_string()),
            "NOTE" => self.notes.push(plain(value)),
            "CATEGORIES" => {
                self.card.favourite |= fields(value, Some(',')).iter().any(|c| {
                    let c = c.trim_matches([' ', '*']).to_lowercase();
                    matches!(c.as_str(), "starred" | "favourites" | "favorites")
                });
            }
            "TEL" => {
                let value = plain(value);
                let number = strip_scheme(&value, "tel:").split(';').next().unwrap_or("");
                if dialable(number, "GB").is_err() {
                    return;
                }
                let is = |kind: &str| params.split([';', ',', '=']).any(|p| p == kind);
                let label = if is("CELL") || is("IPHONE") {
                    "Mobile"
                } else if is("WORK") {
                    "Work"
                } else if is("HOME") {
                    "Home"
                } else {
                    "Other"
                };
                self.card.numbers.push(Number {
                    label: label.into(),
                    number: number.trim().into(),
                });
            }
            _ => {}
        }
    }

    fn done(mut self) -> Option<Card> {
        self.emails.retain(|e| !e.is_empty());
        self.notes.retain(|n| !n.is_empty());
        let mut emails = self.emails.into_iter();
        self.card.email = emails.next().unwrap_or_default();
        // One email has a place of its own; the others are kept in the notes, not lost
        self.notes.extend(emails.map(|e| format!("Email: {e}")));
        self.card.notes = self.notes.join("\n");
        let number = self.card.numbers.first().map(|n| n.number.clone());
        let names = [
            self.card.name,
            self.parts,
            self.company,
            self.card.email.clone(),
            number.unwrap_or_default(),
        ];
        self.card.name = names.into_iter().find(|n| !n.is_empty())?;
        Some(self.card)
    }
}

pub fn read(text: &str) -> Vec<Card> {
    let (mut cards, mut draft) = (Vec::new(), None::<Draft>);
    for line in unfold(text) {
        let Some((name, params, value)) = split_line(&line) else {
            continue;
        };
        if name == "BEGIN" {
            draft = Some(Draft::default());
        } else if name == "END" {
            cards.extend(draft.take().and_then(Draft::done));
        } else if let Some(d) = draft.as_mut() {
            if is_quoted(&params) {
                d.take(&name, &params, &unquote(value));
            } else {
                d.take(&name, &params, value);
            }
        }
    }
    cards
}

fn escape(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace("\r\n", "\n")
        .replace('\n', "\\n")
        .replace(',', "\\,")
        .replace(';', "\\;")
}

/// Adds a line, folded so none is over 75 bytes and no letter is cut in half.
fn put(out: &mut String, line: &str) {
    let mut size = 0;
    for c in line.chars() {
        if size + c.len_utf8() > 75 {
            out.push_str("\r\n ");
            size = 1;
        }
        out.push(c);
        size += c.len_utf8();
    }
    out.push_str("\r\n");
}

pub fn write<'a>(cards: impl IntoIterator<Item = &'a Card>, version: Version) -> String {
    let mut out = String::new();
    for c in cards {
        let (first, last) = c.name.rsplit_once(' ').unwrap_or((&c.name, ""));
        put(&mut out, "BEGIN:VCARD");
        put(
            &mut out,
            if version == Version::V3 {
                "VERSION:3.0"
            } else {
                "VERSION:4.0"
            },
        );
        put(&mut out, &format!("FN:{}", escape(&c.name)));
        put(
            &mut out,
            &format!("N:{};{};;;", escape(last), escape(first)),
        );
        for n in &c.numbers {
            let kind = match n.label.as_str() {
                "Mobile" => "cell",
                "Home" => "home",
                "Work" => "work",
                _ => "voice",
            };
            let line = if version == Version::V3 {
                format!("TEL;TYPE={}:{}", kind.to_uppercase(), escape(&n.number))
            } else {
                let number: String = n
                    .number
                    .chars()
                    .filter(|c| c.is_ascii_digit() || "+*#".contains(*c))
                    .collect();
                format!("TEL;VALUE=uri;TYPE={kind}:tel:{number}")
            };
            put(&mut out, &line);
        }
        for (name, value) in [("EMAIL", &c.email), ("NOTE", &c.notes)] {
            if !value.is_empty() {
                put(&mut out, &format!("{name}:{}", escape(value)));
            }
        }
        if c.favourite {
            put(&mut out, "CATEGORIES:starred");
        }
        put(&mut out, "END:VCARD");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn number(label: &str, number: &str) -> Number {
        Number {
            label: label.into(),
            number: number.into(),
        }
    }

    #[test]
    fn what_is_written_reads_back_the_same() {
        let people = [
            Card {
                name: "Zoë O'Neill-Smith".into(),
                email: "zoe@example.com".into(),
                notes: "Line one\nLine two; with, marks \\ and a slash".into(),
                favourite: true,
                numbers: vec![number("Mobile", "+447700900123"), number("Work", "02079460123")],
            },
            Card {
                name: "Müller und Söhne Großhandelsgesellschaft für ungewöhnlich lange Namen im Adressbuch".into(),
                numbers: vec![number("Home", "+33612345678"), number("Other", "101")],
                ..Card::default()
            },
            Card { name: "NoNumber".into(), email: "n@example.com".into(), ..Card::default() },
        ];
        for version in [Version::V3, Version::V4] {
            let text = write(&people, version);
            assert!(
                text.split("\r\n").all(|l| l.len() <= 75),
                "lines are folded"
            );
            assert_eq!(read(&text), people);
        }
    }

    #[test]
    fn other_phones_files_are_read() {
        let text = "BEGIN:VCARD\nVERSION:3.0\nN:Lovelace;Ada;;;\nitem1.TEL;TYPE=CELL:+44 7700 900\n 456\n\
                    EMAIL;TYPE=HOME:a@example.com\nEMAIL:b@example.com\nCATEGORIES:myContacts,starred\n\
                    PHOTO;ENCODING=b:AAAA\n BBBB\nEND:VCARD\n\
                    BEGIN:VCARD\nVERSION:2.1\nN;CHARSET=UTF-8;ENCODING=QUOTED-PRINTABLE:Caf=C3=\n=A9;;;;\n\
                    TEL;CELL:07700900789\nTEL:call me\nEND:VCARD\nBEGIN:VCARD\nEND:VCARD\n";
        let cards = read(text);
        assert_eq!(cards.len(), 2, "an empty card is nobody");
        assert_eq!(cards[0].name, "Ada Lovelace");
        assert!(cards[0].favourite);
        assert_eq!(cards[0].numbers, [number("Mobile", "+44 7700 900456")]);
        assert_eq!(cards[0].email, "a@example.com");
        assert!(
            cards[0].notes.contains("b@example.com"),
            "a second email is kept"
        );
        assert_eq!(cards[1].name, "Café");
        assert_eq!(cards[1].numbers, [number("Mobile", "07700900789")]);
    }
}
