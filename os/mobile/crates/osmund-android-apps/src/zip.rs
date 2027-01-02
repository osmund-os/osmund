//! Zip files, as far as Android packages use them.

use crate::bytes::{place, slice, u16, u32};
use crate::{bad, Result};
use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::os::unix::fs::FileExt;

const MOST_FILES: usize = 65_000;
const LONGEST_LIST: usize = 32 << 20;

#[derive(Debug, Clone, Copy)]
pub struct Entry {
    at: u64,
    packed: u64,
    pub size: u64,
    deflated: bool,
}

pub struct Zip {
    file: File,
    pub size: u64,
    /// Where the list of files starts. Signatures sit just before it.
    pub list_at: u64,
    pub entries: HashMap<String, Entry>,
}

pub fn read_at(f: &File, at: u64, n: usize) -> Result<Vec<u8>> {
    let mut b = vec![0; n];
    f.read_exact_at(&mut b, at)
        .map_err(|_| bad("This file is damaged."))?;
    Ok(b)
}

impl Zip {
    pub fn open(file: File) -> Result<Self> {
        let size = file.metadata().map_err(|e| bad(&e.to_string()))?.len();
        let tail = size.min(22 + 65_535) as usize;
        let end = read_at(&file, size - tail as u64, tail)?;
        // The end mark whose comment reaches exactly to the end of the file
        let at = (0..end.len().saturating_sub(21))
            .rev()
            .find(|i| {
                end[*i..].starts_with(b"PK\x05\x06")
                    && u16(&end, i + 20).is_ok_and(|n| i + 22 + n as usize == end.len())
            })
            .ok_or_else(|| bad("This is not an Android app."))?;
        let (count, list, list_at) = (
            u16(&end, at + 10)? as usize,
            place(&end, at + 12)?,
            u32(&end, at + 16)? as u64,
        );
        if count > MOST_FILES || list > LONGEST_LIST || list_at + list as u64 > size {
            return Err(bad("This file is damaged."));
        }
        let all = read_at(&file, list_at, list)?;
        let (mut entries, mut at) = (HashMap::with_capacity(count), 0);
        for _ in 0..count {
            let h = slice(&all, at, 46)?;
            if !h.starts_with(b"PK\x01\x02") {
                return Err(bad("This file is damaged."));
            }
            let (flags, how) = (u16(h, 8)?, u16(h, 10)?);
            let n = u16(h, 28)? as usize;
            let name = String::from_utf8_lossy(slice(&all, at + 46, n)?).into_owned();
            let e = Entry {
                at: u32(h, 42)? as u64,
                packed: u32(h, 20)? as u64,
                size: u32(h, 24)? as u64,
                deflated: how == 8,
            };
            if flags & 1 != 0 || !(how == 0 || how == 8) || e.at + e.packed > list_at {
                return Err(bad("This file is packed in a way Android apps are not."));
            }
            // Two files of one name: different readers would see different apps
            if entries.insert(name, e).is_some() {
                return Err(bad("This file holds the same name twice, which can hide something. It was not opened."));
            }
            at += 46 + n + u16(h, 30)? as usize + u16(h, 32)? as usize;
        }
        Ok(Self {
            file,
            size,
            list_at,
            entries,
        })
    }

    pub fn has(&self, name: &str) -> bool {
        self.entries.contains_key(name)
    }

    /// Where the bytes of a file are, once its own header is past.
    fn start(&self, e: &Entry) -> Result<u64> {
        let h = read_at(&self.file, e.at, 30)?;
        if !h.starts_with(b"PK\x03\x04") {
            return Err(bad("This file is damaged."));
        }
        let at = e.at + 30 + u16(&h, 26)? as u64 + u16(&h, 28)? as u64;
        if at + e.packed > self.list_at {
            return Err(bad("This file is damaged."));
        }
        Ok(at)
    }

    /// One file, unpacked, if it is no larger than `most`. It may not unpack to more than it says.
    pub fn get(&self, name: &str, most: u64) -> Result<Vec<u8>> {
        let mut out = vec![];
        self.copy(name, most, &mut out)?;
        Ok(out)
    }

    pub fn copy(&self, name: &str, most: u64, to: &mut dyn std::io::Write) -> Result<()> {
        let e = self
            .entries
            .get(name)
            .ok_or_else(|| bad("Something is missing in this file."))?;
        if e.size > most {
            return Err(bad("Something in this file is far too large."));
        }
        let from = Part {
            file: &self.file,
            at: self.start(e)?,
            left: e.packed,
        };
        let mut from: Box<dyn Read> = if e.deflated {
            Box::new(flate2::read::DeflateDecoder::new(from))
        } else {
            Box::new(from)
        };
        let n = std::io::copy(&mut from.by_ref().take(e.size + 1), to)
            .map_err(|_| bad("This file is damaged."))?;
        if n != e.size {
            return Err(bad("This file is damaged."));
        }
        Ok(())
    }

    pub fn raw(&self, at: u64, n: usize) -> Result<Vec<u8>> {
        read_at(&self.file, at, n)
    }
}

struct Part<'a> {
    file: &'a File,
    at: u64,
    left: u64,
}

impl Read for Part<'_> {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        let n = b.len().min(self.left as usize);
        let n = self.file.read_at(&mut b[..n], self.at)?;
        (self.at, self.left) = (self.at + n as u64, self.left - n as u64);
        Ok(n)
    }
}
