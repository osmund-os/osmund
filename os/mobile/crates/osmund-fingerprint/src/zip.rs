//! Reads single files out of a zip, or out of a zip stored inside another, without unpacking the rest.
use crate::{fail, Result};
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

/// A run of bytes in a file: the whole of it, or a zip stored inside it.
pub struct Zip {
    file: File,
    base: u64,
    entries: Vec<Entry>,
}

#[derive(Clone)]
pub struct Entry {
    pub name: String,
    method: u16,
    packed: u64,
    size: u64,
    at: u64,
}

fn u16_at(b: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([b[i], b[i + 1]])
}
fn u32_at(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]])
}

impl Zip {
    pub fn open(path: &Path) -> Result<Zip> {
        let file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let length = file.metadata()?.len();
        Zip::within(file, 0, length)
    }

    /// The zip stored in this one under `name`.
    pub fn inner(&self, name: &str) -> Result<Zip> {
        let e = self.find(name)?;
        if e.method != 0 {
            return fail(format!("{name} is packed, not just stored"));
        }
        Zip::within(self.file.try_clone()?, self.data(&e)?, e.size)
    }

    fn within(mut file: File, base: u64, length: u64) -> Result<Zip> {
        const END: [u8; 4] = *b"PK\x05\x06";
        const FILE: [u8; 4] = *b"PK\x01\x02";
        let tail_length = length.min(22 + 0xffff);
        file.seek(SeekFrom::Start(base + length - tail_length))?;
        let mut tail = vec![0; tail_length as usize];
        file.read_exact(&mut tail)?;
        let end = (0..tail.len().saturating_sub(21))
            .rev()
            .find(|&i| tail[i..i + 4] == END);
        let Some(end) = end else {
            return fail("this is not a zip file");
        };
        let (count, size, start) = (
            u16_at(&tail, end + 10),
            u32_at(&tail, end + 12),
            u32_at(&tail, end + 16),
        );
        if start == u32::MAX || u64::from(start) + u64::from(size) > length {
            return fail("this kind of zip is not supported");
        }
        file.seek(SeekFrom::Start(base + u64::from(start)))?;
        let mut list = vec![0; size as usize];
        file.read_exact(&mut list)?;
        let (mut entries, mut i) = (Vec::new(), 0);
        for _ in 0..count {
            if i + 46 > list.len() || list[i..i + 4] != FILE {
                return fail("the zip's list of files is damaged");
            }
            let name_end = i + 46 + usize::from(u16_at(&list, i + 28));
            if name_end > list.len() {
                return fail("the zip's list of files is damaged");
            }
            entries.push(Entry {
                name: String::from_utf8_lossy(&list[i + 46..name_end]).into_owned(),
                method: u16_at(&list, i + 10),
                packed: u32_at(&list, i + 20).into(),
                size: u32_at(&list, i + 24).into(),
                at: u32_at(&list, i + 42).into(),
            });
            i = name_end + usize::from(u16_at(&list, i + 30)) + usize::from(u16_at(&list, i + 32));
        }
        Ok(Zip {
            file,
            base,
            entries,
        })
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().map(|e| e.name.as_str())
    }

    fn find(&self, name: &str) -> Result<Entry> {
        match self.entries.iter().find(|e| e.name == name) {
            Some(e) => Ok(e.clone()),
            None => fail(format!("the zip has no {name}")),
        }
    }

    /// Where an entry's data starts in the file.
    fn data(&self, e: &Entry) -> Result<u64> {
        let mut head = [0; 30];
        let mut f = &self.file;
        f.seek(SeekFrom::Start(self.base + e.at))?;
        f.read_exact(&mut head)?;
        if head[..4] != *b"PK\x03\x04" {
            return fail("the zip is damaged");
        }
        Ok(self.base + e.at + 30 + u64::from(u16_at(&head, 26)) + u64::from(u16_at(&head, 28)))
    }

    pub fn unpack(&self, name: &str, to: &Path) -> Result<()> {
        let e = self.find(name)?;
        let start = self.data(&e)?;
        let mut from = &self.file;
        from.seek(SeekFrom::Start(start))?;
        let packed = io::BufReader::with_capacity(1 << 20, from.take(e.packed));
        let mut out = io::BufWriter::with_capacity(1 << 20, File::create(to)?);
        let n = match e.method {
            0 => io::copy(&mut { packed }, &mut out)?,
            8 => io::copy(&mut flate2::bufread::DeflateDecoder::new(packed), &mut out)?,
            _ => return fail(format!("{name} is packed in an unknown way")),
        };
        out.flush()?;
        if n != e.size {
            return fail(format!("{name} came out {n} bytes long, not {}", e.size));
        }
        Ok(())
    }
}
