//! Android's settings ("system properties"), as its C library reads them: one file that every program maps,
//! holding a tree of names. On a phone Android's init keeps it. Here we do.
//!
//! The layout is the C library's own (bionic, libc/system_properties), in its oldest and simplest form: a
//! single file at /dev/__properties__ instead of a directory.
//!
//! First written for `osmund-fingerprint`. That crate should use this one when both are on main.
use crate::{doing, Result};

use std::fs::{self, File};
use std::io::{Read, Write};
use std::os::unix::fs::{FileExt, OpenOptionsExt};
use std::os::unix::net::UnixStream;
use std::path::Path;

const SIZE: usize = 256 * 1024;
const HEAD: usize = 128;
const NODE: usize = 20; // name length, value, left, right, children; then the name
const VALUE: usize = 92; // after a serial number, and before the full name
const MAGIC: u32 = 0x504f_5250;
const VERSION: u32 = 0xfc6e_d0ab;
// Where a node keeps its links
const PROP: usize = 4;
const LEFT: usize = 8;
const RIGHT: usize = 12;
const CHILDREN: usize = 16;

/// All offsets are from the end of the head, as in the file.
pub struct Props {
    data: Vec<u8>,
    used: usize,
    file: Option<File>,
}

impl Default for Props {
    fn default() -> Props {
        // The root node, then room the C library keeps for a value being changed
        Props {
            data: vec![0; SIZE - HEAD],
            used: NODE + VALUE,
            file: None,
        }
    }
}

impl Props {
    fn word(&self, at: usize) -> u32 {
        u32::from_le_bytes([
            self.data[at],
            self.data[at + 1],
            self.data[at + 2],
            self.data[at + 3],
        ])
    }

    /// Changes our copy, and the file once there is one.
    fn write(&mut self, at: usize, bytes: &[u8]) -> Result<()> {
        self.data[at..at + bytes.len()].copy_from_slice(bytes);
        if let Some(f) = &self.file {
            doing("settings", f.write_all_at(bytes, (HEAD + at) as u64))?;
        }
        Ok(())
    }

    fn add(&mut self, bytes: &[u8]) -> Result<usize> {
        let at = self.used;
        let size = bytes.len().next_multiple_of(4);
        if at + size > self.data.len() {
            return Err("too many Android settings".into());
        }
        self.write(at, bytes)?;
        self.used += size;
        if let Some(f) = &self.file {
            doing(
                "settings",
                f.write_all_at(&(self.used as u32).to_le_bytes(), 0),
            )?;
        }
        Ok(at)
    }

    /// The node for one part of a name, below `parent`. Names are in order of length first.
    fn node(&mut self, parent: usize, part: &str) -> Result<usize> {
        let mut link = parent + CHILDREN;
        loop {
            let at = self.word(link) as usize;
            if at == 0 {
                let mut node = vec![0; NODE];
                node[..4].copy_from_slice(&(part.len() as u32).to_le_bytes());
                node.extend_from_slice(part.as_bytes());
                node.push(0);
                // Written whole before anything points at it: programs are reading meanwhile
                let new = self.add(&node)?;
                self.write(link, &(new as u32).to_le_bytes())?;
                return Ok(new);
            }
            let length = self.word(at) as usize;
            let name = &self.data[at + NODE..at + NODE + length];
            link = match part
                .len()
                .cmp(&length)
                .then_with(|| part.as_bytes().cmp(name))
            {
                std::cmp::Ordering::Less => at + LEFT,
                std::cmp::Ordering::Greater => at + RIGHT,
                std::cmp::Ordering::Equal => return Ok(at),
            };
        }
    }

    pub fn set(&mut self, name: &str, value: &str) -> Result<()> {
        if name.is_empty()
            || name.split('.').any(str::is_empty)
            || name.contains('\0')
            || value.contains('\0')
        {
            return Err(format!("a strange setting: {name:?}"));
        }
        if value.len() >= VALUE {
            return Ok(()); // Longer ones have another form. None that matters here is that long
        }
        let mut at = 0;
        for part in name.split('.') {
            at = self.node(at, part)?;
        }
        let mut text = [0; VALUE];
        text[..value.len()].copy_from_slice(value.as_bytes());
        let info = self.word(at + PROP) as usize;
        let serial = |count: u32| ((value.len() as u32) << 24 | (count & 0xff_fffe)).to_le_bytes();
        if info == 0 {
            let mut new = Vec::from(serial(0));
            new.extend_from_slice(&text);
            new.extend_from_slice(name.as_bytes());
            new.push(0);
            let new = self.add(&new)?;
            return self.write(at + PROP, &(new as u32).to_le_bytes());
        }
        let count = self.word(info);
        self.write(info + 4, &text)?;
        self.write(info, &serial(count + 2))
    }

    pub fn set_all(&mut self, build_prop: &str) -> Result<()> {
        for line in build_prop.lines().filter(|l| !l.starts_with('#')) {
            if let Some((name, value)) = line.split_once('=') {
                self.set(name.trim(), value)?;
            }
        }
        Ok(())
    }

    /// Makes the file. From now on `set` changes it too.
    pub fn publish(&mut self, path: &Path) -> Result<()> {
        let f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o444)
            .open(path);
        let f = doing(path.display(), f)?;
        let mut all = vec![0; HEAD];
        for (i, v) in [self.used as u32, 0, MAGIC, VERSION].iter().enumerate() {
            all[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
        }
        all.extend_from_slice(&self.data);
        doing(path.display(), f.write_all_at(&all, 0))?;
        self.file = Some(f);
        Ok(())
    }
}

/// One request to change a setting, as Android's C library sends it. Returns what was asked.
pub fn serve(mut s: UnixStream) -> Result<(String, String)> {
    const SET: u32 = 0x0002_0001;
    fn number(s: &mut UnixStream) -> Result<u32> {
        let mut b = [0; 4];
        doing("a setting", s.read_exact(&mut b))?;
        Ok(u32::from_le_bytes(b))
    }
    fn text(s: &mut UnixStream) -> Result<String> {
        let n = number(s)?;
        if n > 4096 {
            return Err("a setting too long".into());
        }
        let mut b = vec![0; n as usize];
        doing("a setting", s.read_exact(&mut b))?;
        Ok(String::from_utf8_lossy(&b).into_owned())
    }
    doing(
        "a setting",
        s.set_read_timeout(Some(std::time::Duration::from_secs(2))),
    )?;
    if number(&mut s)? != SET {
        return Err("an unknown request about settings".into());
    }
    let asked = (text(&mut s)?, text(&mut s)?);
    doing("a setting", s.write_all(&0u32.to_le_bytes()))?;
    Ok(asked)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Looks a value up the way Android's C library does.
    fn get(p: &Props, name: &str) -> Option<String> {
        let mut at = 0;
        for part in name.split('.') {
            at = p.word(at + CHILDREN) as usize;
            loop {
                if at == 0 {
                    return None;
                }
                let n = p.word(at) as usize;
                let here = &p.data[at + NODE..at + NODE + n];
                at = match part.len().cmp(&n).then_with(|| part.as_bytes().cmp(here)) {
                    std::cmp::Ordering::Less => p.word(at + LEFT) as usize,
                    std::cmp::Ordering::Greater => p.word(at + RIGHT) as usize,
                    std::cmp::Ordering::Equal => break,
                };
            }
        }
        let info = p.word(at + PROP) as usize;
        let n = (p.word(info) >> 24) as usize;
        (info != 0).then(|| String::from_utf8(p.data[info + 4..info + 4 + n].to_vec()).unwrap())
    }

    #[test]
    fn settings_can_be_found_and_changed() {
        let mut p = Props::default();
        p.set_all("# note\nro.hardware=raven\nro.a=1\nro.hardware.x=2\n")
            .unwrap();
        p.set("ro.a", "longer").unwrap();
        assert_eq!(get(&p, "ro.hardware").as_deref(), Some("raven"));
        assert_eq!(get(&p, "ro.hardware.x").as_deref(), Some("2"));
        assert_eq!(get(&p, "ro.a").as_deref(), Some("longer"));
        assert_eq!(get(&p, "ro"), None);
        assert!(p.set("a..b", "x").is_err());
    }
}
