//! Keeps this program off the phone's four small cores, by the rule the camera measured (`osmund-camera/src/cores.rs`):
//! work that is shared with a small core is ready only when that one is.

use std::fs;
use std::path::Path;

use rustix::thread::{sched_getaffinity, sched_setaffinity, CpuSet};

/// All cores but the slowest kind. Empty when they are all alike, or the kernel doesn't say.
pub fn fast(cpus: &Path) -> Vec<usize> {
    for file in ["cpu_capacity", "cpufreq/cpuinfo_max_freq"] {
        let all: Vec<(usize, u64)> = fs::read_dir(cpus)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let n = e.file_name().to_str()?.strip_prefix("cpu")?.parse().ok()?;
                let speed = fs::read_to_string(e.path().join(file)).ok()?;
                Some((n, speed.trim().parse().ok()?))
            })
            .collect();
        let slowest = all.iter().map(|c| c.1).min().unwrap_or(0);
        let next = all.iter().map(|c| c.1).filter(|s| *s > slowest).min();
        // Cores of one kind can differ by a little: that doesn't make some of them small
        if next.is_some_and(|n| slowest * 20 <= n * 17) {
            return all.iter().filter(|c| c.1 > slowest).map(|c| c.0).collect();
        }
    }
    Vec::new()
}

/// Every thread started after this stays off the small cores too. It never widens what it was given.
pub fn stay_on_fast() {
    let Ok(given) = sched_getaffinity(None) else {
        return;
    };
    let mut want = CpuSet::new();
    for c in fast(Path::new("/sys/devices/system/cpu")) {
        if c < CpuSet::MAX_CPU && given.is_set(c) {
            want.set(c);
        }
    }
    if want.count() > 0 {
        let _ = sched_setaffinity(None, &want);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_phones_small_cores_are_left_out() {
        let dir = std::env::temp_dir().join(format!("osmund-speech-cores-{}", std::process::id()));
        for (n, c) in [160, 160, 160, 160, 498, 498, 1024, 1024]
            .iter()
            .enumerate()
        {
            fs::create_dir_all(dir.join(format!("cpu{n}"))).unwrap();
            fs::write(dir.join(format!("cpu{n}/cpu_capacity")), format!("{c}\n")).unwrap();
        }
        let mut got = fast(&dir);
        got.sort_unstable();
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(got, [4, 5, 6, 7]);
    }
}
