//! Trying the sound of a call on a Bluetooth headset, by hand. Nothing here runs by itself, and every call goes
//! back to the phone after a few seconds. What has to be in place first, and in which order to try it:
//! os/mobile/docs/BLUETOOTH.md
//!
//! The sound processor has a wire to the Bluetooth chip, and Google's own settings send calls that way. So it is
//! the same route as `voice`, with the chip where the speakers and the microphones are.

use std::io;
use std::path::Path;
use std::time::{Duration, Instant};

use crate::alsa::{wrong, Mixer};
use crate::downlink::card_in_call;

/// Only looked at
const SHOWN: [&str; 7] = [
    "BT Mode",
    "BT_RX Sample Rate",
    "BT_TX Sample Rate",
    "BT_RX Mixer EP5",
    "EP4 TX Mixer BT_TX",
    "Voice Call Mic Source",
    "AoC BT Mixer ASP Mode",
];
const LENGTH: Duration = Duration::from_secs(15);

/// What the headset's line carries: 8 kHz, which every headset can, or 16 kHz.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Line {
    Narrow,
    Wide,
}

impl Line {
    pub fn named(name: &str) -> Option<Self> {
        match name {
            "narrow" => Some(Self::Narrow),
            "wide" => Some(Self::Wide),
            _ => None,
        }
    }
    /// The headset joins before the phone's own parts leave, so the call always has somewhere to go. Numbers are
    /// places in the driver's lists: `BT Mode` has SCO and ESCO at 1 and 2, `Voice Call Mic Source` has `BT_MIC` at 3.
    fn route(self) -> [(&'static str, i64); 6] {
        [
            ("BT Mode", if self == Self::Wide { 2 } else { 1 }),
            ("Voice Call Mic Source", 3),
            ("BT_RX Mixer EP5", 1),
            ("EP4 TX Mixer BT_TX", 1),
            ("EP4 TX Mixer INTERNAL_MIC_TX", 0),
            ("TDM_0_RX Mixer EP5", 0),
        ]
    }
}

/// Says how the line to the Bluetooth chip is set. Changes nothing.
pub fn look(mixer: &dyn Mixer) {
    for name in SHOWN {
        match mixer
            .item(name)
            .or_else(|_| mixer.get(name).map(|v| format!("{v:?}")))
        {
            Ok(v) => println!("{name}: {v}"),
            Err(_) => println!("{name}: not there"),
        }
    }
}

/// The phone's own part of the route. When the call ends, the modem's service closes it by itself.
const PHONES: [&str; 3] = [
    "Voice Call Mic Source",
    "EP4 TX Mixer INTERNAL_MIC_TX",
    "TDM_0_RX Mixer EP5",
];

/// Moves a running call to the headset, waits, and moves it back whatever happens. `wait` says whether the call
/// still goes on.
fn there_and_back(mixer: &dyn Mixer, line: Line, wait: &dyn Fn() -> bool) -> io::Result<()> {
    let mut before = Vec::new();
    let mut done = Ok(());
    for (name, value) in line.route() {
        let step = mixer
            .get(name)
            .and_then(|v| v.first().copied().ok_or_else(|| wrong(name)))
            .and_then(|old| {
                before.push((name, old));
                mixer.set(name, value)
            });
        if let Err(e) = step {
            done = Err(wrong(format!("{name}: {e}")));
            break;
        }
    }
    let goes_on = done.is_err() || wait();
    // The phone's own parts first
    for (name, value) in before.iter().rev() {
        if !goes_on && PHONES.contains(name) {
            continue;
        }
        if mixer.set(name, *value).is_err() {
            done = Err(wrong(format!("{name} could not be put back. End the call")));
        }
    }
    done
}

/// `stopping` waits and says whether a stop was asked for.
pub fn run(root: &Path, line: Option<Line>, stopping: &dyn Fn(Duration) -> bool) -> io::Result<()> {
    let card = card_in_call(root)?;
    look(&card);
    if let Some(line) = line {
        println!("on the headset for {} seconds", LENGTH.as_secs());
        there_and_back(&card, line, &|| {
            let end = Instant::now() + LENGTH;
            while Instant::now() < end {
                if card_in_call(root).is_err() {
                    return false;
                }
                if stopping(Duration::from_millis(500)) {
                    break;
                }
            }
            card_in_call(root).is_ok()
        })?;
        println!("back on the phone");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::Fake;

    fn in_a_call() -> Fake {
        let m = Fake::with_firmware();
        for (name, _) in Line::Narrow.route() {
            m.add(name, i64::from(PHONES.contains(&name)), 10);
        }
        m
    }

    #[test]
    fn a_call_goes_there_and_comes_back() {
        for line in [Line::Narrow, Line::Wide] {
            let m = in_a_call();
            let start = m.values();
            there_and_back(&m, line, &|| {
                for (name, value) in line.route() {
                    assert_eq!(m.get(name).unwrap()[0], value, "{name}");
                }
                true
            })
            .unwrap();
            assert_eq!(m.values(), start);
        }
    }

    #[test]
    fn it_comes_back_from_any_step_that_fails() {
        for (name, _) in Line::Narrow.route() {
            let m = in_a_call();
            let start = m.values();
            m.fail(name);
            assert!(there_and_back(&m, Line::Narrow, &|| panic!("it must not wait")).is_err());
            assert_eq!(m.values(), start, "{name}");
        }
    }

    #[test]
    fn a_call_that_ended_meanwhile_stays_closed() {
        let m = in_a_call();
        there_and_back(&m, Line::Narrow, &|| {
            PHONES.iter().for_each(|n| m.set(n, 0).unwrap());
            false
        })
        .unwrap();
        for (name, _) in Line::Narrow.route() {
            assert_eq!(m.get(name).unwrap()[0], 0, "{name}");
        }
    }
}
