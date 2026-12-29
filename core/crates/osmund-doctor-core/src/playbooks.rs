//! Deterministic, approval-gated auto-repair playbooks across Linux, Windows, and Headless.
//!
//! Safety invariants (inherited from `obuntu-doctor` and extended cross-OS):
//! 1. **Explicit approval gate**: playbooks never execute without `approved == true` AND a
//!    matching SHA-256 preview hash so a tampered history file cannot smuggle commands.
//! 2. **Protected service denylist**: never offers one-click restart for critical OS services
//!    (Linux: cryptsetup/fsck/logind/udevd/journald/dbus/polkit/display-manager/doctor;
//!    Windows: lsass/csrss/wininit/winlogon/services/smss/RpcSs/EventLog/BFE/MpsSvc).
//! 3. **Non-destructive by default**: caches/stale files are moved aside (never deleted) with
//!    typed, reversible [`UndoAction`] descriptors rebuilt strictly from validated fields.
//! 4. **Zero command injection**: every unit name, package name, version, and Windows service
//!    name is strictly grammar-checked before constructing any command argv.

use std::path::PathBuf;

use osmund_core::OsKind;

use crate::context::{parse_iso_datetime, PackageChange};
use crate::crypto::sha256_hex;
use crate::json::{JsonObject, JsonValue};
use crate::probes::friendly_name;
use crate::redact::{redact_text, tail_chars};
use crate::{DoctorFixer, RepairOutcome};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum RiskLevel {
    None,
    Low,
    Medium,
    High,
}

impl RiskLevel {
    pub fn as_str(&self) -> &'static str {
        match self {
            RiskLevel::None => "none",
            RiskLevel::Low => "low",
            RiskLevel::Medium => "medium",
            RiskLevel::High => "high",
        }
    }
}

/// Typed, reversible undo specification (undo commands are always rebuilt from these fields,
/// never read as raw command lines from disk).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UndoAction {
    Move {
        from: String,
        to: String,
    },
    AptVersion {
        pkg: String,
        version: String,
    },
    AptRemove {
        pkg: String,
    },
    PathPerms {
        path: String,
        owner: String,
        mode: String,
    },
    DisableUnit {
        unit: String,
        scope: String,
    },
    BootOptimizeRevert {
        binary: String,
    },
}

impl UndoAction {
    /// Rebuild validated undo argv steps strictly from typed fields.
    pub fn to_steps(&self) -> Option<Vec<Vec<String>>> {
        match self {
            UndoAction::Move { from, to } => {
                if from.is_empty() || to.is_empty() {
                    return None;
                }
                Some(vec![s(&["mv", "-n", "--", from, to])])
            }
            UndoAction::AptVersion { pkg, version } => {
                if !is_valid_pkg_name(pkg) || !is_valid_pkg_version(version) {
                    return None;
                }
                Some(vec![s(&[
                    "pkexec",
                    "apt-get",
                    "install",
                    "--allow-downgrades",
                    "-y",
                    "--",
                    &format!("{pkg}={version}"),
                ])])
            }
            UndoAction::AptRemove { pkg } => {
                if !is_valid_pkg_name(pkg) {
                    return None;
                }
                Some(vec![s(&["pkexec", "apt-get", "remove", "-y", "--", pkg])])
            }
            UndoAction::PathPerms { path, owner, mode } => {
                if path != "/" || !is_valid_owner(owner) || !is_valid_mode(mode) {
                    return None;
                }
                Some(vec![s(&[
                    "pkexec",
                    "bash",
                    "-c",
                    "chown \"$1\" / && chmod \"$2\" /",
                    "_",
                    owner,
                    mode,
                ])])
            }
            UndoAction::DisableUnit { unit, scope } => {
                if !unit.ends_with(".service")
                    || !is_valid_linux_unit(unit)
                    || is_protected_linux_unit(unit)
                {
                    return None;
                }
                if scope == "user" {
                    Some(vec![s(&["systemctl", "--user", "disable", "--now", unit])])
                } else {
                    Some(vec![s(&["pkexec", "systemctl", "disable", "--now", unit])])
                }
            }
            UndoAction::BootOptimizeRevert { binary } => {
                if !matches!(binary.as_str(), "osmund-boot-optimize" | "obuntu-boot-optimize") {
                    return None;
                }
                Some(vec![s(&["pkexec", binary, "revert"])])
            }
        }
    }

    pub fn to_json(&self) -> JsonValue {
        let mut o = JsonObject::new();
        match self {
            UndoAction::Move { from, to } => {
                o.insert("type", JsonValue::from("move"));
                o.insert("from", JsonValue::from(from.as_str()));
                o.insert("to", JsonValue::from(to.as_str()));
            }
            UndoAction::AptVersion { pkg, version } => {
                o.insert("type", JsonValue::from("apt"));
                o.insert("pkg", JsonValue::from(pkg.as_str()));
                o.insert("version", JsonValue::from(version.as_str()));
            }
            UndoAction::AptRemove { pkg } => {
                o.insert("type", JsonValue::from("apt-remove"));
                o.insert("pkg", JsonValue::from(pkg.as_str()));
            }
            UndoAction::PathPerms { path, owner, mode } => {
                o.insert("type", JsonValue::from("path-perms"));
                o.insert("path", JsonValue::from(path.as_str()));
                o.insert("owner", JsonValue::from(owner.as_str()));
                o.insert("mode", JsonValue::from(mode.as_str()));
            }
            UndoAction::DisableUnit { unit, scope } => {
                o.insert("type", JsonValue::from("disable-unit"));
                o.insert("unit", JsonValue::from(unit.as_str()));
                o.insert("scope", JsonValue::from(scope.as_str()));
            }
            UndoAction::BootOptimizeRevert { binary } => {
                o.insert("type", JsonValue::from("boot-optimize-revert"));
                o.insert("binary", JsonValue::from(binary.as_str()));
            }
        }
        JsonValue::Object(o)
    }
}

/// Deterministic repair proposal ready to preview to the user and execute only on approval.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepairPlan {
    pub id: String,
    pub rule: String,
    pub os: OsKind,
    pub title: String,
    pub why: String,
    pub steps: Vec<Vec<String>>,
    pub requires_elevation: bool,
    pub undo: Option<UndoAction>,
    pub risk: RiskLevel,
}

impl RepairPlan {
    /// Human-readable exact commands shown before approval.
    pub fn describe_commands(&self) -> String {
        self.steps
            .iter()
            .map(|step| {
                step.iter()
                    .map(|a| shell_quote(a))
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Deterministic SHA-256 hash of the exact command steps for approval verification.
    pub fn approval_hash(&self) -> String {
        sha256_hex(self.describe_commands().as_bytes())
    }

    pub fn is_reversible(&self) -> bool {
        self.undo.is_some()
    }

    pub fn to_json(&self) -> JsonValue {
        let mut o = JsonObject::new();
        o.insert("id", JsonValue::from(self.id.as_str()));
        o.insert("rule", JsonValue::from(self.rule.as_str()));
        o.insert("os", JsonValue::from(self.os.to_string()));
        o.insert("title", JsonValue::from(self.title.as_str()));
        o.insert("why", JsonValue::from(self.why.as_str()));
        let steps_json: Vec<JsonValue> = self
            .steps
            .iter()
            .map(|st| JsonValue::Array(st.iter().map(|a| JsonValue::from(a.as_str())).collect()))
            .collect();
        o.insert("steps", JsonValue::Array(steps_json));
        o.insert("root", JsonValue::Bool(self.requires_elevation));
        o.insert("reversible", JsonValue::Bool(self.is_reversible()));
        o.insert(
            "undo",
            self.undo
                .as_ref()
                .map(UndoAction::to_json)
                .unwrap_or(JsonValue::Null),
        );
        o.insert("risk", JsonValue::from(self.risk.as_str()));
        o.insert("approval_hash", JsonValue::from(self.approval_hash()));
        JsonValue::Object(o)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SnapshotEntry {
    pub id: i64,
    pub ts: f64,
}

/// Parse `osmund-recovery os-list` / `obuntu-recovery os-list` / `snapper list` table lines.
pub fn parse_snapshots(text: &str) -> Vec<SnapshotEntry> {
    let mut out = Vec::new();
    for line in text.lines() {
        let cols: Vec<&str> = line.split('|').map(str::trim).collect();
        if cols.len() < 4
            || cols[0].is_empty()
            || cols[0] == "0"
            || !cols[0].bytes().all(|b| b.is_ascii_digit())
        {
            continue;
        }
        let Ok(id) = cols[0].parse::<i64>() else {
            continue;
        };
        let date_col = cols[3];
        // Strip trailing timezone token (e.g. " UTC" or " GMT") if present
        let ts = parse_iso_datetime(date_col)
            .or_else(|| {
                date_col
                    .rsplit_once(' ')
                    .and_then(|(head, _tz)| parse_iso_datetime(head))
            })
            .unwrap_or(0.0);
        out.push(SnapshotEntry { id, ts });
    }
    out
}

/// Context passed into deterministic playbook rules.
#[derive(Debug, Clone)]
pub struct PlaybookContext {
    pub os: OsKind,
    pub kind: String,
    pub subject: String,
    pub unit: String,
    pub scope: String,
    pub unit_load_state: String,
    pub unit_result: String,
    pub package: String,
    pub log_text: String,
    pub home_dir: PathBuf,
    pub now_unix: i64,
    pub first_seen_unix: f64,
    pub cache_dir_exists: bool,
    pub dpkg_verify_failed: bool,
    pub cpio_installed: bool,
    pub root_stat_owner_mode: Option<(String, String)>,
    pub stale_runtime_file: Option<String>,
    pub recent_changes: Vec<PackageChange>,
    pub available_apt_policy: String,
    pub snapshots: Vec<SnapshotEntry>,
}

impl Default for PlaybookContext {
    fn default() -> Self {
        Self {
            os: OsKind::Linux,
            kind: "unit".to_string(),
            subject: String::new(),
            unit: String::new(),
            scope: "user".to_string(),
            unit_load_state: "loaded".to_string(),
            unit_result: String::new(),
            package: String::new(),
            log_text: String::new(),
            home_dir: PathBuf::from("/tmp"),
            now_unix: 0,
            first_seen_unix: 0.0,
            cache_dir_exists: false,
            dpkg_verify_failed: false,
            cpio_installed: true,
            root_stat_owner_mode: Some(("0:0".to_string(), "0755".to_string())),
            stale_runtime_file: None,
            recent_changes: Vec::new(),
            available_apt_policy: String::new(),
            snapshots: Vec::new(),
        }
    }
}

/// Result of executing an approved [`RepairPlan`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecutionResult {
    pub plan_id: String,
    pub ok: bool,
    pub exit_code: i32,
    pub redacted_output: String,
}

// --------------------------------------------------------------------------- Validation & denylists

pub fn is_valid_linux_unit(unit: &str) -> bool {
    !unit.is_empty()
        && unit.len() <= 120
        && unit.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'@' | b'_' | b'.' | b':' | b'-')
        })
}

pub fn is_valid_windows_service(service: &str) -> bool {
    !service.is_empty()
        && service.len() <= 120
        && service.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-' | b' ')
        })
        && !service.contains("..")
}

pub fn is_valid_pkg_name(pkg: &str) -> bool {
    let b = pkg.as_bytes();
    !b.is_empty()
        && b.len() <= 81
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b.iter()
            .all(|&c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'.' | b'+' | b'-'))
}

pub fn is_valid_pkg_version(ver: &str) -> bool {
    !ver.is_empty()
        && ver.len() <= 80
        && ver.bytes().all(|c| {
            c.is_ascii_alphanumeric() || matches!(c, b'.' | b'+' | b':' | b'~' | b'-')
        })
}

pub fn is_valid_owner(owner: &str) -> bool {
    let Some((u, g)) = owner.split_once(':') else {
        return false;
    };
    !u.is_empty()
        && u.len() <= 10
        && u.bytes().all(|b| b.is_ascii_digit())
        && !g.is_empty()
        && g.len() <= 10
        && g.bytes().all(|b| b.is_ascii_digit())
}

pub fn is_valid_mode(mode: &str) -> bool {
    (3..=4).contains(&mode.len()) && mode.bytes().all(|b| matches!(b, b'0'..=b'7'))
}

/// Protected Linux systemd units that must NEVER be offered as a one-click restart.
pub fn is_protected_linux_unit(unit: &str) -> bool {
    const PREFIXES: &[&str] = &[
        "systemd-cryptsetup",
        "systemd-fsck",
        "systemd-remount-fs",
        "systemd-logind",
        "systemd-udevd",
        "systemd-journald",
        "systemd-userdbd",
        "systemd-homed",
        "dbus",
        "display-manager",
        "gdm",
        "sddm",
        "lightdm",
        "getty@",
        "serial-getty@",
        "user@",
        "user-runtime-dir@",
        "polkit",
        "init",
        "multipathd",
        "lvm2",
        "cryptdisks",
        "local-fs",
        "zfs",
        "osmund-doctor",
        "obuntu-doctor",
    ];
    let u = unit.trim().to_ascii_lowercase();
    PREFIXES.iter().any(|p| u.starts_with(p))
}

/// Protected Windows core services that must NEVER be offered as a one-click restart.
pub fn is_protected_windows_service(service: &str) -> bool {
    const PROTECTED: &[&str] = &[
        "lsass",
        "csrss",
        "wininit",
        "winlogon",
        "services",
        "smss",
        "rpcss",
        "dcomlaunch",
        "eventlog",
        "bfe",
        "mpssvc",
        "windefend",
        "cryptsvc",
        "samss",
        "lsm",
        "plugplay",
        "osmund-doctor",
    ];
    let s = service.trim().to_ascii_lowercase();
    PROTECTED.contains(&s.as_str())
}

// --------------------------------------------------------------------------- Playbook proposals

/// Propose deterministic, safe repair playbooks for `ctx` (deduplicated by plan ID).
pub fn propose_playbooks(ctx: &PlaybookContext) -> Vec<RepairPlan> {
    let mut plans = Vec::new();
    match ctx.os {
        OsKind::Linux => {
            if let Some(p) = rule_linux_restart_component(ctx) {
                plans.push(p);
            }
            if let Some(p) = rule_linux_dracut_missing_cpio(ctx) {
                plans.push(p);
            }
            if let Some(p) = rule_linux_finalrd_root_perms(ctx) {
                plans.push(p);
            }
            if let Some(p) = rule_linux_restart_unit(ctx) {
                plans.push(p);
            }
            if let Some(p) = rule_linux_clear_cache(ctx) {
                plans.push(p);
            }
            if let Some(p) = rule_linux_reinstall_package(ctx) {
                plans.push(p);
            }
            if let Some(p) = rule_linux_boot_optimize(ctx) {
                plans.push(p);
            }
            if let Some(p) = rule_linux_lid_reset(ctx) {
                plans.push(p);
            }
            if let Some(p) = rule_linux_storage_cleanup(ctx) {
                plans.push(p);
            }
            if let Some(p) = rule_linux_enable_fstrim(ctx) {
                plans.push(p);
            }
            plans.extend(rule_linux_rollback_update(ctx));
        }
        OsKind::Windows => {
            if let Some(p) = rule_windows_restart_shell(ctx) {
                plans.push(p);
            }
            if let Some(p) = rule_windows_restart_service(ctx) {
                plans.push(p);
            }
            if let Some(p) = rule_windows_clear_cache(ctx) {
                plans.push(p);
            }
            if let Some(p) = rule_windows_reregister_mcp(ctx) {
                plans.push(p);
            }
            if let Some(p) = rule_windows_boot_optimize(ctx) {
                plans.push(p);
            }
        }
        OsKind::Headless => {
            if let Some(p) = rule_headless_restart_daemon(ctx) {
                plans.push(p);
            }
            if let Some(p) = rule_headless_reset_stale_file(ctx) {
                plans.push(p);
            }
        }
    }

    let mut seen = Vec::new();
    plans.retain(|p| {
        if seen.contains(&p.id) {
            false
        } else {
            seen.push(p.id.clone());
            true
        }
    });
    plans
}

/// Non-destructive plain-text advice for conditions that should not run automated commands
/// (full disk, out-of-memory).
pub fn diagnose_advice(log_text: &str) -> Vec<String> {
    let low = log_text.to_ascii_lowercase();
    let mut out = Vec::new();
    if low.contains("no space left on device") || low.contains("disk quota exceeded") {
        out.push(
            "The disk looks full. Free disk space (check Storage or prune container/log caches), then retry."
                .to_string(),
        );
    }
    if low.contains("out of memory")
        || low.contains("oom-kill")
        || low.contains("cannot allocate memory")
        || low.contains("std::bad_alloc")
    {
        out.push(
            "The process ran out of memory. Close heavy workloads or check memory limits before restarting."
                .to_string(),
        );
    }
    if low.contains("shallow s2idle") || low.contains("sleep battery drain") || low.contains("usb attached:") {
        out.push(
            "Unplug external USB docks/dongles before closing the lid and run `osmund-sleep status` to verify deep S0ix/S3 residency."
                .to_string(),
        );
    }
    if low.contains("psi full avg60")
        || low.contains("disk i/o stall")
        || low.contains("qlc slc cache")
        || low.contains("nvme scheduler is 'none'")
    {
        out.push(
            "Sustained SSD I/O pressure detected: run `osmund-doctor cleanup --dry-run` to reclaim stale temp/cache space below 75% QLC threshold, prefer `mq-deadline` on NVMe, and verify `fstrim.timer` is active."
                .to_string(),
        );
    }
    out
}

/// Execute a [`RepairPlan`] only when explicitly approved AND `expected_hash` matches the
/// freshly-computed [`RepairPlan::approval_hash`].
pub fn execute_plan<F>(
    plan: &RepairPlan,
    approved: bool,
    expected_hash: &str,
    mut runner: F,
) -> Result<ExecutionResult, String>
where
    F: FnMut(&[String]) -> (i32, String),
{
    if !approved {
        return Err("repair plan refused: explicit user approval is required".to_string());
    }
    let actual_hash = plan.approval_hash();
    if actual_hash != expected_hash {
        return Err(format!(
            "repair plan refused: approval hash mismatch (expected {expected_hash}, got {actual_hash})"
        ));
    }
    let mut outputs = Vec::new();
    let mut exit_code = 0;
    for step in &plan.steps {
        let (code, text) = runner(step);
        exit_code = code;
        outputs.push(text);
        if code != 0 {
            break;
        }
    }
    let combined = outputs.join("\n");
    Ok(ExecutionResult {
        plan_id: plan.id.clone(),
        ok: exit_code == 0,
        exit_code,
        redacted_output: tail_chars(&redact_text(&combined), 1500),
    })
}

/// Verify whether a restarted unit/service is now active.
pub fn verify_plan<F>(plan: &RepairPlan, ctx: &PlaybookContext, mut runner: F) -> Option<bool>
where
    F: FnMut(&[&str]) -> String,
{
    match plan.rule.as_str() {
        "restart-unit" | "headless-restart-daemon"
            if !ctx.unit.is_empty() && is_valid_linux_unit(&ctx.unit) =>
        {
            let mut argv = vec!["systemctl"];
            if ctx.scope == "user" {
                argv.push("--user");
            }
            argv.extend(["is-active", ctx.unit.as_str()]);
            Some(runner(&argv).trim() == "active")
        }
        "win-restart-service"
            if !ctx.unit.is_empty() && is_valid_windows_service(&ctx.unit) =>
        {
            let out = runner(&["sc.exe", "query", ctx.unit.as_str()]);
            Some(out.to_ascii_uppercase().contains("RUNNING"))
        }
        _ => None,
    }
}

// --------------------------------------------------------------------------- Linux rules

fn rule_linux_restart_component(ctx: &PlaybookContext) -> Option<RepairPlan> {
    if ctx.kind != "crash" && ctx.kind != "unit" {
        return None;
    }
    let key = ctx
        .subject
        .strip_suffix(".service")
        .unwrap_or(&ctx.subject)
        .to_ascii_lowercase();
    let target = match key.as_str() {
        "osmund-shell" | "quickshell" | "qs" => "bar",
        "pipewire" | "wireplumber" | "pipewire-pulse" => "audio",
        "networkmanager" => "wifi",
        "bluetoothd" | "bluetooth" => "bluetooth",
        _ => return None,
    };
    Some(RepairPlan {
        id: "restart-component".to_string(),
        rule: "restart-component".to_string(),
        os: OsKind::Linux,
        title: format!("Restart {target} desktop component"),
        why: format!(
            "{} stopped; OSmund can cleanly restart that desktop subsystem.",
            ctx.subject
        ),
        steps: vec![s(&["osmund-restart", target])],
        requires_elevation: matches!(target, "wifi" | "bluetooth"),
        undo: None,
        risk: RiskLevel::None,
    })
}

fn rule_linux_restart_unit(ctx: &PlaybookContext) -> Option<RepairPlan> {
    if ctx.kind != "unit" && ctx.kind != "crash" {
        return None;
    }
    let unit = ctx.unit.as_str();
    if !unit.ends_with(".service")
        || !is_valid_linux_unit(unit)
        || matches!(ctx.unit_load_state.as_str(), "masked" | "not-found")
        || is_protected_linux_unit(unit)
    {
        return None;
    }
    let hit_limit =
        ctx.unit_result == "start-limit-hit" || ctx.log_text.contains("start-limit-hit");
    let name = friendly_name(unit);
    if ctx.scope == "user" {
        let mut steps = Vec::new();
        if hit_limit {
            steps.push(s(&["systemctl", "--user", "reset-failed", unit]));
        }
        steps.push(s(&["systemctl", "--user", "restart", unit]));
        return Some(RepairPlan {
            id: "restart-unit".to_string(),
            rule: "restart-unit".to_string(),
            os: OsKind::Linux,
            title: format!("Restart {name}"),
            why: "The user service stopped; restarting it clears transient failures.".to_string(),
            steps,
            requires_elevation: false,
            undo: None,
            risk: RiskLevel::None,
        });
    }
    let steps = if hit_limit {
        vec![s(&[
            "pkexec",
            "bash",
            "-c",
            "systemctl reset-failed \"$1\"; systemctl restart \"$1\"",
            "_",
            unit,
        ])]
    } else {
        vec![s(&["pkexec", "systemctl", "restart", unit])]
    };
    Some(RepairPlan {
        id: "restart-unit".to_string(),
        rule: "restart-unit".to_string(),
        os: OsKind::Linux,
        title: format!("Restart {name}"),
        why: "The system service stopped; restarting it clears transient failures. Requires admin approval."
            .to_string(),
        steps,
        requires_elevation: true,
        undo: None,
        risk: RiskLevel::None,
    })
}

fn rule_linux_clear_cache(ctx: &PlaybookContext) -> Option<RepairPlan> {
    if !looks_like_corrupt_cache(&ctx.log_text) || !ctx.cache_dir_exists {
        return None;
    }
    let app = ctx
        .subject
        .strip_suffix(".service")
        .unwrap_or(&ctx.subject);
    if !is_safe_cache_name(app) {
        return None;
    }
    let cache = ctx.home_dir.join(".cache");
    let src = cache.join(app).to_string_lossy().into_owned();
    let dst = cache
        .join(format!("{app}.osmund-doctor-{}", ctx.now_unix))
        .to_string_lossy()
        .into_owned();
    Some(RepairPlan {
        id: "clear-cache".to_string(),
        rule: "clear-cache".to_string(),
        os: OsKind::Linux,
        title: format!("Set aside the cache of {app}"),
        why: format!(
            "Logs indicate corrupt cache/database data. Moves ~/.cache/{app} aside without deleting it."
        ),
        steps: vec![s(&["mv", "--", &src, &dst])],
        requires_elevation: false,
        undo: Some(UndoAction::Move { from: dst, to: src }),
        risk: RiskLevel::None,
    })
}

fn rule_linux_reinstall_package(ctx: &PlaybookContext) -> Option<RepairPlan> {
    if !is_valid_pkg_name(&ctx.package)
        || !matches!(ctx.kind.as_str(), "crash" | "unit" | "error" | "task")
    {
        return None;
    }
    let missing_lib = looks_like_missing_library(&ctx.log_text);
    if !ctx.dpkg_verify_failed && !missing_lib {
        return None;
    }
    let reason = if ctx.dpkg_verify_failed {
        "Package verification detected missing or altered files"
    } else {
        "Logs report a missing shared library or packaged file"
    };
    Some(RepairPlan {
        id: "reinstall-package".to_string(),
        rule: "reinstall-package".to_string(),
        os: OsKind::Linux,
        title: format!("Reinstall {}", ctx.package),
        why: format!("{reason}; reinstalling restores packaged files."),
        steps: vec![s(&[
            "pkexec",
            "apt-get",
            "install",
            "--reinstall",
            "-y",
            "--",
            &ctx.package,
        ])],
        requires_elevation: true,
        undo: None,
        risk: RiskLevel::Low,
    })
}

fn rule_linux_dracut_missing_cpio(ctx: &PlaybookContext) -> Option<RepairPlan> {
    if ctx.unit != "dracut-shutdown.service" && ctx.subject != "dracut-shutdown.service" {
        return None;
    }
    if ctx.cpio_installed
        || !ctx
            .log_text
            .contains("unpacking of /boot/initrd.img")
        || !ctx.log_text.contains("to /run/initramfs failed")
    {
        return None;
    }
    Some(RepairPlan {
        id: "dracut-missing-cpio".to_string(),
        rule: "dracut-missing-cpio".to_string(),
        os: OsKind::Linux,
        title: "Install cpio for dracut-shutdown".to_string(),
        why: "dracut-shutdown.service failed because /usr/bin/cpio is missing on Ubuntu 26.04 (3cpio does not provide it)."
            .to_string(),
        steps: vec![s(&["pkexec", "apt-get", "install", "-y", "--", "cpio"])],
        requires_elevation: true,
        undo: Some(UndoAction::AptRemove {
            pkg: "cpio".to_string(),
        }),
        risk: RiskLevel::Low,
    })
}

fn rule_linux_finalrd_root_perms(ctx: &PlaybookContext) -> Option<RepairPlan> {
    if ctx.unit != "finalrd.service" && ctx.subject != "finalrd.service" {
        return None;
    }
    if !ctx
        .log_text
        .to_ascii_lowercase()
        .contains("detected unsafe path transition /")
    {
        return None;
    }
    let undo = match &ctx.root_stat_owner_mode {
        Some((owner, mode)) if owner == "0:0" && (mode == "0755" || mode == "755") => return None,
        Some((owner, mode)) if is_valid_owner(owner) && is_valid_mode(mode) => {
            let norm_mode = if mode.len() == 3 {
                format!("0{mode}")
            } else {
                mode.clone()
            };
            Some(UndoAction::PathPerms {
                path: "/".to_string(),
                owner: owner.clone(),
                mode: norm_mode,
            })
        }
        _ => None,
    };
    Some(RepairPlan {
        id: "finalrd-root-perms".to_string(),
        rule: "finalrd-root-perms".to_string(),
        os: OsKind::Linux,
        title: "Restore root directory (/) ownership and mode".to_string(),
        why: "finalrd.service failed because / has drifted from root:root 0755.".to_string(),
        steps: vec![s(&[
            "pkexec",
            "bash",
            "-c",
            "chown root:root / && chmod 0755 /",
        ])],
        requires_elevation: true,
        undo,
        risk: RiskLevel::Low,
    })
}

fn rule_linux_rollback_update(ctx: &PlaybookContext) -> Vec<RepairPlan> {
    if ctx.first_seen_unix <= 0.0 || ctx.recent_changes.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for ch in &ctx.recent_changes {
        let delta = ctx.first_seen_unix - ch.ts;
        if !(0.0..=2.0 * 86_400.0).contains(&delta) {
            continue;
        }
        let date_short: String = ch.date.chars().take(10).collect();
        for u in &ch.upgraded {
            if !ctx.package.is_empty()
                && u.pkg == ctx.package
                && is_valid_pkg_name(&u.pkg)
                && is_valid_pkg_version(&u.old)
                && is_valid_pkg_version(&u.new)
                && ctx.available_apt_policy.contains(&u.old)
            {
                out.push(RepairPlan {
                    id: format!("rollback-package-{}", u.pkg),
                    rule: "rollback-package".to_string(),
                    os: OsKind::Linux,
                    title: format!("Go back to {} {}", u.pkg, u.old),
                    why: format!(
                        "Started after {} was updated on {date_short} ({} -> {}). Downgrades to {}; undo reinstalls {}.",
                        u.pkg, u.old, u.new, u.old, u.new
                    ),
                    steps: vec![s(&[
                        "pkexec",
                        "apt-get",
                        "install",
                        "--allow-downgrades",
                        "-y",
                        "--",
                        &format!("{}={}", u.pkg, u.old),
                    ])],
                    requires_elevation: true,
                    undo: Some(UndoAction::AptVersion {
                        pkg: u.pkg.clone(),
                        version: u.new.clone(),
                    }),
                    risk: RiskLevel::Low,
                });
            }
        }
        if !ch.upgraded.is_empty() {
            if let Some(best) = ctx
                .snapshots
                .iter()
                .filter(|sn| sn.ts > 0.0 && sn.ts < ch.ts)
                .max_by(|a, b| a.ts.partial_cmp(&b.ts).unwrap_or(std::cmp::Ordering::Equal))
            {
                out.push(RepairPlan {
                    id: "rollback-snapshot".to_string(),
                    rule: "rollback-snapshot".to_string(),
                    os: OsKind::Linux,
                    title: format!("Roll the whole system back to snapshot {}", best.id),
                    why: format!(
                        "System snapshot {} predates the update on {date_short}. A restart is required; use only if the issue is serious.",
                        best.id
                    ),
                    steps: vec![s(&[
                        "pkexec",
                        "osmund-recovery",
                        "os-rollback",
                        &best.id.to_string(),
                    ])],
                    requires_elevation: true,
                    undo: None,
                    risk: RiskLevel::Medium,
                });
            }
        }
        break;
    }
    out
}

fn rule_linux_boot_optimize(ctx: &PlaybookContext) -> Option<RepairPlan> {
    if !matches!(
        ctx.subject.as_str(),
        "linux-boot-optimize" | "linux-boot-time" | "osmund-boot-optimize" | "obuntu-boot-optimize"
    ) {
        return None;
    }
    Some(RepairPlan {
        id: "linux-boot-optimize".to_string(),
        rule: "linux-boot-optimize".to_string(),
        os: OsKind::Linux,
        title: "Apply OSmund Linux boot speed optimizations".to_string(),
        why: "Applies host-only dracut initramfs and on-demand /boot automount while preserving CE+ kernel hardening (reversible via revert)."
            .to_string(),
        steps: vec![s(&["pkexec", "osmund-boot-optimize", "apply"])],
        requires_elevation: true,
        undo: Some(UndoAction::BootOptimizeRevert {
            binary: "osmund-boot-optimize".to_string(),
        }),
        risk: RiskLevel::Low,
    })
}

fn rule_linux_lid_reset(ctx: &PlaybookContext) -> Option<RepairPlan> {
    if !matches!(ctx.subject.as_str(), "osmund-lid" | "obuntu-lid" | "linux-lidwait-lock") {
        return None;
    }
    let lock = ctx.stale_runtime_file.as_deref()?;
    if lock.trim().is_empty() {
        return None;
    }
    let backup = format!("{lock}.osmund-doctor-{}", ctx.now_unix);
    Some(RepairPlan {
        id: "linux-lid-reset".to_string(),
        rule: "linux-lid-reset".to_string(),
        os: OsKind::Linux,
        title: "Clear stale lid-suspend wait state".to_string(),
        why: "Moves the stale lidwait lock file aside reversibly so laptop lid suspend works normally again."
            .to_string(),
        steps: vec![s(&["mv", "--", lock, &backup])],
        requires_elevation: false,
        undo: Some(UndoAction::Move {
            from: backup,
            to: lock.to_string(),
        }),
        risk: RiskLevel::None,
    })
}

fn rule_linux_storage_cleanup(ctx: &PlaybookContext) -> Option<RepairPlan> {
    if !matches!(
        ctx.subject.as_str(),
        "linux-io-stall"
            | "linux-storage-cleanup"
            | "linux-storage-qlc-threshold"
            | "linux-journal-oversized"
    ) {
        return None;
    }
    Some(RepairPlan {
        id: "linux-storage-cleanup".to_string(),
        rule: "linux-storage-cleanup".to_string(),
        os: OsKind::Linux,
        title: "Clean stale OSmund temp directories and reclaim SSD space".to_string(),
        why: "Removes expired, unheld /tmp/osmund-* and /tmp/obuntu-* build temp dirs (never touching active workspaces or open files) and surfaces stale caches to relieve QLC NVMe writeback stalls."
            .to_string(),
        steps: vec![s(&["osmund-doctor", "cleanup", "--yes"])],
        requires_elevation: false,
        undo: None,
        risk: RiskLevel::None,
    })
}

fn rule_linux_enable_fstrim(ctx: &PlaybookContext) -> Option<RepairPlan> {
    if ctx.subject != "fstrim.timer" && ctx.unit != "fstrim.timer" {
        return None;
    }
    Some(RepairPlan {
        id: "linux-enable-fstrim".to_string(),
        rule: "linux-enable-fstrim".to_string(),
        os: OsKind::Linux,
        title: "Enable weekly SSD TRIM (fstrim.timer)".to_string(),
        why: "Periodic TRIM keeps QLC/TLC NVMe SLC write caches healthy and prevents sustained writeback stalls (reversible by disabling fstrim.timer)."
            .to_string(),
        steps: vec![s(&["pkexec", "systemctl", "enable", "--now", "fstrim.timer"])],
        requires_elevation: true,
        undo: Some(UndoAction::DisableUnit {
            unit: "fstrim.timer".to_string(),
            scope: "system".to_string(),
        }),
        risk: RiskLevel::None,
    })
}

fn rule_windows_boot_optimize(ctx: &PlaybookContext) -> Option<RepairPlan> {
    if !matches!(ctx.subject.as_str(), "windows-boot-optimize" | "osmund-win-boot") {
        return None;
    }
    Some(RepairPlan {
        id: "win-boot-optimize".to_string(),
        rule: "win-boot-optimize".to_string(),
        os: OsKind::Windows,
        title: "Apply OSmund Windows fast-boot optimization".to_string(),
        why: "Trims non-essential autologgers and startup overhead while keeping all CE+ security services intact."
            .to_string(),
        steps: vec![s(&["osmund.exe", "boot", "optimize"])],
        requires_elevation: true,
        undo: None,
        risk: RiskLevel::Low,
    })
}

// --------------------------------------------------------------------------- Windows rules

fn rule_windows_restart_shell(ctx: &PlaybookContext) -> Option<RepairPlan> {
    let subj = ctx.subject.to_ascii_lowercase();
    if !matches!(
        subj.as_str(),
        "osmund-shell.exe"
            | "osmund-shell"
            | "osmund-win.exe"
            | "obuntu-win.exe"
            | "quickshell.exe"
            | "osmund-win"
            | "quickshell"
    ) {
        return None;
    }
    Some(RepairPlan {
        id: "win-restart-shell".to_string(),
        rule: "win-restart-shell".to_string(),
        os: OsKind::Windows,
        title: "Restart OSmund Windows shell".to_string(),
        why: "The OSmund desktop shell stopped unexpectedly; restarting restores the bar and window manager."
            .to_string(),
        steps: vec![s(&["osmund.exe", "shell", "restart"])],
        requires_elevation: false,
        undo: None,
        risk: RiskLevel::None,
    })
}

fn rule_windows_restart_service(ctx: &PlaybookContext) -> Option<RepairPlan> {
    if ctx.kind != "unit" || ctx.unit.is_empty() {
        return None;
    }
    if !is_valid_windows_service(&ctx.unit) || is_protected_windows_service(&ctx.unit) {
        return None;
    }
    Some(RepairPlan {
        id: "win-restart-service".to_string(),
        rule: "win-restart-service".to_string(),
        os: OsKind::Windows,
        title: format!("Restart Windows service {}", ctx.unit),
        why: "The Windows service stopped unexpectedly; starting it again clears transient failures."
            .to_string(),
        steps: vec![s(&["sc.exe", "start", &ctx.unit])],
        requires_elevation: true,
        undo: None,
        risk: RiskLevel::Low,
    })
}

fn rule_windows_clear_cache(ctx: &PlaybookContext) -> Option<RepairPlan> {
    if !looks_like_corrupt_cache(&ctx.log_text) || !ctx.cache_dir_exists {
        return None;
    }
    let app = ctx
        .subject
        .strip_suffix(".exe")
        .unwrap_or(&ctx.subject);
    if !is_safe_cache_name(app) {
        return None;
    }
    let src = ctx
        .home_dir
        .join("AppData")
        .join("Local")
        .join(app)
        .join("Cache")
        .to_string_lossy()
        .into_owned();
    let dst = ctx
        .home_dir
        .join("AppData")
        .join("Local")
        .join(app)
        .join(format!("Cache.osmund-doctor-{}", ctx.now_unix))
        .to_string_lossy()
        .into_owned();
    Some(RepairPlan {
        id: "win-clear-cache".to_string(),
        rule: "win-clear-cache".to_string(),
        os: OsKind::Windows,
        title: format!("Set aside cache for {app}"),
        why: "Event logs indicate corrupt local cache data; moves Cache aside reversibly."
            .to_string(),
        steps: vec![s(&[
            "powershell.exe",
            "-NoProfile",
            "-Command",
            "Move-Item -LiteralPath $args[0] -Destination $args[1]",
            &src,
            &dst,
        ])],
        requires_elevation: false,
        undo: Some(UndoAction::Move { from: dst, to: src }),
        risk: RiskLevel::None,
    })
}

fn rule_windows_reregister_mcp(ctx: &PlaybookContext) -> Option<RepairPlan> {
    let low_sub = ctx.subject.to_ascii_lowercase();
    let low_log = ctx.log_text.to_ascii_lowercase();
    if low_sub.contains("osmund-mcp")
        || low_log.contains("mcp endpoint")
        || low_log.contains("named pipe")
    {
        return Some(RepairPlan {
            id: "win-reregister-mcp".to_string(),
            rule: "win-reregister-mcp".to_string(),
            os: OsKind::Windows,
            title: "Re-register OSmund MCP servers".to_string(),
            why: "Re-registers local & computer MCP endpoints cleanly without changing user data."
                .to_string(),
            steps: vec![s(&["osmund.exe", "mcp", "register"])],
            requires_elevation: false,
            undo: None,
            risk: RiskLevel::None,
        });
    }
    None
}

// --------------------------------------------------------------------------- Headless rules

fn rule_headless_restart_daemon(ctx: &PlaybookContext) -> Option<RepairPlan> {
    if ctx.unit.is_empty()
        || !is_valid_linux_unit(&ctx.unit)
        || is_protected_linux_unit(&ctx.unit)
    {
        return None;
    }
    if ctx.kind != "unit" && ctx.kind != "health" {
        return None;
    }
    let mut steps = Vec::new();
    if ctx.scope == "user" {
        steps.push(s(&["systemctl", "--user", "restart", &ctx.unit]));
    } else {
        steps.push(s(&["systemctl", "restart", &ctx.unit]));
    }
    Some(RepairPlan {
        id: "headless-restart-daemon".to_string(),
        rule: "headless-restart-daemon".to_string(),
        os: OsKind::Headless,
        title: format!("Restart headless daemon {}", friendly_name(&ctx.unit)),
        why: "Restarts the unresponsive or stopped headless daemon.".to_string(),
        steps,
        requires_elevation: ctx.scope != "user",
        undo: None,
        risk: RiskLevel::None,
    })
}

fn rule_headless_reset_stale_file(ctx: &PlaybookContext) -> Option<RepairPlan> {
    let stale = ctx.stale_runtime_file.as_deref()?;
    if stale.trim().is_empty() {
        return None;
    }
    let backup = format!("{stale}.osmund-doctor-{}", ctx.now_unix);
    Some(RepairPlan {
        id: "headless-reset-stale-state".to_string(),
        rule: "headless-reset-stale-state".to_string(),
        os: OsKind::Headless,
        title: format!("Move aside stale runtime file {}", crate::probes::basename(stale)),
        why: "Moves the stale lock or HUD state file aside reversibly so the daemon can recover."
            .to_string(),
        steps: vec![s(&["mv", "--", stale, &backup])],
        requires_elevation: false,
        undo: Some(UndoAction::Move {
            from: backup,
            to: stale.to_string(),
        }),
        risk: RiskLevel::None,
    })
}

// --------------------------------------------------------------------------- DoctorFixer adapter

/// Adapter exposing deterministic playbooks through the core [`DoctorFixer`] trait
/// for `DoctorEngine::repair_all`.
pub struct PlaybookFixer {
    plans: Vec<RepairPlan>,
    approved_hashes: Vec<(String, String)>,
    dry_run: bool,
}

impl PlaybookFixer {
    /// Create a fixer for a set of pre-approved `(finding_code, RepairPlan)` pairs.
    /// In dry-run mode (default for safe unit tests and preview), returns the exact
    /// command preview without spawning host processes.
    pub fn new(plans: Vec<(String, RepairPlan)>, dry_run: bool) -> Self {
        let mut list = Vec::new();
        let mut hashes = Vec::new();
        for (code, plan) in plans {
            hashes.push((code, plan.approval_hash()));
            list.push(plan);
        }
        Self {
            plans: list,
            approved_hashes: hashes,
            dry_run,
        }
    }

    fn plan_for(&self, code: &str) -> Option<(&RepairPlan, &str)> {
        self.approved_hashes
            .iter()
            .zip(self.plans.iter())
            .find(|((c, _), _)| c == code)
            .map(|((_, h), p)| (p, h.as_str()))
    }
}

impl DoctorFixer for PlaybookFixer {
    fn can_fix(&self, code: &str) -> bool {
        self.plan_for(code).is_some()
    }

    fn fix(&self, code: &str) -> RepairOutcome {
        let Some((plan, hash)) = self.plan_for(code) else {
            return RepairOutcome {
                code: code.to_string(),
                fixed: false,
                detail: "no matching approved playbook".to_string(),
            };
        };
        if self.dry_run {
            return RepairOutcome {
                code: code.to_string(),
                fixed: true,
                detail: format!("dry-run [{}]: {}", plan.id, plan.describe_commands()),
            };
        }
        match execute_plan(plan, true, hash, exec_system_step) {
            Ok(res) => RepairOutcome {
                code: code.to_string(),
                fixed: res.ok,
                detail: if res.redacted_output.is_empty() {
                    format!("executed {} (exit {})", plan.id, res.exit_code)
                } else {
                    res.redacted_output
                },
            },
            Err(e) => RepairOutcome {
                code: code.to_string(),
                fixed: false,
                detail: e,
            },
        }
    }
}

fn exec_system_step(argv: &[String]) -> (i32, String) {
    let Some((prog, args)) = argv.split_first() else {
        return (126, "empty command step".to_string());
    };
    match std::process::Command::new(prog).args(args).output() {
        Ok(out) => {
            let code = out.status.code().unwrap_or(1);
            let mut combined = String::from_utf8_lossy(&out.stdout).into_owned();
            combined.push_str(&String::from_utf8_lossy(&out.stderr));
            (code, combined)
        }
        Err(e) => (127, format!("{prog}: {e}")),
    }
}

// --------------------------------------------------------------------------- Helpers

fn s(v: &[&str]) -> Vec<String> {
    v.iter().map(|x| (*x).to_string()).collect()
}

fn looks_like_corrupt_cache(log: &str) -> bool {
    let low = log.to_ascii_lowercase();
    low.contains("database disk image is malformed")
        || low.contains("corrupt cache")
        || low.contains("damaged cache")
        || low.contains("cache is corrupt")
        || low.contains("cache is damaged")
        || low.contains("database is corrupt")
        || low.contains("shader cache invalid")
        || low.contains("checksum mismatch")
}

fn looks_like_missing_library(log: &str) -> bool {
    let low = log.to_ascii_lowercase();
    low.contains("cannot open shared object file")
        || low.contains("symbol lookup error")
        || low.contains("undefined symbol")
        || low.contains("error while loading shared libraries")
        || low.contains("no such file or directory: '/usr/")
}

fn is_safe_cache_name(name: &str) -> bool {
    (2..=60).contains(&name.len())
        && !name.contains("..")
        && name.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'+' | b'-')
        })
}

pub fn shell_quote(arg: &str) -> String {
    if !arg.is_empty()
        && arg.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(b, b'_' | b'@' | b'%' | b'+' | b'=' | b':' | b',' | b'.' | b'/' | b'~' | b'-')
        })
    {
        arg.to_string()
    } else {
        format!("'{}'", arg.replace('\'', "'\\''"))
    }
}
