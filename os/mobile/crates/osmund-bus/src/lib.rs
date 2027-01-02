#![forbid(unsafe_code)]
//! Just enough of D-Bus for the phone's own programs. The assistant reads what an app puts on the screen with it,
//! and Bluetooth talks to BlueZ. Answers, signals and calls from others all come in through [`Bus::read`];
//! [`Bus::call`] asks and waits for the one answer.

use std::collections::VecDeque;
use std::fmt;
use std::io::{IoSliceMut, Write};
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::linux::net::SocketAddrExt;
use std::os::unix::net::{SocketAddr, UnixStream};
use std::time::Duration;

use rustix::net::{recvmsg, RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags};

/// What went wrong, in words for a person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem(pub String);

pub type Result<T> = std::result::Result<T, Problem>;

fn said<T>(words: impl Into<String>) -> Result<T> {
    Err(Problem(words.into()))
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Problem {}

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
    /// Whether it is a yes.
    pub fn is(&self) -> bool {
        match self {
            Self::Bool(b) => *b,
            Self::Var(_, v) => v.is(),
            _ => false,
        }
    }
    /// A text, held with its type.
    pub fn text(s: impl Into<String>) -> Self {
        Self::Var("s".into(), Box::new(Self::Str(s.into())))
    }
    /// A yes or a no, held with its type.
    pub fn yes(b: bool) -> Self {
        Self::Var("b".into(), Box::new(Self::Bool(b)))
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

/// Writes one value of the type at the start of `sig`, and gives the rest of `sig`. What doesn't fit its type is
/// written as nothing: an empty text, or 0.
fn put<'s>(b: &mut Vec<u8>, sig: &'s str, v: &V) -> &'s str {
    let long = |b: &mut Vec<u8>, n: u32| {
        pad(b, 4);
        b.extend(n.to_le_bytes());
    };
    let Some(rest) = skip(sig) else { return "" };
    match sig.as_bytes()[0] {
        b's' | b'o' => {
            // A text with a zero in it would end the connection
            let s = v.str().replace('\0', "");
            long(b, u32::try_from(s.len()).unwrap_or(0));
            b.extend(s.as_bytes());
            b.push(0);
        }
        b'g' => signature(b, v.str()),
        b'y' => b.push(u8::try_from(v.u32()).unwrap_or(0)),
        b'n' | b'q' => {
            pad(b, 2);
            b.extend(u16::try_from(v.u32()).unwrap_or(0).to_le_bytes());
        }
        b'i' => long(b, v.i32().cast_unsigned()),
        b'b' => long(b, u32::from(v.is())),
        b'v' => {
            if let V::Var(kind, v) = v {
                signature(b, kind);
                put(b, kind, v);
            } else {
                signature(b, "s");
                put(b, "s", v);
            }
        }
        b'(' | b'{' => {
            pad(b, 8);
            let mut inner = &sig[1..];
            for part in v.list() {
                if inner.starts_with([')', '}']) {
                    break;
                }
                inner = put(b, inner, part);
            }
        }
        b'a' => {
            long(b, 0);
            let at = b.len() - 4;
            if sig[1..].starts_with(['(', '{', 'x', 't', 'd']) {
                pad(b, 8);
            }
            let from = b.len();
            for part in v.list() {
                put(b, &sig[1..], part);
            }
            let len = u32::try_from(b.len() - from).unwrap_or(0);
            b[at..at + 4].copy_from_slice(&len.to_le_bytes());
        }
        b'x' | b't' | b'd' => {
            pad(b, 8);
            b.extend([0; 8]);
        }
        _ => long(b, v.u32()),
    }
    rest
}

fn signature(b: &mut Vec<u8>, sig: &str) {
    b.push(u8::try_from(sig.len()).unwrap_or(0));
    b.extend(sig.as_bytes());
    b.push(0);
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Call,
    Answer,
    Refusal,
    Signal,
}

/// One message, whoever it is from.
#[derive(Debug)]
pub struct Msg {
    pub kind: Kind,
    pub serial: u32,
    /// Which of our calls it answers
    pub answers: u32,
    pub sender: String,
    pub path: String,
    pub face: String,
    pub what: String,
    /// The name of a refusal, such as org.bluez.Error.Failed
    pub error: String,
    pub body: Vec<V>,
    /// Open files that came along. A value of type h is a place in here
    pub files: Vec<OwnedFd>,
}

impl Msg {
    /// The first value, or nothing.
    pub fn first(&self) -> &V {
        self.at(0)
    }
    pub fn at(&self, n: usize) -> &V {
        const NONE: &V = &V::U32(0);
        self.body.get(n).unwrap_or(NONE)
    }
    fn answer(self) -> Result<Vec<V>> {
        if self.kind == Kind::Refusal {
            return said(BROKEN);
        }
        Ok(self.body)
    }
}

pub struct Bus {
    s: UnixStream,
    serial: u32,
    /// What came while we waited for an answer, for someone who wants to hear it
    kept: VecDeque<Msg>,
    keeps: bool,
    files: Vec<OwnedFd>,
}

const BROKEN: &str = "The app did not answer";
pub const DBUS: &str = "org.freedesktop.DBus";
pub const PROPERTIES: &str = "org.freedesktop.DBus.Properties";

/// One question in [`Bus::many`]
pub struct Ask<'a> {
    pub path: &'a str,
    pub face: &'a str,
    pub what: &'a str,
    pub sig: &'a str,
    pub args: &'a [V],
}

impl AsFd for Bus {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.s.as_fd()
    }
}

impl Bus {
    /// Connects to an address like `unix:path=/run/user/1000/bus,guid=...`.
    pub fn open(address: &str) -> Result<Self> {
        let io = |_| Problem("The apps can't be reached".into());
        let first = address.split(';').next().unwrap_or("");
        let part = |k: &str| {
            first
                .trim_start_matches("unix:")
                .split(',')
                .find_map(|p| p.strip_prefix(k))
        };
        let s = if let Some(p) = part("path=") {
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
        let mut bus = Self {
            s,
            serial: 0,
            kept: VecDeque::new(),
            keeps: false,
            files: Vec::new(),
        };
        let hello = format!("\0AUTH EXTERNAL {who}\r\n");
        bus.s.write_all(hello.as_bytes()).map_err(io)?;
        if !bus.line()?.starts_with(b"OK") {
            return said("The apps can't be reached");
        }
        // A bus that can't pass files says ERROR, and is good for everything else
        bus.s.write_all(b"NEGOTIATE_UNIX_FD\r\n").map_err(io)?;
        bus.line()?;
        bus.s.write_all(b"BEGIN\r\n").map_err(io)?;
        bus.call(DBUS, "/org/freedesktop/DBus", DBUS, "Hello", "", &[])?;
        Ok(bus)
    }

    /// The bus of the whole system.
    pub fn system() -> Result<Self> {
        let usual = "unix:path=/run/dbus/system_bus_socket";
        Self::open(&std::env::var("DBUS_SYSTEM_BUS_ADDRESS").unwrap_or_else(|_| usual.into()))
    }

    /// The bus of this session.
    pub fn session() -> Result<Self> {
        Self::open(&std::env::var("DBUS_SESSION_BUS_ADDRESS").unwrap_or_default())
    }

    fn line(&mut self) -> Result<Vec<u8>> {
        let mut line = Vec::new();
        while !line.ends_with(b"\r\n") && line.len() < 200 {
            let mut b = [0];
            self.fill(&mut b)?;
            line.push(b[0]);
        }
        Ok(line)
    }

    /// From now on signals and calls that come while [`Self::call`] waits are kept for [`Self::read`].
    pub fn listen(&mut self) {
        self.keeps = true;
    }

    /// Asks the bus for signals, by a rule such as `sender='org.bluez'`.
    pub fn signals(&mut self, rule: &str) -> Result<()> {
        let rule = [V::Str(rule.into())];
        self.call(DBUS, "/org/freedesktop/DBus", DBUS, "AddMatch", "s", &rule)
            .map(|_| ())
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
        let mine = self.post(to, path, face, what, sig, args)?;
        for _ in 0..2000 {
            let m = self.next()?;
            if matches!(m.kind, Kind::Answer | Kind::Refusal) && m.answers == mine {
                return m.answer();
            }
            self.keep(m);
        }
        said(BROKEN)
    }

    fn keep(&mut self, m: Msg) {
        if self.keeps {
            self.kept.push_back(m);
        }
    }

    /// Many questions to one program at once, and the answers in the same order. Asking one at a time would
    /// wait for the program again and again.
    pub fn many(&mut self, to: &str, asks: &[Ask]) -> Result<Vec<Result<Vec<V>>>> {
        let first = self.serial.wrapping_add(1);
        for a in asks {
            self.post(to, a.path, a.face, a.what, a.sig, a.args)?;
        }
        let mut out: Vec<Option<Result<Vec<V>>>> = asks.iter().map(|_| None).collect();
        let mut left = asks.len();
        let mut others = 0;
        while left > 0 {
            let m = self.next()?;
            if matches!(m.kind, Kind::Answer | Kind::Refusal) {
                let place = out.get_mut(m.answers.wrapping_sub(first) as usize);
                if let Some(p @ None) = place {
                    *p = Some(m.answer());
                    left -= 1;
                }
            } else if others < 2000 {
                others += 1;
                self.keep(m);
            } else {
                return said(BROKEN);
            }
        }
        Ok(out
            .into_iter()
            .map(|a| a.unwrap_or_else(|| said(BROKEN)))
            .collect())
    }

    /// Asks without waiting. The answer comes through [`Self::read`], with this number in `answers`.
    pub fn post(
        &mut self,
        to: &str,
        path: &str,
        face: &str,
        what: &str,
        sig: &str,
        args: &[V],
    ) -> Result<u32> {
        let fields = [
            (1, "o", path),
            (2, "s", face),
            (3, "s", what),
            (6, "s", to),
            (8, "g", sig),
        ];
        self.send(1, None, &fields, sig, args)
    }

    /// Answers a call.
    pub fn reply(&mut self, to: &Caller, sig: &str, args: &[V]) -> Result<()> {
        let fields = [(6, "s", to.0.as_str()), (8, "g", sig)];
        self.send(2, Some(to.1), &fields, sig, args).map(|_| ())
    }

    /// Says no to a call, with the name of a refusal and why.
    pub fn refuse(&mut self, to: &Caller, name: &str, why: &str) -> Result<()> {
        let fields = [(4, "s", name), (6, "s", to.0.as_str()), (8, "g", "s")];
        self.send(3, Some(to.1), &fields, "s", &[V::Str(why.into())])
            .map(|_| ())
    }

    fn send(
        &mut self,
        kind: u8,
        answers: Option<u32>,
        texts: &[(u8, &str, &str)],
        sig: &str,
        args: &[V],
    ) -> Result<u32> {
        self.serial += 1;
        let mut body = Vec::new();
        let mut left = sig;
        for a in args {
            left = put(&mut body, left, a);
        }
        let mut fields = Vec::new();
        for (code, kind, v) in texts {
            if v.is_empty() {
                continue;
            }
            pad(&mut fields, 8);
            fields.push(*code);
            signature(&mut fields, kind);
            put(&mut fields, kind, &V::Str((*v).into()));
        }
        if let Some(n) = answers {
            pad(&mut fields, 8);
            fields.push(5);
            signature(&mut fields, "u");
            put(&mut fields, "u", &V::U32(n));
        }
        let size = |b: &Vec<u8>| u32::try_from(b.len()).unwrap_or(0).to_le_bytes();
        // An answer wants no answer
        let mut m = vec![b'l', kind, u8::from(kind != 1), 1];
        m.extend(size(&body));
        m.extend(self.serial.to_le_bytes());
        m.extend(size(&fields));
        m.extend(fields);
        pad(&mut m, 8);
        m.extend(body);
        self.s.write_all(&m).or_else(|_| said(BROKEN))?;
        Ok(self.serial)
    }

    /// Reads until `b` is full, and keeps the files that come along.
    fn fill(&mut self, b: &mut [u8]) -> Result<()> {
        let mut at = 0;
        while at < b.len() {
            let mut room = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(8))];
            let mut more = RecvAncillaryBuffer::new(&mut room);
            let n = match recvmsg(
                &self.s,
                &mut [IoSliceMut::new(&mut b[at..])],
                &mut more,
                RecvFlags::CMSG_CLOEXEC,
            ) {
                Ok(r) if r.bytes > 0 => r.bytes,
                Err(rustix::io::Errno::INTR) => 0,
                _ => return said(BROKEN),
            };
            for m in more.drain() {
                if let RecvAncillaryMessage::ScmRights(files) = m {
                    self.files.extend(files);
                }
            }
            at += n;
        }
        Ok(())
    }

    /// Whether [`Self::read`] has something without waiting for it.
    pub fn has_kept(&self) -> bool {
        !self.kept.is_empty()
    }

    /// The next message. Waits a moment for it.
    pub fn read(&mut self) -> Result<Msg> {
        match self.kept.pop_front() {
            Some(m) => Ok(m),
            None => self.next(),
        }
    }

    fn next(&mut self) -> Result<Msg> {
        let mut head = [0; 16];
        self.fill(&mut head)?;
        let long = |i: usize| {
            u32::from_le_bytes([head[i], head[i + 1], head[i + 2], head[i + 3]]) as usize
        };
        let (body, fields) = (long(4), long(12));
        if head[0] != b'l' || body > 8_000_000 || fields > 100_000 {
            return said(BROKEN);
        }
        let at = (16 + fields).next_multiple_of(8);
        let mut all = head.to_vec();
        all.resize(at + body, 0);
        self.fill(&mut all[16..])?;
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
        let text = |n| field(n).map_or("", V::str).to_string();
        let sig = text(8);
        let mut left = sig.as_str();
        let mut r = Read_ {
            b: &all[at..],
            at: 0,
            deep: 0,
        };
        let mut out = Vec::new();
        while !left.is_empty() {
            let Some((v, rest)) = r.value(left) else {
                return said(BROKEN);
            };
            out.push(v);
            left = rest;
        }
        Ok(Msg {
            kind: match head[1] {
                1 => Kind::Call,
                2 => Kind::Answer,
                3 => Kind::Refusal,
                _ => Kind::Signal,
            },
            serial: u32::from_le_bytes([head[8], head[9], head[10], head[11]]),
            answers: field(5).map_or(0, V::u32),
            sender: text(7),
            path: text(1),
            face: text(2),
            what: text(3),
            error: text(4),
            body: out,
            files: std::mem::take(&mut self.files),
        })
    }

    pub fn property(&mut self, to: &str, path: &str, face: &str, name: &str) -> Result<V> {
        let args = [V::Str(face.into()), V::Str(name.into())];
        self.call(to, path, PROPERTIES, "Get", "ss", &args)?
            .into_iter()
            .next()
            .map_or_else(|| said(BROKEN), Ok)
    }
}

/// Who is waiting for an answer, and to what.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Caller(pub String, pub u32);

impl From<&Msg> for Caller {
    fn from(m: &Msg) -> Self {
        Self(m.sender.clone(), m.serial)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn back(sig: &str, v: &V) -> V {
        // After one byte, so that nothing is right by luck
        let mut b = vec![7];
        put(&mut b, sig, v);
        let mut r = Read_ {
            b: &b,
            at: 1,
            deep: 0,
        };
        let out = r.value(sig).unwrap();
        assert_eq!((out.1, r.at), ("", b.len()), "{sig}");
        out.0
    }

    #[test]
    fn values_come_back_as_they_went() {
        let s = |t: &str| V::Str(t.into());
        for (sig, v) in [
            ("s", s("héllo")),
            ("o", s("/org/bluez")),
            ("u", V::U32(7)),
            ("q", V::U32(0x0107)),
            ("i", V::I32(-3)),
            ("b", V::Bool(true)),
            ("v", V::text("in")),
            ("as", V::List(vec![s("a"), s("bc"), s("")])),
            ("as", V::List(vec![])),
            (
                "a{sv}",
                V::List(vec![
                    V::List(vec![s("Transport"), V::text("auto")]),
                    V::List(vec![s("DuplicateData"), V::yes(false)]),
                ]),
            ),
            ("(sub)", V::List(vec![s("x"), V::U32(1), V::Bool(false)])),
        ] {
            assert_eq!(back(sig, &v), v, "{sig}");
        }
    }

    #[test]
    fn what_does_not_fit_is_nothing() {
        assert_eq!(back("s", &V::U32(3)).str(), "");
        assert_eq!(back("u", &V::Str("x".into())).u32(), 0);
        assert_eq!(back("s", &V::Str("a\0b".into())).str(), "ab");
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
            "aé",
        ] {
            for b in [&b""[..], &[255; 40], &[8, 0, 0, 0, 1, 2, 3], &[0; 64]] {
                let _ = Read_ { b, at: 0, deep: 0 }.value(sig);
            }
        }
    }
}
