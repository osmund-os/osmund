//! Reading numbers and text out of a file somebody else made. Nothing here can go past the end.

use crate::{bad, Result};

pub fn slice(b: &[u8], at: usize, n: usize) -> Result<&[u8]> {
    at.checked_add(n)
        .and_then(|e| b.get(at..e))
        .ok_or_else(|| bad("This file is damaged."))
}

pub fn u16(b: &[u8], at: usize) -> Result<u16> {
    Ok(u16::from_le_bytes(
        slice(b, at, 2)?.try_into().expect("two"),
    ))
}

pub fn u32(b: &[u8], at: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(
        slice(b, at, 4)?.try_into().expect("four"),
    ))
}

pub fn u64(b: &[u8], at: usize) -> Result<u64> {
    Ok(u64::from_le_bytes(
        slice(b, at, 8)?.try_into().expect("eight"),
    ))
}

/// A number that is a place or a size.
pub fn place(b: &[u8], at: usize) -> Result<usize> {
    u32(b, at).map(|n| n as usize)
}

/// Splits off a piece that has its 4-byte size in front.
pub fn sized<'a>(b: &mut &'a [u8]) -> Result<&'a [u8]> {
    let n = place(b, 0)?;
    let piece = slice(b, 4, n)?;
    *b = &b[4 + n..];
    Ok(piece)
}
