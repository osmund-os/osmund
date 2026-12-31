//! Plays a sound file with pw-play. Call recordings are plain WAV, so for those we send the sound
//! ourselves and can go to any place in it. Others play from the start and can be paused.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Instant;

use rustix::process::{kill_process, Pid, Signal};

/// Where the sound is in a WAV file.
#[derive(Debug, PartialEq)]
pub struct Wav {
    pub rate: u32,
    pub channels: u16,
    pub format: &'static str,
    frame: u64,
    from: u64,
    size: u64,
}

impl Wav {
    pub fn read(path: &Path) -> Option<Self> {
        let mut f = File::open(path).ok()?;
        let all = f.metadata().ok()?.len();
        let mut head = [0; 12];
        f.read_exact(&mut head).ok()?;
        if &head[..4] != b"RIFF" || &head[8..] != b"WAVE" {
            return None;
        }
        let mut shape = None;
        for _ in 0..64 {
            let mut top = [0; 8];
            f.read_exact(&mut top).ok()?;
            let size = u64::from(u32::from_le_bytes(top[4..].try_into().ok()?));
            let at = f.stream_position().ok()?;
            match &top[..4] {
                b"fmt " => {
                    let mut b = [0; 16];
                    f.read_exact(&mut b).ok()?;
                    let two = |i: usize| u16::from_le_bytes([b[i], b[i + 1]]);
                    let format = match (two(0), two(14)) {
                        (1 | 0xfffe, 16) => "s16",
                        (1 | 0xfffe, 24) => "s24",
                        (1, 32) => "s32",
                        (3, 32) => "f32",
                        _ => return None,
                    };
                    let rate = u32::from_le_bytes(b[4..8].try_into().ok()?);
                    shape = Some((format, two(2), rate, u64::from(two(12))));
                }
                b"data" => {
                    let (format, channels, rate, frame) = shape?;
                    if rate == 0 || channels == 0 || frame == 0 {
                        return None;
                    }
                    let left = all.saturating_sub(at);
                    // One that was cut short, or is still being written, says 0
                    let size = if size == 0 { left } else { size.min(left) };
                    return Some(Self {
                        rate,
                        channels,
                        format,
                        frame,
                        from: at,
                        size,
                    });
                }
                _ => {}
            }
            f.seek(SeekFrom::Start(at + size + size % 2)).ok()?;
        }
        None
    }

    pub fn seconds(&self) -> f64 {
        (self.size / self.frame) as f64 / f64::from(self.rate)
    }

    fn at(&self, seconds: f64) -> u64 {
        let frames = (seconds.max(0.0) * f64::from(self.rate)) as u64;
        self.from + (frames * self.frame).min(self.size)
    }
}

pub struct Player {
    pub path: PathBuf,
    wav: Option<Wav>,
    child: Option<Child>,
    /// How far it was when it last started, and when that was
    at: f64,
    since: Option<Instant>,
}

impl Player {
    pub fn start(path: &Path) -> Result<Self, String> {
        let mut p = Self {
            path: path.into(),
            wav: Wav::read(path),
            child: None,
            at: 0.0,
            since: None,
        };
        p.play()?;
        Ok(p)
    }

    pub fn length(&self) -> f64 {
        self.wav.as_ref().map_or(0.0, Wav::seconds)
    }

    pub fn seeks(&self) -> bool {
        self.wav.is_some()
    }

    pub fn playing(&self) -> bool {
        self.since.is_some()
    }

    pub fn position(&self) -> f64 {
        let at = self.at + self.since.map_or(0.0, |s| s.elapsed().as_secs_f64());
        if self.wav.is_some() {
            at.min(self.length())
        } else {
            at
        }
    }

    pub fn play(&mut self) -> Result<(), String> {
        if self.playing() {
            return Ok(());
        }
        if self.wav.is_none() && self.signal(Signal::CONT) {
            self.since = Some(Instant::now());
            return Ok(());
        }
        if self.wav.is_some() && self.at >= self.length() - 0.05 {
            self.at = 0.0;
        }
        let mut c = Command::new("pw-play");
        c.stdout(Stdio::null()).stderr(Stdio::null());
        let no = |_| "This phone can't play sound now".to_string();
        if let Some(w) = &self.wav {
            let (rate, channels) = (w.rate.to_string(), w.channels.to_string());
            c.args([
                "--raw",
                "--rate",
                &rate,
                "--channels",
                &channels,
                "--format",
                w.format,
                "-",
            ]);
            let mut from =
                File::open(&self.path).map_err(|_| "This file can't be opened".to_string())?;
            let start = w.at(self.at);
            from.seek(SeekFrom::Start(start)).map_err(no)?;
            let mut from = from.take(w.from + w.size - start);
            let mut child = c.stdin(Stdio::piped()).spawn().map_err(no)?;
            if let Some(mut to) = child.stdin.take() {
                // Ends by itself when the player does
                std::thread::spawn(move || io::copy(&mut from, &mut to));
            }
            self.child = Some(child);
        } else {
            c.arg(&self.path).stdin(Stdio::null());
            self.at = 0.0;
            self.child = Some(c.spawn().map_err(no)?);
        }
        self.since = Some(Instant::now());
        Ok(())
    }

    pub fn pause(&mut self) {
        self.at = self.position();
        self.since = None;
        if self.wav.is_some() {
            self.end();
        } else {
            self.signal(Signal::STOP);
        }
    }

    pub fn seek(&mut self, seconds: f64) -> Result<(), String> {
        if self.wav.is_none() {
            return Ok(());
        }
        let on = self.playing();
        self.pause();
        self.at = seconds.clamp(0.0, self.length());
        if on {
            self.play()
        } else {
            Ok(())
        }
    }

    /// Notices the end. `Some(false)` when the player gave up.
    pub fn ended(&mut self) -> Option<bool> {
        let done = self.child.as_mut()?.try_wait().ok()??;
        self.child = None;
        self.at = 0.0;
        self.since = None;
        Some(done.success())
    }

    fn signal(&self, what: Signal) -> bool {
        let id = self
            .child
            .as_ref()
            .and_then(|c| Pid::from_raw(c.id() as i32));
        id.is_some_and(|id| kill_process(id, what).is_ok())
    }

    fn end(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.end();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recording_knows_its_length_and_its_places() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("a.wav");
        let mut b = b"RIFF\0\0\0\0WAVELIST\x03\0\0\0abc\0fmt \x10\0\0\0".to_vec();
        b.extend([1, 0, 2, 0]);
        b.extend(16_000_u32.to_le_bytes());
        b.extend(64_000_u32.to_le_bytes());
        b.extend([4, 0, 16, 0]);
        b.extend(b"data");
        b.extend(0_u32.to_le_bytes());
        let from = b.len() as u64;
        b.extend(vec![0; 128_000]);
        std::fs::write(&f, &b).unwrap();
        let w = Wav::read(&f).unwrap();
        assert_eq!(
            (w.rate, w.channels, w.format, w.seconds()),
            (16_000, 2, "s16", 2.0)
        );
        assert_eq!(
            (w.at(1.0), w.at(9.0), w.at(-1.0)),
            (from + 64_000, from + 128_000, from)
        );
        std::fs::write(&f, &b[..30]).unwrap();
        assert_eq!(Wav::read(&f), None);
    }
}
