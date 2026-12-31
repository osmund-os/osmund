//! Which processor cores do the work, and how it is shared between them.
//!
//! The phone has four small cores among its eight. A picture split evenly over all of them is ready only when
//! the slowest is: measured, 32.7 ms instead of 13.9. So this program stays off them, and work is handed out in
//! small pieces to whoever is free.

use crate::sys;
use std::path::Path;
use std::sync::Mutex;

/// All cores but the slowest kind. Empty when they are all alike, or the kernel doesn't say.
pub fn fast(cpus: &Path) -> Vec<usize> {
    let speeds = |file: &str| -> Vec<(usize, u64)> {
        let mut all: Vec<_> = std::fs::read_dir(cpus)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let n = e.file_name().to_str()?.strip_prefix("cpu")?.parse().ok()?;
                let speed = std::fs::read_to_string(e.path().join(file)).ok()?;
                Some((n, speed.trim().parse().ok()?))
            })
            .collect();
        all.sort_unstable();
        all
    };
    // What a core gets done, or how fast its clock goes where the kernel calls them all equal
    for file in ["cpu_capacity", "cpufreq/cpuinfo_max_freq"] {
        let all = speeds(file);
        let slowest = all.iter().map(|c| c.1).min().unwrap_or(0);
        let next = all.iter().map(|c| c.1).filter(|s| *s > slowest).min();
        // Cores of one kind can differ by a little: that doesn't make some of them small
        if next.is_some_and(|n| slowest * 20 <= n * 17) {
            return all.iter().filter(|c| c.1 > slowest).map(|c| c.0).collect();
        }
    }
    Vec::new()
}

/// Keeps this program and every thread it starts from now on off the small cores. It never widens what it was
/// given: started on some cores only, it stays on those. Gives back the cores it runs on.
pub fn stay_on_fast() -> Vec<usize> {
    let given = sys::cores().unwrap_or_default();
    let mut want = fast(Path::new("/sys/devices/system/cpu"));
    want.retain(|c| given.contains(c));
    if want.is_empty() || want == given || sys::stay_on(&want).is_err() {
        return given;
    }
    want
}

/// How many threads are worth starting, at most `most`.
pub fn threads(most: usize) -> usize {
    std::thread::available_parallelism()
        .map_or(1, usize::from)
        .clamp(1, most.max(1))
}

/// Does `work` on every item, with `threads` threads, this one included. Each takes the next item when it has
/// finished one, so a slow or busy core does less instead of holding up the rest.
pub fn share<T: Send>(
    items: impl Iterator<Item = T> + Send,
    threads: usize,
    work: impl Fn(T) + Sync,
) {
    let items = Mutex::new(items);
    let run = || loop {
        // The lock is let go before the work begins
        let next = items.lock().ok().and_then(|mut i| i.next());
        match next {
            Some(item) => work(item),
            None => break,
        }
    };
    std::thread::scope(|s| {
        for _ in 1..threads {
            s.spawn(run);
        }
        run();
    });
}
