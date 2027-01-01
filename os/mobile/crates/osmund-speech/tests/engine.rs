//! The engine against numbers from the published network (`data/make.py`), on a tiny model with random weights.
//! The real model is compared the same way in docs/SPEECH.md.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::Ordering;

use osmund_speech::front::{Bands, Tail};
use osmund_speech::{wav, Engine, Saying, Stop};

fn data() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data")
}

fn model(name: &str, float: bool) -> Engine {
    let to = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let mut c = Command::new(env!("CARGO_BIN_EXE_osmund-speech-convert"));
    c.arg(data()).arg(&to);
    if float {
        c.args(["en", "float"]);
    }
    assert!(c.status().unwrap().success());
    Engine::open(&to).unwrap()
}

fn sound() -> Vec<f32> {
    wav::samples(&std::fs::read(data().join("sound")).unwrap())
}

fn floats(name: &str) -> Vec<f32> {
    let b = std::fs::read(data().join(name)).unwrap();
    b.as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect()
}

/// The largest difference between two lists
fn off(a: &[f32], b: &[f32]) -> f32 {
    assert_eq!(a.len(), b.len());
    a.iter()
        .zip(b)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0, f32::max)
}

#[test]
fn the_same_numbers_as_the_published_network() {
    for (float, most) in [(true, 0.0005), (false, 0.1)] {
        let e = model(if float { "float" } else { "small" }, float);
        for (name, live) in [("whole", false), ("live", true)] {
            let d = off(
                &e.scores(&floats("bands"), &[1, 7, 20], live),
                &floats(name),
            );
            assert!(d < most, "{name}, float {float}: {d}");
        }
    }
}

#[test]
fn loudness_as_kaldi_measures_it_however_the_sound_comes_in() {
    let (b, x) = (Bands::default(), sound());
    let whole = b.hear(&mut Tail::default(), &x, true);
    assert!(off(&whole, &floats("bands")) < 0.01);
    for size in [1, 159, 400, 5000] {
        let mut t = Tail::default();
        let mut all: Vec<f32> = x
            .chunks(size)
            .flat_map(|p| b.hear(&mut t, p, false))
            .collect();
        all.extend(b.hear(&mut t, &[], true));
        assert!(off(&all, &whole) < 1e-6, "{size}");
    }
}

#[test]
fn live_words_don_t_depend_on_how_the_sound_is_cut() {
    let e = model("cut", false);
    let (x, stop) = (sound(), Stop::default());
    let said = |size: usize| {
        let mut s = Saying::default();
        x.chunks(size)
            .map(|p| {
                s.hear(p);
                s.so_far(&e, &stop).unwrap()
            })
            .last()
            .unwrap()
    };
    let whole = said(x.len());
    assert!(!whole.is_empty());
    for size in [320, 1234, 7000] {
        assert_eq!(said(size), whole, "{size}");
    }
}

#[test]
fn stop_ends_it() {
    let e = model("stop", false);
    let stop = Stop::default();
    stop.store(true, Ordering::Relaxed);
    assert_eq!(e.words(&sound(), &e.names([], 0.0), 2, &stop), None);
    let mut s = Saying::default();
    s.hear(&sound());
    assert_eq!(s.so_far(&e, &stop), None);
    // Nothing at all, and next to nothing, are not a problem
    let none = e.names([], 0.0);
    for n in [0, 1, 200, 3000] {
        assert!(e.words(&vec![0.1; n], &none, 4, &Stop::default()).is_some());
    }
}

#[test]
fn names_are_spelled_as_the_model_does_and_pull_their_way() {
    let e = model("names", false);
    // In the order the pieces are numbered: ab, then _ab, then cd, then all of it
    assert_eq!(e.pieces.spell("abcd"), Some(vec![8]));
    assert_eq!(e.pieces.spell("ab9"), None);
    let p = e.pieces.spell("ab cd").unwrap();
    assert_eq!(e.pieces.say(&p), "ab cd");
    let n = e.names(["abcd"], 2.0);
    let (at, help) = n.follow(0, 8);
    assert!((help - 2.0).abs() < 1e-6);
    // A whole name keeps its help; half of one gives it back
    assert!(n.over(at).1.abs() < 1e-6);
    let n = e.names(["ab cd"], 2.0);
    let (at, _) = n.follow(0, p[0]);
    assert!((n.follow(at, 20).1 + 2.0).abs() < 1e-6);
}
