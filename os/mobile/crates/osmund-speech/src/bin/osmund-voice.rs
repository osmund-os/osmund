#![forbid(unsafe_code)]
//! `osmund-voice`: says what it is given on stdin. Installed as /usr/lib/osmund/voice/osmund. Killing it, with its
//! process group, is silence at once.

use std::env;
use std::fs;
use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::process::{Child, Command, ExitCode, Stdio};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use osmund_speech::voice::{Voice, RATE, STEP};
use osmund_speech::weights::Weights;
use osmund_speech::{cores, reading};

const HELP: &str = "osmund-voice: says short texts, with a voice made on this phone.

  osmund-voice [voice] < text              says it
  osmund-voice [voice] write FILE < text   puts it in a WAV file and says nothing
  osmund-voice voices                      the voices there are
  osmund-voice bench                       how fast it is here. It makes no sound

Model: /usr/share/osmund/voice/model, or OSMUND_VOICE_MODEL.";

/// How much it varies. What the published program uses
const WARMTH: f32 = 0.3;
const QUIET: usize = RATE / 8;

fn main() -> ExitCode {
    let mut args: Vec<String> = env::args().skip(1).collect();
    let words = ["write", "voices", "bench", "help", "-h", "--help"];
    let who = if args.first().is_some_and(|a| !words.contains(&a.as_str())) {
        args.remove(0)
    } else {
        String::new()
    };
    let done = match (args.first().map(String::as_str), args.get(1)) {
        (None, _) => say(&who),
        (Some("write"), Some(f)) => write(&who, f),
        (Some("voices"), _) => weights().map(|w| println!("{}", Voice::voices(&w).join("\n"))),
        (Some("bench"), _) => bench(&who),
        _ => {
            println!("{HELP}");
            Ok(())
        }
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("osmund-voice: {e}");
            ExitCode::FAILURE
        }
    }
}

fn weights() -> io::Result<Weights> {
    Weights::open(
        &env::var_os("OSMUND_VOICE_MODEL")
            .map_or_else(|| "/usr/share/osmund/voice/model".into(), PathBuf::from),
    )
}

fn open(who: &str) -> io::Result<Voice> {
    cores::stay_on_fast();
    Voice::open(weights()?, who)
}

fn text() -> io::Result<Vec<String>> {
    let mut t = String::new();
    io::stdin().take(20_000).read_to_string(&mut t)?;
    Ok(reading::pieces(&t))
}

/// All the sound, step by step, with a breath between the pieces
fn sound<'a>(v: &'a Voice, pieces: &'a [String]) -> impl Iterator<Item = Vec<f32>> + 'a {
    let seed = env::var("OSMUND_VOICE_SEED")
        .ok()
        .and_then(|s| s.parse().ok());
    let seed = seed.unwrap_or_else(|| {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(7, |d| u64::from(d.subsec_nanos()))
    });
    pieces.iter().enumerate().flat_map(move |(i, p)| {
        let breath = (i > 0).then(|| vec![0.0; QUIET]);
        breath.into_iter().chain(v.say(p, WARMTH, seed + i as u64))
    })
}

#[allow(clippy::cast_possible_truncation)]
fn bytes(x: &[f32]) -> Vec<u8> {
    x.iter()
        .flat_map(|v| ((v.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes())
        .collect()
}

fn speaker() -> io::Result<Child> {
    Command::new("pw-cat")
        .args([
            "--playback",
            "--raw",
            "--rate",
            "24000",
            "--channels",
            "1",
            "--format",
            "s16",
            "--media-role",
            "Communication",
            "-",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| io::Error::other("the phone can't play sound yet"))
}

fn say(who: &str) -> io::Result<()> {
    let pieces = text()?;
    if pieces.is_empty() {
        return Ok(());
    }
    let v = open(who)?;
    let (mut ready, mut out): (Vec<u8>, Option<Child>) = (Vec::new(), None);
    let began = Instant::now();
    for (n, x) in (1..).zip(sound(&v, &pieces)) {
        ready.extend(bytes(&x));
        // It begins once it is ahead. On a slow or busy phone that may be when all of it is made: late, but whole
        #[allow(clippy::cast_precision_loss)]
        let ahead = n as f64 * STEP as f64 / RATE as f64 > began.elapsed().as_secs_f64() * 1.3;
        if n >= 3 && (ahead || out.is_some()) {
            play(&mut out, &mut ready)?;
        }
    }
    play(&mut out, &mut ready)?;
    if let Some(mut c) = out {
        drop(c.stdin.take());
        c.wait()?;
    }
    Ok(())
}

fn play(out: &mut Option<Child>, ready: &mut Vec<u8>) -> io::Result<()> {
    if out.is_none() {
        *out = Some(speaker()?);
    }
    if let Some(to) = out.as_mut().and_then(|c| c.stdin.as_mut()) {
        to.write_all(ready)?;
    }
    ready.clear();
    Ok(())
}

fn write(who: &str, file: &str) -> io::Result<()> {
    let pieces = text()?;
    let v = open(who)?;
    let data: Vec<u8> = sound(&v, &pieces).flat_map(|x| bytes(&x)).collect();
    let long = |n: usize| u32::try_from(n).unwrap_or(u32::MAX).to_le_bytes();
    let mut w = b"RIFF".to_vec();
    w.extend(long(data.len() + 36));
    w.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    w.extend(long(RATE));
    w.extend(long(RATE * 2));
    w.extend(b"\x02\0\x10\0data");
    w.extend(long(data.len()));
    w.extend(data);
    fs::write(file, w)
}

#[allow(clippy::cast_precision_loss)]
fn bench(who: &str) -> io::Result<()> {
    let ms = |t: Instant| t.elapsed().as_secs_f64() * 1000.0;
    let t = Instant::now();
    let v = open(who)?;
    println!("model read in     {:6.0} ms", ms(t));
    let (read, speech) = v.work();
    println!("work              {:.0} million products for each letter piece, {:.1} thousand million for a second of speech", read / 1e6, speech / 1e9);
    for text in [
        "Timer set for 10 minutes",
        "It is 14 degrees in Aberystwyth, and the rain should stop before you leave at 7:30.",
    ] {
        let pieces = reading::pieces(text);
        let t = Instant::now();
        let mut first = 0.0;
        let mut n = 0;
        for x in sound(&v, &pieces) {
            n += x.len();
            if first == 0.0 && n >= STEP * 3 {
                first = ms(t);
            }
        }
        let (all, long) = (ms(t), n as f64 / RATE as f64);
        println!("{:.1} s of speech   {first:6.0} ms until it would begin, {all:.0} ms for all: {:.0}% of the time it lasts", long, all / long / 10.0);
    }
    let status = fs::read_to_string("/proc/self/status").unwrap_or_default();
    println!(
        "most memory       {}",
        status
            .lines()
            .find_map(|l| l.strip_prefix("VmHWM:"))
            .unwrap_or("?")
            .trim()
    );
    Ok(())
}
