//! Reading files out of an ext4 image: just enough for a factory image. It only ever reads.

use super::archive::{number, Window};

pub struct Disk {
    w: Window,
    block: u64,
    inode_size: u64,
    inodes_per_group: u64,
    group_size: u64,
    groups_at: u64,
    wide: bool,
}

const ROOT: u32 = 2;
const EXTENTS: u64 = 0x80000;
const INLINE: u64 = 0x1000_0000;
const DIRECTORY: u64 = 0x4000;
const FILE: u64 = 0x8000;
/// No file we want is anywhere near this
const BIGGEST: u64 = 1 << 30;

struct Inode {
    kind: u64,
    size: u64,
    flags: u64,
    map: Vec<u8>,
}

impl Disk {
    pub fn open(w: Window) -> Result<Self, String> {
        let bad = "this isn't an Android system image this program can read";
        let s = w.read(1024, 1024).map_err(|_| bad)?;
        let get2 = |at| number::<2>(&s, at).unwrap_or(0);
        let get4 = |at| number::<4>(&s, at).unwrap_or(0);
        if get2(0x38) != 0xef53 || get4(0x18) > 6 {
            return Err(bad.to_owned());
        }
        let block = 1024 << get4(0x18);
        let wide = get4(0x60) & 0x80 != 0;
        let d = Self {
            block,
            inode_size: if get4(0x4c) == 0 { 128 } else { get2(0x58) },
            inodes_per_group: get4(0x28),
            group_size: if wide { get2(0xfe) } else { 32 },
            groups_at: (get4(0x14) + 1) * block,
            wide,
            w,
        };
        if d.inode_size < 128 || d.inodes_per_group == 0 || d.group_size < 32 {
            return Err(bad.to_owned());
        }
        Ok(d)
    }

    /// The image from this block on.
    fn blocks(&self, first: u64) -> Result<Window, String> {
        let at = first
            .checked_mul(self.block)
            .filter(|&at| at <= self.w.len())
            .ok_or("the image is damaged")?;
        self.w.part(at, self.w.len() - at)
    }

    fn inode(&self, n: u32) -> Result<Inode, String> {
        let i = u64::from(n)
            .checked_sub(1)
            .ok_or("a file without a number")?;
        let group = self.w.read(
            self.groups_at + i / self.inodes_per_group * self.group_size,
            self.group_size as usize,
        )?;
        let mut table = number::<4>(&group, 8).unwrap_or(0);
        if self.wide {
            table |= number::<4>(&group, 0x28).unwrap_or(0) << 32;
        }
        let b = self
            .blocks(table)?
            .read(i % self.inodes_per_group * self.inode_size, 128)?;
        let get4 = |at| number::<4>(&b, at).unwrap_or(0);
        Ok(Inode {
            kind: number::<2>(&b, 0).unwrap_or(0) & 0xf000,
            size: get4(4) | get4(0x6c) << 32,
            flags: get4(0x20),
            map: b[0x28..0x64].to_vec(),
        })
    }

    /// Where each stretch of a file lies: first block in the file, how many, first block on disk.
    fn extents(
        &self,
        node: &[u8],
        depth: u64,
        out: &mut Vec<(u64, u64, u64)>,
    ) -> Result<(), String> {
        let bad = "the image's file map is damaged";
        let get2 = |at| number::<2>(node, at).ok_or(bad);
        if get2(0)? != 0xf30a || get2(6)? != depth {
            return Err(bad.to_owned());
        }
        for i in 0..get2(2)? as usize {
            let at = 12 + 12 * i;
            let first = number::<4>(node, at).ok_or(bad)?;
            if depth == 0 {
                let len = get2(at + 4)?;
                let disk = number::<4>(node, at + 8).ok_or(bad)? | get2(at + 6)? << 32;
                // Longer than 32768: set aside but never written, so it reads as zeros
                if len <= 0x8000 {
                    out.push((first, len, disk));
                }
            } else {
                let disk = number::<4>(node, at + 4).ok_or(bad)? | get2(at + 8)? << 32;
                self.extents(
                    &self.blocks(disk)?.read(0, self.block as usize)?,
                    depth - 1,
                    out,
                )?;
            }
        }
        Ok(())
    }

    fn contents(&self, inode: &Inode) -> Result<Vec<u8>, String> {
        if inode.flags & EXTENTS == 0 || inode.flags & INLINE != 0 || inode.size > BIGGEST {
            return Err("a file is laid out in a way this program doesn't know".to_owned());
        }
        let mut out = vec![0; inode.size as usize];
        let mut map = Vec::new();
        let depth = number::<2>(&inode.map, 6).unwrap_or(0);
        if depth > 5 {
            return Err("the image's file map is damaged".to_owned());
        }
        self.extents(&inode.map, depth, &mut map)?;
        for (first, len, disk) in map {
            let start = first * self.block;
            if start >= inode.size {
                continue;
            }
            let n = (len * self.block).min(inode.size - start) as usize;
            out[start as usize..start as usize + n]
                .copy_from_slice(&self.blocks(disk)?.read(0, n)?);
        }
        Ok(out)
    }

    fn entry(&self, dir: &Inode, name: &str) -> Result<Option<u32>, String> {
        let list = self.contents(dir)?;
        let mut at = 0;
        while at + 8 <= list.len() {
            let inode = number::<4>(&list, at).unwrap_or(0) as u32;
            let len = number::<2>(&list, at + 4).unwrap_or(0) as usize;
            if len < 8 {
                return Err("the image's folder list is damaged".to_owned());
            }
            let n = usize::from(list[at + 6]);
            if inode != 0 && list.get(at + 8..at + 8 + n) == Some(name.as_bytes()) {
                return Ok(Some(inode));
            }
            at += len;
        }
        Ok(None)
    }

    /// The contents of a file, or None if there is no such file.
    pub fn file(&self, path: &str) -> Result<Option<Vec<u8>>, String> {
        let mut here = self.inode(ROOT)?;
        for name in path.split('/') {
            if here.kind != DIRECTORY {
                return Ok(None);
            }
            match self.entry(&here, name)? {
                Some(n) => here = self.inode(n)?,
                None => return Ok(None),
            }
        }
        if here.kind != FILE {
            return Ok(None);
        }
        self.contents(&here).map(Some)
    }
}
