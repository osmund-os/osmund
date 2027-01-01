//! Video as a run of JPEGs in an AVI file. Big files, but every player opens them and no video
//! chip is needed: the phone's own one has no Linux driver yet. No sound yet.

use std::fs::File;
use std::io::{self, Seek, SeekFrom, Write};
use std::path::Path;

/// The format counts in 32 bits: stop well before.
const FULL: u64 = 1 << 31;

pub struct Avi {
    file: File,
    at: u64,
    index: Vec<(u32, u32)>,
    biggest: u32,
    width: u32,
    height: u32,
}

const HEAD: usize = 224;

impl Avi {
    pub fn create(path: &Path, width: usize, height: usize) -> io::Result<Self> {
        let file = File::options().write(true).create_new(true).open(path)?;
        let mut new = Self {
            file,
            at: HEAD as u64,
            index: Vec::new(),
            biggest: 0,
            width: width as u32,
            height: height as u32,
        };
        // A true head from the start: a recording cut off by a flat battery still opens. It guesses
        // the speed and promises more pictures than will come; `finish` puts that right.
        let head = new.head(9000, 66_667, FULL, FULL);
        new.file.write_all(&head)?;
        Ok(new)
    }

    pub fn frames(&self) -> usize {
        self.index.len()
    }

    pub fn is_full(&self) -> bool {
        self.at >= FULL
    }

    pub fn add(&mut self, jpeg: &[u8]) -> io::Result<()> {
        // Offsets count from the "movi" word
        self.index
            .push(((self.at - (HEAD as u64 - 4)) as u32, jpeg.len() as u32));
        self.biggest = self.biggest.max(jpeg.len() as u32);
        self.file.write_all(b"00dc")?;
        self.file.write_all(&(jpeg.len() as u32).to_le_bytes())?;
        self.file.write_all(jpeg)?;
        if jpeg.len() % 2 == 1 {
            self.file.write_all(&[0])?;
        }
        self.at += 8 + (jpeg.len() + jpeg.len() % 2) as u64;
        Ok(())
    }

    /// The start of the file: `n` pictures of `micros` each, the last ending at `at`, the file at `end`.
    fn head(&self, n: u32, micros: u32, at: u64, end: u64) -> Vec<u8> {
        let mut h: Vec<u8> = Vec::with_capacity(HEAD);
        let words = |h: &mut Vec<u8>, v: &[u32]| v.iter().for_each(|x| h.extend(x.to_le_bytes()));
        h.extend(b"RIFF");
        words(&mut h, &[(end - 8) as u32]);
        h.extend(b"AVI LIST");
        words(&mut h, &[192]);
        h.extend(b"hdrlavih");
        words(
            &mut h,
            &[
                56,
                micros,
                0,
                0,
                0x10,
                n,
                0,
                1,
                self.biggest,
                self.width,
                self.height,
                0,
                0,
                0,
                0,
            ],
        );
        h.extend(b"LIST");
        words(&mut h, &[116]);
        h.extend(b"strlstrh");
        words(&mut h, &[56]);
        h.extend(b"vidsMJPG");
        words(
            &mut h,
            &[
                0,
                0,
                0,
                micros,
                1_000_000,
                0,
                n,
                self.biggest,
                u32::MAX,
                0,
                0,
            ],
        );
        h.extend((self.width as u16).to_le_bytes());
        h.extend((self.height as u16).to_le_bytes());
        h.extend(b"strf");
        words(&mut h, &[40, 40, self.width, self.height, 1 | 24 << 16]);
        h.extend(b"MJPG");
        words(&mut h, &[self.width * self.height * 3, 0, 0, 0, 0]);
        h.extend(b"LIST");
        words(&mut h, &[(at - (HEAD as u64 - 4)) as u32]);
        h.extend(b"movi");
        debug_assert_eq!(h.len(), HEAD);
        h
    }

    /// Writes the index and the head, with the speed the frames really came at.
    pub fn finish(mut self, seconds: f64) -> io::Result<()> {
        let n = self.index.len() as u32;
        let micros = if n > 0 {
            (seconds * 1e6 / f64::from(n)).clamp(1.0, 1e7) as u32
        } else {
            33_333
        };
        let mut idx = Vec::with_capacity(self.index.len() * 16 + 8);
        idx.extend(b"idx1");
        idx.extend((n * 16).to_le_bytes());
        for (at, len) in &self.index {
            idx.extend(b"00dc");
            idx.extend(0x10u32.to_le_bytes());
            idx.extend(at.to_le_bytes());
            idx.extend(len.to_le_bytes());
        }
        self.file.write_all(&idx)?;
        let end = self.at + idx.len() as u64;

        let h = self.head(n, micros, self.at, end);
        self.file.seek(SeekFrom::Start(0))?;
        self.file.write_all(&h)?;
        self.file.sync_all()
    }
}
