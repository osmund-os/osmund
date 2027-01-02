//! The ringtone and the text tone: notes made here, played by whatever plays sound on this phone.

use std::env;
use std::f64::consts::TAU;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const RATE: u32 = 16_000;
/// A tone and the pause after it. Played again and again, so if we stop, the sound does too.
fn gap(name: &str) -> Duration {
    Duration::from_millis(if name == "dial" { 2000 } else { 3000 })
}

pub struct Bell {
    folder: PathBuf,
    playing: Vec<Child>,
    next_ring: Option<Instant>,
    again: &'static str,
}

impl Bell {
    pub fn new(folder: &Path) -> Self {
        Self {
            folder: folder.into(),
            playing: Vec::new(),
            next_ring: None,
            again: "ring",
        }
    }

    pub fn ring(&mut self) {
        if silent() {
            return;
        }
        self.repeat("ring");
    }

    /// Quiet double beeps while the network sets a call up, so silence never looks like a fault.
    pub fn connecting(&mut self) {
        self.repeat("dial");
    }

    /// It rings at the other end. A 2G network leaves this sound to the phone.
    pub fn far_ring(&mut self) {
        self.repeat("far");
    }

    fn repeat(&mut self, name: &'static str) {
        self.play(name);
        self.again = name;
        self.next_ring = Some(Instant::now() + gap(name));
    }

    /// Do not disturb and the setting for Messages silence a text, never a call: osmund-notify leaves a file
    pub fn text(&mut self) {
        if silent() || self.folder.join("texts-quiet").exists() {
            return;
        }
        self.play("text");
    }

    /// How long until [`Self::tick`] has something to do.
    pub fn wait(&self) -> Option<Duration> {
        self.next_ring
            .map(|t| t.saturating_duration_since(Instant::now()))
    }

    pub fn tick(&mut self) {
        if self.next_ring.is_some_and(|t| t <= Instant::now()) {
            self.repeat(self.again);
        }
    }

    pub fn stop(&mut self) {
        self.next_ring = None;
        for mut child in self.playing.drain(..) {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    fn play(&mut self, name: &str) {
        self.stop();
        let path = self.folder.join(format!("telephony-{name}.wav"));
        if !path.exists() && fs::write(&path, wav(name)).is_err() {
            return;
        }
        let chosen = env::var("OSMUND_TELEPHONY_PLAYER").ok();
        let players: Vec<&str> = match &chosen {
            Some(p) => vec![p],
            None => vec!["pw-play", "paplay", "aplay"],
        };
        // With headphones on, a ring is heard in them and from the phone too
        let mut places = vec![None];
        if !matches!(name, "dial" | "far") {
            places.extend(speakers(&self.folder).map(Some));
        }
        let play = |place: &Option<String>| {
            players.iter().find_map(|p| {
                let mut player = Command::new(p);
                if *p == "pw-play" {
                    player.arg(format!("--volume={:.3}", loudness(name)));
                    if let Some(s) = place {
                        player.args(["--target", s]);
                    }
                } else if place.is_some() {
                    return None;
                }
                player
                    .arg(&path)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .ok()
            })
        };
        self.playing = places.iter().filter_map(play).collect();
    }
}

/// The phone's own speakers, by PipeWire's name, while headphones have the sound: osmund-bluetooth says so.
fn speakers(runtime: &Path) -> Option<String> {
    let v: serde_json::Value =
        serde_json::from_slice(&fs::read(runtime.join("bluetooth.json")).ok()?).ok()?;
    Some(v["speakers"]["node"].as_str()?.into())
}

/// Where /usr/lib/osmund/volume keeps what people chose.
fn chosen(what: &str) -> Option<PathBuf> {
    let home = env::var_os("HOME")?;
    let config = env::var_os("XDG_CONFIG_HOME")
        .map_or_else(|| Path::new(&home).join(".config"), PathBuf::from);
    Some(config.join("osmund/volume").join(what))
}

fn silent() -> bool {
    chosen("silent").is_some_and(|p| p.exists())
}

/// The ringer's level for rings and texts, the call's for the tones of a call. Squared, because ears
/// hear small steps at the quiet end.
fn loudness(name: &str) -> f64 {
    let (what, usual) = if matches!(name, "dial" | "far") {
        ("call", 100)
    } else {
        ("ringer", 70)
    };
    let level: u32 = chosen(what)
        .and_then(|p| fs::read_to_string(p).ok())
        .and_then(|t| t.trim().parse().ok())
        .unwrap_or(usual);
    (f64::from(level.min(100)) / 100.0).powi(2)
}

impl Drop for Bell {
    fn drop(&mut self) {
        self.stop();
    }
}

fn note(out: &mut Vec<i16>, seconds: f64, tones: &[f64]) {
    louder(out, seconds, tones, 9000.0);
}

fn louder(out: &mut Vec<i16>, seconds: f64, tones: &[f64], volume: f64) {
    let rate = f64::from(RATE);
    let n = (rate * seconds) as u32;
    for i in 0..n {
        // Eased in and out over a hundredth of a second, or it clicks
        let edge = (f64::from(i.min(n - i)) / 160.0).min(1.0);
        let sum: f64 = tones
            .iter()
            .map(|t| (TAU * t * f64::from(i) / rate).sin())
            .sum();
        out.push((volume * edge * sum / tones.len().max(1) as f64) as i16);
    }
}

fn wav(name: &str) -> Vec<u8> {
    let mut sound = Vec::new();
    if name == "dial" {
        louder(&mut sound, 0.07, &[425.0], 2500.0);
        louder(&mut sound, 0.1, &[], 0.0);
        louder(&mut sound, 0.07, &[425.0], 2500.0);
    } else if name == "far" {
        louder(&mut sound, 0.4, &[400.0, 450.0], 4000.0);
        louder(&mut sound, 0.2, &[], 0.0);
        louder(&mut sound, 0.4, &[400.0, 450.0], 4000.0);
    } else if name == "ring" {
        // Two notes together, twice, as British phones ring
        note(&mut sound, 0.4, &[400.0, 450.0]);
        note(&mut sound, 0.2, &[]);
        note(&mut sound, 0.4, &[400.0, 450.0]);
    } else {
        note(&mut sound, 0.09, &[880.0]);
        note(&mut sound, 0.16, &[1174.7]);
    }
    let size = sound.len() as u32 * 2;
    wrap_wav(&sound, size)
}

fn wrap_wav(sound: &[i16], size: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(44 + size as usize);
    out.extend(b"RIFF");
    out.extend((36 + size).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes());
    out.extend([1, 0, 1, 0]); // plain samples, one channel
    out.extend(RATE.to_le_bytes());
    out.extend((RATE * 2).to_le_bytes());
    out.extend([2, 0, 16, 0]); // two bytes a sample
    out.extend(b"data");
    out.extend(size.to_le_bytes());
    out.extend(sound.iter().flat_map(|s| s.to_le_bytes()));
    out
}

/// ITU-T Q.23 dual-tone frequencies (low, high) in Hz for a telephone keypad key.
pub fn dtmf_frequencies(key: char) -> Option<(f64, f64)> {
    Some(match key {
        '1' => (697.0, 1209.0),
        '2' => (697.0, 1336.0),
        '3' => (697.0, 1477.0),
        '4' => (770.0, 1209.0),
        '5' => (770.0, 1336.0),
        '6' => (770.0, 1477.0),
        '7' => (852.0, 1209.0),
        '8' => (852.0, 1336.0),
        '9' => (852.0, 1477.0),
        '*' => (941.0, 1209.0),
        '0' => (941.0, 1336.0),
        '#' => (941.0, 1477.0),
        _ => return None,
    })
}

/// Synthesises a short 120 ms local feedback WAV for one DTMF key.
pub fn dtmf_wav(key: char) -> Option<Vec<u8>> {
    let (low, high) = dtmf_frequencies(key)?;
    let mut sound = Vec::new();
    louder(&mut sound, 0.12, &[low, high], 3500.0);
    let size = sound.len() as u32 * 2;
    Some(wrap_wav(&sound, size))
}

/// Plays a crisp local audible DTMF feedback tone for the last key in `keys`, non-blocking.
pub fn play_dtmf(folder: &Path, keys: &str) {
    let Some(key) = keys.chars().last() else {
        return;
    };
    let Some(raw) = dtmf_wav(key) else {
        return;
    };
    let tag = match key {
        '*' => "star".to_string(),
        '#' => "hash".to_string(),
        c => c.to_string(),
    };
    let path = folder.join(format!("telephony-dtmf-{tag}.wav"));
    if !path.exists() && fs::write(&path, raw).is_err() {
        return;
    }
    let chosen = env::var("OSMUND_TELEPHONY_PLAYER").ok();
    let players: Vec<&str> = match &chosen {
        Some(p) => vec![p],
        None => vec!["pw-play", "paplay", "aplay"],
    };
    for p in players {
        let mut player = Command::new(p);
        if p == "pw-play" {
            player.arg(format!("--volume={:.3}", loudness("dial")));
        }
        if player
            .arg(&path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .is_ok()
        {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dtmf_wav_covers_all_keypad_keys_with_valid_riff_header() {
        for key in "0123456789*#".chars() {
            let wav = dtmf_wav(key).expect("valid DTMF key");
            assert_eq!(&wav[0..4], b"RIFF");
            assert_eq!(&wav[8..12], b"WAVE");
            assert_eq!(wav.len(), 44 + (RATE as usize * 12 / 100) * 2);
        }
        assert!(dtmf_wav('A').is_none());
        assert!(dtmf_wav(';').is_none());
    }
}
