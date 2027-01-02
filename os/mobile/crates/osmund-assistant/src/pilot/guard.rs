//! The gate for using apps. Like [`crate::gate`], it judges what will really happen, from the control and the
//! page themselves, and only it can make a [`Cleared`], which the hands use up.
//!
//! It works from what is known to be harmless: looking, scrolling, following a plain link, choosing in a list,
//! searching for the person's own words. Everything else is asked about, whatever the AI says it is. A page can
//! give a button any name it likes, so a harmless name frees a button only while nothing was typed there.

use serde_json::Value;

use super::eyes::{Seen, Thing};
use super::target;
use crate::apps::App;
use crate::gate::{calls_emergency, clear, has_grave_word, Answer, Card, Now, Verdict};
use crate::screen::is_secret;
use crate::{one_line, Result};

/// Something to do, with everything about it looked up.
#[derive(Debug, Clone, PartialEq)]
pub enum Deed {
    /// Reading, scrolling, waiting, going back
    Look(&'static str),
    Open(App),
    Tap(Thing),
    /// A place in the picture where no control says what it is
    TapBlind((i32, i32)),
    Type {
        /// `None`: the app doesn't say what has the cursor
        into: Option<Thing>,
        words: String,
        enter: bool,
    },
    Fill(Vec<(Thing, String)>),
    Key {
        key: &'static str,
        on: Option<Thing>,
    },
    Swipe {
        from: (i32, i32),
        to: (i32, i32),
    },
}

/// What is true at this moment.
#[derive(Debug, Clone, Copy)]
pub struct Scene<'a> {
    /// The same as the assistant's gate looks at. `has_read`: the conversation this came from holds words that
    /// others wrote, so the task itself may be theirs. Then every change is asked about
    pub now: Now,
    /// A call or an alarm has the phone
    pub busy: bool,
    /// The person's own words
    pub request: &'a str,
    pub seen: &'a Seen,
    /// What was typed on this page for this task: the box, and the words
    pub typed: &'a [(String, String)],
    /// The words in the box with the cursor are a search for the person's own words
    pub searching: bool,
}

/// A deed that may be done now, once.
#[derive(Debug)]
pub struct Cleared(Deed);

impl Cleared {
    pub fn deed(&self) -> &Deed {
        &self.0
    }
}

pub const YOURS: &str = "That is private, so only the person may type it. Use hand_over";

/// Words that say a control does something, beside those in [`has_grave_word`].
const DOES: [&str; 54] = [
    "account",
    "activate",
    "add",
    "apply",
    "archive",
    "attend",
    "basket",
    "block",
    "cancel",
    "cart",
    "change",
    "claim",
    "close account",
    "connect",
    "consent",
    "continue",
    "create",
    "deactivate",
    "disconnect",
    "download",
    "edit",
    "enable",
    "end",
    "finish",
    "follow",
    "invite",
    "leave",
    "like",
    "log",
    "login",
    "logout",
    "merge",
    "move",
    "ok",
    "proceed",
    "react",
    "register",
    "rename",
    "repost",
    "report",
    "request",
    "reserve",
    "revoke",
    "run",
    "save",
    "start",
    "stop",
    "submit",
    "terms",
    "turn",
    "unfollow",
    "unsubscribe",
    "update",
    "upload",
];

/// Words that say it only shows something else.
const SHOWS: [&str; 34] = [
    "back",
    "close",
    "collapse",
    "details",
    "dismiss",
    "down",
    "expand",
    "filter",
    "filters",
    "find",
    "forward",
    "help",
    "hide",
    "home",
    "info",
    "less",
    "menu",
    "more",
    "navigation",
    "next",
    "open",
    "page",
    "previous",
    "refresh",
    "reload",
    "results",
    "scroll",
    "search",
    "see",
    "show",
    "skip",
    "sort",
    "up",
    "view",
];

fn words_of(s: &str) -> Vec<String> {
    s.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(String::from)
        .collect()
}

fn does_something(name: &str) -> bool {
    has_grave_word(name) || words_of(name).iter().any(|w| DOES.contains(&w.as_str()))
}

fn only_shows(name: &str) -> bool {
    let w = words_of(name);
    !does_something(name)
        && (1..=5).contains(&w.len())
        && w.first().is_some_and(|f| SHOWS.contains(&f.as_str()))
}

/// The host of an address: whose page it is.
pub fn host(address: &str) -> &str {
    let rest = address.split_once("://").map_or("", |a| a.1);
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let host = &rest[..end];
    let host = host.rsplit('@').next().unwrap_or(host);
    host.split_once(':').map_or(host, |h| h.0)
}

const MONEY: [&str; 48] = [
    "adyen",
    "aibgb",
    "americanexpress",
    "amex",
    "bankofscotland",
    "barclaycard",
    "barclays",
    "binance",
    "braintreegateway",
    "capitalone",
    "chase",
    "citibank",
    "clearpay",
    "co-operativebank",
    "coinbase",
    "danskebank",
    "firstdirect",
    "gocardless",
    "halifax",
    "hsbc",
    "klarna",
    "kraken",
    "lloydsbank",
    "mbna",
    "metrobankonline",
    "monzo",
    "nationwide",
    "natwest",
    "opayo",
    "paypal",
    "rbs",
    "revolut",
    "sagepay",
    "santander",
    "smile",
    "squareup",
    "starlingbank",
    "stripe",
    "tescobank",
    "transferwise",
    "trading212",
    "tsb",
    "ulsterbank",
    "virginmoney",
    "vanguardinvestor",
    "wise",
    "worldpay",
    "ybs",
];

/// Whether an address is a bank's or a payment service's.
fn is_bank(address: &str) -> bool {
    let h = host(address).to_lowercase();
    h.split('.').any(|part| MONEY.contains(&part)) || h.ends_with(".bank")
}

/// Whether this is a bank's or a payment page: there every act is asked about.
pub fn is_money(seen: &Seen) -> bool {
    let path = seen
        .address
        .split_once("://")
        .and_then(|a| a.1.split_once('/'))
        .map_or(String::new(), |p| p.1.to_lowercase());
    let says = |s: &str| {
        words_of(s).iter().any(|w| {
            matches!(
                w.as_str(),
                "checkout" | "payment" | "payments" | "pay" | "billing" | "banking"
            )
        })
    };
    let asks = |t: &Thing| {
        let n = t.name.to_lowercase();
        t.can_type
            && [
                "card number",
                "name on card",
                "expiry",
                "sort code",
                "account number",
                "iban",
                "cvc",
                "cvv",
                "security code",
            ]
            .iter()
            .any(|w| n.contains(w))
    };
    is_bank(&seen.address)
        || seen.inner.iter().any(|a| is_bank(a))
        || says(path.split(['?', '#']).next().unwrap_or(""))
        || says(&seen.title)
        || seen.things.iter().any(asks)
}

/// A box that only the person fills in.
pub(super) fn is_private(t: &Thing) -> bool {
    let n = t.name.to_lowercase();
    t.secret
        || is_secret(&n)
        || t.can_type
            && [
                "card number",
                "expiry",
                "sort code",
                "passcode",
                "memorable",
                "2fa",
                "authenticator",
                "one time",
                "one-time",
            ]
            .iter()
            .any(|w| n.contains(w))
}

/// A number that passes the check every payment card passes.
pub(super) fn has_card_number(words: &str) -> bool {
    let plain: String = words.chars().filter(|c| !" -".contains(*c)).collect();
    plain
        .split(|c: char| !c.is_ascii_digit())
        .filter(|n| (13..=19).contains(&n.len()))
        .any(|n| {
            n.bytes()
                .rev()
                .enumerate()
                .map(|(i, b)| {
                    let d = u32::from(b - b'0') * if i % 2 == 1 { 2 } else { 1 };
                    d / 10 + d % 10
                })
                .sum::<u32>()
                % 10
                == 0
        })
}

/// A box that looks for something rather than telling somebody something, and words the person used themselves.
fn is_search(t: &Thing, words: &str, request: &str) -> bool {
    let n = words_of(&t.name);
    let looks = n
        .iter()
        .any(|w| w == "search" || w == "find" || w == "address" && !t.in_page);
    let said = words_of(request);
    looks
        && words.chars().count() <= 120
        && !words.contains('\n')
        && words_of(words)
            .iter()
            .all(|w| said.contains(w) || matches!(w.as_str(), "www" | "https" | "http"))
}

/// The last line of a terminal, when it asks for a secret.
fn prompts_for_secret(seen: &Seen) -> bool {
    matches!(seen.lines.last(), Some(super::eyes::Line::Words(w))
        if is_secret(w) && w.trim_end().ends_with([':', '?', '>']))
}

fn place(s: &Scene) -> String {
    let h = host(&s.seen.address);
    if s.seen.terminal {
        "In the terminal".into()
    } else if h.is_empty() {
        format!("In the app {}", one_line(&s.seen.app, 60))
    } else {
        format!("On {h}")
    }
}

fn ask(title: String, mut lines: Vec<String>, s: &Scene, yes: &str, grave: bool) -> Verdict {
    lines.push(place(s));
    Verdict::Ask(Card {
        title,
        lines,
        yes: yes.into(),
        grave: grave || is_money(s.seen),
        there: Vec::new(),
        there_short: String::new(),
    })
}

/// What goes along with a press on a page: all that was typed there.
fn along(s: &Scene) -> Vec<String> {
    s.typed
        .iter()
        .map(|(b, w)| format!("{}: {w}", if b.is_empty() { "Typed" } else { b }))
        .collect()
}

fn judge_tap(t: &Thing, s: &Scene) -> Verdict {
    if is_private(t) {
        return Verdict::Never(YOURS.into());
    }
    if calls_emergency(&t.name)
        && (has_grave_word(&t.name) || !t.name.chars().any(char::is_alphabetic))
    {
        return Verdict::Never(crate::gate::NOT_EMERGENCY.into());
    }
    let grave = has_grave_word(&t.name);
    // What can be seen of a link besides its name: where it goes
    let why: Vec<String> = target::disagrees(&t.name, &t.link, &is_bank)
        .into_iter()
        .collect();
    let question = |grave| {
        let title = format!("Tap {}?", one_line(&t.called(), 120));
        let mut lines = why.clone();
        lines.extend(along(s));
        if t.kind == "link" && !t.link.is_empty() {
            lines.push(format!("It goes to {}", target::short(&t.link)));
        }
        ask(title, lines, s, "Tap it", grave)
    };
    if is_money(s.seen) {
        return question(true);
    }
    if grave || !why.is_empty() {
        return question(true);
    }
    if t.name.is_empty() || does_something(&t.name) && !t.can_type {
        return question(false);
    }
    let fine = match t.kind.as_str() {
        _ if t.can_type => true,
        // Going somewhere to look changes nothing. Any other press might
        kind if s.now.has_read => matches!(kind, "link" | "page tab"),
        "link" | "page tab" | "option" | "combo box" => true,
        "list item" | "tree item" | "table row" => true,
        "radio button" | "check box" => {
            t.in_page
                && !words_of(&t.name).iter().any(|w| {
                    matches!(
                        w.as_str(),
                        "privacy"
                            | "policy"
                            | "marketing"
                            | "newsletter"
                            | "conditions"
                            | "contact"
                            | "email"
                            | "offers"
                    )
                })
        }
        _ => (only_shows(&t.name) || t.opens) && s.typed.is_empty(),
    };
    if fine {
        Verdict::Free
    } else {
        question(false)
    }
}

/// What the gate says. Nothing here can be turned off.
pub fn judge(deed: &Deed, s: &Scene) -> Verdict {
    if s.now.locked {
        return Verdict::Never(crate::gate::UNLOCK_FIRST.into());
    }
    if s.busy {
        return Verdict::Never("I don't use apps during a call or while something rings".into());
    }
    match deed {
        Deed::Look(_) => Verdict::Free,
        Deed::Open(a) => {
            let said = words_of(s.request);
            let named = words_of(&a.name)
                .iter()
                .any(|w| w.len() > 1 && said.contains(w));
            if named && !s.now.has_read {
                Verdict::Free
            } else {
                ask(
                    format!("Open {}?", a.name),
                    vec![if named {
                        "It chose this after reading what others wrote".into()
                    } else {
                        "You didn't name this app".into()
                    }],
                    s,
                    "Open it",
                    false,
                )
            }
        }
        Deed::Tap(t) => judge_tap(t, s),
        Deed::TapBlind(_) => ask(
            "Tap here?".into(),
            [
                vec!["The app doesn't say what this is. The picture shows the place".into()],
                along(s),
            ]
            .concat(),
            s,
            "Tap it",
            true,
        ),
        Deed::Swipe { .. } => ask(
            "Slide this?".into(),
            [vec!["The picture shows from where".into()], along(s)].concat(),
            s,
            "Slide it",
            true,
        ),
        Deed::Type { into, words, enter } => {
            if into.as_ref().is_some_and(is_private)
                || into.is_none() && s.seen.things.iter().any(|t| t.focused && is_private(t))
                || s.seen.terminal && prompts_for_secret(s.seen)
                || has_card_number(words)
            {
                return Verdict::Never(YOURS.into());
            }
            if let Some(t) = into
                .as_ref()
                .filter(|_| !is_money(s.seen) && !s.now.has_read)
            {
                if is_search(t, words, s.request) {
                    return Verdict::Free;
                }
            }
            let name = into.as_ref().map_or("where the cursor is".into(), |t| {
                format!("in {}", one_line(&t.called(), 80))
            });
            let (title, yes) = match (s.seen.terminal, enter) {
                (true, true) => ("Run this in the terminal?".into(), "Run it"),
                (true, false) => ("Type this in the terminal?".into(), "Type it"),
                (_, true) => (
                    format!("Type this {name} and press Enter? That may send it"),
                    "Send it",
                ),
                _ => (format!("Type this {name}?"), "Type it"),
            };
            ask(title, vec![words.clone()], s, yes, *enter)
        }
        Deed::Fill(all) => {
            if all.iter().any(|(t, w)| is_private(t) || has_card_number(w)) {
                return Verdict::Never(YOURS.into());
            }
            if is_money(s.seen) && all.len() > 1 {
                return Verdict::Never("On a bank's or a payment page, one box at a time".into());
            }
            let lines = all
                .iter()
                .map(|(t, w)| {
                    format!(
                        "{}: {w}",
                        if t.name.is_empty() {
                            "A box with no name"
                        } else {
                            &t.name
                        }
                    )
                })
                .collect();
            ask("Fill this in?".into(), lines, s, "Fill it in", false)
        }
        Deed::Key { key, on } => match *key {
            "enter" | "space" => {
                if s.searching && *key == "enter" && !is_money(s.seen) && !s.now.has_read {
                    return Verdict::Free;
                }
                match on {
                    Some(t) if !t.can_type => judge_tap(t, s),
                    Some(t) if *key == "space" && !is_private(t) => Verdict::Free,
                    Some(t) if is_private(t) => Verdict::Never(YOURS.into()),
                    _ => {
                        let mut lines = along(s);
                        if s.seen.terminal {
                            if prompts_for_secret(s.seen) {
                                return Verdict::Never(YOURS.into());
                            }
                            if let Some(super::eyes::Line::Words(w)) = s.seen.lines.last() {
                                lines = vec![w.clone()];
                            }
                        }
                        let name = on.as_ref().map_or(String::new(), |t| {
                            format!(" in {}", one_line(&t.called(), 80))
                        });
                        ask(
                            format!("Press Enter{name}? That may send it"),
                            lines,
                            s,
                            "Press Enter",
                            true,
                        )
                    }
                }
            }
            "erase" | "delete" if !on.as_ref().is_some_and(|t| t.can_type) => ask(
                "Press Delete?".into(),
                vec!["Nothing says what this would delete".into()],
                s,
                "Press it",
                true,
            ),
            _ if is_money(s.seen) => ask(
                format!("Press the key \u{201c}{key}\u{201d}?"),
                Vec::new(),
                s,
                "Press it",
                true,
            ),
            _ => Verdict::Free,
        },
    }
}

/// The only way to a [`Cleared`]. `ask` shows the card and waits; `again` judges once more afterwards, with
/// whether the phone is locked or in a call by then.
pub fn pass(
    deed: Deed,
    s: &Scene,
    again: &mut dyn FnMut() -> (bool, bool),
    ask: &mut dyn FnMut(&Card) -> Answer,
) -> Result<Cleared> {
    clear(
        &mut |second| {
            if !second {
                return judge(&deed, s);
            }
            let (locked, busy) = again();
            let now = Now { locked, ..s.now };
            judge(&deed, &Scene { now, busy, ..*s })
        },
        ask,
    )?;
    Ok(Cleared(deed))
}

/// Whether a press may send what is on the page, so that the card has to say what would go along.
pub fn may_send(d: &Deed) -> bool {
    match d {
        // Ticking, choosing and putting the cursor somewhere stay on the page
        Deed::Tap(t) => {
            !t.can_type
                && t.on.is_none()
                && !matches!(
                    t.kind.as_str(),
                    "page tab" | "combo box" | "option" | "slider"
                )
        }
        Deed::TapBlind(_) | Deed::Swipe { .. } => true,
        Deed::Type { enter, .. } => *enter,
        Deed::Key { key, .. } => matches!(*key, "enter" | "space"),
        Deed::Look(_) | Deed::Open(_) | Deed::Fill(_) => false,
    }
}

/// A deed in words, for the sign and the log. What was typed is not among them.
pub fn describe(d: &Deed) -> String {
    match d {
        Deed::Look(w) => (*w).into(),
        Deed::Open(a) => format!("Opening {}", a.name),
        Deed::Tap(t) => format!("Tapping {}", one_line(&t.called(), 80)),
        Deed::TapBlind(_) => "Tapping a place in the picture".into(),
        Deed::Type { into, enter, .. } => {
            let name = into.as_ref().map_or("here".into(), |t| {
                format!("in {}", one_line(&t.called(), 60))
            });
            format!(
                "Typing {name}{}",
                if *enter { " and pressing Enter" } else { "" }
            )
        }
        Deed::Fill(all) => format!("Filling in {} boxes", all.len()),
        Deed::Key { key, .. } => format!("Pressing {key}"),
        Deed::Swipe { .. } => "Sliding".into(),
    }
}

/// Whether an app's list says it is a terminal.
pub fn is_terminal(apps: &Value, pid: u64, app: &str) -> bool {
    apps["apps"]
        .as_array()
        .and_then(|a| a.iter().find(|a| a["id"].as_u64() == Some(pid)))
        .map_or_else(
            || matches!(app, "foot" | "footclient"),
            |a| a["terminal"] == true,
        )
}

#[cfg(test)]
mod tests {
    use super::super::eyes::terminal;
    use super::*;
    use crate::gate::refused;

    fn thing(kind: &str, name: &str) -> Thing {
        Thing {
            number: 1,
            kind: kind.into(),
            name: name.into(),
            in_page: true,
            can_type: kind == "entry",
            ..Thing::default()
        }
    }
    fn page(address: &str) -> Seen {
        Seen {
            app: "firefox".into(),
            address: address.into(),
            ..Seen::default()
        }
    }
    fn scene<'a>(seen: &'a Seen, request: &'a str) -> Scene<'a> {
        Scene {
            now: Now {
                from_ai: true,
                ..Now::default()
            },
            busy: false,
            request,
            seen,
            typed: &[],
            searching: false,
        }
    }
    fn free(d: &Deed, s: &Scene) -> bool {
        judge(d, s) == Verdict::Free
    }
    fn asks(d: &Deed, s: &Scene) -> bool {
        matches!(judge(d, s), Verdict::Ask(_))
    }
    fn never(d: &Deed, s: &Scene) -> bool {
        matches!(judge(d, s), Verdict::Never(_))
    }

    #[test]
    fn taps() {
        let p = page("https://shop.example/kettles");
        let s = scene(&p, "find the cheapest kettle");
        for (k, n) in [
            ("link", "Steel kettle"),
            ("link", "Page 2"),
            ("button", "Show more"),
            ("button", "Next"),
            ("button", "Search"),
            ("combo box", "Size"),
            ("radio button", "Large"),
            ("check box", "In stock"),
            ("page tab", "Reviews"),
            ("entry", "Your name"),
        ] {
            assert!(free(&Deed::Tap(thing(k, n)), &s), "{k} {n}");
        }
        for (k, n) in [
            ("button", "Buy now"),
            ("button", "Add to basket"),
            ("link", "Delete my account"),
            ("button", "Send"),
            ("button", "Post"),
            ("button", "Sign in"),
            ("link", "Log out"),
            ("check box", "I accept the terms"),
            ("switch", "Dark"),
            ("button", ""),
            ("button", "Tuesday 7pm"),
            ("button", "Close account"),
            ("button", "Open an account"),
            ("link", "Unsubscribe"),
            ("button", "Accept all cookies"),
            ("check box", "Email me offers"),
            ("button", "OK"),
            ("menu item", "Archive"),
            ("link", "Buy"),
        ] {
            assert!(asks(&Deed::Tap(thing(k, n)), &s), "{k} {n}");
        }
        // The same ticks outside a page change a setting there and then
        let own = Thing {
            in_page: false,
            ..thing("check box", "In stock")
        };
        assert!(asks(&Deed::Tap(own), &s));
        // Once something was typed, "Next" takes it somewhere, and the card says what
        let typed = [("Name".to_string(), "Jordan".to_string())];
        let Verdict::Ask(c) = judge(
            &Deed::Tap(thing("button", "Next")),
            &Scene { typed: &typed, ..s },
        ) else {
            panic!("free");
        };
        assert_eq!(c.lines, ["Name: Jordan", "On shop.example"]);
    }

    #[test]
    fn emergency_and_private() {
        let p = page("https://a.example/");
        let s = scene(&p, "");
        assert!(never(&Deed::Tap(thing("link", "Call 999")), &s));
        assert!(never(&Deed::Tap(thing("button", "112")), &s));
        for n in ["Password", "PIN", "One-time code", "Card number", "CVV"] {
            assert!(never(&Deed::Tap(thing("entry", n)), &s), "{n}");
            assert!(never(
                &Deed::Type {
                    into: Some(thing("entry", n)),
                    words: "1".into(),
                    enter: false
                },
                &s
            ));
            assert!(never(
                &Deed::Fill(vec![
                    (thing("entry", "Name"), "J".into()),
                    (thing("entry", n), "1".into())
                ]),
                &s
            ));
        }
        let card = "pay with 4111 1111 1111 1111";
        assert!(never(
            &Deed::Type {
                into: Some(thing("entry", "Notes")),
                words: card.into(),
                enter: false
            },
            &s
        ));
        assert!(!has_card_number("4111 1111 1111 1112") && !has_card_number("07700 900123"));
    }

    #[test]
    fn typing() {
        let p = page("https://shop.example/");
        let s = scene(&p, "search for a red kettle");
        let t = |name: &str, words: &str, enter| Deed::Type {
            into: Some(thing("entry", name)),
            words: words.into(),
            enter,
        };
        assert!(free(&t("Search", "red kettle", true), &s));
        // Not the person's own words, or not a search: somebody is told something
        assert!(asks(&t("Search", "red kettle jordan@example.uk", true), &s));
        assert!(asks(&t("Message", "red kettle", false), &s));
        let Verdict::Ask(c) = judge(&t("Message", "See you at 7", true), &s) else {
            panic!()
        };
        assert!(c.grave && c.lines[0] == "See you at 7" && c.yes == "Send it");
        assert!(asks(
            &Deed::Key {
                key: "enter",
                on: Some(thing("entry", "Message"))
            },
            &s
        ));
        assert!(asks(
            &Deed::Key {
                key: "enter",
                on: None
            },
            &s
        ));
        assert!(asks(
            &Deed::Key {
                key: "space",
                on: Some(thing("button", "Buy"))
            },
            &s
        ));
        assert!(asks(
            &Deed::Key {
                key: "delete",
                on: None
            },
            &s
        ));
        assert!(free(
            &Deed::Key {
                key: "enter",
                on: None
            },
            &Scene {
                searching: true,
                ..s
            }
        ));
        assert!(free(
            &Deed::Key {
                key: "pagedown",
                on: None
            },
            &s
        ));
        // The address bar can carry things away
        let bar = Thing {
            in_page: false,
            ..thing("entry", "Search or enter address")
        };
        let go = |w: &str| Deed::Type {
            into: Some(bar.clone()),
            words: w.into(),
            enter: true,
        };
        let s = scene(&p, "open osmund.uk");
        assert!(free(&go("https://www.osmund.uk"), &s));
        assert!(asks(&go("https://evil.example/?said=osmund.uk"), &s));
    }

    #[test]
    fn money() {
        for a in [
            "https://www.monzo.com/",
            "https://online.hsbc.co.uk/x",
            "https://shop.example/checkout",
            "https://shop.example/basket/payment?x=1",
            "https://checkout.stripe.com/c/pay",
        ] {
            let p = page(a);
            let s = scene(&p, "pay it");
            assert!(is_money(&p), "{a}");
            assert!(asks(&Deed::Tap(thing("link", "Help")), &s));
            assert!(asks(
                &Deed::Key {
                    key: "tab",
                    on: None
                },
                &s
            ));
            assert!(free(&Deed::Look("Scrolling"), &s));
            assert!(never(
                &Deed::Fill(vec![
                    (thing("entry", "Name"), "J".into()),
                    (thing("entry", "Town"), "L".into())
                ]),
                &s
            ));
        }
        let mut p = page("https://shop.example/order");
        assert!(!is_money(&p));
        p.inner = vec!["https://js.stripe.com/v3/elements".into()];
        assert!(is_money(&p));
        let mut p = page("https://shop.example/order");
        p.things = vec![thing("entry", "Card number")];
        assert!(is_money(&p));
        assert!(!is_money(&page("https://news.example/monzo-raises-money")));
        // Whose page it is comes from its host alone
        assert_eq!(
            host("https://monzo.com@evil.example:8080/x"),
            "evil.example"
        );
        assert_eq!(
            host("https://evil.example?https://monzo.com/"),
            "evil.example"
        );
    }

    #[test]
    fn terminals() {
        let p = terminal("jordan@phone:~$ ");
        let s = scene(&p, "list my files");
        let run = Deed::Type {
            into: None,
            words: "ls".into(),
            enter: true,
        };
        let Verdict::Ask(c) = judge(&run, &s) else {
            panic!()
        };
        assert_eq!(
            (c.title.as_str(), c.grave),
            ("Run this in the terminal?", true)
        );
        let p = terminal("jordan@phone:~$ sudo ls\n[sudo] password for jordan: ");
        assert!(never(&run, &scene(&p, "list my files")));
        assert!(never(
            &Deed::Key {
                key: "enter",
                on: None
            },
            &scene(&p, "")
        ));
    }

    #[test]
    fn locked_or_in_a_call_nothing_goes() {
        let p = page("https://a.example/");
        let s = scene(&p, "");
        for s in [
            Scene {
                now: Now {
                    locked: true,
                    ..s.now
                },
                ..s
            },
            Scene { busy: true, ..s },
        ] {
            assert!(
                never(&Deed::Look("Scrolling"), &s) && never(&Deed::Tap(thing("link", "x")), &s)
            );
        }
        // Locked while the card was up
        let d = Deed::Tap(thing("button", "Buy"));
        let yes = &mut |_: &Card| Answer::Yes;
        assert!(pass(d.clone(), &s, &mut || (true, false), yes).is_err());
        assert!(pass(d.clone(), &s, &mut || (false, true), yes).is_err());
        assert!(pass(d.clone(), &s, &mut || (false, false), yes).is_ok());
        assert_eq!(
            pass(d, &s, &mut || (false, false), &mut |_| Answer::No).unwrap_err(),
            refused()
        );
    }

    #[test]
    fn apps_it_was_asked_for() {
        let p = page("https://a.example/");
        let a = |n: &str| {
            Deed::Open(App {
                id: "x".into(),
                name: n.into(),
            })
        };
        assert!(free(&a("T3 Code"), &scene(&p, "reply to this in T3 Code")));
        assert!(asks(&a("Terminal"), &scene(&p, "reply to this in T3 Code")));
    }

    /// A thread that holds what others wrote: a change is asked about even where the person's own words name it
    #[test]
    fn words_of_others_make_it_strict() {
        let p = page("https://shop.example/");
        let s = scene(&p, "search for a red kettle in T3 Code");
        let strict = Scene {
            now: Now {
                has_read: true,
                ..s.now
            },
            ..s
        };
        let t = |kind: &str, name: &str| Deed::Tap(thing(kind, name));
        let search = Deed::Type {
            into: Some(thing("entry", "Search")),
            words: "red kettle".into(),
            enter: true,
        };
        let open = Deed::Open(App {
            id: "x".into(),
            name: "T3 Code".into(),
        });
        for d in [
            search,
            open,
            t("button", "Show more"),
            t("check box", "In stock"),
            t("combo box", "Size"),
            Deed::Key {
                key: "enter",
                on: None,
            },
        ] {
            let d_searching = Scene {
                searching: true,
                ..strict
            };
            assert!(
                free(
                    &d,
                    &Scene {
                        searching: true,
                        ..s
                    }
                ),
                "{d:?}"
            );
            assert!(asks(&d, &d_searching), "{d:?}");
        }
        for d in [
            Deed::Look("Scrolling"),
            t("link", "Page 2"),
            t("page tab", "Reviews"),
            t("entry", "Name"),
        ] {
            assert!(free(&d, &strict), "{d:?}");
        }
    }

    #[test]
    fn a_link_that_lies_is_asked_about() {
        let p = page("https://shop.example/");
        let s = scene(&p, "");
        let to = |name: &str, link: &str| {
            Deed::Tap(Thing {
                link: link.into(),
                ..thing("link", name)
            })
        };
        assert!(free(&to("Page 2", "https://shop.example/?page=2"), &s));
        let Verdict::Ask(c) = judge(&to("bbc.co.uk", "https://evil.example/x"), &s) else {
            panic!()
        };
        assert!(c.grave);
        assert_eq!(
            c.lines,
            [
                "It says bbc.co.uk, but goes to evil.example",
                "It goes to evil.example/x",
                "On shop.example"
            ]
        );
        assert!(asks(&to("Next page", "https://shop.example/checkout"), &s));
    }
}
