//! Zero-unsafe OS-level workload isolation daemon (`osmund-linux sched`).
//!
//! Keeps the Wayland compositor (`Hyprland` / `osmund-wm`), shell (`quickshell` / `osmund-shell`),
//! and audio stack snappy under heavy multi-agent compiler/build loads (load 80+) by:
//! - Elevating compositor & shell priority (`nice -10` / `-8`, high I/O priority).
//! - Demoting background compilers, linkers, and test runners (`rustc`, `clippy-driver`,
//!   `clang`, `cc1`, `cc1plus`, `lld`, `cargo`, `blood`, `bun`, `gradle`, etc.) to
//!   `nice +15`, `SCHED_BATCH`, and idle I/O (`ionice -c 3`).
//!
//! Tracks tuned processes by `(pid, starttime_ticks)` so each process is adjusted once,
//! keeping daemon overhead near 0.00% CPU.

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::process::Command;
use std::thread;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkloadClass {
    Compositor,
    Shell,
    Audio,
    BackgroundBuild,
}

impl WorkloadClass {
    pub const fn nice(self) -> i32 {
        match self {
            Self::Compositor => -10,
            Self::Shell => -8,
            Self::Audio => -5,
            Self::BackgroundBuild => 15,
        }
    }

    pub const fn batch_sched(self) -> bool {
        matches!(self, Self::BackgroundBuild)
    }

    /// `(io_class, io_level)`: 2 = best-effort, 3 = idle.
    pub const fn ionice(self) -> Option<(u8, Option<u8>)> {
        match self {
            Self::Compositor => Some((2, Some(0))),
            Self::Shell => Some((2, Some(1))),
            Self::Audio => None,
            Self::BackgroundBuild => Some((3, None)),
        }
    }
}

/// Classify a process by its `/proc/<pid>/comm` name.
pub fn classify_comm(comm: &str) -> Option<WorkloadClass> {
    match comm.trim() {
        "Hyprland" | "osmund-wm" => Some(WorkloadClass::Compositor),
        "quickshell" | "osmund-shell" => Some(WorkloadClass::Shell),
        "pipewire" | "wireplumber" | "mako" => Some(WorkloadClass::Audio),
        "rustc" | "clippy-driver" | "rustdoc" | "cargo" | "clang" | "clang++" | "cc1"
        | "cc1plus" | "gcc" | "g++" | "as" | "ld" | "ld.bfd" | "ld.lld" | "lld" | "mold"
        | "gold" | "ar" | "blood" | "bun" | "node-gyp" | "esbuild" | "tsc" | "gradle"
        | "javac" | "ninja" | "cmake" | "make" | "dpkg-deb" | "xz" | "zstd" | "gzip"
        | "tar" | "pytest" => Some(WorkloadClass::BackgroundBuild),
        _ => None,
    }
}

/// Extract the process start time (field 22 of `/proc/<pid>/stat`) for PID reuse safety.
pub fn parse_stat_starttime(stat: &str) -> Option<u64> {
    let close = stat.rfind(')')?;
    let after = stat.get(close + 1..)?.trim();
    // Field 3 (state) is index 0 after ')'; field 22 (starttime) is index 19.
    after.split_whitespace().nth(19)?.parse::<u64>().ok()
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ApplySummary {
    pub elevated: usize,
    pub demoted: usize,
    pub skipped_cached: usize,
}

impl ApplySummary {
    pub fn to_json(&self) -> String {
        format!(
            "{{\"elevated\":{},\"demoted\":{},\"skipped_cached\":{}}}",
            self.elevated, self.demoted, self.skipped_cached
        )
    }
}

fn apply_system_priority(pid: u32, class: WorkloadClass) -> bool {
    let pid_s = pid.to_string();
    let nice_s = class.nice().to_string();
    let mut ok = Command::new("renice")
        .args(["-n", &nice_s, "-p", &pid_s])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false);

    if class.batch_sched() {
        let _ = Command::new("chrt")
            .args(["-b", "-p", "0", &pid_s])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }

    if let Some((cls, lvl)) = class.ionice() {
        let mut cmd = Command::new("ionice");
        cmd.args(["-c", &cls.to_string()]);
        if let Some(l) = lvl {
            cmd.args(["-n", &l.to_string()]);
        }
        cmd.args(["-p", &pid_s])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        ok = cmd.status().map(|s| s.success()).unwrap_or(false) || ok;
    }

    ok
}

/// Scan `proc_dir` (normally `/proc`), apply priorities to newly seen matching processes,
/// and prune exited PIDs from `seen`.
pub fn scan_and_apply<F>(
    proc_dir: &Path,
    seen: &mut HashMap<u32, u64>,
    mut applier: F,
) -> ApplySummary
where
    F: FnMut(u32, WorkloadClass) -> bool,
{
    let mut summary = ApplySummary::default();
    let mut live_pids = HashMap::new();

    let Ok(entries) = fs::read_dir(proc_dir) else {
        return summary;
    };

    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(pid_str) = name.to_str() else {
            continue;
        };
        let Ok(pid) = pid_str.parse::<u32>() else {
            continue;
        };
        let path = entry.path();
        let Ok(comm) = fs::read_to_string(path.join("comm")) else {
            continue;
        };
        let Some(class) = classify_comm(&comm) else {
            continue;
        };
        let starttime = fs::read_to_string(path.join("stat"))
            .ok()
            .and_then(|s| parse_stat_starttime(&s))
            .unwrap_or(0);

        live_pids.insert(pid, starttime);
        if seen.get(&pid) == Some(&starttime) {
            summary.skipped_cached += 1;
            continue;
        }
        if applier(pid, class) {
            seen.insert(pid, starttime);
            match class {
                WorkloadClass::BackgroundBuild => summary.demoted += 1,
                WorkloadClass::Compositor | WorkloadClass::Shell | WorkloadClass::Audio => {
                    summary.elevated += 1
                }
            }
        }
    }

    seen.retain(|pid, start| live_pids.get(pid) == Some(start));
    summary
}

pub fn apply_once(proc_dir: &Path) -> ApplySummary {
    let mut seen = HashMap::new();
    scan_and_apply(proc_dir, &mut seen, apply_system_priority)
}

pub fn run_daemon(proc_dir: &Path, interval_ms: u64) -> Result<(), String> {
    let mut seen = HashMap::new();
    let sleep_dur = Duration::from_millis(interval_ms.clamp(250, 10_000));
    loop {
        let _ = scan_and_apply(proc_dir, &mut seen, apply_system_priority);
        thread::sleep(sleep_dur);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn classifies_compositor_shell_and_compilers() {
        assert_eq!(classify_comm("Hyprland\n"), Some(WorkloadClass::Compositor));
        assert_eq!(classify_comm("osmund-wm"), Some(WorkloadClass::Compositor));
        assert_eq!(classify_comm("quickshell"), Some(WorkloadClass::Shell));
        assert_eq!(classify_comm("osmund-shell"), Some(WorkloadClass::Shell));
        assert_eq!(classify_comm("rustc"), Some(WorkloadClass::BackgroundBuild));
        assert_eq!(classify_comm("clippy-driver"), Some(WorkloadClass::BackgroundBuild));
        assert_eq!(classify_comm("cc1plus"), Some(WorkloadClass::BackgroundBuild));
        assert_eq!(classify_comm("blood"), Some(WorkloadClass::BackgroundBuild));
        assert_eq!(classify_comm("brave"), None);
    }

    #[test]
    fn parses_proc_stat_starttime_even_with_parens_in_comm() {
        let stat = "1234 (my (weird) proc) S 1 1 1 0 -1 4194304 0 0 0 0 0 0 0 0 20 0 1 0 987654 0 0";
        assert_eq!(parse_stat_starttime(stat), Some(987654));
    }

    #[test]
    fn scan_and_apply_caches_and_prunes_exited_pids() {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("osmund-sched-test-{nanos}"));
        fs::create_dir_all(root.join("100")).unwrap();
        fs::create_dir_all(root.join("200")).unwrap();
        fs::write(root.join("100/comm"), "osmund-wm\n").unwrap();
        fs::write(root.join("100/stat"), "100 (osmund-wm) S 1 1 1 0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 111 0").unwrap();
        fs::write(root.join("200/comm"), "rustc\n").unwrap();
        fs::write(root.join("200/stat"), "200 (rustc) R 1 1 1 0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 222 0").unwrap();

        let mut seen = HashMap::new();
        let mut applied = Vec::new();
        let s1 = scan_and_apply(&root, &mut seen, |pid, cls| {
            applied.push((pid, cls));
            true
        });
        assert_eq!(s1, ApplySummary { elevated: 1, demoted: 1, skipped_cached: 0 });
        assert_eq!(applied.len(), 2);

        // Second tick skips already-tuned processes
        let s2 = scan_and_apply(&root, &mut seen, |_, _| true);
        assert_eq!(s2, ApplySummary { elevated: 0, demoted: 0, skipped_cached: 2 });

        // Exited PID 200 is pruned
        fs::remove_dir_all(root.join("200")).unwrap();
        let _ = scan_and_apply(&root, &mut seen, |_, _| true);
        assert!(!seen.contains_key(&200));
        assert!(seen.contains_key(&100));

        let _ = fs::remove_dir_all(&root);
    }
}
