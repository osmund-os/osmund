//! The weights file, and the one operation almost all the work is: a matrix times some frames.
//!
//! The file is ours (`osmund-speech-convert` writes it) and can be used as it lies: `OSMSPCH2`, the length of the
//! description, the description in JSON, and then the numbers, each part at a multiple of 64 bytes.

use std::fs::File;
use std::io::{Error, ErrorKind, Read, Result};
use std::path::Path;

use serde_json::Value;

use crate::maths::{dot, dot_blocks, to_8_bits, BLOCK};

pub const MAGIC: &[u8; 8] = b"OSMSPCH2";
pub const ALIGN: usize = 64;
/// No file of ours is larger. A wrong length must not take all the memory.
const MOST: u64 = 2 << 30;

pub fn wrong(what: impl Into<String>) -> Error {
    Error::new(
        ErrorKind::InvalidData,
        format!("the weights file is damaged: {}", what.into()),
    )
}

pub struct Weights {
    bytes: Vec<u8>,
    data: usize,
    pub about: Value,
}

#[derive(Clone, Debug)]
enum Numbers {
    /// 8 bits each, `stride` to a row, and what one is worth in each block of each row
    Small {
        at: usize,
        stride: usize,
        steps: Vec<f32>,
    },
    Full(Vec<f32>),
}

/// A matrix with a row for each number that comes out, and perhaps something to add to each.
#[derive(Clone, Debug)]
pub struct Matrix {
    numbers: Numbers,
    pub rows: usize,
    pub cols: usize,
    plus: Option<Vec<f32>>,
}

impl Weights {
    pub fn open(path: &Path) -> Result<Self> {
        let mut f = File::open(path)?;
        let long = f.metadata()?.len();
        if long > MOST {
            return Err(wrong("too large"));
        }
        let mut bytes = Vec::with_capacity(usize::try_from(long).unwrap_or(0));
        f.by_ref().take(MOST).read_to_end(&mut bytes)?;
        Self::new(bytes)
    }

    pub fn new(bytes: Vec<u8>) -> Result<Self> {
        if bytes.get(..8) != Some(MAGIC) {
            return Err(wrong("not a speech file"));
        }
        let n = bytes
            .get(8..12)
            .and_then(|b| b.first_chunk::<4>())
            .map_or(0, |b| u32::from_le_bytes(*b) as usize);
        let about = bytes
            .get(12..12 + n)
            .and_then(|t| serde_json::from_slice(t).ok())
            .ok_or_else(|| wrong("its description"))?;
        Ok(Self {
            data: (12 + n).next_multiple_of(ALIGN),
            about,
            bytes,
        })
    }

    pub fn number(&self, name: &str) -> Result<usize> {
        self.about["sizes"][name]
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .filter(|n| (1..=1 << 20).contains(n))
            .ok_or_else(|| wrong(name))
    }

    /// Where a part is, its rows and columns, and whether it is in 8 bits
    fn part(&self, name: &str) -> Result<(usize, usize, usize, bool)> {
        let p = &self.about["parts"][name];
        let n = |i: usize| p[i].as_u64().and_then(|n| usize::try_from(n).ok());
        match (n(0), n(1), n(2), p[3].as_str()) {
            (Some(at), Some(r), Some(c), Some(kind))
                if at < self.bytes.len() && r < 1 << 24 && c < 1 << 24 =>
            {
                Ok((self.data + at, r, c, kind == "i8"))
            }
            _ => Err(wrong(name)),
        }
    }

    pub fn has(&self, name: &str) -> bool {
        self.about["parts"].get(name).is_some()
    }

    pub fn raw(&self, name: &str) -> Result<&[u8]> {
        let (at, rows, cols, _) = self.part(name)?;
        self.bytes
            .get(at..at + rows * cols)
            .ok_or_else(|| wrong(name))
    }

    fn floats_at(&self, at: usize, n: usize, name: &str) -> Result<Vec<f32>> {
        let b = self.bytes.get(at..at + n * 4).ok_or_else(|| wrong(name))?;
        Ok(b.as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b))
            .collect())
    }

    /// A row of plain numbers that has to have this length
    pub fn floats(&self, name: &str, long: usize) -> Result<Vec<f32>> {
        let (at, rows, cols, small) = self.part(name)?;
        if small || rows * cols != long {
            return Err(wrong(name));
        }
        self.floats_at(at, long, name)
    }

    pub fn matrix(&self, name: &str, rows: usize, cols: usize) -> Result<Matrix> {
        let (at, r, c, small) = self.part(&format!("{name}.weight"))?;
        if (r, c) != (rows, cols) {
            return Err(wrong(name));
        }
        let numbers = if small {
            let stride = cols.next_multiple_of(BLOCK);
            let steps = self.floats_at(
                (at + rows * stride).next_multiple_of(4),
                rows * stride / BLOCK,
                name,
            )?;
            Numbers::Small { at, stride, steps }
        } else {
            Numbers::Full(self.floats_at(at, rows * cols, name)?)
        };
        let bias = format!("{name}.bias");
        let plus = if self.about["parts"].get(&bias).is_some() {
            Some(self.floats(&bias, rows)?)
        } else {
            None
        };
        Ok(Matrix {
            numbers,
            rows,
            cols,
            plus,
        })
    }
}

impl Matrix {
    /// Every frame in `x` through the matrix. Each row of weights is read once for all of them.
    pub fn times(&self, w: &Weights, x: &[f32]) -> Vec<f32> {
        let n = x.len() / self.cols;
        let mut out = vec![0.0; n * self.rows];
        match &self.numbers {
            Numbers::Small { at, stride, steps } => {
                let blocks = stride / BLOCK;
                let (mut small, mut worth) = (
                    Vec::with_capacity(n * stride),
                    Vec::with_capacity(n * blocks),
                );
                x.chunks_exact(self.cols)
                    .for_each(|x| to_8_bits(x, &mut small, &mut worth));
                let rows = w.bytes[*at..]
                    .chunks_exact(*stride)
                    .zip(steps.chunks_exact(blocks));
                for (r, (row, steps)) in rows.take(self.rows).enumerate() {
                    for (i, (x, worth)) in small
                        .chunks_exact(*stride)
                        .zip(worth.chunks_exact(blocks))
                        .enumerate()
                    {
                        out[i * self.rows + r] = dot_blocks(row, steps, x, worth);
                    }
                }
            }
            Numbers::Full(all) => {
                for (r, row) in all.chunks_exact(self.cols).enumerate() {
                    for (i, x) in x.chunks_exact(self.cols).enumerate() {
                        out[i * self.rows + r] = dot(row, x);
                    }
                }
            }
        }
        if let Some(plus) = &self.plus {
            for o in out.chunks_exact_mut(self.rows) {
                crate::maths::add(o, plus);
            }
        }
        out
    }

    /// One row as plain numbers: how a word is looked up.
    pub fn row(&self, w: &Weights, r: usize) -> Vec<f32> {
        match &self.numbers {
            Numbers::Small { at, stride, steps } => w.bytes[at + r * stride..][..self.cols]
                .chunks(BLOCK)
                .zip(&steps[r * stride / BLOCK..])
                .flat_map(|(b, step)| b.iter().map(move |b| f32::from(b.cast_signed()) * step))
                .collect(),
            Numbers::Full(all) => all[r * self.cols..][..self.cols].to_vec(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_damaged_file_is_refused_not_believed() {
        for b in [
            &b""[..],
            b"OSMSPCH2",
            b"OSMSPCH2\xff\xff\xff\xff{}",
            b"RIFF1234",
        ] {
            assert!(Weights::new(b.to_vec()).is_err());
        }
        let about = br#"{"sizes":{"width":4},"parts":{"a.weight":[0,900000,900000,"i8"]}}"#;
        let mut b = MAGIC.to_vec();
        b.extend(u32::try_from(about.len()).unwrap().to_le_bytes());
        b.extend(about);
        b.resize(400, 0);
        let w = Weights::new(b).unwrap();
        assert_eq!(w.number("width").unwrap(), 4);
        assert!(w.number("height").is_err());
        assert!(w.matrix("a", 900_000, 900_000).is_err());
        assert!(w.raw("a.weight").is_err());
    }
}
