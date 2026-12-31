//! Runs as root: sets the phone's hardware clock to wake it for the next ring.
//!
//! The watcher writes when that is to `clock-next`. That file belongs to the user, so all that is taken
//! from it is one number, and only a time in the near future counts.

use std::env;
use std::fs::{self, File};
use std::io::Read;
use std::path::PathBuf;

use crate::{said, Problem, Result};

/// Time to wake, start the sound and light the screen.
const EARLY: i64 = 20;
const FURTHEST: i64 = 400 * 86_400;

/// Seconds from now to wake, or none.
fn ahead(text: &str, now: i64) -> Option<i64> {
    let at: i64 = text.trim().parse().ok()?;
    (at > now && at - now < FURTHEST).then(|| (at - now - EARLY).max(5))
}

pub fn arm(now: i64) -> Result<Option<i64>> {
    let path = |name: &str, usual: &str| {
        env::var_os(name).map_or_else(|| PathBuf::from(usual), PathBuf::from)
    };
    let wake = path("OSMUND_RTC_WAKE", "/sys/class/rtc/rtc0/wakealarm");
    if !wake.exists() {
        return said("This phone has no clock that can wake it");
    }
    let mut text = String::new();
    if let Ok(f) = File::open(path("OSMUND_CLOCK_NEXT", "/run/osmund-phone/clock-next")) {
        let _ = f.take(32).read_to_string(&mut text);
    }
    let put = |words: String| {
        fs::write(&wake, words).map_err(|e| Problem(format!("The wake-up could not be set: {e}")))
    };
    // The old one must go first, or a new one is refused
    put("0".into())?;
    let ahead = ahead(&text, now);
    if let Some(s) = ahead {
        // Counted by the hardware clock itself, which may not agree with ours
        put(format!("+{s}"))?;
    }
    Ok(ahead)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_time_to_come_counts() {
        assert_eq!(ahead("1000\n", 100), Some(880));
        assert_eq!(ahead("105", 100), Some(5));
        for bad in ["", "0", "100", "99", "-5", "x", "1e9", "99999999999"] {
            assert_eq!(ahead(bad, 100), None, "{bad}");
        }
    }
}
