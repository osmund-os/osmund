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
use sha2::{Digest, Sha256};

use crate::alsa::{find_card, wrong, Card, Mixer, Shape, Stream};
use crate::{marker, modprobe};

pub const AMPS: [&str; 2] = ["Top", "Bottom"];
/// The highest each control is ever set to, by anyone
const DIGITAL_MOST: i64 = 817;
const ANALOG_MOST: i64 = 17;

/// Whether this phone's protection was seen to work while it played, see [`verify`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trust {
    Checked,
    Unchecked,
    /// Checked, and louder: the test in `trial` got up to this digital level at full analog gain on this
    /// phone, with the voltage booster on and with coils that were really measured
    Proven(i64),
}

/// One amplifier's two controls: digital in steps of an eighth of a decibel, and analog in decibels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Level {
    pub digital: i64,
    pub analog: i64,
}

const fn level(digital: i64, analog: i64) -> Level {
    Level { digital, analog }
}

impl Trust {
    /// How music, rings and tones play, and the most a phone that was not checked may have.
    pub const fn everyday(self) -> Level {
        match self {
            Self::Checked => level(757, 17),
            Self::Proven(digital) => level(digital, ANALOG_MOST),
            Self::Unchecked => level(737, 10),
        }
    }

    /// The hard rule. Together the two controls may be 9.5 dB over 737/10: from there on, a phone has to have
    /// shown in the test that its protection measures the coils. A muted amplifier has no level.
    pub fn allows(self, l: Level) -> bool {
        l.digital == 0
            || match self {
                Self::Checked => {
                    l.digital <= DIGITAL_MOST
                        && l.analog <= ANALOG_MOST
                        && (l.digital - 737) + 8 * (l.analog - 10) <= 76
                }
                Self::Unchecked => l.digital <= 737 && l.analog <= 10,
                Self::Proven(digital) => {
                    Self::Checked.allows(l)
                        || (l.digital <= digital.min(DIGITAL_MOST) && l.analog <= ANALOG_MOST)
                }
            }
    }
}

/// The kernel's limits; without them in force something is wrong with the card
const KERNEL: [(&str, i64); 2] = [("Digital PCM Volume", 817), ("Analog PCM Volume", 17)];
pub(crate) const HOTTEST: f64 = 65.0;
const COLDEST: f64 = 10.0;

const DRIVER: &str = "sys/bus/spi/drivers/cs35l41";
const STATE: &str = "run/osmund-sound/speakers.json";
/// Names the firmware that passed `verify` on this phone
const CHECKED: &str = "var/lib/osmund-sound/checked";
/// The level that `keep` chose after the test, for this firmware
const PROVEN: &str = "var/lib/osmund-sound/proven.json";
/// Every level the test may prove, lowest first
pub const LADDER: [i64; 3] = [777, 797, DIGITAL_MOST];
const FIRMWARE: [&str; 3] = [
    "cs35l41-dsp1-spk-prot-raven.wmfw",
    "cs35l41-dsp1-spk-prot-raven-top.bin",
    "cs35l41-dsp1-spk-prot-raven-bottom.bin",
];

pub(crate) fn wait_for(limit: Duration, mut ready: impl FnMut() -> bool) -> bool {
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
pub(crate) fn factory_calibration(root: &Path) -> io::Result<[Calibration; 2]> {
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

/// Which firmware file is used: the first of the places the kernel looks in.
fn firmware_file(root: &Path, name: &str) -> io::Result<PathBuf> {
    ["usr/lib/firmware/updates/cirrus", "usr/lib/firmware/cirrus"]
        .iter()
        .flat_map(|d| ["", ".zst", ".xz"].map(|x| root.join(d).join(format!("{name}{x}"))))
        .find(|p| p.exists())
        .ok_or_else(|| wrong(format!("the protection firmware {name} is missing")))
}

/// Names the protection firmware and its two tunings, all three as one.
pub fn firmware_digest(root: &Path) -> io::Result<String> {
    let mut sum = Sha256::new();
    for name in FIRMWARE {
        sum.update(Sha256::digest(fs::read(firmware_file(root, name)?)?));
    }
    Ok(sum.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Everything the protection needs, without touching the amplifiers.
pub fn check(root: &Path) -> io::Result<()> {
    firmware_digest(root)?;
    factory_calibration(root).map(|_| ())
}

/// The full name of one of the firmware's controls. The kernel shortens long names to 43 letters by
/// cutting the front of the last word. The protection algorithm is the one called "cd".
pub(crate) fn firmware_control(names: &[String], amp: &str, key: &str) -> Option<String> {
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

pub(crate) fn firmware_word(m: &dyn Mixer, name: &str) -> io::Result<u32> {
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
    trust: Trust,
    healthy: &dyn Fn() -> io::Result<()>,
) -> io::Result<()> {
    let usual = trust.everyday();
    let done = mute(m)
        .and_then(|()| protect(m, calibration, usual.analog))
        .and_then(|()| healthy())
        .and_then(|()| {
            AMPS.iter().try_for_each(|amp| {
                set_number(m, &format!("{amp} Digital PCM Volume"), usual.digital)
            })
        });
    if done.is_err() {
        mute(m)?;
    }
    done
}

fn protect(m: &dyn Mixer, calibration: &[Calibration; 2], analog: i64) -> io::Result<()> {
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
        set_number(m, &format!("{amp} Analog PCM Volume"), analog)?;
    }
    Ok(())
}

/// How loud the amplifiers are, and which of them play.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Loudness {
    /// Music and everything else
    Everyday,
    /// A call held to the ear: the top one alone, this loud from 0 to 100
    Ear(u8),
    /// A call on the loudspeaker
    Loud(u8),
}

/// Longer than the watchdog takes to read both controls of an amplifier
const ONE_LOOK: Duration = Duration::from_millis(if cfg!(test) { 1 } else { 250 });

/// Changes the loudness of protected amplifiers. If the watchdog mutes them meanwhile, they stay muted:
/// it says so before it mutes, and we look again after we have changed anything.
pub fn set_loudness(
    m: &dyn Mixer,
    loudness: Loudness,
    protected: &dyn Fn() -> Option<Trust>,
) -> io::Result<()> {
    let trust = protected().ok_or_else(|| wrong("The speakers' protection is not running"))?;
    let usual = trust.everyday();
    // A call's volume is the last 20 dB below where it may go
    let voice = |most: i64, volume: u8| most - 160 + i64::from(volume.min(100)) * 160 / 100;
    let muted = level(0, usual.analog);
    // A call comes on one channel, the top one's. On the loudspeaker the bottom one listens to it too
    let (top, bottom, second) = match loudness {
        Loudness::Everyday => (usual, usual, "ASPRX1"),
        Loudness::Ear(v) => {
            let most = match trust {
                Trust::Checked | Trust::Proven(_) => 817, // what Android uses at the ear
                Trust::Unchecked => 737,
            };
            (level(voice(most, v), 6), muted, "ASPRX1")
        }
        Loudness::Loud(v) => {
            let l = level(voice(usual.digital, v), usual.analog);
            (l, l, "ASPRX2")
        }
    };
    if !trust.allows(top) || !trust.allows(bottom) {
        return Err(wrong("that is too loud"));
    }
    let done = change_levels(m, top, bottom, second);
    if done.is_ok() && protected().is_some() {
        return Ok(());
    }
    mute(m)?;
    done.and_then(|()| Err(wrong("The speakers' protection has stopped")))
}

/// The digital level is put down before the analog gain changes, for long enough that nobody can see an old
/// value of one beside a new value of the other. Neither the coils nor the watchdog meet a pair that is too
/// loud.
pub(crate) fn change_levels(
    m: &dyn Mixer,
    top: Level,
    bottom: Level,
    second: &str,
) -> io::Result<()> {
    let same = |amp: &str, analog: i64| -> io::Result<bool> {
        Ok(m.get(&format!("{amp} Analog PCM Volume"))?
            .iter()
            .all(|v| *v == analog))
    };
    let new_gain = !same("Top", top.analog)? || !same("Bottom", bottom.analog)?;
    if new_gain {
        set_number(m, "Bottom Digital PCM Volume", 0)?;
        set_number(m, "Top Digital PCM Volume", 577)?;
        sleep(ONE_LOOK);
    }
    set_choice(m, "Bottom DSP RX2 Source", second)?;
    if new_gain {
        set_number(m, "Top Analog PCM Volume", top.analog)?;
        set_number(m, "Bottom Analog PCM Volume", bottom.analog)?;
    }
    set_number(m, "Bottom Digital PCM Volume", bottom.digital)?;
    set_number(m, "Top Digital PCM Volume", top.digital)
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

pub(crate) struct KernelLog(File);

impl KernelLog {
    /// From here on; what the log holds already is not looked at.
    pub(crate) fn follow(root: &Path) -> io::Result<Self> {
        let mut log = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(root.join("dev/kmsg"))?;
        log.seek(SeekFrom::End(0))?;
        Ok(Self(log))
    }
    pub(crate) fn trouble(&mut self) -> io::Result<()> {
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
pub(crate) fn awake(root: &Path, set: bool) -> io::Result<()> {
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
    tell(root, None, why); // first, see set_loudness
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

/// `trust` is given for protected amplifiers only.
fn tell(root: &Path, trust: Option<Trust>, text: &str) {
    let path = root.join(STATE);
    let fresh = path.with_extension("new");
    let written = fs::create_dir_all(path.parent().unwrap_or(root))
        .and_then(|()| {
            fs::write(
                &fresh,
                json!({
                    "protected": trust.is_some(),
                    "checked": trust.is_some_and(|t| t != Trust::Unchecked),
                    "proven": match trust { Some(Trust::Proven(d)) => d, _ => 0 },
                    "text": text,
                })
                .to_string(),
            )
        })
        .and_then(|()| fs::rename(&fresh, &path));
    if written.is_err() {
        println!("speakers: the state file can't be written");
    }
}

/// Whether the watchdog said within the last few seconds that all is well, and how far this phone is trusted.
pub fn protected(root: &Path) -> Option<Trust> {
    let path = root.join(STATE);
    let fresh = fs::metadata(&path)
        .and_then(|m| m.modified())
        .is_ok_and(|t| t.elapsed().is_ok_and(|age| age < Duration::from_secs(5)));
    let said = fs::read_to_string(&path)
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok());
    let said = said.filter(|v| fresh && v["protected"] == true)?;
    Some(match said["proven"].as_i64() {
        Some(d) if LADDER.contains(&d) => Trust::Proven(d),
        _ if said["checked"] == true => Trust::Checked,
        _ => Trust::Unchecked,
    })
}

/// The level kept after the test, if it was for this firmware.
fn proven(root: &Path, firmware: &str) -> Option<i64> {
    let text = fs::read_to_string(root.join(PROVEN)).ok()?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    let digital = v["digital"].as_i64().filter(|d| LADDER.contains(d))?;
    (v["firmware"] == firmware).then_some(digital)
}

/// The level that is kept for the firmware now installed.
pub fn kept(root: &Path) -> io::Result<Option<i64>> {
    firmware_digest(root).map(|f| proven(root, &f))
}

/// Notes what the test found. `None` goes back to the everyday level.
pub fn prove(root: &Path, digital: Option<i64>) -> io::Result<()> {
    let path = root.join(PROVEN);
    let Some(digital) = digital else {
        return match fs::remove_file(&path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    };
    let text = json!({"firmware": firmware_digest(root)?, "digital": digital}).to_string();
    fs::write(&path, text)?;
    File::open(&path)?.sync_all()
}

fn booster(root: &Path) -> Option<bool> {
    let path = root.join("sys/module/snd_soc_cs35l41/parameters/boost_en");
    fs::read_to_string(path).ok().map(|t| t.trim() == "Y")
}

/// Brings the card up with fresh amplifiers. The voltage booster droops and crackles at low levels, and at high
/// ones there is no headroom without it. The driver takes that setting only while it loads.
pub fn load_driver(root: &Path, boost: bool) -> io::Result<Card> {
    let loaded = root.join("sys/module/snd_soc_cs35l41").exists();
    let mut names = Vec::new();
    if loaded {
        println!("speakers: resetting the amplifiers");
        if let Some(n) = find_card(root) {
            let _ = Card::open(n).and_then(|c| mute(&c));
        }
        names = unbind(root)?;
        if !wait_for(Duration::from_secs(20), || find_card(root).is_none()) {
            return Err(wrong("the old sound card does not go away"));
        }
    }
    let wrong_way = booster(root).is_some_and(|b| b != boost);
    if loaded && !wrong_way {
        for name in names {
            fs::write(root.join(DRIVER).join("bind"), name)?;
        }
    } else {
        if loaded {
            // Their users went with the card
            modprobe("-r", &["snd_soc_cs35l41_spi"])?;
            if root.join("sys/module/snd_soc_cs35l41").exists() {
                modprobe("-r", &["snd_soc_cs35l41"])?;
            }
        }
        // An older kernel has no such setting, and then the second line does it all
        let _ = modprobe(
            "snd_soc_cs35l41",
            &[if boost { "boost_en=Y" } else { "boost_en=N" }],
        );
        modprobe("snd_soc_cs35l41_spi", &[])?;
    }
    if booster(root).unwrap_or(true) != boost {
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
pub fn fault(r: &Reading, trust: Trust) -> Option<String> {
    if r.source != "DSP" {
        return Some("goes around its protection".into());
    }
    if !trust.allows(level(r.digital, r.analog)) {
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

pub(crate) struct Watch<'a> {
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
    pub(crate) fn new(m: &'a dyn Mixer) -> io::Result<Self> {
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

    pub(crate) fn read(&self, amp: &'static str, playing: bool) -> io::Result<Reading> {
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
pub(crate) fn playing(root: &Path, card: u32) -> bool {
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
        trust: Trust,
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
            if let Some(what) = fault(&r, trust) {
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
    let firmware = firmware_digest(root)?;
    let checked = fs::read_to_string(root.join(CHECKED)).is_ok_and(|t| t.trim() == firmware);
    let louder = proven(root, &firmware).filter(|_| checked);
    let card = load_driver(root, louder.is_some())?;
    mute(&card)?;
    awake(root, true)?;
    // The kernel allows more than 10 only when it is told that there is protection
    let most = |what: &str, want: i64| {
        AMPS.iter()
            .all(|a| card.max(&format!("{a} {what}")).is_ok_and(|m| m >= want))
    };
    let room = most("Digital PCM Volume", DIGITAL_MOST) && most("Analog PCM Volume", ANALOG_MOST);
    let trust = match louder {
        Some(digital) if room && booster(root) == Some(true) => Trust::Proven(digital),
        _ if checked && room => Trust::Checked,
        _ => Trust::Unchecked,
    };
    let calibration = factory_calibration(root)?;
    arm(&card, &calibration, trust, &|| {
        awake(root, false)?;
        let watch = Watch::new(&card)?;
        for amp in AMPS {
            if let Some(what) = fault(&watch.read(amp, false)?, trust) {
                return Err(wrong(format!("{amp} {what}")));
            }
        }
        KernelLog::follow(root).map(|_| ())
    })?;
    log.trouble()?;
    marker::end(root, "speakers-starting")?;
    tell(root, Some(trust), "protected");
    let usual = trust.everyday();
    println!(
        "speakers: protected, digital {}, analog {}",
        usual.digital, usual.analog
    );
    ready();

    let number = find_card(root).ok_or_else(|| wrong("the sound card has gone"))?;
    let watch = Watch::new(&card)?;
    let mut judge = Judge::default();
    while !stopping(Duration::from_secs(1)) {
        log.trouble()?;
        awake(root, false)?;
        judge.round(
            playing(root, number),
            trust,
            Instant::now(),
            &|amp, live| watch.read(amp, live),
        )?;
        tell(root, Some(trust), "protected");
    }
    Ok(())
}

/// How the check's readings of one amplifier must be. The first and last heartbeat are compared.
fn alive(amp: &str, seen: &[Firmware]) -> io::Result<()> {
    let bad = |what: &str| Err(wrong(format!("{amp}: {what}")));
    let (Some(first), Some(last)) = (seen.first(), seen.last()) else {
        return bad("nothing was read");
    };
    if seen.iter().any(|f| !f.running || f.error || !f.calibrated) {
        bad("its protection does not run as it should")
    } else if first.beat == last.beat {
        bad("its protection stands still")
    } else if seen
        .iter()
        .any(|f| !(COLDEST..=HOTTEST).contains(&f.degrees))
    {
        bad("its coil's heat makes no sense")
    } else {
        Ok(())
    }
}

/// A short tune of our own at about -20 dBFS, five seconds, as 16-bit stereo at 48 kHz. Each note has
/// overtones and rings on under the next, so both speakers are driven over most of their range throughout.
fn test_sound() -> Vec<u8> {
    const RATE: usize = 48_000;
    const LENGTH: usize = 5 * RATE;
    const BEAT: f64 = 0.25;
    // (beat, keys counted as on a piano's 440 Hz = 69)
    const TUNE: [(u32, &[u32]); 13] = [
        (0, &[60, 64, 76]),
        (1, &[79]),
        (2, &[67, 84]),
        (4, &[59, 62, 83]),
        (5, &[79]),
        (6, &[67, 81]),
        (8, &[57, 60, 76]),
        (9, &[79]),
        (10, &[64, 88]),
        (12, &[53, 57, 86]),
        (13, &[84]),
        (14, &[55, 62, 83]),
        (16, &[60, 64, 67, 84]),
    ];
    let mut wave = vec![0.0_f64; LENGTH];
    for (beat, keys) in TUNE {
        let start = (f64::from(beat) * BEAT * RATE as f64) as usize;
        for key in keys {
            let pitch = 440.0 * 2.0_f64.powf((f64::from(*key) - 69.0) / 12.0);
            for (i, out) in wave[start..].iter_mut().enumerate() {
                let t = i as f64 / RATE as f64;
                let ring = (t * 150.0).min(1.0) * (-t * 1.6).exp();
                *out += ring
                    * (1..=8)
                        .map(|n| {
                            let n = f64::from(n);
                            (std::f64::consts::TAU * pitch * n * t).sin() / n
                        })
                        .sum::<f64>();
            }
        }
    }
    let power = wave.iter().map(|v| v * v).sum::<f64>() / LENGTH as f64;
    let loud = 32767.0 * 0.1 / power.sqrt();
    wave.iter()
        .enumerate()
        .flat_map(|(i, v)| {
            let fade = ((LENGTH - i) as f64 / (RATE as f64 / 20.0)).min(1.0);
            let v = (v * loud * fade).clamp(-32767.0, 32767.0) as i16;
            [v, v].map(i16::to_le_bytes).concat()
        })
        .collect()
}

/// Plays a test sound at the safe level while the watchdog runs, and notes this phone's firmware as checked
/// when the protection of both amplifiers was seen to work.
pub fn verify(root: &Path) -> io::Result<()> {
    if protected(root).is_none() {
        return Err(wrong("The speakers' protection is not running"));
    }
    let number = find_card(root).ok_or_else(|| wrong("There is no sound card"))?;
    let card = Card::open(number)?;
    if playing(root, number) {
        return Err(wrong("Something is playing; stop it first"));
    }
    for (name, item) in [
        ("TDM_0_RX Format", "S32_LE"),
        ("TDM_0_RX Chan", "Four"),
        ("TDM_0_RX Sample Rate", "SR_48K"),
    ] {
        card.set_item(name, item)?;
    }
    const WAY: &str = "TDM_0_RX Mixer EP6";
    let before = card.get(WAY)?.first().copied().unwrap_or(0);
    card.set(WAY, 1)?;
    let result = listen(root, &card);
    card.set(WAY, before)?;
    result?;
    let path = root.join(CHECKED);
    fs::write(&path, firmware_digest(root)?)?;
    File::open(&path)?.sync_all()
}

fn listen(root: &Path, card: &Card) -> io::Result<()> {
    let shape = Shape {
        channels: 2,
        rate: 48_000,
    };
    let mut out = None;
    // The sound server lets go of the card a few seconds after the last sound
    wait_for(Duration::from_secs(15), || {
        out = Stream::open(card, 5, false, shape).ok();
        out.is_some()
    });
    let mut out = out.ok_or_else(|| wrong("The sound card is in use"))?;
    let player = std::thread::spawn(move || out.play(&test_sound()));
    let watch = Watch::new(card)?;
    let mut seen: [Vec<Firmware>; 2] = Default::default();
    sleep(Duration::from_millis(1500));
    while !player.is_finished() && seen[0].len() < 6 {
        for (amp, seen) in AMPS.into_iter().zip(&mut seen) {
            let r = watch.read(amp, true)?;
            let trust = protected(root).ok_or_else(|| wrong("The protection stopped meanwhile"))?;
            if let Some(what) = fault(&r, trust) {
                return Err(wrong(format!("{amp} {what}")));
            }
            if r.digital != trust.everyday().digital {
                return Err(wrong(format!("{amp} is not at its everyday level")));
            }
            seen.extend(r.firmware);
        }
        sleep(Duration::from_millis(500));
    }
    if seen[0].len() < 4 {
        return Err(wrong("The test sound did not play long enough"));
    }
    player
        .join()
        .map_err(|_| wrong("The test sound broke off"))??;
    for (amp, seen) in AMPS.iter().zip(&seen) {
        alive(amp, seen)?;
        let last = seen.last().map_or(0.0, |f| f.degrees);
        println!("speakers: {amp}: protection works, coil at {last:.0} C");
    }
    Ok(())
}

/// Brings the card up with both amplifiers muted and nothing more, so the microphones work.
pub fn microphones_only(root: &Path) -> io::Result<()> {
    let card = load_driver(root, false)?;
    mute(&card)?;
    tell(root, None, "microphones only");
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
        arm(&m, &fake::calibration(), Trust::Unchecked, &fine).unwrap();
        assert_eq!(levels(&m), [737, 737]);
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
            assert_eq!(m.get(&format!("{amp} Analog PCM Volume")).unwrap(), [10]);
        }
    }

    #[test]
    fn nothing_plays_without_the_firmware() {
        let m = Fake::without_firmware();
        m.set("Top Digital PCM Volume", 657).unwrap();
        assert!(arm(&m, &fake::calibration(), Trust::Unchecked, &fine).is_err());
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
        arm(&m, &fake::calibration(), Trust::Unchecked, &fine).unwrap();
        let steps: Vec<String> = m.log().into_iter().map(|(n, _)| n).collect();
        for step in steps {
            if step.ends_with("Digital PCM Volume") {
                continue;
            }
            let m = Fake::with_firmware();
            m.fail(&step);
            assert!(
                arm(&m, &fake::calibration(), Trust::Unchecked, &fine).is_err(),
                "{step}"
            );
            assert_eq!(levels(&m), [0, 0], "{step}");
        }
        let m = Fake::with_firmware();
        assert!(
            arm(&m, &fake::calibration(), Trust::Unchecked, &|| Err(wrong(
                "ill"
            )))
            .is_err()
        );
        assert_eq!(levels(&m), [0, 0]);
    }

    #[test]
    fn a_call_is_private_unless_asked_and_a_fault_wins_every_race() {
        let m = Fake::with_firmware();
        arm(&m, &fake::calibration(), Trust::Unchecked, &fine).unwrap();
        let analog = |a: &str| m.get(&format!("{a} Analog PCM Volume")).unwrap()[0];
        let second = |want| m.item("Bottom DSP RX2 Source").unwrap() == want;
        let now = || (levels(&m), analog("Top"), analog("Bottom"));
        let set = |l| set_loudness(&m, l, &|| Some(Trust::Checked)).unwrap();
        set(Loudness::Ear(100));
        assert_eq!(now(), (vec![817, 0], 6, 17));
        set(Loudness::Ear(0));
        assert_eq!(now(), (vec![657, 0], 6, 17));
        assert!(second("ASPRX1"));
        set(Loudness::Loud(100));
        assert_eq!(now(), (vec![757, 757], 17, 17));
        assert!(second("ASPRX2"));
        // The same gain: only the digital level moves
        let before = m.log().len();
        set(Loudness::Loud(50));
        assert_eq!(now(), (vec![677, 677], 17, 17));
        assert!(m.log()[before..].iter().all(|(n, _)| !n.contains("Analog")));
        set(Loudness::Everyday);
        assert_eq!(now(), (vec![757, 757], 17, 17));
        assert!(second("ASPRX1"));
        // A phone that was never checked
        let set = |l| set_loudness(&m, l, &|| Some(Trust::Unchecked)).unwrap();
        set(Loudness::Everyday);
        assert_eq!(now(), (vec![737, 737], 10, 10));
        set(Loudness::Loud(100));
        assert_eq!(now(), (vec![737, 737], 10, 10));
        set(Loudness::Ear(100));
        assert_eq!(now(), (vec![737, 0], 6, 10));
        // The watchdog mutes between our two looks
        let looks = std::cell::Cell::new(0);
        let once = || (looks.replace(looks.get() + 1) == 0).then_some(Trust::Checked);
        assert!(set_loudness(&m, Loudness::Loud(100), &once).is_err());
        assert_eq!(levels(&m), [0, 0]);
        // And muted ones are never brought back by a call
        assert!(set_loudness(&m, Loudness::Everyday, &|| None).is_err());
        assert_eq!(levels(&m), [0, 0]);
    }

    #[test]
    fn no_step_of_any_change_is_ever_too_loud() {
        let ways = [
            Loudness::Everyday,
            Loudness::Ear(100),
            Loudness::Ear(0),
            Loudness::Loud(100),
            Loudness::Loud(0),
        ];
        for trust in [Trust::Checked, Trust::Unchecked, Trust::Proven(797)] {
            for from in ways {
                for to in ways {
                    let m = Fake::with_firmware();
                    arm(&m, &fake::calibration(), trust, &fine).unwrap();
                    set_loudness(&m, from, &|| Some(trust)).unwrap();
                    let mut at: HashMap<String, i64> = m.values().into_iter().collect();
                    let before = m.log().len();
                    set_loudness(&m, to, &|| Some(trust)).unwrap();
                    let mut was = at.clone();
                    for (name, value) in &m.log()[before..] {
                        at.insert(name.clone(), *value);
                        for amp in AMPS {
                            let digital = format!("{amp} Digital PCM Volume");
                            let analog = format!("{amp} Analog PCM Volume");
                            // Also as the watchdog may see it: the digital level from just before
                            for seen in [&at, &was] {
                                assert!(
                                    trust.allows(level(seen[&digital], at[&analog])),
                                    "{from:?} to {to:?}: {name}"
                                );
                            }
                        }
                        was = at.clone();
                    }
                }
            }
        }
    }

    #[test]
    fn the_hard_rule_holds() {
        let ok = |d, a| Trust::Checked.allows(level(d, a));
        assert!(
            ok(757, 17) && ok(817, 6) && ok(737, 17) && ok(737, 10) && ok(0, 17) && ok(813, 10)
        );
        assert!(!ok(758, 17) && !ok(817, 17) && !ok(777, 17) && !ok(817, 10) && !ok(818, 0));
        assert!(!ok(577, 18));
        let ok = |d, a| Trust::Proven(777).allows(level(d, a));
        assert!(ok(777, 17) && ok(817, 6) && ok(813, 10));
        assert!(!ok(778, 17) && !ok(817, 17) && !ok(777, 18) && !ok(817, 10));
        let ok = |d, a| Trust::Unchecked.allows(level(d, a));
        assert!(ok(737, 10) && !ok(738, 10) && !ok(737, 11) && !ok(738, 6));
    }

    #[test]
    fn the_check_wants_a_living_protection() {
        let f = |beat, degrees| Firmware {
            beat,
            degrees,
            ..well().firmware.unwrap()
        };
        assert!(alive("Top", &[f(1, 25.0), f(2, 30.0)]).is_ok());
        assert!(alive("Top", &[]).is_err());
        assert!(alive("Top", &[f(1, 25.0), f(1, 25.0)]).is_err());
        assert!(alive("Top", &[f(1, 25.0), f(2, 66.0)]).is_err());
        assert!(alive("Top", &[f(1, 9.0), f(2, 25.0)]).is_err());
        let still = Firmware {
            calibrated: false,
            ..f(3, 25.0)
        };
        assert!(alive("Top", &[f(1, 25.0), still]).is_err());
    }

    #[test]
    fn the_test_sound_is_quiet() {
        let raw = test_sound();
        assert_eq!(raw.len(), 5 * 48_000 * 4);
        let v: Vec<f64> = raw
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| f64::from(i16::from_le_bytes(*b)) / 32768.0)
            .collect();
        let rms = (v.iter().map(|x| x * x).sum::<f64>() / v.len() as f64).sqrt();
        assert!((20.0 * rms.log10() + 20.0).abs() < 0.5, "{rms}");
        assert!(v.iter().all(|x| x.abs() < 0.6));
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
            digital: 737,
            analog: 10,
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
        assert_eq!(fault(&well(), Trust::Unchecked), None);
        let louder = Reading {
            analog: 17,
            digital: 757,
            ..well()
        };
        assert!(fault(&louder, Trust::Unchecked).is_some());
        assert!(fault(&louder, Trust::Checked).is_none());
        assert!(fault(
            &Reading {
                digital: 758,
                ..louder
            },
            Trust::Checked
        )
        .is_some());
        let with = |f: &dyn Fn(&mut Reading, &mut Firmware)| {
            let mut r = well();
            let mut w = r.firmware.unwrap();
            f(&mut r, &mut w);
            r.firmware = Some(w);
            fault(&r, Trust::Unchecked).is_some()
        };
        assert!(with(&|r, _| r.source = "ASP".into()));
        assert!(with(&|r, _| r.digital = 738));
        assert!(with(&|r, _| r.analog = 11));
        assert!(with(&|_, w| w.running = false));
        assert!(with(&|_, w| w.error = true));
        assert!(with(&|_, w| w.calibrated = false));
        assert!(with(&|_, w| w.degrees = 65.5));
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
            assert!(j.round(true, Trust::Unchecked, at(s), &same).is_ok(), "{s}");
        }
        assert!(j.round(true, Trust::Unchecked, at(5), &same).is_err());
        assert!(j.round(false, Trust::Unchecked, at(6), &same).is_ok());
        assert!(j.round(true, Trust::Unchecked, at(7), &same).is_ok());

        let mut j = Judge::default();
        let deaf = |_, _: bool| Err(wrong("no"));
        assert!(j.round(false, Trust::Unchecked, at(0), &deaf).is_ok());
        assert!(j.round(false, Trust::Unchecked, at(1), &deaf).is_ok());
        assert!(j.round(false, Trust::Unchecked, at(2), &deaf).is_err());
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
        assert_eq!(protected(dir.path()), None);
        tell(dir.path(), Some(Trust::Checked), "protected");
        assert_eq!(protected(dir.path()), Some(Trust::Checked));
        tell(dir.path(), None, "stopped");
        assert_eq!(protected(dir.path()), None);
        tell(dir.path(), Some(Trust::Checked), "protected");
        let f = File::options()
            .write(true)
            .open(dir.path().join(STATE))
            .unwrap();
        f.set_modified(std::time::SystemTime::now() - Duration::from_secs(20))
            .unwrap();
        assert_eq!(protected(dir.path()), None);
    }
}
