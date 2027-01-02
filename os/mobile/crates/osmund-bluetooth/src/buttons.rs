//! The buttons on headphones. BlueZ makes an input device of them, "<name> (AVRCP)"; what it says goes to whatever
//! plays, or answers a call.

use std::fs::{self, File, OpenOptions};
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;

use osmund_bus::{Bus, DBUS, V};
use rustix::fs::OFlags;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Press {
    Play,
    Pause,
    Toggle,
    Next,
    Previous,
    Louder,
    Quieter,
}

pub struct Buttons {
    pub open: Vec<(PathBuf, File)>,
    sys: PathBuf,
    dev: PathBuf,
}

impl Default for Buttons {
    fn default() -> Self {
        // Another place for the test's pretend headphones
        let at = |name: &str, usual: &str| {
            std::env::var_os(name).map_or_else(|| usual.into(), PathBuf::from)
        };
        Self {
            open: Vec::new(),
            sys: at("OSMUND_INPUT_SYS", "/sys/class/input"),
            dev: at("OSMUND_INPUT_DEV", "/dev/input"),
        }
    }
}

const EVENT: usize = 24;

fn press(code: u16) -> Option<Press> {
    Some(match code {
        200 | 207 => Press::Play,
        166 | 201 => Press::Pause,
        164 => Press::Toggle,
        163 => Press::Next,
        165 => Press::Previous,
        115 => Press::Louder,
        114 => Press::Quieter,
        _ => return None,
    })
}

/// The presses in what an input device says. Letting go and repeats aren't any.
fn presses(raw: &[u8]) -> Vec<Press> {
    raw.as_chunks::<EVENT>()
        .0
        .iter()
        .filter(|e| e[16..18] == [1, 0] && e[20..24] == [1, 0, 0, 0])
        .filter_map(|e| press(u16::from_le_bytes([e[18], e[19]])))
        .collect()
}

impl Buttons {
    /// Opens those that came. Those that went say so when they are read.
    pub fn look(&mut self) {
        for d in fs::read_dir(&self.sys).into_iter().flatten().flatten() {
            let name = d.file_name();
            if !name.to_string_lossy().starts_with("event") {
                continue;
            }
            let path = self.dev.join(&name);
            if self.open.iter().any(|(p, _)| *p == path) {
                continue;
            }
            let says = fs::read_to_string(d.path().join("device/name")).unwrap_or_default();
            if !says.trim_end().ends_with("(AVRCP)") {
                continue;
            }
            let how = (OFlags::NONBLOCK | OFlags::CLOEXEC).bits().cast_signed();
            if let Ok(f) = OpenOptions::new().read(true).custom_flags(how).open(&path) {
                self.open.push((path, f));
            }
        }
    }

    /// Reads the one in place `n`. One that is gone is let go of.
    pub fn read(&mut self, n: usize) -> Vec<Press> {
        let mut raw = [0; EVENT * 32];
        let Some((_, f)) = self.open.get_mut(n) else {
            return Vec::new();
        };
        match f.read(&mut raw) {
            Ok(len) if len > 0 => presses(&raw[..len]),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => Vec::new(),
            _ => {
                self.open.remove(n);
                Vec::new()
            }
        }
    }
}

const PLAYER: &str = "org.mpris.MediaPlayer2.Player";

/// Tells what plays, over the bus that Firefox and other players are on. With nothing playing, the first that is
/// stopped in the middle of something.
pub fn players(what: Press) {
    let Ok(mut b) = Bus::session() else { return };
    let Ok(names) = b.call(DBUS, "/org/freedesktop/DBus", DBUS, "ListNames", "", &[]) else {
        return;
    };
    let at = "/org/mpris/MediaPlayer2";
    let all: Vec<(String, String)> = names
        .first()
        .map_or(&[][..], V::list)
        .iter()
        .filter(|n| n.str().starts_with("org.mpris.MediaPlayer2."))
        .take(10)
        .filter_map(|n| {
            let s = b.property(n.str(), at, PLAYER, "PlaybackStatus").ok()?;
            Some((n.str().into(), s.str().into()))
        })
        .collect();
    let of = |s: &str| {
        all.iter()
            .filter(|(_, is)| is == s)
            .map(|(n, _)| n.clone())
            .collect::<Vec<_>>()
    };
    let (playing, paused) = (of("Playing"), of("Paused"));
    let mut tell = |who: &str, what: &str| {
        let _ = b.call(who, at, PLAYER, what, "", &[]);
    };
    match what {
        Press::Pause => playing.iter().for_each(|p| tell(p, "Pause")),
        // Many headphones have one button and always say "play"
        Press::Play | Press::Toggle => {
            if playing.is_empty() {
                paused.first().into_iter().for_each(|p| tell(p, "Play"));
            } else {
                playing.iter().for_each(|p| tell(p, "Pause"));
            }
        }
        Press::Next | Press::Previous => {
            let how = if what == Press::Next {
                "Next"
            } else {
                "Previous"
            };
            playing
                .first()
                .or(paused.first())
                .into_iter()
                .for_each(|p| tell(p, how));
        }
        Press::Louder | Press::Quieter => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_buttons_say() {
        let e = |kind: u16, code: u16, value: i32| {
            let mut b = vec![0; 16];
            b.extend(kind.to_le_bytes());
            b.extend(code.to_le_bytes());
            b.extend(value.to_le_bytes());
            b
        };
        let raw = [
            e(1, 200, 1),
            e(0, 0, 0),
            e(1, 200, 0),
            e(1, 201, 2),
            e(1, 163, 1),
            e(1, 30, 1),
            vec![1; 5],
        ]
        .concat();
        assert_eq!(presses(&raw), [Press::Play, Press::Next]);
    }
}
