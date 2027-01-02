//! Sums, percentages, and UK and metric units.

/// The answer to a sum or a measure, ready to read. Only when the whole text is one.
pub fn answer(text: &str) -> Option<String> {
    let t = text.trim().trim_end_matches(['=', '?', '.', ',', ' ']);
    if t.is_empty() || t.len() > 200 {
        return None;
    }
    sum(t).or_else(|| units(t))
}

/// Up to ten digits, without the tail that halves and thirds leave in a computer.
fn show(v: f64) -> Option<String> {
    if !v.is_finite() || v.abs() >= 1e15 {
        return None;
    }
    let whole = v.abs().max(1.0).log10().floor();
    let places = (9.0 - whole).clamp(0.0, 9.0) as usize;
    let s = format!("{v:.places$}");
    let s = if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.')
    } else {
        &s
    };
    let s = if s == "-0" { "0" } else { s };
    // Commas between thousands
    let (sign, s) = s.strip_prefix('-').map_or(("", s), |r| ("-", r));
    let (whole, part) = s
        .split_once('.')
        .map_or((s, String::new()), |(w, p)| (w, format!(".{p}")));
    let mut out = String::new();
    for (i, c) in whole.chars().enumerate() {
        if i > 0 && whole.len() > 4 && (whole.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    Some(format!("{sign}{out}{part}"))
}

// ---- Sums

#[derive(Debug, Clone, Copy, PartialEq)]
enum Piece {
    Number(f64),
    Percent(f64),
    Sign(char),
}

struct Read {
    pieces: Vec<Piece>,
    at: usize,
    deep: usize,
}

impl Read {
    fn sign(&mut self, any: &[char]) -> Option<char> {
        if let Some(Piece::Sign(c)) = self.pieces.get(self.at) {
            if any.contains(c) {
                self.at += 1;
                return Some(*c);
            }
        }
        None
    }
    /// `20 + 10%` adds a tenth of what came before, as on a pocket calculator.
    fn adds(&mut self) -> Option<f64> {
        let mut v = self.times()?;
        while let Some(c) = self.sign(&['+', '-']) {
            let alone = !matches!(
                self.pieces.get(self.at + 1),
                Some(Piece::Sign('*' | '/' | '^'))
            );
            let n = match self.pieces.get(self.at) {
                Some(Piece::Percent(p)) if alone => {
                    self.at += 1;
                    v * p / 100.0
                }
                _ => self.times()?,
            };
            v = if c == '+' { v + n } else { v - n };
        }
        Some(v)
    }
    fn times(&mut self) -> Option<f64> {
        let mut v = self.power()?;
        while let Some(c) = self.sign(&['*', '/']) {
            let n = self.power()?;
            v = if c == '*' { v * n } else { v / n };
        }
        Some(v)
    }
    fn power(&mut self) -> Option<f64> {
        let v = self.one()?;
        if self.sign(&['^']).is_some() {
            return Some(v.powf(self.power()?));
        }
        Some(v)
    }
    fn one(&mut self) -> Option<f64> {
        self.deep += 1;
        if self.deep > 500 {
            return None;
        }
        if self.sign(&['-']).is_some() {
            return Some(-self.one()?);
        }
        if self.sign(&['(']).is_some() {
            let v = self.adds()?;
            self.sign(&[')'])?;
            return Some(v);
        }
        let v = match self.pieces.get(self.at)? {
            Piece::Number(n) => *n,
            Piece::Percent(p) => p / 100.0,
            Piece::Sign(_) => return None,
        };
        self.at += 1;
        Some(v)
    }
}

/// A number at the start of `t`, and how long it is. Commas only between thousands.
fn number(t: &str) -> Option<(f64, usize)> {
    let to = t
        .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == ','))
        .unwrap_or(t.len());
    let s = t[..to].trim_end_matches([',', '.']);
    let mut groups = s.split('.').next().unwrap_or("").split(',');
    let first = groups.next().unwrap_or("");
    let good =
        !(s.contains(',') && (first.is_empty() || first.len() > 3 || groups.any(|g| g.len() != 3)));
    let v = s.replace(',', "").parse().ok().filter(|_| good)?;
    Some((v, s.len()))
}

fn sum(t: &str) -> Option<String> {
    let mut pieces = Vec::new();
    let (mut i, mut signs, mut numbers, mut money) = (0, 0, 0, None);
    while i < t.len() {
        let c = t[i..].chars().next()?;
        if c.is_ascii_digit() || c == '.' {
            let (v, n) = number(&t[i..])?;
            i += n;
            numbers += 1;
            if t[i..].trim_start().starts_with('%') {
                i += t[i..].find('%')? + 1;
                pieces.push(Piece::Percent(v));
            } else {
                pieces.push(Piece::Number(v));
            }
            continue;
        }
        let spaced = i > 0 && t[..i].ends_with(' ') && t[i + c.len_utf8()..].starts_with(' ');
        let lower = t[i..].to_ascii_lowercase();
        let (sign, n) = match c {
            ' ' | '\u{a0}' => (None, c.len_utf8()),
            '£' | '$' | '€' if money.is_none() || money == Some(c) => {
                money = Some(c);
                (None, c.len_utf8())
            }
            '+' | '*' | '^' | '(' | ')' => (Some(c), 1),
            '×' | '·' | '\u{2715}' => (Some('*'), c.len_utf8()),
            '÷' => (Some('/'), c.len_utf8()),
            'x' | 'X' if numbers > 0 => (Some('*'), 1),
            // 10-12 is a range and 24/7 a habit. With spaces they are sums
            '-' | '\u{2212}' | '\u{2013}'
                if spaced
                    || pieces
                        .last()
                        .is_none_or(|p| matches!(p, Piece::Sign(s) if *s != ')'))
                    || t.contains(['+', '*', '×', '(']) =>
            {
                (Some('-'), c.len_utf8())
            }
            '/' if spaced || t.contains(['+', '*', '×', '(']) => (Some('/'), 1),
            _ if lower.starts_with("of ") && matches!(pieces.last(), Some(Piece::Percent(_))) => {
                (Some('*'), 2)
            }
            _ if lower.starts_with("plus ") => (Some('+'), 4),
            _ if lower.starts_with("minus ") => (Some('-'), 5),
            _ if lower.starts_with("times ") => (Some('*'), 5),
            _ if lower.starts_with("divided by ") => (Some('/'), 10),
            _ => return None,
        };
        if let Some(s) = sign {
            signs += usize::from(!matches!(s, '(' | ')'));
            pieces.push(Piece::Sign(s));
        }
        i += n;
    }
    if signs == 0 || numbers < 2 {
        return None;
    }
    let mut r = Read {
        pieces,
        at: 0,
        deep: 0,
    };
    let v = r.adds()?;
    if r.at != r.pieces.len() {
        return None;
    }
    if let Some(m) = money {
        let s = show((v * 100.0).round() / 100.0)?;
        let s = s
            .split_once('.')
            .map_or_else(|| s.clone(), |(w, p)| format!("{w}.{p:0<2}"));
        return Some(
            s.strip_prefix('-')
                .map_or_else(|| format!("{m}{s}"), |r| format!("-{m}{r}")),
        );
    }
    show(v)
}

// ---- Units

const UNITS: &[(&[&str], f64, &str)] = &[
    (&["miles", "mile", "mi"], 1.609_344, "km"),
    (
        &["km", "kilometres", "kilometre", "kilometers"],
        1.0 / 1.609_344,
        "miles",
    ),
    (&["mph"], 1.609_344, "km/h"),
    (&["km/h", "kph", "kmh"], 1.0 / 1.609_344, "mph"),
    (&["metres", "metre", "meters", "m"], 1.0 / 0.3048, "ft"),
    (&["yards", "yard", "yd", "yds"], 0.9144, "m"),
    (&["feet", "foot", "ft"], 0.3048, "m"),
    (&["inches", "inch", "in"], 2.54, "cm"),
    (&["cm", "centimetres", "centimetre"], 1.0 / 2.54, "inches"),
    (&["mm", "millimetres"], 1.0 / 25.4, "inches"),
    (
        &["kg", "kgs", "kilos", "kilo", "kilograms"],
        1.0 / 0.453_592_37,
        "lb",
    ),
    (&["lb", "lbs", "pounds", "pound"], 0.453_592_37, "kg"),
    (&["stone", "st"], 6.350_293_18, "kg"),
    (&["g", "grams", "gram"], 1.0 / 28.349_523_125, "oz"),
    (&["oz", "ounces", "ounce"], 28.349_523_125, "g"),
    (&["pints", "pint", "pt"], 0.568_261_25, "litres"),
    (
        &["litres", "litre", "liters", "l"],
        1.0 / 0.568_261_25,
        "pints",
    ),
    (&["gallons", "gallon"], 4.546_09, "litres"),
    (&["ml", "millilitres"], 1.0 / 28.413_062_5, "fl oz"),
    (&["fl oz"], 28.413_062_5, "ml"),
    (&["acres", "acre"], 0.404_685_642_24, "hectares"),
    (
        &["hectares", "hectare", "ha"],
        1.0 / 0.404_685_642_24,
        "acres",
    ),
];

/// Three figures are as many as a measure deserves.
fn about(v: f64) -> Option<String> {
    let whole = if v == 0.0 {
        0.0
    } else {
        v.abs().log10().floor()
    };
    let k = 10_f64.powf((2.0 - whole).clamp(0.0, 6.0));
    show((v * k).round() / k)
}

fn units(t: &str) -> Option<String> {
    let below = t.starts_with(['-', '\u{2212}']);
    let t = t.trim_start_matches(['-', '\u{2212}']);
    let (v, n) = number(t)?;
    let v = if below { -v } else { v };
    let rest = t[n..].trim().to_lowercase();
    match rest.as_str() {
        "°c" | "° c" | "degrees c" | "degrees celsius" | "celsius" | "c" => {
            return Some(format!("{} °F", about(v * 1.8 + 32.0)?))
        }
        "°f" | "° f" | "degrees f" | "degrees fahrenheit" | "fahrenheit" | "f" => {
            return Some(format!("{} °C", about((v - 32.0) / 1.8)?))
        }
        _ if below => return None,
        _ => {}
    }
    // 5ft 10, 5'10", 11 st 4 lb
    for (a, b, big, small, unit) in [
        (
            &["ft", "feet", "foot", "'", "\u{2019}"][..],
            &["", "in", "inches", "\"", "\u{201d}", "''"][..],
            30.48,
            2.54,
            "cm",
        ),
        (
            &["st", "stone"][..],
            &["", "lb", "lbs", "pounds"][..],
            6.350_293_18,
            0.453_592_37,
            "kg",
        ),
    ] {
        for first in a {
            let Some(r) = rest.strip_prefix(first).map(str::trim_start) else {
                continue;
            };
            if let Some((w, n)) = number(r).filter(|(_, n)| b.contains(&r[*n..].trim())) {
                let _ = n;
                return Some(format!("{} {unit}", about(v * big + w * small)?));
            }
        }
    }
    let (_, by, to) = UNITS.iter().find(|u| u.0.contains(&rest.as_str()))?;
    Some(format!("{} {to}", about(v * by)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sums() {
        for (t, a) in [
            ("2 + 2", "4"),
            ("12+7.5=", "19.5"),
            ("0.1 + 0.2", "0.3"),
            ("£12.50 x 3", "£37.50"),
            ("20% of £85", "£17"),
            ("£100 + 20%", "£120"),
            ("(2+3)*4", "20"),
            ("1,200 × 12", "14,400"),
            ("10 / 4", "2.5"),
            ("10 ÷ 3", "3.333333333"),
            ("2^10", "1024"),
            ("-5 + 3", "-2"),
            ("£5 - £7.25", "-£2.25"),
            ("6 times 7", "42"),
            ("100 divided by 8", "12.5"),
            ("2^3^2", "512"),
            ("50 - 10 - 5", "35"),
        ] {
            assert_eq!(answer(t).as_deref(), Some(a), "{t}");
        }
        for t in [
            "10-12",
            "24/7",
            "01/02/2027",
            "42",
            "£20",
            "2 +",
            "1,2 + 3",
            "1/0",
            "5 / 0",
            "hello + 2",
            "",
            "2 2",
            "()",
            "2 + (3",
            "x",
            "07700 900123",
        ] {
            assert_eq!(answer(t), None, "{t}");
        }
        assert_eq!(answer(&"(".repeat(199)), None);
    }

    #[test]
    fn measures() {
        for (t, a) in [
            ("5 miles", "8.05 km"),
            ("70mph", "113 km/h"),
            ("100 °C", "212 °F"),
            ("-40F", "-40 °C"),
            ("5ft 10", "178 cm"),
            ("6'2\"", "188 cm"),
            ("11 st 4 lb", "71.7 kg"),
            ("1 pint", "0.568 litres"),
            ("350g", "12.3 oz"),
            ("0 km", "0 miles"),
        ] {
            assert_eq!(answer(t).as_deref(), Some(a), "{t}");
        }
        for t in ["5 apples", "-5 miles", "miles", "five miles"] {
            assert_eq!(answer(t), None, "{t}");
        }
    }
}
