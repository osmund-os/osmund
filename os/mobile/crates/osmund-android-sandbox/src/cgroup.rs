//! Limits, freezing and killing, all through one control group for each sandbox.

use crate::policy::check_name;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const TREE: &str = "/sys/fs/cgroup";
const PARENT: &str = "osmund-android";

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

    /// Stops or continues everything in the sandbox, and waits until the kernel says it is done.
    pub fn freeze(&self, frozen: bool) -> Result<(), String> {
        self.set("cgroup.freeze", if frozen { "1" } else { "0" })?;
        let want = format!("frozen {}", frozen as u8);
        let end = Instant::now() + Duration::from_secs(5);
        while !self.get("cgroup.events")?.lines().any(|l| l == want) {
            if Instant::now() > end {
                return Err(format!("still waiting for {want:?}"));
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(())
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
