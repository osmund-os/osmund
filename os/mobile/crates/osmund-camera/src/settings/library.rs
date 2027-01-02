//! The phone's camera library, as bytes laid out where its code expects them (ELF, 64-bit Arm).

use super::archive::number;
use std::collections::HashMap;
use std::ops::Range;

pub struct Library {
    /// Everything it would load, starting at address 0
    pub image: Vec<u8>,
    /// Where its code is
    pub code: Range<u64>,
    /// The address of each stub for a function from elsewhere, and that function's name
    pub imports: HashMap<u64, String>,
}

const BIGGEST: u64 = 256 << 20;

impl Library {
    pub fn read(file: &[u8]) -> Result<Self, String> {
        let bad = "the camera library is damaged";
        let get = |at: u64, n: usize| -> Result<u64, String> {
            let at = usize::try_from(at).map_err(|_| bad)?;
            match n {
                2 => number::<2>(file, at),
                4 => number::<4>(file, at),
                _ => number::<8>(file, at),
            }
            .ok_or_else(|| bad.to_owned())
        };
        if !file.starts_with(b"\x7fELF\x02\x01") || get(18, 2)? != 183 {
            return Err("this isn't a library for this phone".to_owned());
        }
        let mut image = Vec::new();
        let (at, size, count) = (get(32, 8)?, get(54, 2)?, get(56, 2)?);
        for h in (0..count).map(|i| at + i * size) {
            if get(h, 4)? != 1 {
                continue;
            }
            let (from, to, len, room) = (
                get(h + 8, 8)?,
                get(h + 16, 8)?,
                get(h + 32, 8)?,
                get(h + 40, 8)?,
            );
            let end = to
                .checked_add(room.max(len))
                .filter(|&e| e < BIGGEST)
                .ok_or(bad)? as usize;
            if image.len() < end {
                image.resize(end, 0);
            }
            let from = from as usize;
            let bytes = file
                .get(from..from.checked_add(len as usize).ok_or(bad)?)
                .ok_or(bad)?;
            image[to as usize..to as usize + bytes.len()].copy_from_slice(bytes);
        }

        // Pointers to other libraries' variables are empty here: let them lead to zeros, not to the
        // file's own header, which is all there is at address 0
        // (One matters: the chip's revision, 2 or 3 on this phone. The builders ask if it is over 3.)
        image.iter_mut().take(64).for_each(|b| *b = 0);

        // The section list has names: find the few that matter
        let (at, size, count, names) = (get(40, 8)?, get(58, 2)?, get(60, 2)?, get(62, 2)?);
        let names = get(at + names * size + 24, 8)?;
        let text = |at: u64| -> Result<String, String> {
            let rest = file.get(at as usize..).ok_or(bad)?;
            let end = rest.iter().take(4096).position(|&b| b == 0).ok_or(bad)?;
            Ok(String::from_utf8_lossy(&rest[..end]).into_owned())
        };
        let mut sections = HashMap::new();
        for h in (0..count).map(|i| at + i * size) {
            sections.insert(
                text(names + get(h, 4)?)?,
                (get(h + 16, 8)?, get(h + 24, 8)?, get(h + 32, 8)?),
            );
        }
        let find = |name: &str| {
            sections
                .get(name)
                .copied()
                .ok_or_else(|| format!("the camera library has no {name}"))
        };
        let (code, _, code_len) = find(".text")?;
        let (stubs, _, _) = find(".plt")?;
        let (_, wanted, wanted_len) = find(".rela.plt")?;
        let (_, symbols, _) = find(".dynsym")?;
        let (_, strings, _) = find(".dynstr")?;
        let mut imports = HashMap::new();
        for i in 0..wanted_len / 24 {
            let symbol = get(wanted + i * 24 + 8, 8)? >> 32;
            // 32 bytes of shared stub first, then 16 for each function, in this order
            imports.insert(
                stubs + 32 + 16 * i,
                text(strings + get(symbols + symbol * 24, 4)?)?,
            );
        }
        if code_len == 0 || code + code_len > image.len() as u64 {
            return Err(bad.to_owned());
        }
        Ok(Self {
            image,
            code: code..code + code_len,
            imports,
        })
    }

    pub fn word(&self, at: u64) -> u32 {
        number::<4>(&self.image, at as usize).unwrap_or(0) as u32
    }

    /// Every place these instructions appear in the code.
    pub fn places(&self, words: &[u32]) -> Vec<u64> {
        let pattern: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        self.code
            .clone()
            .step_by(4)
            .filter(|&at| self.image[at as usize..].starts_with(&pattern))
            .collect()
    }

    /// The start of the function around an address: back to its entry marker.
    pub fn function(&self, inside: u64) -> Option<u64> {
        let first = inside.saturating_sub(64 << 10).max(self.code.start);
        (first..=inside)
            .rev()
            .step_by(4)
            .find(|&at| self.word(at) == SIGN_RETURN)
    }

    /// Every 8-byte-aligned slot outside `.text` whose stored 64-bit address equals `target`.
    pub fn pointers_to(&self, target: u64) -> Vec<u64> {
        let want = target.to_le_bytes();
        (0..self.image.len() as u64)
            .step_by(8)
            .filter(|&at| !self.code.contains(&at))
            .filter(|&at| {
                self.image
                    .get(at as usize..at as usize + 8)
                    .is_some_and(|s| s == want)
            })
            .collect()
    }

    /// The 64-bit address stored at `slot`.
    pub fn pointer_at(&self, slot: u64) -> Option<u64> {
        number::<8>(&self.image, slot as usize)
    }
}

/// `paciasp`: how every function that calls others begins in this library.
pub const SIGN_RETURN: u32 = 0xd503_233f;
/// `bti c`: how the others begin.
pub const LANDING: u32 = 0xd503_245f;
pub const RETURN: u32 = 0xd65f_03c0;

/// `mov w<register>, #value`
pub const fn move_number(register: u32, value: u16) -> u32 {
    0x5280_0000 | (value as u32) << 5 | register
}
