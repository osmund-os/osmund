//! A picture of an app: made smaller, with the private parts painted over, before it goes anywhere.

use std::fmt::Write as _;

use osmund_camera::{develop, jpeg, png};

use super::glass::Rect;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Picture {
    pub width: usize,
    pub height: usize,
    /// Three bytes a dot
    pub rgb: Vec<u8>,
}

/// What private parts are painted with: a grey that no app is
const COVER: [u8; 3] = [72, 74, 80];
const RING: [u8; 3] = [255, 92, 40];

impl Picture {
    /// Adds a line of the compositor's dots, one in `every`. `None` when it is a kind we don't know.
    pub fn add_line(&mut self, line: &[u8], format: u32, every: usize) -> Option<()> {
        // XRGB and ARGB have blue first in memory; XBGR and ABGR red
        let red_first = match format {
            0 | 1 => false,
            0x3432_4258 | 0x3432_4241 => true,
            _ => return None,
        };
        let was = self.rgb.len();
        for d in line.as_chunks::<4>().0.iter().step_by(every.max(1)) {
            self.rgb.extend(if red_first {
                [d[0], d[1], d[2]]
            } else {
                [d[2], d[1], d[0]]
            });
        }
        self.width = (self.rgb.len() - was) / 3;
        self.height += 1;
        Some(())
    }

    /// Smaller, each new dot the middle of the old ones it covers. Never larger.
    pub fn shrunk(&self, width: usize) -> Self {
        if width >= self.width || width == 0 {
            return self.clone();
        }
        let height = (self.height * width / self.width).max(1);
        let mut rgb = Vec::with_capacity(width * height * 3);
        for y in 0..height {
            let (y0, y1) = (
                y * self.height / height,
                ((y + 1) * self.height / height).max(y * self.height / height + 1),
            );
            for x in 0..width {
                let (x0, x1) = (
                    x * self.width / width,
                    ((x + 1) * self.width / width).max(x * self.width / width + 1),
                );
                let mut sum = [0u32; 3];
                for sy in y0..y1 {
                    let line = &self.rgb[(sy * self.width + x0) * 3..(sy * self.width + x1) * 3];
                    for d in line.as_chunks::<3>().0 {
                        for (s, v) in sum.iter_mut().zip(d) {
                            *s += u32::from(*v);
                        }
                    }
                }
                let n = ((y1 - y0) * (x1 - x0)) as u32;
                rgb.extend(sum.map(|s| (s / n) as u8));
            }
        }
        Self { width, height, rgb }
    }

    /// The part inside `r`, in this picture's own dots.
    pub fn part(&self, r: Rect) -> Self {
        let [x0, y0, x1, y1] = self.inside(r);
        let mut rgb = Vec::with_capacity((x1 - x0) * (y1 - y0) * 3);
        for y in y0..y1 {
            rgb.extend(&self.rgb[(y * self.width + x0) * 3..(y * self.width + x1) * 3]);
        }
        Self {
            width: x1 - x0,
            height: y1 - y0,
            rgb,
        }
    }

    fn inside(&self, r: Rect) -> [usize; 4] {
        let clip = |v: i32, most: usize| usize::try_from(v).unwrap_or(0).min(most);
        let (x0, y0) = (clip(r[0], self.width), clip(r[1], self.height));
        [
            x0,
            y0,
            clip(r[0].saturating_add(r[2]), self.width).max(x0),
            clip(r[1].saturating_add(r[3]), self.height).max(y0),
        ]
    }

    fn paint(&mut self, r: Rect, with: [u8; 3]) {
        let [x0, y0, x1, y1] = self.inside(r);
        for y in y0..y1 {
            for d in self.rgb[(y * self.width + x0) * 3..(y * self.width + x1) * 3]
                .as_chunks_mut::<3>()
                .0
            {
                d.copy_from_slice(&with);
            }
        }
    }

    /// Paints over a private part.
    pub fn cover(&mut self, r: Rect) {
        self.paint(r, COVER);
    }

    /// A line around something, for the person to see what is meant.
    pub fn ring(&mut self, r: Rect, thick: i32) {
        let [x, y, w, h] = r;
        self.paint([x, y, w, thick], RING);
        self.paint([x, y + h - thick, w, thick], RING);
        self.paint([x, y, thick, h], RING);
        self.paint([x + w - thick, y, thick, h], RING);
    }

    /// How much of it is different, from 0 to 1. A dot counts when its light changed enough to see.
    pub fn differs(&self, other: &Self) -> f32 {
        if (self.width, self.height) != (other.width, other.height) || self.rgb.is_empty() {
            return 1.0;
        }
        let light = |d: &[u8]| i32::from(d[0]) + 2 * i32::from(d[1]) + i32::from(d[2]);
        let n = self
            .rgb
            .as_chunks::<3>()
            .0
            .iter()
            .zip(other.rgb.as_chunks::<3>().0)
            .filter(|(a, b)| (light(&a[..]) - light(&b[..])).abs() > 48)
            .count();
        n as f32 / (self.width * self.height) as f32
    }

    fn developed(&self) -> develop::Picture {
        develop::Picture {
            width: self.width,
            height: self.height,
            rgb: self.rgb.clone(),
        }
    }

    pub fn jpeg(&self) -> Option<Vec<u8>> {
        jpeg::encode(&self.developed(), 82).ok()
    }

    /// The one kind the shell shows.
    pub fn png(&self) -> Vec<u8> {
        png::encode(&self.developed())
    }

    /// What it costs to have Claude look at it, in tokens: one for each 28 by 28 dots, part ones too.
    pub fn tokens(&self) -> usize {
        self.width.div_ceil(28) * self.height.div_ceil(28)
    }
}

pub fn base64(b: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let n = u32::from(c[0]) << 16
            | u32::from(*c.get(1).unwrap_or(&0)) << 8
            | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= c.len() {
                out.push(char::from(LETTERS[(n >> (18 - 6 * i) & 63) as usize]));
            } else {
                let _ = out.write_char('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn board(w: usize, h: usize) -> Picture {
        Picture {
            width: w,
            height: h,
            rgb: (0..w * h).flat_map(|i| [(i % 251) as u8; 3]).collect(),
        }
    }

    #[test]
    fn letters_for_bytes() {
        for (b, t) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
        ] {
            assert_eq!(base64(b.as_bytes()), t);
        }
    }

    #[test]
    fn a_cover_hides_and_only_there() {
        let mut p = board(40, 20);
        let was = p.clone();
        p.cover([10, 5, 8, 4]);
        assert!(p.part([10, 5, 8, 4]).rgb.chunks(3).all(|d| d == COVER));
        assert_eq!(p.part([0, 0, 10, 20]), was.part([0, 0, 10, 20]));
        // Parts that hang over the edge, or are nowhere, do no harm
        for r in [
            [-5, -5, 9, 9],
            [38, 18, 90, 90],
            [500, 500, 5, 5],
            [i32::MAX, 0, i32::MAX, 5],
        ] {
            p.cover(r);
            let _ = p.part(r);
        }
        assert!(was.differs(&p) > 0.0 && was.differs(&was) == 0.0);
        assert_eq!(was.differs(&board(41, 20)), 1.0);
    }

    #[test]
    fn half_the_size() {
        let p = board(480, 944).shrunk(240);
        assert_eq!((p.width, p.height), (240, 472));
        assert_eq!(p.rgb.len(), 240 * 472 * 3);
        assert_eq!(p.tokens(), 9 * 17);
        assert!(p.jpeg().is_some());
    }

    #[test]
    fn dots_from_the_compositor() {
        let lines = [[1, 2, 3, 0, 4, 5, 6, 0], [7, 8, 9, 0, 1, 1, 1, 0]];
        let of = |format, every| {
            let mut p = Picture::default();
            for l in &lines {
                p.add_line(l, format, every)?;
            }
            Some(p)
        };
        let p = of(1, 1).unwrap();
        assert_eq!((p.width, p.height), (2, 2));
        assert_eq!(p.rgb, [3, 2, 1, 6, 5, 4, 9, 8, 7, 1, 1, 1]);
        assert_eq!(of(0x3432_4258, 2).unwrap().rgb, [1, 2, 3, 7, 8, 9]);
        assert!(of(77, 1).is_none());
    }
}
