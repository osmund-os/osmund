//! The encrypted file:
//!
//! ```text
//! "OSMUND-BACKUP 1\n"
//! salt (16), Argon2id's memory in KiB, passes and lanes (4 each), three nonces (24, 19, 19), a seal over all of that (16)
//! everything that was copied, one thing after another, in pieces of 1 MiB with a seal (16) behind each
//! the list of what that is, in pieces too
//! how long those two parts are (8 each), "OSMUND-BACKUP E\n"
//! ```
//!
//! The key comes from the passphrase by way of Argon2id, and XChaCha20-Poly1305 encrypts the pieces in its STREAM form:
//! a piece that was changed, moved, left out or cut off is noticed. Both come from RustCrypto; nothing about the
//! cipher is ours. Every piece is also bound to the head, and the list to the length of what it is about.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};

use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::aead::rand_core::RngCore;
use chacha20poly1305::aead::stream::{DecryptorBE32, EncryptorBE32};
use chacha20poly1305::aead::{Aead, KeyInit, OsRng, Payload};
use chacha20poly1305::XChaCha20Poly1305;
use sha2::{Digest, Sha256};
use zeroize::{Zeroize, Zeroizing};

use crate::{said, Problem, Result};

pub const MAGIC: &[u8; 16] = b"OSMUND-BACKUP 1\n";
const END: &[u8; 16] = b"OSMUND-BACKUP E\n";
const PIECE: usize = 1 << 20;
const TAG: usize = 16;
const FIXED: usize = 16 + 16 + 12 + 24 + 19 + 19;
pub const HEAD: usize = FIXED + TAG;
const TAIL: usize = 32;
pub const LONGEST_LIST: u64 = 64 << 20;
/// Letters. A short passphrase is the one thing that makes this weak
pub const SHORTEST: usize = 10;

/// What a key was made with. It isn't secret, and is in every file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recipe {
    pub salt: [u8; 16],
    pub memory: u32,
    pub passes: u32,
    pub lanes: u32,
}

impl Recipe {
    /// 256 MiB and three passes: about a second on the phone, and that for every guess.
    pub fn new() -> Self {
        let mut salt = [0; 16];
        OsRng.fill_bytes(&mut salt);
        let quick = cfg!(debug_assertions) && std::env::var_os("OSMUND_BACKUP_QUICK").is_some();
        Self {
            salt,
            memory: if quick { 64 } else { 256 << 10 },
            passes: if quick { 1 } else { 3 },
            lanes: 1,
        }
    }
    /// A file may not ask for more than a phone can give.
    fn fits(&self) -> bool {
        (8..=1 << 20).contains(&self.memory)
            && (1..=16).contains(&self.passes)
            && (1..=4).contains(&self.lanes)
    }
}

impl Default for Recipe {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone)]
pub struct Key {
    pub recipe: Recipe,
    pub bytes: Zeroizing<[u8; 32]>,
}

impl Key {
    pub fn make(pass: &str, recipe: Recipe) -> Result<Self> {
        if !recipe.fits() {
            return said("This backup asks for more than this phone can do");
        }
        let params = Params::new(recipe.memory, recipe.passes, recipe.lanes, Some(32))
            .map_err(|_| Problem("This backup is damaged".into()))?;
        let mut bytes = Zeroizing::new([0; 32]);
        Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
            .hash_password_into(pass.as_bytes(), &recipe.salt, bytes.as_mut())
            .map_err(|_| Problem("The phone hasn't enough memory free for this".into()))?;
        Ok(Self { recipe, bytes })
    }
    fn cipher(&self) -> XChaCha20Poly1305 {
        XChaCha20Poly1305::new(self.bytes.as_ref().into())
    }
}

struct Head {
    raw: [u8; HEAD],
}

impl Head {
    fn new(key: &Key) -> Result<Self> {
        let mut raw = [0; HEAD];
        raw[..16].copy_from_slice(MAGIC);
        raw[16..32].copy_from_slice(&key.recipe.salt);
        raw[32..36].copy_from_slice(&key.recipe.memory.to_le_bytes());
        raw[36..40].copy_from_slice(&key.recipe.passes.to_le_bytes());
        raw[40..44].copy_from_slice(&key.recipe.lanes.to_le_bytes());
        OsRng.fill_bytes(&mut raw[44..FIXED]);
        let seal = key
            .cipher()
            .encrypt(
                raw[44..68].into(),
                Payload {
                    msg: b"",
                    aad: &raw[..FIXED],
                },
            )
            .map_err(|_| Problem("It could not be encrypted".into()))?;
        raw[FIXED..].copy_from_slice(&seal);
        Ok(Self { raw })
    }
    fn recipe(&self) -> Recipe {
        let word = |at: usize| u32::from_le_bytes([0, 1, 2, 3].map(|n| self.raw[at + n]));
        let mut salt = [0; 16];
        salt.copy_from_slice(&self.raw[16..32]);
        Recipe {
            salt,
            memory: word(32),
            passes: word(36),
            lanes: word(40),
        }
    }
    fn opens(&self, key: &Key) -> bool {
        key.cipher()
            .decrypt(
                self.raw[44..68].into(),
                Payload {
                    msg: &self.raw[FIXED..],
                    aad: &self.raw[..FIXED],
                },
            )
            .is_ok()
    }
    fn body_nonce(&self) -> &[u8] {
        &self.raw[68..87]
    }
    fn list_nonce(&self) -> &[u8] {
        &self.raw[87..106]
    }
    /// The list belongs to this head and to exactly this much before it.
    fn of_list(&self, body: u64) -> Vec<u8> {
        [&self.raw[..], &body.to_le_bytes(), b"list"].concat()
    }
}

/// One of the two parts, piece by piece.
struct Pieces<W> {
    to: W,
    seal: Option<EncryptorBE32<XChaCha20Poly1305>>,
    with: Vec<u8>,
    piece: Vec<u8>,
    /// Bytes written
    out: u64,
}

impl<W: Write> Pieces<W> {
    fn new(to: W, key: &Key, nonce: &[u8], with: Vec<u8>) -> Self {
        Self {
            to,
            seal: Some(EncryptorBE32::from_aead(key.cipher(), nonce.into())),
            with,
            piece: Vec::with_capacity(PIECE),
            out: 0,
        }
    }
    fn flush_piece(&mut self, last: bool) -> io::Result<()> {
        let p = Payload {
            msg: &self.piece,
            aad: &self.with,
        };
        let bad = |_| io::Error::other("it could not be encrypted");
        let gone = || io::Error::other("it is closed");
        let sealed = if last {
            self.seal
                .take()
                .ok_or_else(gone)?
                .encrypt_last(p)
                .map_err(bad)?
        } else {
            self.seal
                .as_mut()
                .ok_or_else(gone)?
                .encrypt_next(p)
                .map_err(bad)?
        };
        self.to.write_all(&sealed)?;
        self.out += sealed.len() as u64;
        self.piece.zeroize();
        Ok(())
    }
    fn add(&mut self, mut bytes: &[u8]) -> io::Result<()> {
        while !bytes.is_empty() {
            // The last piece is sealed in another way, so a full one waits until more comes
            if self.piece.len() == PIECE {
                self.flush_piece(false)?;
            }
            let n = bytes.len().min(PIECE - self.piece.len());
            self.piece.extend_from_slice(&bytes[..n]);
            bytes = &bytes[n..];
        }
        Ok(())
    }
}

/// Writes a backup.
pub struct Writer {
    body: Pieces<File>,
    head: Head,
    key: Key,
}

impl Writer {
    pub fn new(mut to: File, key: &Key) -> Result<Self> {
        let head = Head::new(key)?;
        to.write_all(&head.raw)?;
        Ok(Self {
            body: Pieces::new(to, key, head.body_nonce(), head.raw.to_vec()),
            head,
            key: key.clone(),
        })
    }
    /// Everything `from` has, or `most` of it. Says how much that was and its SHA-256.
    pub fn add(&mut self, from: &mut impl Read, most: u64) -> Result<(u64, String)> {
        let mut h = Sha256::new();
        let mut buf = vec![0; 1 << 17];
        let (mut n, mut from) = (0, from.take(most));
        loop {
            let got = from.read(&mut buf)?;
            if got == 0 {
                break;
            }
            h.update(&buf[..got]);
            self.body.add(&buf[..got])?;
            n += got as u64;
        }
        Ok((n, hex(&h.finalize())))
    }
    pub fn end(mut self, list: &[u8]) -> Result<()> {
        self.body.flush_piece(true)?;
        let body = self.body.out;
        let mut to = self.body.to;
        let mut pieces = Pieces::new(
            &mut to,
            &self.key,
            self.head.list_nonce(),
            self.head.of_list(body),
        );
        pieces.add(list)?;
        pieces.flush_piece(true)?;
        let n = pieces.out;
        to.write_all(&body.to_le_bytes())?;
        to.write_all(&n.to_le_bytes())?;
        to.write_all(END)?;
        to.sync_all()?;
        Ok(())
    }
}

pub fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

const DAMAGED: &str = "This backup is damaged, or not all of it is here";

/// The opened pieces, as if they were a file.
struct Opened {
    from: io::Take<File>,
    open: Option<DecryptorBE32<XChaCha20Poly1305>>,
    with: Vec<u8>,
    sealed: Vec<u8>,
    piece: Vec<u8>,
    at: usize,
}

impl Opened {
    fn new(from: io::Take<File>, key: &Key, nonce: &[u8], with: Vec<u8>) -> Self {
        Self {
            from,
            open: Some(DecryptorBE32::from_aead(key.cipher(), nonce.into())),
            with,
            sealed: Vec::new(),
            piece: Vec::new(),
            at: 0,
        }
    }
    fn next(&mut self) -> io::Result<()> {
        let bad = || io::Error::new(io::ErrorKind::InvalidData, DAMAGED);
        self.piece.zeroize();
        self.at = 0;
        self.sealed.clear();
        (&mut self.from)
            .take((PIECE + TAG) as u64)
            .read_to_end(&mut self.sealed)?;
        let p = Payload {
            msg: &self.sealed,
            aad: &self.with,
        };
        self.piece = if self.from.limit() == 0 {
            let last = self.open.take().ok_or_else(bad)?;
            last.decrypt_last(p).map_err(|_| bad())?
        } else {
            let open = self.open.as_mut().ok_or_else(bad)?;
            open.decrypt_next(p).map_err(|_| bad())?
        };
        Ok(())
    }
}

impl Read for Opened {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        while self.at == self.piece.len() {
            if self.open.is_none() {
                return Ok(0);
            }
            self.next()?;
        }
        let n = buf.len().min(self.piece.len() - self.at);
        buf[..n].copy_from_slice(&self.piece[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}

/// A backup that someone wants to read.
pub struct Reader {
    file: File,
    head: Head,
    body: u64,
    list: u64,
}

impl Reader {
    /// Looks at the outside only.
    pub fn open(mut file: File) -> Result<Self> {
        let strange = |_| Problem("This is not an OSmund backup".into());
        let mut raw = [0; HEAD];
        file.read_exact(&mut raw).map_err(strange)?;
        if &raw[..16] != MAGIC {
            return said("This is not an OSmund backup");
        }
        let all = file.metadata()?.len();
        let mut tail = [0; TAIL];
        file.seek(SeekFrom::End(-(TAIL as i64))).map_err(strange)?;
        file.read_exact(&mut tail).map_err(strange)?;
        let long = |at: usize| {
            let mut b = [0; 8];
            b.copy_from_slice(&tail[at..at + 8]);
            u64::from_le_bytes(b)
        };
        let (body, list) = (long(0), long(8));
        let sum = body
            .checked_add(list)
            .and_then(|n| n.checked_add((HEAD + TAIL) as u64));
        if &tail[16..] != END || sum != Some(all) || list > LONGEST_LIST + 2000 {
            return said(DAMAGED);
        }
        let head = Head { raw };
        if !head.recipe().fits() {
            return said("This backup asks for more than this phone can do");
        }
        Ok(Self {
            file,
            head,
            body,
            list,
        })
    }
    pub fn recipe(&self) -> Recipe {
        self.head.recipe()
    }
    /// The right key, or not: told apart from damage further on.
    pub fn key(&self, pass: &str) -> Result<Key> {
        let key = Key::make(pass, self.recipe())?;
        self.fits(&key)?;
        Ok(key)
    }
    pub fn fits(&self, key: &Key) -> Result<()> {
        if self.head.opens(key) {
            Ok(())
        } else {
            said("That is not the passphrase of this backup")
        }
    }
    fn part(&self, from: u64, most: u64) -> Result<io::Take<File>> {
        let mut f = self.file.try_clone()?;
        f.seek(SeekFrom::Start(from))?;
        Ok(f.take(most))
    }
    pub fn list(&self, key: &Key) -> Result<Vec<u8>> {
        let from = self.part(HEAD as u64 + self.body, self.list)?;
        let with = self.head.of_list(self.body);
        let mut out = Vec::new();
        Opened::new(from, key, self.head.list_nonce(), with)
            .take(LONGEST_LIST + 1)
            .read_to_end(&mut out)
            .map_err(|_| Problem(DAMAGED.into()))?;
        if out.len() as u64 > LONGEST_LIST {
            return said(DAMAGED);
        }
        Ok(out)
    }
    pub fn body(&self, key: &Key) -> Result<impl Read> {
        let from = self.part(HEAD as u64, self.body)?;
        Ok(Opened::new(
            from,
            key,
            self.head.body_nonce(),
            self.head.raw.to_vec(),
        ))
    }
}

/// What a read of the body ended with, in words.
pub fn damaged(e: &io::Error) -> Problem {
    if e.kind() == io::ErrorKind::InvalidData {
        Problem(DAMAGED.into())
    } else {
        Problem(format!("The backup can't be read ({e})"))
    }
}
