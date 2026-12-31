//! What an alarm sounds like: notes made here, played by whatever plays sound on this phone.
//!
//! An alarm has a volume of its own. The media volume is the volume of the whole speaker, so while an
//! alarm needs more than that, the speaker is turned up just enough, and put back afterwards.

use std::env;
use std::f64::consts::TAU;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const RATE: u32 = 32_000;
/// No alarm is quieter than this, whatever was chosen. /usr/lib/osmund/volume has the same number.
const LEAST: f64 = 30.0;
const START: f64 = 20.0;
/// From the first sound to the full volume.
const RISE: f64 = 30.0;

pub struct Bell {
    folder: PathBuf,
    playing: Option<Child>,
    ringing: Option<(String, Instant)>,
    next: Option<Instant>,
    /// The speaker as it was before an alarm turned it up
    before: Option<(f64, bool)>,
}

impl Bell {
    pub fn new(folder: &Path) -> Self {
        let mut bell = Self {
            folder: folder.into(),
            playing: None,
            ringing: None,
            next: None,
            before: None,
        };
        // If the last watcher ended while it rang, the speaker is still turned up
        if let Ok(t) = fs::read_to_string(bell.note()) {
            let mut w = t.split_whitespace();
            if let Some(v) = w.next().and_then(|v| v.parse().ok()) {
                bell.before = Some((v, w.next() == Some("muted")));
                bell.speaker_back();
            }
        }
        bell
    }

    fn note(&self) -> PathBuf {
        self.folder.join("clock-speaker")
    }

    /// Rings until [`Self::stop`], softly at first.
    pub fn ring(&mut self, sound: &str) {
        if self.ringing.as_ref().is_some_and(|r| r.0 == sound) {
            return;
        }
        // A second alarm does not start softly again
        let since = self.ringing.take().map_or_else(Instant::now, |r| r.1);
        self.ringing = Some((sound.into(), since));
        self.next = Some(Instant::now());
        self.tick();
    }

    pub fn rings(&self) -> bool {
        self.ringing.is_some()
    }

    /// Once, at the volume alarms have.
    pub fn sample(&mut self, sound: &str) {
        self.stop();
        self.play(sound, loudness(level()));
        self.next = Some(Instant::now() + length(sound));
    }

    /// One quiet note, for someone who is on a call.
    pub fn whisper(&mut self) {
        self.stop();
        self.start("soft", 0.25);
    }

    /// How long until [`Self::tick`] has something to do.
    pub fn wait(&self) -> Option<Duration> {
        self.next
            .map(|t| t.saturating_duration_since(Instant::now()))
    }

    pub fn tick(&mut self) {
        if self.next.is_none_or(|t| t > Instant::now()) {
            return;
        }
        let Some((sound, since)) = self.ringing.clone() else {
            self.stop();
            return;
        };
        let up = (since.elapsed().as_secs_f64() / RISE).min(1.0);
        self.play(&sound, loudness(START + (level() - START) * up));
        self.next = Some(Instant::now() + length(&sound));
    }

    pub fn stop(&mut self) {
        self.ringing = None;
        self.next = None;
        self.hush();
        self.speaker_back();
    }

    fn hush(&mut self) {
        if let Some(mut child) = self.playing.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    /// `want` is the share of what the speaker can do.
    fn play(&mut self, sound: &str, want: f64) {
        let mut share = want;
        if let Some((level, muted)) = speaker() {
            // wpctl's numbers are cube roots of the loudness
            let now = if muted { 0.0 } else { level.powi(3) };
            if now < want {
                if self.before.is_none() {
                    self.before = Some((level, muted));
                    let mark = if muted { "muted" } else { "on" };
                    let _ = fs::write(self.note(), format!("{level} {mark}"));
                }
                wpctl(&["set-volume", SPEAKER, &format!("{:.3}", want.cbrt())]);
                if muted {
                    wpctl(&["set-mute", SPEAKER, "0"]);
                }
                share = 1.0;
            } else {
                share = want / now;
            }
        }
        self.start(sound, share);
    }

    fn speaker_back(&mut self) {
        let Some((level, muted)) = self.before.take() else {
            return;
        };
        wpctl(&["set-volume", SPEAKER, &format!("{level:.3}")]);
        if muted {
            wpctl(&["set-mute", SPEAKER, "1"]);
        }
        let _ = fs::remove_file(self.note());
    }

    fn start(&mut self, sound: &str, share: f64) {
        self.hush();
        let path = self.folder.join(format!("clock-{sound}.wav"));
        if !path.exists() && fs::write(&path, wav(&notes(sound))).is_err() {
            return;
        }
        let chosen = env::var("OSMUND_CLOCK_PLAYER").ok();
        let players: Vec<&str> = match &chosen {
            Some(p) => vec![p],
            None => vec!["pw-play", "paplay", "aplay"],
        };
        self.playing = players.iter().find_map(|p| {
            let mut player = Command::new(p);
            if *p == "paplay" {
                player.arg(format!("--volume={:.0}", 65536.0 * share.cbrt()));
            } else if *p != "aplay" {
                player.args(["--media-role", "Alarm", &format!("--volume={share:.3}")]);
            }
            player
                .arg(&path)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .ok()
        });
    }
}

impl Drop for Bell {
    fn drop(&mut self) {
        self.stop();
    }
}

const SPEAKER: &str = "@DEFAULT_AUDIO_SINK@";

fn wpctl(args: &[&str]) -> Option<String> {
    let out = Command::new("wpctl").args(args).output().ok()?;
    String::from_utf8(out.stdout).ok()
}

/// The speaker's volume, and whether it is muted.
fn speaker() -> Option<(f64, bool)> {
    let said = wpctl(&["get-volume", SPEAKER])?;
    let level = said.split_whitespace().nth(1)?.parse().ok()?;
    Some((level, said.contains("MUTED")))
}

/// What /usr/lib/osmund/volume keeps for alarms, 0 to 100.
fn level() -> f64 {
    let config = env::var_os("XDG_CONFIG_HOME").map_or_else(
        || Path::new(&env::var_os("HOME").unwrap_or_default()).join(".config"),
        PathBuf::from,
    );
    fs::read_to_string(config.join("osmund/volume/alarm"))
        .ok()
        .and_then(|t| t.trim().parse().ok())
        .unwrap_or(80.0f64)
        .clamp(LEAST, 100.0)
}

/// Squared, because ears hear small steps at the quiet end.
fn loudness(level: f64) -> f64 {
    (level / 100.0).powi(2)
}

/// How long one round of a sound takes, with the rest after it.
fn length(sound: &str) -> Duration {
    Duration::from_millis(match sound {
        "sunrise" => 3600,
        "bells" => 3000,
        "beacon" => 2000,
        _ => 1500,
    })
}

/// (start, how long, pitches, loudness, how fast it dies away: 0 keeps on)
type Note = (f64, f64, &'static [f64], f64, f64);

fn notes(sound: &str) -> Vec<i16> {
    let notes: &[Note] = match sound {
        "sunrise" => &[
            (0.0, 1.6, &[523.25, 1046.5], 0.55, 2.2),
            (0.4, 1.6, &[659.26, 1318.5], 0.6, 2.2),
            (0.8, 1.6, &[783.99, 1568.0], 0.65, 2.2),
            (1.2, 2.0, &[1046.5, 2093.0], 0.75, 1.8),
        ],
        // A struck bell: its partials are not whole multiples
        "bells" => &[
            (0.0, 1.3, &[880.0, 1056.0, 1320.0, 1760.0, 2640.0], 0.9, 3.2),
            (0.9, 1.9, &[698.5, 838.2, 1047.7, 1397.0, 2095.5], 0.9, 2.6),
        ],
        "beacon" => &[
            (0.0, 0.35, &[740.0, 1480.0], 0.8, 0.0),
            (0.4, 0.35, &[988.0, 1976.0], 0.8, 0.0),
            (0.8, 0.35, &[740.0, 1480.0], 0.8, 0.0),
            (1.2, 0.35, &[988.0, 1976.0], 0.8, 0.0),
        ],
        "timer" => &[
            (0.0, 0.3, &[1318.5, 2637.0], 0.85, 7.0),
            (0.16, 0.3, &[1568.0, 3136.0], 0.85, 7.0),
            (0.32, 0.5, &[2093.0, 4186.0], 0.85, 6.0),
        ],
        "soft" => &[(0.0, 0.35, &[880.0], 0.35, 5.0)],
        _ => &[
            (0.0, 0.09, &[2000.0], 0.8, 0.0),
            (0.18, 0.09, &[2000.0], 0.8, 0.0),
            (0.36, 0.09, &[2000.0], 0.8, 0.0),
            (0.54, 0.09, &[2000.0], 0.8, 0.0),
        ],
    };
    let rate = f64::from(RATE);
    let end = notes.iter().map(|n| n.0 + n.1).fold(0.0, f64::max);
    let mut mix = vec![0.0; (end * rate) as usize + 1];
    for (from, long, pitches, loud, fade) in notes {
        let (first, n) = ((from * rate) as usize, (long * rate) as usize);
        for i in 0..n {
            let t = i as f64 / rate;
            // Eased in and out, or it clicks
            let edge = (t / 0.006).min((long - t) / 0.02).clamp(0.0, 1.0);
            // The higher parts are quieter and die sooner
            let sum: f64 = pitches
                .iter()
                .enumerate()
                .map(|(k, p)| {
                    let k = k as f64;
                    (TAU * p * t).sin() * (-fade * t * (1.0 + 0.5 * k)).exp() / (1.0 + k)
                })
                .sum();
            mix[first + i] += loud * edge * sum;
        }
    }
    let top = mix.iter().fold(0.0f64, |m, s| m.max(s.abs())).max(0.01);
    let full = if sound == "soft" { 9000.0 } else { 29_000.0 };
    mix.iter().map(|s| (s / top * full) as i16).collect()
}

fn wav(sound: &[i16]) -> Vec<u8> {
    let size = u32::try_from(sound.len() * 2).unwrap_or(0);
    let mut out = Vec::with_capacity(44 + sound.len() * 2);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_sound_fits_its_round() {
        for name in ["sunrise", "bells", "beacon", "beeps", "timer", "soft"] {
            let s = notes(name);
            let long = Duration::from_secs_f64(s.len() as f64 / f64::from(RATE));
            assert!(long < length(name), "{name} runs into itself");
            let top = s.iter().map(|v| v.unsigned_abs()).max().unwrap();
            assert!(top > 8000, "{name} can't be heard");
            assert_eq!(wav(&s).len(), 44 + s.len() * 2);
        }
    }

    #[test]
    fn it_starts_soft_and_is_never_silent() {
        assert!(loudness(START) > 0.03);
        assert!(loudness(START) < loudness(LEAST));
        assert!((loudness(100.0) - 1.0).abs() < 1e-9);
    }
}
