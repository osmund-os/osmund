//! The two speaker amplifiers. They can burn the speakers out when nothing models the heat of the coils,
//! so they are only ever unmuted with their protection firmware running on this phone's own factory
//! calibration, and every fault mutes them.

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread::sleep;
use std::time::{Duration, Instant};

use nix::libc;
use serde_json::json;

use crate::alsa::{find_card, wrong, Card, Mixer};
use crate::{marker, modprobe};

pub const AMPS: [&str; 2] = ["Top", "Bottom"];
/// 10 dB below the kernel's own limit
pub const DIGITAL: i64 = 737;
pub const ANALOG: i64 = 10;
/// The kernel's limits; without them in force something is wrong with the card
const KERNEL: [(&str, i64); 2] = [("Digital PCM Volume", 817), ("Analog PCM Volume", 17)];
const HOTTEST: f64 = 80.0;

const DRIVER: &str = "sys/bus/spi/drivers/cs35l41";
const STATE: &str = "run/osmund-sound/speakers.json";
const FIRMWARE: [&str; 3] = [
    "cs35l41-dsp1-spk-prot-raven.wmfw",
    "cs35l41-dsp1-spk-prot-raven-top.bin",
    "cs35l41-dsp1-spk-prot-raven-bottom.bin",
];

fn wait_for(limit: Duration, mut ready: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + limit;
    loop {
        if ready() {
            return true;
        }
        if Instant::now() >= end {
            return false;
        }
        sleep(Duration::from_millis(if cfg!(test) { 5 } else { 200 }));
    }
}

/// What the factory measured for one amplifier's speaker. Never printed.
#[derive(Clone, Copy, PartialEq)]
pub struct Calibration {
    resistance: u32,
    status: u32,
    sum: u32,
    ambient: u32,
}

/// Two records of six numbers. The last two of each are Android's own levels, which we don't use.
pub fn calibration(raw: &[u8]) -> io::Result<[Calibration; 2]> {
    if raw.len() < 48 {
        return Err(wrong("The factory calibration is missing or short"));
    }
    let word =
        |i: usize| u32::from_le_bytes([raw[4 * i], raw[4 * i + 1], raw[4 * i + 2], raw[4 * i + 3]]);
    let each = [0, 6].map(|i| Calibration {
        resistance: word(i),
        status: word(i + 1),
        sum: word(i + 2),
        ambient: word(i + 3),
    });
    for c in &each {
        let sound = c.status == 1
            && (1..1 << 24).contains(&c.resistance)
            && c.sum == c.resistance + c.status
            && c.ambient <= 60;
        if !sound {
            return Err(wrong("The factory calibration does not check out"));
        }
    }
    Ok(each)
}

/// Reads the calibration from the `persist` partition without mounting it or opening it for writing.
fn factory_calibration(root: &Path) -> io::Result<[Calibration; 2]> {
    let named = |e: &fs::DirEntry| {
        fs::read_to_string(e.path().join("uevent"))
            .is_ok_and(|t| t.lines().any(|l| l == "PARTNAME=persist"))
    };
    let device = fs::read_dir(root.join("sys/class/block"))?
        .flatten()
        .find(named)
        .ok_or_else(|| wrong("There is no persist partition"))?;
    let out = Command::new("debugfs")
        .args(["-R", "cat /audio/speaker.cal"])
        .arg(root.join("dev").join(device.file_name()))
        .env("LC_ALL", "C")
        .output()?;
    calibration(&out.stdout)
}

/// The full name of one of the firmware's controls. The kernel shortens long names to 43 letters by
/// cutting the front of the last word. The protection algorithm is the one called "cd".
fn firmware_control(names: &[String], amp: &str, key: &str) -> Option<String> {
    let start = format!("{amp} DSP1 ");
    let mut fits: Vec<&String> = names
        .iter()
        .filter(|n| n.starts_with(&start))
        .filter(|n| {
            let last = n.rsplit(' ').next().unwrap_or("");
            last == key || (n.len() == 43 && last.len() >= 4 && key.ends_with(last))
        })
        .collect();
    fits.sort_by_key(|n| !n.contains(" cd "));
    fits.first().map(|n| (*n).clone())
}

fn firmware_word(m: &dyn Mixer, name: &str) -> io::Result<u32> {
    let raw = m.bytes(name)?;
    let raw = <[u8; 4]>::try_from(raw).map_err(|_| wrong(format!("{name} is not a number")))?;
    Ok(u32::from_be_bytes(raw))
}

/// Mutes both. An error means that at least one may still play.
pub fn mute(m: &dyn Mixer) -> io::Result<()> {
    let mut done = Ok(());
    for amp in AMPS {
        let name = format!("{amp} Digital PCM Volume");
        let one = m.set(&name, 0).and_then(|()| m.get(&name)).and_then(|v| {
            if v.iter().all(|v| *v == 0) {
                Ok(())
            } else {
                Err(wrong(format!("{amp} did not mute")))
            }
        });
        if one.is_err() {
            done = one; // and still try the other one
        }
    }
    done
}

fn set_number(m: &dyn Mixer, name: &str, value: i64) -> io::Result<()> {
    m.set(name, value)?;
    if m.get(name)?.iter().all(|v| *v == value) {
        Ok(())
    } else {
        Err(wrong(format!("{name} did not take {value}")))
    }
}

fn set_choice(m: &dyn Mixer, name: &str, item: &str) -> io::Result<()> {
    m.set_item(name, item)?;
    if m.item(name)? == item {
        Ok(())
    } else {
        Err(wrong(format!("{name} did not take {item}")))
    }
}

/// From two muted amplifiers to two protected ones that play. The unmute is the very last step, and any
/// error on the way leaves both muted.
pub fn arm(
    m: &dyn Mixer,
    calibration: &[Calibration; 2],
    healthy: &dyn Fn() -> io::Result<()>,
) -> io::Result<()> {
    let done = mute(m)
        .and_then(|()| protect(m, calibration))
        .and_then(|()| healthy())
        .and_then(|()| {
            AMPS.iter()
                .try_for_each(|amp| set_number(m, &format!("{amp} Digital PCM Volume"), DIGITAL))
        });
    if done.is_err() {
        mute(m)?;
    }
    done
}

fn protect(m: &dyn Mixer, calibration: &[Calibration; 2]) -> io::Result<()> {
    for amp in AMPS {
        for (what, most) in KERNEL {
            if !(1..=most).contains(&m.max(&format!("{amp} {what}"))?) {
                return Err(wrong(format!("the kernel does not limit {amp} {what}")));
            }
        }
        set_choice(m, &format!("{amp} DSP1 Firmware"), "Protection")?;
        m.set(&format!("{amp} DSP1 Preload Switch"), 1)?;
    }
    let limit = if cfg!(test) { 20 } else { 10_000 };
    for (amp, c) in AMPS.iter().zip(calibration) {
        let mut names = Vec::new();
        let loaded = wait_for(Duration::from_millis(limit), || {
            names = m.names().unwrap_or_default();
            firmware_control(&names, amp, "CAL_R").is_some()
        });
        if !loaded {
            return Err(wrong(format!("{amp}: its protection did not load")));
        }
        for (key, value) in [
            ("CAL_AMBIENT", c.ambient),
            ("CAL_R", c.resistance),
            ("CAL_STATUS", c.status),
            ("CAL_CHECKSUM", c.sum),
        ] {
            let name = firmware_control(&names, amp, key)
                .ok_or_else(|| wrong(format!("{amp}: its protection has no {key}")))?;
            m.set_bytes(&name, &value.to_be_bytes())?;
            if firmware_word(m, &name)? != value {
                return Err(wrong(format!("{amp}: {key} did not stay as written")));
            }
        }
    }
    for amp in AMPS {
        // Both inputs of the protection take the amplifier's own channel, and the output takes the
        // protection's
        set_choice(m, &format!("{amp} DSP RX1 Source"), "ASPRX1")?;
        set_choice(m, &format!("{amp} DSP RX2 Source"), "ASPRX1")?;
        set_choice(m, &format!("{amp} PCM Source"), "DSP")?;
        set_number(m, &format!("{amp} DRE Switch"), 1)?;
        set_number(m, &format!("{amp} HW Noise Gate Enable"), 63)?;
        set_number(m, &format!("{amp} Analog PCM Volume"), ANALOG)?;
    }
    Ok(())
}

/// How loud the amplifiers are, and which of them play.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Loudness {
    /// Music and everything else
    Everyday,
    /// A call held to the ear: the top one alone
    Ear,
    /// A call on the loudspeaker
    Loud,
}

/// Changes the loudness of protected amplifiers. If the watchdog mutes them meanwhile, they stay muted:
/// it says so before it mutes, and we look again after we have changed anything.
pub fn set_loudness(
    m: &dyn Mixer,
    loudness: Loudness,
    protected: &dyn Fn() -> bool,
) -> io::Result<()> {
    if !protected() {
        return Err(wrong("The speakers' protection is not running"));
    }
    let (top, bottom, top_analog) = match loudness {
        Loudness::Everyday => (DIGITAL, DIGITAL, ANALOG),
        Loudness::Ear => (697, 0, 6),
        Loudness::Loud => (DIGITAL, DIGITAL, 6),
    };
    // A call comes on one channel, the top one's. On the loudspeaker the bottom one listens to it too
    let second = if loudness == Loudness::Loud {
        "ASPRX2"
    } else {
        "ASPRX1"
    };
    let set = || {
        set_choice(m, "Bottom DSP RX2 Source", second)?;
        set_number(m, "Bottom Digital PCM Volume", bottom)?;
        set_number(m, "Bottom Analog PCM Volume", ANALOG)?;
        set_number(m, "Top Analog PCM Volume", top_analog)?;
        set_number(m, "Top Digital PCM Volume", top)
    };
    let done = set();
    if done.is_ok() && protected() {
        return Ok(());
    }
    mute(m)?;
    done.and_then(|()| Err(wrong("The speakers' protection has stopped")))
}

/// Kernel messages after which an amplifier's firmware can't be trusted until it is reset.
fn broken(line: &str) -> bool {
    let amp = line.contains("cs35l41 ")
        && [
            "CSPL Error Detected",
            "Wake failed",
            "Timed out waking device",
            "Firmware status is invalid",
            "Failed to restore register cache",
        ]
        .iter()
        .any(|t| line.contains(t));
    // Command 1 is a pause, which this firmware never answers when a stream stops
    let command = line
        .split_once("Failed to set mailbox cmd ")
        .is_some_and(|(_, n)| !n.starts_with('1'));
    let power = (line.contains("PRE_PMU: ") || line.contains("POST_PMU: "))
        && line.contains(" DSP1 event failed");
    amp || command || power
}

struct KernelLog(File);

impl KernelLog {
    /// From here on; what the log holds already is not looked at.
    fn follow(root: &Path) -> io::Result<Self> {
        let mut log = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(root.join("dev/kmsg"))?;
        log.seek(SeekFrom::End(0))?;
        Ok(Self(log))
    }
    fn trouble(&mut self) -> io::Result<()> {
        let mut raw = [0; 8192];
        loop {
            match self.0.read(&mut raw) {
                Ok(0) => return Ok(()),
                Ok(n) if broken(&String::from_utf8_lossy(&raw[..n])) => {
                    return Err(wrong("the kernel reports a broken amplifier"))
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(()),
                Err(e) if e.raw_os_error() != Some(libc::EPIPE) => return Err(e),
                _ => {}
            }
        }
    }
}

/// The devices of the two amplifiers, top first.
fn devices(root: &Path) -> io::Result<[PathBuf; 2]> {
    let mut found = [None, None];
    for d in fs::read_dir(root.join("sys/bus/spi/devices"))?.flatten() {
        let node = fs::read_link(d.path().join("of_node")).unwrap_or_default();
        let node = node.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if let Some(i) = ["amplifier@0", "amplifier@1"]
            .iter()
            .position(|n| *n == node)
        {
            found[i] = Some(d.path());
        }
    }
    match found {
        [Some(top), Some(bottom)] => Ok([top, bottom]),
        _ => Err(wrong("The amplifiers are not both there")),
    }
}

/// The protection doesn't come back from the driver's power saving, so that stays off.
fn awake(root: &Path, set: bool) -> io::Result<()> {
    for d in devices(root)? {
        if set {
            fs::write(d.join("power/control"), "on")?;
        }
        let is = |f: &str, want: &str| {
            fs::read_to_string(d.join("power").join(f)).is_ok_and(|t| t.trim() == want)
        };
        let limit = Duration::from_secs(if set { 5 } else { 0 });
        if !wait_for(limit, || {
            is("control", "on") && is("runtime_status", "active")
        }) {
            return Err(wrong("an amplifier is not kept awake"));
        }
    }
    Ok(())
}

/// Takes the driver off both amplifiers. With no driver there is no card and no sound at all.
fn unbind(root: &Path) -> io::Result<Vec<String>> {
    let mut gone = Vec::new();
    for d in devices(root)? {
        let name = d
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        if root.join(DRIVER).join(&name).exists() {
            fs::write(root.join(DRIVER).join("unbind"), &name)?;
        }
        gone.push(name);
    }
    Ok(gone)
}

/// Mutes whatever card is there, and pulls the driver when muting doesn't work.
pub fn silence(root: &Path, why: &str) {
    tell(root, false, why); // first, see set_loudness
    let muted = match find_card(root) {
        None => Ok(()), // no card, no sound
        Some(n) => Card::open(n).and_then(|c| mute(&c)),
    };
    if muted.is_err() {
        println!("speakers: muting failed, so the amplifiers are switched off");
        if unbind(root).is_err() {
            println!("speakers: THE AMPLIFIERS COULD NOT BE SWITCHED OFF");
        }
    }
    println!("speakers: muted: {why}");
}

fn tell(root: &Path, protected: bool, text: &str) {
    let path = root.join(STATE);
    let fresh = path.with_extension("new");
    let written = fs::create_dir_all(path.parent().unwrap_or(root))
        .and_then(|()| {
            fs::write(
                &fresh,
                json!({"protected": protected, "text": text}).to_string(),
            )
        })
        .and_then(|()| fs::rename(&fresh, &path));
    if written.is_err() {
        println!("speakers: the state file can't be written");
    }
}

/// Whether the watchdog said so within the last few seconds.
pub fn protected(root: &Path) -> bool {
    let path = root.join(STATE);
    let fresh = fs::metadata(&path)
        .and_then(|m| m.modified())
        .is_ok_and(|t| t.elapsed().is_ok_and(|age| age < Duration::from_secs(5)));
    let said = fs::read_to_string(&path)
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok());
    fresh && said.is_some_and(|v| v["protected"] == true)
}

fn load_driver(root: &Path) -> io::Result<Card> {
    // The voltage booster droops and crackles at these levels, so it stays off. The driver takes that only
    // while it loads.
    let bound = fs::read_dir(root.join(DRIVER)).is_ok_and(|mut d| {
        d.any(|e| e.is_ok_and(|e| e.file_name().to_string_lossy().starts_with("spi")))
    });
    if bound {
        println!("speakers: resetting the amplifiers");
        if let Some(n) = find_card(root) {
            let _ = Card::open(n).and_then(|c| mute(&c));
        }
        let names = unbind(root)?;
        wait_for(Duration::from_secs(20), || find_card(root).is_none());
        for name in names {
            fs::write(root.join(DRIVER).join("bind"), name)?;
        }
    } else {
        // An older kernel has no such setting, and then the load below does it all
        let _ = modprobe("snd_soc_cs35l41", &["boost_en=N"]);
        modprobe("snd_soc_cs35l41_spi", &[])?;
    }
    let booster = root.join("sys/module/snd_soc_cs35l41/parameters/boost_en");
    if !fs::read_to_string(booster).is_ok_and(|t| t.trim() == "N") {
        println!("speakers: the voltage booster is on, so they may crackle");
    }
    let mut card = None;
    wait_for(Duration::from_secs(20), || {
        card = find_card(root).and_then(|n| Card::open(n).ok());
        card.is_some()
    });
    card.ok_or_else(|| wrong("no sound card came up"))
}

/// The amplifiers' state at one moment.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Reading {
    pub source: String,
    pub digital: i64,
    pub analog: i64,
    /// What the firmware says, only read while something plays
    pub firmware: Option<Firmware>,
}

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Firmware {
    pub running: bool,
    pub error: bool,
    pub calibrated: bool,
    pub degrees: f64,
    pub beat: u32,
}

/// What is wrong with one amplifier, if anything.
pub fn fault(r: &Reading) -> Option<String> {
    if r.source != "DSP" {
        return Some("goes around its protection".into());
    }
    if r.digital > DIGITAL || r.analog > ANALOG {
        return Some("is set too loud".into());
    }
    let f = r.firmware?;
    if !f.running {
        Some("protection is not running".into())
    } else if f.error {
        Some("protection reports an error".into())
    } else if !f.calibrated {
        Some("protection does not use the calibration".into())
    } else if f.degrees.is_nan() || f.degrees > HOTTEST {
        Some(format!("speaker is too hot ({:.0} C)", f.degrees))
    } else {
        None
    }
}

struct Watch<'a> {
    m: &'a dyn Mixer,
    names: HashMap<(&'static str, &'static str), String>,
}

const LIVE: [&str; 6] = [
    "HALO_STATE",
    "HALO_HEARTBEAT",
    "CSPL_STATE",
    "CSPL_ERRORNO",
    "CAL_SET_STATUS",
    "CSPL_TEMPERATURE",
];

impl<'a> Watch<'a> {
    fn new(m: &'a dyn Mixer) -> io::Result<Self> {
        let all = m.names()?;
        let mut names = HashMap::new();
        for amp in AMPS {
            for key in LIVE {
                let name = firmware_control(&all, amp, key)
                    .ok_or_else(|| wrong(format!("{amp}: its protection has no {key}")))?;
                names.insert((amp, key), name);
            }
        }
        Ok(Self { m, names })
    }

    fn read(&self, amp: &'static str, playing: bool) -> io::Result<Reading> {
        let number = |what: &str| {
            let v = self.m.get(&format!("{amp} {what}"))?;
            v.into_iter().max().ok_or_else(|| wrong("no value"))
        };
        let word = |key| firmware_word(self.m, &self.names[&(amp, key)]);
        let firmware = if playing {
            Some(Firmware {
                running: word("HALO_STATE")? == 2,
                error: word("CSPL_STATE")? != 0 || word("CSPL_ERRORNO")? != 0,
                calibrated: word("CAL_SET_STATUS")? == 2,
                degrees: f64::from(word("CSPL_TEMPERATURE")?) / 16384.0,
                beat: word("HALO_HEARTBEAT")?,
            })
        } else {
            None
        };
        Ok(Reading {
            source: self.m.item(&format!("{amp} PCM Source"))?,
            digital: number("Digital PCM Volume")?,
            analog: number("Analog PCM Volume")?,
            firmware,
        })
    }
}

/// Whether anything plays into the amplifiers. The card's first seven streams can be led there; the
/// fifth is a phone call and the sixth is everything else.
fn playing(root: &Path, card: u32) -> bool {
    (0..7).any(|n| {
        let status = root.join(format!("proc/asound/card{card}/pcm{n}p/sub0/status"));
        fs::read_to_string(status).is_ok_and(|t| t.starts_with("state: RUNNING"))
    })
}

/// Turns the rounds' readings into a verdict: a stream gets two seconds to start, a heartbeat may stand
/// still for three, and a control may fail to answer twice in a row.
#[derive(Default)]
pub struct Judge {
    playing_since: Option<Instant>,
    beats: HashMap<&'static str, (u32, Instant)>,
    unread: u32,
}

impl Judge {
    fn settled(&mut self, playing: bool, now: Instant) -> bool {
        if !playing {
            self.playing_since = None;
            self.beats.clear();
            return false;
        }
        now.duration_since(*self.playing_since.get_or_insert(now)) >= Duration::from_secs(2)
    }

    pub fn round(
        &mut self,
        playing: bool,
        now: Instant,
        read: &dyn Fn(&'static str, bool) -> io::Result<Reading>,
    ) -> io::Result<()> {
        let settled = self.settled(playing, now);
        for amp in AMPS {
            let r = match read(amp, settled) {
                Ok(r) => r,
                Err(e) => {
                    self.unread += 1;
                    if self.unread < 3 {
                        return Ok(());
                    }
                    return Err(wrong(format!("{amp} does not answer: {e}")));
                }
            };
            if let Some(what) = fault(&r) {
                return Err(wrong(format!("{amp} {what}")));
            }
            if let Some(f) = r.firmware {
                let last = self.beats.entry(amp).or_insert((f.beat, now));
                if last.0 != f.beat {
                    *last = (f.beat, now);
                } else if now.duration_since(last.1) >= Duration::from_secs(3) {
                    return Err(wrong(format!("{amp} protection has stopped")));
                }
            }
        }
        self.unread = 0;
        Ok(())
    }
}

/// Protects the amplifiers, then watches them until `stopping` says so or something is wrong. Either way
/// they end up muted.
pub fn run(
    root: &Path,
    retry: bool,
    stopping: &dyn Fn(Duration) -> bool,
    ready: &dyn Fn(),
) -> bool {
    let start = marker::begin(root, "speakers-starting", retry);
    if let Err(e) = start {
        silence(root, &e.to_string());
        return false;
    }
    let result = guard(root, stopping, ready);
    let _ = marker::end(root, "speakers-starting");
    match &result {
        Ok(()) => silence(root, "stopped"),
        Err(e) => silence(root, &e.to_string()),
    }
    result.is_ok()
}

fn guard(root: &Path, stopping: &dyn Fn(Duration) -> bool, ready: &dyn Fn()) -> io::Result<()> {
    let mut log = KernelLog::follow(root)?;
    let card = load_driver(root)?;
    mute(&card)?;
    awake(root, true)?;
    for file in FIRMWARE {
        let there = ["usr/lib/firmware/updates/cirrus", "usr/lib/firmware/cirrus"]
            .iter()
            .any(|d| {
                ["", ".zst", ".xz"]
                    .iter()
                    .any(|x| root.join(d).join(format!("{file}{x}")).exists())
            });
        if !there {
            return Err(wrong(format!("the protection firmware {file} is missing")));
        }
    }
    let calibration = factory_calibration(root)?;
    arm(&card, &calibration, &|| {
        awake(root, false)?;
        let watch = Watch::new(&card)?;
        for amp in AMPS {
            if let Some(what) = fault(&Reading {
                digital: DIGITAL,
                ..watch.read(amp, false)?
            }) {
                return Err(wrong(format!("{amp} {what}")));
            }
        }
        KernelLog::follow(root).map(|_| ())
    })?;
    log.trouble()?;
    marker::end(root, "speakers-starting")?;
    tell(root, true, "protected");
    println!("speakers: protected, digital {DIGITAL}, analog {ANALOG}");
    ready();

    let number = find_card(root).ok_or_else(|| wrong("the sound card has gone"))?;
    let watch = Watch::new(&card)?;
    let mut judge = Judge::default();
    while !stopping(Duration::from_secs(1)) {
        log.trouble()?;
        awake(root, false)?;
        judge.round(playing(root, number), Instant::now(), &|amp, live| {
            watch.read(amp, live)
        })?;
        tell(root, true, "protected");
    }
    Ok(())
}

/// Brings the card up with both amplifiers muted and nothing more, so the microphones work.
pub fn microphones_only(root: &Path) -> io::Result<()> {
    let card = load_driver(root)?;
    mute(&card)?;
    tell(root, false, "microphones only");
    let _ = io::stdout().flush();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::{self, Fake};

    fn levels(m: &Fake) -> Vec<i64> {
        AMPS.iter()
            .map(|a| m.get(&format!("{a} Digital PCM Volume")).unwrap()[0])
            .collect()
    }

    fn fine() -> io::Result<()> {
        Ok(())
    }

    #[test]
    fn unmuting_is_the_last_thing_that_happens() {
        let m = Fake::with_firmware();
        arm(&m, &fake::calibration(), &fine).unwrap();
        assert_eq!(levels(&m), [DIGITAL, DIGITAL]);
        let log = m.log();
        let loud = log
            .iter()
            .position(|(n, v)| n.ends_with("Digital PCM Volume") && *v != 0)
            .unwrap();
        assert!(log[loud..]
            .iter()
            .all(|(n, _)| n.ends_with("Digital PCM Volume")));
        for amp in AMPS {
            assert_eq!(m.item(&format!("{amp} PCM Source")).unwrap(), "DSP");
            assert_eq!(
                m.get(&format!("{amp} Analog PCM Volume")).unwrap(),
                [ANALOG]
            );
        }
    }

    #[test]
    fn nothing_plays_without_the_firmware() {
        let m = Fake::without_firmware();
        m.set("Top Digital PCM Volume", 657).unwrap();
        assert!(arm(&m, &fake::calibration(), &fine).is_err());
        assert_eq!(levels(&m), [0, 0]);
        assert!(m
            .log()
            .iter()
            .skip(1)
            .all(|(n, v)| !n.ends_with("Digital PCM Volume") || *v == 0));
    }

    #[test]
    fn every_failing_step_leaves_both_muted() {
        let m = Fake::with_firmware();
        arm(&m, &fake::calibration(), &fine).unwrap();
        let steps: Vec<String> = m.log().into_iter().map(|(n, _)| n).collect();
        for step in steps {
            if step.ends_with("Digital PCM Volume") {
                continue;
            }
            let m = Fake::with_firmware();
            m.fail(&step);
            assert!(arm(&m, &fake::calibration(), &fine).is_err(), "{step}");
            assert_eq!(levels(&m), [0, 0], "{step}");
        }
        let m = Fake::with_firmware();
        assert!(arm(&m, &fake::calibration(), &|| Err(wrong("ill"))).is_err());
        assert_eq!(levels(&m), [0, 0]);
    }

    #[test]
    fn a_call_is_private_unless_asked_and_a_fault_wins_every_race() {
        let m = Fake::with_firmware();
        arm(&m, &fake::calibration(), &fine).unwrap();
        let analog = |a: &str| m.get(&format!("{a} Analog PCM Volume")).unwrap()[0];
        set_loudness(&m, Loudness::Ear, &|| true).unwrap();
        assert_eq!((levels(&m), analog("Top")), (vec![697, 0], 6));
        set_loudness(&m, Loudness::Loud, &|| true).unwrap();
        assert_eq!(
            (levels(&m), analog("Top"), analog("Bottom")),
            (vec![737, 737], 6, 10)
        );
        set_loudness(&m, Loudness::Everyday, &|| true).unwrap();
        assert_eq!(
            (levels(&m), analog("Top")),
            (vec![DIGITAL, DIGITAL], ANALOG)
        );
        // The watchdog mutes between our two looks
        let looks = std::cell::Cell::new(0);
        let once = || looks.replace(looks.get() + 1) == 0;
        assert!(set_loudness(&m, Loudness::Loud, &once).is_err());
        assert_eq!(levels(&m), [0, 0]);
        // And muted ones are never brought back by a call
        assert!(set_loudness(&m, Loudness::Everyday, &|| false).is_err());
        assert_eq!(levels(&m), [0, 0]);
    }

    #[test]
    fn a_bad_calibration_is_refused() {
        let raw = fake::calibration_bytes();
        assert!(calibration(&raw).is_ok());
        assert!(calibration(&raw[..40]).is_err());
        assert!(calibration(&[]).is_err());
        for (at, value) in [(4, 0), (8, 9), (12, 200), (24, 0)] {
            let mut bad = raw.clone();
            bad[at] = value;
            assert!(calibration(&bad).is_err(), "byte {at}");
        }
    }

    fn well() -> Reading {
        Reading {
            source: "DSP".into(),
            digital: DIGITAL,
            analog: ANALOG,
            firmware: Some(Firmware {
                running: true,
                error: false,
                calibrated: true,
                degrees: 31.0,
                beat: 1,
            }),
        }
    }

    #[test]
    fn faults_are_seen() {
        assert_eq!(fault(&well()), None);
        let with = |f: &dyn Fn(&mut Reading, &mut Firmware)| {
            let mut r = well();
            let mut w = r.firmware.unwrap();
            f(&mut r, &mut w);
            r.firmware = Some(w);
            fault(&r).is_some()
        };
        assert!(with(&|r, _| r.source = "ASP".into()));
        assert!(with(&|r, _| r.digital = DIGITAL + 1));
        assert!(with(&|r, _| r.analog = ANALOG + 1));
        assert!(with(&|_, w| w.running = false));
        assert!(with(&|_, w| w.error = true));
        assert!(with(&|_, w| w.calibrated = false));
        assert!(with(&|_, w| w.degrees = 80.5));
        assert!(broken("3,1,2,-;cs35l41 spi1.0: CSPL Error Detected"));
        assert!(broken(
            "3,1,2,-;cs35l41 spi1.0: Failed to set mailbox cmd 2: -110"
        ));
        assert!(!broken(
            "3,1,2,-;cs35l41 spi1.0: Failed to set mailbox cmd 1: -110"
        ));
        assert!(broken("3,1,2,-;PRE_PMU: Top DSP1 event failed: -5"));
        assert!(!broken("6,1,2,-;usb 1-1: new device"));
    }

    #[test]
    fn a_still_heartbeat_and_silent_controls_count_after_a_while() {
        let t0 = Instant::now();
        let at = |s| t0 + Duration::from_secs(s);
        let mut j = Judge::default();
        let same = |_, live: bool| {
            Ok(Reading {
                firmware: well().firmware.filter(|_| live),
                ..well()
            })
        };
        for s in 0..5 {
            assert!(j.round(true, at(s), &same).is_ok(), "{s}");
        }
        assert!(j.round(true, at(5), &same).is_err());
        assert!(j.round(false, at(6), &same).is_ok());
        assert!(j.round(true, at(7), &same).is_ok());

        let mut j = Judge::default();
        let deaf = |_, _: bool| Err(wrong("no"));
        assert!(j.round(false, at(0), &deaf).is_ok());
        assert!(j.round(false, at(1), &deaf).is_ok());
        assert!(j.round(false, at(2), &deaf).is_err());
    }

    #[test]
    fn long_control_names_are_found() {
        let long = "Bottom DSP1 Protection cd PDATE_PARAMS_CONFIG";
        assert_eq!(long.len(), 45);
        let names: Vec<String> = [
            "Top DSP1 Protection 0a CAL_R",
            "Top DSP1 Protection cd CAL_R",
            "Bottom DSP1 Protection cd CAL_SET_STATUS",
        ]
        .map(String::from)
        .into();
        let found = |a, k| firmware_control(&names, a, k);
        assert_eq!(found("Top", "CAL_R").unwrap(), names[1]);
        assert_eq!(found("Bottom", "CAL_R"), None);
        assert_eq!(found("Bottom", "CAL_SET_STATUS").unwrap(), names[2]);
    }

    #[test]
    fn protection_is_only_believed_while_fresh() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!protected(dir.path()));
        tell(dir.path(), true, "protected");
        assert!(protected(dir.path()));
        tell(dir.path(), false, "stopped");
        assert!(!protected(dir.path()));
        tell(dir.path(), true, "protected");
        let f = File::options()
            .write(true)
            .open(dir.path().join(STATE))
            .unwrap();
        f.set_modified(std::time::SystemTime::now() - Duration::from_secs(20))
            .unwrap();
        assert!(!protected(dir.path()));
    }
}
