//! Listening: only when asked, until the words end. The sound goes to a speech engine that its owner chose,
//! and is deleted. No engine comes with OSmund.
//!
//! An engine is a program in `/usr/lib/osmund/speech`: a WAV file (16 kHz, one channel) on its stdin, the
//! words on its stdout. One with a file called `<name>.live` beside it can also give words while they are said:
//! `<name> listen` takes the plain sound and answers in lines of JSON, `so_far` and then `words`. The owner's own
//! computer is the other way, over Tailscale.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, sync_channel, Receiver, RecvTimeoutError, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::mind::curl;
use crate::run::{run, Work, STOPPED};
use crate::store::{own_computer, Places, Settings};
use crate::{one_line, said, Result};

const RATE: usize = 16_000;
const FRAME: usize = RATE / 50;
/// Nobody spoke
const WAIT: Duration = Duration::from_secs(6);
const LONGEST: Duration = Duration::from_secs(30);

/// Engines that are installed, by name.
pub fn engines(p: &Places) -> Vec<String> {
    use std::os::unix::fs::PermissionsExt;
    let mut all: Vec<String> = fs::read_dir(p.helpers.join("speech")).map_or_else(
        |_| Vec::new(),
        |d| {
            d.filter_map(|e| {
                let e = e.ok()?;
                let m = fs::metadata(e.path()).ok()?;
                (m.is_file() && m.permissions().mode() & 0o111 != 0)
                    .then(|| e.file_name().to_string_lossy().into_owned())
            })
            .filter(|n| n != "off" && n != "computer")
            .collect()
        },
    );
    all.sort();
    all
}

/// Decides when someone has spoken and stopped, from how loud each 20 ms is.
pub struct Ending {
    floor: f32,
    loud: u32,
    quiet: u32,
    pub spoke: bool,
}

impl Default for Ending {
    fn default() -> Self {
        Self {
            floor: 0.01,
            loud: 0,
            quiet: 0,
            spoke: false,
        }
    }
}

impl Ending {
    /// True when the words are over: speech, then a second without.
    pub fn hear(&mut self, level: f32) -> bool {
        // The room's own noise: down to it at once, up to it slowly
        self.floor = if level < self.floor {
            level
        } else {
            self.floor * 1.004
        }
        .clamp(0.0005, 0.05);
        if level > self.floor * 3.0 && level > 0.004 {
            self.loud += 1;
            self.quiet = 0;
        } else {
            self.quiet += 1;
            if self.quiet > 10 {
                self.loud = 0;
            }
        }
        if self.loud >= 6 {
            self.spoke = true;
        }
        self.spoke && self.quiet >= 50
    }
}

#[allow(clippy::cast_precision_loss)]
fn level(pcm: &[u8]) -> f32 {
    let n = (pcm.len() / 2).max(1) as f32;
    let sum: f32 = pcm
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| (f32::from(i16::from_le_bytes(*b)) / 32768.0).powi(2))
        .sum();
    (sum / n).sqrt()
}

pub fn wav(pcm: &[u8]) -> Vec<u8> {
    let long = |n: usize| u32::try_from(n).unwrap_or(u32::MAX).to_le_bytes();
    let mut w = Vec::with_capacity(pcm.len() + 44);
    w.extend(b"RIFF");
    w.extend(long(pcm.len() + 36));
    w.extend(b"WAVEfmt ");
    w.extend(long(16));
    w.extend([1, 0, 1, 0]);
    w.extend(long(RATE));
    w.extend(long(RATE * 2));
    w.extend([2, 0, 16, 0]);
    w.extend(b"data");
    w.extend(long(pcm.len()));
    w.extend(pcm);
    w
}

/// Whether listening could work at all, before the microphone is opened.
pub fn ready(s: &Settings, p: &Places) -> Result<()> {
    let switch = std::env::var_os("OSMUND_PRIVACY_STATE_DIR")
        .map_or_else(|| "/var/lib/osmund".into(), std::path::PathBuf::from);
    let off = fs::read(switch.join("privacy-switches.json"))
        .ok()
        .and_then(|t| serde_json::from_slice::<Value>(&t).ok());
    if off.is_some_and(|v| v["microphone"] == false) {
        return said("The microphone is switched off in quick settings");
    }
    match s.speech.as_str() {
        "off" => said("No speech engine is chosen yet. You can type instead, or choose one in Settings, Assistant"),
        "computer" if s.speech_computer.is_empty() => said("Add your computer's address for speech in Settings, Assistant"),
        "computer" => Ok(()),
        e if engines(p).iter().any(|n| n == e) => Ok(()),
        _ => said("The speech engine you chose is not installed"),
    }
}

/// The microphone, and its sound in pieces of 20 ms
fn microphone() -> Result<(Child, Receiver<Vec<u8>>)> {
    let mut c = Command::new("pw-record");
    c.args([
        "--raw",
        "--rate",
        "16000",
        "--channels",
        "1",
        "--format",
        "s16",
        "--media-role",
        "Communication",
        "-",
    ]);
    let child = c
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn();
    let Ok(mut child) = child else {
        return said("The phone can't record sound yet");
    };
    let Some(mut from) = child.stdout.take() else {
        return said("The phone can't record sound yet");
    };
    let (tell, frames) = sync_channel(100);
    thread::spawn(move || {
        let mut b = vec![0; FRAME * 2];
        while from.read_exact(&mut b).is_ok() && tell.send(b.clone()).is_ok() {}
    });
    Ok((child, frames))
}

/// Records until the words end, `finish` is set, or Stop. `hear` gets the loudness a few times a second.
pub fn record(work: &Work, finish: &AtomicBool, hear: &mut dyn FnMut(f32)) -> Result<Vec<u8>> {
    let (mut child, frames) = microphone()?;
    let (mut pcm, mut end, began) = (Vec::new(), Ending::default(), Instant::now());
    let mut n = 0_u32;
    let problem = loop {
        match frames.recv_timeout(Duration::from_millis(100)) {
            Ok(f) => {
                let l = level(&f);
                pcm.extend(f);
                n += 1;
                if n.is_multiple_of(6) {
                    hear(l);
                }
                if end.hear(l) {
                    break None;
                }
            }
            Err(RecvTimeoutError::Disconnected) => {
                break (pcm.len() < RATE / 2).then_some("The microphone gave no sound")
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
        if work.stopped() {
            break Some(STOPPED);
        }
        if finish.load(Ordering::SeqCst) || began.elapsed() > LONGEST {
            break None;
        }
        if !end.spoke && began.elapsed() > WAIT {
            break Some("I didn't hear anything");
        }
    };
    // The microphone is closed before anything else happens
    let _ = child.kill();
    let _ = child.wait();
    match problem {
        Some(p) => said(p),
        None => Ok(pcm),
    }
}

/// Whether this engine gives words while they are said
pub fn is_live(s: &Settings, p: &Places) -> bool {
    s.speech != "computer"
        && p.helpers
            .join("speech")
            .join(format!("{}.live", s.speech))
            .is_file()
}

/// What there is to show while someone speaks
pub enum Now {
    Level(f32),
    SoFar(String),
    /// The microphone is closed, and the last words are on their way
    Closed,
}

/// Ends a program when it goes out of sight, whatever happened
struct Ends(Child);

impl Drop for Ends {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Listens, shows the words as they come, and gives the final ones. The engine says when they are over.
pub fn live(
    s: &Settings,
    p: &Places,
    work: &Work,
    finish: &AtomicBool,
    show: &mut dyn FnMut(Now),
) -> Result<String> {
    let engine = Command::new(p.helpers.join("speech").join(&s.speech))
        .arg("listen")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn();
    let Ok(mut engine) = engine.map(Ends) else {
        return said("The speech engine you chose is not installed");
    };
    let (Some(mut to), Some(from)) = (engine.0.stdin.take(), engine.0.stdout.take()) else {
        return said(FAILED);
    };
    let (sound, more) = channel::<Vec<u8>>();
    thread::spawn(move || while more.recv().is_ok_and(|b| to.write_all(&b).is_ok()) {});
    let (tell, lines) = channel();
    thread::spawn(move || {
        for l in BufReader::new(from.take(1_000_000))
            .lines()
            .map_while(std::result::Result::ok)
        {
            if tell
                .send(serde_json::from_str::<Value>(&l).unwrap_or(Value::Null))
                .is_err()
            {
                break;
            }
        }
    });
    let (mic, frames) = microphone()?;
    let mut mic = Some((Ends(mic), sound));
    let (mut end, began, mut n) = (Ending::default(), Instant::now(), 0_u32);
    let mut any = false;
    let mut closed = began;
    loop {
        if work.stopped() {
            return said(STOPPED);
        }
        match lines.recv_timeout(Duration::from_millis(20)) {
            Ok(v) => {
                if let Some(t) = v["words"].as_str() {
                    return clean(t);
                }
                if let Some(t) = v["so_far"].as_str().filter(|t| !t.is_empty()) {
                    end.spoke = true;
                    show(Now::SoFar(one_line(t, 600)));
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return said(FAILED),
        }
        let Some((_, sound)) = &mic else {
            if closed.elapsed() > Duration::from_secs(10) {
                return said("It took too long");
            }
            continue;
        };
        let mut over = finish.load(Ordering::SeqCst) || began.elapsed() > LONGEST;
        // A second of it at most, and then the engine is looked at again
        for _ in 0..50 {
            match frames.try_recv() {
                Ok(f) => {
                    any = true;
                    let l = level(&f);
                    n += 1;
                    if n.is_multiple_of(6) {
                        show(Now::Level(l));
                    }
                    end.hear(l);
                    let _ = sound.send(f);
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) if any => {
                    over = true;
                    break;
                }
                Err(TryRecvError::Disconnected) => return said("The microphone gave no sound"),
            }
        }
        if !end.spoke && began.elapsed() > WAIT {
            return said("I didn't hear anything");
        }
        if over {
            // Both go: the microphone, and the way to the engine, which tells it there is no more
            mic = None;
            closed = Instant::now();
            show(Now::Closed);
        }
    }
}

const FAILED: &str = "The speech engine failed. You can type instead";

/// The words in a recording.
pub fn words(s: &Settings, p: &Places, pcm: &[u8], work: &Work) -> Result<String> {
    let sound = wav(pcm);
    let text = if s.speech == "computer" {
        let file = p.runtime.join("assistant-speech.wav");
        let out = send(&own_computer(&s.speech_computer)?, &file, &sound, work);
        let _ = fs::remove_file(&file);
        out?
    } else {
        if !engines(p).contains(&s.speech) {
            return said("The speech engine you chose is not installed");
        }
        let r = run(
            Command::new(p.helpers.join("speech").join(&s.speech)),
            sound,
            Duration::from_secs(40),
            work,
            20_000,
        )?;
        if !r.ok {
            return said(FAILED);
        }
        String::from_utf8_lossy(&r.out).into_owned()
    };
    clean(&text)
}

fn clean(text: &str) -> Result<String> {
    let text = one_line(text, 600);
    // What engines write when there was only noise
    let bare = text
        .trim_matches(|c: char| !c.is_alphanumeric())
        .to_lowercase();
    if bare.is_empty()
        || matches!(
            bare.as_str(),
            "blank_audio" | "silence" | "music" | "you" | "thanks for watching"
        )
    {
        return said("I didn't catch that");
    }
    Ok(text)
}

fn send(at: &str, file: &Path, sound: &[u8], work: &Work) -> Result<String> {
    use std::os::unix::fs::OpenOptionsExt;
    let _ = fs::remove_file(file);
    let wrote = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(file)
        .and_then(|mut f| f.write_all(sound));
    if wrote.is_err() {
        return said("The sound could not be kept long enough to send");
    }
    let form = format!("file=@{};type=audio/wav", file.display());
    let options = [
        ("form", form.as_str()),
        ("form-string", "model=whisper-1"),
        ("form-string", "language=en"),
        ("form-string", "response_format=json"),
    ];
    let (status, out) = curl(&format!("{at}/v1/audio/transcriptions"), &options, 40, work)
        .map_err(|e| {
            if e.0.is_empty() {
                crate::Problem(
                    "Your computer could not be reached for speech. You can type instead".into(),
                )
            } else {
                e
            }
        })?;
    let v: Value = serde_json::from_slice(&out).unwrap_or(Value::Null);
    match (status, v["text"].as_str()) {
        (200, Some(t)) => Ok(t.into()),
        _ => said("Your computer could not turn that into words. You can type instead"),
    }
}
