//! Plain text out of what an app, a web page or a stranger wrote. Nothing in here can change how the rest
//! of the screen reads: no markup, nothing invisible, nothing that turns the direction of writing, no
//! towers of accents, and never more than a few lines.

use osmund_text::codes::codes;

pub const TITLE: usize = 120;
pub const BODY: usize = 600;
pub const LABEL: usize = 30;

/// The only tags the notification rules know. Anything else between `<` and `>` is text
const TAGS: [&str; 6] = ["b", "i", "u", "a", "img", "br"];

fn tag(text: &str) -> Option<(usize, bool)> {
    let end = text.char_indices().take(2000).find(|(_, c)| *c == '>')?.0;
    let inside = text.get(1..end)?;
    let name: String = inside
        .trim_start_matches('/')
        .chars()
        .take_while(char::is_ascii_alphanumeric)
        .collect::<String>()
        .to_ascii_lowercase();
    let after = inside.trim_start_matches('/').get(name.len()..)?;
    (TAGS.contains(&name.as_str())
        && (after.is_empty() || after.starts_with([' ', '/', '\n', '\t'])))
    .then(|| (end + 1, name == "br"))
}

fn entity(text: &str) -> Option<(char, usize)> {
    let end = text.bytes().take(10).position(|b| b == b';')?;
    let name = text.get(1..end)?;
    let c = match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => ' ',
        _ => {
            let n = name.strip_prefix('#')?;
            let n = match n.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => n.parse().ok()?,
            };
            char::from_u32(n)?
        }
    };
    Some((c, end + 1))
}

/// Takes the tags away, and turns `&amp;` and the like back into letters. Once: what comes out is text.
fn unmarked(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find(['<', '&']) {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        if let Some((n, line)) = rest.starts_with('<').then(|| tag(rest)).flatten() {
            if line {
                out.push('\n');
            }
            rest = &rest[n..];
        } else if let Some((c, n)) = rest.starts_with('&').then(|| entity(rest)).flatten() {
            out.push(c);
            rest = &rest[n..];
        } else {
            out.push_str(&rest[..1]);
            rest = &rest[1..];
        }
    }
    out + rest
}

/// Letters nobody sees, or that turn the writing round
fn hidden(c: char) -> bool {
    matches!(c,
        '\u{00ad}' | '\u{034f}' | '\u{061c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}'
        | '\u{180b}'..='\u{180f}' | '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}'
        | '\u{2060}'..='\u{206f}' | '\u{2800}' | '\u{3164}' | '\u{fe00}'..='\u{fe0e}' | '\u{feff}'
        | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}' | '\u{1d173}'..='\u{1d17a}' | '\u{e000}'..='\u{f8ff}'
        | '\u{e0000}'..='\u{10ffff}')
}

/// An accent that sits on the letter before it
fn accent(c: char) -> bool {
    matches!(c, '\u{0300}'..='\u{036f}' | '\u{0483}'..='\u{0489}' | '\u{1ab0}'..='\u{1aff}'
        | '\u{1dc0}'..='\u{1dff}' | '\u{20d0}'..='\u{20ff}' | '\u{fe20}'..='\u{fe2f}')
}

fn picture(c: char) -> bool {
    matches!(c, '\u{2190}'..='\u{2bff}' | '\u{1f000}'..='\u{1faff}' | '\u{fe0f}')
}

/// Letters of the writing systems that need the mark between two letters that don't join
fn joins(c: char) -> bool {
    matches!(c, '\u{0600}'..='\u{06ff}' | '\u{0750}'..='\u{077f}' | '\u{0900}'..='\u{0dff}')
}

/// At most `most` letters on at most `lines` lines.
pub fn plain(text: &str, most: usize, lines: usize) -> String {
    // Far more than is ever shown, so a huge one costs nothing
    let cut: String = text.chars().take(most * 8 + 4000).collect();
    let text = unmarked(&cut);
    let mut out = String::new();
    let (mut accents, mut last) = (0, ' ');
    let mut all = text.chars().peekable();
    while let Some(c) = all.next() {
        let c = match c {
            '\r' if all.peek() == Some(&'\n') => continue,
            '\n' | '\r' | '\u{85}' | '\u{2028}' | '\u{2029}' | '\u{b}' | '\u{c}' => '\n',
            c if c.is_whitespace() => ' ',
            c => c,
        };
        let keep = match c {
            '\n' | ' ' => true,
            '\u{200d}' => picture(last) && all.peek().is_some_and(|n| picture(*n)),
            '\u{200c}' => joins(last) && all.peek().is_some_and(|n| joins(*n)),
            '\u{fe0f}' => picture(last) || last.is_ascii_digit() || "#*©®‼⁉™ℹ".contains(last),
            c => !c.is_control() && !hidden(c),
        };
        if !keep {
            continue;
        }
        if accent(c) {
            accents += 1;
            if accents > 2 {
                continue;
            }
        } else {
            accents = 0;
        }
        out.push(c);
        last = c;
    }
    let rows: Vec<String> = out
        .split('\n')
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|l| !l.is_empty())
        .collect();
    let mut cut = rows.len() > lines;
    let joined = rows[..rows.len().min(lines)].join("\n");
    let mut short: String = joined.chars().take(most).collect();
    cut |= short.len() < joined.len();
    if cut {
        short.truncate(short.trim_end().len());
        short.push('…');
    }
    short
}

pub fn line(text: &str, most: usize) -> String {
    plain(&text.replace(['\n', '\r'], " "), most, 1)
}

/// A name that is safe as an icon's, a desktop file's or a setting's.
pub fn name(text: &str) -> Option<&str> {
    let fine = |b: u8| b.is_ascii_alphanumeric() || b"._-+".contains(&b);
    (!text.is_empty() && text.len() <= 100 && !text.starts_with('.') && text.bytes().all(fine))
        .then_some(text)
}

const SAYS: [&str; 21] = [
    "code",
    "otp",
    "pin",
    "verif",
    "one-time",
    "one time",
    "2fa",
    "factor",
    "log in",
    "login",
    "sign in",
    "sign-in",
    "signin",
    "authent",
    "password",
    "secur",
    "token",
    "confirm",
    "código",
    "kod",
    "mot de passe",
];

/// Whether this may hold a code to log in with. For the lock screen, so it is better to hide one too many:
/// any number of four digits or more in a text that speaks of such things counts, and a bare number does too.
pub fn holds_code(title: &str, body: &str) -> bool {
    let all = format!("{title}\n{body}");
    if !codes(&all).is_empty() {
        return true;
    }
    let low = all.to_lowercase();
    // Digits, also with single spaces or hyphens between them
    let mut run = 0;
    let mut long = false;
    let mut gap = false;
    for c in low.chars() {
        if c.is_numeric() {
            run += 1;
            gap = false;
            long |= run >= 4;
        } else if run > 0 && !gap && (c == ' ' || c == '-') {
            gap = true;
        } else {
            run = 0;
            gap = false;
        }
    }
    // Nothing but a short number. A phone number, which may be the title, is longer
    let bare = |t: &str| {
        (4..=8).contains(&t.chars().filter(|c| c.is_numeric()).count())
            && !t.chars().any(|c| c.is_alphabetic() || c == '+')
    };
    long && (bare(title) || bare(body) || SAYS.iter().any(|s| low.contains(s)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markup_goes_and_text_stays() {
        let p = |t| plain(t, BODY, 6);
        assert_eq!(p("<b>Hello</b> <i>you</i> &amp; me"), "Hello you & me");
        assert_eq!(p("a < b and c > d"), "a < b and c > d");
        assert_eq!(p("<script>alert(1)</script>"), "<script>alert(1)</script>");
        assert_eq!(p(r#"see <a href="http://x.example/">this</a>"#), "see this");
        assert_eq!(p(r#"<img src="http://x.example/p.png" alt="x"/>hi"#), "hi");
        assert_eq!(p("&amp;lt;b&gt;"), "&lt;b>", "once and no more");
        assert_eq!(p("one<br>two<br/>three"), "one\ntwo\nthree");
        assert_eq!(p("&#x202e;abc &#0; &bogus; &"), "abc &bogus; &");
        assert_eq!(p("<b"), "<b");
        assert_eq!(p("é<é>&é;"), "é<é>&é;");
    }

    #[test]
    fn nothing_hidden_or_turned_round() {
        let p = |t| plain(t, BODY, 6);
        assert_eq!(p("pay\u{202e}gpj.exe\u{202c}"), "paygpj.exe");
        assert_eq!(p("a\u{200b}b\u{feff}c\u{2066}d\u{00ad}e"), "abcde");
        assert_eq!(p("x\u{e0041}\u{e0042}y"), "xy", "letters hidden in tags");
        assert_eq!(p("\u{1b}[31mred\u{7}\0"), "[31mred");
        assert_eq!(
            p("Z\u{300}\u{301}\u{302}\u{303}\u{304}o"),
            "Z\u{300}\u{301}o"
        );
        assert_eq!(p("👩\u{200d}💻 ok a\u{200d}b"), "👩\u{200d}💻 ok ab");
        assert_eq!(
            p("❤\u{fe0f} 1\u{fe0f}\u{20e3}"),
            "❤\u{fe0f} 1\u{fe0f}\u{20e3}"
        );
        assert_eq!(p("می\u{200c}خواهم"), "می\u{200c}خواهم");
    }

    #[test]
    fn short_and_few_lines() {
        assert_eq!(plain("a\n\n\n  b \t c\n\n", 100, 6), "a\nb c");
        assert_eq!(plain("a\nb\nc", 100, 2), "a\nb…");
        assert_eq!(
            plain(&"é".repeat(5000), 10, 2),
            format!("{}…", "é".repeat(10))
        );
        assert_eq!(line("one\ntwo", 100), "one two");
        assert!(plain(&"<b>".repeat(400_000), 10, 2).len() < 20);
    }

    #[test]
    fn names() {
        assert_eq!(name("org.mozilla.firefox"), Some("org.mozilla.firefox"));
        for bad in ["", "../etc", "a b", "a/b", ".hidden", "é", &"a".repeat(101)] {
            assert_eq!(name(bad), None, "{bad}");
        }
    }

    #[test]
    fn codes_are_seen() {
        for (t, b) in [
            ("Bank", "Your code is 482913"),
            ("Bank", "482 913 is your one-time passcode"),
            ("482913", ""),
            ("Shop", "4829"),
            ("G-482913 is your verification code", ""),
            ("Mail", "Sign in with 48-29-13"),
            ("Bank", "Use ٤٨٢٩١٣ to log in"),
        ] {
            assert!(holds_code(t, b), "{t}: {b}");
        }
        for (t, b) in [
            ("Sam", "See you at 7"),
            ("Sam", "It was 2027 then"),
            ("Files", "3 files have arrived"),
            ("Sam", "Dinner?"),
            ("07700 900123", "Dinner?"),
        ] {
            assert!(!holds_code(t, b), "{t}: {b}");
        }
    }
}
