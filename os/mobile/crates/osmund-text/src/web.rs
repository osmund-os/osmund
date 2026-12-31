//! Web and email addresses, and what is wrong with one before it is opened.

use std::ops::Range;

/// A web address that may be opened, always `http` or `https`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    /// Only plain letters and signs that no program treats as its own
    pub url: String,
    /// The host as it is written, and as computers read it: they differ when it has other letters
    pub host: String,
    pub real: String,
    /// What the person should know first. Empty when there is nothing
    pub warnings: Vec<String>,
}

/// The ends of names without `https://` in front that are taken for web addresses.
const ENDS: &[&str] = &[
    "com", "org", "net", "uk", "scot", "wales", "cymru", "london", "ie", "eu", "io", "dev", "app",
    "ai", "co", "gov", "edu", "info", "biz", "tv", "me", "de", "fr", "es", "it", "nl", "be", "pl",
    "pt", "se", "ch", "at", "us", "ca", "au", "nz", "in", "jp", "ly", "gl", "gg", "gd", "link",
    "shop", "store", "online", "site", "website", "xyz", "news", "blog", "cloud", "tech", "page",
    "click", "top", "live", "club", "earth", "energy", "health", "bank", "group", "social",
];

/// Names that others like to pass themselves off as.
const KNOWN: &[&str] = &[
    "paypal",
    "google",
    "apple",
    "icloud",
    "amazon",
    "microsoft",
    "outlook",
    "office",
    "netflix",
    "facebook",
    "instagram",
    "whatsapp",
    "barclays",
    "hsbc",
    "lloydsbank",
    "natwest",
    "santander",
    "halifax",
    "nationwide",
    "monzo",
    "starlingbank",
    "revolut",
    "hmrc",
    "gov",
    "royalmail",
    "evri",
    "dpd",
    "ebay",
    "vodafone",
    "virginmedia",
    "coinbase",
    "binance",
    "linkedin",
    "github",
    "osmund",
];

/// Where the web address that starts at `from` ends: at a space, without the full stop after it.
fn end(text: &str, from: usize) -> usize {
    let stop = |c: char| {
        c.is_whitespace()
            || c.is_control()
            || matches!(c, '<' | '>' | '"' | '\u{201c}' | '\u{201d}' | '`' | '|')
    };
    let mut to = text[from..].find(stop).map_or(text.len(), |n| from + n);
    while let Some(c) = text[from..to].chars().next_back() {
        let count = |x: char| text[from..to].chars().filter(|y| *y == x).count();
        let loose = matches!(
            c,
            '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '\u{2019}' | '*' | '\u{2026}'
        ) || (c == ')' && count(')') > count('('))
            || (c == ']' && count(']') > count('['));
        if !loose {
            break;
        }
        to -= c.len_utf8();
    }
    to
}

fn is_host(c: char) -> bool {
    c.is_alphanumeric() || c == '-' || c == '.'
}

/// Every web address in a text.
pub fn links(text: &str) -> Vec<(Range<usize>, Link)> {
    let mut out: Vec<(Range<usize>, Link)> = Vec::new();
    let lower = text.to_ascii_lowercase();
    let mut from = 0;
    while from < text.len() {
        let rest = &lower[from..];
        let at = rest.find("http").map(|n| from + n);
        let dot = rest.find('.').map(|n| from + n);
        let Some(at) = [at, dot].into_iter().flatten().min() else {
            break;
        };
        let whole = lower[at..].starts_with("https://") || lower[at..].starts_with("http://");
        let start = if whole {
            at
        } else {
            // The name that the dot is in
            let mut s = at;
            while let Some(c) = text[from..s].chars().next_back() {
                if !is_host(c) {
                    break;
                }
                s -= c.len_utf8();
            }
            s
        };
        let to = end(text, start).max(start);
        let alone = !text[..start].chars().next_back().is_some_and(|c| {
            c.is_alphanumeric() || matches!(c, '@' | '/' | '_' | '.' | ':' | '\\' | '-' | '$')
        });
        let found = if !alone || to <= start {
            None
        } else if whole {
            read(&text[start..to])
        } else if ends_known(&text[start..to]) {
            read(&format!("https://{}", &text[start..to]))
        } else {
            None
        };
        if let Some(l) = found {
            out.push((start..to, l));
            from = to;
        } else {
            from = at + 1;
            while !text.is_char_boundary(from) {
                from += 1;
            }
        }
    }
    out
}

/// `bbc.co.uk/news` is one, `readme.txt`, `3.5` and `end.Then` are not.
fn ends_known(t: &str) -> bool {
    let host = &t[..t.find(['/', '?', '#', ':']).unwrap_or(t.len())];
    if host.contains('@') || host.starts_with(['.', '-']) || host.contains("..") {
        return false;
    }
    let parts: Vec<&str> = host.split('.').collect();
    let last = parts[parts.len() - 1];
    parts.len() > 1
        && ENDS.contains(&last.to_ascii_lowercase().as_str())
        && (last.chars().all(|c| c.is_ascii_lowercase()) || host == host.to_uppercase())
        && parts.iter().all(|p| !p.is_empty())
        && parts[parts.len() - 2].chars().any(char::is_alphabetic)
        && parts[0].chars().count() > 1
}

/// Reads one web address. Anything that isn't `http` or `https`, or makes no sense, is none.
pub fn read(typed: &str) -> Option<Link> {
    let t = typed.trim();
    let cut = t.find("://")?;
    let scheme = t[..cut].to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return None;
    }
    let rest = &t[cut + 3..];
    let slash = rest.find(['/', '?', '#', '\\']).unwrap_or(rest.len());
    let (place, tail) = rest.split_at(slash);
    // Browsers read a backslash as a slash, so what is after one is never the host
    let (user, place) = place.rsplit_once('@').map_or(("", place), |(u, p)| (u, p));
    let (host, port) = match place.rsplit_once(':') {
        Some((h, p)) if !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()) => {
            (h, Some(p.parse::<u16>().ok()?))
        }
        Some((_, p)) if !p.is_empty() => return None,
        Some((h, _)) => (h, None),
        None => (place, None),
    };
    let host = host.trim_end_matches('.').to_lowercase();
    if host.is_empty() || host.contains("..") || host.starts_with('.') || !host.chars().all(is_host)
    {
        return None;
    }
    let mut real = Vec::new();
    for label in host.split('.') {
        real.push(plain_label(label)?);
    }
    let real = real.join(".");
    let numbers = real
        .split('.')
        .all(|p| p.chars().all(|c| c.is_ascii_digit()));
    if numbers
        && (real.split('.').count() != 4 || real.split('.').any(|p| p.parse::<u8>().is_err()))
        || !numbers && !real.contains('.') && real != "localhost"
    {
        return None;
    }

    let mut warnings = Vec::new();
    if let Some(as_) = looks_like(&host, &real) {
        warnings.push(format!("It is written to look like {as_}, and is not."));
    } else if real.split('.').any(|l| l.starts_with("xn--")) {
        warnings.push("It uses letters that can look like other letters.".into());
    }
    if !user.is_empty() {
        warnings.push("What comes before the @ is not where it goes.".into());
    }
    if numbers {
        warnings.push("It is a bare number instead of a name.".into());
    }
    if scheme == "http" {
        warnings.push("It is not encrypted: others on the network can read and change it.".into());
    }
    let mut url = format!("{scheme}://{real}");
    if let Some(p) = port {
        url += &format!(":{p}");
    }
    let tail = tail.replace('\\', "/");
    url += &safe(if tail.is_empty() { "/" } else { &tail });
    Some(Link {
        url,
        host: if port.is_some() {
            format!("{host}:{}", port.unwrap_or(0))
        } else {
            host
        },
        real,
        warnings,
    })
}

/// Everything but plain letters, digits and harmless signs becomes %XX, so that no program on the way
/// takes a sign for its own.
pub fn safe(tail: &str) -> String {
    let b = tail.as_bytes();
    let mut out = String::new();
    for (i, c) in b.iter().enumerate() {
        let hex = |k: usize| b.get(i + k).is_some_and(u8::is_ascii_hexdigit);
        if c.is_ascii_alphanumeric()
            || b"-._~:/?#[]@!()*+,=&".contains(c)
            || (*c == b'%' && hex(1) && hex(2))
        {
            out.push(char::from(*c));
        } else {
            out += &format!("%{c:02X}");
        }
    }
    out
}

/// A word or a sentence as the value of a question in a web address.
pub fn asked(words: &str) -> String {
    let mut out = String::new();
    for c in words.bytes() {
        if c.is_ascii_alphanumeric() || b"-._~".contains(&c) {
            out.push(char::from(c));
        } else {
            out += &format!("%{c:02X}");
        }
    }
    out
}

// ---- Names in other letters

/// Letters that look like plain ones, or close to.
fn twin(c: char) -> Option<char> {
    Some(match c {
        'а' | 'ɑ' | 'α' | 'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ą' => 'a',
        'Ь' | 'ь' | 'ƅ' => 'b',
        'с' | 'ϲ' | 'ç' | 'ć' | 'č' => 'c',
        'ԁ' | 'ɗ' | 'đ' => 'd',
        'е' | 'ё' | 'є' | 'ε' | 'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ę' => 'e',
        'ɡ' | 'ġ' | 'ğ' => 'g',
        'һ' | 'ħ' => 'h',
        'і' | 'ї' | 'ı' | 'ι' | 'ì' | 'í' | 'î' | 'ï' | 'ī' => 'i',
        'ј' => 'j',
        'κ' | 'к' => 'k',
        'ӏ' | 'ł' | 'ĺ' => 'l',
        'м' => 'm',
        'ո' | 'п' | 'ñ' | 'ń' => 'n',
        'о' | 'ο' | 'σ' | 'օ' | 'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' => 'o',
        'р' | 'ρ' => 'p',
        'ԛ' => 'q',
        'г' => 'r',
        'ѕ' | 'ś' | 'š' | 'ş' => 's',
        'т' | 'τ' => 't',
        'υ' | 'ս' | 'ù' | 'ú' | 'û' | 'ü' | 'ū' => 'u',
        'ν' | 'ѵ' => 'v',
        'ѡ' | 'ԝ' | 'ω' => 'w',
        'х' | 'χ' => 'x',
        'у' | 'ү' | 'γ' | 'ý' | 'ÿ' => 'y',
        'ź' | 'ż' | 'ž' => 'z',
        _ => return None,
    })
}

/// How a name looks at a glance: `pаypa1` and `paypal` are the same.
fn glance(label: &str) -> String {
    let t: String = label
        .chars()
        .map(|c| match twin(c).unwrap_or(c) {
            '0' => 'o',
            '1' => 'l',
            '5' => 's',
            c => c,
        })
        .collect();
    t.replace("rn", "m").replace("vv", "w").replace('i', "l")
}

fn looks_like(host: &str, real: &str) -> Option<String> {
    for label in host.split('.') {
        let seen = glance(label);
        if let Some(k) = KNOWN.iter().find(|k| **k != label && glance(k) == seen) {
            return Some((*k).into());
        }
    }
    // All of a name in letters that have twins, as nobody would write by chance
    if real != host {
        let ascii: String = host.chars().map(|c| twin(c).unwrap_or(c)).collect();
        let foreign = host
            .chars()
            .filter(|c| !c.is_ascii() && ('\u{370}'..'\u{590}').contains(c))
            .count();
        if foreign > 0 && ascii.is_ascii() {
            return Some(ascii);
        }
    }
    None
}

/// A part of a name as computers read it: `café` is `xn--caf-dma` (RFC 3492).
fn plain_label(label: &str) -> Option<String> {
    if label.is_empty() || label.starts_with('-') || label.ends_with('-') {
        return None;
    }
    let out = if label.is_ascii() {
        label.to_string()
    } else {
        format!("xn--{}", punycode(label)?)
    };
    (out.len() <= 63).then_some(out)
}

fn punycode(label: &str) -> Option<String> {
    let chars: Vec<u32> = label.chars().map(u32::from).collect();
    let mut out: String = label.chars().filter(char::is_ascii).collect();
    let plain = u32::try_from(out.len()).ok()?;
    if plain > 0 {
        out.push('-');
    }
    let digit =
        |d: u32| char::from(if d < 26 { b'a' } else { b'0' - 26 } + u8::try_from(d).unwrap_or(0));
    let (mut n, mut delta, mut bias, mut done) = (128_u32, 0_u32, 72_u32, plain);
    while (done as usize) < chars.len() {
        let next = *chars.iter().filter(|c| **c >= n).min()?;
        delta = delta.checked_add((next - n).checked_mul(done + 1)?)?;
        n = next;
        for c in &chars {
            if *c < n {
                delta += 1;
            }
            if *c != n {
                continue;
            }
            let (mut q, mut k) = (delta, 36);
            loop {
                let t = if k <= bias { 1 } else { (k - bias).min(26) };
                if q < t {
                    break;
                }
                out.push(digit(t + (q - t) % (36 - t)));
                q = (q - t) / (36 - t);
                k += 36;
            }
            out.push(digit(q));
            // The next number is likely to be about as large
            let mut d = if done == plain {
                delta / 700
            } else {
                delta / 2
            };
            d += d / (done + 1);
            let mut k = 0;
            while d > 455 {
                d /= 35;
                k += 36;
            }
            bias = k + 36 * d / (d + 38);
            delta = 0;
            done += 1;
        }
        delta += 1;
        n += 1;
    }
    Some(out)
}

// ---- Email

pub fn emails(text: &str) -> Vec<(Range<usize>, String)> {
    let mut out: Vec<(Range<usize>, String)> = Vec::new();
    for (at, _) in text.match_indices('@') {
        let name = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '-' | '\'');
        let from = text[..at]
            .char_indices()
            .rev()
            .take_while(|(_, c)| name(*c))
            .last()
            .map_or(at, |n| n.0);
        let from =
            from + text[from..at].len() - text[from..at].trim_start_matches(['.', '\'', '-']).len();
        let host = text[at + 1..]
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '.' || c == '-'))
            .map_or(text.len(), |n| at + 1 + n);
        let to = at + 1 + text[at + 1..host].trim_end_matches(['.', '-']).len();
        let ends = text[at + 1..to].rsplit_once('.').is_some_and(|(h, e)| {
            !h.is_empty()
                && !h.contains("..")
                && e.len() > 1
                && e.chars().all(|c| c.is_ascii_alphabetic())
        });
        if from < at
            && ends
            && !text[from..at].ends_with('.')
            && !text[..from].ends_with(['/', ':', '@'])
        {
            out.push((from..to, text[from..to].to_string()));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(t: &str) -> Vec<String> {
        links(t)
            .into_iter()
            .map(|(at, _)| t[at].to_string())
            .collect()
    }

    #[test]
    fn finds() {
        assert_eq!(
            found("See https://www.bbc.co.uk/news/uk-1?a=b#c. Thanks"),
            ["https://www.bbc.co.uk/news/uk-1?a=b#c"]
        );
        assert_eq!(
            found("(www.gov.uk/check-mot-history), then osmund.uk!"),
            ["www.gov.uk/check-mot-history", "osmund.uk"]
        );
        assert_eq!(
            found("https://en.wikipedia.org/wiki/Leeds_(city)"),
            ["https://en.wikipedia.org/wiki/Leeds_(city)"]
        );
        assert_eq!(
            found("\u{201c}http://a.co/x\u{201d} and HTTPS://B.COM/Y"),
            ["http://a.co/x", "HTTPS://B.COM/Y"]
        );
        assert_eq!(found("café £5 bbc.co.uk"), ["bbc.co.uk"]);
        for no in [
            "readme.txt",
            "3.5 or 10.30",
            "the end.Then",
            "me@example.com",
            "javascript:alert(1)",
            "file:///etc/passwd",
            "ftp://a.com",
            "e.g. this",
            "a.b",
            "...com",
            "https://",
            "http://x",
            "...",
            "é.é",
        ] {
            assert_eq!(found(no), Vec::<String>::new(), "{no}");
        }
    }

    #[test]
    fn opens_only_what_is_safe_to_pass_on() {
        let l = read("https://Example.com").expect("a link");
        assert_eq!(
            (l.url.as_str(), l.warnings.len()),
            ("https://example.com/", 0)
        );
        let l = read("https://a.com/x?q=$(reboot);`id`\"'\\é%2G%20").expect("a link");
        assert_eq!(
            l.url,
            "https://a.com/x?q=%24(reboot)%3B%60id%60%22%27/%C3%A9%252G%20"
        );
        assert!(read("javascript://a.com/%0aalert(1)").is_none());
        assert!(read("https://a.com:99999/").is_none());
        assert!(read("https://a b.com").is_none());
        assert!(read("https://999.1.1.1/").is_none());
    }

    #[test]
    fn warns() {
        let w = |u: &str| {
            read(u)
                .map(|l| (l.real, l.warnings.join(" ")))
                .expect("a link")
        };
        assert!(w("http://bbc.co.uk").1.contains("not encrypted"));
        assert!(w("https://paypa1.com/login").1.contains("look like paypal"));
        assert!(w("https://rnicrosoft.com")
            .1
            .contains("look like microsoft"));
        let (real, words) = w("https://www.аррӏе.com/");
        assert!(
            real.starts_with("www.xn--") && words.contains("look like apple"),
            "{real} {words}"
        );
        assert!(w("https://привет.com")
            .1
            .contains("letters that can look like"));
        assert!(w("https://сосо.com").1.contains("look like coco.com"));
        let (real, words) = w("https://www.barclays.co.uk@evil.example.com/x");
        assert!(real == "evil.example.com" && words.contains("before the @"));
        assert_eq!(w("https://evil.com\\@bank.com").0, "evil.com");
        assert!(w("https://192.168.1.1/").1.contains("bare number"));
        assert_eq!(w("https://www.paypal.com/").1, "");
        assert_eq!(w("https://www.gov.uk/").1, "");
    }

    #[test]
    fn names_in_other_letters() {
        // From the RFC and the registries' own examples
        for (a, b) in [
            ("bücher", "bcher-kva"),
            ("münchen", "mnchen-3ya"),
            ("café", "caf-dma"),
            ("例え", "r8jz45g"),
            ("ελληνικά", "hxargifdar"),
        ] {
            assert_eq!(punycode(a).as_deref(), Some(b));
        }
    }

    #[test]
    fn email() {
        let f = |t: &str| emails(t).into_iter().map(|e| e.1).collect::<Vec<_>>();
        assert_eq!(
            f("Write to jo.smith+x@example.co.uk."),
            ["jo.smith+x@example.co.uk"]
        );
        assert_eq!(f("<a@b.com>, c-d@e.org"), ["a@b.com", "c-d@e.org"]);
        assert!(f("@handle a@b x@.com @ é@").is_empty());
    }
}
