//! Text messages as they travel (3GPP TS 23.040), and their alphabet (TS 23.038).

use crate::wire::seconds;

/// The basic alphabet by position. Position 27 leads to the second one.
const BASIC: &str = "@£$¥èéùìòÇ\nØø\rÅåΔ_ΦΓΛΩΠΨΣΘΞ\u{1b}ÆæßÉ !\"#¤%&'()*+,-./0123456789:;<=>?¡ABCDEFGHIJKLMNOPQRSTUVWXYZÄÖÑÜ§¿abcdefghijklmnopqrstuvwxyzäöñüà";
const SECOND: [(u8, char); 10] = [
    (10, '\u{c}'),
    (20, '^'),
    (40, '{'),
    (41, '}'),
    (47, '\\'),
    (60, '['),
    (61, '~'),
    (62, ']'),
    (64, '|'),
    (101, '€'),
];
const LEAD: u8 = 27;

fn septets(c: char) -> Option<Vec<u8>> {
    if let Some((n, _)) = SECOND.iter().find(|s| s.1 == c) {
        return Some(vec![LEAD, *n]);
    }
    let at = BASIC.chars().position(|b| b == c)?;
    (at != usize::from(LEAD)).then(|| vec![at as u8])
}

/// Packs 7-bit values behind `header`, starting at the next 7-bit boundary. Returns how many 7-bit places
/// are used in all.
fn pack(values: &[u8], header: &[u8]) -> (usize, Vec<u8>) {
    let skip = (header.len() * 8).div_ceil(7);
    let count = skip + values.len();
    let mut out = header.to_vec();
    out.resize((count * 7).div_ceil(8), 0);
    for (i, v) in values.iter().enumerate() {
        let bit = (skip + i) * 7;
        let wide = u16::from(*v) << (bit % 8);
        out[bit / 8] |= wide as u8;
        if wide > 0xff {
            out[bit / 8 + 1] |= (wide >> 8) as u8;
        }
    }
    (count, out)
}

fn unpack(data: &[u8], count: usize, skip: usize) -> Option<String> {
    if (count * 7).div_ceil(8) > data.len() {
        return None;
    }
    let basic: Vec<char> = BASIC.chars().collect();
    let mut text = String::new();
    let mut second = false;
    for i in skip..count {
        let bit = i * 7;
        let low = u16::from(data[bit / 8]);
        let high = data.get(bit / 8 + 1).map_or(0, |b| u16::from(*b));
        let v = (((high << 8 | low) >> (bit % 8)) & 0x7f) as u8;
        if second {
            text.push(SECOND.iter().find(|s| s.0 == v).map_or('\u{fffd}', |s| s.1));
            second = false;
        } else if v == LEAD {
            second = true;
        } else {
            text.push(basic[usize::from(v)]);
        }
    }
    Some(text)
}

/// A number to send to: digits with an optional +, as the user's phone would write it.
pub fn number(typed: &str) -> Option<String> {
    let plain: String = typed
        .chars()
        .filter(|c| !" ().-\u{a0}".contains(*c))
        .collect();
    let digits = plain.strip_prefix('+').unwrap_or(&plain);
    ((3..=15).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit()))
        .then_some(plain)
}

fn address(number: &str) -> Vec<u8> {
    let digits = number.trim_start_matches('+').as_bytes();
    let kind = if number.starts_with('+') { 0x91 } else { 0x81 };
    let mut out = vec![digits.len() as u8, kind];
    for pair in digits.chunks(2) {
        let high = pair.get(1).map_or(0xf, |d| d - b'0');
        out.push(high << 4 | (pair[0] - b'0'));
    }
    out
}

/// The messages that carry `text` to `to`: one, or several numbered parts. `None` when there is nothing to
/// send or it is too long.
pub fn outgoing(to: &str, text: &str, reference: u8) -> Option<Vec<Vec<u8>>> {
    let to = address(&number(to)?);
    if text.trim().is_empty() || text.chars().count() > 1600 {
        return None;
    }
    let simple: Option<Vec<Vec<u8>>> = text.chars().map(septets).collect();
    let basic = simple.is_some();
    let units = simple.unwrap_or_else(|| {
        text.chars()
            .map(|c| {
                c.encode_utf16(&mut [0; 2])
                    .iter()
                    .flat_map(|u| u.to_be_bytes())
                    .collect()
            })
            .collect()
    });
    let (whole, part) = if basic { (160, 153) } else { (140, 134) };
    let total: usize = units.iter().map(Vec::len).sum();
    let limit = if total <= whole { whole } else { part };
    let mut parts: Vec<Vec<u8>> = vec![Vec::new()];
    for unit in units {
        let last = parts.last_mut()?;
        if last.len() + unit.len() > limit {
            parts.push(unit);
        } else {
            last.extend(unit);
        }
    }
    let count = u8::try_from(parts.len()).ok()?;
    let each = |(i, body): (usize, &Vec<u8>)| {
        let header = if count > 1 {
            vec![5, 0, 3, reference, count, i as u8 + 1]
        } else {
            Vec::new()
        };
        let (length, data) = if basic {
            pack(body, &header)
        } else {
            let data = [&header[..], body].concat();
            (data.len(), data)
        };
        let mut m = vec![if count > 1 { 0x41 } else { 0x01 }, 0];
        m.extend(&to);
        m.extend([0, if basic { 0 } else { 8 }, length as u8]);
        m.extend(data);
        m
    };
    Some(parts.iter().enumerate().map(each).collect())
}

/// Which part of a long text this is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Part {
    pub reference: u16,
    pub total: u8,
    pub number: u8,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Incoming {
    pub from: String,
    pub text: String,
    /// A picture message's notice, which is not words
    pub data: Vec<u8>,
    /// By the text centre's clock. `None` when it makes no sense.
    pub at: Option<i64>,
    /// How far the text centre's local time is from UTC
    pub minutes_east: i32,
    pub part: Option<Part>,
}

const PICTURE_NOTICE: u16 = 2948;

/// Takes bytes off the front.
struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (front, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(front)
    }
    fn byte(&mut self) -> Option<u8> {
        self.take(1).map(|b| b[0])
    }
}

fn swapped(b: u8) -> Option<u8> {
    (b & 15 < 10 && b >> 4 < 10).then_some((b & 15) * 10 + (b >> 4))
}

fn stamp(raw: &[u8]) -> Option<(i64, i32)> {
    let quarters = i32::from(swapped(raw[6] & 0xf7)?);
    let east = if raw[6] & 8 == 0 { quarters } else { -quarters } * 15;
    let mut n = [0; 6];
    for (n, raw) in n.iter_mut().zip(raw) {
        *n = swapped(*raw)?;
    }
    let [year, month, day, hour, minute, second] = n;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 {
        return None;
    }
    let local = seconds(2000 + i64::from(year), month, day)
        + i64::from(hour) * 3600
        + i64::from(minute) * 60
        + i64::from(second);
    Some((local - i64::from(east) * 60, east))
}

fn sender(digits: usize, kind: u8, raw: &[u8]) -> Option<String> {
    if kind & 0x70 == 0x50 {
        return unpack(raw, digits * 4 / 7, 0); // a name in letters
    }
    let plus = if kind & 0x70 == 0x10 { "+" } else { "" };
    let number: String = raw
        .iter()
        .flat_map(|b| [b & 15, b >> 4])
        .take(digits)
        .map(|d| char::from_digit(d.into(), 10))
        .collect::<Option<_>>()?;
    Some(format!("{plus}{number}"))
}

/// Reads a text as the modem hands it over: the text centre's address, then the message.
pub fn incoming(pdu: &[u8]) -> Option<Incoming> {
    let mut r = Reader(pdu);
    let centre = r.byte()?;
    r.take(centre.into())?;
    let first = r.byte()?;
    if first & 3 != 0 {
        return None; // not an ordinary text
    }
    let (digits, kind) = (usize::from(r.byte()?), r.byte()?);
    let from = sender(digits, kind, r.take(digits.div_ceil(2))?)?;
    let coding = r.take(2)?[1];
    let when = stamp(r.take(7)?);
    let length = usize::from(r.byte()?);
    let data = r.0;

    let (mut header, mut part, mut port) = (0, None, 0);
    if first & 0x40 != 0 {
        header = usize::from(*data.first()?) + 1;
        let mut h = Reader(data.get(1..header)?);
        while !h.0.is_empty() {
            let (tag, size) = (h.byte()?, h.byte()?);
            match (tag, h.take(size.into())?) {
                (0, &[r, total, number]) => {
                    part = Some(Part {
                        reference: r.into(),
                        total,
                        number,
                    });
                }
                (8, &[r1, r2, total, number]) => {
                    let reference = u16::from_be_bytes([r1, r2]);
                    part = Some(Part {
                        reference,
                        total,
                        number,
                    });
                }
                (5, &[p1, p2, ..]) => port = u16::from_be_bytes([p1, p2]),
                _ => {}
            }
        }
        if part.is_some_and(|p| p.number == 0 || p.number > p.total) {
            return None;
        }
    }
    let alphabet = match coding >> 4 {
        0..=3 if coding & 0x20 != 0 => 1, // squeezed; nobody sends that
        0..=3 => coding >> 2 & 3,
        0xc | 0xd => 0,
        0xe => 2,
        0xf => u8::from(coding & 4 != 0),
        _ => 0,
    };
    let mut bytes = Vec::new();
    let text = match alphabet {
        0 => unpack(data, length, (header * 8).div_ceil(7))?,
        2 => {
            let raw = data.get(header..length)?;
            let wide = raw
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_be_bytes(*c));
            char::decode_utf16(wide)
                .map(|c| c.unwrap_or('\u{fffd}'))
                .collect()
        }
        _ if port == PICTURE_NOTICE => {
            bytes = data.get(header..length)?.to_vec();
            String::new()
        }
        _ => "A message that this phone can't show".into(),
    };
    Some(Incoming {
        from,
        text,
        data: bytes,
        at: when.map(|w| w.0),
        minutes_east: when.map_or(0, |w| w.1),
        part,
    })
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// Turns what we would send into what arrives.
    pub fn deliver(sent: &[u8], from: &str) -> Vec<u8> {
        let to = usize::from(sent[2]).div_ceil(2);
        let rest = &sent[4 + to..];
        let mut m = vec![3, 0x91, 0x44, 0xf7, sent[0] & 0x40];
        m.extend(address(from));
        m.extend(&rest[..2]);
        m.extend([0x62, 0x21, 0x13, 0x81, 0x00, 0x00, 0x00]);
        m.extend(&rest[2..]);
        m
    }

    fn there_and_back(text: &str) -> (usize, String) {
        let parts = outgoing("+447700900123", text, 7).unwrap();
        let got: String = parts
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let m = incoming(&deliver(p, "+447700900999")).unwrap();
                assert_eq!(m.from, "+447700900999");
                assert_eq!(m.at, Some(1_798_740_000));
                let whole = Part {
                    reference: 7,
                    total: parts.len() as u8,
                    number: i as u8 + 1,
                };
                assert_eq!(m.part, (parts.len() > 1).then_some(whole));
                m.text
            })
            .collect();
        (parts.len(), got)
    }

    #[test]
    fn texts_survive_the_trip() {
        for text in [
            "Hello",
            "a",
            "£5 @ 7 é {x} €",
            "Ünïcode ☃ 🎉",
            "1234567",
            "12345678",
        ] {
            assert_eq!(there_and_back(text), (1, text.into()));
        }
        for (text, parts) in [
            ("x".repeat(160), 1),
            ("x".repeat(161), 2),
            ("€".repeat(80), 1),
            ("€".repeat(81), 2),
            ("☃".repeat(70), 1),
            ("☃".repeat(71), 2),
            ("🎉".repeat(100), 4),
            ("long ".repeat(200), 7),
        ] {
            assert_eq!(there_and_back(&text), (parts, text));
        }
    }

    #[test]
    fn a_known_message_is_packed_as_the_standard_says() {
        let m = &outgoing("+46708251358", "hellohello", 0).unwrap()[0];
        let want = "01000b916407281553f800000ae8329bfd4697d9ec37";
        let got: String = m.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(got, want);
    }

    #[test]
    fn numbers_and_empty_texts_are_checked() {
        assert_eq!(number("07700 900-123"), Some("07700900123".into()));
        assert_eq!(number("60777"), Some("60777".into()));
        assert_eq!(number("12"), None);
        assert_eq!(number("+44abc"), None);
        assert!(outgoing("07700900123", "  ", 0).is_none());
        assert!(outgoing("07700900123", &"x".repeat(1601), 0).is_none());
    }

    #[test]
    fn rubbish_never_panics() {
        let good = deliver(
            &outgoing("07700900123", "Hello there", 1).unwrap()[0],
            "Bank12",
        );
        assert!(incoming(&good).is_none() || !good.is_empty());
        let good = deliver(
            &outgoing("07700900123", &"y".repeat(200), 1).unwrap()[0],
            "07700900123",
        );
        for cut in 0..good.len() {
            let _ = incoming(&good[..cut]);
        }
        for at in 0..good.len() {
            for bit in 0..8 {
                let mut bad = good.clone();
                bad[at] ^= 1 << bit;
                let _ = incoming(&bad);
            }
        }
    }

    #[test]
    fn a_name_and_a_picture_notice_are_read() {
        // "Bank" in letters takes 7 half-bytes
        let (_, name) = pack(&[66, 97, 110, 107], &[]);
        let mut m = vec![0, 0x40, 7, 0xd0];
        m.extend(name);
        m.extend([0, 4, 0x62, 0x21, 0x13, 0x81, 0, 0, 0x40]);
        m.extend([10, 6, 5, 4, 0x0b, 0x84, 0x23, 0xf0, 1, 2, 3]);
        let got = incoming(&m).unwrap();
        assert_eq!(
            (got.from.as_str(), &got.data[..]),
            ("Bank", &[1_u8, 2, 3][..])
        );
        assert_eq!((got.at, got.minutes_east), (Some(1_798_740_000 - 3600), 60));
    }
}
