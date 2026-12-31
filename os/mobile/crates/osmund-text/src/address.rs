//! Postal addresses: a UK postcode and the street and town before it, or a house number and a street.

use std::ops::Range;

use crate::tokens::{stands_alone, tokens, Kind, Token};

/// The areas there are. Without these, "in 5 the" would nearly do.
const AREAS: &str = " AB AL B BA BB BD BF BH BL BN BR BS BT BX CA CB CF CH CM CO CR CT CV CW DA DD DE DG DH DL DN DT DY E EC EH EN EX FK FY G GL GU GX GY HA HD HG HP HR HS HU HX IG IM IP IV JE KA KT KW KY L LA LD LE LL LN LS LU M ME MK ML N NE NG NN NP NR NW OL OX PA PE PH PL PO PR RG RH RM S SA SE SG SK SL SM SN SO SP SR SS ST SW SY TA TD TF TN TQ TR TS TW UB W WA WC WD WF WN WR WS WV YO ZE ";

const STREETS: &[&str] = &[
    "street",
    "st",
    "road",
    "rd",
    "lane",
    "ln",
    "avenue",
    "ave",
    "close",
    "drive",
    "dr",
    "way",
    "crescent",
    "court",
    "ct",
    "place",
    "pl",
    "square",
    "sq",
    "terrace",
    "gardens",
    "grove",
    "hill",
    "mews",
    "park",
    "row",
    "walk",
    "green",
    "parade",
    "gate",
    "wharf",
    "quay",
    "broadway",
    "rise",
    "view",
    "embankment",
    "boulevard",
    "blvd",
    "highway",
    "yard",
    "bridge",
    "circus",
    "esplanade",
    "promenade",
    "vale",
    "wynd",
    "brae",
];

/// Words that lead up to an address and aren't part of one.
const LEADS: &[&str] = &[
    "at", "in", "to", "from", "near", "by", "see", "visit", "go", "come", "meet", "send", "post",
    "is", "it's", "my", "our", "his", "her", "address", "postcode", "deliver", "delivery",
    "collect", "hi", "hello", "dear", "new", "i'm", "we're", "try",
];

/// Postcodes, as in `SW1A 2AA` or `m11ae`.
pub fn postcodes(text: &str) -> Vec<Range<usize>> {
    let b = text.as_bytes();
    let letter = |i: usize| b.get(i).is_some_and(u8::is_ascii_alphabetic);
    let digit = |i: usize| b.get(i).is_some_and(u8::is_ascii_digit);
    let mut out: Vec<Range<usize>> = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let from = i;
        i += 1;
        if !letter(from) || from > 0 && (b[from - 1].is_ascii_alphanumeric() || b[from - 1] >= 0x80)
        {
            continue;
        }
        let one = from + 1 + usize::from(letter(from + 1));
        let area = text[from..one].to_ascii_uppercase();
        if !digit(one) || !AREAS.contains(&format!(" {area} ")) {
            continue;
        }
        // One digit, two, or a digit and a letter; then perhaps a space; then 9AA
        for out_len in [2, 1] {
            let mid = one + out_len;
            if out_len == 2 && !digit(mid - 1) && !letter(mid - 1) {
                continue;
            }
            for gap in [0, 1, 2] {
                if gap == 1 && b.get(mid) != Some(&b' ')
                    || gap == 2 && !text[mid..].starts_with('\u{a0}')
                {
                    continue;
                }
                let last = mid + gap;
                let to = last + 3;
                let ok = digit(last)
                    && letter(last + 1)
                    && letter(last + 2)
                    && b[last + 1..to]
                        .iter()
                        .all(|c| !b"CIKMOV".contains(&c.to_ascii_uppercase()));
                if ok
                    && stands_alone(text, &(from..to))
                    && out.last().is_none_or(|l| l.start != from)
                {
                    out.push(from..to);
                    i = to;
                }
            }
        }
    }
    out
}

/// The words of one line or one part between commas, as places in `t`.
fn parts(t: &[Token]) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut from = 0;
    for (i, x) in t.iter().enumerate() {
        if x.text == "," || x.kind == Kind::Space && x.text.contains('\n') {
            out.push(from..i);
            from = i + 1;
        }
    }
    out.push(from..t.len());
    out
}

/// The first real word of a part, if every word in it is one that places have.
fn placelike(t: &[Token]) -> bool {
    let small = [
        "and", "of", "the", "on", "upon", "in", "by", "le", "la", "de", "under", "next", "st",
    ];
    let words: Vec<&Token> = t.iter().filter(|x| x.kind != Kind::Space).collect();
    !words.is_empty()
        && words.len() < 8
        && words.iter().any(|w| w.capital())
        && words.iter().all(|w| {
            w.capital()
                || w.kind == Kind::Digits
                || small.contains(&w.text)
                || matches!(w.text, "-" | "'" | "\u{2019}" | "." | "&" | "/")
        })
}

/// Where a house number starts in these words, if a street comes after it. `sure` when the street says so
/// itself (Road, Lane), rather than only looking like a name.
fn house(t: &[Token]) -> Option<(usize, bool)> {
    let mut best: Option<(usize, bool)> = None;
    for (i, x) in t.iter().enumerate() {
        if x.kind != Kind::Digits
            || x.text.len() > 5
            || i > 0 && matches!(t[i - 1].text, "£" | "$" | "€" | ":" | "/" | "." | "+" | "#")
        {
            continue;
        }
        // 221B, 12-14
        let mut j = i + 1;
        if t.get(j)
            .is_some_and(|n| n.kind == Kind::Word && n.text.len() == 1)
        {
            j += 1;
        }
        if t.get(j)
            .is_some_and(|n| matches!(n.text, "-" | "\u{2013}" | "/"))
            && t.get(j + 1).is_some_and(|n| n.kind == Kind::Digits)
        {
            j += 2;
        }
        if t.get(j).is_some_and(|n| n.kind != Kind::Space) {
            continue;
        }
        let words: Vec<&Token> = t[j..]
            .iter()
            .filter(|x| x.kind != Kind::Space)
            .take(6)
            .collect();
        if !words.first().is_some_and(|w| w.capital() && !w.is("the")) {
            continue;
        }
        let run = words
            .iter()
            .take_while(|w| w.capital() || matches!(w.text, "of" | "the" | "and" | "-"))
            .count();
        let sure = words[..run]
            .iter()
            .enumerate()
            .any(|(k, w)| (k > 0 || run > 1) && STREETS.iter().any(|s| w.is(s)));
        if best.is_none_or(|(_, s)| sure && !s) {
            best = Some((i, sure));
        }
    }
    best
}

/// "Flat 2" and "Unit 5" belong to the address that follows.
fn with_flat(t: &[Token], at: usize) -> usize {
    let words: Vec<usize> = (0..at)
        .filter(|i| t[*i].kind != Kind::Space && t[*i].text != ",")
        .collect();
    if let [.., a, b] = words[..] {
        let named = ["flat", "unit", "apartment", "apt", "suite", "room", "floor"]
            .iter()
            .any(|w| t[a].is(w));
        if named && (t[b].kind == Kind::Digits || t[b].text.len() == 1) {
            return a;
        }
    }
    at
}

pub fn addresses(text: &str) -> Vec<Range<usize>> {
    let t = tokens(text);
    let codes = postcodes(text);
    let mut out: Vec<Range<usize>> = Vec::new();
    for code in &codes {
        let last = t.iter().position(|x| x.at.start == code.start).unwrap_or(0);
        // Back to the end of the sentence before, or six parts
        let mut from = last;
        while from > 0 {
            let x = &t[from - 1];
            let full_stop = matches!(x.text, "!" | "?" | ":" | ";" | "(" | "\u{201c}" | "\"")
                || x.text == "."
                    && t[from].kind == Kind::Space
                    && !(from > 1
                        && t[from - 2].text.len() < 4
                        && STREETS.iter().any(|s| t[from - 2].is(s)));
            let blank_line = x.kind == Kind::Space && x.text.matches('\n').count() > 1;
            if full_stop
                || blank_line
                || codes
                    .iter()
                    .any(|c| c.end > x.at.start && c.end <= code.start)
            {
                break;
            }
            from -= 1;
        }
        let near = &t[from..last];
        let split = parts(near);
        let split = &split[split.len().saturating_sub(7)..];
        // A house number with its street, as early as there is one, but the surest
        let mut start: Option<(usize, bool)> = None;
        for p in split {
            if let Some((i, sure)) = house(&near[p.clone()]) {
                if start.is_none_or(|(_, s)| sure && !s) {
                    start = Some((p.start + i, sure));
                }
            }
        }
        let start = if let Some((i, _)) = start {
            with_flat(near, i)
        } else {
            // The house has a name: as many parts as look like places
            let mut s = near.len();
            for p in split.iter().rev().take(5) {
                if near[p.clone()].iter().all(|x| x.kind == Kind::Space) {
                    continue;
                }
                if placelike(&near[p.clone()]) {
                    s = p.start;
                } else {
                    // "Meet at Buckingham Palace": the last names of it
                    let mut k = p.end;
                    while k > p.start && (near[k - 1].kind == Kind::Space || near[k - 1].capital())
                    {
                        k -= 1;
                    }
                    s = if k < p.end { k } else { s };
                    break;
                }
            }
            // "At SW1A 2AA", "Address: ..."
            while near
                .get(s)
                .is_some_and(|x| x.kind == Kind::Space || LEADS.iter().any(|w| x.is(w)))
            {
                s += 1;
            }
            s
        };
        out.push(near.get(start).map_or(code.start, |x| x.at.start)..code.end);
    }
    // Without a postcode the street has to say what it is
    let split = parts(&t);
    for (n, p) in split.iter().enumerate() {
        let here = &t[p.clone()];
        let Some((i, true)) = house(here) else {
            continue;
        };
        let from = with_flat(&t, p.start + i);
        // To the street's own word, or on through the next parts while they look like places
        let words: Vec<usize> = (p.start + i..p.end)
            .filter(|k| t[*k].kind != Kind::Space)
            .collect();
        let mut end = p.start + i;
        for k in words.iter().take(8) {
            if STREETS.iter().any(|s| t[*k].is(s)) {
                end = *k;
            }
        }
        // "Pennsylvania Avenue NW"
        if let Some(k) = words.iter().find(|k| **k > end) {
            if t[*k].text.len() <= 2 && t[*k].text.chars().all(char::is_uppercase) {
                end = *k;
            }
        }
        if words.iter().all(|k| *k <= end) {
            for q in split.iter().skip(n + 1).take(4) {
                let near = &t[q.clone()];
                if !placelike(near) || near.iter().filter(|x| x.kind != Kind::Space).count() > 4 {
                    break;
                }
                if let Some(k) = q
                    .clone()
                    .rev()
                    .find(|k| !matches!(t[*k].kind, Kind::Space) && t[*k].text != ".")
                {
                    end = k;
                }
            }
        }
        let at = t[from].at.start..t[end].at.end;
        if !out.iter().any(|o| o.start < at.end && at.start < o.end) {
            out.push(at);
        }
    }
    out.sort_by_key(|r| r.start);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(t: &str) -> Vec<&str> {
        addresses(t).into_iter().map(|a| &t[a]).collect()
    }

    #[test]
    fn codes() {
        let f = |t: &str| {
            postcodes(t)
                .into_iter()
                .map(|p| t[p].to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            f("SW1A 2AA, M1 1AE, b33 8th, CR2 6XH, DN55 1PT, EC1A1BB, W1A 0AX"),
            ["SW1A 2AA", "M1 1AE", "b33 8th", "CR2 6XH", "DN55 1PT", "EC1A1BB", "W1A 0AX"]
        );
        for no in [
            "no1 2go",
            "to 5pm",
            "a1 2am",
            "QQ1 1AA",
            "XSW1A 2AA",
            "SW1A 2AAB",
            "M1",
            "in 5 the",
            "é1 1AE",
        ] {
            assert!(f(no).is_empty(), "{no}: {:?}", f(no));
        }
    }

    #[test]
    fn with_a_postcode() {
        assert_eq!(
            found("Meet me at 10 Downing Street, London SW1A 2AA at 7pm."),
            ["10 Downing Street, London SW1A 2AA"]
        );
        assert_eq!(
            found("Send it to:\nFlat 2, 221B Baker Street\nLondon\nNW1 6XE\nThanks"),
            ["Flat 2, 221B Baker Street\nLondon\nNW1 6XE"]
        );
        assert_eq!(
            found("Come to Buckingham Palace, London SW1A 1AA!"),
            ["Buckingham Palace, London SW1A 1AA"]
        );
        assert_eq!(
            found("I moved. It's 3 St. Mary's Rd., Stoke-on-Trent, ST4 2AB"),
            ["3 St. Mary's Rd., Stoke-on-Trent, ST4 2AB"]
        );
        assert_eq!(found("the postcode is LS1 4DY"), ["LS1 4DY"]);
        assert_eq!(found("At SW1A 2AA"), ["SW1A 2AA"]);
        assert_eq!(
            found("Visit Leeds Castle, Maidstone ME17 1PL"),
            ["Leeds Castle, Maidstone ME17 1PL"]
        );
        assert_eq!(
            found("I have 2 kids. 12-14 High Street, Upper Slaughter, Cheltenham, GL54 2JF"),
            ["12-14 High Street, Upper Slaughter, Cheltenham, GL54 2JF"]
        );
        assert_eq!(
            found("1 A Road, Leeds LS1 1AA and 2 B Lane, York YO1 7HH"),
            ["1 A Road, Leeds LS1 1AA", "2 B Lane, York YO1 7HH"]
        );
    }

    #[test]
    fn without_one() {
        assert_eq!(found("I'm at 45 Park Lane, London now"), ["45 Park Lane"]);
        assert_eq!(
            found("It's 45 Park Lane, London, tell Jo"),
            ["45 Park Lane, London"]
        );
        assert_eq!(
            found("1600 Pennsylvania Avenue NW, Washington, DC 20500"),
            ["1600 Pennsylvania Avenue NW, Washington, DC 20500"]
        );
        for no in [
            "I have 3 Cats and 2 dogs",
            "See you at 7 Friday",
            "5 Way",
            "£10 Street",
            "Room 5 is free",
            "back in 5 minutes",
            "chapter 12 The Road goes on",
        ] {
            assert_eq!(found(no), Vec::<&str>::new(), "{no}");
        }
    }
}
