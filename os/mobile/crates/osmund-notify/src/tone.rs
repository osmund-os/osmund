//! The sound of a notification: two soft notes made here, as loud as the ringer, played by what already plays
//! sound on this phone. Silent means silent.

use std::env;
use std::f64::consts::TAU;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

const RATE: u32 = 16_000;

pub struct Tone {
    folder: PathBuf,
    volume: PathBuf,
    playing: Option<Child>,
}

impl Tone {
    pub fn new(folder: &Path, volume: &Path) -> Self {
        Self {
            folder: folder.into(),
            volume: volume.into(),
            playing: None,
        }
    }

    /// Ears hear small steps at the quiet end, so the level is squared.
    fn loudness(&self) -> f64 {
        if self.volume.join("silent").exists() {
            return 0.0;
        }
        let level = fs::read_to_string(self.volume.join("ringer"))
            .ok()
            .and_then(|t| t.trim().parse::<u32>().ok());
        (f64::from(level.unwrap_or(70).min(100)) / 100.0).powi(2)
    }

    /// True if it was begun. One at a time: a player that hangs is not joined by more.
    pub fn play(&mut self) -> bool {
        self.tidy();
        let loud = self.loudness();
        let path = self.folder.join("notify.wav");
        if loud <= 0.0
            || self.playing.is_some()
            || (!path.exists() && fs::write(&path, wav()).is_err())
        {
            return false;
        }
        let player = env::var_os("OSMUND_NOTIFY_PLAYER").unwrap_or_else(|| "pw-play".into());
        self.playing = Command::new(player)
            .args([
                "--media-role",
                "Notification",
                &format!("--volume={loud:.3}"),
            ])
            .arg(&path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok();
        self.playing.is_some()
    }

    /// Clears away a player that is done. True while one still plays.
    pub fn tidy(&mut self) -> bool {
        if let Some(c) = &mut self.playing {
            if !matches!(c.try_wait(), Ok(None)) {
                self.playing = None;
            }
        }
        self.playing.is_some()
    }
}

fn wav() -> Vec<u8> {
    let mut sound: Vec<i16> = Vec::new();
    for (seconds, tone) in [(0.08, 660.0), (0.2, 880.0)] {
        let n = (f64::from(RATE) * seconds) as u32;
        for i in 0..n {
            let t = f64::from(i) / f64::from(RATE);
            let edge = (f64::from(i) / 80.0).min(f64::from(n - i) / 400.0).min(1.0);
            sound.push((6000.0 * edge * (TAU * tone * t).sin()) as i16);
        }
    }
    let size = sound.len() as u32 * 2;
    let mut out = b"RIFF".to_vec();
    out.extend((36 + size).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes());
    out.extend([1, 0, 1, 0]);
    out.extend(RATE.to_le_bytes());
    out.extend((RATE * 2).to_le_bytes());
    out.extend([2, 0, 16, 0]);
    out.extend(b"data");
    out.extend(size.to_le_bytes());
    out.extend(sound.iter().flat_map(|s| s.to_le_bytes()));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silent_plays_nothing() {
        let d = tempfile::tempdir().unwrap();
        let mut t = Tone::new(d.path(), d.path());
        assert!((t.loudness() - 0.49).abs() < 1e-9);
        fs::write(d.path().join("silent"), "").unwrap();
        assert!(!t.play() && !d.path().join("notify.wav").exists());
        assert_eq!(&wav()[..4], b"RIFF");
    }
}
