//! Finds out how loud this phone's speakers may be. It plays a tune louder step by step, watches both coils four
//! times a second, and stops at the first reading that makes no sense.
//!
//! What makes sense needs care. When little is played, the protection firmware can't measure the coils. It then
//! starts from the temperature at the factory's calibration and adds a guess, so a steady 23 C says nothing about
//! the coil. Once it measures, the reading moves to the real temperature within a moment: that of the phone's
//! inside, and more. So a jump alone is no fault. It is one unless the firmware's own measured resistance says
//! the same, the coil starts near the battery's temperature, and it cools when the music is quiet.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, sleep};
use std::time::{Duration, Instant};

use osmund_limiter::tune::tune;
use osmund_limiter::{Limiter, Loud, Settings};

use crate::alsa::{find_card, wrong, Card, Mixer, Shape, Stream};
use crate::speakers::{self, Firmware, KernelLog, Level, Trust, Watch, AMPS, HOTTEST, LADDER};

/// Copper's resistance goes up by this for every degree
const COPPER: f64 = 0.0039;
/// The firmware's logger is told to follow these three of its variables; the second is the coil's resistance.
/// Android's own speaker library asks for the same.
const FOLLOW: [u32; 3] = [0x39d, 0x3b3, 0x3b4];
/// From here on the logger's number is a code for "not measured"
const NOT_MEASURED: u32 = 0xff_ff00;

/// The coil's resistance as the firmware measures it.
struct Resistance<'a> {
    m: &'a dyn Mixer,
    names: HashMap<(&'static str, &'static str), String>,
}

impl<'a> Resistance<'a> {
    fn new(m: &'a dyn Mixer) -> io::Result<Self> {
        let all = m.names()?;
        let mut names = HashMap::new();
        for amp in AMPS {
            for key in [
                "RTLOG_ENABLE",
                "RTLOG_VARIABLE",
                "RTLOG_COUNT",
                "RTLOG_STATE",
                "RTLOG_DATA",
                "CAL_R",
                "CAL_AMBIENT",
            ] {
                let name = speakers::firmware_control(&all, amp, key)
                    .ok_or_else(|| wrong(format!("{amp}: its protection has no {key}")))?;
                names.insert((amp, key), name);
            }
        }
        let one = Self { m, names };
        for amp in AMPS {
            one.put(amp, "RTLOG_ENABLE", &[0])?;
            one.put(amp, "RTLOG_VARIABLE", &FOLLOW)?;
            one.put(amp, "RTLOG_COUNT", &[FOLLOW.len() as u32])?;
            one.put(amp, "RTLOG_ENABLE", &[1])?;
            one.put(amp, "RTLOG_STATE", &[0])?;
        }
        Ok(one)
    }

    fn put(&self, amp: &'static str, key: &'static str, words: &[u32]) -> io::Result<()> {
        let name = &self.names[&(amp, key)];
        let mut raw: Vec<u8> = words.iter().flat_map(|w| w.to_be_bytes()).collect();
        let room = self.m.bytes(name)?.len();
        if raw.len() > room {
            return Err(wrong(format!("{name} is too short")));
        }
        raw.resize(room, 0);
        self.m.set_bytes(name, &raw)
    }

    /// The temperature that the measured resistance stands for. `None` while there is no measurement.
    fn degrees(&self, amp: &'static str) -> io::Result<Option<f64>> {
        let word = |key| speakers::firmware_word(self.m, &self.names[&(amp, key)]);
        if word("RTLOG_STATE")? != 1 {
            return Ok(None); // not done since the last look
        }
        let data = self.m.bytes(&self.names[&(amp, "RTLOG_DATA")])?;
        self.put(amp, "RTLOG_STATE", &[0])?;
        let Some(raw) = data.get(4..8) else {
            return Ok(None);
        };
        let now = u32::from_be_bytes([raw[0], raw[1], raw[2], raw[3]]);
        let cold = word("CAL_R")?;
        if now == 0 || now >= NOT_MEASURED || cold == 0 {
            return Ok(None);
        }
        let rise = (f64::from(now) / f64::from(cold) - 1.0) / COPPER;
        Ok(Some(f64::from(word("CAL_AMBIENT")?) + rise))
    }
}

/// Where in the tune a reading was taken.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Part {
    Before,
    Loud,
    After,
}

/// Follows one coil through one step and says when something doesn't add up.
struct Coil {
    battery: f64,
    last: Option<f64>,
    /// The last measured reading before it got loud
    start: Option<f64>,
    hottest: f64,
    /// Measured readings while it was loud
    measured: u32,
    /// The jump that waits for its measurement: since how many readings
    unexplained: u32,
    first: bool,
}

impl Coil {
    fn new(battery: f64) -> Self {
        Self {
            battery,
            last: None,
            start: None,
            hottest: f64::MIN,
            measured: 0,
            unexplained: 0,
            first: true,
        }
    }

    fn look(&mut self, part: Part, says: f64, measured: Option<f64>) -> Result<(), String> {
        if !says.is_finite() || says > HOTTEST {
            return Err(format!("coil at {says:.0} C"));
        }
        let agrees = measured.is_some_and(|m| (m - says).abs() < 6.0);
        // More than a coil can do in a quarter of a second at these levels
        if self.last.is_some_and(|l| (says - l).abs() > 5.0) {
            self.unexplained = 1;
        } else if self.unexplained > 0 {
            self.unexplained += 1;
        }
        if agrees {
            self.unexplained = 0;
        }
        if self.unexplained > 4 {
            return Err(format!(
                "the reading jumped to {says:.0} C, and no measurement bears it out"
            ));
        }
        self.last = Some(says);
        if agrees {
            if self.first
                && part == Part::Before
                && (says - self.battery < -10.0 || says - self.battery > 15.0)
            {
                return Err(format!(
                    "the first measurement is {says:.0} C, with the battery at {:.0} C",
                    self.battery
                ));
            }
            self.first = false;
            if part == Part::Before {
                self.start = Some(says);
            }
        }
        if part == Part::Loud {
            self.hottest = self.hottest.max(says);
            self.measured += u32::from(agrees);
        }
        Ok(())
    }

    /// After the quiet end. Whether the coil was really measured while it was loud.
    fn end(&self) -> Result<bool, String> {
        let start = self.start.unwrap_or(self.battery);
        let last = self.last.unwrap_or(start);
        let rise = self.hottest - start;
        if self.measured >= 3 && rise > 5.0 && self.hottest - last < rise * 0.25 {
            return Err(format!(
                "the coil doesn't cool: {:.0} C while loud, {last:.0} C after",
                self.hottest
            ));
        }
        Ok(self.measured >= 3)
    }
}

/// What the tune goes through before it reaches the amplifiers.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Sound {
    /// The limiter as it was set on 31 December 2026
    Old,
    /// The same 2.5 dB louder, which made the readings jump
    OldLouder,
    New,
}

struct Step {
    name: &'static str,
    digital: i64,
    boost: bool,
    sound: Sound,
}

const fn step(name: &'static str, digital: i64, boost: bool, sound: Sound) -> Step {
    Step {
        name,
        digital,
        boost,
        sound,
    }
}

const STEPS: [Step; 7] = [
    step("as today", 757, false, Sound::Old),
    step("booster on", 757, true, Sound::Old),
    step("2.5 dB more", 757, true, Sound::OldLouder),
    step("new sound", 757, true, Sound::New),
    step("new sound", LADDER[0], true, Sound::New),
    step("new sound", LADDER[1], true, Sound::New),
    step("stock's level", LADDER[2], true, Sound::New),
];

const RATE: usize = 48_000;
const BEFORE: usize = 4;
const LOUD: usize = 6;
const AFTER: usize = 6;

/// The new sound's settings at a level: the higher the level, the smaller the share of it that may last. So the
/// coils get the same power at every level, and only short sounds get louder.
pub fn settings(digital: i64, warm: bool) -> Settings {
    Settings {
        make_up: 9.0,
        ceiling: -3.0,
        low_cut: 250.0,
        presence: 6.0,
        budget: -13.0 - (digital - 757) as f32 / 8.0 + if warm { 3.0 } else { 0.0 },
    }
}

/// Quiet, loud, quiet: as 16-bit stereo. The quiet parts are loud enough for the firmware to measure.
fn sound(which: Sound, digital: i64, warm: bool, loud: usize) -> Vec<u8> {
    let mut middle = tune(loud, -9.0);
    Limiter::new(RATE as u32).process(&mut middle, 0.0, -0.3); // as music leaves the studio
    match which {
        Sound::Old => Limiter::new(RATE as u32).process(&mut middle, 3.5, -3.0),
        Sound::OldLouder => Limiter::new(RATE as u32).process(&mut middle, 6.0, -0.5),
        Sound::New => {
            let set = settings(digital, warm);
            Loud::new(RATE as u32, set).process(&mut middle, set);
        }
    }
    let quiet = |seconds| tune(seconds, -26.0);
    [quiet(BEFORE), middle, quiet(AFTER)]
        .concat()
        .iter()
        .flat_map(|v| v.map(|v| ((v * 32767.0) as i16).to_le_bytes()).concat())
        .collect()
}

/// Plays in the background until it is over or this is dropped.
struct Player {
    stop: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<io::Result<()>>>,
}

impl Player {
    fn start(mut out: Stream, sound: Vec<u8>) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let seen = Arc::clone(&stop);
        let thread = thread::spawn(move || {
            for part in sound.chunks(RATE / 50 * 4) {
                if seen.load(Ordering::Relaxed) {
                    break;
                }
                out.play(part)?;
            }
            Ok(())
        });
        Self {
            stop,
            thread: Some(thread),
        }
    }
    fn over(&self) -> bool {
        self.thread
            .as_ref()
            .is_none_or(thread::JoinHandle::is_finished)
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

const STEREO: Shape = Shape {
    channels: 2,
    rate: RATE as u32,
};

/// Listens to the phone's own microphones and keeps nothing but how loud it was.
struct Ear {
    stop: Arc<AtomicBool>,
    thread: thread::JoinHandle<Vec<(Instant, f64)>>,
}

impl Ear {
    fn start(mut from: Stream) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let seen = Arc::clone(&stop);
        let thread = thread::spawn(move || {
            let mut all = Vec::new();
            let mut raw = vec![0; RATE / 10 * 4];
            while !seen.load(Ordering::Relaxed) {
                let Ok(n) = from.read(&mut raw, Duration::from_millis(200)) else {
                    break;
                };
                let mut last = 0.0;
                // The difference from sample to sample leaves rumble out
                let power: f64 = raw[..n]
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|b| {
                        let v = f64::from(i16::from_le_bytes([b[0], b[1]])) / 32768.0;
                        let d = v - std::mem::replace(&mut last, v);
                        d * d
                    })
                    .sum();
                if n >= 4 {
                    all.push((Instant::now(), power / (n / 4) as f64));
                }
            }
            all
        });
        Self { stop, thread }
    }

    fn loudness(self, from: Instant, to: Instant) -> Option<f64> {
        self.stop.store(true, Ordering::Relaxed);
        let all = self.thread.join().ok()?;
        let part: Vec<f64> = all
            .into_iter()
            .filter(|(t, _)| (from..to).contains(t))
            .map(|(_, p)| p)
            .collect();
        let mean = part.iter().sum::<f64>() / part.len().max(1) as f64;
        (mean > 0.0).then(|| 10.0 * mean.log10())
    }
}

const STOPPED: &str = "stopped";

fn is_stop(e: &io::Error) -> bool {
    e.to_string().starts_with(STOPPED)
}

/// Whether the modem service has a call, also one that only rings.
fn call_on(root: &Path) -> bool {
    let text = fs::read_to_string(root.join("run/osmund-modem/state.json")).unwrap_or_default();
    let state: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
    state["calls"].as_array().is_some_and(|calls| {
        calls
            .iter()
            .any(|c| !c["direction"].is_null() && c["state"] != "terminated")
    })
}

fn power_supply(root: &Path, what: &str) -> Option<f64> {
    fs::read_dir(root.join("sys/class/power_supply"))
        .ok()?
        .flatten()
        .filter(|d| fs::read_to_string(d.path().join("type")).is_ok_and(|t| t.trim() == "Battery"))
        .find_map(|d| {
            fs::read_to_string(d.path().join(what))
                .ok()?
                .trim()
                .parse()
                .ok()
        })
}

pub struct Wish {
    /// Also try Android's own level
    pub stock: bool,
    /// Keep the highest level that passed
    pub keep: bool,
    /// Twice the power into the coils that loud music gets today
    pub warm: bool,
}

struct Run<'a> {
    root: &'a Path,
    log: KernelLog,
    stopping: &'a dyn Fn(Duration) -> bool,
    battery: f64,
    warm: bool,
}

/// The routes that the test needs, while the sound server may or may not have opened them.
const WAYS: [(&str, i64); 3] = [
    ("TDM_0_RX Mixer EP6", 1),
    ("EP1 TX Mixer INTERNAL_MIC_TX", 1),
    ("MIC Record Soft Gain (dB)", 0),
];
const TO_SPEAKERS: u32 = 5;
const FROM_MICROPHONES: u32 = 8;

impl Run<'_> {
    fn ready(&self, boost: bool) -> io::Result<Card> {
        let card = speakers::load_driver(self.root, boost)?;
        speakers::mute(&card)?;
        speakers::awake(self.root, true)?;
        let calibration = speakers::factory_calibration(self.root)?;
        for what in ["Digital", "Analog"] {
            for amp in AMPS {
                let most = card.max(&format!("{amp} {what} PCM Volume"))?;
                if most != if what == "Digital" { 817 } else { 17 } {
                    return Err(wrong(format!(
                        "the kernel's limit for {amp} {what} is {most}"
                    )));
                }
            }
        }
        for (name, item) in [
            ("TDM_0_RX Format", "S32_LE"),
            ("TDM_0_RX Chan", "Four"),
            ("TDM_0_RX Sample Rate", "SR_48K"),
        ] {
            card.set_item(name, item)?;
        }
        for (name, value) in WAYS {
            card.set(name, value)?;
        }
        speakers::arm(&card, &calibration, Trust::Checked, &|| {
            speakers::awake(self.root, false)
        })?;
        Ok(card)
    }

    /// One step. How loud the microphones found it, and whether the coils were measured.
    fn step(&mut self, card: &Card, step: &Step, loud: usize) -> io::Result<(Option<f64>, bool)> {
        let trust = match step.digital {
            757 => Trust::Checked,
            d => Trust::Proven(d),
        };
        let at = Level {
            digital: step.digital,
            analog: 17,
        };
        if !trust.allows(at) {
            return Err(wrong("that is too loud"));
        }
        let sound = sound(step.sound, step.digital, self.warm, loud);
        speakers::change_levels(card, at, at, "ASPRX1")?;
        let mut out = None;
        speakers::wait_for(Duration::from_secs(15), || {
            out = Stream::open(card, TO_SPEAKERS, false, STEREO).ok();
            out.is_some()
        });
        let out = out.ok_or_else(|| wrong("The sound card is in use"))?;
        let ear = Stream::start(card, FROM_MICROPHONES, true, STEREO)
            .ok()
            .map(Ear::start);
        let watch = Watch::new(card)?;
        let resistance = Resistance::new(card)?;
        let mut coils = AMPS.map(|_| Coil::new(self.battery));
        let mut beats: [Option<(u32, Instant)>; 2] = [None; 2];

        let start = Instant::now();
        let player = Player::start(out, sound);
        let (louder, quieter) = (BEFORE as f64, (BEFORE + loud) as f64);
        while !player.over() {
            if (self.stopping)(Duration::from_millis(250)) {
                return Err(wrong("stopped"));
            }
            let time = start.elapsed().as_secs_f64();
            let part = if time < louder {
                Part::Before
            } else if time < quieter {
                Part::Loud
            } else {
                Part::After
            };
            if call_on(self.root) {
                return Err(wrong("stopped: a call came in"));
            }
            self.log.trouble()?;
            speakers::awake(self.root, false)?;
            // The firmware needs a moment to start
            if time < 0.8 {
                continue;
            }
            let mut line = format!("   {time:5.1} s");
            for (i, amp) in AMPS.into_iter().enumerate() {
                let r = watch.read(amp, true)?;
                if let Some(what) = speakers::fault(&r, trust) {
                    return Err(wrong(format!("{amp} {what}")));
                }
                let f: Firmware = r.firmware.unwrap_or_default();
                let beat = beats[i].get_or_insert((f.beat, Instant::now()));
                if beat.0 != f.beat {
                    *beat = (f.beat, Instant::now());
                } else if beat.1.elapsed() > Duration::from_secs(1) {
                    return Err(wrong(format!("{amp} protection has stopped")));
                }
                let measured = resistance.degrees(amp)?;
                let shown =
                    measured.map_or("  not measured".into(), |m| format!("  measured {m:3.0}"));
                line += &format!("   {amp} {:4.1} C{shown}", f.degrees);
                println_if_last(&line, i);
                coils[i]
                    .look(part, f.degrees, measured)
                    .map_err(|e| wrong(format!("{amp}: {e}")))?;
            }
        }
        drop(player);
        let heard = ear.and_then(|e| {
            let from = start + Duration::from_secs_f64(louder + 0.5);
            e.loudness(from, start + Duration::from_secs_f64(quieter - 0.3))
        });
        let mut measured = true;
        for (amp, coil) in AMPS.iter().zip(&coils) {
            measured &= coil.end().map_err(|e| wrong(format!("{amp}: {e}")))?;
            println!("   {amp}: at most {:.0} C while loud", coil.hottest);
        }
        Ok((heard, measured))
    }
}

fn println_if_last(line: &str, i: usize) {
    if i + 1 == AMPS.len() {
        println!("{line}");
    }
}

/// Runs the whole test. The everyday service must be stopped first, and has to be started again afterwards:
/// this leaves the amplifiers muted, whatever happens.
pub fn run(root: &Path, wish: &Wish, stopping: &dyn Fn(Duration) -> bool) -> io::Result<()> {
    if speakers::protected(root).is_some() {
        return Err(wrong("Stop osmund-speakers first"));
    }
    if find_card(root).is_some_and(|n| speakers::playing(root, n)) {
        return Err(wrong("Something is playing"));
    }
    let battery = power_supply(root, "temp").map(|t| t / 10.0);
    let battery = battery.ok_or_else(|| wrong("The battery doesn't say how warm it is"))?;
    let charge = power_supply(root, "capacity").unwrap_or(0.0);
    if !(10.0..=38.0).contains(&battery) || charge < 40.0 {
        return Err(wrong(format!(
            "The battery is at {battery:.0} C and {charge:.0} %. The test needs 10 to 38 C and 40 %"
        )));
    }
    println!(
        "The battery is at {battery:.0} C. The coils can't be cooler than the phone's inside."
    );
    let mut run = Run {
        root,
        log: KernelLog::follow(root)?,
        stopping,
        battery,
        warm: wish.warm,
    };
    let result = climb(&mut run, wish);
    speakers::silence(root, "the test is over");
    let best = result?;
    match (best, wish.keep) {
        (Some(d), true) => {
            speakers::prove(root, Some(d))?;
            println!("Kept: {d}/17 with the booster on, from the next start of osmund-speakers");
        }
        (Some(d), false) => println!("{d}/17 passed. Nothing was kept"),
        (None, true) => {
            speakers::prove(root, None)?;
            println!("No level above today's passed, so it stays at 757/17");
        }
        (None, false) => println!("No level above today's passed"),
    }
    Ok(())
}

/// Up the steps until one fails. The highest that passed, if it is above today's.
fn climb(run: &mut Run, wish: &Wish) -> io::Result<Option<i64>> {
    let mut card: Option<(bool, Card)> = None;
    let mut first = None;
    let mut passed = Vec::new();
    let mut why = String::new();
    for s in &STEPS[..if wish.stock { 7 } else { 6 }] {
        println!(
            "== {}: {}/17, booster {}",
            s.name,
            s.digital,
            if s.boost { "on" } else { "off" }
        );
        if card.as_ref().is_none_or(|(boost, _)| *boost != s.boost) {
            drop(card.take());
            card = Some((s.boost, run.ready(s.boost)?));
        }
        let Some((_, c)) = &card else { break };
        match run.step(c, s, LOUD) {
            Ok((heard, measured)) => {
                let base = *first.get_or_insert(heard);
                if let (Some(h), Some(b)) = (heard, base) {
                    println!(
                        "   heard by the microphones: {:+.1} dB against today",
                        h - b
                    );
                }
                if s.digital > 757 {
                    if !measured {
                        why = "the coils were not measured, so it proves nothing".into();
                    } else {
                        passed.push(s.digital);
                    }
                }
            }
            // The control steps show where the reading goes wrong, and the next ones don't depend on them
            Err(e) if s.sound != Sound::New && !is_stop(&e) => {
                println!("   NOT RIGHT: {e}");
                speakers::mute(c)?;
                run.rest()?;
                card = None;
            }
            Err(e) => why = e.to_string(),
        }
        if !why.is_empty() {
            println!("   STOPPED: {why}");
            if let Some((_, c)) = &card {
                speakers::mute(c)?;
            }
            break;
        }
    }
    if why.starts_with(STOPPED) {
        return Err(wrong(why));
    }
    // Loud music lasts longer than six seconds
    while let Some(digital) = passed.pop() {
        run.rest()?;
        println!("== a whole minute at {digital}/17");
        let s = step("", digital, true, Sound::New);
        let c = run.ready(true)?;
        match run.step(&c, &s, 60) {
            Ok((_, true)) => return Ok(Some(digital)),
            Ok(_) => println!("   the coils were not measured"),
            Err(e) if is_stop(&e) => return Err(e),
            Err(e) => println!("   NOT RIGHT: {e}"),
        }
        speakers::mute(&c)?;
    }
    Ok(None)
}

impl Run<'_> {
    /// Lets the coils cool.
    fn rest(&self) -> io::Result<()> {
        println!("   ten seconds of rest");
        if (self.stopping)(Duration::from_secs(10)) {
            return Err(wrong("stopped"));
        }
        sleep(Duration::from_millis(1));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Feeds one coil: (part, reading, measured), four a second.
    fn follow(battery: f64, readings: &[(Part, f64, Option<f64>)]) -> Result<bool, String> {
        let mut c = Coil::new(battery);
        for (part, says, measured) in readings {
            c.look(*part, *says, *measured)?;
        }
        c.end()
    }

    fn times(n: usize, one: (Part, f64, Option<f64>)) -> Vec<(Part, f64, Option<f64>)> {
        vec![one; n]
    }

    #[test]
    fn the_move_from_a_guess_to_a_measurement_is_no_fault() {
        use Part::{After, Before, Loud};
        let all = [
            times(4, (Before, 23.0, None)),
            times(6, (Before, 33.0, Some(33.5))),
            times(4, (Loud, 37.0, Some(37.0))),
            times(8, (Loud, 41.0, Some(40.0))),
            times(8, (After, 35.0, Some(35.0))),
        ]
        .concat();
        assert_eq!(follow(31.0, &all), Ok(true));
    }

    #[test]
    fn readings_that_make_no_sense_stop_it() {
        use Part::{After, Before, Loud};
        // The jump that no measurement bears out
        let all = [times(4, (Before, 23.0, None)), times(8, (Loud, 47.0, None))].concat();
        assert!(follow(31.0, &all).unwrap_err().contains("jumped"));
        // Measured and read differ
        let all = [
            times(4, (Before, 23.0, None)),
            times(8, (Loud, 47.0, Some(30.0))),
        ]
        .concat();
        assert!(follow(31.0, &all).unwrap_err().contains("jumped"));
        // Hot before anything was loud
        let all = times(4, (Before, 50.0, Some(50.0)));
        assert!(follow(31.0, &all).unwrap_err().contains("battery"));
        // Stays hot
        let all = [
            times(6, (Before, 33.0, Some(33.0))),
            times(2, (Loud, 37.0, Some(37.0))),
            times(6, (Loud, 41.0, Some(41.0))),
            times(8, (After, 40.5, Some(40.5))),
        ]
        .concat();
        assert!(follow(31.0, &all).unwrap_err().contains("cool"));
        assert!(follow(31.0, &times(1, (Loud, 65.5, Some(65.5)))).is_err());
        assert!(follow(31.0, &times(1, (Loud, f64::NAN, None))).is_err());
    }

    #[test]
    fn a_call_ends_the_test() {
        let dir = tempfile::tempdir().unwrap();
        let say = |t: &str| {
            fs::create_dir_all(dir.path().join("run/osmund-modem")).unwrap();
            fs::write(dir.path().join("run/osmund-modem/state.json"), t).unwrap();
            call_on(dir.path())
        };
        assert!(!call_on(dir.path()));
        assert!(!say(
            r#"{"calls":[{"direction":"incoming","state":"terminated"}]}"#
        ));
        assert!(say(
            r#"{"calls":[{"direction":"incoming","state":"ringing-in"}]}"#
        ));
    }

    #[test]
    fn a_guess_alone_proves_nothing() {
        let all = times(20, (Part::Loud, 25.8, None));
        assert_eq!(follow(31.0, &all), Ok(false));
    }

    #[test]
    fn the_steps_only_go_up_and_never_past_the_rule() {
        for pair in STEPS.windows(2) {
            assert!(pair[1].digital >= pair[0].digital);
        }
        assert!(STEPS[..6].iter().all(|s| s.digital <= 797));
        // The same power into the coils at each level
        let power = |d: i64| settings(d, false).budget + (d as f32) / 8.0;
        assert!((power(757) - power(817)).abs() < 0.01);
    }

    #[test]
    fn the_sound_is_quiet_loud_quiet() {
        let raw = sound(Sound::New, 757, false, LOUD);
        let level = |from: usize, to: usize| {
            let part = raw[from * RATE * 4..to * RATE * 4].as_chunks::<2>().0;
            let sum: f64 = part
                .iter()
                .map(|b| (f64::from(i16::from_le_bytes(*b)) / 32768.0).powi(2))
                .sum();
            10.0 * (sum / part.len() as f64).log10()
        };
        assert_eq!(raw.len(), (BEFORE + LOUD + AFTER) * RATE * 4);
        assert!((level(0, BEFORE) + 26.0).abs() < 1.5);
        assert!((-20.0..-12.0).contains(&level(BEFORE + 1, BEFORE + LOUD)));
        assert!((level(BEFORE + LOUD, BEFORE + LOUD + AFTER) + 26.0).abs() < 1.5);
    }
}
