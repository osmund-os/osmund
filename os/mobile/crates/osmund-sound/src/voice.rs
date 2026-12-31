//! The sound of a phone call. The sound processor and the modem pass it between them; we only open the way
//! and close it again.

use std::io::{self, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::alsa::{find_card, wrong, Card, Mixer, Shape, Stream};
use crate::speakers::{self, set_loudness, Loudness, AMPS, ANALOG, DIGITAL};

const TO_SPEAKER: u32 = 4;
const FROM_MICROPHONE: u32 = 11;
const CALL: Shape = Shape {
    channels: 2,
    rate: 48_000,
};
/// How a recorded call sounds
pub const KEPT: Shape = Shape {
    channels: 1,
    rate: 16_000,
};
const MUTE: &str = "Incall Mic Mute";
/// The ways in for a recording, best first: a switch, and the stream it feeds
const KEEP: [(&str, u32); 2] = [
    ("Incall Capture Stream1", 21),
    ("Incall Capture Stream0", 20),
];

/// What a call needs set, in this order. The microphone gain is in hundredths of a bel.
const ROUTE: [(&str, i64); 10] = [
    ("Voice Call Audio Enable", 1),
    ("Voice Call Mic Source", 1),
    ("Voice Call Mic Mute", 0),
    (MUTE, 0),
    ("Incall Sink Mute", 0),
    ("AoC Modem Downlink ASRC Mode", 1),
    ("MIC HW Gain At High Power Mode (cB)", 190),
    ("MIC Record Soft Gain (dB)", 0),
    ("TDM_0_RX Mixer EP5", 1),
    ("EP4 TX Mixer INTERNAL_MIC_TX", 1),
];

/// Sets the route and returns what was there before, or puts everything back.
fn open_route(mixer: &dyn Mixer) -> io::Result<Vec<(&'static str, i64)>> {
    let mut before = Vec::new();
    for (name, value) in ROUTE {
        let step = mixer
            .get(name)
            .and_then(|v| v.first().copied().ok_or_else(|| wrong(name)))
            .and_then(|old| {
                before.push((name, old));
                mixer.set(name, value)
            });
        if let Err(e) = step {
            close_route(mixer, &before);
            return Err(e);
        }
    }
    Ok(before)
}

fn close_route(mixer: &dyn Mixer, before: &[(&str, i64)]) {
    for (name, value) in before.iter().rev() {
        if mixer.set(name, *value).is_err() {
            println!("sound: {name} could not be put back after the call");
        }
    }
}

/// Calls play through the amplifiers, so their protection must be running and their levels safe.
fn check(mixer: &dyn Mixer, protected: bool) -> io::Result<()> {
    if !protected {
        return Err(wrong("The speakers' protection is not running"));
    }
    for amp in AMPS {
        for (what, most) in [
            ("Digital PCM Volume", DIGITAL),
            ("Analog PCM Volume", ANALOG),
        ] {
            let name = format!("{amp} {what}");
            if mixer.get(&name)?.iter().any(|v| *v > most) {
                return Err(wrong(format!("{name} is too high")));
            }
        }
        if mixer.item(&format!("{amp} PCM Source"))? != "DSP" {
            return Err(wrong(format!("{amp} goes around its protection")));
        }
    }
    Ok(())
}

/// What a running call's sound can do.
pub trait CallSound: Send {
    /// Returns an error unless the microphone really is as asked.
    fn mute(&mut self, on: bool) -> io::Result<()>;
    fn loudspeaker(&mut self, on: bool) -> io::Result<()>;
    /// Writes both sides to `to` as 16-bit sound in the shape of [`KEPT`], until `stop_recording` or the end of the call.
    fn record(&mut self, to: Box<dyn Write + Send>) -> io::Result<()>;
    fn stop_recording(&mut self);
    fn recording(&self) -> bool;
}

struct Recording {
    switch: &'static str,
    stop: Arc<AtomicBool>,
    thread: JoinHandle<()>,
}

pub struct VoiceCall {
    card: Card,
    before: Vec<(&'static str, i64)>,
    streams: Vec<Stream>,
    recording: Option<Recording>,
}

fn protected() -> bool {
    speakers::protected(Path::new("/"))
}

fn card() -> io::Result<Card> {
    Card::open(find_card(Path::new("/")).ok_or_else(|| wrong("There is no sound card"))?)
}

impl VoiceCall {
    pub fn start() -> io::Result<Self> {
        let card = card()?;
        check(&card, protected())?;
        let before = open_route(&card)?;
        let mut call = Self {
            card,
            before,
            streams: Vec::new(),
            recording: None,
        };
        set_loudness(&call.card, Loudness::Ear, &protected)?;
        // The microphone first: opening the way to the speaker is what starts the modem's side
        for (device, record) in [(FROM_MICROPHONE, true), (TO_SPEAKER, false)] {
            call.streams
                .push(Stream::start(&call.card, device, record, CALL)?);
        }
        Ok(call)
    }
}

/// Puts the everyday levels back after a call whose end was missed.
pub fn tidy() {
    if protected() {
        let _ = card().and_then(|c| set_loudness(&c, Loudness::Everyday, &protected));
    }
}

fn copy(mut from: Stream, mut to: Box<dyn Write + Send>, stop: &AtomicBool) {
    let mut raw = vec![0; 8192];
    while !stop.load(Ordering::Relaxed) {
        let done = from
            .read(&mut raw, Duration::from_millis(200))
            .and_then(|n| to.write_all(&raw[..n]));
        if let Err(e) = done {
            println!("sound: the recording stopped: {e}");
            return;
        }
    }
}

impl CallSound for VoiceCall {
    fn mute(&mut self, on: bool) -> io::Result<()> {
        self.card.set(MUTE, i64::from(on))?;
        if self.card.get(MUTE)?.first() == Some(&i64::from(on)) {
            Ok(())
        } else {
            Err(wrong("The microphone switch did not move"))
        }
    }

    fn loudspeaker(&mut self, on: bool) -> io::Result<()> {
        let loudness = if on { Loudness::Loud } else { Loudness::Ear };
        set_loudness(&self.card, loudness, &protected)
    }

    fn record(&mut self, to: Box<dyn Write + Send>) -> io::Result<()> {
        self.stop_recording();
        let mut why = wrong("There is no way to record");
        for (switch, device) in KEEP {
            let from = self
                .card
                .set_item(switch, "UL_DL")
                .and_then(|()| Stream::start(&self.card, device, true, KEPT));
            match from {
                Ok(from) => {
                    let stop = Arc::new(AtomicBool::new(false));
                    let seen = Arc::clone(&stop);
                    let thread = thread::spawn(move || copy(from, to, &seen));
                    self.recording = Some(Recording {
                        switch,
                        stop,
                        thread,
                    });
                    return Ok(());
                }
                Err(e) => {
                    let _ = self.card.set_item(switch, "Off");
                    why = e;
                }
            }
        }
        Err(why)
    }

    fn stop_recording(&mut self) {
        if let Some(r) = self.recording.take() {
            r.stop.store(true, Ordering::Relaxed);
            let _ = r.thread.join();
            if self.card.set_item(r.switch, "Off").is_err() {
                println!("sound: {} stays on after the recording", r.switch);
            }
        }
    }

    fn recording(&self) -> bool {
        self.recording
            .as_ref()
            .is_some_and(|r| !r.thread.is_finished())
    }
}

impl Drop for VoiceCall {
    fn drop(&mut self) {
        self.stop_recording();
        while self.streams.pop().is_some() {}
        close_route(&self.card, &self.before);
        if let Err(e) = set_loudness(&self.card, Loudness::Everyday, &protected) {
            println!("sound: the speakers stay as they are after the call: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::Fake;

    #[test]
    fn a_call_has_no_sound_without_healthy_protection() {
        let m = Fake::with_firmware();
        speakers::arm(&m, &crate::fake::calibration(), &|| Ok(())).unwrap();
        assert!(check(&m, false).is_err());
        assert!(check(&m, true).is_ok());
        m.set("Top Analog PCM Volume", 11).unwrap();
        assert!(check(&m, true).is_err());
        m.set("Top Analog PCM Volume", 10).unwrap();
        m.set_item("Bottom PCM Source", "ASP").unwrap();
        assert!(check(&m, true).is_err());
    }

    #[test]
    fn the_route_is_put_back_also_when_a_step_fails() {
        let m = Fake::with_firmware();
        for (name, value) in ROUTE {
            m.add(name, 1 - value.min(1), 1000);
        }
        let start = m.values();
        let before = open_route(&m).unwrap();
        assert_ne!(m.values(), start);
        close_route(&m, &before);
        assert_eq!(m.values(), start);
        m.fail("TDM_0_RX Mixer EP5");
        assert!(open_route(&m).is_err());
        assert_eq!(m.values(), start);
    }
}
