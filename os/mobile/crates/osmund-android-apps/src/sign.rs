//! Who signed a package. Android itself checks that the signature is good when it installs; this reads
//! the name on it, to show and to compare before that.

use crate::bytes::{sized, slice, u32, u64};
use crate::zip::Zip;
use crate::{bad, Result};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Signer {
    pub sha256: String,
    pub name: String,
}

const MARK: &[u8] = b"APK Sig Block 42";
/// Kinds of signature, newest first.
const SCHEMES: [u32; 3] = [0x1b93_ad61, 0xf053_68c0, 0x7109_871a];

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}

/// The first certificate in a v2 or v3 signature.
fn certificate(zip: &Zip) -> Result<Option<Vec<u8>>> {
    if zip.list_at < 32 {
        return Ok(None);
    }
    let end = zip.raw(zip.list_at - 24, 24)?;
    if &end[8..] != MARK {
        return Ok(None);
    }
    let size = u64(&end, 0)?;
    if !(24..=32 << 20).contains(&size) || size + 8 > zip.list_at {
        return Err(bad("This file is damaged."));
    }
    let all = zip.raw(zip.list_at - size, size as usize - 24)?;
    let (mut at, mut found) = (0, [None; 3]);
    while at + 12 <= all.len() {
        let n = u64(&all, at)?;
        let n = usize::try_from(n)
            .ok()
            .filter(|n| *n >= 4)
            .ok_or_else(|| bad("This file is damaged."))?;
        let kind = u32(&all, at + 8)?;
        let body = slice(&all, at + 12, n - 4)?;
        if let Some(i) = SCHEMES.iter().position(|s| *s == kind) {
            // Twice the same kind: two readers could take a different one
            if found[i].replace(body).is_some() {
                return Err(bad(
                    "This file is signed in a strange way. It was not opened.",
                ));
            }
        }
        at += 8 + n;
    }
    let Some(mut block) = found.into_iter().flatten().next() else {
        return Ok(None);
    };
    let mut signers = sized(&mut block)?;
    let mut signer = sized(&mut signers)?;
    let mut signed = sized(&mut signer)?;
    sized(&mut signed)?; // checksums
    let mut certificates = sized(&mut signed)?;
    Ok(Some(sized(&mut certificates)?.to_vec()))
}

/// One thing in a certificate (DER): its kind, what is in it, and what comes after.
fn thing(b: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let (kind, first) = (*b.first()?, *b.get(1)? as usize);
    let (n, at) = if first < 0x80 {
        (first, 2)
    } else {
        let count = first & 0x7f;
        if !(1..=4).contains(&count) {
            return None;
        }
        let n = b
            .get(2..2 + count)?
            .iter()
            .fold(0usize, |n, b| n << 8 | *b as usize);
        (n, 2 + count)
    };
    let end = at.checked_add(n)?;
    Some((kind, b.get(at..end)?, b.get(end..)?))
}

/// "CN=..., O=..." of whoever the certificate is for.
fn subject(certificate: &[u8]) -> Option<String> {
    let (_, certificate, _) = thing(certificate)?;
    let (_, mut rest, _) = thing(certificate)?;
    if thing(rest)?.0 == 0xa0 {
        rest = thing(rest)?.2; // its version
    }
    for _ in 0..4 {
        rest = thing(rest)?.2; // number, method, who made it, from when to when
    }
    let (_, mut names, _) = thing(rest)?;
    let mut out = vec![];
    while let Some((_, set, next)) = thing(names) {
        names = next;
        let (_, pair, _) = thing(set)?;
        let (_, what, pair) = thing(pair)?;
        let (_, text, _) = thing(pair)?;
        let what = match what {
            [0x55, 4, 3] => "CN",
            [0x55, 4, 10] => "O",
            [0x55, 4, 11] => "OU",
            [0x55, 4, 6] => "C",
            [0x55, 4, 7] => "L",
            _ => continue,
        };
        let text: String = String::from_utf8_lossy(text)
            .chars()
            .filter(|c| !c.is_control())
            .take(80)
            .collect();
        out.push(format!("{what}={text}"));
    }
    Some(out.join(", "))
}

pub fn of(zip: &Zip) -> Result<Option<Signer>> {
    Ok(certificate(zip)?.map(|c| Signer {
        sha256: hex(&Sha256::digest(&c)),
        name: subject(&c).unwrap_or_default(),
    }))
}

/// Whether there is at least the oldest kind of signature, which we do not read.
pub fn old_kind(zip: &Zip) -> bool {
    zip.entries.keys().any(|n| {
        n.starts_with("META-INF/") && [".RSA", ".EC", ".DSA"].iter().any(|e| n.ends_with(e))
    })
}
