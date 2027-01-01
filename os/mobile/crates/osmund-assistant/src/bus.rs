//! Just enough of D-Bus to read what an app puts on the screen, through the accessibility bus that every
//! toolkit already speaks for screen readers. Calls out and answers back; nobody can call us.

use std::io::{Read, Write};
use std::os::linux::net::SocketAddrExt;
use std::os::unix::net::{SocketAddr, UnixStream};
use std::time::Duration;

use crate::{said, Result};

#[derive(Debug, Clone, PartialEq)]
pub enum V {
    Str(String),
    U32(u32),
    I32(i32),
    Bool(bool),
    Num(f64),
    List(Vec<V>),
    /// Something held with its type. When sent: the type, then the value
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
    pub fn i32(&self) -> i32 {
        match self {
            Self::I32(n) => *n,
            Self::Var(_, v) => v.i32(),
            _ => 0,
        }
    }
    pub fn u32(&self) -> u32 {
        match self {
            Self::U32(n) => *n,
            Self::Var(_, v) => v.u32(),
            _ => 0,
        }
    }
}

fn pad(b: &mut Vec<u8>, to: usize) {
    while !b.len().is_multiple_of(to) {
        b.push(0);
    }
}

fn put(b: &mut Vec<u8>, v: &V) {
    let long = |b: &mut Vec<u8>, n: u32| {
        pad(b, 4);
        b.extend(n.to_le_bytes());
    };
    match v {
        V::Str(s) => {
            long(b, u32::try_from(s.len()).unwrap_or(0));
            b.extend(s.as_bytes());
            b.push(0);
        }
        V::U32(n) => long(b, *n),
        V::I32(n) => long(b, n.cast_unsigned()),
        V::Bool(x) => long(b, u32::from(*x)),
        V::Var(kind, v) => {
            b.push(u8::try_from(kind.len()).unwrap_or(0));
            b.extend(kind.as_bytes());
            b.push(0);
            put(b, v);
        }
        // Nothing here sends these
        V::Num(_) | V::List(_) => {}
    }
}

/// Reads values by their type. Anything that doesn't add up is an error, never a panic: it comes from an app.
struct Read_<'a> {
    b: &'a [u8],
    at: usize,
    deep: u8,
}

impl Read_<'_> {
    fn take(&mut self, n: usize) -> Option<&[u8]> {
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
    /// One value of the type at the start of `sig`, and the rest of `sig`.
    fn value<'s>(&mut self, sig: &'s str) -> Option<(V, &'s str)> {
        self.deep = self.deep.checked_add(1).filter(|d| *d < 32)?;
        let out = self.one(sig);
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
                V::U32(u16::from_le_bytes(self.take(2)?.try_into().ok()?).into())
            }
            b'x' | b't' | b'd' => {
                self.align(8);
                let raw: [u8; 8] = self.take(8)?.try_into().ok()?;
                V::Num(if kind == b'd' {
                    f64::from_le_bytes(raw)
                } else {
                    0.0
                })
            }
            b'v' => {
                let n = self.take(1)?[0];
                let kind = self.string(n.into())?;
                let v = self.value(&kind)?.0;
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
                if rest.starts_with(['(', '{', 'x', 't', 'd']) {
                    self.align(8);
                }
                let end = self.at.checked_add(len).filter(|e| *e <= self.b.len())?;
                let (mut all, mut after) = (Vec::new(), skip(rest)?);
                while self.at < end {
                    let was = self.at;
                    let (v, more) = self.value(rest)?;
                    all.push(v);
                    after = more;
                    if self.at == was {
                        return None;
                    }
                }
                return Some((V::List(all), after));
            }
            _ => return None,
        };
        Some((v, rest))
    }
}

/// What follows one whole type.
fn skip(sig: &str) -> Option<&str> {
    let b = sig.as_bytes();
    match b.first()? {
        b'a' => skip(sig.get(1..)?),
        b'(' | b'{' => {
            let mut open = 0;
            for (i, c) in b.iter().enumerate() {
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

pub struct Bus {
    s: UnixStream,
    serial: u32,
}

const BROKEN: &str = "The app did not answer";

/// One question in [`Bus::many`]
pub struct Ask<'a> {
    pub path: &'a str,
    pub face: &'a str,
    pub what: &'a str,
    pub sig: &'a str,
    pub args: &'a [V],
}

impl Bus {
    /// Connects to an address like `unix:path=/run/user/1000/bus,guid=...`.
    pub fn open(address: &str) -> Result<Self> {
        let io = |_| crate::Problem("The apps can't be reached".into());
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
            UnixStream::connect_addr(&SocketAddr::from_abstract_name(p).map_err(io)?).map_err(io)?
        } else {
            return said("The apps can't be reached");
        };
        s.set_read_timeout(Some(Duration::from_millis(1500)))
            .map_err(io)?;
        s.set_write_timeout(Some(Duration::from_millis(1500)))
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
        let mut bus = Self { s, serial: 0 };
        bus.call(
            "org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "Hello",
            "",
            &[],
        )?;
        Ok(bus)
    }

    pub fn call(
        &mut self,
        to: &str,
        path: &str,
        face: &str,
        what: &str,
        sig: &str,
        args: &[V],
    ) -> Result<Vec<V>> {
        self.send(to, path, face, what, sig, args)?;
        for _ in 0..200 {
            if let Some((serial, answer)) = self.next()? {
                if serial == self.serial {
                    return answer;
                }
            }
        }
        said(BROKEN)
    }

    /// Many questions to one program at once, and the answers in the same order. Asking one at a time would
    /// wait for the program again and again.
    pub fn many(&mut self, to: &str, asks: &[Ask]) -> Result<Vec<Result<Vec<V>>>> {
        let first = self.serial.wrapping_add(1);
        for a in asks {
            self.send(to, a.path, a.face, a.what, a.sig, a.args)?;
        }
        let mut out: Vec<Option<Result<Vec<V>>>> = asks.iter().map(|_| None).collect();
        let mut left = asks.len();
        let mut others = 0;
        while left > 0 {
            match self.next()? {
                Some((serial, answer)) => {
                    let place = out.get_mut(serial.wrapping_sub(first) as usize);
                    if let Some(p @ None) = place {
                        *p = Some(answer);
                        left -= 1;
                    }
                }
                None if others < 2000 => others += 1,
                None => return said(BROKEN),
            }
        }
        Ok(out
            .into_iter()
            .map(|a| a.unwrap_or_else(|| said(BROKEN)))
            .collect())
    }

    fn send(
        &mut self,
        to: &str,
        path: &str,
        face: &str,
        what: &str,
        sig: &str,
        args: &[V],
    ) -> Result<()> {
        self.serial += 1;
        let mut body = Vec::new();
        for a in args {
            put(&mut body, a);
        }
        let mut fields = Vec::new();
        for (code, kind, v) in [
            (1, "o", path),
            (2, "s", face),
            (3, "s", what),
            (6, "s", to),
            (8, "g", sig),
        ] {
            if v.is_empty() {
                continue;
            }
            pad(&mut fields, 8);
            fields.extend([code, 1, kind.as_bytes()[0], 0]);
            if kind == "g" {
                fields.push(u8::try_from(v.len()).unwrap_or(0));
                fields.extend(v.as_bytes());
                fields.push(0);
            } else {
                put(&mut fields, &V::Str(v.into()));
            }
        }
        let size = |b: &Vec<u8>| u32::try_from(b.len()).unwrap_or(0).to_le_bytes();
        let mut m = vec![b'l', 1, 0, 1];
        m.extend(size(&body));
        m.extend(self.serial.to_le_bytes());
        m.extend(size(&fields));
        m.extend(fields);
        pad(&mut m, 8);
        m.extend(body);
        self.s.write_all(&m).or_else(|_| said(BROKEN))
    }

    /// The next message, if it answers a call: which one, and the answer.
    #[allow(clippy::type_complexity)]
    fn next(&mut self) -> Result<Option<(u32, Result<Vec<V>>)>> {
        let mut head = [0; 16];
        self.s.read_exact(&mut head).or_else(|_| said(BROKEN))?;
        let long = |i: usize| {
            u32::from_le_bytes([head[i], head[i + 1], head[i + 2], head[i + 3]]) as usize
        };
        let (body, fields) = (long(4), long(12));
        if head[0] != b'l' || body + fields > 8_000_000 {
            return said(BROKEN);
        }
        let at = (16 + fields).next_multiple_of(8);
        let mut all = head.to_vec();
        all.resize(at + body, 0);
        self.s
            .read_exact(&mut all[16..])
            .or_else(|_| said(BROKEN))?;
        let mut r = Read_ {
            b: &all[..16 + fields],
            at: 12,
            deep: 0,
        };
        let Some((V::List(fields), _)) = r.value("a(yv)") else {
            return said(BROKEN);
        };
        let field = |n: u32| {
            fields
                .iter()
                .find(|f| f.list().first().is_some_and(|c| c.u32() == n))
                .and_then(|f| f.list().get(1))
        };
        let (2 | 3, Some(to)) = (head[1], field(5).map(V::u32)) else {
            return Ok(None);
        };
        if head[1] == 3 {
            return Ok(Some((to, said(BROKEN))));
        }
        let mut sig = field(8).map_or("", V::str);
        let mut r = Read_ {
            b: &all[at..],
            at: 0,
            deep: 0,
        };
        let mut out = Vec::new();
        while !sig.is_empty() {
            let Some((v, rest)) = r.value(sig) else {
                return said(BROKEN);
            };
            out.push(v);
            sig = rest;
        }
        Ok(Some((to, Ok(out))))
    }

    pub fn property(&mut self, to: &str, path: &str, face: &str, name: &str) -> Result<V> {
        let args = [V::Str(face.into()), V::Str(name.into())];
        self.call(
            to,
            path,
            "org.freedesktop.DBus.Properties",
            "Get",
            "ss",
            &args,
        )?
        .into_iter()
        .next()
        .map_or_else(|| said(BROKEN), Ok)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_come_back_as_they_went() {
        let mut b = Vec::new();
        for v in [
            V::Str("héllo".into()),
            V::U32(7),
            V::Bool(true),
            V::Var("s".into(), Box::new(V::Str("in".into()))),
        ] {
            put(&mut b, &v);
        }
        let mut r = Read_ {
            b: &b,
            at: 0,
            deep: 0,
        };
        assert_eq!(r.value("s").unwrap().0.str(), "héllo");
        assert_eq!(r.value("u").unwrap().0.u32(), 7);
        assert_eq!(r.value("b").unwrap().0, V::Bool(true));
        assert_eq!(r.value("v").unwrap().0.str(), "in");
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
        ] {
            for b in [&b""[..], &[255; 40], &[8, 0, 0, 0, 1, 2, 3], &[0; 64]] {
                let _ = Read_ { b, at: 0, deep: 0 }.value(sig);
            }
        }
    }
}
