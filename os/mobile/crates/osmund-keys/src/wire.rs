//! The Wayland socket: messages out, events in, and the odd open file handed over. Only what the keyboard
//! needs of it.

use std::collections::VecDeque;
use std::io::{self, IoSlice, IoSliceMut};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::{env, mem::MaybeUninit};

use rustix::net::{
    recvmsg, sendmsg, RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, SendAncillaryBuffer,
    SendAncillaryMessage, SendFlags,
};

/// What a message carries
pub enum Arg<'a> {
    Uint(u32),
    Text(&'a str),
}

pub struct Wire {
    socket: UnixStream,
    unread: Vec<u8>,
    /// Open files that came along, in the order of the events that speak of them
    pub files: VecDeque<OwnedFd>,
}

/// One event: from which object, which event of it, and its body
pub struct Event {
    pub from: u32,
    pub code: u16,
    pub body: Vec<u8>,
}

impl Event {
    pub fn uint(&self, at: usize) -> u32 {
        self.body
            .get(at..at + 4)
            .map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    /// The text at `at`, and where the next thing begins
    pub fn text(&self, at: usize) -> (String, usize) {
        let len = self.uint(at) as usize;
        let raw = self
            .body
            .get(at + 4..(at + 4 + len).saturating_sub(1))
            .unwrap_or_default();
        (
            String::from_utf8_lossy(raw).into_owned(),
            at + 4 + len.div_ceil(4) * 4,
        )
    }
}

pub fn message(object: u32, code: u16, args: &[Arg]) -> Vec<u8> {
    let mut m = object.to_le_bytes().to_vec();
    m.extend([0; 4]);
    for a in args {
        match a {
            Arg::Uint(n) => m.extend(n.to_le_bytes()),
            Arg::Text(t) => {
                m.extend((t.len() as u32 + 1).to_le_bytes());
                m.extend(t.as_bytes());
                m.push(0);
                m.resize(m.len().next_multiple_of(4), 0);
            }
        }
    }
    let head = (m.len() as u32) << 16 | u32::from(code);
    m[4..8].copy_from_slice(&head.to_le_bytes());
    m
}

impl Wire {
    pub fn open() -> io::Result<Self> {
        let missing =
            |what: &str| io::Error::new(io::ErrorKind::NotFound, format!("{what} is not set"));
        let name = PathBuf::from(
            env::var_os("WAYLAND_DISPLAY").ok_or_else(|| missing("WAYLAND_DISPLAY"))?,
        );
        let dir = PathBuf::from(
            env::var_os("XDG_RUNTIME_DIR").ok_or_else(|| missing("XDG_RUNTIME_DIR"))?,
        );
        Ok(Self {
            socket: UnixStream::connect(dir.join(name))?,
            unread: Vec::new(),
            files: VecDeque::new(),
        })
    }

    pub fn fd(&self) -> BorrowedFd<'_> {
        self.socket.as_fd()
    }

    /// All of `bytes`, with `file` alongside
    pub fn send(&self, bytes: &[u8], file: Option<&OwnedFd>) -> io::Result<()> {
        let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
        let mut extra = SendAncillaryBuffer::new(&mut space);
        let fds = file.map(|f| [f.as_fd()]);
        if let Some(f) = &fds {
            extra.push(SendAncillaryMessage::ScmRights(f));
        }
        let mut sent = 0;
        while sent < bytes.len() {
            match sendmsg(
                &self.socket,
                &[IoSlice::new(&bytes[sent..])],
                &mut extra,
                SendFlags::NOSIGNAL,
            ) {
                Ok(n) => {
                    sent += n;
                    extra.clear();
                }
                Err(rustix::io::Errno::INTR) => {}
                Err(e) => return Err(e.into()),
            }
        }
        Ok(())
    }

    /// Waits for something and hands over the whole events so far
    pub fn read(&mut self) -> io::Result<Vec<Event>> {
        let mut buf = [0u8; 16384];
        let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(28))];
        let mut extra = RecvAncillaryBuffer::new(&mut space);
        let got = recvmsg(
            &self.socket,
            &mut [IoSliceMut::new(&mut buf)],
            &mut extra,
            RecvFlags::CMSG_CLOEXEC,
        )?;
        for m in extra.drain() {
            if let RecvAncillaryMessage::ScmRights(files) = m {
                self.files.extend(files);
            }
        }
        let n = got.bytes;
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "the compositor went away",
            ));
        }
        self.unread.extend(&buf[..n]);
        let mut out = Vec::new();
        let mut at = 0;
        while let Some(head) = self.unread.get(at..at + 8) {
            let word =
                |i: usize| u32::from_le_bytes([head[i], head[i + 1], head[i + 2], head[i + 3]]);
            let size = (word(4) >> 16) as usize;
            if size < 8 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "the compositor said something odd",
                ));
            }
            let Some(body) = self.unread.get(at + 8..at + size) else {
                break;
            };
            out.push(Event {
                from: word(0),
                code: word(4) as u16,
                body: body.to_vec(),
            });
            at += size;
        }
        self.unread.drain(..at);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_goes_and_comes() {
        let m = message(7, 2, &[Arg::Text("caf\u{e9}"), Arg::Uint(9)]);
        assert_eq!(m.len(), 8 + 4 + 8 + 4);
        assert_eq!(m[4..8], ((24u32) << 16 | 2).to_le_bytes());
        let e = Event {
            from: 7,
            code: 2,
            body: m[8..].to_vec(),
        };
        let (text, next) = e.text(0);
        assert_eq!((text.as_str(), e.uint(next)), ("caf\u{e9}", 9));
        assert_eq!(
            Event {
                from: 0,
                code: 0,
                body: vec![255; 4]
            }
            .text(0)
            .0,
            ""
        );
    }
}
