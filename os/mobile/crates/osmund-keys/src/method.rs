//! The compositor's one input method, and a pretend keyboard beside it. The first hears what is typed into;
//! the second types. A program that never asks for text can be typed into just the same.

use std::collections::HashMap;
use std::io::{self, Error, ErrorKind};
use std::os::fd::BorrowedFd;
use std::time::Instant;

use rustix::fs::{memfd_create, MemfdFlags};

use crate::clip::{Clip, MANAGERS};
use crate::keymap::{Keymap, ALT, CTRL, SHIFT};
use crate::typist::{last_letter, Act, Field, Kind};
use crate::wire::{message, Arg, Event, Wire};

const DISPLAY: u32 = 1;
const REGISTRY: u32 = 2;
const LISTED: u32 = 3;
const SEAT: u32 = 4;
const METHODS: u32 = 5;
const BOARDS: u32 = 6;
const METHOD: u32 = 7;
const BOARD: u32 = 8;
const CLIPS: u32 = 9;
const CLIPS_NEXT: u32 = 10;

/// Text longer than this goes in whole
const LONG: usize = 60;
/// The most text in one message
const MOST: usize = 3000;

/// What the program in front said about its box
#[derive(Clone, Debug, Default)]
struct Told {
    on: bool,
    /// Text around the cursor, and where in it the cursor is
    around: Option<(String, usize)>,
    hint: u32,
    purpose: u32,
}

pub struct Method {
    wire: Wire,
    keymap: Keymap,
    names: HashMap<String, u32>,
    /// What is being said, until the compositor says that was all
    coming: Told,
    now: Told,
    /// How many times it was all, which every answer has to name
    serial: u32,
    /// How many times typing was asked for
    pub asked: u32,
    started: Instant,
    pub clip: Option<Clip>,
    /// The box turned out to hide its text
    pub hidden: bool,
    /// Another input method runs already
    pub refused: bool,
}

impl Method {
    pub fn open() -> io::Result<Self> {
        let mut m = Self {
            wire: Wire::open()?,
            keymap: Keymap::default(),
            names: HashMap::new(),
            coming: Told::default(),
            now: Told::default(),
            serial: 0,
            asked: 0,
            started: Instant::now(),
            clip: None,
            hidden: false,
            refused: false,
        };
        m.wire
            .send(&message(DISPLAY, 1, &[Arg::Uint(REGISTRY)]), None)?;
        m.wire
            .send(&message(DISPLAY, 0, &[Arg::Uint(LISTED)]), None)?;
        let mut all = false;
        while !all {
            for e in m.wire.read()? {
                all |= e.from == LISTED;
                m.hear(&e)?;
            }
        }
        for (name, id) in [
            ("wl_seat", SEAT),
            ("zwp_input_method_manager_v2", METHODS),
            ("zwp_virtual_keyboard_manager_v1", BOARDS),
        ] {
            let n = *m.names.get(name).ok_or_else(|| {
                Error::new(
                    ErrorKind::Unsupported,
                    format!("this compositor has no {name}"),
                )
            })?;
            m.wire.send(
                &message(
                    REGISTRY,
                    0,
                    &[Arg::Uint(n), Arg::Text(name), Arg::Uint(1), Arg::Uint(id)],
                ),
                None,
            )?;
        }
        m.wire.send(
            &message(METHODS, 0, &[Arg::Uint(SEAT), Arg::Uint(METHOD)]),
            None,
        )?;
        m.wire.send(
            &message(BOARDS, 0, &[Arg::Uint(SEAT), Arg::Uint(BOARD)]),
            None,
        )?;
        m.send_keymap()?;
        // Without it there is typing all the same
        if let Some((name, n)) = MANAGERS
            .iter()
            .find_map(|name| Some((*name, *m.names.get(*name)?)))
        {
            m.wire.send(
                &message(
                    REGISTRY,
                    0,
                    &[
                        Arg::Uint(n),
                        Arg::Text(name),
                        Arg::Uint(1),
                        Arg::Uint(CLIPS),
                    ],
                ),
                None,
            )?;
            m.clip = Some(Clip::new(&m.wire, CLIPS, SEAT, CLIPS_NEXT)?);
        }
        Ok(m)
    }

    pub fn fd(&self) -> BorrowedFd<'_> {
        self.wire.fd()
    }

    fn send_keymap(&self) -> io::Result<()> {
        let mut text = self.keymap.text().into_bytes();
        text.push(0);
        let file = memfd_create("osmund-keys", MemfdFlags::CLOEXEC)?;
        let mut at = 0;
        while at < text.len() {
            at += rustix::io::write(&file, &text[at..])?;
        }
        self.wire.send(
            &message(BOARD, 0, &[Arg::Uint(1), Arg::Uint(text.len() as u32)]),
            Some(&file),
        )
    }

    /// Reads what the compositor has to say. True if something about the box may have changed.
    pub fn read(&mut self) -> io::Result<bool> {
        let mut changed = false;
        for e in self.wire.read()? {
            changed |= self.hear(&e)?;
        }
        Ok(changed)
    }

    fn hear(&mut self, e: &Event) -> io::Result<bool> {
        match (e.from, e.code) {
            (DISPLAY, 0) => {
                return Err(Error::other(format!(
                    "the compositor refused: {}",
                    e.text(8).0
                )))
            }
            (REGISTRY, 0) => {
                self.names.entry(e.text(4).0).or_insert(e.uint(0));
            }
            (METHOD, 0) => {
                self.coming = Told {
                    on: true,
                    ..Told::default()
                };
                self.asked += 1;
            }
            (METHOD, 1) => self.coming = Told::default(),
            (METHOD, 2) => {
                let (text, next) = e.text(0);
                let mut at = (e.uint(next) as usize).min(text.len());
                while !text.is_char_boundary(at) {
                    at -= 1;
                }
                self.coming.around = Some((text, at));
            }
            (METHOD, 4) => (self.coming.hint, self.coming.purpose) = (e.uint(0), e.uint(4)),
            (METHOD, 5) => {
                self.serial = self.serial.wrapping_add(1);
                self.now = self.coming.clone();
                return Ok(true);
            }
            (METHOD, 6) => self.refused = true,
            (n, _) if n >= CLIPS_NEXT => {
                let private = self.now.on && (self.field().private || self.hidden);
                if let Some(mut c) = self.clip.take() {
                    c.private = private;
                    let heard = c.hear(&mut self.wire, e);
                    self.clip = Some(c);
                    heard?;
                }
            }
            _ => {}
        }
        Ok(false)
    }

    pub fn copy(&mut self, text: String, secret: bool) -> io::Result<()> {
        match &mut self.clip {
            Some(c) => c.copy(&self.wire, text, secret),
            None => Ok(()),
        }
    }

    pub fn on(&self) -> bool {
        self.now.on
    }

    pub fn field(&self) -> Field {
        let t = &self.now;
        let has = |bit: u32| t.hint & bit != 0;
        let kind = match t.purpose {
            2 | 3 => Kind::Number,
            4 => Kind::Phone,
            5 => Kind::Url,
            6 => Kind::Email,
            7 => Kind::Name,
            8 => Kind::Password,
            9 => Kind::Pin,
            10..=12 => Kind::Date,
            13 => Kind::Terminal,
            _ => Kind::Text,
        };
        Field {
            kind,
            enter: if kind == Kind::Url {
                "go".into()
            } else {
                String::new()
            },
            lines: has(0x200),
            // Hidden text or something secret, whatever kind it is. Without a program that asks, nobody knows
            private: has(0x40) || has(0x80) || matches!(kind, Kind::Password | Kind::Pin) || !t.on,
            small: has(0x8),
            exact: false,
            known: t.around.is_some(),
        }
    }

    pub fn around(&self) -> Option<(&str, &str)> {
        self.now
            .around
            .as_ref()
            .map(|(text, at)| text.split_at(*at))
    }

    pub fn act(&mut self, a: &Act) -> io::Result<()> {
        match a {
            // As keys, the way a real keyboard does it. Programs take in keys and an input method's text apart from
            // each other, so mixing them turns letters round when a program is busy; foot drops text that crosses
            // its own news of the cursor; and Firefox takes letters away from where its cursor was a moment ago.
            // Only long text, from the clipboard, goes in whole
            Act::Edit { erase, text } => {
                let mut left = erase.as_str();
                while !left.is_empty() {
                    left = &left[..left.len() - last_letter(left)];
                    self.tap(14, 0)?;
                }
                if self.now.on && text.chars().count() > LONG {
                    return self.whole(text);
                }
                for c in text.chars() {
                    self.letter(c, 0)?;
                }
                Ok(())
            }
            Act::Press {
                key,
                ctrl,
                alt,
                shift,
                times,
            } => {
                let with = if *ctrl { CTRL } else { 0 }
                    | if *alt { ALT } else { 0 }
                    | if *shift { SHIFT } else { 0 };
                for _ in 0..*times {
                    match (Keymap::named(key), key.chars().next()) {
                        (Some(code), _) => self.tap(code, with)?,
                        (None, Some(c)) => self.letter(c, with)?,
                        _ => {}
                    }
                }
                Ok(())
            }
        }
    }

    fn whole(&self, text: &str) -> io::Result<()> {
        let mut rest = text;
        while !rest.is_empty() {
            let mut cut = rest.len().min(MOST);
            while !rest.is_char_boundary(cut) {
                cut -= 1;
            }
            let mut all = message(METHOD, 0, &[Arg::Text(&rest[..cut])]);
            all.extend(message(METHOD, 3, &[Arg::Uint(self.serial)]));
            self.wire.send(&all, None)?;
            rest = &rest[cut..];
        }
        Ok(())
    }

    fn letter(&mut self, c: char, with: u32) -> io::Result<()> {
        if let Some(code) = match c {
            '\n' => Some(28),
            '\t' => Some(15),
            _ => None,
        } {
            return self.tap(code, with);
        }
        let (code, shift, new) = self.keymap.key(c);
        if new {
            self.send_keymap()?;
        }
        self.tap(code, with | if shift { SHIFT } else { 0 })
    }

    /// A key down and up, with the held keys that go with it
    fn tap(&self, code: u32, with: u32) -> io::Result<()> {
        let at = self.started.elapsed().as_millis() as u32;
        let held = |m: u32| {
            message(
                BOARD,
                2,
                &[Arg::Uint(m), Arg::Uint(0), Arg::Uint(0), Arg::Uint(0)],
            )
        };
        let key = |down: u32| message(BOARD, 1, &[Arg::Uint(at), Arg::Uint(code), Arg::Uint(down)]);
        let mut all = Vec::new();
        if with != 0 {
            all.extend(held(with));
        }
        all.extend(key(1));
        all.extend(key(0));
        if with != 0 {
            all.extend(held(0));
        }
        self.wire.send(&all, None)
    }
}
