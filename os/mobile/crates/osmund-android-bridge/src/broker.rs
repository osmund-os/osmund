//! What an Android app may ask of the phone, and what the phone does about it.
//!
//! Calls, texts, contacts and the modem belong to OSmund's own apps. There is no outcome here that
//! places a call or sends a text: the most an app can do is open our app with the number filled in.

use crate::link::good_package;
use std::collections::{BTreeMap, BTreeSet};

const LONGEST_NUMBER: usize = 24; // what /usr/lib/osmund/telephony accepts
const LONGEST_TEXT: usize = 2000;
const MOST_PEOPLE: usize = 20;

/// One detail of a contact. An app asks for one kind and gets only that.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Detail {
    Phone,
    Email,
    Address,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    pub id: String,
    pub name: String,
    pub phones: Vec<String>,
    pub emails: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ask {
    /// An intent that opens something: its link (`tel:`, `sms:`, `https:`) and any text with it.
    /// `ACTION_CALL` and `ACTION_DIAL` both come here, and mean the same.
    Open {
        link: String,
        text: String,
    },
    /// "Choose a contact"
    PickContact {
        want: Detail,
    },
    /// "Read all contacts"
    ReadContacts,
    /// Files come as descriptors, never as paths. This is only how many.
    Share {
        kind: String,
        text: String,
        files: u32,
    },
    Notify {
        id: u32,
        title: String,
        text: String,
    },
    Unnotify {
        id: u32,
    },
    Copy {
        text: String,
    },
    Paste,
}

/// What our side does. Everything that shows something names the app that asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Act {
    /// Our Phone app, waiting for the person to press Call. `code` is for numbers with * or #,
    /// which can change settings at the phone company: the app must say so.
    OpenPhone {
        number: String,
        code: bool,
    },
    /// Our Messages app with a draft, waiting for the person to press Send.
    OpenMessages {
        to: Vec<String>,
        draft: String,
    },
    OpenWeb {
        link: String,
    },
    /// Our own picker. The app hears only the choice.
    PickContact {
        want: Detail,
    },
    GiveContacts {
        cards: Vec<Card>,
    },
    ShowShare {
        kind: String,
        text: String,
        files: u32,
    },
    ShowNotification {
        key: String,
        title: String,
        text: String,
    },
    RemoveNotification {
        key: String,
    },
    SetClipboard {
        text: String,
    },
    GiveClipboard,
    Refuse(&'static str),
}

/// Which contacts an app may see. Nobody is in here until the owner puts them in.
#[derive(Debug, Default)]
pub struct Broker {
    scopes: BTreeMap<String, BTreeSet<String>>,
}

impl Broker {
    pub fn allow_contact(&mut self, package: &str, card: &str) {
        self.scopes
            .entry(package.into())
            .or_default()
            .insert(card.into());
    }

    pub fn forget(&mut self, package: &str) {
        self.scopes.remove(package);
    }

    /// `front` is whether this app is the one on screen, as the phone knows it. Only that one may
    /// open things or touch the clipboard, so nothing jumps up from the background.
    pub fn decide(&self, package: &str, front: bool, ask: &Ask, contacts: &[Card]) -> Act {
        if !good_package(package) {
            return Act::Refuse("not a package name");
        }
        let needs_front = !matches!(
            ask,
            Ask::ReadContacts | Ask::Notify { .. } | Ask::Unnotify { .. }
        );
        if needs_front && !front {
            return Act::Refuse("only the app on screen may do this");
        }
        match ask {
            Ask::Open { link, text } => open(link, text),
            Ask::PickContact { want } => Act::PickContact { want: *want },
            Ask::ReadContacts => {
                let may = self.scopes.get(package);
                let cards = contacts
                    .iter()
                    .filter(|c| may.is_some_and(|m| m.contains(&c.id)))
                    .cloned();
                // Nothing chosen looks like an empty phone book, so apps carry on
                Act::GiveContacts {
                    cards: cards.collect(),
                }
            }
            Ask::Share { kind, text, files } => match clean_kind(kind) {
                Some(kind) => Act::ShowShare {
                    kind,
                    text: clean(text, LONGEST_TEXT),
                    files: *files,
                },
                None => Act::Refuse("not a kind of file"),
            },
            Ask::Notify { id, title, text } => Act::ShowNotification {
                key: key(package, *id),
                title: line(title, 200),
                text: clean(text, LONGEST_TEXT),
            },
            Ask::Unnotify { id } => Act::RemoveNotification {
                key: key(package, *id),
            },
            Ask::Copy { text } => Act::SetClipboard { text: text.clone() },
            Ask::Paste => Act::GiveClipboard,
        }
    }
}

/// One app cannot name, replace or remove another's notification.
fn key(package: &str, id: u32) -> String {
    format!("android.{package}/{id}")
}

fn open(link: &str, text: &str) -> Act {
    let Some((scheme, rest)) = link.split_once(':') else {
        return Act::Refuse("not a link");
    };
    match scheme.to_ascii_lowercase().as_str() {
        "tel" | "voicemail" => match unescape(rest).as_deref().and_then(number) {
            Some(number) => Act::OpenPhone {
                code: number.contains(['*', '#']),
                number,
            },
            None => Act::Refuse("not a phone number"),
        },
        "sms" | "smsto" | "mms" | "mmsto" => {
            let (people, query) = rest.split_once('?').unwrap_or((rest, ""));
            let Some(people) = unescape(people) else {
                return Act::Refuse("not a link");
            };
            let people: Vec<_> = people
                .split([',', ';'])
                .filter(|p| !p.trim().is_empty())
                .collect();
            let to: Option<Vec<_>> = people.iter().map(|p| number(p)).collect();
            let Some(to) = to.filter(|t| t.len() <= MOST_PEOPLE) else {
                return Act::Refuse("not a phone number");
            };
            let body = query
                .split('&')
                .find_map(|q| q.strip_prefix("body="))
                .and_then(unescape);
            Act::OpenMessages {
                to,
                draft: clean(body.as_deref().unwrap_or(text), LONGEST_TEXT),
            }
        }
        "http" | "https"
            if link.len() <= 4096
                && !link.contains(|c: char| c.is_whitespace() || c.is_control()) =>
        {
            Act::OpenWeb { link: link.into() }
        }
        _ => Act::Refuse("no app of ours opens this"),
    }
}

/// Undoes %41 and the like. None if it is broken or not text.
fn unescape(s: &str) -> Option<String> {
    let (mut out, mut b) = (Vec::new(), s.as_bytes());
    while let [first, rest @ ..] = b {
        b = rest;
        if *first == b'%' {
            let digits = rest
                .first_chunk::<2>()
                .filter(|d| d.iter().all(u8::is_ascii_hexdigit))?;
            out.push(u8::from_str_radix(std::str::from_utf8(digits).ok()?, 16).ok()?);
            b = &rest[2..];
        } else {
            out.push(*first);
        }
    }
    String::from_utf8(out).ok()
}

/// A number without its spaces and brackets. None if anything else is in it.
fn number(s: &str) -> Option<String> {
    let n: String = s
        .chars()
        .filter(|c| !matches!(c, ' ' | '-' | '.' | '(' | ')' | '/'))
        .collect();
    let digits = n.strip_prefix('+').unwrap_or(&n);
    let good = digits.bytes().any(|b| b.is_ascii_digit())
        && digits
            .bytes()
            .all(|b| b.is_ascii_digit() || b == b'*' || b == b'#')
        && n.len() <= LONGEST_NUMBER;
    good.then_some(n)
}

/// Text without what could disguise it: control codes and marks that turn its direction round.
fn clean(s: &str, most: usize) -> String {
    let hides = |c: char| {
        (c.is_control() && c != '\n')
            || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{200e}' | '\u{200f}')
    };
    s.chars().filter(|c| !hides(*c)).take(most).collect()
}

fn line(s: &str, most: usize) -> String {
    clean(s, most).replace('\n', " ")
}

fn clean_kind(k: &str) -> Option<String> {
    let (a, b) = k.split_once('/')?;
    let word = |w: &str| {
        !w.is_empty()
            && w.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"+-.*_".contains(&b))
    };
    (k.len() <= 100 && word(a) && word(b)).then(|| k.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    const X: &str = "com.twitter.android";

    fn ask(a: Ask) -> Act {
        Broker::default().decide(X, true, &a, &[])
    }
    fn link(l: &str) -> Act {
        ask(Ask::Open {
            link: l.into(),
            text: String::new(),
        })
    }

    #[test]
    fn a_call_only_fills_in_the_number() {
        let phone = |n: &str, code| Act::OpenPhone {
            number: n.into(),
            code,
        };
        assert_eq!(
            link("tel:+44%2020-7946%200018"),
            phone("+442079460018", false)
        );
        assert_eq!(link("TEL:(020) 7946 0018"), phone("02079460018", false));
        assert_eq!(
            link("tel:*%2306%23"),
            phone("*#06#", true),
            "a code is shown, and marked"
        );
        assert_eq!(link("tel:**21*0900123%23"), phone("**21*0900123#", true));
        for bad in [
            "tel:",
            "tel:abc",
            "tel:12;34",
            "tel:%4",
            "tel:%zz",
            "tel:%+1",
            "tel:1\n2",
            &format!("tel:{}", "1".repeat(25)),
        ] {
            assert!(matches!(link(bad), Act::Refuse(_)), "{bad:?}");
        }
    }

    #[test]
    fn a_text_is_only_a_draft() {
        let draft = |to: &[&str], d: &str| Act::OpenMessages {
            to: to.iter().map(|s| s.to_string()).collect(),
            draft: d.into(),
        };
        assert_eq!(
            link("smsto:07700%20900123?body=Hi%20there%0Ayou"),
            draft(&["07700900123"], "Hi there\nyou")
        );
        assert_eq!(
            link("sms:+447700900123,07700900456"),
            draft(&["+447700900123", "07700900456"], "")
        );
        let a = Ask::Open {
            link: "sms:07700900123".into(),
            text: "from\u{202e}the app\u{7}".into(),
        };
        assert_eq!(ask(a), draft(&["07700900123"], "fromthe app"));
        assert!(matches!(link("sms:07700900123,evil"), Act::Refuse(_)));
        assert!(matches!(
            link(&format!("sms:{}", "1,".repeat(21))),
            Act::Refuse(_)
        ));
    }

    #[test]
    fn other_links() {
        assert_eq!(
            link("https://example.org/a?b"),
            Act::OpenWeb {
                link: "https://example.org/a?b".into()
            }
        );
        for bad in [
            "file:///home/x",
            "intent:#Intent;end",
            "javascript:1",
            "https://a b",
            "nothing",
        ] {
            assert!(matches!(link(bad), Act::Refuse(_)), "{bad}");
        }
    }

    #[test]
    fn contacts_are_hidden_until_chosen() {
        let card = |id: &str| Card {
            id: id.into(),
            name: id.into(),
            phones: vec![],
            emails: vec![],
        };
        let all = [card("ann"), card("bob")];
        let mut b = Broker::default();
        let read = |b: &Broker, p: &str| match b.decide(p, false, &Ask::ReadContacts, &all) {
            Act::GiveContacts { cards } => cards.into_iter().map(|c| c.id).collect::<Vec<_>>(),
            other => panic!("{other:?}"),
        };
        assert!(read(&b, X).is_empty());
        b.allow_contact(X, "bob");
        assert_eq!(read(&b, X), ["bob"]);
        assert!(read(&b, "org.other.app").is_empty());
        b.forget(X);
        assert!(read(&b, X).is_empty());
        assert_eq!(
            ask(Ask::PickContact {
                want: Detail::Phone
            }),
            Act::PickContact {
                want: Detail::Phone
            }
        );
    }

    #[test]
    fn the_background_is_quiet() {
        let b = Broker::default();
        let open = Ask::Open {
            link: "tel:123".into(),
            text: String::new(),
        };
        for a in [
            open,
            Ask::Paste,
            Ask::Copy { text: "x".into() },
            Ask::PickContact {
                want: Detail::Email,
            },
            Ask::Share {
                kind: "text/plain".into(),
                text: "x".into(),
                files: 0,
            },
        ] {
            assert!(
                matches!(b.decide(X, false, &a, &[]), Act::Refuse(_)),
                "{a:?}"
            );
        }
    }

    #[test]
    fn notifications_keep_to_their_own_app() {
        let show = |p: &str| {
            Broker::default().decide(
                p,
                false,
                &Ask::Notify {
                    id: 1,
                    title: "a\nb".into(),
                    text: "t".into(),
                },
                &[],
            )
        };
        let Act::ShowNotification { key, title, .. } = show(X) else {
            panic!()
        };
        assert_eq!(
            (key.as_str(), title.as_str()),
            ("android.com.twitter.android/1", "a b")
        );
        assert_ne!(show(X), show("org.other.app"));
        assert!(matches!(show("../x"), Act::Refuse(_)));
    }

    #[test]
    fn shares_pass_through() {
        let s = |kind: &str| {
            ask(Ask::Share {
                kind: kind.into(),
                text: "hi".into(),
                files: 2,
            })
        };
        assert_eq!(
            s("image/PNG"),
            Act::ShowShare {
                kind: "image/png".into(),
                text: "hi".into(),
                files: 2
            }
        );
        assert!(matches!(s("../../x"), Act::Refuse(_)));
    }
}
