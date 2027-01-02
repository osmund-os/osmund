//! The little we need to know about an Android program: which libraries it loads, and what starts it.
use crate::{fail, Result};

#[derive(Debug, Default, PartialEq)]
pub struct Needs {
    pub libraries: Vec<String>,
    pub interpreter: Option<String>,
}

fn number(b: &[u8], at: u64, size: usize) -> Option<u64> {
    let at = usize::try_from(at).ok()?;
    let mut v = [0; 8];
    v[..size].copy_from_slice(b.get(at..at.checked_add(size)?)?);
    Some(u64::from_le_bytes(v))
}
fn text(b: &[u8], at: u64) -> Option<String> {
    let rest = b.get(usize::try_from(at).ok()?..)?;
    let end = rest.iter().position(|c| *c == 0)?;
    Some(String::from_utf8_lossy(&rest[..end]).into_owned())
}

pub fn needs(b: &[u8]) -> Result<Needs> {
    if b.get(..6) != Some(b"\x7fELF\x02\x01") {
        return fail("not a 64-bit program");
    }
    match read(b) {
        Some(n) => Ok(n),
        None => fail("a damaged program"),
    }
}

fn read(b: &[u8]) -> Option<Needs> {
    const LOAD: u64 = 1;
    const DYNAMIC: u64 = 2;
    const INTERPRETER: u64 = 3;
    const NEEDED: u64 = 1;
    const STRINGS: u64 = 5;
    let (table, size, count) = (number(b, 32, 8)?, number(b, 54, 2)?, number(b, 56, 2)?);
    // kind, place in the file, address, size in the file
    let mut parts = Vec::new();
    for i in 0..count {
        let p = table.checked_add(i * size)?;
        parts.push((
            number(b, p, 4)?,
            number(b, p + 8, 8)?,
            number(b, p + 16, 8)?,
            number(b, p + 32, 8)?,
        ));
    }
    let in_file = |address: u64| {
        let (_, at, start, _) = parts
            .iter()
            .find(|(k, _, a, n)| *k == LOAD && (*a..a.saturating_add(*n)).contains(&address))?;
        Some(address - start + at)
    };
    let mut out = Needs::default();
    if let Some((_, at, ..)) = parts.iter().find(|p| p.0 == INTERPRETER) {
        out.interpreter = Some(text(b, *at)?);
    }
    if let Some((_, at, _, n)) = parts.iter().find(|p| p.0 == DYNAMIC) {
        let mut tags = Vec::new();
        for i in 0..n / 16 {
            tags.push((number(b, at + i * 16, 8)?, number(b, at + i * 16 + 8, 8)?));
        }
        let strings = in_file(tags.iter().find(|t| t.0 == STRINGS)?.1)?;
        for (_, name) in tags.iter().filter(|t| t.0 == NEEDED) {
            out.libraries.push(text(b, strings.checked_add(*name)?)?);
        }
    }
    Some(out)
}
