//! The bridge for `IPower`: tells the phone's maker's own power service what is going on, so it can
//! set the processor and memory as it does on Android. The same for every phone that has the service.
//!
//! OSmund's side is one line at a time on standard input: `mode NAME on|off`, `boost NAME MS`,
//! `can NAME`, `version`. Each gets one line back.

use crate::binder::{Binder, VERSION};
use crate::parcel::{Parcel, Reader};
use crate::{manager, Result};
use std::time::{Duration, Instant};

pub const INTERFACE: &str = "android.hardware.power.IPower";
pub const NAME: &str = "android.hardware.power.IPower/default";

/// Numbers from the published interface. They never change once published.
pub mod calls {
    pub const SET_MODE: u32 = 1;
    pub const CAN_MODE: u32 = 2;
    pub const SET_BOOST: u32 = 3;
    pub const CAN_BOOST: u32 = 4;
}

pub const MODES: &[(&str, i32)] = &[
    ("double-tap", 0),
    ("low-power", 1),
    ("sustained", 2),
    ("steady", 3),
    ("launch", 5),
    ("heavy-drawing", 6),
    ("interactive", 7),
    ("idle", 8),
];
pub const BOOSTS: &[(&str, i32)] = &[
    ("touch", 0),
    ("display-update", 1),
    ("camera-launch", 3),
    ("camera-shot", 4),
];

fn number(list: &[(&str, i32)], name: &str) -> Option<i32> {
    list.iter().find(|(n, _)| *n == name).map(|(_, v)| *v)
}

pub struct Power {
    binder: Binder,
    handle: u32,
}

impl Power {
    /// Waits a while for the service to be there.
    pub fn find(wait: Duration) -> Result<Self> {
        let (binder, end) = (Binder::open()?, Instant::now() + wait);
        loop {
            // The manager itself may not be up yet either
            if let Ok(Some(handle)) = manager::find(&binder, NAME) {
                return Ok(Self { binder, handle });
            }
            if Instant::now() > end {
                return Err(format!("{NAME} did not come"));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn ask(&self, code: u32, p: Parcel) -> Result<i32> {
        let a = self.binder.call(self.handle, code, false, &p)?;
        let mut r = Reader::new(&a);
        r.answered()?;
        r.i32().ok_or("an answer cut short".into())
    }

    pub fn version(&self) -> Result<i32> {
        self.ask(VERSION, Parcel::call(INTERFACE))
    }
    pub fn can_mode(&self, mode: i32) -> Result<bool> {
        self.ask(calls::CAN_MODE, Parcel::call(INTERFACE).i32(mode))
            .map(|n| n != 0)
    }
    pub fn can_boost(&self, boost: i32) -> Result<bool> {
        self.ask(calls::CAN_BOOST, Parcel::call(INTERFACE).i32(boost))
            .map(|n| n != 0)
    }
    pub fn set_mode(&self, mode: i32, on: bool) -> Result<()> {
        let p = Parcel::call(INTERFACE).i32(mode).flag(on);
        self.binder
            .call(self.handle, calls::SET_MODE, true, &p)
            .map(drop)
    }
    pub fn boost(&self, boost: i32, ms: i32) -> Result<()> {
        let p = Parcel::call(INTERFACE).i32(boost).i32(ms);
        self.binder
            .call(self.handle, calls::SET_BOOST, true, &p)
            .map(drop)
    }

    pub fn line(&self, line: &str) -> Result<String> {
        let words: Vec<&str> = line.split_whitespace().collect();
        let unknown = || format!("unknown: {line:?}");
        match words[..] {
            ["version"] => self.version().map(|v| v.to_string()),
            ["can", name] => match (number(MODES, name), number(BOOSTS, name)) {
                (Some(m), _) => self.can_mode(m),
                (_, Some(b)) => self.can_boost(b),
                _ => return Err(unknown()),
            }
            .map(|can| if can { "yes" } else { "no" }.into()),
            ["mode", name, on @ ("on" | "off")] => self
                .set_mode(number(MODES, name).ok_or_else(unknown)?, on == "on")
                .map(|_| "ok".into()),
            ["boost", name, ms] => {
                let ms = ms
                    .parse()
                    .ok()
                    .filter(|ms| (0..=5000).contains(ms))
                    .ok_or_else(unknown)?;
                self.boost(number(BOOSTS, name).ok_or_else(unknown)?, ms)
                    .map(|_| "ok".into())
            }
            _ => Err(unknown()),
        }
    }
}
