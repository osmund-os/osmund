//! How loud the other person arrives in a call, and the sound processor's own gain for it. Both are for finding
//! out whether calls on the loudspeaker can be louder; nothing here runs by itself.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::time::{Duration, Instant};

use nix::libc::O_NONBLOCK;

use crate::alsa::{find_card, wrong, Card, Mixer, Stream};
use crate::notify;
use crate::speakers;
use crate::voice::KEPT;

/// The stream that carries a call to the speakers
const CALL: u32 = 4;
/// A switch that leads the call's sound to a stream of its own. Recordings use another one first
const TAP: (&str, u32) = ("Incall Capture Stream0", 20);

pub(crate) fn card_in_call(root: &Path) -> io::Result<Card> {
    let number = find_card(root).ok_or_else(|| wrong("There is no sound card"))?;
    let status = root.join(format!("proc/asound/card{number}/pcm{CALL}p/sub0/status"));
    if std::fs::read_to_string(status).is_ok_and(|t| t.starts_with("state: RUNNING")) {
        Card::open(number)
    } else {
        Err(wrong("There is no call with sound"))
    }
}

/// Levels of 50 ms pieces of speech.
#[derive(Default)]
struct Speech {
    pieces: Vec<f64>,
    peak: f64,
}

impl Speech {
    fn hear(&mut self, raw: &[u8]) {
        let v: Vec<f64> = raw
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| f64::from(i16::from_le_bytes(*b)) / 32768.0)
            .collect();
        for piece in v.chunks(KEPT.rate as usize / 20) {
            self.pieces
                .push(piece.iter().map(|v| v * v).sum::<f64>() / piece.len() as f64);
        }
        self.peak = v.iter().fold(self.peak, |m, v| m.max(v.abs()));
    }

    /// While somebody speaks: the RMS level in dBFS, the peak, and how much of the time that was.
    fn sum(&self) -> Option<(f64, f64, f64)> {
        let loudest = self.pieces.iter().copied().fold(0.0, f64::max);
        let spoken: Vec<f64> = self
            .pieces
            .iter()
            .copied()
            .filter(|p| *p > loudest / 1000.0 && *p > 1e-7)
            .collect();
        if spoken.is_empty() {
            return None;
        }
        let mean = spoken.iter().sum::<f64>() / spoken.len() as f64;
        let share = spoken.len() as f64 / self.pieces.len() as f64;
        Some((10.0 * mean.log10(), 20.0 * self.peak.log10(), share))
    }
}

/// Measures the other side for ten seconds of a call. Nothing of the sound is kept.
pub fn measure(root: &Path) -> io::Result<()> {
    let card = card_in_call(root)?;
    if card.item(TAP.0)? != "Off" {
        return Err(wrong("This call is being recorded"));
    }
    card.set_item(TAP.0, "DL")?;
    let heard = listen(&card);
    card.set_item(TAP.0, "Off")?;
    match heard?.sum() {
        Some((level, peak, share)) => println!(
            "the other side: {level:.1} dBFS while speaking, peak {peak:.1} dBFS, speaking {:.0} % of the time",
            share * 100.0
        ),
        None => println!("the other side was silent"),
    }
    Ok(())
}

fn listen(card: &Card) -> io::Result<Speech> {
    let mut from = Stream::start(card, TAP.1, true, KEPT)?;
    let mut speech = Speech::default();
    let mut raw = vec![0; 8192];
    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end {
        let n = from.read(&mut raw, Duration::from_millis(200))?;
        speech.hear(&raw[..n]);
    }
    Ok(speech)
}

/// What the sound processor calls full: no gain and no loss.
const FULL: u32 = 1000;
/// 5 dB more. There is no limiter behind it, so more would clip.
const MOST: u32 = 1778;

/// One question or order about the gain of the call into the speakers' mixer, as in Google's
/// aoc-interface-gs101.h: a head of 8 bytes, the block (16 is the speakers), the part (0 is gain), the stream
/// and the value.
fn command(set: Option<u32>) -> [u8; 18] {
    let mut c = [0; 18];
    c[2..4].copy_from_slice(&18_u16.to_le_bytes());
    let id: u16 = if set.is_some() { 0xd1 } else { 0xd3 };
    c[4..6].copy_from_slice(&id.to_le_bytes());
    c[8] = 16;
    c[10..14].copy_from_slice(&CALL.to_le_bytes());
    c[14..18].copy_from_slice(&set.unwrap_or(0).to_le_bytes());
    c
}

/// The value in an answer to `sent`.
fn answer(sent: &[u8; 18], got: &[u8]) -> io::Result<u32> {
    if got.len() < 18 || got[4..6] != sent[4..6] {
        return Err(wrong("the sound processor's answer is of another kind"));
    }
    let code = i16::from_le_bytes([got[6], got[7]]);
    if code != 0 {
        return Err(wrong(format!("the sound processor refused: {code}")));
    }
    Ok(u32::from_le_bytes([got[14], got[15], got[16], got[17]]))
}

fn ask(line: &mut File, sent: &[u8; 18]) -> io::Result<u32> {
    line.write_all(sent)?;
    if !notify::readable(line, Duration::from_millis(500)) {
        return Err(wrong("the sound processor does not answer"));
    }
    let mut got = [0; 64];
    let n = line.read(&mut got)?;
    answer(sent, &got[..n])
}

/// Shows the gain of the call in progress, or sets it. The next call starts at full again.
pub fn gain(root: &Path, set: Option<u32>) -> io::Result<()> {
    card_in_call(root)?;
    if speakers::protected(root).is_none() {
        return Err(wrong("The speakers' protection is not running"));
    }
    let mut line = OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(O_NONBLOCK)
        .open(root.join("dev/acd-audio_output_tuning"))?;
    if let Some(v) = set {
        if !(FULL..=MOST).contains(&v) {
            return Err(wrong(format!("{FULL} to {MOST}")));
        }
        ask(&mut line, &command(Some(v)))?;
    }
    println!("the call's gain is {}", ask(&mut line, &command(None))?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_is_laid_out_as_the_interface_says() {
        let c = command(Some(1258));
        assert_eq!(c[..10], [0, 0, 18, 0, 0xd1, 0, 0, 0, 16, 0]);
        assert_eq!(
            (c[10], c[14..16].to_vec()),
            (4, 1258_u16.to_le_bytes().to_vec())
        );
        let ask = command(None);
        assert_eq!(ask[4], 0xd3);
        let mut back = ask;
        back[14..18].copy_from_slice(&1000_u32.to_le_bytes());
        assert_eq!(answer(&ask, &back).unwrap(), 1000);
        back[6..8].copy_from_slice(&(-1_i16).to_le_bytes());
        assert!(answer(&ask, &back).is_err());
        assert!(answer(&ask, &back[..10]).is_err());
        assert!(answer(&c, &ask).is_err());
    }

    #[test]
    fn pauses_do_not_count_as_quiet_speech() {
        let mut s = Speech::default();
        assert!(s.sum().is_none());
        let tone: Vec<u8> = (0..16_000)
            .flat_map(|i| (((f64::from(i) * 0.4).sin() * 3276.8) as i16).to_le_bytes())
            .collect();
        s.hear(&tone);
        s.hear(&vec![0; 32_000]);
        let (level, peak, share) = s.sum().unwrap();
        assert!(
            (level + 23.0).abs() < 0.2 && (peak + 20.0).abs() < 0.2 && (share - 0.5).abs() < 0.05
        );
    }
}
