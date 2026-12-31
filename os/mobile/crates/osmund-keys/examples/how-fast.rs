//! How long one key takes to think about, over some ordinary typing.

use std::time::{Duration, Instant};

use osmund_keys::learned::Learned;
use osmund_keys::typist::{Field, Settings, Typist};
use osmund_keys::words::Words;

fn main() {
    let begun = Instant::now();
    let words = Words::new();
    println!("reading the lists: {:?}", begun.elapsed());
    let mut t = Typist::new(words, Learned::default(), Settings::default());
    t.enter(Field {
        known: true,
        ..Field::default()
    });
    let mut all: Vec<Duration> = Vec::new();
    for (i, c) in "Thsi is what somebody types on a phone. I dont know definately, but tomorow is anohter day ".repeat(5).chars().enumerate() {
        let from = Instant::now();
        let _ = t.text(&c.to_string(), Duration::from_millis(80 * i as u64));
        let _ = t.shown();
        all.push(from.elapsed());
    }
    all.sort();
    println!(
        "a key: usually {:?}, at worst {:?}",
        all[all.len() / 2],
        all[all.len() - 1]
    );
}
