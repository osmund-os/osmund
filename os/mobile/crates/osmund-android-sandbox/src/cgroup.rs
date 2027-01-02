//! Limits, freezing and killing, all through one control group for each sandbox.

use crate::policy::check_name;
use crate::sys;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const TREE: &str = "/sys/fs/cgroup";
const PARENT: &str = "osmund-android";
const BINDERS: &[&str] = &["binder", "hwbinder", "vndbinder"];

pub struct Group(PathBuf);

fn at<T>(p: &Path, r: io::Result<T>) -> Result<T, String> {
    r.map_err(|e| format!("{}: {e}", p.display()))
}

impl Group {
    pub fn named(name: &str) -> Result<Self, String> {
        check_name(name)?;
        Ok(Self(Path::new(TREE).join(PARENT).join(name)))
    }

    pub fn create(name: &str, memory_max_mb: u64, pids_max: u32) -> Result<Self, String> {
        let g = Self::named(name)?;
        let parent = Path::new(TREE).join(PARENT);
        at(&parent, fs::create_dir_all(&parent))?;
        for dir in [Path::new(TREE), &parent] {
            let f = dir.join("cgroup.subtree_control");
            at(&f, fs::write(&f, "+memory +pids"))?;
        }
        // One left by a launcher that was killed goes; one with something in it cannot be removed
        let _ = remove_tree(&g.0);
        // Fails if it exists, so two sandboxes never share a name
        at(&g.0, fs::create_dir(&g.0))?;
        g.set("memory.max", &format!("{}", memory_max_mb * 1024 * 1024))?;
        g.set("pids.max", &pids_max.to_string())?;
        Ok(g)
    }

    /// Lets the sandbox's root sort its own processes into groups below this one. The limits, the
    /// freezer and the kill switch of this one stay ours.
    pub fn delegate(&self, id: u32) -> Result<(), String> {
        for f in [
            "",
            "cgroup.procs",
            "cgroup.threads",
            "cgroup.subtree_control",
        ] {
            let f = self.0.join(f);
            at(&f, std::os::unix::fs::chown(&f, Some(id), Some(id)))?;
        }
        Ok(())
    }

    fn set(&self, file: &str, value: &str) -> Result<(), String> {
        let f = self.0.join(file);
        at(&f, fs::write(&f, value))
    }

    pub fn get(&self, file: &str) -> Result<String, String> {
        let f = self.0.join(file);
        at(&f, fs::read_to_string(&f)).map(|s| s.trim().to_string())
    }

    pub fn add(&self, pid: i32) -> Result<(), String> {
        self.set("cgroup.procs", &pid.to_string())
    }

    /// The sandbox's first process, as the phone numbers it.
    pub fn first(&self) -> Result<i32, String> {
        let is_first = |pid: &i32| {
            let status = fs::read_to_string(format!("/proc/{pid}/status")).unwrap_or_default();
            let inside = status.lines().find_map(|l| l.strip_prefix("NSpid:"));
            inside.is_some_and(|l| l.split_whitespace().nth(1) == Some("1"))
        };
        let (mut todo, mut out) = (vec![self.0.clone()], None);
        while let Some(dir) = todo.pop() {
            let all = fs::read_to_string(dir.join("cgroup.procs")).unwrap_or_default();
            out = out.or(all.lines().filter_map(|l| l.parse().ok()).find(is_first));
            let below = fs::read_dir(&dir).into_iter().flatten().flatten();
            todo.extend(
                below
                    .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
                    .map(|e| e.path()),
            );
        }
        out.ok_or_else(|| "the sandbox is not running".into())
    }

    /// All host PIDs currently inside this control group and its descendants.
    pub fn pids(&self) -> Vec<i32> {
        let (mut todo, mut out) = (vec![self.0.clone()], Vec::new());
        while let Some(dir) = todo.pop() {
            let all = fs::read_to_string(dir.join("cgroup.procs")).unwrap_or_default();
            out.extend(all.lines().filter_map(|l| l.parse::<i32>().ok()));
            let below = fs::read_dir(&dir).into_iter().flatten().flatten();
            todo.extend(
                below
                    .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
                    .map(|e| e.path()),
            );
        }
        out
    }

    /// Whether the kernel reports this control group as frozen.
    pub fn is_frozen(&self) -> bool {
        self.get("cgroup.events")
            .is_ok_and(|t| t.lines().any(|l| l == "frozen 1"))
    }

    /// Best-effort `BINDER_FREEZE` across the sandbox's private binderfs devices.
    /// Quiesces in-flight binder IPC before freezing the cgroup, and re-enables it on thaw.
    fn freeze_binder(&self, frozen: bool) {
        let Ok(first) = self.first() else {
            return;
        };
        let pids = self.pids();
        if pids.is_empty() {
            return;
        }
        let timeout_ms = if frozen { 100 } else { 0 };
        for name in BINDERS {
            let path = format!("/proc/{first}/root/dev/binderfs/{name}");
            let Ok(file) = fs::File::options().read(true).write(true).open(&path) else {
                continue;
            };
            for &pid in &pids {
                if pid > 0 {
                    // Processes that do not hold this binder device open return EINVAL; ignore.
                    let _ = sys::binder_freeze(&file, pid as u32, frozen, timeout_ms);
                }
            }
        }
    }

    /// Stops or continues everything in the sandbox, and waits until the kernel says it is done.
    /// Returns the elapsed transition duration.
    pub fn freeze_timed(&self, frozen: bool) -> Result<Duration, String> {
        let began = Instant::now();
        if frozen {
            self.freeze_binder(true);
        }
        self.set("cgroup.freeze", if frozen { "1" } else { "0" })?;
        let want = format!("frozen {}", frozen as u8);
        let end = began + Duration::from_secs(5);
        while !self.get("cgroup.events")?.lines().any(|l| l == want) {
            let now = Instant::now();
            if now > end {
                return Err(format!("still waiting for {want:?}"));
            }
            // Sub-millisecond polling during the first 5 ms so instant thaw is not delayed.
            let step = if now.duration_since(began) < Duration::from_millis(5) {
                Duration::from_micros(100)
            } else {
                Duration::from_millis(1)
            };
            std::thread::sleep(step);
        }
        if !frozen {
            self.freeze_binder(false);
        }
        Ok(began.elapsed())
    }

    /// Stops or continues everything in the sandbox, and waits until the kernel says it is done.
    pub fn freeze(&self, frozen: bool) -> Result<(), String> {
        self.freeze_timed(frozen).map(drop)
    }

    pub fn kill(&self) -> Result<(), String> {
        self.set("cgroup.kill", "1")
    }

    pub fn remove(&self) {
        // The last process can take a moment to go
        for _ in 0..100 {
            match remove_tree(&self.0) {
                Err(e) if e.raw_os_error() == Some(libc::EBUSY) => {
                    std::thread::sleep(Duration::from_millis(20))
                }
                _ => return,
            }
        }
    }
}

/// Control groups go from the inside out, and only as empty folders.
fn remove_tree(dir: &Path) -> io::Result<()> {
    for e in fs::read_dir(dir)?.flatten() {
        if e.file_type()?.is_dir() {
            remove_tree(&e.path())?;
        }
    }
    fs::remove_dir(dir)
}
