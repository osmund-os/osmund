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
    text: Vec<String>,
    find: HashMap<String, u32>,
}

impl Pieces {
    pub fn open(w: &Weights) -> Result<Self> {
        let all = std::str::from_utf8(w.raw("spelling")?).map_err(|_| wrong("spelling"))?;
        let text: Vec<String> = all.split('\n').map(str::to_string).collect();
        #[allow(clippy::cast_possible_truncation)]
        let find = text
            .iter()
            .enumerate()
            .filter(|t| !t.1.is_empty())
            .map(|(i, t)| (t.clone(), i as u32))
            .collect();
        Ok(Self { text, find })
    }

    /// The text. The model puts a quotation mark here and there where nobody said one, so they are left out.
    pub fn say(&self, pieces: &[u32]) -> String {
        let all: String = pieces
            .iter()
            .filter_map(|p| self.text.get(*p as usize))
            .map(String::as_str)
            .collect();
        all.replace(['"', '\u{ab}', '\u{bb}'], "")
            .trim()
            .to_string()
    }

    /// How the model spells this after a space: letters, of which the two that were joined first when the model was
    /// made are joined first. None if there is a letter it doesn't have.
    pub fn spell(&self, words: &str) -> Option<Vec<u32>> {
        let mut p = std::iter::once(' ')
            .chain(words.trim().chars())
            .map(|c| self.find.get(c.encode_utf8(&mut [0; 4]) as &str).copied())
            .collect::<Option<Vec<u32>>>()?;
        let both = |w: &[u32]| {
            let text = self.text[w[0] as usize].clone() + &self.text[w[1] as usize];
            self.find.get(&text).copied()
        };
        // The order they were made in is the order they are numbered in
        while let Some((to, i)) = p
            .windows(2)
            .enumerate()
            .filter_map(|(i, w)| Some((both(w)?, i)))
            .min()
        {
            p[i] = to;
            p.remove(i + 1);
        }
        Some(p)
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
}

impl Names {
    pub fn new<'a>(p: &Pieces, names: impl IntoIterator<Item = &'a str>, help: f32) -> Self {
        let mut all = Self {
            spots: vec![Spot::default()],
            help,
        };
        for n in names
            .into_iter()
            .filter(|n| n.chars().any(char::is_alphabetic))
            .take(MOST)
        {
            let mut at = 0_usize;
            for piece in p.spell(n).unwrap_or_default() {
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
