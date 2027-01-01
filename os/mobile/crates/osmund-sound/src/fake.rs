//! A pretend mixer with the amplifiers' controls.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashSet};
use std::io;

use crate::alsa::{wrong, Mixer};
use crate::speakers::{self, Calibration, AMPS};

#[derive(Clone, PartialEq, Debug)]
struct One {
    value: i64,
    max: i64,
    items: Vec<&'static str>,
    bytes: Vec<u8>,
}

#[derive(Default)]
pub struct Fake {
    all: RefCell<BTreeMap<String, One>>,
    log: RefCell<Vec<(String, i64)>>,
    bad: RefCell<HashSet<String>>,
    firmware: bool,
}

pub fn calibration_bytes() -> Vec<u8> {
    [7000_u32, 1, 7001, 25, 17, 817, 7100, 1, 7101, 25, 17, 817]
        .iter()
        .flat_map(|w| w.to_le_bytes())
        .collect()
}

pub fn calibration() -> [Calibration; 2] {
    speakers::calibration(&calibration_bytes()).unwrap()
}

impl Fake {
    pub fn with_firmware() -> Self {
        Self {
            firmware: true,
            ..Self::without_firmware()
        }
    }
    pub fn without_firmware() -> Self {
        let m = Self::default();
        for amp in AMPS {
            m.add(&format!("{amp} Digital PCM Volume"), 657, 817);
            m.add(&format!("{amp} Analog PCM Volume"), 0, 17);
            m.add(&format!("{amp} DRE Switch"), 0, 1);
            m.add(&format!("{amp} HW Noise Gate Enable"), 0, 63);
            m.add(&format!("{amp} DSP1 Preload Switch"), 0, 1);
            m.choice(
                &format!("{amp} DSP1 Firmware"),
                &["Protection", "Diagnostic"],
            );
            m.choice(&format!("{amp} PCM Source"), &["ASP", "DSP"]);
            m.choice(&format!("{amp} DSP RX1 Source"), &["ASPRX1", "ASPRX2"]);
            m.choice(&format!("{amp} DSP RX2 Source"), &["ASPRX1", "ASPRX2"]);
        }
        m
    }
    pub fn add(&self, name: &str, value: i64, max: i64) {
        let one = One {
            value,
            max,
            items: vec![],
            bytes: vec![],
        };
        self.all.borrow_mut().insert(name.into(), one);
    }
    fn choice(&self, name: &str, items: &[&'static str]) {
        self.add(name, 0, 0);
        self.all.borrow_mut().get_mut(name).unwrap().items = items.to_vec();
    }
    pub fn fail(&self, name: &str) {
        self.bad.borrow_mut().insert(name.into());
    }
    pub fn log(&self) -> Vec<(String, i64)> {
        self.log.borrow().clone()
    }
    pub fn values(&self) -> Vec<(String, i64)> {
        let all = self.all.borrow();
        all.iter().map(|(n, o)| (n.clone(), o.value)).collect()
    }
    fn one(&self, name: &str) -> io::Result<One> {
        let all = self.all.borrow();
        all.get(name).cloned().ok_or_else(|| wrong(name))
    }
    fn change(&self, name: &str, value: i64, f: impl FnOnce(&mut One)) -> io::Result<()> {
        if self.bad.borrow().contains(name) {
            return Err(wrong("made to fail"));
        }
        self.one(name)?;
        f(self.all.borrow_mut().get_mut(name).unwrap());
        self.log.borrow_mut().push((name.into(), value));
        Ok(())
    }
}

impl Mixer for Fake {
    fn names(&self) -> io::Result<Vec<String>> {
        Ok(self.all.borrow().keys().cloned().collect())
    }
    fn get(&self, name: &str) -> io::Result<Vec<i64>> {
        Ok(vec![self.one(name)?.value])
    }
    fn set(&self, name: &str, value: i64) -> io::Result<()> {
        self.change(name, value, |o| o.value = value)?;
        if let (true, Some(amp)) = (self.firmware, name.strip_suffix(" DSP1 Preload Switch")) {
            for key in [
                "CAL_R",
                "CAL_STATUS",
                "CAL_CHECKSUM",
                "CAL_AMBIENT",
                "HALO_STATE",
            ] {
                let name = format!("{amp} DSP1 Protection cd {key}");
                self.add(&name, 0, 0);
                self.all.borrow_mut().get_mut(&name).unwrap().bytes = vec![0; 4];
            }
        }
        Ok(())
    }
    fn max(&self, name: &str) -> io::Result<i64> {
        Ok(self.one(name)?.max)
    }
    fn items(&self, name: &str) -> io::Result<Vec<String>> {
        Ok(self
            .one(name)?
            .items
            .iter()
            .map(ToString::to_string)
            .collect())
    }
    fn bytes(&self, name: &str) -> io::Result<Vec<u8>> {
        Ok(self.one(name)?.bytes)
    }
    fn set_bytes(&self, name: &str, value: &[u8]) -> io::Result<()> {
        self.change(name, 0, |o| o.bytes = value.to_vec())
    }
}
