//! Swipe typing: which word a finger drew by sliding over its letters. The way the finger went is compared with
//! the way through the middles of each likely word's keys.

type Point = (f32, f32);
/// Both ways are walked in this many even steps
const STEPS: usize = 40;

/// Where the letters are, in widths of a key
pub struct Keys(Vec<(char, Point)>);

impl Keys {
    /// From points on the screen. `wide` is the width of a letter's key
    pub fn new(keys: &[(char, f32, f32)], wide: f32) -> Self {
        Self(
            keys.iter()
                .map(|(c, x, y)| (*c, (x / wide, y / wide)))
                .collect(),
        )
    }

    fn at(&self, c: char) -> Option<Point> {
        self.0.iter().find(|k| k.0 == c).map(|k| k.1)
    }

    /// Letters near a place, with how far each is
    pub fn near(&self, p: Point, within: f32) -> Vec<char> {
        self.0
            .iter()
            .filter(|k| far(k.1, p) <= within)
            .map(|k| k.0)
            .collect()
    }

    /// The way through a word's letters, each spot once
    pub fn way(&self, word: &str) -> Option<Vec<Point>> {
        let mut way: Vec<Point> = Vec::new();
        for c in word.chars().filter(|c| *c != '\'') {
            let p = self.at(c)?;
            if way.last() != Some(&p) {
                way.push(p);
            }
        }
        (!way.is_empty()).then_some(way)
    }
}

fn far(a: Point, b: Point) -> f32 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

pub fn length(way: &[Point]) -> f32 {
    way.windows(2).map(|w| far(w[0], w[1])).sum()
}

/// The same way as evenly spaced points
fn even(way: &[Point]) -> [Point; STEPS] {
    let mut out = [way[0]; STEPS];
    let step = length(way) / (STEPS - 1) as f32;
    if step <= f32::EPSILON {
        return out;
    }
    let (mut i, mut from, mut left) = (0, way[0], step);
    for o in out.iter_mut().skip(1) {
        loop {
            let Some(to) = way.get(i + 1) else {
                *o = way[way.len() - 1];
                break;
            };
            let gap = far(from, *to);
            if gap >= left {
                let t = left / gap;
                from = (from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t);
                *o = from;
                left = step;
                break;
            }
            left -= gap;
            from = *to;
            i += 1;
        }
    }
    out
}

pub struct Drawn {
    even: [Point; STEPS],
    long: f32,
    pub first: Point,
    pub last: Point,
}

impl Drawn {
    pub fn new(points: &[(f32, f32)], wide: f32) -> Option<Self> {
        let way: Vec<Point> = points.iter().map(|p| (p.0 / wide, p.1 / wide)).collect();
        let (first, last) = (*way.first()?, *way.last()?);
        Some(Self {
            even: even(&way),
            long: length(&way),
            first,
            last,
        })
    }

    /// How unlike a word's way this is: the mean distance in key widths, the ends counting for more
    pub fn unlike(&self, way: &[Point]) -> f32 {
        let long = length(way);
        // A way much shorter or longer than was drawn is another word
        let stretch = (self.long - long).abs() / (1.0 + self.long.max(long));
        if stretch > 0.6 {
            return f32::MAX;
        }
        let other = even(way);
        let mean = self
            .even
            .iter()
            .zip(&other)
            .map(|(a, b)| far(*a, *b))
            .sum::<f32>()
            / STEPS as f32;
        // Every letter should have been passed; the furthest one says most
        let missed = way
            .iter()
            .map(|k| {
                self.even
                    .iter()
                    .map(|p| far(*k, *p))
                    .fold(f32::MAX, f32::min)
            })
            .fold(0.0, f32::max);
        let ends = far(self.even[0], other[0]) + far(self.even[STEPS - 1], other[STEPS - 1]);
        mean + 0.5 * missed + 0.25 * ends + 1.2 * stretch
    }
}
