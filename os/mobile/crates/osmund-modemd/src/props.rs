//! Android's system properties for Google's two boot programs.
//!
//! Their C library reads properties from one mapped file and changes them through a socket. We write the
//! file and answer the socket, so nothing has to be loaded into those programs. The file is a header, a
//! tree of name parts (each level is a binary tree ordered by length and then bytes), and one record per
//! property. All offsets count from the end of the header.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{FileExt, OpenOptionsExt};
use std::os::unix::net::UnixStream;
use std::path::Path;

const HEADER: usize = 128;
const SIZE: usize = 128 * 1024;
const MAGIC: u32 = 0x504f_5250;
const VERSION: u32 = 0xfc6e_d0ab;
/// Longest value with its closing zero
const VALUE: usize = 92;
/// name length, property, left, right, children
const NODE: usize = 20;
const PROP: usize = 4;
const LEFT: usize = 8;
const RIGHT: usize = 12;
const CHILDREN: usize = 16;
/// A copy of a value lives here while the record itself changes
const SPARE: usize = NODE;

pub struct Area {
    file: File,
    bytes: Vec<u8>,
    used: usize,
}

fn bad(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, what)
}

impl Area {
    pub fn create(path: &Path) -> io::Result<Self> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o644)
            .open(path)?;
        let mut area = Self {
            file,
            bytes: vec![0; SIZE],
            used: NODE + VALUE,
        };
        area.bytes[8..12].copy_from_slice(&MAGIC.to_le_bytes());
        area.bytes[12..16].copy_from_slice(&VERSION.to_le_bytes());
        area.bytes[0..4].copy_from_slice(&u32::try_from(area.used).unwrap_or(0).to_le_bytes());
        area.file.write_all_at(&area.bytes, 0)?;
        Ok(area)
    }

    fn word(&self, at: usize) -> usize {
        let b = &self.bytes[HEADER + at..HEADER + at + 4];
        u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize
    }

    fn put(&mut self, at: usize, data: &[u8]) -> io::Result<()> {
        self.bytes[HEADER + at..HEADER + at + data.len()].copy_from_slice(data);
        self.file.write_all_at(data, (HEADER + at) as u64)
    }

    fn put_word(&mut self, at: usize, value: usize) -> io::Result<()> {
        let value = u32::try_from(value).map_err(|_| bad("offset"))?;
        self.put(at, &value.to_le_bytes())
    }

    fn take(&mut self, size: usize) -> io::Result<usize> {
        let at = self.used;
        let next = at + size.div_ceil(4) * 4;
        if HEADER + next > SIZE {
            return Err(bad("too many properties"));
        }
        self.used = next;
        let used = u32::try_from(next).map_err(|_| bad("offset"))?;
        self.bytes[0..4].copy_from_slice(&used.to_le_bytes());
        self.file.write_all_at(&used.to_le_bytes(), 0)?;
        Ok(at)
    }

    fn node_name(&self, node: usize) -> &[u8] {
        let from = HEADER + node + NODE;
        &self.bytes[from..from + self.word(node)]
    }

    /// The node for one name part below `parent`, made if it isn't there.
    fn child(&mut self, parent: usize, part: &[u8], make: bool) -> io::Result<Option<usize>> {
        let mut link = parent + CHILDREN;
        loop {
            let node = self.word(link);
            if node == 0 {
                if !make {
                    return Ok(None);
                }
                let node = self.take(NODE + part.len() + 1)?;
                self.put(node + NODE, part)?;
                self.put_word(node, part.len())?;
                self.put_word(link, node)?; // seen only once it is whole
                return Ok(Some(node));
            }
            let name = self.node_name(node);
            link = match part.len().cmp(&name.len()).then_with(|| part.cmp(name)) {
                std::cmp::Ordering::Less => node + LEFT,
                std::cmp::Ordering::Greater => node + RIGHT,
                std::cmp::Ordering::Equal => return Ok(Some(node)),
            };
        }
    }

    fn find(&mut self, name: &str, make: bool) -> io::Result<Option<usize>> {
        let mut node = 0;
        for part in name.split('.') {
            if part.is_empty() {
                return Err(bad("property name"));
            }
            match self.child(node, part.as_bytes(), make)? {
                Some(n) => node = n,
                None => return Ok(None),
            }
        }
        Ok(Some(node))
    }

    pub fn get(&mut self, name: &str) -> Option<String> {
        let node = self.find(name, false).ok()??;
        let record = self.word(node + PROP);
        if record == 0 {
            return None;
        }
        let length = self.word(record) >> 24;
        let from = HEADER + record + 4;
        String::from_utf8(self.bytes[from..from + length].to_vec()).ok()
    }

    pub fn set(&mut self, name: &str, value: &str) -> io::Result<()> {
        if value.len() >= VALUE || value.contains('\0') || name.is_empty() || name.len() > 255 {
            return Err(bad("property"));
        }
        let Some(node) = self.find(name, true)? else {
            return Err(bad("property"));
        };
        let record = self.word(node + PROP);
        let mut field = [0; VALUE];
        field[..value.len()].copy_from_slice(value.as_bytes());
        if record == 0 {
            let record = self.take(4 + VALUE + name.len() + 1)?;
            self.put_word(record, value.len() << 24)?;
            self.put(record + 4, &field)?;
            self.put(record + 4 + VALUE, name.as_bytes())?;
            return self.put_word(node + PROP, record);
        }
        // A reader that meets the odd serial takes the old value from the spare copy
        let serial = self.word(record);
        let old = self.bytes[HEADER + record + 4..HEADER + record + 4 + VALUE].to_vec();
        self.put(SPARE, &old)?;
        self.put_word(record, serial | 1)?;
        self.put(record + 4, &field)?;
        self.put_word(
            record,
            (value.len() << 24) | ((serial | 1) + 1) & 0x00ff_ffff,
        )
    }

    /// Takes the `name=value` lines of a build.prop. Values too long for the format are left out: neither
    /// program reads one.
    pub fn load(&mut self, text: &str) -> io::Result<()> {
        for line in text.lines() {
            let line = line.trim();
            let Some((name, value)) = line.split_once('=') else {
                continue;
            };
            let plain = |c: char| c.is_ascii_alphanumeric() || "._-:@".contains(c);
            if !line.starts_with('#') && name.chars().all(plain) && value.len() < VALUE {
                self.set(name, value)?;
            }
        }
        Ok(())
    }

    /// One request on the property socket. Returns the name that changed.
    pub fn serve(&mut self, mut line: UnixStream) -> io::Result<String> {
        const SET: u32 = 0x0002_0001;
        line.set_read_timeout(Some(std::time::Duration::from_secs(2)))?;
        let mut word = [0; 4];
        line.read_exact(&mut word)?;
        if u32::from_le_bytes(word) != SET {
            return Err(bad("property request"));
        }
        let mut text = || -> io::Result<String> {
            let mut size = [0; 4];
            line.read_exact(&mut size)?;
            let size = u32::from_le_bytes(size) as usize;
            if size > 4096 {
                return Err(bad("property request"));
            }
            let mut raw = vec![0; size];
            line.read_exact(&mut raw)?;
            String::from_utf8(raw).map_err(|_| bad("property request"))
        };
        let (name, value) = (text()?, text()?);
        // Read-only ones stay as they are once set
        let kept = name.starts_with("ro.") && self.get(&name).is_some();
        let done = if kept {
            Err(bad("read-only property"))
        } else {
            self.set(&name, &value)
        };
        let answer: u32 = if done.is_ok() { 0 } else { 0x0b };
        line.write_all(&answer.to_le_bytes())?;
        done.map(|()| name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn properties_are_kept_and_changed_in_place() {
        let dir = tempfile::tempdir().unwrap();
        let mut a = Area::create(&dir.path().join("p")).unwrap();
        a.load("# note\nro.hardware=raven\nro.boot.slot_suffix=_a\nro.long=")
            .unwrap();
        a.set("ro.boot.mode", "normal").unwrap();
        a.set("vendor.x", "1").unwrap();
        a.set("vendor.x", "twelve").unwrap();
        assert_eq!(a.get("vendor.x").as_deref(), Some("twelve"));
        assert_eq!(a.get("ro.hardware").as_deref(), Some("raven"));
        assert_eq!(a.get("ro.boot.slot_suffix").as_deref(), Some("_a"));
        assert_eq!(a.get("ro.boot"), None);
        assert_eq!(a.get("ro.nothing"), None);
        assert!(a.set("vendor.x", &"y".repeat(92)).is_err());
        assert_eq!(std::fs::read(dir.path().join("p")).unwrap(), a.bytes);
    }

    #[test]
    fn the_socket_changes_a_property_but_not_a_read_only_one() {
        let dir = tempfile::tempdir().unwrap();
        let mut a = Area::create(&dir.path().join("p")).unwrap();
        a.set("ro.fixed", "1").unwrap();
        let mut ask = |name: &str, value: &str| {
            let (mut us, them) = UnixStream::pair().unwrap();
            let mut m = 0x0002_0001_u32.to_le_bytes().to_vec();
            for s in [name, value] {
                m.extend(u32::try_from(s.len()).unwrap().to_le_bytes());
                m.extend(s.as_bytes());
            }
            us.write_all(&m).unwrap();
            let done = a.serve(them).is_ok();
            let mut answer = [0; 4];
            us.read_exact(&mut answer).unwrap();
            (done, u32::from_le_bytes(answer))
        };
        assert_eq!(ask("vendor.cbd.boot_done", "1"), (true, 0));
        assert_eq!(ask("ro.fixed", "2"), (false, 0x0b));
        assert_eq!(a.get("vendor.cbd.boot_done").as_deref(), Some("1"));
        assert_eq!(a.get("ro.fixed").as_deref(), Some("1"));
    }
}
