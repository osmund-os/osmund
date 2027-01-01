//! How often a word comes out right, tapped and swiped, by a pretend finger that misses by the same amount both
//! ways. A pretend finger is not a real one: this only says which is worth trying, and which got worse.

use std::time::Duration;

use osmund_keys::learned::Learned;
use osmund_keys::typist::{Act, Field, Settings, Typist};
use osmund_keys::words::Words;

const TEXT: &str = "hello are you coming to the party tonight i think it would be really nice to see everyone again \
    could you bring some bread and milk when you come home please the train is running late so i will be there around \
    seven thank you for the lovely flowers they made my whole week better we should go for a walk in the park tomorrow \
    if the weather stays dry my sister has started a new job at the hospital and she loves it can we talk about the \
    holiday this evening because i need to book the hotel soon have you finished reading that book yet the meeting has \
    been moved to thursday morning please let me know if that works for you i left my keys on the kitchen table again \
    what time does the shop close on sunday the children are playing outside in the garden with their friends happy \
    birthday hope you have a wonderful day sorry i missed your call i was driving just wanted to check that everything \
    is alright with your mother dinner will be ready in about twenty minutes there is a problem with the computer at work";

/// A repeatable stand-in for chance
struct Dice(u64);
impl Dice {
    fn roll(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }
    fn miss(&mut self, by: f32) -> f32 {
        by * (-2.0 * self.roll().max(1e-6).ln()).sqrt()
            * (std::f32::consts::TAU * self.roll()).cos()
    }
}

fn main() {
    let keys: Vec<(char, f32, f32)> = [
        ("qwertyuiop", 24.0, 0.0),
        ("asdfghjkl", 48.0, 56.0),
        ("zxcvbnm", 96.0, 112.0),
    ]
    .iter()
    .flat_map(|(row, x, y)| {
        row.chars()
            .enumerate()
            .map(move |(i, c)| (c, x + 48.0 * i as f32, *y))
    })
    .collect();
    let at = |c: char| keys.iter().find(|k| k.0 == c).map(|k| (k.1, k.2)).unwrap();
    let nearest = |p: (f32, f32)| {
        keys.iter()
            .min_by(|a, b| {
                (a.1 - p.0)
                    .hypot(a.2 - p.1)
                    .total_cmp(&(b.1 - p.0).hypot(b.2 - p.1))
            })
            .unwrap()
            .0
    };
    let new = || {
        let mut t = Typist::new(
            Words::new(),
            Learned::default(),
            Settings {
                swipe: true,
                capitals: false,
                learning: false,
                ..Settings::default()
            },
        );
        t.enter(Field {
            known: true,
            ..Field::default()
        });
        t.ours();
        t
    };
    let does = |text: &mut String, acts: Vec<Act>| {
        for a in acts {
            if let Act::Edit { erase, text: put } = a {
                text.truncate(text.len() - erase.len());
                text.push_str(&put);
            }
        }
    };
    let words: Vec<&str> = TEXT.split_whitespace().collect();
    for miss in [6.0f32, 10.0, 13.0, 16.0] {
        let mut dice = Dice(0x9e37_79b9_7f4a_7c15);
        let (mut tapped, mut swiped, mut offered, mut all) = (0, 0, 0, 0);
        let mut slowest = Duration::ZERO;
        for _ in 0..4 {
            let (mut a, mut b) = (new(), new());
            for (n, w) in words.iter().enumerate() {
                let now = Duration::from_secs(n as u64);
                let before = if n == 0 {
                    String::new()
                } else {
                    format!("{} ", words[n.saturating_sub(3)..n].join(" "))
                };
                all += 1;
                let same = |got: &str| got.trim().to_lowercase() == *w;

                a.told(&before, "", true);
                let mut text = before.clone();
                for c in w.chars() {
                    let (x, y) = at(c);
                    let k = nearest((x + dice.miss(miss), y + dice.miss(miss)));
                    does(&mut text, a.text(&k.to_string(), now));
                }
                does(&mut text, a.text(" ", now));
                tapped += u32::from(same(&text[before.len()..]));

                // The finger aims at each letter, misses, and cuts the corners
                let aims: Vec<(f32, f32)> = w
                    .chars()
                    .map(at)
                    .map(|(x, y)| (x + dice.miss(miss), y + dice.miss(miss)))
                    .collect();
                let mut path = Vec::new();
                for pair in aims.windows(2) {
                    let steps = ((pair[0].0 - pair[1].0).hypot(pair[0].1 - pair[1].1) / 9.0)
                        .ceil()
                        .max(1.0);
                    for s in 0..steps as u32 {
                        let t = s as f32 / steps;
                        path.push((
                            pair[0].0 + (pair[1].0 - pair[0].0) * t,
                            pair[0].1 + (pair[1].1 - pair[0].1) * t,
                        ));
                    }
                }
                path.push(aims[aims.len() - 1]);
                for _ in 0..3 {
                    let was = path.clone();
                    for i in 1..path.len().saturating_sub(1) {
                        path[i] = (
                            (was[i - 1].0 + was[i].0 + was[i + 1].0) / 3.0,
                            (was[i - 1].1 + was[i].1 + was[i + 1].1) / 3.0,
                        );
                    }
                }
                b.told(&before, "", true);
                let mut text = before.clone();
                if w.len() == 1 {
                    // One letter is a tap in any case
                    does(&mut text, b.text(&nearest(aims[0]).to_string(), now));
                } else {
                    does(&mut text, b.text(&nearest(aims[0]).to_string(), now));
                    let from = std::time::Instant::now();
                    does(&mut text, b.swipe(&path, &keys, 48.0));
                    slowest = slowest.max(from.elapsed());
                    offered += u32::from(b.shown().words.iter().any(|o| same(o)));
                }
                swiped += u32::from(
                    same(&text[before.len()..])
                        || w.len() == 1 && same(&nearest(aims[0]).to_string()),
                );
            }
        }
        let share = |n: u32| 100.0 * n as f32 / all as f32;
        println!("missing by {miss:>2} of 48 points: tapped {:.1}%, swiped {:.1}% (in the strip {:.1}%), slowest swipe {slowest:?}", share(tapped), share(swiped), share(offered));
    }
}
