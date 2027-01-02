//! Android's packed XML, and its table of texts and pictures.

use crate::bytes::{place, slice, u16, u32};
use crate::{bad, Result};

const TEXT: u8 = 3;
const REFERENCE: u8 = 1;

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Text(String),
    /// Something in the table.
    Resource(u32),
    Number(u32),
}

fn texts(b: &[u8]) -> Result<Vec<String>> {
    let (count, flags, start) = (place(b, 8)?, u32(b, 16)?, place(b, 20)?);
    if count > b.len() / 4 {
        return Err(bad("This file is damaged."));
    }
    let wide = flags & 0x100 == 0;
    let one = |i: usize| -> Result<String> {
        let mut at = start + place(b, 28 + 4 * i)?;
        if wide {
            let mut n = u16(b, at)? as usize;
            at += 2;
            if n & 0x8000 != 0 {
                n = (n & 0x7fff) << 16 | u16(b, at)? as usize;
                at += 2;
            }
            let t = slice(b, at, n * 2)?;
            let units: Vec<u16> = t
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_le_bytes(*c))
                .collect();
            return Ok(String::from_utf16_lossy(&units));
        }
        let mut len = || -> Result<usize> {
            let a = slice(b, at, 1)?[0] as usize;
            at += 1;
            if a & 0x80 == 0 {
                return Ok(a);
            }
            let c = slice(b, at, 1)?[0] as usize;
            at += 1;
            Ok((a & 0x7f) << 8 | c)
        };
        len()?;
        let n = len()?;
        Ok(String::from_utf8_lossy(slice(b, at, n)?).into_owned())
    };
    // One that cannot be read is empty: tools that shrink apps leave such things behind
    Ok((0..count).map(|i| one(i).unwrap_or_default()).collect())
}

/// The pieces of `b` from `at`: kind, size of its head, and all of it.
fn pieces(b: &[u8], mut at: usize) -> impl Iterator<Item = Result<(u16, usize, &[u8])>> {
    std::iter::from_fn(move || {
        if at + 8 > b.len() {
            return None;
        }
        let one = (|| {
            let (kind, head, n) = (u16(b, at)?, u16(b, at + 2)? as usize, place(b, at + 4)?);
            if n < 8 || head > n {
                return Err(bad("This file is damaged."));
            }
            Ok((kind, head, slice(b, at, n)?))
        })();
        at = one.as_ref().map_or(b.len(), |(_, _, p)| at + p.len());
        Some(one)
    })
}

fn value(b: &[u8], at: usize, texts: &[String]) -> Result<Value> {
    let (kind, data) = (slice(b, at + 3, 1)?[0], u32(b, at + 4)?);
    Ok(match kind {
        TEXT => Value::Text(texts.get(data as usize).cloned().unwrap_or_default()),
        REFERENCE => Value::Resource(data),
        _ => Value::Number(data),
    })
}

#[derive(Debug, Clone, Default)]
pub struct Element {
    pub name: String,
    pub depth: usize,
    /// By Android's own number if it has one, and by name.
    pub attributes: Vec<(u32, String, Value)>,
}

impl Element {
    pub fn get(&self, id: u32, name: &str) -> Option<&Value> {
        let by_id = self.attributes.iter().find(|a| id != 0 && a.0 == id);
        by_id
            .or_else(|| self.attributes.iter().find(|a| a.0 == 0 && a.1 == name))
            .map(|a| &a.2)
    }
}

/// All elements, in order, with how deep each is.
pub fn xml(b: &[u8]) -> Result<Vec<Element>> {
    if u16(b, 0)? != 3 {
        return Err(bad("This is not an Android app."));
    }
    let (mut names, mut ids, mut out, mut depth) = (vec![], vec![], vec![], 0usize);
    for p in pieces(b, 8) {
        let (kind, head, p) = p?;
        match kind {
            1 => names = texts(p)?,
            0x180 => {
                ids = (head..p.len().saturating_sub(3))
                    .step_by(4)
                    .map(|i| u32(p, i))
                    .collect::<Result<_>>()?
            }
            0x102 => {
                let text = |i: usize| names.get(i).cloned().unwrap_or_default();
                let at = 16 + u16(p, 24)? as usize;
                let (each, count) = (u16(p, 26)? as usize, u16(p, 28)? as usize);
                let mut e = Element {
                    name: text(place(p, 20)?),
                    depth,
                    ..Default::default()
                };
                for i in 0..count {
                    let a = at + i * each.max(20);
                    let name = place(p, a + 4)?;
                    e.attributes.push((
                        ids.get(name).copied().unwrap_or(0),
                        text(name),
                        value(p, a + 12, &names)?,
                    ));
                }
                out.push(e);
                depth += 1;
                if out.len() > 100_000 || depth > 200 {
                    return Err(bad("This file is damaged."));
                }
            }
            0x103 => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    Ok(out)
}

/// The table: every text and picture an app has, in each language and sharpness.
pub struct Table<'a> {
    texts: Vec<String>,
    /// Number of the package and kind together, and the piece that holds them.
    kinds: Vec<(u32, usize, &'a [u8])>,
}

#[derive(Debug, Clone)]
pub struct Choice {
    pub value: Value,
    pub language: String,
    pub sharpness: u16,
    pub version: u16,
}

impl<'a> Table<'a> {
    pub fn read(b: &'a [u8]) -> Result<Self> {
        if u16(b, 0)? != 2 {
            return Err(bad("This file is damaged."));
        }
        let mut t = Self {
            texts: vec![],
            kinds: vec![],
        };
        for p in pieces(b, u16(b, 2)? as usize) {
            let (kind, head, p) = p?;
            match kind {
                1 => t.texts = texts(p)?,
                0x200 => {
                    let package = u32(p, 8)?;
                    for k in pieces(p, head) {
                        let (kind, head, k) = k?;
                        if kind == 0x201 {
                            t.kinds
                                .push((package << 8 | slice(k, 8, 1)?[0] as u32, head, k));
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(t)
    }

    /// Everything the table has for one number. What cannot be read is left out.
    pub fn choices(&self, id: u32) -> Vec<Choice> {
        let (kind, n) = (id >> 16, (id & 0xffff) as usize);
        let found = self.kinds.iter().filter(|k| k.0 == kind);
        found
            .filter_map(|(_, head, k)| self.one(k, *head, n).ok().flatten())
            .collect()
    }

    fn one(&self, k: &[u8], head: usize, n: usize) -> Result<Option<Choice>> {
        let (flags, count, start) = (slice(k, 9, 1)?[0], place(k, 12)?, place(k, 16)?);
        let offset = match flags {
            // Only the ones that are there, as pairs
            1 => (0..count.min(k.len() / 4))
                .map(|i| (u16(k, head + 4 * i), u16(k, head + 4 * i + 2)))
                .find_map(|(i, o)| (i.ok()? as usize == n).then_some(o.ok()? as usize * 4)),
            2 if n < count => Some(u16(k, head + 2 * n)? as usize)
                .filter(|o| *o != 0xffff)
                .map(|o| o * 4),
            0 if n < count => Some(place(k, head + 4 * n)?).filter(|o| *o != 0xffff_ffff),
            _ => None,
        };
        let Some(offset) = offset else {
            return Ok(None);
        };
        let at = start + offset;
        let (size, flags) = (u16(k, at)?, u16(k, at + 2)?);
        let value = if flags & 8 != 0 {
            // The short form: kind in the flags, value right after
            let data = u32(k, at + 4)?;
            match (flags >> 8) as u8 {
                TEXT => Value::Text(self.texts.get(data as usize).cloned().unwrap_or_default()),
                REFERENCE => Value::Resource(data),
                _ => Value::Number(data),
            }
        } else if flags & 1 != 0 {
            return Ok(None); // a group, such as a style
        } else {
            value(k, at + size as usize, &self.texts)?
        };
        let language = slice(k, 20 + 8, 2)?;
        let language = if language[0] == 0 {
            String::new()
        } else {
            String::from_utf8_lossy(language).into_owned()
        };
        Ok(Some(Choice {
            value,
            language,
            sharpness: u16(k, 20 + 14)?,
            version: u16(k, 20 + 24)?,
        }))
    }

    /// The text for a number, in English, or else in the app's own first language.
    pub fn text(&self, id: u32) -> Option<String> {
        let mut id = id;
        for _ in 0..8 {
            let all = self.choices(id);
            let best = all
                .iter()
                .find(|c| c.language.is_empty())
                .or_else(|| all.iter().find(|c| c.language == "en"))
                .or(all.first())?;
            match &best.value {
                Value::Text(t) => return Some(t.clone()),
                Value::Resource(next) => id = *next,
                Value::Number(_) => return None,
            }
        }
        None
    }
}
