//! A sound card's controls and streams, straight from the kernel.

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

use nix::libc::O_NONBLOCK;

use crate::notify;
use crate::sys::{self, Block, Plain, ID};

pub fn wrong(what: impl Into<String>) -> io::Error {
    io::Error::other(what.into())
}

/// The controls of a card, by name. An enumerated control counts as the number of its item.
pub trait Mixer {
    fn names(&self) -> io::Result<Vec<String>>;
    fn get(&self, name: &str) -> io::Result<Vec<i64>>;
    /// Sets every channel to `value`.
    fn set(&self, name: &str, value: i64) -> io::Result<()>;
    fn max(&self, name: &str) -> io::Result<i64>;
    fn items(&self, name: &str) -> io::Result<Vec<String>>;
    fn bytes(&self, name: &str) -> io::Result<Vec<u8>>;
    fn set_bytes(&self, name: &str, value: &[u8]) -> io::Result<()>;

    fn item(&self, name: &str) -> io::Result<String> {
        let at = self.get(name)?.first().copied().unwrap_or(-1);
        let at = usize::try_from(at).map_err(|_| wrong(format!("{name} has no value")))?;
        let mut items = self.items(name)?;
        if at < items.len() {
            Ok(items.swap_remove(at))
        } else {
            Err(wrong(format!("{name} has no such item")))
        }
    }
    fn set_item(&self, name: &str, item: &str) -> io::Result<()> {
        let at = self.items(name)?.iter().position(|i| i == item);
        let at = at.ok_or_else(|| wrong(format!("{name} has no {item}")))?;
        self.set(name, at as i64)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Switch,
    Number,
    Item,
    Bytes,
}

/// The name of the sound processor's card driver
const DRIVER: &str = "aoc-snd-card";

pub fn find_card(root: &Path) -> Option<u32> {
    let cards = fs::read_to_string(root.join("proc/asound/cards")).ok()?;
    cards.lines().find_map(|line| {
        let (head, rest) = line.split_once("]: ")?;
        rest.starts_with(&format!("{DRIVER} - "))
            .then(|| head.split_whitespace().next()?.parse().ok())?
    })
}

pub struct Card {
    number: u32,
    control: File,
    ids: Mutex<HashMap<String, [u8; ID]>>,
}

fn number(raw: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([raw[at], raw[at + 1], raw[at + 2], raw[at + 3]])
}

impl Card {
    pub fn open(number: u32) -> io::Result<Self> {
        let control = OpenOptions::new()
            .read(true)
            .write(true)
            .open(format!("/dev/snd/controlC{number}"))?;
        Ok(Self {
            number,
            control,
            ids: Mutex::default(),
        })
    }

    fn load(&self) -> io::Result<HashMap<String, [u8; ID]>> {
        let mut found = HashMap::new();
        let mut raw = vec![0; ID * 256];
        let mut offset = 0;
        loop {
            let (used, count) = sys::list(&self.control, offset, &mut raw)?;
            for id in raw[..used * ID].as_chunks::<ID>().0 {
                let name = &id[16..60];
                let end = name.iter().position(|b| *b == 0).unwrap_or(name.len());
                let name = String::from_utf8_lossy(&name[..end]).into_owned();
                found.entry(name).or_insert(*id);
            }
            offset += used as u32;
            if used == 0 || offset as usize >= count {
                return Ok(found);
            }
        }
    }

    fn id(&self, name: &str) -> io::Result<[u8; ID]> {
        let mut ids = self
            .ids
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(id) = ids.get(name) {
            return Ok(*id);
        }
        // The amplifiers' firmware adds controls while it loads
        *ids = self.load()?;
        ids.get(name)
            .copied()
            .ok_or_else(|| wrong(format!("the card has no {name}")))
    }

    fn info(&self, name: &str, item: u32) -> io::Result<Vec<u8>> {
        let mut raw = vec![0; Block::Info.size()];
        raw[..ID].copy_from_slice(&self.id(name)?);
        raw[84..88].copy_from_slice(&item.to_le_bytes());
        sys::block(&self.control, Block::Info, &mut raw)?;
        Ok(raw)
    }

    fn kind(&self, name: &str) -> io::Result<(Kind, usize)> {
        let raw = self.info(name, 0)?;
        let kind = match number(&raw, 64) {
            1 => Kind::Switch,
            2 => Kind::Number,
            3 => Kind::Item,
            4 => Kind::Bytes,
            _ => return Err(wrong(format!("{name} is of an unknown kind"))),
        };
        let count = number(&raw, 72) as usize;
        let room = match kind {
            Kind::Bytes => 512,
            _ => 128,
        };
        if count > room {
            return Err(wrong(format!("{name} is too long")));
        }
        Ok((kind, count))
    }

    fn read(&self, name: &str) -> io::Result<Vec<u8>> {
        let mut raw = vec![0; Block::Read.size()];
        raw[..ID].copy_from_slice(&self.id(name)?);
        sys::block(&self.control, Block::Read, &mut raw)?;
        Ok(raw)
    }
}

/// Where a control's values start
const VALUES: usize = 72;

impl Mixer for Card {
    fn names(&self) -> io::Result<Vec<String>> {
        Ok(self.load()?.into_keys().collect())
    }

    fn get(&self, name: &str) -> io::Result<Vec<i64>> {
        let (kind, count) = self.kind(name)?;
        let raw = self.read(name)?;
        let each = |i: usize| match kind {
            Kind::Item => i64::from(number(&raw, VALUES + 4 * i)),
            Kind::Bytes => i64::from(raw[VALUES + i]),
            _ => {
                let mut b = [0; 8];
                b.copy_from_slice(&raw[VALUES + 8 * i..VALUES + 8 * i + 8]);
                i64::from_le_bytes(b)
            }
        };
        Ok((0..count).map(each).collect())
    }

    fn set(&self, name: &str, value: i64) -> io::Result<()> {
        let (kind, count) = self.kind(name)?;
        let mut raw = vec![0; Block::Write.size()];
        raw[..ID].copy_from_slice(&self.id(name)?);
        for i in 0..count {
            match kind {
                Kind::Item => {
                    let item = u32::try_from(value).map_err(|_| wrong("not an item"))?;
                    raw[VALUES + 4 * i..VALUES + 4 * i + 4].copy_from_slice(&item.to_le_bytes());
                }
                Kind::Bytes => return Err(wrong(format!("{name} takes bytes"))),
                _ => raw[VALUES + 8 * i..VALUES + 8 * i + 8].copy_from_slice(&value.to_le_bytes()),
            }
        }
        sys::block(&self.control, Block::Write, &mut raw)
    }

    fn max(&self, name: &str) -> io::Result<i64> {
        let raw = self.info(name, 0)?;
        let mut b = [0; 8];
        b.copy_from_slice(&raw[88..96]);
        Ok(i64::from_le_bytes(b))
    }

    fn items(&self, name: &str) -> io::Result<Vec<String>> {
        let first = self.info(name, 0)?;
        if number(&first, 64) != 3 {
            return Err(wrong(format!("{name} has no items")));
        }
        let count = number(&first, 80);
        (0..count.min(256))
            .map(|i| {
                let raw = self.info(name, i)?;
                let text = &raw[88..152];
                let end = text.iter().position(|b| *b == 0).unwrap_or(text.len());
                Ok(String::from_utf8_lossy(&text[..end]).into_owned())
            })
            .collect()
    }

    fn bytes(&self, name: &str) -> io::Result<Vec<u8>> {
        let (kind, count) = self.kind(name)?;
        if kind != Kind::Bytes {
            return Err(wrong(format!("{name} has no bytes")));
        }
        Ok(self.read(name)?[VALUES..VALUES + count].to_vec())
    }

    fn set_bytes(&self, name: &str, value: &[u8]) -> io::Result<()> {
        if self.kind(name)? != (Kind::Bytes, value.len()) {
            return Err(wrong(format!("{name} is not {} bytes", value.len())));
        }
        let mut raw = vec![0; Block::Write.size()];
        raw[..ID].copy_from_slice(&self.id(name)?);
        raw[VALUES..VALUES + value.len()].copy_from_slice(value);
        sys::block(&self.control, Block::Write, &mut raw)
    }
}

/// A stream that runs until it is dropped. No sound passes through us: the sound processor and the modem
/// exchange it directly while the stream is open.
pub struct Stream(File);

/// How a stream's 16-bit sound is laid out.
#[derive(Clone, Copy)]
pub struct Shape {
    pub channels: u32,
    pub rate: u32,
}

/// Four periods of 20 ms, as the kernel's parameter block.
fn params(shape: Shape) -> Vec<u8> {
    const MASKS: usize = 4;
    const RANGES: usize = 4 + 8 * 32;
    let mut raw = vec![0; Block::HwParams.size()];
    raw[0] = 1; // no resampling
    for (mask, bit) in [(0, 3), (1, 2), (2, 0)] {
        // interleaved, S16_LE, plain
        raw[MASKS + 32 * mask + bit / 8] = 1 << (bit % 8);
    }
    let period = shape.rate / 50;
    let fixed = [
        (2, shape.channels),
        (3, shape.rate),
        (5, period),
        (7, 4),
        (9, period * 4),
    ];
    for range in 0..12 {
        let at = RANGES + 12 * range;
        let fixed = fixed.iter().find(|f| f.0 == range).map(|f| f.1);
        let (low, high, whole): (u32, u32, u32) = match fixed {
            Some(v) => (v, v, 4),
            None => (0, u32::MAX, 0),
        };
        raw[at..at + 4].copy_from_slice(&low.to_le_bytes());
        raw[at + 4..at + 8].copy_from_slice(&high.to_le_bytes());
        raw[at + 8..at + 12].copy_from_slice(&whole.to_le_bytes());
    }
    let asked = RANGES + 12 * 12 + 12 * 9;
    raw[asked..asked + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    raw
}

impl Stream {
    /// Opened and ready, but not running yet.
    pub fn open(card: &Card, device: u32, record: bool, shape: Shape) -> io::Result<Self> {
        let way = if record { 'c' } else { 'p' };
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(O_NONBLOCK)
            .open(format!("/dev/snd/pcmC{}D{device}{way}", card.number))?;
        sys::block(&file, Block::HwParams, &mut params(shape))?;
        let stream = Self(file);
        sys::plain(&stream.0, Plain::Prepare)?;
        Ok(stream)
    }

    pub fn start(card: &Card, device: u32, record: bool, shape: Shape) -> io::Result<Self> {
        let stream = Self::open(card, device, record, shape)?;
        sys::plain(&stream.0, Plain::Start)?;
        Ok(stream)
    }

    /// Plays all of this. The first of it starts the stream.
    pub fn play(&mut self, sound: &[u8]) -> io::Result<()> {
        let (mut left, mut gaps) = (sound, 0);
        while !left.is_empty() {
            match self.0.write(left) {
                Ok(n) => left = &left[n..],
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    if !notify::writable(&self.0, Duration::from_secs(2)) {
                        return Err(wrong("the sound card stands still"));
                    }
                }
                // We were too late with the next bit: a short gap, and on it goes
                Err(e) if e.kind() == io::ErrorKind::BrokenPipe && gaps < 50 => {
                    gaps += 1;
                    sys::plain(&self.0, Plain::Prepare)?;
                }
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }
}

impl Stream {
    /// Reads what was recorded, or nothing when none came within `wait`.
    pub fn read(&mut self, into: &mut [u8], wait: Duration) -> io::Result<usize> {
        if notify::readable(&self.0, wait) {
            match self.0.read(into) {
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => Ok(0),
                // We were too late to fetch it all: a short gap, and on it goes
                Err(e) if e.kind() == io::ErrorKind::BrokenPipe => {
                    sys::plain(&self.0, Plain::Prepare)?;
                    sys::plain(&self.0, Plain::Start)?;
                    Ok(0)
                }
                other => other,
            }
        } else {
            Ok(0)
        }
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        let _ = sys::plain(&self.0, Plain::Drop);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_card_is_found_by_its_driver() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("proc/asound")).unwrap();
        assert_eq!(find_card(dir.path()), None);
        let cards = " 0 [Dummy          ]: Dummy - Dummy\n                      Dummy 1\n 1 [googleravenaoc ]: aoc-snd-card - google,raven-aoc-snd-card\n";
        fs::write(dir.path().join("proc/asound/cards"), cards).unwrap();
        assert_eq!(find_card(dir.path()), Some(1));
    }
}
