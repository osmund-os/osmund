//! Starts the sound processor. Its parts must come up in one order, once per boot, and a hang must not
//! repeat itself at every start of the phone.

use std::fs;
use std::io;
use std::path::Path;
use std::thread::sleep;
use std::time::{Duration, Instant};

use crate::alsa::wrong;
use crate::{marker, modprobe};

const NODE: &str = "sys/bus/platform/devices/175d0000.aoc";
const NOTE: &str = "aoc-starting";
const TRIED: &str = "run/osmund-sound/aoc-tried";
const SECURE_WORLD: [&str; 4] = ["trusty_core", "trusty_log", "trusty_ipc", "trusty_virtio"];
/// The sound card's driver before the general one, which would take its channels
const DRIVERS: [&str; 6] = [
    "gs201_aoc_sysmmu",
    "mailbox_wc",
    "aoc_core",
    "aoc_channel_dev",
    "aoc_alsa_dev",
    "aoc_char_dev",
];

fn services(root: &Path) -> u32 {
    fs::read_to_string(root.join(NODE).join("services"))
        .ok()
        .and_then(|t| {
            t.lines()
                .next()?
                .strip_prefix("Services : ")?
                .trim()
                .parse()
                .ok()
        })
        .unwrap_or(0)
}

fn wait(limit: u64, ready: impl Fn() -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(limit);
    while !ready() {
        if Instant::now() >= end {
            return false;
        }
        sleep(Duration::from_millis(200));
    }
    true
}

pub fn start(root: &Path, retry: bool) -> io::Result<()> {
    let node = root.join(NODE);
    if !node.exists() {
        return Err(wrong("this phone has no such sound processor"));
    }
    if services(root) > 0 {
        println!("aoc: already running");
        return Ok(());
    }
    if root.join(TRIED).exists() {
        return Err(wrong(
            "it was started once since the phone started; restart the phone to try again",
        ));
    }
    let firmware = [
        "usr/lib/firmware/updates/aoc.bin",
        "usr/lib/firmware/aoc.bin",
    ];
    if !firmware.iter().any(|f| root.join(f).exists()) {
        return Err(wrong("its firmware (aoc.bin) is missing"));
    }
    marker::begin(root, NOTE, retry)?;
    let done = bring_up(root, &node);
    marker::end(root, NOTE)?;
    done
}

fn bring_up(root: &Path, node: &Path) -> io::Result<()> {
    for m in SECURE_WORLD {
        modprobe(m, &[])?;
    }
    if !wait(10, || root.join("dev/trusty-ipc-dev0").exists()) {
        return Err(wrong("the secure world does not answer"));
    }
    modprobe("gsa", &[])?;
    for m in DRIVERS {
        modprobe(m, &[])?;
    }
    let tried = root.join(TRIED);
    fs::create_dir_all(tried.parent().unwrap_or(root))?;
    fs::write(&tried, "")?;
    fs::write(node.join("firmware"), "aoc.bin")?;
    if !wait(15, || services(root) > 0) {
        return Err(wrong("its firmware did not come up in 15 s"));
    }
    println!("aoc: up with {} services", services(root));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_never_starts_twice_or_after_a_hang() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        assert!(start(root, false).is_err()); // no such processor
        fs::create_dir_all(root.join(NODE)).unwrap();
        fs::write(root.join(NODE).join("services"), "Services : 69\n").unwrap();
        start(root, false).unwrap(); // running: left alone, no driver touched
        fs::write(root.join(NODE).join("services"), "Services : 0\n").unwrap();
        fs::create_dir_all(root.join("usr/lib/firmware")).unwrap();
        fs::write(root.join("usr/lib/firmware/aoc.bin"), "").unwrap();
        marker::begin(root, NOTE, false).unwrap();
        assert!(start(root, false)
            .unwrap_err()
            .to_string()
            .contains("--retry"));
        fs::create_dir_all(root.join("run/osmund-sound")).unwrap();
        fs::write(root.join(TRIED), "").unwrap();
        assert!(start(root, true)
            .unwrap_err()
            .to_string()
            .contains("restart"));
    }
}
