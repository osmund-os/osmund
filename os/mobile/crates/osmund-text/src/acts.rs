//! What can be done with the words that were picked. Every one is an offer: the shell shows it, and only a
//! tap does it.

use serde_json::{json, Value};

use crate::choices;
use crate::find::{find, start, What};
use crate::sums;
use crate::web::{asked, read, Link};
use crate::when::When;

/// What to know about a link before it opens. With no warnings it may open at once.
fn link(l: &Link) -> Value {
    json!({"id": "open", "name": format!("Open {}", short(&l.host)), "icon": "globe", "url": l.url, "host": l.host, "real": l.real, "warnings": l.warnings})
}

/// The end of a long name is the part that says whose it is.
fn short(host: &str) -> String {
    let h = host.strip_prefix("www.").unwrap_or(host);
    let n = h.chars().count();
    if n > 24 {
        format!("\u{2026}{}", h.chars().skip(n - 23).collect::<String>())
    } else {
        h.into()
    }
}

fn copy(name: &str, value: &str) -> Value {
    json!({"id": "copy", "name": name, "icon": "copy", "value": value})
}

/// What goes with one thing that was found, the likeliest first. The first is what a tap on it does.
pub fn of(what: &What) -> Vec<Value> {
    match what {
        What::Link(l) => vec![link(l), copy("Copy link", &l.url)],
        What::Email(e) => vec![
            json!({"id": "email", "name": "Email", "icon": "send", "value": e}),
            copy("Copy email", e),
        ],
        What::Phone(n) => vec![
            json!({"id": "call", "name": "Call", "icon": "phone", "value": n}),
            json!({"id": "text", "name": "Text", "icon": "chat", "value": n}),
            json!({"id": "contact", "name": "Add to contacts", "icon": "user", "value": n}),
        ],
        What::Address(a) => vec![
            json!({"id": "maps", "name": "Open in maps", "icon": "pin", "value": a}),
            copy("Copy address", a),
        ],
        What::When(When::Time {
            hour,
            minute,
            dated: false,
        }) => {
            vec![
                json!({"id": "alarm", "name": format!("Alarm {hour:02}:{minute:02}"), "icon": "bell", "hour": hour, "minute": minute}),
            ]
        }
        // An alarm rings on the next day only, and there is no calendar yet
        What::When(When::Time { .. }) => vec![],
        What::When(When::Length(s)) => {
            vec![json!({"id": "timer", "name": "Set timer", "icon": "timer", "seconds": s})]
        }
        What::Code(c) => vec![copy("Copy code", c)],
    }
}

/// What can be done with `picked`, which stands between `before` and `after`. A word of an address is enough
/// for the whole address.
pub fn look(before: &str, picked: &str, after: &str) -> Value {
    let mut out: Vec<Value> = Vec::new();
    let whole = format!("{before}{picked}{after}");
    let (from, to) = (before.len(), before.len() + picked.len());
    if let Some(a) = sums::answer(picked) {
        out.push(json!({"id": "copy", "name": format!("= {a}"), "icon": "copy", "value": a}));
    }
    let mut kinds = 0;
    for f in find(&whole)
        .iter()
        .filter(|f| f.at.start < to && from < f.at.end)
    {
        let acts = of(&f.what);
        // The first of each kind is enough
        if kinds < 3
            && acts
                .first()
                .is_some_and(|a| !out.iter().any(|o| o["id"] == a["id"] && o["id"] != "copy"))
        {
            out.extend(acts);
            kinds += 1;
        }
    }
    let words = picked.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut more = Vec::new();
    if words.chars().any(char::is_alphanumeric) {
        let few = words.chars().count() <= 200;
        if few {
            more.push(
                json!({"id": "search", "name": "Search the web", "icon": "search", "value": words}),
            );
        }
        if words.chars().any(char::is_alphabetic) {
            if words.len() <= 1500 {
                more.push(json!({"id": "page", "name": "Translate", "icon": "globe", "url": format!("https://translate.google.com/?sl=auto&tl=en&op=translate&text={}", asked(&words))}));
            }
            if few && !words.contains(' ') && kinds == 0 {
                more.push(json!({"id": "page", "name": "Define", "icon": "info", "url": format!("https://en.wiktionary.org/wiki/Special:Search?search={}", asked(&words.to_lowercase()))}));
            }
            more.push(json!({"id": "ask", "name": "Ask the assistant", "icon": "chat", "value": start(picked)}));
        }
    }
    json!({"ok": true, "acts": out, "more": more})
}

/// A text cut into pieces: plain ones, and ones that can be tapped, each with what a tap does. Pieces and not
/// places, because programs don't agree on how to count letters.
pub fn pieces(text: &str) -> Vec<Value> {
    let mut out = Vec::new();
    let mut at = 0;
    for f in find(text) {
        let acts = match f.what {
            What::Link(_) | What::Email(_) | What::Phone(_) | What::Address(_) => of(&f.what),
            _ => continue,
        };
        if f.at.start > at {
            out.push(json!({"text": text[at..f.at.start]}));
        }
        out.push(json!({"text": text[f.at.clone()], "act": acts[0]}));
        at = f.at.end;
    }
    if at > 0 && at < text.len() {
        out.push(json!({"text": text[at..]}));
    }
    out
}

/// One request from the shell.
pub fn answer(q: &Value) -> Value {
    let s = |k: &str| q[k].as_str().unwrap_or("");
    match s("cmd") {
        "look" => look(s("before"), s("text"), s("after")),
        "links" => {
            let all: Vec<Value> = q["texts"]
                .as_array()
                .map(|t| {
                    t.iter()
                        .map(|t| json!(pieces(t.as_str().unwrap_or(""))))
                        .collect()
                })
                .unwrap_or_default();
            json!({"ok": true, "links": all})
        }
        "link" => read(s("url")).map_or_else(
            || json!({"ok": false, "error": "That isn't a web address"}),
            |l| json!({"ok": true, "act": link(&l)}),
        ),
        // Nothing picked yet: the shell asks which, says so with "choose", and comes back
        "page" => choices::page(s("kind"), s("value")).map_or_else(
            || json!({"ok": true, "url": "", "choices": choices::list()[s("kind")]["all"]}),
            |u| json!({"ok": true, "url": u}),
        ),
        "choose" => choices::choose(s("kind"), s("id")).map_or_else(
            |e| json!({"ok": false, "error": e}),
            |()| json!({"ok": true, "choices": choices::list()}),
        ),
        "choices" => json!({"ok": true, "choices": choices::list()}),
        _ => json!({"ok": false, "error": "That is not something this does"}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(b: &str, p: &str, a: &str) -> (Vec<String>, Vec<String>) {
        let v = look(b, p, a);
        let n = |k: &str| {
            v[k].as_array()
                .expect("a list")
                .iter()
                .map(|a| a["name"].as_str().unwrap_or("").to_string())
                .collect()
        };
        (n("acts"), n("more"))
    }

    #[test]
    fn offers() {
        // One word of an address brings the whole of it
        let v = look("Meet at 10 ", "Downing", " Street, London SW1A 2AA");
        assert_eq!(v["acts"][0]["value"], "10 Downing Street, London SW1A 2AA");
        assert_eq!(
            names("ring 07700 ", "900123", "").0,
            ["Call", "Text", "Add to contacts"]
        );
        assert_eq!(
            names("", "https://www.bbc.co.uk/news", "").0,
            ["Open bbc.co.uk", "Copy link"]
        );
        assert_eq!(names("at ", "7pm", " tonight").0, ["Alarm 19:00"]);
        assert_eq!(names("Friday at ", "7pm", "").0, Vec::<String>::new());
        assert_eq!(names("for ", "10 minutes", "").0, ["Set timer"]);
        assert_eq!(names("Your code is ", "482913", "").0, ["Copy code"]);
        assert_eq!(names("", "£12.50 x 3", "").0, ["= £37.50"]);
        assert_eq!(
            names("the ", "cat", " sat").1,
            ["Search the web", "Translate", "Define", "Ask the assistant"]
        );
        assert_eq!(names("", "\u{1f600}", "").1, Vec::<String>::new());
        assert!(names("x", "", "y").1.is_empty());
    }

    #[test]
    fn pieces_add_up() {
        let t = "£ See bbc.co.uk or 07700 900123 😀 ok";
        let p = pieces(t);
        assert_eq!(
            p.iter()
                .map(|p| p["text"].as_str().unwrap_or(""))
                .collect::<String>(),
            t
        );
        assert_eq!(p.iter().filter(|p| p["act"].is_object()).count(), 2);
        assert!(
            pieces("at 7pm, code 482913").is_empty(),
            "only what a tap should follow"
        );
    }

    #[test]
    fn long_hosts_show_their_end() {
        let v = look(
            "",
            "https://www.paypal.com.secure-login.accounts.evil.example.com/x",
            "",
        );
        assert!(v["acts"][0]["name"]
            .as_str()
            .is_some_and(|n| n.ends_with("evil.example.com")));
    }

    #[test]
    fn requests() {
        assert_eq!(
            answer(&json!({"cmd": "link", "url": "file:///etc/passwd"}))["ok"],
            false
        );
        assert_eq!(
            answer(&json!({"cmd": "link", "url": "http://a.com"}))["act"]["url"],
            "http://a.com/"
        );
        assert_eq!(
            answer(&json!({"cmd": "choose", "kind": "maps", "id": "evil"}))["ok"],
            false
        );
        assert_eq!(answer(&json!(null))["ok"], false);
    }
}
