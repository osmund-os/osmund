//! Listening: only when asked, until the words end. The sound goes to a speech engine that its owner chose,
//! and is deleted. No engine comes with OSmund.
//!
//! An engine is a program in `/usr/lib/osmund/speech`: a WAV file (16 kHz, one channel) on its stdin, the
//! words on its stdout. The owner's own computer is the other way, over Tailscale.

use std::fs;
use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError};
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

/// Records until the words end, `finish` is set, or Stop. `hear` gets the loudness a few times a second.
pub fn record(work: &Work, finish: &AtomicBool, hear: &mut dyn FnMut(f32)) -> Result<Vec<u8>> {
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
    let (tell, frames) = channel();
    thread::spawn(move || {
        let mut b = vec![0; FRAME * 2];
        while from.read_exact(&mut b).is_ok() && tell.send(b.clone()).is_ok() {}
    });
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
            return said("The speech engine failed. You can type instead");
        }
        String::from_utf8_lossy(&r.out).into_owned()
    };
    let text = one_line(&text, 600);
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
    use std::io::Write;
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
