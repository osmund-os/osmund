//! Just enough of the Wayland protocol to show one window: a surface, shared memory, touch and
//! pointer. Written from the public protocol description, with no library.

use osmund_android_sandbox::sys;
use std::io::{Error, ErrorKind, Result};
use std::os::fd::{OwnedFd, RawFd};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;

/// What the compositor says: which object, which event, and its fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub object: u32,
    pub code: u16,
    pub body: Vec<u8>,
}

/// Fields of an event or request. Everything is in 4-byte words.
pub struct Words<'a>(pub &'a [u8]);

impl Words<'_> {
    pub fn u32(&mut self) -> Result<u32> {
        let (a, b) = self
            .0
            .split_first_chunk::<4>()
            .ok_or(ErrorKind::InvalidData)?;
        self.0 = b;
        Ok(u32::from_ne_bytes(*a))
    }
    pub fn i32(&mut self) -> Result<i32> {
        self.u32().map(|n| n as i32)
    }
    pub fn text(&mut self) -> Result<String> {
        let n = self.u32()? as usize;
        let (a, b) = self
            .0
            .split_at_checked(n.next_multiple_of(4))
            .ok_or(ErrorKind::InvalidData)?;
        self.0 = b;
        Ok(String::from_utf8_lossy(&a[..n.saturating_sub(1)]).into_owned())
    }
}

/// Builds one request.
pub struct Request(Vec<u8>);

impl Request {
    pub fn new(object: u32, code: u16) -> Self {
        let mut v = object.to_ne_bytes().to_vec();
        v.extend((code as u32).to_ne_bytes());
        Self(v)
    }
    pub fn u32(mut self, n: u32) -> Self {
        self.0.extend(n.to_ne_bytes());
        self
    }
    pub fn i32(self, n: i32) -> Self {
        self.u32(n as u32)
    }
    pub fn text(self, s: &str) -> Self {
        let mut r = self.u32(s.len() as u32 + 1);
        r.0.extend(s.as_bytes());
        r.0.push(0);
        r.0.resize(r.0.len().next_multiple_of(4), 0);
        r
    }
    fn finish(mut self) -> Vec<u8> {
        let head = (self.0.len() as u32) << 16
            | u32::from_ne_bytes(self.0[4..8].try_into().expect("four bytes"));
        self.0[4..8].copy_from_slice(&head.to_ne_bytes());
        self.0
    }
}

/// The sending half. Requests are kept together until `flush`.
pub struct Display {
    socket: UnixStream,
    waiting: Vec<u8>,
    last: u32,
    free: Vec<u32>,
}

impl Display {
    pub fn open() -> Result<Self> {
        let name = PathBuf::from(std::env::var_os("WAYLAND_DISPLAY").unwrap_or("wayland-0".into()));
        let folder = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").unwrap_or_default());
        UnixStream::connect(folder.join(name)).map(Self::on)
    }

    pub fn on(socket: UnixStream) -> Self {
        Self {
            socket,
            waiting: vec![],
            last: 1,
            free: vec![],
        }
    }

    pub fn events(&self) -> Result<Events> {
        Ok(Events {
            socket: self.socket.try_clone()?,
            bytes: vec![],
            fds: vec![],
        })
    }

    /// A number for a new object. Old ones are used again once the compositor has let go of them.
    pub fn new_id(&mut self) -> u32 {
        self.free.pop().unwrap_or_else(|| {
            self.last += 1;
            self.last
        })
    }

    pub fn let_go(&mut self, id: u32) {
        self.free.push(id);
    }

    pub fn ask(&mut self, r: Request) {
        self.waiting.extend(r.finish());
    }

    pub fn ask_with(&mut self, r: Request, fd: RawFd) -> Result<()> {
        self.flush()?;
        sys::send_with(&self.socket, &r.finish(), &[fd])
    }

    pub fn flush(&mut self) -> Result<()> {
        if !self.waiting.is_empty() {
            sys::send_with(&self.socket, &self.waiting, &[])?;
            self.waiting.clear();
        }
        Ok(())
    }
}

/// The receiving half. A descriptor comes with, or just before, the event it belongs to.
pub struct Events {
    socket: UnixStream,
    bytes: Vec<u8>,
    fds: Vec<OwnedFd>,
}

impl Events {
    pub fn next_event(&mut self) -> Result<Option<Event>> {
        loop {
            if let Some((e, used)) = parse(&self.bytes)? {
                self.bytes.drain(..used);
                return Ok(Some(e));
            }
            let mut b = [0; 4096];
            match sys::receive_with(&self.socket, &mut b, &mut self.fds)? {
                0 => return Ok(None),
                n => self.bytes.extend(&b[..n]),
            }
        }
    }

    /// Descriptors that have come so far and were not taken yet.
    pub fn descriptors(&mut self) -> Vec<OwnedFd> {
        std::mem::take(&mut self.fds)
    }
}

fn parse(b: &[u8]) -> Result<Option<(Event, usize)>> {
    let mut w = Words(b);
    let (Ok(object), Ok(head)) = (w.u32(), w.u32()) else {
        return Ok(None);
    };
    let size = (head >> 16) as usize;
    if size < 8 || !size.is_multiple_of(4) {
        return Err(Error::new(
            ErrorKind::InvalidData,
            "compositor sent an impossible size",
        ));
    }
    if b.len() < size {
        return Ok(None);
    }
    Ok(Some((
        Event {
            object,
            code: head as u16,
            body: b[8..size].to_vec(),
        },
        size,
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_read_back() {
        for s in ["", "abc", "abcd", "naïve"] {
            let b = Request::new(7, 3).u32(9).text(s).i32(-2).finish();
            assert!(parse(&b[..b.len() - 1]).unwrap().is_none());
            let (e, used) = parse(&b).unwrap().unwrap();
            assert_eq!((e.object, e.code, used), (7, 3, b.len()));
            let mut w = Words(&e.body);
            assert_eq!(
                (
                    w.u32().unwrap(),
                    w.text().unwrap().as_str(),
                    w.i32().unwrap()
                ),
                (9, s, -2)
            );
            assert!(w.0.is_empty() && w.u32().is_err());
        }
    }

    #[test]
    fn impossible_sizes_are_errors() {
        for size in [0u32, 4, 9] {
            let mut b = 1u32.to_ne_bytes().to_vec();
            b.extend((size << 16).to_ne_bytes());
            assert!(parse(&b).is_err());
        }
        assert!(Words(&[200, 0, 0, 0, 1]).text().is_err());
    }
}
