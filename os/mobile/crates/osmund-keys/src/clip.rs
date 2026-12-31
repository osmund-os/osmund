//! The clipboard, for the keyboard and for the shell's own boxes. It speaks ext-data-control or the older
//! wlr-data-control, whichever the compositor has; both have the same messages. Recent copies are kept in memory
//! only, for an hour, and never from a box that is private or a program that marks them as secret.
//!
//! The shell asks with `copy`, `paste` and `clips` (see `link::Op`) and hears `{"clips": [...]}` on each change.

use std::collections::VecDeque;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::time::{Duration, Instant};

use rustix::event::{poll, PollFd, PollFlags, Timespec};
use rustix::pipe::{pipe_with, PipeFlags};

use crate::wire::{message, Arg, Event, Wire};

pub const MANAGERS: [&str; 2] = [
    "ext_data_control_manager_v1",
    "zwlr_data_control_manager_v1",
];
const SECRET: &str = "x-kde-passwordManagerHint";
const KINDS: [&str; 5] = [
    "text/plain;charset=utf-8",
    "text/plain",
    "UTF8_STRING",
    "STRING",
    "TEXT",
];

/// How many are kept, how long, and how long one may be
const MOST: usize = 12;
const KEPT: Duration = Duration::from_secs(3600);
const LONGEST: usize = 100_000;
/// A program that doesn't hand its text over by then has nothing to say
const PATIENCE: Duration = Duration::from_secs(2);

struct Copy {
    text: String,
    at: Instant,
}

/// Something another program offers
#[derive(Default)]
struct Offer {
    id: u32,
    kinds: Vec<String>,
}

struct Coming {
    from: File,
    text: Vec<u8>,
    began: Instant,
    keep: bool,
}

pub struct Clip {
    manager: u32,
    device: u32,
    /// The next free number for an object of ours
    next: u32,
    offers: Vec<Offer>,
    /// What we put on the clipboard, and the object that hands it out
    ours: Option<(u32, String)>,
    /// What is on the clipboard now, if it is text
    now: String,
    recent: VecDeque<Copy>,
    coming: Option<Coming>,
    /// What is copied now is private
    pub private: bool,
    pub changed: bool,
}

impl Clip {
    /// `manager` is bound already; `next` and later numbers are for us
    pub fn new(wire: &Wire, manager: u32, seat: u32, next: u32) -> io::Result<Self> {
        wire.send(
            &message(manager, 1, &[Arg::Uint(next), Arg::Uint(seat)]),
            None,
        )?;
        Ok(Self {
            manager,
            device: next,
            next: next + 1,
            offers: Vec::new(),
            ours: None,
            now: String::new(),
            recent: VecDeque::new(),
            coming: None,
            private: false,
            changed: false,
        })
    }

    pub fn hear(&mut self, wire: &mut Wire, e: &Event) -> io::Result<()> {
        if e.from == self.device {
            match e.code {
                0 => self.offers.push(Offer {
                    id: e.uint(0),
                    kinds: Vec::new(),
                }),
                1 => self.chosen(wire, e.uint(0))?,
                // What is marked with the mouse is not a copy
                3 => self.drop_offer(wire, e.uint(0))?,
                _ => {}
            }
        } else if let Some(o) = self.offers.iter_mut().find(|o| o.id == e.from) {
            if e.code == 0 {
                o.kinds.push(e.text(0).0);
            }
        } else if self.ours.as_ref().is_some_and(|o| o.0 == e.from) && e.code == 1 {
            // Someone else copied something
            wire.send(&message(e.from, 1, &[]), None)?;
            self.ours = None;
        } else if e.code == 0 && e.from > self.device && e.from < self.next {
            let file = wire.files.pop_front();
            if let (Some(file), Some((id, text))) = (file, &self.ours) {
                if *id == e.from {
                    hand_over(file, text);
                }
            }
        }
        Ok(())
    }

    fn drop_offer(&mut self, wire: &Wire, id: u32) -> io::Result<()> {
        if let Some(i) = self.offers.iter().position(|o| o.id == id) {
            wire.send(&message(id, 1, &[]), None)?;
            self.offers.remove(i);
        }
        Ok(())
    }

    fn chosen(&mut self, wire: &Wire, id: u32) -> io::Result<()> {
        self.coming = None;
        if self.ours.is_none() {
            self.now.clear();
            self.changed = true;
        }
        let Some(i) = self.offers.iter().position(|o| o.id == id) else {
            return Ok(());
        };
        let offer = self.offers.remove(i);
        let kind = KINDS.iter().find(|k| offer.kinds.iter().any(|o| o == *k));
        if let (Some(kind), None) = (kind, &self.ours) {
            let (from, to) = pipe_with(PipeFlags::CLOEXEC | PipeFlags::NONBLOCK)?;
            wire.send(&message(id, 0, &[Arg::Text(kind)]), Some(&to))?;
            let keep = !self.private && !offer.kinds.iter().any(|k| k == SECRET);
            self.coming = Some(Coming {
                from: from.into(),
                text: Vec::new(),
                began: Instant::now(),
                keep,
            });
        }
        wire.send(&message(id, 1, &[]), None)
    }

    /// The pipe that a copy is coming through
    pub fn fd(&self) -> Option<BorrowedFd<'_>> {
        self.coming.as_ref().map(|c| c.from.as_fd())
    }

    pub fn read(&mut self) {
        let Some(c) = &mut self.coming else { return };
        let mut buf = [0u8; 16384];
        loop {
            match c.from.read(&mut buf) {
                Ok(0) => break,
                Ok(n) if c.text.len() + n > LONGEST => {
                    self.coming = None;
                    return;
                }
                Ok(n) => c.text.extend(&buf[..n]),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return,
                Err(_) => break,
            }
        }
        if let Some(c) = self.coming.take() {
            self.now = String::from_utf8_lossy(&c.text).into_owned();
            let text = self.now.clone();
            if c.keep {
                self.keep(text);
            }
            self.changed = true;
        }
    }

    fn keep(&mut self, text: String) {
        if text.trim().is_empty() {
            return;
        }
        self.recent.retain(|c| c.text != text);
        self.recent.push_front(Copy {
            text,
            at: Instant::now(),
        });
        self.recent.truncate(MOST);
        self.changed = true;
    }

    /// Puts text on the clipboard. With `secret` it isn't among the recent ones, here or in other programs
    pub fn copy(&mut self, wire: &Wire, text: String, secret: bool) -> io::Result<()> {
        let id = self.next;
        self.next += 1;
        let mut all = message(self.manager, 0, &[Arg::Uint(id)]);
        for kind in KINDS.iter().chain(secret.then_some(&SECRET)) {
            all.extend(message(id, 0, &[Arg::Text(kind)]));
        }
        all.extend(message(self.device, 0, &[Arg::Uint(id)]));
        if let Some((old, _)) = self.ours.take() {
            all.extend(message(old, 1, &[]));
        }
        wire.send(&all, None)?;
        self.coming = None;
        self.now.clone_from(&text);
        self.ours = Some((id, text.clone()));
        if !secret && !self.private {
            self.keep(text);
        }
        self.changed = true;
        Ok(())
    }

    pub fn forget(&mut self) {
        self.recent.clear();
        self.changed = true;
    }

    /// What is on the clipboard
    pub fn now(&self) -> &str {
        &self.now
    }

    pub fn recent(&self) -> impl Iterator<Item = &str> {
        self.recent.iter().map(|c| c.text.as_str())
    }

    /// Lets go of what is too old, and says how long until that has to be looked at again
    pub fn tidy(&mut self) -> Option<Duration> {
        if self
            .coming
            .as_ref()
            .is_some_and(|c| c.began.elapsed() > PATIENCE)
        {
            self.coming = None;
        }
        let before = self.recent.len();
        self.recent.retain(|c| c.at.elapsed() < KEPT);
        self.changed |= self.recent.len() != before;
        let oldest = self
            .recent
            .back()
            .map(|c| KEPT.saturating_sub(c.at.elapsed()));
        let coming = self
            .coming
            .as_ref()
            .map(|c| PATIENCE.saturating_sub(c.began.elapsed()));
        oldest.into_iter().chain(coming).min()
    }
}

/// On a thread of its own: a program that asks and then doesn't read must not hold up the keys
fn hand_over(file: OwnedFd, text: &str) {
    let text = text.as_bytes().to_vec();
    std::thread::spawn(move || {
        let _ = rustix::io::ioctl_fionbio(&file, true);
        let mut file = File::from(file);
        let mut at = 0;
        while at < text.len() {
            match file.write(&text[at..]) {
                Ok(n) => at += n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    let wait = Timespec {
                        tv_sec: 2,
                        tv_nsec: 0,
                    };
                    if !matches!(
                        poll(&mut [PollFd::new(&file, PollFlags::OUT)], Some(&wait)),
                        Ok(1)
                    ) {
                        return;
                    }
                }
                Err(_) => return,
            }
        }
    });
}
