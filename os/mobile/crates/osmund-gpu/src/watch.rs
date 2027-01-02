//! What the kernel says meanwhile: its log, the temperatures, the clock.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use nix::libc;

pub struct Log(File);

impl Log {
    /// From now on. Only root may read the kernel's log.
    pub fn new() -> io::Result<Self> {
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open("/dev/kmsg")?;
        file.seek(SeekFrom::End(0))?;
        Ok(Self(file))
    }
    /// Leaves a line in the kernel's log. If the phone freezes, the last one is in /sys/fs/pstore afterwards.
    pub fn mark(&mut self, what: &str) {
        let _ = self
            .0
            .write_all(format!("<5>osmund-gpu: {what}").as_bytes());
    }
    /// The complaints since the last time.
    pub fn complaints(&mut self) -> Vec<String> {
        let mut found = Vec::new();
        let mut record = [0u8; 8192];
        loop {
            match self.0.read(&mut record) {
                Ok(0) => break,
                Ok(n) => found.extend(complaint(&String::from_utf8_lossy(&record[..n]))),
                // Lines were lost because there were so many: go on with the next
                Err(e) if e.raw_os_error() == Some(libc::EPIPE) => {}
                Err(_) => break,
            }
        }
        found
    }
}

/// The message, if it is a warning or worse and about the graphics chip or the kernel itself.
pub fn complaint(record: &str) -> Option<String> {
    let (head, message) = record.split_once(';')?;
    let level: u32 = head.split(',').next()?.parse().ok()?;
    let message = message.lines().next()?;
    let about = [
        "panfrost",
        ".gpu",
        "gs-decon",
        "Oops",
        "SError",
        "BUG:",
        "WARNING:",
        "Unable to handle",
        "rcu:",
    ];
    (level % 8 <= 4 && about.iter().any(|a| message.contains(a))).then(|| message.to_string())
}

fn read(path: impl AsRef<Path>) -> Option<String> {
    Some(fs::read_to_string(path).ok()?.trim().to_string())
}

/// How many jobs the chip has ended since the phone started, if the kernel says so.
pub fn jobs_ended() -> Option<u64> {
    jobs_in(&read("/proc/interrupts")?)
}

fn jobs_in(table: &str) -> Option<u64> {
    let line = table.lines().find(|l| l.contains("panfrost-job"))?;
    Some(
        line.split_whitespace()
            .skip(1)
            .map_while(|n| n.parse::<u64>().ok())
            .sum(),
    )
}

/// Every sensor's name and its temperature in degrees.
pub fn temperatures() -> Vec<(String, f64)> {
    let mut all: Vec<_> = fs::read_dir("/sys/class/thermal")
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = read(e.path().join("type"))?;
            let t: f64 = read(e.path().join("temp"))?.parse().ok()?;
            Some((name, t / 1000.0))
        })
        .collect();
    if let Some(t) =
        read("/sys/class/power_supply/battery/temp").and_then(|t| t.parse::<f64>().ok())
    {
        all.push(("battery".into(), t / 10.0));
    }
    all.sort_by(|a, b| a.0.cmp(&b.0));
    all
}

/// Why it is too warm to go on, if it is. The kernel itself slows the chip down at 80 degrees.
pub fn too_warm(all: &[(String, f64)]) -> Option<String> {
    let limit = |name: &str| match name {
        n if n.contains("battery") => 42.0,
        n if n.contains("gpu") => 75.0,
        _ => 88.0,
    };
    let (name, t) = all.iter().find(|(name, t)| *t >= limit(name))?;
    Some(format!("{name} is at {t:.0} C"))
}

/// The chip's clock in MHz.
pub fn clock() -> Option<u64> {
    let dir = fs::read_dir("/sys/class/devfreq")
        .ok()?
        .flatten()
        .find(|e| e.file_name().to_string_lossy().ends_with(".gpu"))?;
    Some(read(dir.path().join("cur_freq"))?.parse::<u64>().ok()? / 1_000_000)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_warnings_about_the_chip_stop_a_test() {
        let fault = "3,1234,99,-;panfrost 1c500000.gpu: js fault, js=0, status=DATA_INVALID_FAULT, head=0x1\n SUBSYSTEM=platform\n";
        assert_eq!(
            complaint(fault).unwrap(),
            "panfrost 1c500000.gpu: js fault, js=0, status=DATA_INVALID_FAULT, head=0x1"
        );
        assert_eq!(
            complaint("6,1,1,-;panfrost 1c500000.gpu: clock rate = 1"),
            None
        );
        assert_eq!(complaint("4,1,1,-;wlan0: something"), None);
        assert_eq!(complaint("5,1,1,-;osmund-gpu: triangle"), None);
        assert!(complaint("12,1,1,-;WARNING: CPU: 1").is_some());
    }

    #[test]
    fn jobs_are_added_up_over_all_cores() {
        let table = "      CPU0 CPU1\n 70: 5 7 GICv3 452 Level panfrost-job\n 71: 1 1 GICv3 453 Level panfrost-mmu\n";
        assert_eq!(jobs_in(table), Some(12));
        assert_eq!(jobs_in("nothing"), None);
    }

    #[test]
    fn a_warm_battery_stops_it_first() {
        let t = |b: f64, g: f64| vec![("battery".to_string(), b), ("gpu-thermal".to_string(), g)];
        assert!(too_warm(&t(35.0, 60.0)).is_none());
        assert!(too_warm(&t(42.5, 60.0)).unwrap().contains("battery"));
        assert!(too_warm(&t(35.0, 75.0)).unwrap().contains("gpu"));
    }
}
