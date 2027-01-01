//! What a key feels and sounds like: a short, weak pulse of the phone's vibrator, and a soft click if that is
//! wanted. Neither is ever waited for, and a phone without either types just the same.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use crate::sys;

/// Nobody gets a longer or stronger pulse than this, whatever is asked for
const LONGEST: u16 = 60;
const STRONGEST: u16 = 60;
const KEY_MS: u16 = 12;
/// How long to leave a missing vibrator alone before looking again
const AGAIN: Duration = Duration::from_secs(30);
const RATE: u32 = 48_000;

/// Milliseconds and percent, within the limits. Nothing at all for nothing.
pub fn limited(ms: u32, strength: u32) -> Option<(u16, u16)> {
    let (ms, strength) = (
        ms.min(LONGEST.into()) as u16,
        strength.min(STRONGEST.into()) as u16,
    );
    (ms > 0 && strength > 0).then_some((ms, strength))
}

/// The input device of a vibrator: the one that can rumble and has no keys or place, so never a gamepad
fn find(class: &Path, dev: &Path) -> Option<PathBuf> {
    let mut all: Vec<_> = fs::read_dir(class)
        .ok()?
        .flatten()
        .map(|e| e.file_name())
        .collect();
    all.sort();
    all.into_iter()
        .filter(|n| n.to_string_lossy().starts_with("event"))
        .find_map(|n| {
            let about = class.join(&n).join("device");
            let read = |what: &str| fs::read_to_string(about.join(what)).unwrap_or_default();
            // FF_RUMBLE is 0x50: bit 16 of the second word from the end
            let ff = read("capabilities/ff");
            let words: Vec<u64> = ff
                .split_whitespace()
                .filter_map(|w| u64::from_str_radix(w, 16).ok())
                .collect();
            let rumbles = words.len() > 1 && words[words.len() - 2] >> 16 & 1 == 1;
            let none = |what: &str| matches!(read(what).trim(), "" | "0");
            (rumbles && none("capabilities/key") && none("capabilities/abs")).then(|| dev.join(&n))
        })
}

pub struct Feel {
    vibrator: Option<File>,
    effect: i16,
    looked: Option<Instant>,
    /// No new pulse before then, so many in a row never become one long one
    rest: Option<Instant>,
    folder: PathBuf,
    volume: PathBuf,
    playing: Vec<Child>,
    clicked: Option<Instant>,
}

impl Feel {
    /// `folder` is private and in memory; `volume` is where /usr/lib/osmund/volume keeps what was chosen
    pub fn new(folder: PathBuf, volume: PathBuf) -> Self {
        let mut f = Self {
            vibrator: None,
            effect: -1,
            looked: None,
            rest: None,
            folder,
            volume,
            playing: Vec::new(),
            clicked: None,
        };
        f.look();
        f
    }

    fn look(&mut self) {
        if self.vibrator.is_some() || self.looked.is_some_and(|t| t.elapsed() < AGAIN) {
            return;
        }
        self.looked = Some(Instant::now());
        self.effect = -1;
        self.vibrator = find(Path::new("/sys/class/input"), Path::new("/dev/input"))
            .and_then(|p| OpenOptions::new().read(true).write(true).open(p).ok());
    }

    pub fn there(&self) -> bool {
        self.vibrator.is_some()
    }

    pub fn buzz(&mut self, ms: u32, strength: u32) {
        let Some((ms, strength)) = limited(ms, strength) else {
            return;
        };
        let now = Instant::now();
        if self.rest.is_some_and(|t| t > now) {
            return;
        }
        self.look();
        let Some(device) = &mut self.vibrator else {
            return;
        };
        self.rest = Some(now + 2 * Duration::from_millis(ms.into()));
        let loaded = sys::load(
            device,
            self.effect,
            ms,
            (u32::from(strength) * 0xffff / 100) as u16,
        );
        let played = loaded.and_then(|id| {
            self.effect = id;
            device.write_all(&play(id))
        });
        if played.is_err() {
            // Gone, or going. It is looked for again later
            self.vibrator = None;
        }
    }

    /// A key went down
    pub fn key(&mut self, vibration: bool, strength: u32, sound: bool) {
        if vibration {
            self.buzz(KEY_MS.into(), strength);
        }
        if sound {
            self.click();
        }
    }

    /// As loud as the ringer, and quiet when that is. Silent means silent
    fn loudness(&self) -> f64 {
        if self.volume.join("silent").exists() {
            return 0.0;
        }
        let level = fs::read_to_string(self.volume.join("ringer"))
            .ok()
            .and_then(|t| t.trim().parse::<u32>().ok());
        (f64::from(level.unwrap_or(70).min(100)) / 100.0).powi(2)
    }

    fn click(&mut self) {
        self.playing
            .retain_mut(|c| matches!(c.try_wait(), Ok(None)));
        let loud = self.loudness();
        // A player that hangs must not leave a crowd behind
        if loud <= 0.0
            || self.playing.len() > 3
            || self
                .clicked
                .is_some_and(|t| t.elapsed() < Duration::from_millis(50))
        {
            return;
        }
        self.clicked = Some(Instant::now());
        let path = self.folder.join("key.wav");
        if !path.exists() && fs::write(&path, tick()).is_err() {
            return;
        }
        let player = std::env::var_os("OSMUND_KEYS_PLAYER").unwrap_or_else(|| "pw-play".into());
        let begun = Command::new(player)
            .args([
                "--media-role",
                "Notification",
                "--latency",
                "10ms",
                &format!("--volume={loud:.3}"),
            ])
            .arg(&path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        self.playing.extend(begun.ok());
    }

    /// Whether anything is still being played, which has to be cleared away when it ends
    pub fn tidy(&mut self) -> Option<Duration> {
        self.playing
            .retain_mut(|c| matches!(c.try_wait(), Ok(None)));
        (!self.playing.is_empty()).then_some(Duration::from_millis(500))
    }
}

/// `struct input_event`: no time, then "play effect `id` once"
fn play(id: i16) -> [u8; 24] {
    let mut e = [0u8; 24];
    e[16..18].copy_from_slice(&0x15u16.to_ne_bytes());
    e[18..20].copy_from_slice(&(id as u16).to_ne_bytes());
    e[20..24].copy_from_slice(&1i32.to_ne_bytes());
    e
}

/// A soft wooden tick, a fiftieth of a second, made here
fn tick() -> Vec<u8> {
    let sound: Vec<i16> = (0..RATE / 50)
        .map(|i| {
            let t = f64::from(i) / f64::from(RATE);
            let wave =
                |hz: f64, dies: f64| (std::f64::consts::TAU * hz * t).sin() * (-t * dies).exp();
            let edge = (f64::from(i) / 24.0).min(1.0);
            (edge * 5_000.0 * (0.7 * wave(1_150.0, 420.0) + 0.3 * wave(2_600.0, 700.0))) as i16
        })
        .collect();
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
    sound.iter().for_each(|s| out.extend(s.to_le_bytes()));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn never_long_or_strong() {
        assert_eq!(limited(12, 30), Some((12, 30)));
        assert_eq!(limited(60_000, 4_000_000_000), Some((60, 60)));
        assert_eq!((limited(0, 50), limited(10, 0)), (None, None));
    }

    #[test]
    fn finds_the_vibrator_and_not_a_gamepad() {
        let class = std::env::temp_dir().join(format!("osmund-feel-{}", std::process::id()));
        let put = |event: &str, key: &str, abs: &str, ff: &str| {
            let d = class.join(event).join("device/capabilities");
            fs::create_dir_all(&d).unwrap();
            for (n, v) in [("key", key), ("abs", abs), ("ff", ff)] {
                fs::write(d.join(n), format!("{v}\n")).unwrap();
            }
        };
        put("event0", "7fff000000000000 0", "3", "107030000 0");
        put("event1", "10000000000000 0", "0", "0");
        assert_eq!(find(&class, Path::new("/dev/input")), None);
        // As input_ff_create_memless reports a device that rumbles
        put("event7", "0", "0", "100010000 0");
        assert_eq!(
            find(&class, Path::new("/dev/input")),
            Some("/dev/input/event7".into())
        );
        fs::remove_dir_all(class).unwrap();
        assert_eq!(find(Path::new("/nowhere"), Path::new("/dev/input")), None);
    }

    #[test]
    fn a_missing_vibrator_is_harmless_and_silent_is_silent() {
        let dir = std::env::temp_dir().join(format!("osmund-feel-s-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let mut f = Feel::new(dir.clone(), dir.clone());
        f.vibrator = None;
        f.looked = Some(Instant::now());
        f.buzz(20, 50);
        assert!(!f.there() && (f.loudness() - 0.49).abs() < 1e-9);
        fs::write(dir.join("ringer"), "100\n").unwrap();
        assert!((f.loudness() - 1.0).abs() < 1e-9);
        fs::write(dir.join("silent"), "").unwrap();
        assert!(f.loudness() == 0.0);
        f.key(true, 30, true);
        assert!(f.playing.is_empty());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn many_in_a_row_leave_gaps() {
        let mut f = Feel::new("/nowhere".into(), "/nowhere".into());
        // Anything that can be written to stands in; it refuses the kernel call, which counts as gone
        f.vibrator = File::options().write(true).open("/dev/null").ok();
        f.buzz(60, 60);
        assert!(
            !f.there()
                && f.rest
                    .is_some_and(|t| t > Instant::now() + Duration::from_millis(80))
        );
    }
}
