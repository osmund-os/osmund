//! The engine against numbers from the reference implementation (`data/make.py`), on a tiny model with random
//! weights. The real model is compared the same way in docs/SPEECH.md.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::Ordering;

use osmund_speech::{wav, Engine, Saying, Stop};

fn data() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data")
}

fn model(name: &str, float: bool) -> PathBuf {
    let to = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let mut c = Command::new(env!("CARGO_BIN_EXE_osmund-speech-convert"));
    c.arg(data()).arg(&to);
    if float {
        c.arg("float");
    }
    assert!(c.status().unwrap().success());
    to
}

fn sound() -> Vec<f32> {
    wav::samples(&std::fs::read(data().join("sound")).unwrap())
}

/// The largest difference from the reference, over every score
fn off(e: &Engine) -> f32 {
    let want: serde_json::Value =
        serde_json::from_slice(&std::fs::read(data().join("expected.json")).unwrap()).unwrap();
    let pieces: Vec<u32> = want["pieces"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p.as_u64().unwrap() as u32)
        .collect();
    let (frames, got) = e.scores(&sound(), &pieces);
    assert_eq!(frames as u64, want["frames"].as_u64().unwrap());
    let want = want["scores"].as_array().unwrap();
    assert_eq!(got.len(), want.len());
    let mut most = 0.0_f32;
    for (g, w) in got.iter().zip(want) {
        assert_eq!(g.len(), w.as_array().unwrap().len());
        for (g, w) in g.iter().zip(w.as_array().unwrap()) {
            most = most.max((g - w.as_f64().unwrap() as f32).abs());
        }
    }
    most
}

#[test]
fn the_same_numbers_as_the_reference() {
    let full = off(&Engine::open(&model("float", true)).unwrap());
    assert!(full < 0.001, "{full}");
    let small = off(&Engine::open(&model("small", false)).unwrap());
    assert!(small < 0.25, "{small}");
}

#[test]
fn in_pieces_or_all_at_once_the_words_are_the_same() {
    let e = Engine::open(&model("pieces", false)).unwrap();
    let (x, stop, names) = (sound(), Stop::default(), e.names(["ab cd"], 1.0));
    let whole = e.words(&x, &names, 3, &stop).unwrap();
    assert!(!whole.is_empty());
    for size in [1, 79, 320, 1234, 16_000] {
        let mut s = Saying::default();
        for b in x.chunks(size) {
            s.hear(&e, b);
        }
        assert_eq!(s.end(&e, &names, 3, &stop).unwrap(), whole, "{size}");
    }
}

#[test]
fn stop_ends_it() {
    let e = Engine::open(&model("stop", false)).unwrap();
    let stop = Stop::default();
    stop.store(true, Ordering::Relaxed);
    assert_eq!(e.words(&sound(), &e.names([], 0.0), 2, &stop), None);
    let mut s = Saying::default();
    s.hear(&e, &sound());
    assert_eq!(s.so_far(&e, &stop), None);
}

#[test]
fn names_are_spelled_as_the_model_does_and_pull_their_way() {
    let e = Engine::open(&model("names", false)).unwrap();
    // ▁ab + cd, joined in the order of the list; é has no piece and goes in bytes
    assert_eq!(e.pieces.spell("abcd"), [268]);
    assert_eq!(e.pieces.say(&e.pieces.spell("ab c\u{e9}")), "ab c\u{e9}");
    let n = e.names(["abcd", "ab"], 2.0);
    let first = e.pieces.spell("abcd")[0];
    let (at, help) = n.follow(0, first);
    assert!((help - 2.0).abs() < 1e-6);
    // A whole name keeps its help; half of one gives it back
    assert!(n.over(at).1.abs() < 1e-6);
    let n = e.names(["ab x"], 2.0);
    let p = e.pieces.spell("ab x");
    assert!(p.len() > 1);
    let (at, _) = n.follow(0, p[0]);
    assert!((n.follow(at, 200).1 + 2.0).abs() < 1e-6);
}
