//! The voice against numbers from the published network (`voice/make.py`), on a tiny model with random weights.

use std::path::{Path, PathBuf};
use std::process::Command;

use osmund_speech::voice::{Voice, STEP};
use osmund_speech::weights::Weights;

fn data() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/voice")
}

fn model(name: &str, float: bool) -> PathBuf {
    let to = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let mut c = Command::new(env!("CARGO_BIN_EXE_osmund-voice-convert"));
    c.arg(data()).arg(&to).arg(format!(
        "one={}",
        data().join("voice.safetensors").display()
    ));
    if float {
        c.arg("float");
    }
    assert!(c.status().unwrap().success());
    to
}

fn open(at: &Path) -> Voice {
    Voice::open(Weights::open(at).unwrap(), "one").unwrap()
}

fn floats(name: &str) -> Vec<f32> {
    let b = std::fs::read(data().join(name)).unwrap();
    b.as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect()
}

fn off(a: &[f32], b: &[f32]) -> f32 {
    assert_eq!(a.len(), b.len());
    a.iter()
        .zip(b)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0, f32::max)
}

#[test]
fn the_same_sound_as_the_published_network() {
    let v = open(&model("voice-float", true));
    // The likeliest cut, and bytes where there is no piece
    assert_eq!(v.spell("abb."), [260, 263, 262, 266]);
    assert_eq!(v.spell("a \u{e9}"), [264, 260, 4 + 0xc3, 4 + 0xa9]);
    let mut s = v.say("abb.", 0.0, 1);
    let mut sketch = Vec::new();
    while let Some(x) = s.sketch() {
        sketch.extend(x);
    }
    let d = off(&sketch, &floats("sketch"));
    assert!(d < 0.001, "{d}");
    let sound: Vec<Vec<f32>> = v.say("abb.", 0.0, 1).collect();
    assert!(sound.iter().all(|x| x.len() == STEP));
    let d = off(&[&sound[0][..], &sound[12][..]].concat(), &floats("sound"));
    assert!(d < 0.005, "{d}");
}

#[test]
fn the_same_seed_says_it_the_same_way() {
    let v = open(&model("voice-small", false));
    let say = |warmth, seed| {
        v.say("ab ab", warmth, seed)
            .take(3)
            .flatten()
            .collect::<Vec<f32>>()
    };
    assert_eq!(say(0.3, 5), say(0.3, 5));
    assert!(off(&say(0.3, 5), &say(0.3, 6)) > 0.01);
}

#[test]
fn it_writes_a_file_and_makes_no_sound() {
    let (m, out) = (
        model("voice-file", false),
        Path::new(env!("CARGO_TARGET_TMPDIR")).join("said.wav"),
    );
    let run = |args: &[&str], text: &str| {
        use std::io::Write;
        // Nothing that plays sound can be found
        let mut c = Command::new(env!("CARGO_BIN_EXE_osmund-voice"));
        let mut c = c
            .args(args)
            .env("OSMUND_VOICE_MODEL", &m)
            .env("PATH", "/nonexistent")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        c.stdin.take().unwrap().write_all(text.as_bytes()).unwrap();
        c.wait_with_output().unwrap()
    };
    assert!(run(&["one", "write", out.to_str().unwrap()], "Abba.")
        .status
        .success());
    let wav = std::fs::read(&out).unwrap();
    assert!(
        wav.starts_with(b"RIFF")
            && wav.len() > 44 + STEP * 2
            && (wav.len() - 44).is_multiple_of(STEP * 2)
    );
    assert_eq!(
        String::from_utf8(run(&["voices"], "").stdout).unwrap(),
        "one\n"
    );
    // Nothing to say is no error, and a phone that can't play says so
    assert!(run(&[], " \u{1f600} ").status.success());
    assert!(String::from_utf8(run(&[], "Abba.").stderr)
        .unwrap()
        .contains("can't play"));
}
