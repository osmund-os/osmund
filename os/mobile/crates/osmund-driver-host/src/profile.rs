//! What is particular about one phone, as a small text file. Everything else is the same for all.
//!
//! ```text
//! phone google,gs101-raven
//! set ro.hardware raven
//!
//! service power
//!   run /vendor/bin/hw/android.hardware.power-service.pixel-libperfmgr
//!   user 0
//!   offers android.hardware.power.IPower/default
//!   device /dev/cpu_dma_latency
//! ```

use crate::Result;
use osmund_android_sandbox::policy::Device;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Service {
    pub name: String,
    /// The maker's program, inside the box, and what it is started with.
    pub run: Vec<String>,
    pub user: u32,
    /// Interfaces it adds. It may add no others.
    pub offers: Vec<String>,
    pub devices: Vec<String>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Profile {
    /// The first name in the phone's device tree. The profile is for no other phone.
    pub phone: String,
    pub settings: Vec<(String, String)>,
    pub services: Vec<Service>,
}

impl Profile {
    pub fn read(text: &str) -> Result<Self> {
        let mut p = Self::default();
        for (n, line) in text.lines().enumerate() {
            let line = line.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let (word, rest) = line.split_once(' ').unwrap_or((line, ""));
            let rest = rest.trim();
            let bad = |why: &str| format!("line {}: {why}: {line}", n + 1);
            if rest.is_empty() {
                return Err(bad("nothing after the first word"));
            }
            let new = p.services.iter().all(|s| s.name != rest);
            match (word, p.services.last_mut()) {
                ("phone", _) if p.phone.is_empty() => p.phone = rest.into(),
                ("set", _) => {
                    let (name, value) = rest
                        .split_once(' ')
                        .ok_or_else(|| bad("a setting needs a value"))?;
                    p.settings.push((name.into(), value.trim().into()));
                }
                ("service", _) if new => {
                    p.services.push(Service {
                        name: rest.into(),
                        ..Default::default()
                    });
                }
                ("run", Some(s)) if s.run.is_empty() => {
                    s.run = rest.split_whitespace().map(String::from).collect();
                    if !s.run[0].starts_with('/') || s.run[0].contains("..") {
                        return Err(bad("a program needs its full path"));
                    }
                }
                ("user", Some(s)) => s.user = rest.parse().map_err(|_| bad("not a user number"))?,
                ("offers", Some(s)) => s.offers.push(rest.into()),
                ("device", Some(s)) => {
                    let d = Device {
                        path: rest.into(),
                        user: s.user,
                    };
                    d.check().map_err(|e| bad(&e))?;
                    s.devices.push(rest.into());
                }
                _ => return Err(bad("not expected here")),
            }
        }
        if p.phone.is_empty() {
            return Err("the profile does not say which phone it is for".into());
        }
        if let Some(s) = p.services.iter().find(|s| s.run.is_empty()) {
            return Err(format!("service {} has no program", s.name));
        }
        Ok(p)
    }

    /// What the launcher has to be told: each device, for the user of its service.
    pub fn devices(&self) -> Vec<Device> {
        let one = |s: &Service, d: &String| Device {
            path: d.into(),
            user: s.user,
        };
        self.services
            .iter()
            .flat_map(|s| s.devices.iter().map(move |d| one(s, d)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = "phone google,gs101-raven # Pixel 6 Pro\nset ro.hardware raven\n\nservice power\n  run /vendor/bin/hw/power -v\n  user 1000\n  offers a.b.IC/default\n  device /dev/cpu_dma_latency\n";

    #[test]
    fn a_profile_says_what_each_service_needs() {
        let p = Profile::read(GOOD).unwrap();
        assert_eq!(p.phone, "google,gs101-raven");
        assert_eq!(p.settings, [("ro.hardware".into(), "raven".into())]);
        assert_eq!(p.services[0].run, ["/vendor/bin/hw/power", "-v"]);
        assert_eq!(
            p.devices(),
            [Device {
                path: "/dev/cpu_dma_latency".into(),
                user: 1000
            }]
        );
    }

    #[test]
    fn mistakes_are_pointed_out() {
        for (from, to) in [
            ("/dev/cpu_dma_latency", "/dev/sda"),
            ("/dev/cpu_dma_latency", "/dev/../etc"),
            ("run /vendor", "run vendor"),
            ("user 1000", "user root"),
            ("phone google,gs101-raven", "# none"),
            ("run /vendor/bin/hw/power -v", "# none"),
            ("offers", "wants"),
            ("service power", "# none"),
        ] {
            assert!(Profile::read(&GOOD.replace(from, to)).is_err(), "{to}");
        }
    }
}
