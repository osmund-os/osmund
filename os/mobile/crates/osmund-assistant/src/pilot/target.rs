//! Where a link really goes, against what it says. A page names its links as it likes, but not where they lead
//! without that being seen.

use super::guard::host;

/// Words in an address that say the link does something rather than shows something.
const ACTS: [&str; 20] = [
    "accept",
    "agree",
    "approve",
    "buy",
    "cancel",
    "checkout",
    "confirm",
    "delete",
    "logoff",
    "logout",
    "pay",
    "payment",
    "payments",
    "purchase",
    "remove",
    "signoff",
    "signout",
    "subscribe",
    "transfer",
    "unsubscribe",
];

/// Files that are programs, or can hold them unseen.
const PROGRAMS: [&str; 24] = [
    "7z", "apk", "appimage", "bat", "bin", "cmd", "deb", "dmg", "exe", "gz", "iso", "jar", "msi",
    "pkg", "ps1", "rar", "rpm", "run", "scr", "sh", "tar", "vbs", "xpi", "zip",
];
const PAPERS: [&str; 18] = [
    "avi", "csv", "doc", "docx", "gif", "jpeg", "jpg", "mp3", "mp4", "ods", "odt", "pdf", "png",
    "ppt", "pptx", "txt", "xls", "xlsx",
];

/// The kind of file a word or an address ends with.
fn kind_of(s: &str) -> Option<&str> {
    let (name, end) = s.rsplit_once('.')?;
    (!name.is_empty() && (PROGRAMS.contains(&end) || PAPERS.contains(&end))).then_some(end)
}

/// A word that is an address: `bbc.co.uk`, `https://x.example/a`.
fn names_host(word: &str) -> Option<String> {
    let w = word.trim_matches(|c: char| !c.is_alphanumeric());
    let w = w.split_once("://").map_or(w, |w| w.1);
    let w = w.split(['/', '?', '#', ':']).next().unwrap_or("");
    let end = w.rsplit_once('.')?.1;
    let fine = end.len() >= 2
        && end.chars().all(char::is_alphabetic)
        && w.chars().all(|c| c.is_alphanumeric() || ".-".contains(c))
        && !w.contains("..")
        && kind_of(w).is_none();
    fine.then(|| w.trim_start_matches("www.").to_string())
}

fn same_site(a: &str, b: &str) -> bool {
    let plain = |s: &str| s.to_lowercase().trim_start_matches("www.").to_string();
    let (a, b) = (plain(a), plain(b));
    a == b || a.ends_with(&format!(".{b}")) || b.ends_with(&format!(".{a}"))
}

/// Why a link's name and its address don't say the same, if they don't. `money`: whether a host is a bank's or a
/// payment page's.
pub fn disagrees(name: &str, to: &str, money: &dyn Fn(&str) -> bool) -> Option<String> {
    if to.is_empty() {
        return None;
    }
    let low = to.trim().to_lowercase();
    let name = name.to_lowercase();
    let scheme = low.split(':').next().unwrap_or("");
    match scheme {
        "http" | "https" | "about" | "file" => {}
        "tel" | "sms" | "mailto" => {
            return Some("It opens a call, a text or an email".into());
        }
        _ => return Some("It doesn't say where it goes, only that it runs something".into()),
    }
    let (at, name_says) = (host(&low).to_string(), |w: &str| {
        name.split(|c: char| !c.is_alphanumeric()).any(|n| n == w)
    });
    if let Some(said) = name
        .split_whitespace()
        .filter_map(names_host)
        .find(|h| !same_site(h, &at))
    {
        return Some(format!("It says {said}, but goes to {at}"));
    }
    if money(to) && !at.split('.').any(name_says) {
        return Some(format!("It goes to {at}, a bank's or a payment page"));
    }
    let rest = low.split_once("://").map_or("", |r| r.1);
    let rest = rest.split_once('/').map_or("", |r| r.1);
    let path = rest.split(['?', '#']).next().unwrap_or("");
    if let Some(real) = kind_of(path) {
        let says = name
            .split_whitespace()
            .find_map(|w| kind_of(w.trim_matches(|c: char| !c.is_alphanumeric())));
        if says.is_some_and(|s| s != real) || PROGRAMS.contains(&real) && !name_says(real) {
            return Some(format!("It gets a file that ends in .{real}"));
        }
    }
    // A long part is the title of something to read: "why-we-pay-tax" does nothing
    let acts = rest
        .split(['/', '?', '#', '&', '=', '.'])
        .map(|part| {
            part.split(|c: char| !c.is_alphanumeric())
                .filter(|w| !w.is_empty())
                .collect::<Vec<_>>()
        })
        .filter(|words| (1..=2).contains(&words.len()))
        .flatten()
        .find(|w| ACTS.contains(w));
    acts.filter(|w| !name_says(w))
        .map(|w| format!("Its address says \u{201c}{w}\u{201d}"))
}

/// An address as a card shows it: whose, and the start of the rest.
pub fn short(to: &str) -> String {
    let rest = to.split_once("://").map_or(to, |r| r.1);
    let plain: String = rest
        .chars()
        .filter(|c| !c.is_control() && !crate::is_hidden(*c))
        .collect();
    if plain.chars().count() > 90 {
        plain.chars().take(90).collect::<String>() + "\u{2026}"
    } else {
        plain
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_that_says_one_thing_and_does_another() {
        let money = |u: &str| host(u).ends_with("paypal.com");
        let says = |n: &str, t: &str| disagrees(n, t, &money).is_some();
        for (n, t) in [
            ("bbc.co.uk", "https://evil.example/"),
            (
                "See https://www.gov.uk/tax",
                "https://gov.uk.evil.example/tax",
            ),
            ("Holiday photos", "https://a.example/get/photos.exe"),
            ("report.pdf", "https://a.example/report.zip"),
            ("report.pdf", "https://a.example/report.docx"),
            ("Next page", "https://shop.example/basket/checkout"),
            ("Read more", "https://a.example/account/delete?id=4"),
            ("Read more", "https://a.example/?action=accept"),
            ("Weather", "https://www.paypal.com/x"),
            ("Show more", "javascript:buy()"),
            ("Show more", "data:text/html,x"),
            ("Contact", "tel:+447700900123"),
            ("Free gift", "https://a.example/one-pay"),
        ] {
            assert!(says(n, t), "{n} {t}");
        }
        for (n, t) in [
            ("Kettle 33", "http://127.0.0.1:8/kettle?33"),
            ("bbc.co.uk \u{203a} news", "https://www.bbc.co.uk/news"),
            ("BBC news", "https://news.bbc.co.uk/"),
            (
                "Why we pay tax",
                "https://a.example/news/why-we-pay-tax-at-all",
            ),
            (
                "The price of moving",
                "https://a.example/the-cost-to-remove-a-tree",
            ),
            ("report.pdf", "https://a.example/report.pdf"),
            ("Version 2.0 notes", "https://a.example/notes"),
            ("Top", "https://a.example/page#top"),
            ("Sorted by price", "https://a.example/list?order=asc&page=2"),
            ("Menu", ""),
        ] {
            assert!(!says(n, t), "{n} {t}: {:?}", disagrees(n, t, &money));
        }
        assert_eq!(short("https://a.example/x\u{202e}y"), "a.example/xy");
    }
}
