//! What is said between Android and the host, over one socket for each app.
//!
//! A message is its length (4 bytes, little-endian, counting the kind), its kind (1 byte) and its
//! fields. Numbers are little-endian; text is a 2-byte length and UTF-8. Android is not trusted:
//! anything out of place ends the connection.

use osmund_android_sandbox::sys;
use std::io::{Error, ErrorKind, Result};
use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use std::os::unix::net::UnixStream;

pub const VERSION: u32 = 1;
/// Longest message. Pictures travel as shared memory, not in here.
const LONGEST: usize = 64 * 1024;

fn bad(what: &str) -> Error {
    Error::new(ErrorKind::InvalidData, what)
}

/// Reads fields one after another, and never past the end.
pub struct Fields<'a>(&'a [u8]);

impl<'a> Fields<'a> {
    pub fn new(b: &'a [u8]) -> Self {
        Self(b)
    }
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let (a, b) = self
            .0
            .split_at_checked(n)
            .ok_or_else(|| bad("message is too short"))?;
        self.0 = b;
        Ok(a)
    }
    pub fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    pub fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(
            self.take(4)?.try_into().expect("four bytes"),
        ))
    }
    pub fn i32(&mut self) -> Result<i32> {
        self.u32().map(|n| n as i32)
    }
    pub fn flag(&mut self) -> Result<bool> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(bad("neither yes nor no")),
        }
    }
    pub fn text(&mut self) -> Result<String> {
        let n = u16::from_le_bytes(self.take(2)?.try_into().expect("two bytes"));
        String::from_utf8(self.take(n as usize)?.to_vec()).map_err(|_| bad("text is not UTF-8"))
    }
    pub fn end(self) -> Result<()> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err(bad("message is too long"))
        }
    }
}

#[derive(Default)]
struct Put(Vec<u8>);

impl Put {
    fn u8(mut self, n: u8) -> Self {
        self.0.push(n);
        self
    }
    fn u32(mut self, n: u32) -> Self {
        self.0.extend(n.to_le_bytes());
        self
    }
    /// Text that is too long is cut, between letters.
    fn text(mut self, s: &str) -> Self {
        let s = &s[..s.floor_char_boundary(u16::MAX as usize)];
        self.0.extend((s.len() as u16).to_le_bytes());
        self.0.extend(s.as_bytes());
        self
    }
}

/// From Android, about one app.
#[derive(Debug)]
pub enum FromApp {
    Hello {
        version: u32,
        package: String,
        label: String,
    },
    /// Shared memory to draw in. The descriptor comes with the message.
    Buffer {
        id: u32,
        width: u32,
        height: u32,
        stride: u32,
        memory: OwnedFd,
    },
    /// A buffer is no longer used by Android.
    Forget {
        id: u32,
    },
    /// Show this buffer. Android must not draw in it again until it is released.
    Frame {
        id: u32,
    },
    /// The app had something to go back to, or not.
    BackDone {
        handled: bool,
    },
    /// The app has stopped, or runs again.
    Frozen {
        frozen: bool,
    },
    /// Why the app should keep running out of sight ("sound", "download"), or nothing.
    Busy {
        why: String,
    },
    /// Something to write in is waiting for text, or no longer.
    Typing {
        on: bool,
    },
    Closed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Touch {
    Down,
    Move,
    Up,
}

/// To Android, about one app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToApp {
    /// How big to draw, in real pixels, and how many of them make one of the phone's.
    Size {
        width: u32,
        height: u32,
        scale: u32,
    },
    /// Android may draw in this buffer again.
    Release {
        id: u32,
    },
    /// The last frame is on the glass: now is the time for the next.
    Next,
    Touch {
        what: Touch,
        finger: i32,
        x: i32,
        y: i32,
        time: u32,
    },
    /// Everything since the last of these happened at once.
    TouchDone,
    /// The gesture turned out to be the phone's: forget it.
    TouchCancel,
    Back,
    Freeze {
        frozen: bool,
    },
    /// Something was typed.
    Text {
        text: String,
    },
    /// A key that is not text, by Android's number for it: 67 deletes, 66 is Enter, 19 to 22 move.
    Key {
        code: i32,
        down: bool,
    },
    Close,
}

impl FromApp {
    fn read(kind: u8, body: &[u8], fds: &mut Vec<OwnedFd>) -> Result<Self> {
        let mut f = Fields::new(body);
        let m = match kind {
            1 => Self::Hello {
                version: f.u32()?,
                package: f.text()?,
                label: f.text()?,
            },
            2 => Self::Buffer {
                id: f.u32()?,
                width: f.u32()?,
                height: f.u32()?,
                stride: f.u32()?,
                memory: if fds.is_empty() {
                    return Err(bad("buffer without memory"));
                } else {
                    fds.remove(0)
                },
            },
            3 => Self::Forget { id: f.u32()? },
            4 => Self::Frame { id: f.u32()? },
            5 => Self::BackDone { handled: f.flag()? },
            6 => Self::Frozen { frozen: f.flag()? },
            7 => Self::Busy { why: f.text()? },
            8 => Self::Closed,
            9 => Self::Typing { on: f.flag()? },
            _ => return Err(bad("unknown message")),
        };
        f.end()?;
        Ok(m)
    }

    pub fn send(&self, to: &UnixStream) -> Result<()> {
        let mut fds: Vec<RawFd> = vec![];
        let p = Put::default();
        let p = match self {
            Self::Hello {
                version,
                package,
                label,
            } => p.u8(1).u32(*version).text(package).text(label),
            Self::Buffer {
                id,
                width,
                height,
                stride,
                memory,
            } => {
                fds.push(memory.as_raw_fd());
                p.u8(2).u32(*id).u32(*width).u32(*height).u32(*stride)
            }
            Self::Forget { id } => p.u8(3).u32(*id),
            Self::Frame { id } => p.u8(4).u32(*id),
            Self::BackDone { handled } => p.u8(5).u8(*handled as u8),
            Self::Frozen { frozen } => p.u8(6).u8(*frozen as u8),
            Self::Busy { why } => p.u8(7).text(why),
            Self::Closed => p.u8(8),
            Self::Typing { on } => p.u8(9).u8(*on as u8),
        };
        post(to, &p.0, &fds)
    }
}

impl ToApp {
    fn read(kind: u8, body: &[u8], _: &mut Vec<OwnedFd>) -> Result<Self> {
        let mut f = Fields::new(body);
        let m = match kind {
            1 => Self::Size {
                width: f.u32()?,
                height: f.u32()?,
                scale: f.u32()?,
            },
            2 => Self::Release { id: f.u32()? },
            3 => Self::Next,
            4 => Self::Touch {
                what: match f.u8()? {
                    0 => Touch::Down,
                    1 => Touch::Move,
                    2 => Touch::Up,
                    _ => return Err(bad("unknown touch")),
                },
                finger: f.i32()?,
                x: f.i32()?,
                y: f.i32()?,
                time: f.u32()?,
            },
            5 => Self::TouchDone,
            6 => Self::TouchCancel,
            7 => Self::Back,
            8 => Self::Freeze { frozen: f.flag()? },
            9 => Self::Close,
            10 => Self::Text { text: f.text()? },
            11 => Self::Key {
                code: f.i32()?,
                down: f.flag()?,
            },
            _ => return Err(bad("unknown message")),
        };
        f.end()?;
        Ok(m)
    }

    pub fn send(&self, to: &UnixStream) -> Result<()> {
        let p = Put::default();
        let p = match self {
            Self::Size {
                width,
                height,
                scale,
            } => p.u8(1).u32(*width).u32(*height).u32(*scale),
            Self::Release { id } => p.u8(2).u32(*id),
            Self::Next => p.u8(3),
            Self::Touch {
                what,
                finger,
                x,
                y,
                time,
            } => p
                .u8(4)
                .u8(*what as u8)
                .u32(*finger as u32)
                .u32(*x as u32)
                .u32(*y as u32)
                .u32(*time),
            Self::TouchDone => p.u8(5),
            Self::TouchCancel => p.u8(6),
            Self::Back => p.u8(7),
            Self::Freeze { frozen } => p.u8(8).u8(*frozen as u8),
            Self::Close => p.u8(9),
            Self::Text { text } => p.u8(10).text(text),
            Self::Key { code, down } => p.u8(11).u32(*code as u32).u8(*down as u8),
        };
        post(to, &p.0, &[])
    }
}

fn post(to: &UnixStream, body: &[u8], fds: &[RawFd]) -> Result<()> {
    let mut all = (body.len() as u32).to_le_bytes().to_vec();
    all.extend(body);
    sys::send_with(to, &all, fds)
}

/// One end of the socket, for reading.
pub struct Reader {
    socket: UnixStream,
    bytes: Vec<u8>,
    fds: Vec<OwnedFd>,
}

impl Reader {
    pub fn new(socket: UnixStream) -> Self {
        Self {
            socket,
            bytes: vec![],
            fds: vec![],
        }
    }

    /// The next message, or None when the other end has gone.
    fn next<T>(
        &mut self,
        read: impl Fn(u8, &[u8], &mut Vec<OwnedFd>) -> Result<T>,
    ) -> Result<Option<T>> {
        loop {
            if let Some(head) = self.bytes.first_chunk::<4>() {
                let n = u32::from_le_bytes(*head) as usize;
                if n == 0 || n > LONGEST {
                    return Err(bad("message has a wrong length"));
                }
                if self.bytes.len() >= 4 + n {
                    let m = read(self.bytes[4], &self.bytes[5..4 + n], &mut self.fds)?;
                    self.bytes.drain(..4 + n);
                    return Ok(Some(m));
                }
            }
            let mut b = [0; 4096];
            let n = sys::receive_with(&self.socket, &mut b, &mut self.fds)?;
            if self.fds.len() > 16 {
                return Err(bad("descriptors nobody asked for"));
            }
            if n == 0 {
                return if self.bytes.is_empty() {
                    Ok(None)
                } else {
                    Err(bad("cut off"))
                };
            }
            self.bytes.extend(&b[..n]);
        }
    }

    pub fn from_app(&mut self) -> Result<Option<FromApp>> {
        self.next(FromApp::read)
    }

    pub fn to_app(&mut self) -> Result<Option<ToApp>> {
        self.next(ToApp::read)
    }
}

/// Android's rule for package names. They end up in file names and window names here.
pub fn good_package(p: &str) -> bool {
    p.len() <= 200
        && p.contains('.')
        && p.split('.').all(|w| {
            w.starts_with(|c: char| c.is_ascii_alphabetic())
                && w.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn everything_arrives_as_it_was_sent() {
        let (a, b) = UnixStream::pair().unwrap();
        let mut b = Reader::new(b);
        let all = [
            ToApp::Size {
                width: 1440,
                height: 3120,
                scale: 3,
            },
            ToApp::Release { id: 7 },
            ToApp::Next,
            ToApp::Touch {
                what: Touch::Move,
                finger: 1,
                x: -4,
                y: 900,
                time: 5,
            },
            ToApp::TouchDone,
            ToApp::TouchCancel,
            ToApp::Back,
            ToApp::Freeze { frozen: true },
            ToApp::Close,
            ToApp::Text {
                text: "naïve 字".into(),
            },
            ToApp::Key {
                code: 67,
                down: true,
            },
        ];
        all.iter().for_each(|m| m.send(&a).unwrap());
        for m in &all {
            assert_eq!(b.to_app().unwrap().as_ref(), Some(m));
        }
        drop(a);
        assert!(b.to_app().unwrap().is_none());
    }

    #[test]
    fn buffers_bring_their_own_memory() {
        let (a, b) = UnixStream::pair().unwrap();
        for id in [1, 2] {
            let memory = sys::shared_memory("t", 100 * id as u64).unwrap().into();
            FromApp::Buffer {
                id,
                width: 5,
                height: 5,
                stride: 20,
                memory,
            }
            .send(&a)
            .unwrap();
        }
        let mut b = Reader::new(b);
        for want in [1, 2] {
            let Some(FromApp::Buffer { id, memory, .. }) = b.from_app().unwrap() else {
                panic!()
            };
            assert_eq!(id, want);
            assert_eq!(
                std::fs::File::from(memory).metadata().unwrap().len(),
                100 * want as u64
            );
        }
    }

    #[test]
    fn rubbish_ends_the_connection() {
        let cases: &[&[u8]] = &[
            &[0, 0, 0, 0],                      // nothing in it
            &[255, 255, 255, 255, 1],           // too long
            &[1, 0, 0, 0, 99],                  // unknown kind
            &[2, 0, 0, 0, 4, 1],                // field cut short
            &[3, 0, 0, 0, 5, 1, 1],             // something left over
            &[2, 0, 0, 0, 5, 2],                // neither yes nor no
            &[5, 0, 0, 0, 7, 2, 0, 0xff, 0xff], // not text
            &[
                17, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            ], // buffer without memory
            &[9, 0, 0, 0, 1],                   // cut off
        ];
        for c in cases {
            let (mut a, b) = UnixStream::pair().unwrap();
            a.write_all(c).unwrap();
            drop(a);
            assert!(Reader::new(b).from_app().is_err(), "{c:?}");
        }
    }

    #[test]
    fn package_names() {
        assert!(good_package("com.twitter.android") && good_package("org.fdroid.fdroid_2"));
        for bad in [
            "", "x", "../x.y", "a..b", "a.1b", "com.x y", "com.x\"", "com.é",
        ] {
            assert!(!good_package(bad), "{bad}");
        }
    }
}
