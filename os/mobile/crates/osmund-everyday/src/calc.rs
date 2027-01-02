//! Sums, worked out exactly: every number is a fraction of two whole numbers, so 0.1 + 0.2 is 0.3 and
//! 1 ÷ 3 × 3 is 1. Only roots, logarithms, sines and the like are rounded, to 15 figures.

use num_bigint::{BigInt, Sign};
use num_integer::Integer;
use num_rational::BigRational;
use num_traits::{FromPrimitive, One, Pow, Signed, ToPrimitive, Zero};

use crate::{said, Result};

/// The longest sum, and how large a number may become. 2^100000 would only keep the phone busy.
const MOST: usize = 500;
const BITS: u64 = 12_000;
const DEEP: usize = 100;

#[derive(Clone, Debug, PartialEq)]
struct Num {
    v: BigRational,
    exact: bool,
}

fn whole(n: i64) -> BigRational {
    BigRational::from_integer(n.into())
}

impl Num {
    fn exact(v: BigRational) -> Self {
        Self { v, exact: true }
    }
    fn about(v: f64) -> Result<Self> {
        // A sine of 1e-17 is a rounding of nothing
        match BigRational::from_f64(v).filter(|_| v.is_finite()) {
            Some(r) => Ok(Self { v: r, exact: false }),
            None => said("That is too big to work out"),
        }
    }
    fn float(&self) -> Result<f64> {
        match self.v.to_f64() {
            Some(f) if f.is_finite() => Ok(f),
            _ => said("That is too big to work out"),
        }
    }
    fn fits(self) -> Result<Self> {
        if self.v.numer().bits() > BITS || self.v.denom().bits() > BITS {
            return said("That is too big to work out");
        }
        Ok(self)
    }
    fn with(&self, o: &Self, v: BigRational) -> Result<Self> {
        Self {
            v,
            exact: self.exact && o.exact,
        }
        .fits()
    }
}

// ---- Reading

#[derive(Clone, Debug, PartialEq)]
enum Piece {
    Number(Num),
    Sign(char),
    Call(&'static str),
}

const CALLS: [&str; 11] = [
    "asin", "acos", "atan", "sin", "cos", "tan", "log", "ln", "√", "∛", "³√",
];

/// "1,234.5", "0.5", ".5", "1.2E-7" at the start of `t`, and how long it is. Commas are let be, as people paste them.
fn number(t: &str) -> Result<(BigRational, usize)> {
    let b = t.as_bytes();
    let (mut digits, mut places, mut dot, mut i) = (String::new(), 0_i64, false, 0);
    while i < b.len() {
        match b[i] {
            d if d.is_ascii_digit() => {
                digits.push(char::from(d));
                places += i64::from(dot);
            }
            b'.' if !dot => dot = true,
            b'.' => return said("There are two points in one number"),
            b',' if !dot
                && b.get(i + 1..i + 4)
                    .is_some_and(|n| n.iter().all(u8::is_ascii_digit)) => {}
            _ => break,
        }
        i += 1;
    }
    if digits.is_empty() {
        return said("A point needs a number beside it");
    }
    let mut power = 0_i64;
    if b.get(i) == Some(&b'E') {
        let minus = ["-", "−"].iter().find(|m| t[i + 1..].starts_with(**m));
        let from = i + 1 + minus.map_or(0, |m| m.len());
        let n = t[from..].bytes().take_while(u8::is_ascii_digit).count();
        if n > 0 {
            power = t[from..from + n].parse::<i64>().unwrap_or(i64::MAX);
            if power > 3000 {
                return said("That is too big to work out");
            }
            if minus.is_some() {
                power = -power;
            }
            i = from + n;
        } else {
            return said("E needs a number after it");
        }
    }
    let v = BigRational::from_integer(digits.parse().unwrap_or_default());
    Ok((v * ten(power - places), i))
}

fn ten(power: i64) -> BigRational {
    let p = BigInt::from(10).pow(u32::try_from(power.unsigned_abs()).unwrap_or(u32::MAX));
    if power < 0 {
        BigRational::new(BigInt::one(), p)
    } else {
        BigRational::from_integer(p)
    }
}

fn pieces(text: &str) -> Result<Vec<Piece>> {
    let mut out = vec![];
    let mut i = 0;
    while let Some(c) = text[i..].chars().next() {
        let rest = &text[i..];
        if c.is_ascii_digit() || c == '.' {
            let (v, n) = number(rest)?;
            out.push(Piece::Number(Num::exact(v)));
            i += n;
            continue;
        }
        if let Some(name) = CALLS.iter().find(|n| rest.starts_with(**n)) {
            out.push(Piece::Call(name));
            i += name.len();
            continue;
        }
        i += c.len_utf8();
        let piece = match c {
            ' ' | '\u{a0}' | '\n' | '\t' | '£' | '$' | '€' | '=' => continue,
            '+' | '(' | ')' | '^' | '!' | '%' => Piece::Sign(c),
            '-' | '−' | '–' => Piece::Sign('-'),
            '×' | '*' | 'x' | '·' => Piece::Sign('*'),
            '÷' | '/' => Piece::Sign('/'),
            '²' | '³' => {
                out.push(Piece::Sign('^'));
                Piece::Number(Num::exact(whole(if c == '²' { 2 } else { 3 })))
            }
            'π' => Piece::Number(Num::about(std::f64::consts::PI)?),
            'e' => Piece::Number(Num::about(std::f64::consts::E)?),
            _ => return said(format!("“{c}” is not part of a sum")),
        };
        out.push(piece);
    }
    Ok(out)
}

// ---- Working out

struct Work<'a> {
    pieces: &'a [Piece],
    at: usize,
    deep: usize,
    radians: bool,
}

/// What a part of a sum came to, and whether it ended in %, which means something else after + and −.
struct Part {
    n: Num,
    percent: bool,
}

const UNFINISHED: &str = "The sum isn’t finished";

impl Work<'_> {
    fn sign(&mut self, any: &[char]) -> Option<char> {
        match self.pieces.get(self.at) {
            Some(Piece::Sign(c)) if any.contains(c) => {
                self.at += 1;
                Some(*c)
            }
            _ => None,
        }
    }

    /// 200 + 10% is 220: a percentage that is added or taken off is of what came before.
    fn adds(&mut self) -> Result<Num> {
        self.deep += 1;
        if self.deep > DEEP {
            return said("There are too many brackets");
        }
        let mut v = self.times()?.n;
        while let Some(c) = self.sign(&['+', '-']) {
            let p = self.times()?;
            let n = if p.percent {
                v.with(&p.n, &v.v * &p.n.v)?
            } else {
                p.n
            };
            v = v.with(&n, if c == '+' { &v.v + &n.v } else { &v.v - &n.v })?;
        }
        self.deep -= 1;
        Ok(v)
    }

    fn times(&mut self) -> Result<Part> {
        let mut v = self.minus()?;
        loop {
            let c = match self.pieces.get(self.at) {
                Some(Piece::Sign(c @ ('*' | '/'))) => {
                    self.at += 1;
                    *c
                }
                // 2π, 3(4 + 1) and 2√9 are products too
                Some(Piece::Number(_) | Piece::Call(_) | Piece::Sign('(')) => '*',
                _ => return Ok(v),
            };
            let o = self.minus()?.n;
            let n = if c == '*' {
                v.n.with(&o, &v.n.v * &o.v)?
            } else if o.v.is_zero() {
                return said("Nothing can be divided by 0");
            } else {
                v.n.with(&o, &v.n.v / &o.v)?
            };
            v = Part { n, percent: false };
        }
    }

    fn minus(&mut self) -> Result<Part> {
        self.deep += 1;
        if self.deep > DEEP {
            return said("There are too many brackets");
        }
        let v = match self.sign(&['-', '+']) {
            Some(c) => {
                let mut v = self.minus()?;
                if c == '-' {
                    v.n.v = -v.n.v;
                }
                v
            }
            None => self.power()?,
        };
        self.deep -= 1;
        Ok(v)
    }

    fn power(&mut self) -> Result<Part> {
        let v = self.after()?;
        if self.sign(&['^']).is_none() {
            return Ok(v);
        }
        // To the right first: 2^3^2 is 2^9. So is a minus: 2^-3
        let n = raise(&v.n, &self.minus()?.n)?;
        Ok(Part { n, percent: false })
    }

    /// What is written after a number: ! and %
    fn after(&mut self) -> Result<Part> {
        let mut v = Part {
            n: self.one()?,
            percent: false,
        };
        while let Some(c) = self.sign(&['!', '%']) {
            if c == '%' {
                v.n.v /= whole(100);
                v.percent = true;
            } else {
                v.n = factorial(&v.n)?;
                v.percent = false;
            }
        }
        Ok(v)
    }

    fn one(&mut self) -> Result<Num> {
        let Some(p) = self.pieces.get(self.at) else {
            return said(UNFINISHED);
        };
        self.at += 1;
        match p {
            Piece::Number(n) => Ok(n.clone()),
            Piece::Call(name) => {
                self.deep += 1;
                if self.deep > DEEP {
                    return said("There are too many brackets");
                }
                let of = if self.sign(&['(']).is_some() {
                    self.inside()?
                } else {
                    self.after()?.n
                };
                self.deep -= 1;
                call(name, &of, self.radians)
            }
            Piece::Sign('(') => self.inside(),
            Piece::Sign(')') => said("There is nothing between the brackets"),
            Piece::Sign(_) => said("Two signs are next to each other"),
        }
    }

    /// Brackets left open at the end close themselves.
    fn inside(&mut self) -> Result<Num> {
        let v = self.adds()?;
        if self.sign(&[')']).is_none() && self.at < self.pieces.len() {
            return said("A bracket is missing");
        }
        Ok(v)
    }
}

fn raise(a: &Num, b: &Num) -> Result<Num> {
    if b.v.is_integer() {
        let times = b.v.to_integer();
        if a.v.is_zero() && times.sign() == Sign::Minus {
            return said("Nothing can be divided by 0");
        }
        let size = a.v.numer().bits().max(a.v.denom().bits());
        if a.v.abs().is_one() || a.v.is_zero() {
            let odd = times.is_odd() && a.v.is_negative();
            let v = if times.is_zero() {
                whole(1)
            } else if odd {
                whole(-1)
            } else {
                a.v.abs()
            };
            return a.with(b, v);
        }
        if let Some(n) = times.magnitude().to_u32() {
            if u64::from(n).saturating_mul(size) <= BITS {
                let v: BigRational = Pow::pow(&a.v, n);
                let v = if times.sign() == Sign::Minus {
                    v.recip()
                } else {
                    v
                };
                return a.with(b, v);
            }
        }
    }
    if a.v.is_negative() && !b.v.is_integer() {
        // The cube root of -8, written as -8^(1÷3), is a real number all the same
        if b.v.denom().is_odd() {
            let positive = Num {
                v: a.v.abs(),
                exact: a.exact,
            };
            let mut v = raise(&positive, b)?;
            if b.v.numer().is_odd() {
                v.v = -v.v;
            }
            return Ok(v);
        }
        return said("That has no answer among ordinary numbers");
    }
    // An exact root when there is one: 9^0.5 is 3, and 27^(1÷3) too
    if let Some(n) = b.v.denom().to_u32().filter(|n| (2..=64).contains(n)) {
        if let Some(r) = root(&a.v, n).filter(|_| a.exact && b.exact) {
            return raise(
                &Num::exact(r),
                &Num::exact(BigRational::from_integer(b.v.numer().clone())),
            );
        }
    }
    Num::about(a.float()?.powf(b.float()?))
}

/// The root of a fraction, if it is one itself.
fn root(v: &BigRational, n: u32) -> Option<BigRational> {
    let (a, b) = (v.numer().nth_root(n), v.denom().nth_root(n));
    (Pow::pow(&a, n) == *v.numer() && Pow::pow(&b, n) == *v.denom()).then(|| BigRational::new(a, b))
}

fn factorial(n: &Num) -> Result<Num> {
    let k = n.v.to_integer().to_u32();
    let Some(k) = k.filter(|_| n.v.is_integer() && !n.v.is_negative()) else {
        return said("! needs a whole number, 0 or more");
    };
    if k > 1000 {
        return said("That is too big to work out");
    }
    let v = (2..=k).fold(BigInt::one(), |a, i| a * i);
    Num {
        v: BigRational::from_integer(v),
        exact: n.exact,
    }
    .fits()
}

fn call(name: &str, n: &Num, radians: bool) -> Result<Num> {
    let no = || said("That has no answer among ordinary numbers");
    match name {
        "√" if n.v.is_negative() => return no(),
        "√" => return raise(n, &Num::exact(whole(1) / whole(2))),
        "∛" | "³√" => return raise(n, &Num::exact(whole(1) / whole(3))),
        "ln" | "log" if !n.v.is_positive() => return no(),
        "log" => {
            // 1000 is exactly 10³
            for (v, sign) in [(n.v.clone(), 1), (n.v.recip(), -1)] {
                let digits = v.numer().to_string();
                let tens = digits.trim_end_matches('0') == "1" && v.is_integer();
                if tens {
                    let power = i64::try_from(digits.len() - 1).unwrap_or(0);
                    return Ok(Num {
                        v: whole(sign * power),
                        exact: n.exact,
                    });
                }
            }
            return Num::about(n.float()?.log10());
        }
        "ln" => return Num::about(n.float()?.ln()),
        "asin" | "acos" | "atan" => {
            let f = n.float()?;
            if name != "atan" && f.abs() > 1.0 {
                return no();
            }
            let r = match name {
                "asin" => f.asin(),
                "acos" => f.acos(),
                _ => f.atan(),
            };
            return Num::about(tidy(if radians { r } else { r.to_degrees() }));
        }
        _ => {}
    }
    if !radians {
        // The ones people know by heart are exact
        let turn = n.v.numer().mod_floor(&(n.v.denom() * 360)).to_f64();
        if let Some(d) = turn.filter(|_| n.v.is_integer()) {
            let sine = |d: f64| match d.rem_euclid(360.0) as i64 {
                0 | 180 => Some((0, 1)),
                30 | 150 => Some((1, 2)),
                90 => Some((1, 1)),
                210 | 330 => Some((-1, 2)),
                270 => Some((-1, 1)),
                _ => None,
            };
            let known = match name {
                "sin" => sine(d),
                "cos" => sine(d + 90.0),
                _ => match d as i64 % 180 {
                    0 => Some((0, 1)),
                    45 => Some((1, 1)),
                    135 => Some((-1, 1)),
                    90 => return said("tan has no answer there"),
                    _ => None,
                },
            };
            if let Some((a, b)) = known {
                return Ok(Num {
                    v: whole(a) / whole(b),
                    exact: n.exact,
                });
            }
        }
    }
    let f = n.float()?;
    let angle = if radians { f } else { (f % 360.0).to_radians() };
    let v = match name {
        "sin" => angle.sin(),
        "cos" => angle.cos(),
        _ => angle.tan(),
    };
    if v.abs() > 1e15 {
        return said("tan has no answer there");
    }
    Num::about(tidy(v))
}

/// sin(π) is 0, and not the 0.0000000000000001 that a computer makes of it.
fn tidy(v: f64) -> f64 {
    if v.abs() < 1e-15 {
        0.0
    } else {
        v
    }
}

// ---- Showing

/// Figures after which an answer that goes on is rounded.
const FIGURES: u32 = 12;
/// A number that ends is shown whole up to here.
const LONGEST: usize = 21;

fn show(n: &Num) -> String {
    if n.v.is_zero() {
        return "0".into();
    }
    let minus = if n.v.is_negative() { "−" } else { "" };
    let v = n.v.abs();
    if n.exact {
        if let Some(s) = ends(&v) {
            return format!("{minus}{}", grouped(&s));
        }
    }
    let (digits, power) = rounded(&v);
    let digits = digits.trim_end_matches('0');
    if (-7..i64::from(FIGURES)).contains(&power) {
        let s = if power < 0 {
            format!("0.{}{digits}", "0".repeat((-power - 1) as usize))
        } else {
            let p = power as usize + 1;
            if digits.len() <= p {
                format!("{digits:0<p$}")
            } else {
                format!("{}.{}", &digits[..p], &digits[p..])
            }
        };
        return format!("{minus}{}", grouped(&s));
    }
    let point = if digits.len() > 1 { "." } else { "" };
    let power = power.to_string().replace('-', "−");
    format!("{minus}{}{point}{}E{power}", &digits[..1], &digits[1..])
}

/// The whole number, if it ends and isn't too long to read.
fn ends(v: &BigRational) -> Option<String> {
    let mut d = v.denom().clone();
    let mut places = [0_usize; 2];
    for (i, p) in [2_u32, 5].into_iter().enumerate() {
        while (&d % p).is_zero() {
            d /= p;
            places[i] += 1;
            if places[i] > LONGEST {
                return None;
            }
        }
    }
    if !d.is_one() {
        return None;
    }
    let places = places[0].max(places[1]);
    let all = (v * ten(places as i64)).to_integer().to_string();
    let s = if places == 0 {
        all
    } else {
        let all = format!("{all:0>width$}", width = places + 1);
        format!(
            "{}.{}",
            &all[..all.len() - places],
            &all[all.len() - places..]
        )
    };
    (s.len() <= LONGEST + usize::from(places > 0)).then_some(s)
}

/// The first figures of a number, half away from nothing, and the power of ten of the first.
fn rounded(v: &BigRational) -> (String, i64) {
    let size = |n: &BigInt| n.to_string().len() as i64;
    let mut power = size(v.numer()) - size(v.denom());
    if v < &ten(power) {
        power -= 1;
    }
    let scaled = v * ten(i64::from(FIGURES) - 1 - power);
    let n = (scaled + whole(1) / whole(2)).floor().to_integer();
    let s = n.to_string();
    if s.len() > FIGURES as usize {
        power += 1;
    }
    (s[..FIGURES as usize].to_string(), power)
}

/// 12345.6 as 12,345.6
fn grouped(s: &str) -> String {
    let (all, part) = s.split_at(s.find('.').unwrap_or(s.len()));
    let mut out = String::new();
    for (i, c) in all.chars().enumerate() {
        if i > 0 && (all.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out + part
}

// ---- What is asked

/// An answer: how it reads, and exactly what it was, for the sum that goes on from it.
#[derive(Debug, PartialEq, Eq)]
pub struct Answer {
    pub shown: String,
    pub held: String,
}

/// The last answer as it reads, and as it was. A sum that starts with it goes on from what it was.
pub struct Last<'a> {
    pub shown: &'a str,
    pub held: &'a str,
}

fn held(text: &str) -> Option<Num> {
    let (exact, text) = text.strip_prefix('~').map_or((true, text), |t| (false, t));
    if text.len() as u64 > BITS {
        return None;
    }
    let v: BigRational = text.parse().ok()?;
    Some(Num { v, exact })
}

/// Works a sum out.
pub fn work(text: &str, last: Option<&Last>, radians: bool) -> Result<Answer> {
    if text.chars().count() > MOST {
        return said("That sum is too long");
    }
    let mut first = None;
    let mut rest = text;
    if let Some(l) = last.filter(|l| !l.shown.is_empty()) {
        if let Some(r) = text.strip_prefix(l.shown) {
            if !r.starts_with(|c: char| c.is_ascii_digit() || matches!(c, '.' | ',' | 'E')) {
                first = held(l.held);
                rest = if first.is_some() { r } else { text };
            }
        }
    }
    let mut all = pieces(rest)?;
    if let Some(n) = first {
        all.insert(0, Piece::Number(n));
    }
    if all.is_empty() {
        return said(UNFINISHED);
    }
    let mut w = Work {
        pieces: &all,
        at: 0,
        deep: 0,
        radians,
    };
    let v = w.adds()?;
    if w.at < all.len() {
        return said("A bracket is missing");
    }
    // What was already rounded is held as it was rounded, or a long sum would carry ever longer tails
    let mark = if v.exact { "" } else { "~" };
    Ok(Answer {
        shown: show(&v),
        held: format!("{mark}{}", v.v),
    })
}

/// Is there anything to work out, or is it only a number?
pub fn is_sum(text: &str) -> bool {
    pieces(text).is_ok_and(|p| p.iter().filter(|p| **p != Piece::Sign('-')).count() > 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn is(text: &str) -> String {
        work(text, None, false).map_or_else(|e| e.0, |a| a.shown)
    }

    #[test]
    fn exact() {
        for (t, a) in [
            ("0.1+0.2", "0.3"),
            ("0.3−0.1×3", "0"),
            ("1÷3×3", "1"),
            ("1÷3", "0.333333333333"),
            ("2÷3", "0.666666666667"),
            ("123456789×987654321", "121,932,631,112,635,269"),
            ("1.1×1.1", "1.21"),
            ("4.35×100", "435"),
            ("9.99×3", "29.97"),
            ("1÷8", "0.125"),
            ("10÷4", "2.5"),
            ("1000000×1000000", "1,000,000,000,000"),
            ("2^100", "1.26765060023E30"),
            ("1÷3000000000", "3.33333333333E−10"),
            ("0.000001×0.1", "0.0000001"),
            ("999999999999.5+0", "999,999,999,999.5"),
            ("1,250.50+1", "1,251.5"),
            ("1.5E3+1", "1,501"),
            ("1E−3", "0.001"),
            ("7", "7"),
            ("−5+3", "−2"),
            ("2−−3", "5"),
        ] {
            assert_eq!(is(t), a, "{t}");
        }
    }

    #[test]
    fn percent_as_people_expect() {
        for (t, a) in [
            ("200+10%", "220"),
            ("200−10%", "180"),
            ("80−25%+5", "65"),
            ("200×10%", "20"),
            ("50%", "0.5"),
            ("20÷50%", "40"),
            ("100+10%×2", "100.2"),
            ("100+20%+20%", "144"),
            ("(50+50)+(10)%", "110"),
            ("19.99−15%", "16.9915"),
        ] {
            assert_eq!(is(t), a, "{t}");
        }
    }

    #[test]
    fn order_and_brackets() {
        for (t, a) in [
            ("2+3×4", "14"),
            ("(2+3)×4", "20"),
            ("(2+3)×(4", "20"),
            ("2(3+4)", "14"),
            ("(2)(3)", "6"),
            ("−2^2", "−4"),
            ("(−2)^2", "4"),
            ("2^3^2", "512"),
            ("2^−2", "0.25"),
            ("5!", "120"),
            ("3²+4²", "25"),
            ("10−4−3", "3"),
            ("24÷4÷2", "3"),
        ] {
            assert_eq!(is(t), a, "{t}");
        }
    }

    #[test]
    fn scientific() {
        for (t, a) in [
            ("√9", "3"),
            ("√2", "1.41421356237"),
            ("√2×√2", "2"),
            ("√(1÷4)", "0.5"),
            ("∛27", "3"),
            ("2³√(8)", "4"),
            ("2³", "8"),
            ("∛−8", "Two signs are next to each other"),
            ("∛(−8)", "−2"),
            ("27^(1÷3)", "3"),
            ("sin(30)", "0.5"),
            ("sin30", "0.5"),
            ("cos(60)", "0.5"),
            ("cos(90)", "0"),
            ("tan(45)", "1"),
            ("sin(−30)", "−0.5"),
            ("sin(390)", "0.5"),
            ("asin(0.5)", "30"),
            ("log(1000)", "3"),
            ("log(0.01)", "−2"),
            ("ln(e)", "1"),
            ("e^2", "7.38905609893"),
            ("2π", "6.28318530718"),
            ("sin(45)", "0.707106781187"),
        ] {
            assert_eq!(is(t), a, "{t}");
        }
        let rad = |t| work(t, None, true).unwrap().shown;
        assert_eq!(rad("sin(π)"), "0");
        assert_eq!(rad("cos(π)"), "−1");
        assert_eq!(rad("sin(π÷6)"), "0.5");
    }

    #[test]
    fn what_has_no_answer_says_so() {
        for (t, a) in [
            ("1÷0", "Nothing can be divided by 0"),
            ("0^−1", "Nothing can be divided by 0"),
            ("√(−1)", "That has no answer among ordinary numbers"),
            ("ln(0)", "That has no answer among ordinary numbers"),
            ("tan(90)", "tan has no answer there"),
            ("2+", UNFINISHED),
            ("", UNFINISHED),
            ("2+(", UNFINISHED),
            ("()", "There is nothing between the brackets"),
            ("2××3", "Two signs are next to each other"),
            ("1.2.3", "There are two points in one number"),
            (".", "A point needs a number beside it"),
            ("2+3)", "A bracket is missing"),
            ("hello", "“h” is not part of a sum"),
            ("9^9^9^9", "That is too big to work out"),
            ("2000!", "That is too big to work out"),
            ("1E99999", "That is too big to work out"),
            ("2.5!", "! needs a whole number, 0 or more"),
        ] {
            assert_eq!(is(t), a, "{t}");
        }
        assert!(work(&"(".repeat(400), None, false).is_err());
        assert!(work(&"−".repeat(400), None, false).is_err());
        assert!(work(&"√".repeat(400), None, false).is_err());
        assert!(work(&"2^".repeat(249), None, false).is_err());
        assert!(work(&"1".repeat(501), None, false).is_err());
    }

    #[test]
    fn goes_on_from_what_it_was() {
        let a = work("1÷3", None, false).unwrap();
        let last = Last {
            shown: &a.shown,
            held: &a.held,
        };
        let on = |t: &str| work(t, Some(&last), false).unwrap().shown;
        assert_eq!(on("0.333333333333×3"), "1");
        // More digits after it make it another number
        assert_eq!(on("0.3333333333339×1"), "0.3333333333339");
        let bad = Last {
            shown: "2",
            held: "1/0",
        };
        assert_eq!(work("2+1", Some(&bad), false).unwrap().shown, "3");
    }

    #[test]
    fn only_a_number_is_no_sum() {
        for (t, yes) in [
            ("5", false),
            ("−5", false),
            ("5+", true),
            ("5%", true),
            ("√9", true),
            ("π", false),
        ] {
            assert_eq!(is_sum(t), yes, "{t}");
        }
    }
}
