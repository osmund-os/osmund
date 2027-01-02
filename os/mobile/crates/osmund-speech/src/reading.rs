//! Writing into words that can be said, the British way: times, money, dates, telephone numbers. And which part of
//! an answer is short enough to be said at all.

const ONES: [&str; 20] = [
    "zero",
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
    "seven",
    "eight",
    "nine",
    "ten",
    "eleven",
    "twelve",
    "thirteen",
    "fourteen",
    "fifteen",
    "sixteen",
    "seventeen",
    "eighteen",
    "nineteen",
];
const TENS: [&str; 10] = [
    "", "", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety",
];
const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
/// Written short, said long. With a full stop or without
const SHORT: [(&str, &str); 24] = [
    ("dr", "Doctor"),
    ("mr", "Mister"),
    ("mrs", "Missus"),
    ("ms", "Miz"),
    ("e.g", "for example"),
    ("i.e", "that is"),
    ("etc", "and so on"),
    ("approx", "about"),
    ("min", "minutes"),
    ("mins", "minutes"),
    ("sec", "seconds"),
    ("secs", "seconds"),
    ("hr", "hours"),
    ("hrs", "hours"),
    ("km", "kilometres"),
    ("kg", "kilograms"),
    ("cm", "centimetres"),
    ("mm", "millimetres"),
    ("mph", "miles an hour"),
    ("km/h", "kilometres an hour"),
    ("gb", "gigabytes"),
    ("mb", "megabytes"),
    ("vs", "versus"),
    ("no.", "number"),
];
/// Longer answers are for reading. This much is said, in whole sentences
const LONG: usize = 220;

/// A number in words
pub fn number(n: u64) -> String {
    let small = |n: u64| ONES[usize::try_from(n).unwrap_or(0)].to_string();
    let part = |n: u64, by: u64, name: &str| {
        let (head, rest) = (number(n / by), n % by);
        let link = if rest == 0 {
            ""
        } else if rest < 100 {
            " and "
        } else {
            " "
        };
        let rest = if rest == 0 {
            String::new()
        } else {
            number(rest)
        };
        format!("{head} {name}{link}{rest}")
    };
    match n {
        0..20 => small(n),
        20..100 => {
            let tens = TENS[usize::try_from(n / 10).unwrap_or(0)];
            if n.is_multiple_of(10) {
                tens.into()
            } else {
                format!("{tens}-{}", small(n % 10))
            }
        }
        100..1000 => part(n, 100, "hundred"),
        1000..1_000_000 => part(n, 1000, "thousand"),
        1_000_000..1_000_000_000 => part(n, 1_000_000, "million"),
        _ => part(n, 1_000_000_000, "billion"),
    }
}

fn ordinal(n: u64) -> String {
    let words = number(n);
    let at = words.rfind([' ', '-']).map_or(0, |i| i + 1);
    let (head, last) = words.split_at(at);
    let last = match last {
        "one" => "first".into(),
        "two" => "second".into(),
        "three" => "third".into(),
        "five" => "fifth".into(),
        "eight" => "eighth".into(),
        "nine" => "ninth".into(),
        "twelve" => "twelfth".into(),
        l if l.ends_with('y') => format!("{}ieth", &l[..l.len() - 1]),
        l => format!("{l}th"),
    };
    format!("{head}{last}")
}

fn year(n: u64) -> String {
    match (n / 100, n % 100) {
        (20, r @ 0..10) => {
            if r == 0 {
                "two thousand".into()
            } else {
                format!("two thousand and {}", number(r))
            }
        }
        (c, 0) => format!("{} hundred", number(c)),
        (c, r @ 1..10) => format!("{} oh {}", number(c), number(r)),
        (c, r) => format!("{} {}", number(c), number(r)),
    }
}

/// Figures one by one, as telephone numbers and codes are said
fn figures(s: &str) -> String {
    let one = |c: char| match c {
        '0' => Some("oh"),
        '+' => Some("plus"),
        c => c.to_digit(10).map(|d| ONES[d as usize]),
    };
    let groups = s
        .split_whitespace()
        .map(|g| g.chars().filter_map(one).collect::<Vec<_>>().join(" "));
    groups
        .filter(|g| !g.is_empty())
        .collect::<Vec<_>>()
        .join(", ")
}

fn whole(s: &str) -> Option<u64> {
    let s = s.replace(',', "");
    (!s.is_empty() && s.len() <= 12 && s.bytes().all(|b| b.is_ascii_digit()))
        .then(|| s.parse().ok())
        .flatten()
}

fn amount(s: &str) -> Option<String> {
    match s.split_once('.') {
        None => whole(s).map(number),
        Some((a, b)) => {
            whole(b)?;
            Some(format!(
                "{} point {}",
                number(whole(a)?),
                figures(b).replace("oh", "zero")
            ))
        }
    }
}

fn time(s: &str) -> Option<String> {
    let (h, m) = s.split_once(':')?;
    let (h, m) = (
        whole(h).filter(|h| *h < 24 && s.len() <= 5)?,
        whole(m).filter(|n| *n < 60 && m.len() == 2)?,
    );
    Some(match m {
        0 if (1..=12).contains(&h) => format!("{} o'clock", number(h)),
        0 => format!("{} hundred", number(h)),
        1..10 => format!("{} oh {}", number(h), number(m)),
        _ => format!("{} {}", number(h), number(m)),
    })
}

fn money(s: &str) -> Option<String> {
    let (one, many, small, rest) = [
        ('£', "pound", "pounds", "pence"),
        ('$', "dollar", "dollars", "cents"),
        ('€', "euro", "euros", "cents"),
    ]
    .into_iter()
    .find_map(|(c, one, many, small)| Some((one, many, small, s.strip_prefix(c)?)))?;
    let (big, little) = rest
        .split_once('.')
        .map_or((rest, None), |(a, b)| (a, Some(b)));
    let big = whole(big)?;
    let name = if big == 1 { one } else { many };
    match little {
        None | Some("00") => Some(format!("{} {name}", number(big))),
        Some(l) if l.len() == 2 && big == 0 => Some(format!("{} {small}", number(whole(l)?))),
        Some(l) if l.len() == 2 => Some(format!("{} {name} {}", number(big), number(whole(l)?))),
        Some(l) => Some(format!("{} point {} {many}", number(big), figures(l))),
    }
}

/// 3/4/2026 is the third of April here
fn date(s: &str) -> Option<String> {
    let mut p = s.split('/');
    let (d, m, y) = (whole(p.next()?)?, whole(p.next()?)?, p.next());
    let month = MONTHS.get(usize::try_from(m.checked_sub(1)?).ok()?)?;
    let y = match y {
        None => String::new(),
        Some(y) => format!(
            " {}",
            year(
                whole(y)
                    .map(|n| if n < 100 { 2000 + n } else { n })
                    .filter(|n| (1000..2100).contains(n))?
            )
        ),
    };
    ((1..=31).contains(&d) && p.next().is_none())
        .then(|| format!("the {} of {month}{y}", ordinal(d)))
}

/// One word with figures or signs in it. None: it can be said as it is.
fn word(w: &str) -> Option<String> {
    let low = w.to_lowercase();
    if low.starts_with("http://") || low.starts_with("https://") || low.starts_with("www.") {
        return Some("a link".into());
    }
    if let Some((_, long)) = SHORT.iter().find(|s| s.0 == low) {
        return Some((*long).into());
    }
    if let Some((a, b)) = w
        .split_once('@')
        .filter(|(a, b)| !a.is_empty() && b.contains('.'))
    {
        return Some(format!(
            "{} at {}",
            a.replace('.', " dot "),
            b.replace('.', " dot ")
        ));
    }
    if !w.chars().any(|c| c.is_ascii_digit()) {
        return match w {
            "&" => Some("and".into()),
            "+" => Some("plus".into()),
            "=" => Some("equals".into()),
            "%" => Some("percent".into()),
            _ => None,
        };
    }
    if let Some(done) = time(w)
        .or_else(|| money(w))
        .or_else(|| date(w).filter(|_| w.contains('/')))
    {
        return Some(done);
    }
    if let Some(n) = whole(w) {
        // A number that begins with 0, or has very many figures, is a code or a telephone number
        return Some(match w.len() {
            _ if w.len() > 1 && w.starts_with('0') || w.len() > 7 && !w.contains(',') => figures(w),
            4 if (1100..2100).contains(&n) && !w.contains(',') => year(n),
            _ => number(n),
        });
    }
    if let Some(a) = amount(w) {
        return Some(a);
    }
    let end = w.find(|c: char| !c.is_ascii_digit() && !",.:".contains(c))?;
    let (n, tail) = w.split_at(end);
    let said = |n: &str| time(n).or_else(|| amount(n));
    match tail {
        _ if n.is_empty() => {
            // -5, or letters with a number after them, like M25 and A4
            let at = w.find(|c: char| c.is_ascii_digit())?;
            let (head, n) = w.split_at(at);
            match head {
                "-" | "\u{2212}" => Some(format!("minus {}", word(n).or_else(|| said(n))?)),
                "+" if n.len() > 7 => Some(figures(w)),
                "+" => Some(format!("plus {}", word(n)?)),
                _ if head.chars().all(char::is_alphabetic) && whole(n).is_some() => {
                    Some(format!("{head} {}", word(n)?))
                }
                _ => None,
            }
        }
        "%" => Some(format!("{} percent", said(n)?)),
        "°" | "°C" | "ºC" => Some(format!("{} degrees", said(n)?)),
        "°F" => Some(format!("{} degrees Fahrenheit", said(n)?)),
        "am" | "pm" | "AM" | "PM" => {
            let t = said(n)?;
            Some(format!(
                "{} {} m",
                t.trim_end_matches(" o'clock"),
                tail[..1].to_lowercase()
            ))
        }
        "st" | "nd" | "rd" | "th" => Some(ordinal(whole(n)?)),
        "p" => Some(format!("{} pence", said(n)?)),
        "m" => Some(format!("{} metres", said(n)?)),
        "s" if n.len() == 4 => Some(match year(whole(n)?) {
            y if y.ends_with('y') => format!("{}ies", &y[..y.len() - 1]),
            y => y + "s",
        }),
        "/7" => None,
        _ => match SHORT.iter().find(|s| s.0 == tail.to_lowercase()) {
            Some((_, long)) => Some(format!("{} {long}", said(n)?)),
            None => match tail.split_at_checked(tail.chars().next()?.len_utf8())? {
                ("-" | "\u{2013}", to) if whole(to).is_some() => {
                    Some(format!("{} to {}", said(n)?, word(to)?))
                }
                ("/", to) if whole(to).is_some() => {
                    Some(format!("{} out of {}", said(n)?, word(to)?))
                }
                _ => None,
            },
        },
    }
}

/// The text as it is to be said.
pub fn aloud(text: &str) -> String {
    // Signs that are only for the eye, and pictures
    let plain: String =
        text.chars()
            .map(|c| match c {
                '*' | '_' | '`' | '#' | '|' | '~' | '<' | '>' | '[' | ']' | '{' | '}' | '\\'
                | '^' => ' ',
                '\u{2018}' | '\u{2019}' => '\'',
                '"' | '\u{201c}' | '\u{201d}' => ' ',
                '\u{2013}' | '\u{2014}' => '-',
                '\u{2026}' => '.',
                '(' | ')' | ';' => ',',
                c if c.is_alphanumeric()
                    || c.is_whitespace()
                    || c.is_ascii()
                    || "£€°º\u{2212}".contains(c) =>
                {
                    c
                }
                _ => ' ',
            })
            .collect();
    let all: Vec<&str> = plain
        .split_whitespace()
        .filter(|w| *w != "-" && !w.chars().all(|c| ",.".contains(c)))
        .collect();
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i < all.len() {
        // 07700 900123 and +44 20 7946 0000: figures in groups, which begin like a telephone number
        let group = |w: &str| {
            w.trim_end_matches([',', '.', '?', '!'])
                .bytes()
                .all(|b| b.is_ascii_digit() || b == b'+')
        };
        let n = all[i..]
            .iter()
            .take_while(|w| w.bytes().any(|b| b.is_ascii_digit()) && group(w))
            .count();
        let n = (1..=n)
            .find(|k| all[i + k - 1].ends_with([',', '.', '?', '!']))
            .unwrap_or(n);
        let whole_thing = all[i..i + n].join(" ");
        let many = whole_thing.bytes().filter(u8::is_ascii_digit).count();
        if n > 0 && many >= 7 && whole_thing.starts_with(['0', '+']) {
            let end = whole_thing.chars().last().filter(|c| ",.?!".contains(*c));
            out.push(figures(&whole_thing) + &end.map(String::from).unwrap_or_default());
            i += n;
            continue;
        }
        let w = all[i].trim_start_matches([',', '.']);
        let core = if SHORT.iter().any(|s| s.0 == w.to_lowercase()) {
            w
        } else {
            w.trim_end_matches([',', '.', '?', '!', ':', '\''])
        };
        let end = &w[core.len()..];
        // "Dr." and "e.g." end in a full stop that ends nothing
        let eaten = end.starts_with('.') && SHORT[..8].iter().any(|s| s.0 == core.to_lowercase());
        out.push(word(core).unwrap_or_else(|| core.into()) + if eaten { &end[1..] } else { end });
        i += 1;
    }
    out.join(" ")
        .replace(',', ", ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Cuts after . ? ! and at line ends.
fn sentences(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    for line in text.lines() {
        let mut from = 0;
        for (i, c) in line.char_indices() {
            let next = line[i + c.len_utf8()..].chars().next();
            let word = line[from..i]
                .rsplit(' ')
                .next()
                .unwrap_or("")
                .to_lowercase();
            let short = c == '.'
                && SHORT.iter().any(|s| s.0 == word)
                && !["min", "mins", "sec", "secs", "etc"].contains(&word.as_str());
            if ".?!".contains(c) && next.is_none_or(char::is_whitespace) && !short {
                out.push(line[from..=i].trim());
                from = i + 1;
            }
        }
        out.push(line[from..].trim());
    }
    out.retain(|s| s.chars().any(char::is_alphanumeric));
    out
}

/// What to say of an answer, in pieces of a sentence or two: all of it if it is short. Otherwise its beginning, and
/// where the rest is.
pub fn pieces(answer: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut long = 0;
    for s in sentences(answer) {
        let mut said = aloud(s);
        if !said.ends_with(['.', '?', '!']) {
            said = said.trim_end_matches([',', ':', ' ']).to_string() + ".";
        }
        long += said.len();
        if long > LONG && !out.is_empty() || long > LONG * 2 {
            out.push("The rest is on the screen.".into());
            break;
        }
        match out.last_mut().filter(|l| l.len() + said.len() < 110) {
            Some(l) => *l = format!("{l} {said}"),
            None => out.push(said),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_as_people_here_say_it() {
        for (written, said) in [
            ("Timer set for 10 minutes", "Timer set for ten minutes"),
            (
                "Alarm set for 7:30 on Monday",
                "Alarm set for seven thirty on Monday",
            ),
            ("It's 19:05.", "It's nineteen oh five."),
            ("at 7:00am, or 6pm", "at seven a m, or six p m"),
            ("the 9:00 train", "the nine o'clock train"),
            (
                "£3.50, £1 or £0.99",
                "three pounds fifty, one pound or ninety-nine pence",
            ),
            ("1,250 people", "one thousand two hundred and fifty people"),
            (
                "105% of 3.05",
                "one hundred and five percent of three point zero five",
            ),
            (
                "In 2026 and 1905",
                "In twenty twenty-six and nineteen oh five",
            ),
            ("on 3/4/2026", "on the third of April twenty twenty-six"),
            ("the 21st and 12th", "the twenty-first and twelfth"),
            (
                "Ring 07700 900123.",
                "Ring oh seven seven oh oh, nine oh oh one two three.",
            ),
            (
                "+44 20 7946 0000",
                "plus four four, two oh, seven nine four six, oh oh oh oh",
            ),
            (
                "-5°C, 20 km/h",
                "minus five degrees, twenty kilometres an hour",
            ),
            (
                "Take the M25, 5-10 min",
                "Take the M twenty-five, five to ten minutes",
            ),
            ("See https://example.com/a?b=1 \u{1f600}", "See a link"),
            ("Dr. Shah & **Mum**", "Doctor Shah and Mum"),
            ("a.b@mail.co.uk", "a dot b at mail dot co dot uk"),
            ("the 1990s", "the nineteen nineties"),
        ] {
            assert_eq!(aloud(written), said, "{written}");
        }
    }

    #[test]
    fn long_answers_are_begun_and_left_to_the_eye() {
        assert_eq!(pieces("Calling Mum"), ["Calling Mum."]);
        assert_eq!(pieces("See Dr. Shah at 3.5 km. Then go home!").len(), 1);
        let long = "This is a sentence of some length about nothing much. ".repeat(12);
        let said = pieces(&long);
        assert_eq!(said.last().unwrap(), "The rest is on the screen.");
        assert!(
            said.iter().map(String::len).sum::<usize>() < LONG + 60,
            "{said:?}"
        );
        assert!(pieces("").is_empty() && pieces("\u{1f600} ...").is_empty());
    }
}
