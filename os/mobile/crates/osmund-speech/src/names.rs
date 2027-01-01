//! Names the owner is likely to say, as the pieces the model spells them with, and the pieces themselves.
//!
//! A guess that is spelling a name gets `HELP` for each piece. If the name isn't finished, it all comes back off,
//! so half a name never wins on help alone.

use std::collections::HashMap;
use std::io::Result;

use crate::weights::{wrong, Weights};

pub const NOWHERE: u32 = 0;
/// More than this many and they would pull at everything
pub const MOST: usize = 600;

pub struct Pieces {
    text: Vec<Vec<u8>>,
    find: HashMap<Vec<u8>, u32>,
    /// Two pieces that become one, and how early that is done
    joins: HashMap<(u32, u32), (u32, u32)>,
}

impl Pieces {
    pub fn open(w: &Weights) -> Result<Self> {
        let mut b = w.raw("spelling")?;
        let mut text = Vec::new();
        while let Some((n, rest)) = b.split_first() {
            let t = rest
                .get(..usize::from(*n))
                .ok_or_else(|| wrong("spelling"))?;
            text.push(t.to_vec());
            b = &rest[usize::from(*n)..];
        }
        let joins = w.raw("joins")?.as_chunks::<12>().0;
        let find = text.iter().enumerate().rev();
        #[allow(clippy::cast_possible_truncation)]
        Ok(Self {
            // The single bytes come first in the list and are for letters that have no piece of their own
            find: find.map(|(i, t)| (t.clone(), i as u32)).collect(),
            joins: joins
                .iter()
                .enumerate()
                .map(|(i, j)| {
                    let n = |k: usize| u32::from_le_bytes([j[k], j[k + 1], j[k + 2], j[k + 3]]);
                    ((n(0), n(4)), (i as u32, n(8)))
                })
                .collect(),
            text,
        })
    }

    pub fn say(&self, pieces: &[u32]) -> String {
        let b: Vec<u8> = pieces
            .iter()
            .filter(|p| **p > 2)
            .filter_map(|p| self.text.get(*p as usize))
            .flatten()
            .copied()
            .collect();
        String::from_utf8_lossy(&b).trim().to_string()
    }

    /// How the model spells this after a space.
    pub fn spell(&self, words: &str) -> Vec<u32> {
        let mut p: Vec<u32> = Vec::new();
        let mut buf = [0; 4];
        for c in std::iter::once(' ').chain(words.trim().chars()) {
            let s = c.encode_utf8(&mut buf).as_bytes();
            match self.letter(s) {
                Some(n) => p.push(n),
                None => p.extend(s.iter().map(|b| u32::from(*b) + 3)),
            }
        }
        loop {
            let join = p
                .windows(2)
                .enumerate()
                .filter_map(|(i, w)| self.joins.get(&(w[0], w[1])).map(|j| (j.0, i, j.1)))
                .min();
            let Some((_, i, to)) = join else { return p };
            p[i] = to;
            p.remove(i + 1);
        }
    }

    fn letter(&self, s: &[u8]) -> Option<u32> {
        // `find` holds the lowest number for a text, which for one byte is the byte piece
        let n = *self.find.get(s)?;
        if (3..259).contains(&n) {
            return (259..self.text.len())
                .find(|i| self.text[*i] == s)
                .and_then(|i| u32::try_from(i).ok());
        }
        Some(n)
    }
}

#[derive(Default)]
struct Spot {
    next: Vec<(u32, u32)>,
    keys: Vec<u32>,
    /// Help given since the last whole name
    owed: f32,
    whole: bool,
}

pub struct Names {
    spots: Vec<Spot>,
    help: f32,
    /// Less likely than this (as a logarithm) and a piece isn't helped
    pub least: f32,
}

impl Names {
    pub fn new<'a>(p: &Pieces, names: impl IntoIterator<Item = &'a str>, help: f32) -> Self {
        let mut all = Self {
            spots: vec![Spot::default()],
            help,
            least: -9.0,
        };
        for n in names
            .into_iter()
            .filter(|n| n.chars().any(char::is_alphabetic))
            .take(MOST)
        {
            let mut at = 0_usize;
            for piece in p.spell(n) {
                let found = all.spots[at]
                    .next
                    .iter()
                    .find(|x| x.0 == piece)
                    .map(|x| x.1 as usize);
                at = found.unwrap_or_else(|| {
                    let new = all.spots.len();
                    let owed = if all.spots[at].whole {
                        help
                    } else {
                        all.spots[at].owed + help
                    };
                    all.spots.push(Spot {
                        owed,
                        ..Spot::default()
                    });
                    #[allow(clippy::cast_possible_truncation)]
                    all.spots[at].next.push((piece, new as u32));
                    all.spots[at].keys.push(piece);
                    new
                });
            }
            if at != 0 {
                all.spots[at].whole = true;
            }
        }
        all
    }

    pub fn none() -> Self {
        Self {
            spots: vec![Spot::default()],
            help: 0.0,
            least: 0.0,
        }
    }

    fn debt(&self, at: u32) -> f32 {
        let s = &self.spots[at as usize];
        if s.whole {
            0.0
        } else {
            s.owed
        }
    }

    /// Where `piece` leads from `at`, and what that changes the score by.
    pub fn follow(&self, at: u32, piece: u32) -> (u32, f32) {
        let next = |at: u32| {
            self.spots[at as usize]
                .next
                .iter()
                .find(|n| n.0 == piece)
                .map(|n| n.1)
        };
        if let Some(n) = next(at) {
            return (n, self.help);
        }
        let back = -self.debt(at);
        next(NOWHERE).map_or((NOWHERE, back), |n| (n, back + self.help))
    }

    /// The words end here.
    pub fn over(&self, at: u32) -> (u32, f32) {
        (NOWHERE, -self.debt(at))
    }

    pub fn could_be(&self, at: u32) -> &[u32] {
        &self.spots[at as usize].keys
    }
}
