//! As much of D-Bus as taking notifications needs: one connection that answers calls, sends signals, and can
//! ask something itself. `osmund-assistant/src/bus.rs` is its elder brother, which only asks. Whatever comes in
//! is from an app: what doesn't add up is an error, never a panic, and a message that is too big is passed over.

use std::io::{self, Read, Write};
use std::os::linux::net::SocketAddrExt;
use std::os::unix::net::{SocketAddr, UnixStream};
use std::time::Duration;

use crate::{said, Problem, Result};

/// A picture of 2048 by 2048 points still goes in
const LARGEST: usize = 20_000_000;
pub const DAEMON: &str = "org.freedesktop.DBus";

#[derive(Debug, Clone, PartialEq)]
pub enum V {
    Str(String),
    U32(u32),
    I32(i32),
    Bool(bool),
    /// 64-bit and floating numbers. Nothing here needs their value
    Wide(u64),
    Bytes(Vec<u8>),
    /// An array, a struct or a pair of a dictionary
    List(Vec<V>),
    /// Something held with its type
    Var(String, Box<V>),
}

impl V {
    pub fn str(&self) -> &str {
        match self {
            Self::Str(s) => s,
            Self::Var(_, v) => v.str(),
            _ => "",
        }
    }
    pub fn list(&self) -> &[Self] {
        match self {
            Self::List(l) => l,
            Self::Var(_, v) => v.list(),
            _ => &[],
        }
    }
    pub fn bytes(&self) -> &[u8] {
        match self {
            Self::Bytes(b) => b,
            Self::Var(_, v) => v.bytes(),
            _ => &[],
        }
    }
    /// Any whole number, as apps are not careful about which kind they send
    pub fn int(&self) -> Option<i64> {
        match self {
            Self::I32(n) => Some((*n).into()),
            Self::U32(n) => Some((*n).into()),
            Self::Bool(b) => Some((*b).into()),
            Self::Var(_, v) => v.int(),
            _ => None,
        }
    }
    pub fn is(&self) -> bool {
        self.int().is_some_and(|n| n != 0)
    }
    /// What a dictionary has under a name.
    pub fn at(&self, name: &str) -> Option<&Self> {
        self.list().iter().find_map(|p| match p.list() {
            [k, v] if k.str() == name => Some(v),
            _ => None,
        })
    }
}

fn pad(b: &mut Vec<u8>, to: usize) {
    b.resize(b.len().next_multiple_of(to), 0);
}

/// Writes one value of the type at the start of `sig`, and gives the rest of `sig`.
fn put<'s>(b: &mut Vec<u8>, sig: &'s str, v: &V) -> &'s str {
    let long = |b: &mut Vec<u8>, n: u32| {
        pad(b, 4);
        b.extend(n.to_le_bytes());
    };
    let text = |b: &mut Vec<u8>, s: &str| {
        long(b, s.len() as u32);
        b.extend(s.as_bytes());
        b.push(0);
    };
    let rest = &sig[1..];
    match (sig.as_bytes()[0], v) {
        (b's' | b'o', v) => text(b, v.str()),
        (b'i', V::I32(n)) => long(b, n.cast_unsigned()),
        (b'u', V::U32(n)) => long(b, *n),
        (b'b', V::Bool(x)) => long(b, u32::from(*x)),
        (b'y', V::U32(n)) => b.push(*n as u8),
        (b'v', V::Var(kind, v)) => {
            b.push(kind.len() as u8);
            b.extend(kind.as_bytes());
            b.push(0);
            put(b, kind, v);
        }
        (b'(' | b'{', V::List(all)) => {
            pad(b, 8);
            let mut sig = rest;
            for v in all {
                sig = put(b, sig, v);
            }
            return &sig[1..];
        }
        (b'a', V::Bytes(all)) => {
            long(b, all.len() as u32);
            b.extend(all);
            return skip(rest).unwrap_or("");
        }
        (b'a', V::List(all)) => {
            long(b, 0);
            let size = b.len() - 4;
            if rest.starts_with(['(', '{']) {
                pad(b, 8);
            }
            let start = b.len();
            for v in all {
                put(b, rest, v);
            }
            let n = (b.len() - start) as u32;
            b[size..size + 4].copy_from_slice(&n.to_le_bytes());
            return skip(rest).unwrap_or("");
        }
        _ => debug_assert!(false, "{sig} is not how to send {v:?}"),
    }
    rest
}

struct Reader<'a> {
    b: &'a [u8],
    at: usize,
    deep: u8,
    /// Values read so far: a small message can't turn into a big heap
    many: usize,
}

impl<'a> Reader<'a> {
    fn new(b: &'a [u8], at: usize) -> Self {
        Self {
            b,
            at,
            deep: 0,
            many: 0,
        }
    }
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.at.checked_add(n)?;
        let s = self.b.get(self.at..end)?;
        self.at = end;
        Some(s)
    }
    fn align(&mut self, to: usize) {
        self.at = self.at.next_multiple_of(to);
    }
    fn long(&mut self) -> Option<u32> {
        self.align(4);
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    fn string(&mut self, len: usize) -> Option<String> {
        let s = String::from_utf8_lossy(self.take(len)?).into_owned();
        self.take(1)?;
        Some(s)
    }
    fn value<'s>(&mut self, sig: &'s str) -> Option<(V, &'s str)> {
        self.many += 1;
        self.deep = self.deep.checked_add(1).filter(|d| *d < 32)?;
        let out = if self.many < 20_000 {
            self.one(sig)
        } else {
            None
        };
        self.deep -= 1;
        out
    }
    fn one<'s>(&mut self, sig: &'s str) -> Option<(V, &'s str)> {
        let (kind, rest) = (sig.bytes().next()?, sig.get(1..)?);
        let v = match kind {
            b's' | b'o' => {
                let n = self.long()?;
                V::Str(self.string(n as usize)?)
            }
            b'g' => {
                let n = self.take(1)?[0];
                V::Str(self.string(n.into())?)
            }
            b'y' => V::U32(self.take(1)?[0].into()),
            b'u' | b'h' => V::U32(self.long()?),
            b'i' => V::I32(self.long()?.cast_signed()),
            b'b' => V::Bool(self.long()? != 0),
            b'n' | b'q' => {
                self.align(2);
                let n = u16::from_le_bytes(self.take(2)?.try_into().ok()?);
                if kind == b'n' {
                    V::I32(n.cast_signed().into())
                } else {
                    V::U32(n.into())
                }
            }
            b'x' | b't' | b'd' => {
                self.align(8);
                V::Wide(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
            }
            b'v' => {
                let n = self.take(1)?[0];
                let kind = self.string(n.into())?;
                let (v, more) = self.value(&kind)?;
                if !more.is_empty() {
                    return None;
                }
                V::Var(kind, Box::new(v))
            }
            b'(' | b'{' => {
                self.align(8);
                let (mut sig, mut all) = (rest, Vec::new());
                while !sig.starts_with([')', '}']) {
                    let (v, more) = self.value(sig)?;
                    all.push(v);
                    sig = more;
                }
                return Some((V::List(all), sig.get(1..)?));
            }
            b'a' => {
                let len = self.long()? as usize;
                if rest.starts_with('y') {
                    return Some((V::Bytes(self.take(len)?.to_vec()), rest.get(1..)?));
                }
                if rest.starts_with(['(', '{', 'x', 't', 'd']) {
                    self.align(8);
                }
                let end = self.at.checked_add(len).filter(|e| *e <= self.b.len())?;
                let (mut all, after) = (Vec::new(), skip(rest)?);
                while self.at < end {
                    let was = self.at;
                    all.push(self.value(rest)?.0);
                    if self.at == was {
                        return None;
                    }
                }
                return (self.at == end).then_some((V::List(all), after));
            }
            _ => return None,
        };
        Some((v, rest))
    }
}

/// What follows one whole type.
fn skip(sig: &str) -> Option<&str> {
    match sig.as_bytes().first()? {
        b'a' => skip(sig.get(1..)?),
        b'(' | b'{' => {
            let mut open = 0;
            for (i, c) in sig.bytes().enumerate() {
                match c {
                    b'(' | b'{' => open += 1,
                    b')' | b'}' => open -= 1,
                    _ => {}
                }
                if open == 0 {
                    return sig.get(i + 1..);
                }
            }
            None
        }
        _ => sig.get(1..),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Call,
    Answer,
    Error,
    Signal,
}

#[derive(Debug)]
pub struct Message {
    pub kind: Kind,
    pub serial: u32,
    pub to: u32,
    pub path: String,
    pub face: String,
    pub what: String,
    pub sender: String,
    pub sig: String,
    pub wants_answer: bool,
    /// None: it was too big, or made no sense
    pub body: Option<Vec<V>>,
}

/// The half that listens.
pub struct Ears(UnixStream);

impl Ears {
    /// Waits for the next message. An error is the end of the connection.
    pub fn hear(&mut self) -> io::Result<Message> {
        let broken = || io::Error::from(io::ErrorKind::InvalidData);
        loop {
            let mut head = [0; 16];
            self.0.read_exact(&mut head)?;
            let long = |i: usize| {
                u32::from_le_bytes([head[i], head[i + 1], head[i + 2], head[i + 3]]) as usize
            };
            // The daemon passes each on in its sender's order of bytes. Programs on one phone all have this one
            if head[0] != b'l' || long(12) > 100_000 || long(4) > 200_000_000 {
                return Err(broken());
            }
            let (body, fields) = (long(4), long(12));
            let start = (16 + fields).next_multiple_of(8);
            let mut all = head.to_vec();
            all.resize(start, 0);
            self.0.read_exact(&mut all[16..])?;
            let big = body > LARGEST;
            if big {
                io::copy(&mut (&self.0).take(body as u64), &mut io::sink())?;
            } else {
                all.resize(start + body, 0);
                self.0.read_exact(&mut all[start..])?;
            }
            let fields = match Reader::new(&all[..16 + fields], 12).value("a(yv)") {
                Some((V::List(f), _)) => f,
                _ => return Err(broken()),
            };
            let field = |n: i64| {
                fields
                    .iter()
                    .find(|f| f.list().first().and_then(V::int) == Some(n))
                    .and_then(|f| f.list().get(1))
            };
            let text = |n| field(n).map_or_else(String::new, |v| v.str().to_string());
            let kind = match head[1] {
                1 => Kind::Call,
                2 => Kind::Answer,
                3 => Kind::Error,
                4 => Kind::Signal,
                _ => continue,
            };
            let sig = text(8);
            let read = || {
                let mut r = Reader::new(&all[start..], 0);
                let (mut rest, mut out) = (sig.as_str(), Vec::new());
                while !rest.is_empty() {
                    let (v, more) = r.value(rest)?;
                    out.push(v);
                    rest = more;
                }
                Some(out)
            };
            return Ok(Message {
                kind,
                serial: long(8) as u32,
                to: field(5).and_then(V::int).unwrap_or(0) as u32,
                path: text(1),
                face: text(2),
                what: text(3),
                sender: text(7),
                wants_answer: head[2] & 1 == 0,
                body: if big { None } else { read() },
                sig,
            });
        }
    }
}

/// The half that speaks.
pub struct Mouth {
    s: UnixStream,
    serial: u32,
}

/// Connects to an address like `unix:path=/run/user/1000/bus,guid=...` and says hello.
pub fn open(address: &str) -> Result<(Ears, Mouth)> {
    let io = |_| Problem("The apps can't be reached".into());
    let first = address.split(';').next().unwrap_or("");
    let part = |k: &str| {
        first
            .trim_start_matches("unix:")
            .split(',')
            .find_map(|p| p.strip_prefix(k))
    };
    let mut s = if let Some(p) = part("path=") {
        UnixStream::connect(p).map_err(io)?
    } else if let Some(p) = part("abstract=") {
        let to = SocketAddr::from_abstract_name(p).map_err(io)?;
        UnixStream::connect_addr(&to).map_err(io)?
    } else {
        return said("There is no session for apps to talk over");
    };
    s.set_read_timeout(Some(Duration::from_secs(3)))
        .map_err(io)?;
    s.set_write_timeout(Some(Duration::from_secs(3)))
        .map_err(io)?;
    let who: String = rustix::process::geteuid()
        .as_raw()
        .to_string()
        .bytes()
        .map(|b| format!("{b:02x}"))
        .collect();
    s.write_all(format!("\0AUTH EXTERNAL {who}\r\n").as_bytes())
        .map_err(io)?;
    let mut line = Vec::new();
    while !line.ends_with(b"\r\n") && line.len() < 200 {
        let mut b = [0];
        s.read_exact(&mut b).map_err(io)?;
        line.push(b[0]);
    }
    if !line.starts_with(b"OK") {
        return said("The apps can't be reached");
    }
    s.write_all(b"BEGIN\r\n").map_err(io)?;
    let mut ears = Ears(s.try_clone().map_err(io)?);
    let mut mouth = Mouth { s, serial: 0 };
    mouth.ask(DAEMON, "/org/freedesktop/DBus", DAEMON, "Hello", "", &[])?;
    ears.answer(mouth.serial)?;
    Ok((ears, mouth))
}

impl Ears {
    /// Waits for the answer to one question and passes over everything else. For the start, and for `send`.
    pub fn answer(&mut self, serial: u32) -> Result<Vec<V>> {
        for _ in 0..200 {
            let m = self
                .hear()
                .map_err(|_| Problem("There was no answer".into()))?;
            if m.to == serial && matches!(m.kind, Kind::Answer | Kind::Error) {
                return match (m.kind, m.body) {
                    (Kind::Answer, Some(b)) => Ok(b),
                    (_, b) => said(
                        b.and_then(|b| b.first().map(|v| v.str().to_string()))
                            .unwrap_or_else(|| "That was refused".into()),
                    ),
                };
            }
        }
        said("There was no answer")
    }

    /// From now on it may take for ever until something comes.
    pub fn patient(&self) {
        let _ = self.0.set_read_timeout(None);
    }
}

impl Mouth {
    pub fn ask(
        &mut self,
        to: &str,
        path: &str,
        face: &str,
        what: &str,
        sig: &str,
        args: &[V],
    ) -> Result<u32> {
        let fields = [(1, "o", path), (2, "s", face), (3, "s", what), (6, "s", to)];
        self.put(1, 0, &fields, 0, sig, args)
    }

    pub fn reply(&mut self, m: &Message, sig: &str, args: &[V]) -> Result<u32> {
        self.put(2, 1, &[(6, "s", &m.sender)], m.serial, sig, args)
    }

    pub fn refuse(&mut self, m: &Message, error: &str, why: &str) -> Result<u32> {
        let fields = [(4, "s", error), (6, "s", m.sender.as_str())];
        self.put(3, 1, &fields, m.serial, "s", &[V::Str(why.into())])
    }

    /// A signal for one program only: what happens to its notification is nobody else's business.
    pub fn signal(
        &mut self,
        to: &str,
        path: &str,
        face: &str,
        what: &str,
        sig: &str,
        args: &[V],
    ) -> Result<u32> {
        let fields = [(1, "o", path), (2, "s", face), (3, "s", what), (6, "s", to)];
        self.put(4, 1, &fields, 0, sig, args)
    }

    fn put(
        &mut self,
        kind: u8,
        flags: u8,
        fields: &[(u8, &str, &str)],
        answers: u32,
        sig: &str,
        args: &[V],
    ) -> Result<u32> {
        self.serial = self.serial.wrapping_add(1).max(1);
        let mut body = Vec::new();
        let mut rest = sig;
        for a in args {
            rest = put(&mut body, rest, a);
        }
        let mut head = Vec::new();
        let var = |kind: &str, v| V::Var(kind.into(), Box::new(v));
        for (code, kind, v) in fields {
            pad(&mut head, 8);
            let v = V::List(vec![V::U32((*code).into()), var(kind, V::Str((*v).into()))]);
            put(&mut head, "(yv)", &v);
        }
        if answers > 0 {
            let v = V::List(vec![V::U32(5), var("u", V::U32(answers))]);
            put(&mut head, "(yv)", &v);
        }
        if !sig.is_empty() {
            pad(&mut head, 8);
            head.extend([8, 1, b'g', 0, sig.len() as u8]);
            head.extend(sig.as_bytes());
            head.push(0);
        }
        let mut m = vec![b'l', kind, flags, 1];
        m.extend((body.len() as u32).to_le_bytes());
        m.extend(self.serial.to_le_bytes());
        m.extend((head.len() as u32).to_le_bytes());
        m.extend(head);
        pad(&mut m, 8);
        m.extend(body);
        self.s
            .write_all(&m)
            .map_err(|_| Problem("The apps can't be reached".into()))?;
        Ok(self.serial)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_come_back_as_they_went() {
        let s = |t: &str| V::Str(t.into());
        let hints = V::List(vec![
            V::List(vec![s("urgency"), V::Var("y".into(), Box::new(V::U32(2)))]),
            V::List(vec![
                s("desktop-entry"),
                V::Var("s".into(), Box::new(s("firefox"))),
            ]),
        ]);
        let all = [
            (s("héllo"), "s"),
            (V::U32(7), "u"),
            (V::List(vec![s("a"), s("b")]), "as"),
            (hints.clone(), "a{sv}"),
            (V::List(vec![]), "a{sv}"),
            (V::I32(-1), "i"),
            (V::Bool(true), "b"),
        ];
        let mut b = Vec::new();
        for (v, sig) in &all {
            assert_eq!(put(&mut b, sig, v), "");
        }
        let mut r = Reader::new(&b, 0);
        for (v, sig) in &all {
            assert_eq!(r.value(sig).unwrap(), (v.clone(), ""));
        }
        assert_eq!(hints.at("urgency").and_then(V::int), Some(2));
        assert_eq!(hints.at("desktop-entry").unwrap().str(), "firefox");
        assert!(hints.at("none").is_none());
    }

    #[test]
    fn nonsense_from_an_app_is_an_error() {
        for sig in [
            "a(so)",
            "s",
            "v",
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaas",
            "(((",
            "a",
            "a{",
            "?",
            "au",
            "ay",
            "a()",
            "é",
        ] {
            for b in [&b""[..], &[255; 40], &[8, 0, 0, 0, 1, 2, 3], &[0; 64]] {
                let _ = Reader::new(b, 0).value(sig);
            }
        }
    }
}
