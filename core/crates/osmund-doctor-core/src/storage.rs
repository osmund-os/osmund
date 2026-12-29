//! Live Linux Disk I/O Stall, Storage Health Probe & Safe Auto-Cleanup Fixer
//! (`#![forbid(unsafe_code)]`, zero external dependencies).
//!
//! Designed to catch and remediate QLC NVMe writeback stalls and storage exhaustion early:
//! - Parses `/proc/pressure/io` (`some`/`full` avg10/avg60/avg300) for sustained I/O stalls
//!   (`full avg60 > 20%` warning, `>= 50%` error, `>= 75%` critical).
//! - Identifies top disk-writing processes and uninterruptible D-state processes (all PII-redacted).
//! - Monitors root SSD utilization (`> 75%` warning for QLC SLC cache collapse, `>= 90%` error),
//!   NVMe queue schedulers (`/sys/block/nvme*/queue/scheduler`), and `fstrim.timer` health.
//! - Provides a strictly safe auto-cleanup scanner & executor for stale `/tmp/osmund-*` /
//!   `/tmp/obuntu-*` temp directories (older than safe age, non-symlink, not held open by any
//!   running process), stale APT archives, oversized journald logs, and advisory-only stale
//!   Cargo `target/` cache discovery without ever touching active workspaces.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use osmund_core::OsKind;

use crate::json::{JsonObject, JsonValue};
use crate::probes::{run_readonly_command, OriginInfo, ProblemEvent};
use crate::redact::{take_chars, Redactor};
use crate::store::fingerprint;
use crate::{DoctorFinding, DoctorProbe, Severity};

pub const IO_PSI_FULL_WARN_PCT: f64 = 20.0;
pub const IO_PSI_FULL_ERROR_PCT: f64 = 50.0;
pub const IO_PSI_FULL_CRITICAL_PCT: f64 = 75.0;
pub const IO_PSI_SOME_WARN_PCT: f64 = 40.0;
pub const D_STATE_WARN_COUNT: usize = 8;
pub const D_STATE_ERROR_COUNT: usize = 20;
pub const SSD_QLC_WARN_USED_PCT: u8 = 75;
pub const SSD_CRITICAL_USED_PCT: u8 = 90;
pub const DEFAULT_CLEANUP_MIN_AGE_SECS: u64 = 3600;
pub const DEFAULT_JOURNAL_WARN_BYTES: u64 = 512 * 1024 * 1024;
pub const DEFAULT_CARGO_ADVISORY_MIN_BYTES: u64 = 512 * 1024 * 1024;
pub const DEFAULT_CARGO_ADVISORY_MIN_AGE_SECS: u64 = 24 * 3600;

// --------------------------------------------------------------------------- PSI & Hardware Parsers

/// Parsed Linux PSI (`/proc/pressure/io`) averages (percentages 0.0..=100.0) and cumulative stall microseconds.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct IoPressure {
    pub some_avg10: f64,
    pub some_avg60: f64,
    pub some_avg300: f64,
    pub some_total_us: u64,
    pub full_avg10: f64,
    pub full_avg60: f64,
    pub full_avg300: f64,
    pub full_total_us: u64,
}

impl IoPressure {
    /// Parse the contents of `/proc/pressure/io`.
    pub fn parse_proc_pressure_io(text: &str) -> Option<Self> {
        let mut out = Self::default();
        let mut saw_any = false;
        for line in text.lines() {
            let trimmed = line.trim();
            let (is_full, rest) = if let Some(r) = trimmed.strip_prefix("some ") {
                (false, r)
            } else if let Some(r) = trimmed.strip_prefix("full ") {
                (true, r)
            } else {
                continue;
            };
            saw_any = true;
            for tok in rest.split_whitespace() {
                let Some((k, v)) = tok.split_once('=') else {
                    continue;
                };
                match (is_full, k) {
                    (false, "avg10") => out.some_avg10 = v.parse().unwrap_or(0.0),
                    (false, "avg60") => out.some_avg60 = v.parse().unwrap_or(0.0),
                    (false, "avg300") => out.some_avg300 = v.parse().unwrap_or(0.0),
                    (false, "total") => out.some_total_us = v.parse().unwrap_or(0),
                    (true, "avg10") => out.full_avg10 = v.parse().unwrap_or(0.0),
                    (true, "avg60") => out.full_avg60 = v.parse().unwrap_or(0.0),
                    (true, "avg300") => out.full_avg300 = v.parse().unwrap_or(0.0),
                    (true, "total") => out.full_total_us = v.parse().unwrap_or(0),
                    _ => {}
                }
            }
        }
        saw_any.then_some(out)
    }

    pub fn to_json(&self) -> JsonValue {
        let mut o = JsonObject::new();
        o.insert("some_avg10", JsonValue::Float(self.some_avg10));
        o.insert("some_avg60", JsonValue::Float(self.some_avg60));
        o.insert("some_avg300", JsonValue::Float(self.some_avg300));
        o.insert("full_avg10", JsonValue::Float(self.full_avg10));
        o.insert("full_avg60", JsonValue::Float(self.full_avg60));
        o.insert("full_avg300", JsonValue::Float(self.full_avg300));
        JsonValue::Object(o)
    }
}

/// Active & available I/O scheduler state for one NVMe block device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NvmeSchedulerInfo {
    pub device: String,
    pub active: String,
    pub available: Vec<String>,
}

/// Parse `/sys/block/<dev>/queue/scheduler` (e.g. `"[none] mq-deadline"` -> active `"none"`).
pub fn parse_block_scheduler(device: &str, raw: &str) -> Option<NvmeSchedulerInfo> {
    let mut active = None;
    let mut available = Vec::new();
    for tok in raw.split_whitespace() {
        if let Some(inner) = tok.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            if !inner.is_empty() {
                active = Some(inner.to_string());
                available.push(inner.to_string());
            }
        } else if !tok.is_empty() {
            available.push(tok.to_string());
        }
    }
    Some(NvmeSchedulerInfo {
        device: device.to_string(),
        active: active?,
        available,
    })
}

/// Disk utilization summary for a mountpoint (parsed from `df -P -B1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MountUsage {
    pub filesystem: String,
    pub mount_point: String,
    pub total_bytes: u64,
    pub used_bytes: u64,
    pub avail_bytes: u64,
    pub used_percent: u8,
}

/// Parse POSIX `df -P -B1` output into [`MountUsage`] rows.
pub fn parse_df_posix_bytes(output: &str) -> Vec<MountUsage> {
    let mut out = Vec::new();
    for line in output.lines().skip(1) {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 6 {
            continue;
        }
        let total_bytes = match cols[1].parse::<u64>() {
            Ok(v) => v,
            Err(_) => continue,
        };
        let used_bytes = cols[2].parse::<u64>().unwrap_or(0);
        let avail_bytes = cols[3].parse::<u64>().unwrap_or(0);
        let used_percent = cols[4]
            .trim_end_matches('%')
            .parse::<u8>()
            .unwrap_or(0);
        let mount_point = cols[5..].join(" ");
        out.push(MountUsage {
            filesystem: cols[0].to_string(),
            mount_point,
            total_bytes,
            used_bytes,
            avail_bytes,
            used_percent,
        });
    }
    out
}

/// One top disk-writing process summary (PII-redacted before export).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiskWriterProcess {
    pub pid: u32,
    pub comm: String,
    pub state: char,
    pub write_bytes: u64,
    pub read_bytes: u64,
    pub cmdline: String,
}

/// Parse `write_bytes` and `read_bytes` from `/proc/<pid>/io`.
pub fn parse_proc_io_bytes(raw: &str) -> (u64, u64) {
    let mut read_bytes = 0u64;
    let mut write_bytes = 0u64;
    for line in raw.lines() {
        if let Some(v) = line.strip_prefix("read_bytes:") {
            read_bytes = v.trim().parse().unwrap_or(0);
        } else if let Some(v) = line.strip_prefix("write_bytes:") {
            write_bytes = v.trim().parse().unwrap_or(0);
        }
    }
    (read_bytes, write_bytes)
}

/// Parse `(comm, state_char)` from `/proc/<pid>/stat` safely (handles parentheses in `comm`).
pub fn parse_proc_stat_comm_state(stat_line: &str) -> Option<(String, char)> {
    let lparen = stat_line.find('(')?;
    let rparen = stat_line.rfind(')')?;
    if rparen <= lparen {
        return None;
    }
    let comm = stat_line[lparen + 1..rparen].to_string();
    let after = stat_line[rparen + 1..].trim_start();
    let state = after.chars().next()?;
    Some((comm, state))
}

/// Parse `journalctl --disk-usage` output (e.g. `"Archived and active journals take up 1.2G in the file system."`)
/// into approximate bytes.
pub fn parse_journal_disk_usage_bytes(output: &str) -> Option<u64> {
    let idx = output.find("take up ")?;
    let rest = &output[idx + "take up ".len()..];
    let tok = rest.split_whitespace().next()?;
    parse_human_size_bytes(tok)
}

/// Parse a compact human size token (`"1.2G"`, `"640.5M"`, `"512K"`, `"1024B"`, `"128MiB"`).
pub fn parse_human_size_bytes(tok: &str) -> Option<u64> {
    let s = tok.trim();
    if s.is_empty() {
        return None;
    }
    let num_end = s
        .bytes()
        .take_while(|b| b.is_ascii_digit() || *b == b'.')
        .count();
    if num_end == 0 {
        return None;
    }
    let val: f64 = s[..num_end].parse().ok()?;
    if !val.is_finite() || val < 0.0 {
        return None;
    }
    let unit = s[num_end..].trim().to_ascii_uppercase();
    let mult: f64 = match unit.as_str() {
        "" | "B" => 1.0,
        "K" | "KB" | "KIB" => 1024.0,
        "M" | "MB" | "MIB" => 1024.0 * 1024.0,
        "G" | "GB" | "GIB" => 1024.0 * 1024.0 * 1024.0,
        "T" | "TB" | "TIB" => 1024.0 * 1024.0 * 1024.0 * 1024.0,
        _ => return None,
    };
    Some((val * mult) as u64)
}

// --------------------------------------------------------------------------- LinuxStorageIoProbe

/// Input snapshot for [`LinuxStorageIoProbe`] (injectable for deterministic unit tests).
#[derive(Debug, Clone, Default)]
pub struct LinuxStorageIoInput {
    pub pressure: Option<IoPressure>,
    pub d_state_processes: usize,
    pub top_writers: Vec<DiskWriterProcess>,
    pub root_usage: Option<MountUsage>,
    pub tmp_on_tmpfs: Option<bool>,
    pub nvme_schedulers: Vec<NvmeSchedulerInfo>,
    pub fstrim_timer_enabled: Option<bool>,
    pub fstrim_timer_active: Option<bool>,
    pub journal_bytes: Option<u64>,
    pub redactor: Redactor,
}

/// Live Disk I/O Stall & Storage Health Probe for Linux / Headless hosts.
#[derive(Debug, Clone)]
pub struct LinuxStorageIoProbe {
    input: LinuxStorageIoInput,
}

impl LinuxStorageIoProbe {
    pub fn new(input: LinuxStorageIoInput) -> Self {
        Self { input }
    }

    /// Collect live read-only disk I/O pressure, D-state count, top disk writers, root SSD
    /// capacity, NVMe scheduler posture, and `fstrim.timer` health on Linux.
    pub fn collect_live(redactor: Redactor) -> Self {
        if !cfg!(target_os = "linux") {
            return Self::new(LinuxStorageIoInput {
                redactor,
                ..Default::default()
            });
        }

        let pressure = fs::read_to_string("/proc/pressure/io")
            .ok()
            .and_then(|s| IoPressure::parse_proc_pressure_io(&s));

        let (d_state_processes, top_writers) = scan_live_proc_io(5);

        let df_out = run_readonly_command(&["df", "-P", "-B1", "/", "/tmp"]);
        let mounts = parse_df_posix_bytes(&df_out);
        let root_usage = mounts.iter().find(|m| m.mount_point == "/").cloned();
        let tmp_on_tmpfs = mounts
            .iter()
            .find(|m| m.mount_point == "/tmp")
            .map(|m| m.filesystem.eq_ignore_ascii_case("tmpfs"));

        let mut nvme_schedulers = Vec::new();
        if let Ok(entries) = fs::read_dir("/sys/block") {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if !name.starts_with("nvme") {
                    continue;
                }
                let sched_path = entry.path().join("queue").join("scheduler");
                if let Ok(raw) = fs::read_to_string(&sched_path) {
                    if let Some(info) = parse_block_scheduler(&name, &raw) {
                        nvme_schedulers.push(info);
                    }
                }
            }
        }
        nvme_schedulers.sort_by(|a, b| a.device.cmp(&b.device));

        let fstrim_enabled_raw = run_readonly_command(&["systemctl", "is-enabled", "fstrim.timer"]);
        let fstrim_timer_enabled = if fstrim_enabled_raw.trim().is_empty() {
            None
        } else {
            Some(matches!(
                fstrim_enabled_raw.trim(),
                "enabled" | "static" | "enabled-runtime"
            ))
        };
        let fstrim_active_raw = run_readonly_command(&["systemctl", "is-active", "fstrim.timer"]);
        let fstrim_timer_active = if fstrim_active_raw.trim().is_empty() {
            None
        } else {
            Some(fstrim_active_raw.trim() == "active")
        };

        let journal_raw = run_readonly_command(&["journalctl", "--disk-usage"]);
        let journal_bytes = parse_journal_disk_usage_bytes(&journal_raw);

        Self::new(LinuxStorageIoInput {
            pressure,
            d_state_processes,
            top_writers,
            root_usage,
            tmp_on_tmpfs,
            nvme_schedulers,
            fstrim_timer_enabled,
            fstrim_timer_active,
            journal_bytes,
            redactor,
        })
    }

    pub fn input(&self) -> &LinuxStorageIoInput {
        &self.input
    }

    /// Evaluate the snapshot into PII-redacted [`ProblemEvent`]s.
    pub fn collect_events(&self) -> Vec<ProblemEvent> {
        let mut events = Vec::new();
        let i = &self.input;
        let r = &i.redactor;

        let writers_summary = format_top_writers_redacted(&i.top_writers, r);
        let io_stalled = i
            .pressure
            .is_some_and(|p| p.full_avg60 > IO_PSI_FULL_WARN_PCT);

        // 1. Sustained PSI Disk I/O Stall (full avg60 > 20%) or high D-state queue
        if let Some(p) = i.pressure {
            if p.full_avg60 > IO_PSI_FULL_WARN_PCT
                || (p.some_avg60 > IO_PSI_SOME_WARN_PCT && i.d_state_processes >= D_STATE_WARN_COUNT)
            {
                let sev = if p.full_avg60 >= IO_PSI_FULL_CRITICAL_PCT
                    || (p.full_avg60 >= IO_PSI_FULL_ERROR_PCT
                        && i.d_state_processes >= D_STATE_ERROR_COUNT)
                {
                    Severity::Critical
                } else if p.full_avg60 >= IO_PSI_FULL_ERROR_PCT {
                    Severity::Error
                } else {
                    Severity::Warn
                };
                let mut evidence = vec![
                    ("psi_some_avg10".to_string(), format!("{:.2}", p.some_avg10)),
                    ("psi_some_avg60".to_string(), format!("{:.2}", p.some_avg60)),
                    ("psi_full_avg10".to_string(), format!("{:.2}", p.full_avg10)),
                    ("psi_full_avg60".to_string(), format!("{:.2}", p.full_avg60)),
                    (
                        "d_state_processes".to_string(),
                        i.d_state_processes.to_string(),
                    ),
                ];
                if !writers_summary.is_empty() {
                    evidence.push(("top_writers".to_string(), writers_summary.clone()));
                }
                if let Some(ref root) = i.root_usage {
                    evidence.push((
                        "root_used_percent".to_string(),
                        format!("{}%", root.used_percent),
                    ));
                }
                let writer_hint = if writers_summary.is_empty() {
                    String::new()
                } else {
                    format!(" — top writers: {}", take_chars(&writers_summary, 90))
                };
                events.push(ProblemEvent {
                    fp: fingerprint("health", "linux-io-stall", "psi-full-avg60"),
                    os: OsKind::Linux,
                    kind: "health".to_string(),
                    subject: "linux-io-stall".to_string(),
                    unit: String::new(),
                    title: take_chars(
                        &r.redact(&format!(
                            "Sustained Disk I/O stall (PSI full avg60={:.1}%, some avg60={:.1}%, {} D-state){writer_hint}",
                            p.full_avg60, p.some_avg60, i.d_state_processes
                        )),
                        140,
                    ),
                    origin: storage_origin("osmund-storage-io"),
                    source: "storage-io-probe".to_string(),
                    evidence,
                    severity: sev,
                    finding_code: "linux-io-stall".to_string(),
                    auto_fixable: true,
                    quiet: false,
                    no_hooks: false,
                });
            }
        }

        // 2. SSD free-space threshold (> 75% QLC SLC cache collapse warning, >= 90% critical)
        if let Some(ref root) = i.root_usage {
            if root.used_percent > SSD_QLC_WARN_USED_PCT {
                let sev = if root.used_percent >= SSD_CRITICAL_USED_PCT {
                    Severity::Error
                } else {
                    Severity::Warn
                };
                let avail_gib = (root.avail_bytes as f64) / (1024.0 * 1024.0 * 1024.0);
                let tmp_note = match i.tmp_on_tmpfs {
                    Some(false) => " (/tmp backed by root disk)",
                    _ => "",
                };
                events.push(ProblemEvent {
                    fp: fingerprint("health", "linux-storage-qlc", "root-used-pct"),
                    os: OsKind::Linux,
                    kind: "health".to_string(),
                    subject: "linux-storage-cleanup".to_string(),
                    unit: String::new(),
                    title: format!(
                        "Root SSD at {}% capacity ({avail_gib:.1} GiB free) — above 75% QLC SLC cache threshold{tmp_note}",
                        root.used_percent
                    ),
                    origin: storage_origin("osmund-storage-io"),
                    source: "storage-io-probe".to_string(),
                    evidence: vec![
                        ("mount".to_string(), root.mount_point.clone()),
                        ("used_percent".to_string(), root.used_percent.to_string()),
                        ("avail_gib".to_string(), format!("{avail_gib:.1}")),
                        (
                            "tmp_on_tmpfs".to_string(),
                            i.tmp_on_tmpfs
                                .map(|b| b.to_string())
                                .unwrap_or_else(|| "unknown".to_string()),
                        ),
                    ],
                    severity: sev,
                    finding_code: "linux-storage-qlc-threshold".to_string(),
                    auto_fixable: true,
                    quiet: false,
                    no_hooks: false,
                });
            }
        }

        // 3. NVMe scheduler health (`[none]` with `mq-deadline`/`bfq`/`kyber` available)
        let none_devs: Vec<&str> = i
            .nvme_schedulers
            .iter()
            .filter(|s| {
                s.active == "none"
                    && s.available
                        .iter()
                        .any(|a| matches!(a.as_str(), "mq-deadline" | "bfq" | "kyber"))
            })
            .map(|s| s.device.as_str())
            .collect();
        if !none_devs.is_empty() {
            let sev = if io_stalled
                || i.root_usage
                    .as_ref()
                    .is_some_and(|u| u.used_percent > SSD_QLC_WARN_USED_PCT)
            {
                Severity::Warn
            } else {
                Severity::Info
            };
            events.push(ProblemEvent {
                fp: fingerprint("health", "linux-nvme-scheduler", "none"),
                os: OsKind::Linux,
                kind: "health".to_string(),
                subject: "linux-nvme-scheduler".to_string(),
                unit: String::new(),
                title: format!(
                    "NVMe scheduler is 'none' on {} (mq-deadline available for stall fairness)",
                    none_devs.join(", ")
                ),
                origin: storage_origin("osmund-storage-io"),
                source: "storage-io-probe".to_string(),
                evidence: vec![
                    ("devices".to_string(), none_devs.join(", ")),
                    ("active".to_string(), "none".to_string()),
                    ("recommended".to_string(), "mq-deadline".to_string()),
                ],
                severity: sev,
                finding_code: "linux-nvme-scheduler-none".to_string(),
                auto_fixable: false,
                quiet: sev == Severity::Info,
                no_hooks: sev == Severity::Info,
            });
        }

        // 4. `fstrim.timer` disabled/inactive on SSD/NVMe host
        if !i.nvme_schedulers.is_empty()
            && (i.fstrim_timer_enabled == Some(false) || i.fstrim_timer_active == Some(false))
        {
            events.push(ProblemEvent {
                fp: fingerprint("health", "fstrim.timer", "inactive"),
                os: OsKind::Linux,
                kind: "health".to_string(),
                subject: "fstrim.timer".to_string(),
                unit: "fstrim.timer".to_string(),
                title: "Periodic SSD TRIM (fstrim.timer) is disabled or inactive".to_string(),
                origin: storage_origin("osmund-storage-io"),
                source: "storage-io-probe".to_string(),
                evidence: vec![
                    (
                        "enabled".to_string(),
                        i.fstrim_timer_enabled
                            .map(|b| b.to_string())
                            .unwrap_or_else(|| "unknown".to_string()),
                    ),
                    (
                        "active".to_string(),
                        i.fstrim_timer_active
                            .map(|b| b.to_string())
                            .unwrap_or_else(|| "unknown".to_string()),
                    ),
                ],
                severity: Severity::Warn,
                finding_code: "linux-fstrim-disabled".to_string(),
                auto_fixable: true,
                quiet: false,
                no_hooks: false,
            });
        }

        // 5. Oversized systemd journal logs
        if let Some(jbytes) = i.journal_bytes {
            if jbytes > DEFAULT_JOURNAL_WARN_BYTES {
                let mib = jbytes / (1024 * 1024);
                events.push(ProblemEvent {
                    fp: fingerprint("health", "linux-journal-size", "oversized"),
                    os: OsKind::Linux,
                    kind: "health".to_string(),
                    subject: "linux-storage-cleanup".to_string(),
                    unit: String::new(),
                    title: format!("Systemd journal logs occupy {mib} MiB (> 512 MiB budget)"),
                    origin: storage_origin("osmund-storage-io"),
                    source: "storage-io-probe".to_string(),
                    evidence: vec![("journal_mib".to_string(), mib.to_string())],
                    severity: Severity::Warn,
                    finding_code: "linux-journal-oversized".to_string(),
                    auto_fixable: true,
                    quiet: false,
                    no_hooks: false,
                });
            }
        }

        events
    }
}

impl DoctorProbe for LinuxStorageIoProbe {
    fn probe_name(&self) -> &'static str {
        "linux-storage-io-health"
    }

    fn run(&self) -> Vec<DoctorFinding> {
        self.collect_events()
            .into_iter()
            .map(|e| e.to_finding())
            .collect()
    }
}

fn storage_origin(component: &str) -> OriginInfo {
    OriginInfo {
        origin: "osmund".to_string(),
        component: component.to_string(),
        path: String::new(),
        package: "osmund-core".to_string(),
    }
}

fn format_top_writers_redacted(writers: &[DiskWriterProcess], redactor: &Redactor) -> String {
    writers
        .iter()
        .take(5)
        .map(|w| {
            let mib = w.write_bytes as f64 / (1024.0 * 1024.0);
            let comm = redactor.redact(&w.comm);
            format!("{comm}[{}]({},{mib:.0}MiB)", w.pid, w.state)
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn scan_live_proc_io(top_n: usize) -> (usize, Vec<DiskWriterProcess>) {
    let mut d_state = 0usize;
    let mut writers = Vec::new();
    let Ok(entries) = fs::read_dir("/proc") else {
        return (0, writers);
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(pid_str) = name.to_str() else {
            continue;
        };
        let Ok(pid) = pid_str.parse::<u32>() else {
            continue;
        };
        let pdir = entry.path();
        let Ok(stat) = fs::read_to_string(pdir.join("stat")) else {
            continue;
        };
        let Some((comm, state)) = parse_proc_stat_comm_state(&stat) else {
            continue;
        };
        if state == 'D' {
            d_state += 1;
        }
        let Ok(io_raw) = fs::read_to_string(pdir.join("io")) else {
            continue;
        };
        let (read_bytes, write_bytes) = parse_proc_io_bytes(&io_raw);
        if write_bytes == 0 && state != 'D' {
            continue;
        }
        let cmdline = fs::read(pdir.join("cmdline"))
            .ok()
            .map(|raw| {
                raw.split(|&b| b == 0)
                    .filter(|s| !s.is_empty())
                    .map(|s| String::from_utf8_lossy(s).into_owned())
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .unwrap_or_default();
        writers.push(DiskWriterProcess {
            pid,
            comm,
            state,
            write_bytes,
            read_bytes,
            cmdline,
        });
    }
    writers.sort_by(|a, b| {
        b.write_bytes
            .cmp(&a.write_bytes)
            .then_with(|| a.pid.cmp(&b.pid))
    });
    writers.truncate(top_n);
    (d_state, writers)
}

// --------------------------------------------------------------------------- Safe Auto-Cleanup Fixer

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CleanupKind {
    /// Stale `/tmp/osmund-*` / `/tmp/obuntu-*` directory safe for automatic removal.
    StaleTempDir,
    /// System APT archive cache (`/var/cache/apt/archives`) cleaned via `pkexec apt-get clean`.
    AptCache,
    /// Systemd journal logs vacuumed via `pkexec journalctl --vacuum-size=256M`.
    JournalLogs,
    /// Advisory-only stale Cargo `target*/` cache (surfaced for operator review, never auto-deleted).
    AdvisoryCargoTarget,
}

impl CleanupKind {
    pub fn as_str(self) -> &'static str {
        match self {
            CleanupKind::StaleTempDir => "stale-temp-dir",
            CleanupKind::AptCache => "apt-cache",
            CleanupKind::JournalLogs => "journal-logs",
            CleanupKind::AdvisoryCargoTarget => "advisory-cargo-target",
        }
    }
}

/// One discovered cleanup target with size, age, and safety classification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CleanupTarget {
    pub kind: CleanupKind,
    pub path: PathBuf,
    pub bytes: u64,
    pub age_secs: u64,
    pub auto_removable: bool,
    pub reason: String,
    pub suggested_command: Option<Vec<String>>,
}

impl CleanupTarget {
    pub fn to_json(&self, redactor: &Redactor) -> JsonValue {
        let mut o = JsonObject::new();
        o.insert("kind", JsonValue::from(self.kind.as_str()));
        o.insert(
            "path",
            JsonValue::from(redactor.redact(&self.path.to_string_lossy())),
        );
        o.insert("bytes", JsonValue::from(self.bytes));
        o.insert("age_secs", JsonValue::from(self.age_secs));
        o.insert("auto_removable", JsonValue::Bool(self.auto_removable));
        o.insert("reason", JsonValue::from(redactor.redact(&self.reason)));
        if let Some(ref cmd) = self.suggested_command {
            o.insert(
                "suggested_command",
                JsonValue::Array(
                    cmd.iter()
                        .map(|a| JsonValue::from(redactor.redact(a)))
                        .collect(),
                ),
            );
        }
        JsonValue::Object(o)
    }
}

/// Options controlling safe cleanup discovery (fully injectable for unit tests).
#[derive(Debug, Clone)]
pub struct CleanupOptions {
    pub tmp_dir: PathBuf,
    pub apt_archives_dir: PathBuf,
    pub cargo_scan_roots: Vec<PathBuf>,
    pub active_workspace_roots: Vec<PathBuf>,
    pub min_temp_age_secs: u64,
    pub journal_bytes: Option<u64>,
    pub journal_warn_bytes: u64,
    pub cargo_min_bytes: u64,
    pub cargo_min_age_secs: u64,
    pub now_unix_secs: u64,
}

impl CleanupOptions {
    pub fn host_default(home_dir: &Path, active_workspace: Option<PathBuf>) -> Self {
        let now_unix_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let mut cargo_scan_roots = vec![home_dir.to_path_buf()];
        let src = home_dir.join("src");
        if src.is_dir() {
            cargo_scan_roots.push(src);
        }
        let mut active_workspace_roots = Vec::new();
        if let Some(ws) = active_workspace {
            active_workspace_roots.push(ws);
        }
        let t3_wt = home_dir.join(".t3").join("worktrees");
        if t3_wt.is_dir() {
            active_workspace_roots.push(t3_wt);
        }
        let journal_raw = run_readonly_command(&["journalctl", "--disk-usage"]);
        let journal_bytes = parse_journal_disk_usage_bytes(&journal_raw);
        Self {
            tmp_dir: PathBuf::from("/tmp"),
            apt_archives_dir: PathBuf::from("/var/cache/apt/archives"),
            cargo_scan_roots,
            active_workspace_roots,
            min_temp_age_secs: DEFAULT_CLEANUP_MIN_AGE_SECS,
            journal_bytes,
            journal_warn_bytes: DEFAULT_JOURNAL_WARN_BYTES,
            cargo_min_bytes: DEFAULT_CARGO_ADVISORY_MIN_BYTES,
            cargo_min_age_secs: DEFAULT_CARGO_ADVISORY_MIN_AGE_SECS,
            now_unix_secs,
        }
    }
}

/// Discovered cleanup plan before any mutations occur.
#[derive(Debug, Clone, Default)]
pub struct CleanupPlan {
    pub targets: Vec<CleanupTarget>,
    pub skipped_in_use: usize,
    pub skipped_too_fresh: usize,
    pub skipped_unsafe: usize,
}

impl CleanupPlan {
    pub fn auto_reclaimable_bytes(&self) -> u64 {
        self.targets
            .iter()
            .filter(|t| t.auto_removable)
            .map(|t| t.bytes)
            .sum()
    }

    pub fn advisory_reclaimable_bytes(&self) -> u64 {
        self.targets
            .iter()
            .filter(|t| !t.auto_removable)
            .map(|t| t.bytes)
            .sum()
    }

    pub fn to_json(&self, redactor: &Redactor) -> JsonValue {
        let mut o = JsonObject::new();
        o.insert(
            "auto_reclaimable_bytes",
            JsonValue::from(self.auto_reclaimable_bytes()),
        );
        o.insert(
            "advisory_reclaimable_bytes",
            JsonValue::from(self.advisory_reclaimable_bytes()),
        );
        o.insert("skipped_in_use", JsonValue::from(self.skipped_in_use));
        o.insert("skipped_too_fresh", JsonValue::from(self.skipped_too_fresh));
        o.insert("skipped_unsafe", JsonValue::from(self.skipped_unsafe));
        o.insert(
            "targets",
            JsonValue::Array(self.targets.iter().map(|t| t.to_json(redactor)).collect()),
        );
        JsonValue::Object(o)
    }
}

/// Outcome of executing a [`CleanupPlan`].
#[derive(Debug, Clone, Default)]
pub struct CleanupExecutionReport {
    pub dry_run: bool,
    pub removed_count: usize,
    pub reclaimed_bytes: u64,
    pub system_steps_ran: Vec<String>,
    pub errors: Vec<String>,
}

impl CleanupExecutionReport {
    pub fn to_json(&self, redactor: &Redactor) -> JsonValue {
        let mut o = JsonObject::new();
        o.insert("dry_run", JsonValue::Bool(self.dry_run));
        o.insert("removed_count", JsonValue::from(self.removed_count));
        o.insert("reclaimed_bytes", JsonValue::from(self.reclaimed_bytes));
        o.insert(
            "system_steps_ran",
            JsonValue::Array(
                self.system_steps_ran
                    .iter()
                    .map(|s| JsonValue::from(redactor.redact(s)))
                    .collect(),
            ),
        );
        o.insert(
            "errors",
            JsonValue::Array(
                self.errors
                    .iter()
                    .map(|e| JsonValue::from(redactor.redact(e)))
                    .collect(),
            ),
        );
        JsonValue::Object(o)
    }
}

/// Collect canonical paths currently opened (via `/proc/<pid>/fd/*` or `/proc/<pid>/cwd`) by
/// running processes under `prefix_dir` (e.g. `/tmp`).
pub fn collect_open_paths_under(prefix_dir: &Path) -> HashSet<PathBuf> {
    let mut open = HashSet::new();
    if !cfg!(target_os = "linux") {
        return open;
    }
    let Ok(proc_entries) = fs::read_dir("/proc") else {
        return open;
    };
    for entry in proc_entries.flatten() {
        let name = entry.file_name();
        if !name
            .to_str()
            .is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
        {
            continue;
        }
        let pdir = entry.path();
        if let Ok(cwd) = fs::read_link(pdir.join("cwd")) {
            if cwd.starts_with(prefix_dir) {
                open.insert(cwd);
            }
        }
        if let Ok(fds) = fs::read_dir(pdir.join("fd")) {
            for fd in fds.flatten() {
                if let Ok(target) = fs::read_link(fd.path()) {
                    if target.starts_with(prefix_dir) {
                        open.insert(target);
                    }
                }
            }
        }
    }
    open
}

/// Scan safe auto-cleanup candidates and advisory storage reclamation targets.
///
/// Strictly read-only: never modifies the filesystem.
pub fn scan_cleanup_targets(
    opts: &CleanupOptions,
    open_paths: &HashSet<PathBuf>,
) -> CleanupPlan {
    let mut plan = CleanupPlan::default();

    // 1. Stale `/tmp/osmund-*` and `/tmp/obuntu-*` directories (never files, never symlinks, never open)
    if let Ok(entries) = fs::read_dir(&opts.tmp_dir) {
        let mut names: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        names.sort();
        for path in names {
            let Some(fname) = path.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            if !is_safe_temp_dir_name(fname) {
                continue;
            }
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
                plan.skipped_unsafe += 1;
                continue;
            }
            if is_path_held_open(&path, open_paths) {
                plan.skipped_in_use += 1;
                continue;
            }
            let age_secs = entry_age_secs(&meta, opts.now_unix_secs);
            if age_secs < opts.min_temp_age_secs {
                plan.skipped_too_fresh += 1;
                continue;
            }
            let bytes = bounded_dir_size(&path, 4096);
            plan.targets.push(CleanupTarget {
                kind: CleanupKind::StaleTempDir,
                path,
                bytes,
                age_secs,
                auto_removable: true,
                reason: format!(
                    "Stale OSmund/Obuntu temp directory ({} min old, no open handles)",
                    age_secs / 60
                ),
                suggested_command: None,
            });
        }
    }

    // 2. Stale APT `.deb` archives in `/var/cache/apt/archives`
    if let Ok(entries) = fs::read_dir(&opts.apt_archives_dir) {
        let mut deb_bytes = 0u64;
        let mut deb_count = 0usize;
        for entry in entries.flatten() {
            let p = entry.path();
            if p.extension().is_some_and(|e| e == "deb") {
                if let Ok(m) = entry.metadata() {
                    if m.is_file() {
                        deb_bytes = deb_bytes.saturating_add(m.len());
                        deb_count += 1;
                    }
                }
            }
        }
        if deb_bytes >= 32 * 1024 * 1024 {
            plan.targets.push(CleanupTarget {
                kind: CleanupKind::AptCache,
                path: opts.apt_archives_dir.clone(),
                bytes: deb_bytes,
                age_secs: 0,
                auto_removable: false,
                reason: format!(
                    "{deb_count} cached APT .deb package(s) ({} MiB); clean with apt-get clean",
                    deb_bytes / (1024 * 1024)
                ),
                suggested_command: Some(vec![
                    "pkexec".to_string(),
                    "apt-get".to_string(),
                    "clean".to_string(),
                ]),
            });
        }
    }

    // 3. Oversized systemd journald logs
    if let Some(jbytes) = opts.journal_bytes {
        if jbytes > opts.journal_warn_bytes {
            let reclaim = jbytes.saturating_sub(256 * 1024 * 1024);
            plan.targets.push(CleanupTarget {
                kind: CleanupKind::JournalLogs,
                path: PathBuf::from("/var/log/journal"),
                bytes: reclaim,
                age_secs: 0,
                auto_removable: false,
                reason: format!(
                    "Journald logs occupy {} MiB (> {} MiB budget); vacuum to 256M",
                    jbytes / (1024 * 1024),
                    opts.journal_warn_bytes / (1024 * 1024)
                ),
                suggested_command: Some(vec![
                    "pkexec".to_string(),
                    "journalctl".to_string(),
                    "--vacuum-size=256M".to_string(),
                ]),
            });
        }
    }

    // 4. Advisory-only stale Cargo `target*/` caches (never auto-deleted; skips active workspaces)
    let mut seen_targets = HashSet::new();
    for root in &opts.cargo_scan_roots {
        discover_stale_cargo_targets(root, 0, opts, open_paths, &mut seen_targets, &mut plan);
    }

    plan
}

/// Execute safe cleanup on a [`CleanupPlan`].
///
/// - When `dry_run` is `true`, makes zero changes.
/// - Auto-removes ONLY [`CleanupKind::StaleTempDir`] entries that remain non-symlink directories
///   strictly inside `expected_tmp_dir` and not held open in `open_paths`.
/// - When `include_system` is `true`, runs `suggested_command` for `AptCache` and `JournalLogs`
///   through the injected `exec_step` runner.
/// - NEVER auto-deletes [`CleanupKind::AdvisoryCargoTarget`] directories!
pub fn execute_cleanup<F>(
    plan: &CleanupPlan,
    expected_tmp_dir: &Path,
    open_paths: &HashSet<PathBuf>,
    dry_run: bool,
    include_system: bool,
    mut exec_step: F,
) -> CleanupExecutionReport
where
    F: FnMut(&[String]) -> (i32, String),
{
    let mut report = CleanupExecutionReport {
        dry_run,
        ..Default::default()
    };
    if dry_run {
        return report;
    }

    for t in &plan.targets {
        match t.kind {
            CleanupKind::StaleTempDir if t.auto_removable => {
                // Re-verify path boundary, non-symlink directory, and not-held-open right before delete
                if t.path.parent() != Some(expected_tmp_dir)
                    || !t
                        .path
                        .file_name()
                        .and_then(|s| s.to_str())
                        .is_some_and(is_safe_temp_dir_name)
                {
                    report
                        .errors
                        .push(format!("refused unsafe cleanup path: {}", t.path.display()));
                    continue;
                }
                if is_path_held_open(&t.path, open_paths) {
                    continue;
                }
                match fs::symlink_metadata(&t.path) {
                    Ok(m) if !m.file_type().is_symlink() && m.file_type().is_dir() => {
                        match fs::remove_dir_all(&t.path) {
                            Ok(()) => {
                                report.removed_count += 1;
                                report.reclaimed_bytes =
                                    report.reclaimed_bytes.saturating_add(t.bytes);
                            }
                            Err(e) => report
                                .errors
                                .push(format!("failed to remove {}: {e}", t.path.display())),
                        }
                    }
                    _ => {}
                }
            }
            CleanupKind::AptCache | CleanupKind::JournalLogs if include_system => {
                if let Some(ref cmd) = t.suggested_command {
                    let (code, text) = exec_step(cmd);
                    if code == 0 {
                        report.system_steps_ran.push(cmd.join(" "));
                        report.reclaimed_bytes = report.reclaimed_bytes.saturating_add(t.bytes);
                    } else {
                        report.errors.push(format!(
                            "{} exited {}: {}",
                            cmd.join(" "),
                            code,
                            text.trim()
                        ));
                    }
                }
            }
            _ => {}
        }
    }

    report
}

fn is_safe_temp_dir_name(name: &str) -> bool {
    if name.contains("..") || name.contains('/') || name.contains('\\') || name.contains('\0') {
        return false;
    }
    (name.starts_with("osmund-") || name.starts_with("obuntu-")) && name.len() > 7
}

fn is_path_held_open(dir: &Path, open_paths: &HashSet<PathBuf>) -> bool {
    open_paths.iter().any(|p| p == dir || p.starts_with(dir))
}

fn entry_age_secs(meta: &fs::Metadata, now_unix_secs: u64) -> u64 {
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(now_unix_secs);
    now_unix_secs.saturating_sub(mtime)
}

fn bounded_dir_size(dir: &Path, max_entries: usize) -> u64 {
    let mut total = 0u64;
    let mut seen = 0usize;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(cur) = stack.pop() {
        let Ok(rd) = fs::read_dir(&cur) else {
            continue;
        };
        for entry in rd.flatten() {
            seen += 1;
            if seen > max_entries {
                return total;
            }
            let Ok(m) = entry.metadata() else {
                continue;
            };
            if m.file_type().is_symlink() {
                continue;
            }
            if m.is_file() {
                total = total.saturating_add(m.len());
            } else if m.is_dir() {
                stack.push(entry.path());
            }
        }
    }
    total
}

fn discover_stale_cargo_targets(
    dir: &Path,
    depth: usize,
    opts: &CleanupOptions,
    open_paths: &HashSet<PathBuf>,
    seen: &mut HashSet<PathBuf>,
    plan: &mut CleanupPlan,
) {
    if depth > 2 {
        return;
    }
    if opts
        .active_workspace_roots
        .iter()
        .any(|ws| dir == ws || dir.starts_with(ws))
    {
        return;
    }
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
            continue;
        }
        if opts
            .active_workspace_roots
            .iter()
            .any(|ws| path == *ws || path.starts_with(ws))
        {
            continue;
        }
        let is_cargo_target = (name == "target" || name.starts_with("target-"))
            && (path.join("CACHEDIR.TAG").is_file()
                || path.join("debug").is_dir()
                || path.join("release").is_dir());
        if is_cargo_target {
            if !seen.insert(path.clone()) || is_path_held_open(&path, open_paths) {
                continue;
            }
            let age_secs = entry_age_secs(&meta, opts.now_unix_secs);
            if age_secs < opts.cargo_min_age_secs {
                continue;
            }
            let bytes = bounded_dir_size(&path, 8192);
            if bytes < opts.cargo_min_bytes {
                continue;
            }
            let manifest_dir = path.parent().unwrap_or(dir);
            let cmd = if manifest_dir.join("Cargo.toml").is_file() {
                vec![
                    "cargo".to_string(),
                    "clean".to_string(),
                    "--manifest-path".to_string(),
                    manifest_dir.join("Cargo.toml").to_string_lossy().into_owned(),
                ]
            } else {
                vec![
                    "rm".to_string(),
                    "-rf".to_string(),
                    "--".to_string(),
                    path.to_string_lossy().into_owned(),
                ]
            };
            plan.targets.push(CleanupTarget {
                kind: CleanupKind::AdvisoryCargoTarget,
                path,
                bytes,
                age_secs,
                auto_removable: false,
                reason: format!(
                    "Advisory stale Cargo build cache ({} MiB, {}h old; not in active workspace)",
                    bytes / (1024 * 1024),
                    age_secs / 3600
                ),
                suggested_command: Some(cmd),
            });
        } else {
            discover_stale_cargo_targets(&path, depth + 1, opts, open_paths, seen, plan);
        }
    }
}
