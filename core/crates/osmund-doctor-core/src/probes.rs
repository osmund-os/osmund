//! Cross-OS diagnostic probes for Linux (systemd/journald/coredump), Windows (Event Log),
//! and Headless (daemon health, RAM budget, OOM/disk, sandbox).
//!
//! Every probe implements [`DoctorProbe`] so it plugs directly into [`crate::DoctorEngine`], and also
//! emits structured, PII-redacted [`ProblemEvent`]s with `obuntu-doctor`-compatible fingerprints.

use std::collections::{HashMap, HashSet};

use osmund_core::OsKind;

use crate::json::{parse_json, JsonObject, JsonValue};
use crate::redact::{cap_lines, take_chars, Redactor};
use crate::store::fingerprint;
use crate::{DoctorFinding, DoctorProbe, Severity};

pub const MSG_COREDUMP: &str = "fc2e22bc6ee647b6b90729ab34a250b1";
pub const MSG_UNIT_FAILURE: &str = "d9b373ed55a64feb8242e02dbe79a49c";
pub const IGNORED_SIGNALS: &[&str] = &["SIGQUIT", "SIGTERM", "SIGINT", "SIGHUP"];
pub const FOLD_SECONDS: f64 = 120.0;
pub const HEADLESS_IDLE_RAM_BUDGET_MB: u64 = 400;

/// Origin classification for a crash or failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OriginInfo {
    /// `"osmund"`, `"obuntu"`, or `"third-party"`.
    pub origin: String,
    pub component: String,
    pub path: String,
    pub package: String,
}

impl OriginInfo {
    pub fn to_json(&self) -> JsonValue {
        let mut o = JsonObject::new();
        o.insert("origin", JsonValue::Str(self.origin.clone()));
        o.insert("component", JsonValue::Str(self.component.clone()));
        o.insert("path", JsonValue::Str(self.path.clone()));
        o.insert("package", JsonValue::Str(self.package.clone()));
        JsonValue::Object(o)
    }
}

/// Structured, PII-redacted diagnostic event emitted by any OS probe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProblemEvent {
    pub fp: String,
    pub os: OsKind,
    pub kind: String,
    pub subject: String,
    pub unit: String,
    pub title: String,
    pub origin: OriginInfo,
    pub source: String,
    pub evidence: Vec<(String, String)>,
    pub severity: Severity,
    pub finding_code: String,
    pub auto_fixable: bool,
    pub quiet: bool,
    pub no_hooks: bool,
}

impl ProblemEvent {
    pub fn to_finding(&self) -> DoctorFinding {
        DoctorFinding {
            code: self.finding_code.clone(),
            severity: self.severity,
            summary: self.title.clone(),
            auto_fixable: self.auto_fixable,
        }
    }

    /// Convert to a `ProblemStore::record`-compatible JSON object.
    pub fn to_store_event(&self) -> JsonObject {
        let mut obj = JsonObject::new();
        obj.insert("fp", JsonValue::Str(self.fp.clone()));
        obj.insert("os", JsonValue::Str(self.os.to_string()));
        obj.insert("kind", JsonValue::Str(self.kind.clone()));
        obj.insert("subject", JsonValue::Str(self.subject.clone()));
        obj.insert("unit", JsonValue::Str(self.unit.clone()));
        obj.insert("title", JsonValue::Str(self.title.clone()));
        obj.insert("origin", self.origin.to_json());
        obj.insert("source", JsonValue::Str(self.source.clone()));
        let mut ev = JsonObject::new();
        for (k, v) in &self.evidence {
            if !v.is_empty() {
                ev.insert(k.clone(), JsonValue::Str(v.clone()));
            }
        }
        obj.insert("evidence", JsonValue::Object(ev));
        obj.insert("quiet", JsonValue::Bool(self.quiet));
        obj.insert("no_hooks", JsonValue::Bool(self.no_hooks));
        obj
    }
}

// --------------------------------------------------------------------------- Classification helpers

const FIRST_PARTY_LINUX_OSMUND_PREFIXES: &[&str] = &[
    "/usr/local/bin/osmund-",
    "/usr/local/lib/osmund/",
    "/usr/share/osmund/",
    "/etc/osmund/",
    "/usr/lib/osmund/",
    "/etc/systemd/user/osmund-",
    "/etc/systemd/system/osmund-",
];

const FIRST_PARTY_LINUX_OBUNTU_PREFIXES: &[&str] = &[
    "/usr/local/bin/obuntu-",
    "/usr/local/lib/obuntu/",
    "/usr/share/obuntu/",
    "/etc/obuntu/",
    "/usr/lib/obuntu/",
    "/etc/systemd/user/obuntu-",
    "/etc/systemd/system/obuntu-",
];

pub fn basename(path: &str) -> String {
    let trimmed = path.trim_end_matches(['/', '\\']);
    trimmed
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .to_string()
}

pub fn friendly_name(unit_or_name: &str) -> String {
    let stripped = unit_or_name.strip_suffix(".service").unwrap_or(unit_or_name);
    if stripped.is_empty() {
        "a program".to_string()
    } else {
        stripped.to_string()
    }
}

/// Chromium/Electron generic thread names (the Linux kernel truncates thread `comm` to 15 chars).
pub fn is_generic_thread_name(comm: &str) -> bool {
    const EXACT: &[&str] = &[
        "CrBrowserMain",
        "CrGpuMain",
        "CrRendererMain",
        "CrUtilityMain",
        "CrNetworkServi",
        "CrNetworkService",
        "NetworkService",
        "GpuWatchdog",
        "AudioThread",
        "MemoryInfra",
    ];
    const PREFIX: &[&str] = &[
        "ThreadPool",
        "Chrome_",
        "VizCompositor",
        "CompositorTile",
        "DedicatedWorker",
        "ServiceWorker",
        "CanvasRaster",
        "Compositor",
        "BrokerProcess",
        "ThreadPoolForeg",
        "gpu-process",
    ];
    EXACT.contains(&comm) || PREFIX.iter().any(|p| comm.starts_with(p))
}

pub fn is_timeout_wrapper(comm: &str, exe: &str, cmdline: &str) -> bool {
    let c = comm.trim().to_ascii_lowercase();
    if matches!(c.as_str(), "timeout" | "uu_timeout" | "gnu-timeout") {
        return true;
    }
    let b = basename(exe.trim()).to_ascii_lowercase();
    if matches!(b.as_str(), "timeout" | "uu_timeout" | "gnu-timeout") {
        return true;
    }
    if exe.ends_with("/coreutils/timeout") || exe == "/usr/bin/timeout" || exe == "/bin/timeout" {
        return true;
    }
    if b == "coreutils" || c == "coreutils" {
        let mut toks = cmdline.split_whitespace();
        if let Some(a0) = toks.next() {
            if basename(a0).eq_ignore_ascii_case("timeout") {
                return true;
            }
            if let Some(a1) = toks.next() {
                if a1 == "timeout" || a1 == "--coreutils-prog=timeout" {
                    return true;
                }
            }
        }
    }
    false
}

pub fn is_test_harness_noise(comm: &str, exe: &str, cmdline: &str) -> bool {
    if is_timeout_wrapper(comm, exe, cmdline) {
        return true;
    }
    // Cargo test binary under `.../target*/.../deps/...`
    if let Some(t_idx) = exe.find("/target") {
        let rest = &exe[t_idx + 1..];
        if rest.contains("/deps/") {
            return true;
        }
    }
    cmdline.contains("--test-threads")
}

pub fn is_transient_agent_scope(unit: &str) -> bool {
    let u = unit.trim().to_ascii_lowercase();
    u.starts_with("t3code-") && u.ends_with(".scope") && u.len() > "t3code-.scope".len()
}

pub fn is_ignored_systemd_unit(unit: &str) -> bool {
    unit.starts_with("systemd-coredump@")
        || unit.starts_with("user-runtime-dir@")
        || (unit.starts_with("user@")
            && unit[5..]
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_digit()))
        || unit.starts_with("session-")
        || unit.starts_with("getty@")
        || (unit.starts_with("app-") && unit.ends_with(".scope"))
        || unit.starts_with("run-")
}

/// Classify a Linux/Windows/Headless failure origin into `"osmund"`, `"obuntu"`, or `"third-party"`.
pub fn classify_origin(
    os: OsKind,
    exe: &str,
    cmdline: &str,
    unit: &str,
    component: &str,
    fragment: &str,
    package: &str,
) -> OriginInfo {
    let mut comp = basename(component).trim().to_string();
    if !exe.is_empty() && is_generic_thread_name(&comp) {
        comp = basename(exe);
    }
    let mut candidates = vec![exe];
    if !is_timeout_wrapper(&comp, exe, cmdline) {
        candidates.extend(cmdline.split_whitespace().take(6));
    }
    candidates.push(fragment);

    match os {
        OsKind::Windows => {
            let exe_low = exe.to_ascii_lowercase();
            let comp_low = comp.to_ascii_lowercase();
            let unit_low = unit.to_ascii_lowercase();
            let is_osmund = exe_low.contains("\\osmund\\")
                || exe_low.contains("/osmund/")
                || comp_low.starts_with("osmund")
                || unit_low.starts_with("osmund")
                || comp_low == "osmund-shell.exe"
                || comp_low == "osmund-shell"
                || comp_low == "quickshell.exe"
                || comp_low == "quickshell";
            let is_obuntu = exe_low.contains("\\obuntu\\")
                || exe_low.contains("/obuntu/")
                || comp_low.starts_with("obuntu-win")
                || unit_low.starts_with("obuntu-win");
            let origin = if is_osmund {
                "osmund"
            } else if is_obuntu {
                "obuntu"
            } else {
                "third-party"
            };
            let name = if !comp.is_empty() {
                comp
            } else if !unit.is_empty() {
                unit.to_string()
            } else {
                basename(exe)
            };
            OriginInfo {
                origin: origin.to_string(),
                component: name,
                path: exe.to_string(),
                package: package.to_string(),
            }
        }
        OsKind::Linux | OsKind::Headless => {
            let own_osmund = candidates
                .iter()
                .copied()
                .find(|c| FIRST_PARTY_LINUX_OSMUND_PREFIXES.iter().any(|p| c.starts_with(p)));
            let own_obuntu = candidates
                .iter()
                .copied()
                .find(|c| FIRST_PARTY_LINUX_OBUNTU_PREFIXES.iter().any(|p| c.starts_with(p)));

            let unit_low = unit.trim().to_ascii_lowercase();
            let comp_low = comp.to_ascii_lowercase();
            let pkg_low = package.to_ascii_lowercase();

            let (origin, path, pkg) = if let Some(p) = own_osmund {
                (
                    "osmund",
                    p.to_string(),
                    if package.is_empty() {
                        "osmund-core".to_string()
                    } else {
                        package.to_string()
                    },
                )
            } else if let Some(p) = own_obuntu {
                (
                    "obuntu",
                    p.to_string(),
                    if package.is_empty() {
                        "obuntu-core".to_string()
                    } else {
                        package.to_string()
                    },
                )
            } else if starts_with_prefix_delim(&unit_low, "osmund")
                || starts_with_prefix_delim(&comp_low, "osmund")
                || pkg_low.starts_with("osmund-")
            {
                (
                    "osmund",
                    if fragment.is_empty() {
                        exe.to_string()
                    } else {
                        fragment.to_string()
                    },
                    package.to_string(),
                )
            } else if starts_with_prefix_delim(&unit_low, "obuntu")
                || starts_with_prefix_delim(&comp_low, "obuntu")
                || pkg_low.starts_with("obuntu-")
            {
                (
                    "obuntu",
                    if fragment.is_empty() {
                        exe.to_string()
                    } else {
                        fragment.to_string()
                    },
                    package.to_string(),
                )
            } else {
                (
                    "third-party",
                    if exe.is_empty() {
                        fragment.to_string()
                    } else {
                        exe.to_string()
                    },
                    package.to_string(),
                )
            };

            let name = if !comp.is_empty() {
                comp
            } else if !unit.trim().is_empty() {
                unit.trim().to_string()
            } else {
                basename(&path)
            };
            OriginInfo {
                origin: origin.to_string(),
                component: name,
                path,
                package: pkg,
            }
        }
    }
}

fn starts_with_prefix_delim(s: &str, prefix: &str) -> bool {
    if let Some(rest) = s.strip_prefix(prefix) {
        rest.is_empty()
            || matches!(
                rest.as_bytes()[0],
                b'-' | b'_' | b'.' | b'@'
            )
    } else {
        false
    }
}

// --------------------------------------------------------------------------- Linux probe

fn is_multi_app_runtime(comm: &str) -> bool {
    let low = comm.to_ascii_lowercase();
    matches!(
        low.as_str(),
        "obuntu-mac"
            | "osmund-mac"
            | "osmund-win-aot"
            | "python"
            | "python3"
            | "node"
            | "nodejs"
            | "electron"
            | "bash"
            | "sh"
            | "zsh"
            | "ruby"
            | "perl"
            | "php"
            | "wine"
            | "wine64"
            | "java"
            | "dotnet"
    ) || low.starts_with("python3.")
}

/// Extract target `.app` bundle or hosted script/module from `COREDUMP_CMDLINE`.
pub fn cmdline_target(comm: &str, cmdline: &str) -> Option<String> {
    let cmd = cmdline.trim();
    if cmd.is_empty() {
        return None;
    }
    // Find innermost `.app` bundle segment
    let lower = cmd.to_ascii_lowercase();
    let mut last_app: Option<String> = None;
    let mut search = 0;
    while let Some(rel) = lower[search..].find(".app") {
        let end = search + rel + 4;
        let boundary_ok = end == cmd.len()
            || matches!(
                cmd.as_bytes()[end],
                b'/' | b'\\' | b' ' | b'\t' | b'\'' | b'"' | b'\0'
            );
        if boundary_ok {
            let prefix = &cmd[..end];
            let start = prefix
                .rfind(['/', '\\', '\0', '\'', '"'])
                .map(|idx| idx + 1)
                .unwrap_or(0);
            let candidate = cmd[start..end].trim();
            if !candidate.is_empty() && candidate.len() > 4 {
                last_app = Some(take_chars(candidate, 48));
            }
        }
        search = end;
    }
    if last_app.is_some() {
        return last_app;
    }
    if !is_multi_app_runtime(comm) {
        return None;
    }

    let mut it = cmd.split_whitespace();
    let _argv0 = it.next()?;
    let mut take_module = false;
    let is_runtime_host =
        comm.eq_ignore_ascii_case("obuntu-mac") || comm.eq_ignore_ascii_case("osmund-mac");
    for tok in it {
        let tok = tok.trim_matches(|c| c == '\'' || c == '"');
        if tok.is_empty() {
            continue;
        }
        if take_module {
            return Some(take_chars(tok, 48));
        }
        if tok == "-m" || tok == "--module" {
            take_module = true;
            continue;
        }
        if tok.starts_with('-') {
            continue;
        }
        if is_runtime_host && matches!(tok, "run" | "open" | "launch" | "exec") {
            continue;
        }
        let base = basename(tok);
        if !base.is_empty() && !base.eq_ignore_ascii_case(comm) {
            return Some(take_chars(&base, 48));
        }
    }
    None
}

fn is_noise_module(module: &str) -> bool {
    let m = basename(module.trim()).to_ascii_lowercase();
    m.is_empty()
        || m == "n/a"
        || m == "linux-vdso.so.1"
        || m.starts_with("libc.so")
        || m.starts_with("libpthread.so")
        || m.starts_with("libm.so")
        || m.starts_with("libdl.so")
        || m.starts_with("librt.so")
        || m.starts_with("ld-linux")
        || m.starts_with("libgcc_s.so")
        || m.starts_with("libstdc++.so")
        || m.starts_with("libasan.so")
}

fn is_noise_symbol(sym: &str) -> bool {
    let s = sym.trim();
    if s.is_empty() || s == "n/a" || s == "?" {
        return true;
    }
    let low = s.to_ascii_lowercase();
    matches!(
        low.as_str(),
        "abort"
            | "raise"
            | "kill"
            | "gsignal"
            | "tgkill"
            | "pthread_kill"
            | "__pthread_kill_implementation"
            | "__gi_raise"
            | "__gi_abort"
            | "__assert_fail"
            | "__assert_fail_base"
            | "__stack_chk_fail"
            | "rust_begin_unwind"
            | "rust_panic"
            | "__cxa_throw"
            | "__cxa_rethrow"
            | "_unwind_raiseexception"
            | "std::terminate"
            | "_zst9terminatev"
    ) || low.contains("rust_begin_unwind")
        || low.contains("panic_fmt")
        || low.contains("begin_panic")
}

/// Extract the first meaningful non-libc, non-abort symbol from the crashing thread's
/// `systemd-coredump` stack trace in `MESSAGE`.
pub fn crash_symbol(message: &str) -> Option<String> {
    let mut seen_trace = false;
    for raw in message.lines() {
        let line = raw.trim();
        if line.starts_with("Stack trace of thread ") {
            if seen_trace {
                break;
            }
            seen_trace = true;
            continue;
        }
        if !line.starts_with('#') {
            continue;
        }
        // Format: `#N  0xADDR symbol (module + 0xOFF)`
        let rest = line[1..].trim_start_matches(|c: char| c.is_ascii_digit());
        let rest = rest.trim_start();
        if !rest.starts_with("0x") && !rest.starts_with("0X") {
            continue;
        }
        let Some(sp) = rest.find(char::is_whitespace) else {
            continue;
        };
        let after_addr = rest[sp..].trim();
        let Some(open_paren) = after_addr.rfind('(') else {
            continue;
        };
        let Some(close_paren) = after_addr.rfind(')') else {
            continue;
        };
        if close_paren <= open_paren {
            continue;
        }
        let sym = after_addr[..open_paren].trim();
        let mod_field = after_addr[open_paren + 1..close_paren]
            .split(" + ")
            .next()
            .unwrap_or("")
            .trim();
        if is_noise_symbol(sym) || is_noise_module(mod_field) {
            continue;
        }
        return Some(take_chars(sym, 56));
    }
    None
}

/// Build the coredump extra fingerprint discriminator (`SIG[|target][|symbol]`).
pub fn coredump_extra_fp(
    sig: &str,
    comm: &str,
    cmdline: &str,
    message: &str,
) -> (String, Option<String>, Option<String>) {
    let target = cmdline_target(comm, cmdline);
    let symbol = crash_symbol(message);
    let mut parts = Vec::with_capacity(3);
    if !sig.is_empty() {
        parts.push(sig);
    }
    if let Some(ref t) = target {
        parts.push(t.as_str());
    }
    if let Some(ref s) = symbol {
        parts.push(s.as_str());
    }
    (parts.join("|"), target, symbol)
}

/// Parse one `journalctl -o json` line into a flat string map, decoding journald's byte-array
/// encoding (`COREDUMP_CMDLINE` NUL bytes become spaces).
pub fn parse_journal_json_line(line: &str) -> Option<HashMap<String, String>> {
    let JsonValue::Object(obj) = parse_json(line).ok()? else {
        return None;
    };
    let entries = obj.into_entries();
    let mut out = HashMap::with_capacity(entries.len());
    for (k, v) in entries {
        match v {
            JsonValue::Str(s) => {
                out.insert(k, s);
            }
            JsonValue::Array(arr) if !arr.is_empty() => {
                let bytes: Option<Vec<u8>> = arr
                    .iter()
                    .map(|x| x.as_u64().and_then(|n| u8::try_from(n).ok()))
                    .collect();
                if let Some(b) = bytes {
                    let s = String::from_utf8_lossy(&b);
                    let cleaned = if k == "COREDUMP_CMDLINE" {
                        s.replace('\0', " ")
                    } else {
                        s.into_owned()
                    };
                    out.insert(k, cleaned);
                }
            }
            _ => {}
        }
    }
    Some(out)
}

/// Snapshot of Linux systemd/journald/coredump outputs inspected by [`LinuxSystemdProbe`].
#[derive(Debug, Clone, Default)]
pub struct LinuxProbeInput {
    pub self_uid: u32,
    pub coredump_available: bool,
    /// Output of `systemctl --user --failed --no-legend --plain --no-pager`.
    pub failed_user_units_output: String,
    /// Output of `systemctl --failed --no-legend --plain --no-pager`.
    pub failed_system_units_output: String,
    /// NDJSON lines from `journalctl -o json` (coredumps & unit failures).
    pub journal_json_lines: Vec<String>,
    /// Optional `coredumpctl list --no-legend --no-pager` lines.
    pub coredumpctl_output: String,
    pub redactor: Redactor,
}

/// Cross-platform-testable Linux probe inspecting systemd failed units, journald coredumps,
/// and coredumpctl summaries.
#[derive(Debug, Clone)]
pub struct LinuxSystemdProbe {
    input: LinuxProbeInput,
}

impl LinuxSystemdProbe {
    pub fn new(input: LinuxProbeInput) -> Self {
        Self { input }
    }

    /// Collect structured, PII-redacted [`ProblemEvent`]s from systemd, journald, and coredumpctl.
    pub fn collect_events(&self) -> Vec<ProblemEvent> {
        let mut events = Vec::new();
        let mut seen_fps: HashSet<String> = HashSet::new();
        let mut crashed_units: HashSet<String> = HashSet::new();

        // 1. Parse journald JSON lines (coredumps & unit failures)
        for line in &self.input.journal_json_lines {
            if let Some(entry) = parse_journal_json_line(line) {
                if let Some(ev) = self.event_from_journal_entry(&entry) {
                    if ev.kind == "crash" && !ev.unit.is_empty() {
                        crashed_units.insert(ev.unit.clone());
                    }
                    if seen_fps.insert(ev.fp.clone()) {
                        events.push(ev);
                    }
                }
            }
        }

        // Fold unit failure entries that duplicate a coredump for the same unit
        events.retain(|ev| {
            !(ev.kind == "unit"
                && !ev.unit.is_empty()
                && crashed_units.contains(&ev.unit)
                && ev
                    .evidence
                    .iter()
                    .any(|(k, v)| k == "result" && matches!(v.as_str(), "core-dump" | "signal")))
        });

        // 2. Parse currently failed systemd units (user & system)
        for (scope, raw) in [
            ("user", self.input.failed_user_units_output.as_str()),
            ("system", self.input.failed_system_units_output.as_str()),
        ] {
            for line in raw.lines() {
                let Some(unit) = line.split_whitespace().next() else {
                    continue;
                };
                if !unit.ends_with(".service") || is_ignored_systemd_unit(unit) {
                    continue;
                }
                if crashed_units.contains(unit) {
                    continue;
                }
                let ev = self.event_from_failed_unit(unit, scope, "failed", "");
                if seen_fps.insert(ev.fp.clone()) {
                    events.push(ev);
                }
            }
        }

        // 3. Parse coredumpctl list summaries if journald didn't already report them
        for line in self.input.coredumpctl_output.lines() {
            if let Some(ev) = self.event_from_coredumpctl_line(line) {
                if seen_fps.insert(ev.fp.clone()) {
                    events.push(ev);
                }
            }
        }

        events
    }

    pub fn event_from_journal_entry(
        &self,
        e: &HashMap<String, String>,
    ) -> Option<ProblemEvent> {
        let get = |k: &str| e.get(k).map(String::as_str).unwrap_or("");
        let mid = get("MESSAGE_ID");
        let r = &self.input.redactor;

        if mid == MSG_COREDUMP {
            let sig = get("COREDUMP_SIGNAL_NAME");
            let cuid = e
                .get("COREDUMP_UID")
                .or_else(|| e.get("_UID"))
                .map(String::as_str)
                .unwrap_or("");
            if IGNORED_SIGNALS.contains(&sig) || cuid.is_empty() || !cuid.chars().all(|c| c.is_ascii_digit()) {
                return None;
            }
            let cuid_n: u64 = cuid.parse().unwrap_or(u64::MAX);
            if cuid_n != self.input.self_uid as u64 && cuid_n >= 1000 {
                return None;
            }
            let exe = get("COREDUMP_EXE");
            let raw_comm = if get("COREDUMP_COMM").is_empty() {
                basename(exe)
            } else {
                get("COREDUMP_COMM").to_string()
            };
            let generic = !exe.is_empty() && is_generic_thread_name(&raw_comm);
            let comm = if generic {
                basename(exe)
            } else {
                raw_comm.clone()
            };
            let cmdline = get("COREDUMP_CMDLINE");
            let message = get("MESSAGE");
            let (extra_fp, target, symbol) = coredump_extra_fp(sig, &comm, cmdline, message);
            let test_harness = is_test_harness_noise(&comm, exe, cmdline);
            let unit = if get("COREDUMP_USER_UNIT").is_empty() {
                get("COREDUMP_UNIT")
            } else {
                get("COREDUMP_USER_UNIT")
            };
            let raw_origin = classify_origin(OsKind::Linux, exe, cmdline, unit, &comm, "", "");
            let origin = redact_origin(raw_origin, r);

            let mut evidence = vec![("program".to_string(), r.redact(&comm))];
            if generic {
                evidence.push(("thread".to_string(), r.redact(&raw_comm)));
            }
            if let Some(t) = target {
                evidence.push(("target".to_string(), r.redact(&t)));
            }
            if let Some(s) = symbol {
                evidence.push(("symbol".to_string(), r.redact(&s)));
            }
            if test_harness {
                evidence.push(("test harness".to_string(), "yes".to_string()));
            }
            for (k, v) in [
                ("executable", exe),
                ("signal", sig),
                ("pid", get("COREDUMP_PID")),
                ("command line", cmdline),
                ("unit", unit),
                ("message", message),
                ("time", get("__REALTIME_TIMESTAMP")),
            ] {
                if !v.is_empty() {
                    evidence.push((k.to_string(), r.redact(v)));
                }
            }

            let title = take_chars(&r.redact(&format!("{comm} stopped unexpectedly")), 120);
            let severity = if test_harness {
                Severity::Info
            } else if matches!(sig, "SIGSEGV" | "SIGBUS" | "SIGILL" | "SIGABRT" | "SIGFPE") {
                Severity::Error
            } else {
                Severity::Warn
            };
            let auto_fixable = !unit.is_empty() && unit.ends_with(".service") && !test_harness;
            return Some(ProblemEvent {
                fp: fingerprint("crash", &comm, &extra_fp),
                os: OsKind::Linux,
                kind: "crash".to_string(),
                subject: comm.clone(),
                unit: unit.to_string(),
                title,
                origin,
                source: "coredump".to_string(),
                evidence,
                severity,
                finding_code: format!("linux-crash:{}", comm.to_ascii_lowercase()),
                auto_fixable,
                quiet: test_harness,
                no_hooks: test_harness,
            });
        }

        if mid == MSG_UNIT_FAILURE {
            let user_unit = get("USER_UNIT");
            let unit = if user_unit.is_empty() {
                get("UNIT")
            } else {
                user_unit
            };
            if unit.is_empty() || is_ignored_systemd_unit(unit) {
                return None;
            }
            if !user_unit.is_empty() {
                let entry_uid = e
                    .get("_UID")
                    .map(String::as_str)
                    .unwrap_or("");
                if !entry_uid.is_empty() && entry_uid != self.input.self_uid.to_string() {
                    return None;
                }
            }
            let result = get("UNIT_RESULT");
            let scope = if user_unit.is_empty() {
                "system"
            } else {
                "user"
            };
            let message = get("MESSAGE");
            if (result == "core-dump" || result == "signal") && !self.input.coredump_available {
                let prog = friendly_name(unit);
                let transient = is_transient_agent_scope(unit);
                let raw_origin = classify_origin(OsKind::Linux, "", "", unit, unit, "", "");
                let origin = redact_origin(raw_origin, r);
                let mut evidence = vec![
                    ("program".to_string(), r.redact(&prog)),
                    ("unit".to_string(), r.redact(unit)),
                    ("scope".to_string(), scope.to_string()),
                    ("result".to_string(), result.to_string()),
                    ("message".to_string(), r.redact(message)),
                ];
                if transient {
                    evidence.push(("transient scope".to_string(), "yes".to_string()));
                }
                return Some(ProblemEvent {
                    fp: fingerprint("crash", &prog, result),
                    os: OsKind::Linux,
                    kind: "crash".to_string(),
                    subject: prog.clone(),
                    unit: unit.to_string(),
                    title: take_chars(&r.redact(&format!("{prog} stopped unexpectedly")), 120),
                    origin,
                    source: "journal".to_string(),
                    evidence,
                    severity: if transient { Severity::Info } else { Severity::Error },
                    finding_code: format!("linux-crash:{}", prog.to_ascii_lowercase()),
                    auto_fixable: unit.ends_with(".service") && !transient,
                    quiet: transient,
                    no_hooks: transient,
                });
            }
            return Some(self.event_from_failed_unit(unit, scope, result, message));
        }

        None
    }

    fn event_from_failed_unit(
        &self,
        unit: &str,
        scope: &str,
        result: &str,
        message: &str,
    ) -> ProblemEvent {
        let r = &self.input.redactor;
        let transient = is_transient_agent_scope(unit);
        let raw_origin = classify_origin(OsKind::Linux, "", "", unit, unit, "", "");
        let origin = redact_origin(raw_origin, r);
        let mut evidence = vec![
            ("unit".to_string(), r.redact(unit)),
            ("scope".to_string(), scope.to_string()),
            ("result".to_string(), result.to_string()),
        ];
        if !message.is_empty() {
            evidence.push(("message".to_string(), r.redact(message)));
        }
        if transient {
            evidence.push(("transient scope".to_string(), "yes".to_string()));
        }
        let title = take_chars(&r.redact(&format!("{} failed", friendly_name(unit))), 120);
        ProblemEvent {
            fp: fingerprint("unit", unit, result),
            os: OsKind::Linux,
            kind: "unit".to_string(),
            subject: unit.to_string(),
            unit: unit.to_string(),
            title,
            origin,
            source: "journal".to_string(),
            evidence,
            severity: if transient {
                Severity::Info
            } else {
                Severity::Error
            },
            finding_code: format!("linux-unit-failed:{unit}"),
            auto_fixable: unit.ends_with(".service")
                && !transient
                && !crate::playbooks::is_protected_linux_unit(unit),
            quiet: transient,
            no_hooks: transient,
        }
    }

    fn event_from_coredumpctl_line(&self, line: &str) -> Option<ProblemEvent> {
        // Typical `coredumpctl list --no-legend` columns:
        // Mon 2026-12-29 14:10:01 UTC 12345 1000 1000 SIGSEGV present /usr/bin/foo 2.1M
        let toks: Vec<&str> = line.split_whitespace().collect();
        if toks.len() < 10 {
            return None;
        }
        let sig_idx = toks.iter().position(|t| t.starts_with("SIG"))?;
        let sig = toks[sig_idx];
        if IGNORED_SIGNALS.contains(&sig) {
            return None;
        }
        let exe = toks.get(sig_idx + 2).copied().unwrap_or("");
        if exe.is_empty() || !exe.starts_with('/') {
            return None;
        }
        let comm = basename(exe);
        let r = &self.input.redactor;
        let test_harness = is_test_harness_noise(&comm, exe, "");
        let raw_origin = classify_origin(OsKind::Linux, exe, "", "", &comm, "", "");
        let origin = redact_origin(raw_origin, r);
        let pid = toks.get(sig_idx.saturating_sub(3)).copied().unwrap_or("");
        let evidence = vec![
            ("program".to_string(), r.redact(&comm)),
            ("executable".to_string(), r.redact(exe)),
            ("signal".to_string(), sig.to_string()),
            ("pid".to_string(), pid.to_string()),
        ];
        Some(ProblemEvent {
            fp: fingerprint("crash", &comm, sig),
            os: OsKind::Linux,
            kind: "crash".to_string(),
            subject: comm.clone(),
            unit: String::new(),
            title: take_chars(&r.redact(&format!("{comm} stopped unexpectedly")), 120),
            origin,
            source: "coredumpctl".to_string(),
            evidence,
            severity: if test_harness {
                Severity::Info
            } else {
                Severity::Error
            },
            finding_code: format!("linux-crash:{}", comm.to_ascii_lowercase()),
            auto_fixable: false,
            quiet: test_harness,
            no_hooks: test_harness,
        })
    }
}

impl DoctorProbe for LinuxSystemdProbe {
    fn probe_name(&self) -> &'static str {
        "linux-systemd-journald-coredump"
    }

    fn run(&self) -> Vec<DoctorFinding> {
        self.collect_events()
            .into_iter()
            .map(|ev| ev.to_finding())
            .collect()
    }
}

// --------------------------------------------------------------------------- Windows Event Log probe

/// One Windows Event Log record (parsed from PowerShell `Get-WinEvent | ConvertTo-Json`
/// or `wevtutil qe` text/XML).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowsEventRecord {
    pub log_name: String,
    pub provider_name: String,
    pub event_id: u32,
    pub level: String,
    pub time_created: String,
    pub message: String,
}

#[derive(Debug, Clone, Default)]
pub struct WindowsEventLogProbe {
    records: Vec<WindowsEventRecord>,
    redactor: Redactor,
}

impl WindowsEventLogProbe {
    pub fn new(records: Vec<WindowsEventRecord>, redactor: Redactor) -> Self {
        Self { records, redactor }
    }

    /// Parse JSON emitted by PowerShell `Get-WinEvent ... | Select-Object LogName,ProviderName,Id,LevelDisplayName,TimeCreated,Message | ConvertTo-Json`.
    pub fn from_powershell_json(json_text: &str, redactor: Redactor) -> Result<Self, String> {
        let trimmed = json_text.trim();
        if trimmed.is_empty() {
            return Ok(Self::new(Vec::new(), redactor));
        }
        let parsed = parse_json(trimmed).map_err(|e| e.to_string())?;
        let items: Vec<&JsonObject> = match &parsed {
            JsonValue::Array(arr) => arr.iter().filter_map(JsonValue::as_object).collect(),
            JsonValue::Object(obj) => vec![obj],
            _ => return Err("expected JSON object or array from Get-WinEvent".to_string()),
        };
        let mut records = Vec::new();
        for obj in items {
            let event_id = obj
                .get_i64("Id")
                .or_else(|| obj.get_i64("EventID"))
                .or_else(|| obj.get_i64("id"))
                .unwrap_or(0);
            if event_id <= 0 {
                continue;
            }
            records.push(WindowsEventRecord {
                log_name: obj
                    .get_str("LogName")
                    .or_else(|| obj.get_str("log_name"))
                    .unwrap_or("Application")
                    .to_string(),
                provider_name: obj
                    .get_str("ProviderName")
                    .or_else(|| obj.get_str("provider"))
                    .unwrap_or("")
                    .to_string(),
                event_id: event_id as u32,
                level: obj
                    .get_str("LevelDisplayName")
                    .or_else(|| obj.get_str("level"))
                    .unwrap_or("Error")
                    .to_string(),
                time_created: obj
                    .get_str("TimeCreated")
                    .or_else(|| obj.get_str("time_created"))
                    .unwrap_or("")
                    .to_string(),
                message: obj
                    .get_str("Message")
                    .or_else(|| obj.get_str("message"))
                    .unwrap_or("")
                    .to_string(),
            });
        }
        Ok(Self::new(records, redactor))
    }

    /// Parse structured Windows Event Log events into redacted [`ProblemEvent`]s.
    pub fn collect_events(&self) -> Vec<ProblemEvent> {
        let mut events = Vec::new();
        let mut seen_fps: HashSet<String> = HashSet::new();
        for rec in &self.records {
            if let Some(ev) = self.event_from_record(rec) {
                if seen_fps.insert(ev.fp.clone()) {
                    events.push(ev);
                }
            }
        }
        events
    }

    pub fn event_from_record(&self, rec: &WindowsEventRecord) -> Option<ProblemEvent> {
        let log_low = rec.log_name.to_ascii_lowercase();
        let prov_low = rec.provider_name.to_ascii_lowercase();
        let r = &self.redactor;

        // Application crash / hang / WER / .NET unhandled exception
        if log_low == "application"
            && matches!(rec.event_id, 1000 | 1001 | 1002 | 1026)
        {
            let app = extract_win_field(&rec.message, "Faulting application name:")
                .or_else(|| extract_win_field(&rec.message, "Application:"))
                .or_else(|| extract_win_field(&rec.message, "The program "))
                .unwrap_or_else(|| {
                    if rec.provider_name.is_empty() {
                        "windows-app".to_string()
                    } else {
                        rec.provider_name.clone()
                    }
                });
            let app_clean = app.split(',').next().unwrap_or(&app).trim().to_string();
            let app_path = extract_win_field(&rec.message, "Faulting application path:")
                .unwrap_or_default();
            let module = extract_win_field(&rec.message, "Faulting module name:")
                .map(|m| m.split(',').next().unwrap_or(&m).trim().to_string())
                .unwrap_or_default();
            let exc_code = extract_win_field(&rec.message, "Exception code:")
                .unwrap_or_default();
            let extra = format!("{}|{}|{}", rec.event_id, exc_code, module);
            let raw_origin = classify_origin(
                OsKind::Windows,
                &app_path,
                "",
                "",
                &app_clean,
                "",
                "",
            );
            let origin = redact_origin(raw_origin, r);
            let (capped_msg, _) = cap_lines(&r.redact(&rec.message), 25, 2400);
            let mut evidence = vec![
                ("event_id".to_string(), rec.event_id.to_string()),
                ("log".to_string(), rec.log_name.clone()),
                ("provider".to_string(), r.redact(&rec.provider_name)),
                ("program".to_string(), r.redact(&app_clean)),
                ("message".to_string(), capped_msg),
            ];
            if !app_path.is_empty() {
                evidence.push(("executable".to_string(), r.redact(&app_path)));
            }
            if !module.is_empty() {
                evidence.push(("module".to_string(), r.redact(&module)));
            }
            if !exc_code.is_empty() {
                evidence.push(("exception_code".to_string(), exc_code));
            }
            let verb = if rec.event_id == 1002 {
                "stopped responding"
            } else {
                "stopped unexpectedly"
            };
            let is_shell = matches!(
                app_clean.to_ascii_lowercase().as_str(),
                "osmund-shell.exe"
                    | "osmund-win.exe"
                    | "obuntu-win.exe"
                    | "quickshell.exe"
                    | "osmund-mcp.exe"
            );
            return Some(ProblemEvent {
                fp: fingerprint("crash", &app_clean, &extra),
                os: OsKind::Windows,
                kind: "crash".to_string(),
                subject: app_clean.clone(),
                unit: String::new(),
                title: take_chars(&r.redact(&format!("{app_clean} {verb}")), 120),
                origin,
                source: "windows-event-log".to_string(),
                evidence,
                severity: Severity::Error,
                finding_code: format!("win-app-crash:{}", app_clean.to_ascii_lowercase()),
                auto_fixable: is_shell,
                quiet: false,
                no_hooks: false,
            });
        }

        // System service termination / failure (Service Control Manager 7031, 7034, 7000, 7009)
        if log_low == "system" && matches!(rec.event_id, 7031 | 7034 | 7000 | 7009) {
            let service = extract_scm_service_name(&rec.message)
                .unwrap_or_else(|| "unknown-service".to_string());
            let raw_origin = classify_origin(OsKind::Windows, "", "", &service, &service, "", "");
            let origin = redact_origin(raw_origin, r);
            let (capped_msg, _) = cap_lines(&r.redact(&rec.message), 20, 2000);
            let auto_fixable = !crate::playbooks::is_protected_windows_service(&service);
            return Some(ProblemEvent {
                fp: fingerprint("unit", &service, &rec.event_id.to_string()),
                os: OsKind::Windows,
                kind: "unit".to_string(),
                subject: service.clone(),
                unit: service.clone(),
                title: take_chars(&r.redact(&format!("{service} service failed")), 120),
                origin,
                source: "windows-event-log".to_string(),
                evidence: vec![
                    ("event_id".to_string(), rec.event_id.to_string()),
                    ("service".to_string(), r.redact(&service)),
                    ("provider".to_string(), r.redact(&rec.provider_name)),
                    ("message".to_string(), capped_msg),
                ],
                severity: Severity::Error,
                finding_code: format!("win-service-failed:{service}"),
                auto_fixable,
                quiet: false,
                no_hooks: false,
            });
        }

        // Kernel-Power unexpected shutdown (41) or BugCheck / BSOD (1001 in System)
        if log_low == "system"
            && (rec.event_id == 41
                || (rec.event_id == 1001
                    && (prov_low.contains("bugcheck")
                        || prov_low.contains("wer-systemerrorreporting"))))
        {
            let (code, subject, title) = if rec.event_id == 41 {
                (
                    "win-kernel-power",
                    "Kernel-Power",
                    "System rebooted without cleanly shutting down",
                )
            } else {
                (
                    "win-bugcheck",
                    "Windows-BugCheck",
                    "Windows rebooted from a bugcheck (BSOD)",
                )
            };
            let (capped_msg, _) = cap_lines(&r.redact(&rec.message), 20, 2000);
            return Some(ProblemEvent {
                fp: fingerprint("crash", subject, &rec.event_id.to_string()),
                os: OsKind::Windows,
                kind: "crash".to_string(),
                subject: subject.to_string(),
                unit: String::new(),
                title: title.to_string(),
                origin: OriginInfo {
                    origin: "third-party".to_string(),
                    component: subject.to_string(),
                    path: String::new(),
                    package: String::new(),
                },
                source: "windows-event-log".to_string(),
                evidence: vec![
                    ("event_id".to_string(), rec.event_id.to_string()),
                    ("provider".to_string(), r.redact(&rec.provider_name)),
                    ("message".to_string(), capped_msg),
                ],
                severity: Severity::Critical,
                finding_code: code.to_string(),
                auto_fixable: false,
                quiet: false,
                no_hooks: false,
            });
        }

        None
    }
}

impl DoctorProbe for WindowsEventLogProbe {
    fn probe_name(&self) -> &'static str {
        "windows-event-log"
    }

    fn run(&self) -> Vec<DoctorFinding> {
        self.collect_events()
            .into_iter()
            .map(|ev| ev.to_finding())
            .collect()
    }
}

fn extract_win_field(msg: &str, label: &str) -> Option<String> {
    let low_msg = msg.to_ascii_lowercase();
    let low_label = label.to_ascii_lowercase();
    let pos = low_msg.find(&low_label)?;
    let rest = &msg[pos + label.len()..];
    let line = rest.lines().next().unwrap_or("").trim();
    if line.is_empty() {
        None
    } else {
        Some(line.to_string())
    }
}

fn extract_scm_service_name(msg: &str) -> Option<String> {
    // e.g. "The osmund-mcp service terminated unexpectedly."
    let trimmed = msg.trim();
    if let Some(after_the) = trimmed.strip_prefix("The ") {
        if let Some(idx) = after_the.find(" service ") {
            let name = after_the[..idx].trim();
            if !name.is_empty() {
                return Some(name.to_string());
            }
        }
    }
    extract_win_field(msg, "Service Name:")
}

// --------------------------------------------------------------------------- Headless daemon health probe

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DaemonState {
    Active,
    Inactive,
    Failed,
    CrashLooping,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeadlessDaemonStatus {
    pub name: String,
    pub state: DaemonState,
    pub restart_count: u32,
    pub last_heartbeat_age_secs: Option<u64>,
    pub max_heartbeat_age_secs: u64,
}

#[derive(Debug, Clone)]
pub struct HeadlessHealthInput {
    pub idle_ram_mb: u64,
    pub total_ram_mb: u64,
    pub disk_used_percent: u8,
    pub bwrap_sandbox_available: bool,
    pub daemons: Vec<HeadlessDaemonStatus>,
    pub kernel_log_excerpt: String,
    pub stale_runtime_files: Vec<String>,
    pub redactor: Redactor,
}

impl Default for HeadlessHealthInput {
    fn default() -> Self {
        Self {
            idle_ram_mb: 0,
            total_ram_mb: 2048,
            disk_used_percent: 0,
            bwrap_sandbox_available: true,
            daemons: Vec::new(),
            kernel_log_excerpt: String::new(),
            stale_runtime_files: Vec::new(),
            redactor: Redactor::default(),
        }
    }
}

/// Probe monitoring OSmund Headless agent nodes (RAM budget <= 400 MB, daemon liveness,
/// crash loops, heartbeat staleness, Bubblewrap sandbox, disk pressure, OOM kills, stale locks).
#[derive(Debug, Clone)]
pub struct HeadlessDaemonProbe {
    input: HeadlessHealthInput,
}

impl HeadlessDaemonProbe {
    pub fn new(input: HeadlessHealthInput) -> Self {
        Self { input }
    }

    pub fn collect_events(&self) -> Vec<ProblemEvent> {
        let mut events = Vec::new();
        let r = &self.input.redactor;

        // 1. Idle RAM budget check (<= 400 MB target)
        if self.input.idle_ram_mb > HEADLESS_IDLE_RAM_BUDGET_MB {
            let severity = if self.input.total_ram_mb > 0
                && self.input.idle_ram_mb * 100 / self.input.total_ram_mb >= 90
            {
                Severity::Critical
            } else if self.input.idle_ram_mb > 600 {
                Severity::Error
            } else {
                Severity::Warn
            };
            events.push(ProblemEvent {
                fp: fingerprint("health", "headless-ram-budget", "ram-exceeded"),
                os: OsKind::Headless,
                kind: "health".to_string(),
                subject: "headless-ram-budget".to_string(),
                unit: String::new(),
                title: format!(
                    "Headless idle RAM {} MB exceeds {} MB target",
                    self.input.idle_ram_mb, HEADLESS_IDLE_RAM_BUDGET_MB
                ),
                origin: OriginInfo {
                    origin: "osmund".to_string(),
                    component: "osmund-headless".to_string(),
                    path: String::new(),
                    package: "osmund-headless".to_string(),
                },
                source: "headless-probe".to_string(),
                evidence: vec![
                    ("idle_ram_mb".to_string(), self.input.idle_ram_mb.to_string()),
                    (
                        "budget_mb".to_string(),
                        HEADLESS_IDLE_RAM_BUDGET_MB.to_string(),
                    ),
                ],
                severity,
                finding_code: "headless-ram-budget".to_string(),
                auto_fixable: false,
                quiet: false,
                no_hooks: false,
            });
        }

        // 2. Headless daemons: failed, inactive, crash-looping, or stale heartbeat
        for d in &self.input.daemons {
            let protected = crate::playbooks::is_protected_linux_unit(&d.name);
            let origin = classify_origin(OsKind::Headless, "", "", &d.name, &d.name, "", "");
            match d.state {
                DaemonState::Failed | DaemonState::Inactive => {
                    let state_str = if d.state == DaemonState::Failed {
                        "failed"
                    } else {
                        "inactive"
                    };
                    events.push(ProblemEvent {
                        fp: fingerprint("unit", &d.name, state_str),
                        os: OsKind::Headless,
                        kind: "unit".to_string(),
                        subject: d.name.clone(),
                        unit: d.name.clone(),
                        title: format!("Headless daemon {} is {}", d.name, state_str),
                        origin: redact_origin(origin, r),
                        source: "headless-probe".to_string(),
                        evidence: vec![
                            ("daemon".to_string(), r.redact(&d.name)),
                            ("state".to_string(), state_str.to_string()),
                            ("restart_count".to_string(), d.restart_count.to_string()),
                        ],
                        severity: Severity::Error,
                        finding_code: format!("headless-daemon-down:{}", d.name),
                        auto_fixable: !protected,
                        quiet: false,
                        no_hooks: false,
                    });
                }
                DaemonState::CrashLooping => {
                    events.push(ProblemEvent {
                        fp: fingerprint("crash", &d.name, "crash-loop"),
                        os: OsKind::Headless,
                        kind: "crash".to_string(),
                        subject: d.name.clone(),
                        unit: d.name.clone(),
                        title: format!(
                            "Headless daemon {} is crash-looping ({} restarts)",
                            d.name, d.restart_count
                        ),
                        origin: redact_origin(origin, r),
                        source: "headless-probe".to_string(),
                        evidence: vec![
                            ("daemon".to_string(), r.redact(&d.name)),
                            ("state".to_string(), "crash-looping".to_string()),
                            ("restart_count".to_string(), d.restart_count.to_string()),
                        ],
                        severity: Severity::Critical,
                        finding_code: format!("headless-daemon-crashloop:{}", d.name),
                        auto_fixable: false,
                        quiet: false,
                        no_hooks: false,
                    });
                }
                DaemonState::Active => {
                    if let Some(age) = d.last_heartbeat_age_secs {
                        if d.max_heartbeat_age_secs > 0 && age > d.max_heartbeat_age_secs {
                            events.push(ProblemEvent {
                                fp: fingerprint("health", &d.name, "stale-heartbeat"),
                                os: OsKind::Headless,
                                kind: "health".to_string(),
                                subject: d.name.clone(),
                                unit: d.name.clone(),
                                title: format!(
                                    "Headless daemon {} heartbeat stale ({}s > {}s)",
                                    d.name, age, d.max_heartbeat_age_secs
                                ),
                                origin: redact_origin(origin, r),
                                source: "headless-probe".to_string(),
                                evidence: vec![
                                    ("daemon".to_string(), r.redact(&d.name)),
                                    ("heartbeat_age_secs".to_string(), age.to_string()),
                                ],
                                severity: Severity::Warn,
                                finding_code: format!("headless-daemon-stale:{}", d.name),
                                auto_fixable: !protected,
                                quiet: false,
                                no_hooks: false,
                            });
                        }
                    }
                }
            }
        }

        // 3. Bubblewrap sandbox check (CE+ least-privilege requirement)
        if !self.input.bwrap_sandbox_available {
            events.push(ProblemEvent {
                fp: fingerprint("health", "bwrap-sandbox", "unavailable"),
                os: OsKind::Headless,
                kind: "health".to_string(),
                subject: "bwrap-sandbox".to_string(),
                unit: String::new(),
                title: "Bubblewrap sandbox (bwrap) unavailable on headless node".to_string(),
                origin: OriginInfo {
                    origin: "osmund".to_string(),
                    component: "osmund-headless".to_string(),
                    path: String::new(),
                    package: "osmund-headless".to_string(),
                },
                source: "headless-probe".to_string(),
                evidence: vec![("control".to_string(), "LeastPrivilegeSandbox".to_string())],
                severity: Severity::Error,
                finding_code: "headless-sandbox-missing".to_string(),
                auto_fixable: false,
                quiet: false,
                no_hooks: false,
            });
        }

        // 4. Disk pressure
        if self.input.disk_used_percent >= 90 {
            let sev = if self.input.disk_used_percent >= 97 {
                Severity::Critical
            } else {
                Severity::Warn
            };
            events.push(ProblemEvent {
                fp: fingerprint("health", "disk-space", "high-usage"),
                os: OsKind::Headless,
                kind: "health".to_string(),
                subject: "disk-space".to_string(),
                unit: String::new(),
                title: format!(
                    "Headless root filesystem is {}% full",
                    self.input.disk_used_percent
                ),
                origin: OriginInfo {
                    origin: "osmund".to_string(),
                    component: "osmund-headless".to_string(),
                    path: String::new(),
                    package: String::new(),
                },
                source: "headless-probe".to_string(),
                evidence: vec![(
                    "disk_used_percent".to_string(),
                    self.input.disk_used_percent.to_string(),
                )],
                severity: sev,
                finding_code: "headless-disk-full".to_string(),
                auto_fixable: false,
                quiet: false,
                no_hooks: false,
            });
        }

        // 5. Kernel OOM-killer detection
        let klow = self.input.kernel_log_excerpt.to_ascii_lowercase();
        if klow.contains("out of memory: killed process") || klow.contains("oom-killer") {
            let (excerpt, _) = cap_lines(&r.redact(&self.input.kernel_log_excerpt), 15, 1800);
            events.push(ProblemEvent {
                fp: fingerprint("crash", "kernel-oom", "oom-kill"),
                os: OsKind::Headless,
                kind: "crash".to_string(),
                subject: "kernel-oom".to_string(),
                unit: String::new(),
                title: "Kernel OOM killer terminated a headless process".to_string(),
                origin: OriginInfo {
                    origin: "osmund".to_string(),
                    component: "osmund-headless".to_string(),
                    path: String::new(),
                    package: String::new(),
                },
                source: "headless-probe".to_string(),
                evidence: vec![("log".to_string(), excerpt)],
                severity: Severity::Critical,
                finding_code: "headless-oom-kill".to_string(),
                auto_fixable: false,
                quiet: false,
                no_hooks: false,
            });
        }

        // 6. Stale runtime state / lock files
        for stale in &self.input.stale_runtime_files {
            if stale.trim().is_empty() {
                continue;
            }
            let base = basename(stale);
            events.push(ProblemEvent {
                fp: fingerprint("health", &base, "stale-runtime-file"),
                os: OsKind::Headless,
                kind: "health".to_string(),
                subject: base.clone(),
                unit: String::new(),
                title: format!("Stale runtime state file: {}", r.redact(stale)),
                origin: OriginInfo {
                    origin: "osmund".to_string(),
                    component: "osmund-headless".to_string(),
                    path: r.redact(stale),
                    package: "osmund-headless".to_string(),
                },
                source: "headless-probe".to_string(),
                evidence: vec![("file".to_string(), r.redact(stale))],
                severity: Severity::Warn,
                finding_code: format!("headless-stale-file:{base}"),
                auto_fixable: true,
                quiet: false,
                no_hooks: false,
            });
        }

        events
    }
}

impl DoctorProbe for HeadlessDaemonProbe {
    fn probe_name(&self) -> &'static str {
        "headless-daemon-health"
    }

    fn run(&self) -> Vec<DoctorFinding> {
        self.collect_events()
            .into_iter()
            .map(|ev| ev.to_finding())
            .collect()
    }
}

fn redact_origin(mut o: OriginInfo, r: &Redactor) -> OriginInfo {
    o.origin = r.redact(&o.origin);
    o.component = r.redact(&o.component);
    o.path = r.redact(&o.path);
    o.package = r.redact(&o.package);
    o
}

// --------------------------------------------------------------------------- Live read-only collectors

/// Detect the current host OS kind (`Windows`, `Headless` when no display session is present
/// on Linux and `OSMUND_HEADLESS=1`, else `Linux`).
pub fn detect_host_os() -> OsKind {
    if cfg!(windows) {
        OsKind::Windows
    } else if std::env::var("OSMUND_HEADLESS")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false)
    {
        OsKind::Headless
    } else {
        OsKind::Linux
    }
}

/// Run a read-only system command safely, returning stdout (or empty string if missing/failed).
pub fn run_readonly_command(argv: &[&str]) -> String {
    let Some((prog, args)) = argv.split_first() else {
        return String::new();
    };
    match std::process::Command::new(prog).args(args).output() {
        Ok(out) => String::from_utf8_lossy(&out.stdout).into_owned(),
        Err(_) => String::new(),
    }
}

impl LinuxSystemdProbe {
    /// Collect live read-only systemd failed units and recent coredumpctl summaries on Linux.
    pub fn collect_live(redactor: Redactor) -> Self {
        let self_uid = run_readonly_command(&["id", "-u"])
            .trim()
            .parse::<u32>()
            .unwrap_or(1000);
        let coredump_available = [
            "/usr/lib/systemd/systemd-coredump",
            "/lib/systemd/systemd-coredump",
        ]
        .iter()
        .any(|p| std::path::Path::new(p).exists());
        let failed_user = run_readonly_command(&[
            "systemctl",
            "--user",
            "--failed",
            "--no-legend",
            "--plain",
            "--no-pager",
        ]);
        let failed_system = run_readonly_command(&[
            "systemctl",
            "--failed",
            "--no-legend",
            "--plain",
            "--no-pager",
        ]);
        let coredumpctl = if coredump_available {
            run_readonly_command(&["coredumpctl", "list", "--no-legend", "--no-pager", "-n", "10"])
        } else {
            String::new()
        };
        Self::new(LinuxProbeInput {
            self_uid,
            coredump_available,
            failed_user_units_output: failed_user,
            failed_system_units_output: failed_system,
            journal_json_lines: Vec::new(),
            coredumpctl_output: coredumpctl,
            redactor,
        })
    }
}

impl WindowsEventLogProbe {
    /// Collect live read-only Windows Event Log crash/service events on Windows
    /// (returns an empty probe safely on non-Windows hosts).
    pub fn collect_live(redactor: Redactor) -> Self {
        if !cfg!(windows) {
            return Self::new(Vec::new(), redactor);
        }
        let script = "Get-WinEvent -FilterHashtable @{LogName='Application','System'; Level=1,2; StartTime=(Get-Date).AddHours(-24)} -MaxEvents 25 -ErrorAction SilentlyContinue | Select-Object LogName,ProviderName,Id,LevelDisplayName,TimeCreated,Message | ConvertTo-Json -Depth 3";
        let raw = run_readonly_command(&[
            "powershell.exe",
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            script,
        ]);
        Self::from_powershell_json(&raw, redactor.clone()).unwrap_or_else(|_| Self::new(Vec::new(), redactor))
    }
}

impl HeadlessDaemonProbe {
    /// Collect live read-only headless node metrics (`/proc/meminfo`, `bwrap`, systemd daemons).
    pub fn collect_live(daemons_to_check: &[&str], redactor: Redactor) -> Self {
        let (total_mb, idle_mb) = read_proc_meminfo_mb().unwrap_or((2048, 0));
        let bwrap_ok = !run_readonly_command(&["bwrap", "--version"]).trim().is_empty();
        let mut daemons = Vec::new();
        for &unit in daemons_to_check {
            let active = run_readonly_command(&["systemctl", "is-active", unit]);
            let state = match active.trim() {
                "active" => DaemonState::Active,
                "failed" => DaemonState::Failed,
                _ => DaemonState::Inactive,
            };
            daemons.push(HeadlessDaemonStatus {
                name: unit.to_string(),
                state,
                restart_count: 0,
                last_heartbeat_age_secs: None,
                max_heartbeat_age_secs: 60,
            });
        }
        Self::new(HeadlessHealthInput {
            idle_ram_mb: idle_mb,
            total_ram_mb: total_mb,
            disk_used_percent: 0,
            bwrap_sandbox_available: bwrap_ok,
            daemons,
            kernel_log_excerpt: String::new(),
            stale_runtime_files: Vec::new(),
            redactor,
        })
    }
}

fn read_proc_meminfo_mb() -> Option<(u64, u64)> {
    let text = std::fs::read_to_string("/proc/meminfo").ok()?;
    let mut total_kb = 0u64;
    let mut avail_kb = 0u64;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("MemTotal:") {
            total_kb = rest.split_whitespace().next()?.parse().ok()?;
        } else if let Some(rest) = line.strip_prefix("MemAvailable:") {
            avail_kb = rest.split_whitespace().next()?.parse().ok()?;
        }
    }
    if total_kb == 0 {
        return None;
    }
    let used_mb = total_kb.saturating_sub(avail_kb) / 1024;
    Some((total_kb / 1024, used_mb))
}

// --------------------------------------------------------------------------- Linux Boot & Sleep/Lid Probes (PR #31 integration)

pub const SLEEP_SHORT_SECS: f64 = 600.0;
pub const SLEEP_DEEP_GOOD_SHARE: f64 = 0.80;
pub const SLEEP_SHALLOW_BAD_SHARE: f64 = 0.50;
pub const SLEEP_DRAIN_WARN_PCT_HR: f64 = 0.8;
pub const SLEEP_DRAIN_ERROR_PCT_HR: f64 = 1.5;
pub const BOOT_WARN_SECS: f64 = 20.0;
pub const BOOT_ERROR_SECS: f64 = 45.0;
pub const OSMUND_SLEEP_HISTORY_PATH: &str = "/var/lib/osmund/sleep/history.json";
pub const LEGACY_OBUNTU_SLEEP_HISTORY_PATH: &str = "/var/lib/obuntu/sleep/history.json";
pub const OSMUND_LIDWAIT_LOCK_PATH: &str = "/run/osmund/lidwait.lock";
pub const LEGACY_OBUNTU_LIDWAIT_LOCK_PATH: &str = "/run/obuntu/lidwait.lock";

/// Snapshot of Linux boot optimization posture (from `osmund-boot-optimize status --json`,
/// with read-only legacy fallback to `obuntu-boot-optimize status --json`).
#[derive(Debug, Clone, Default)]
pub struct LinuxBootInput {
    pub is_live_or_container: bool,
    pub uses_network_boot: bool,
    pub keep_generic_initrd: bool,
    pub hostonly_dropin_present: bool,
    pub fastboot_dropin_present: bool,
    pub boot_automount_configured: bool,
    pub no_crashkernel_present: bool,
    pub lazy_iscsi_present: bool,
    pub total_boot_secs: Option<f64>,
}

/// Probe auditing OSmund Linux boot speed optimizations (dracut hostonly/fastboot,
/// on-demand `/boot` automount, crashkernel skip, lazy iSCSI, and `systemd-analyze` timing).
#[derive(Debug, Clone)]
pub struct LinuxBootHealthProbe {
    input: LinuxBootInput,
}

impl LinuxBootHealthProbe {
    pub fn new(input: LinuxBootInput) -> Self {
        Self { input }
    }

    /// Parse JSON emitted by `osmund-boot-optimize status --json` (or legacy `obuntu-boot-optimize status --json`).
    pub fn from_status_json(json_text: &str) -> Result<Self, String> {
        let parsed = parse_json(json_text.trim()).map_err(|e| e.to_string())?;
        let Some(obj) = parsed.as_object() else {
            return Err("expected JSON object from boot-optimize status".to_string());
        };
        let is_live = obj
            .get_str("skip_reason")
            .is_some_and(|s| !s.trim().is_empty())
            || obj.get_bool("is_live_or_container").unwrap_or(false);
        let net_boot = obj.get_bool("uses_network_boot").unwrap_or(false);
        let keep_generic = obj.get_bool("keep_generic_initrd").unwrap_or(false);
        let hostonly = obj
            .get_bool("hostonly_dropin")
            .or_else(|| obj.get_bool("hostonly"))
            .unwrap_or(false);
        let fastboot = obj
            .get_bool("fastboot_dropin")
            .or_else(|| obj.get_bool("fastboot"))
            .unwrap_or(false);
        let automount = obj
            .get_bool("boot_automount")
            .or_else(|| obj.get_bool("automount"))
            .unwrap_or(false);
        let no_crashkernel = obj.get_bool("no_crashkernel").unwrap_or(true);
        let lazy_iscsi = obj.get_bool("lazy_iscsi").unwrap_or(true);
        let total_boot_secs = obj.get_f64("total_boot_secs");

        Ok(Self::new(LinuxBootInput {
            is_live_or_container: is_live,
            uses_network_boot: net_boot,
            keep_generic_initrd: keep_generic,
            hostonly_dropin_present: hostonly,
            fastboot_dropin_present: fastboot,
            boot_automount_configured: automount,
            no_crashkernel_present: no_crashkernel,
            lazy_iscsi_present: lazy_iscsi,
            total_boot_secs,
        }))
    }

    /// Collect live read-only Linux boot status, preferring `osmund-boot-optimize` with
    /// legacy `obuntu-boot-optimize` read-only fallback. Returns an inert probe (0 findings)
    /// when neither tool is installed so non-OSmund hosts never emit false positives.
    pub fn collect_live() -> Self {
        let primary = run_readonly_command(&["osmund-boot-optimize", "status", "--json"]);
        let raw = if primary.trim().is_empty() {
            run_readonly_command(&["obuntu-boot-optimize", "status", "--json"])
        } else {
            primary
        };
        if raw.trim().is_empty() {
            return Self::new(LinuxBootInput {
                is_live_or_container: true,
                ..Default::default()
            });
        }
        Self::from_status_json(&raw).unwrap_or_else(|_| {
            Self::new(LinuxBootInput {
                is_live_or_container: true,
                ..Default::default()
            })
        })
    }

    pub fn collect_events(&self) -> Vec<ProblemEvent> {
        let mut events = Vec::new();
        let i = &self.input;
        let eligible_for_apply =
            !i.is_live_or_container && !i.uses_network_boot && !i.keep_generic_initrd;

        if eligible_for_apply && (!i.hostonly_dropin_present || !i.boot_automount_configured) {
            let mut missing = Vec::new();
            if !i.hostonly_dropin_present {
                missing.push("dracut hostonly drop-in");
            }
            if !i.boot_automount_configured {
                missing.push("/boot on-demand automount");
            }
            let summary = format!(
                "Linux boot optimization not applied (missing: {})",
                missing.join(", ")
            );
            events.push(ProblemEvent {
                fp: fingerprint("health", "linux-boot-optimize", "unoptimized"),
                os: OsKind::Linux,
                kind: "health".to_string(),
                subject: "linux-boot-optimize".to_string(),
                unit: String::new(),
                title: summary,
                origin: OriginInfo {
                    origin: "osmund".to_string(),
                    component: "osmund-boot-optimize".to_string(),
                    path: "/usr/local/bin/osmund-boot-optimize".to_string(),
                    package: "osmund-core".to_string(),
                },
                source: "boot-probe".to_string(),
                evidence: vec![
                    ("hostonly".to_string(), i.hostonly_dropin_present.to_string()),
                    (
                        "boot_automount".to_string(),
                        i.boot_automount_configured.to_string(),
                    ),
                ],
                severity: Severity::Info,
                finding_code: "linux-boot-unoptimized".to_string(),
                auto_fixable: true,
                quiet: true,
                no_hooks: true,
            });
        }

        if let Some(secs) = i.total_boot_secs {
            if secs > BOOT_WARN_SECS {
                let sev = if secs > BOOT_ERROR_SECS {
                    Severity::Error
                } else {
                    Severity::Warn
                };
                events.push(ProblemEvent {
                    fp: fingerprint("health", "linux-boot-time", "slow-boot"),
                    os: OsKind::Linux,
                    kind: "health".to_string(),
                    subject: "linux-boot-time".to_string(),
                    unit: String::new(),
                    title: format!("Slow Linux boot time detected ({secs:.1}s)"),
                    origin: OriginInfo {
                        origin: "osmund".to_string(),
                        component: "osmund-boot-optimize".to_string(),
                        path: String::new(),
                        package: "osmund-core".to_string(),
                    },
                    source: "boot-probe".to_string(),
                    evidence: vec![("total_boot_secs".to_string(), format!("{secs:.1}"))],
                    severity: sev,
                    finding_code: "linux-boot-slow".to_string(),
                    auto_fixable: eligible_for_apply
                        && (!i.hostonly_dropin_present || !i.boot_automount_configured),
                    quiet: false,
                    no_hooks: false,
                });
            }
        }

        events
    }
}

impl DoctorProbe for LinuxBootHealthProbe {
    fn probe_name(&self) -> &'static str {
        "linux-boot-optimize"
    }

    fn run(&self) -> Vec<DoctorFinding> {
        self.collect_events()
            .into_iter()
            .map(|e| e.to_finding())
            .collect()
    }
}

/// One measured suspend cycle (matching PR #31's `sleepcheck.py` history format).
#[derive(Debug, Clone, PartialEq)]
pub struct SleepMeasurement {
    pub mode: String,
    pub duration_secs: f64,
    pub ac_plugged: bool,
    pub deep_share: Option<f64>,
    pub drain_pct_per_hour: Option<f64>,
    pub usb_devices: Vec<String>,
}

/// Snapshot of Linux laptop sleep-drain measurements and lid-switch suspend health.
#[derive(Debug, Clone, Default)]
pub struct LinuxSleepLidInput {
    pub recent_sleeps: Vec<SleepMeasurement>,
    pub lid_polkit_rule_present: bool,
    pub stale_lidwait_lock: Option<String>,
    pub redactor: Redactor,
}

/// Probe diagnosing shallow S0ix/s2idle sleep, heavy overnight battery drain, USB wakeup
/// culprits, missing lid-switch polkit policy, and stale `lidwait` lock files.
#[derive(Debug, Clone)]
pub struct LinuxSleepLidProbe {
    input: LinuxSleepLidInput,
}

impl LinuxSleepLidProbe {
    pub fn new(input: LinuxSleepLidInput) -> Self {
        Self { input }
    }

    /// Parse `/var/lib/osmund/sleep/history.json` (with read-only fallback to `/var/lib/obuntu/sleep/history.json`).
    pub fn parse_sleep_history_json(json_text: &str) -> Result<Vec<SleepMeasurement>, String> {
        let parsed = parse_json(json_text.trim()).map_err(|e| e.to_string())?;
        let Some(arr) = parsed.as_array() else {
            return Err("expected JSON array in sleep history".to_string());
        };
        let mut out = Vec::with_capacity(arr.len());
        for item in arr {
            let Some(obj) = item.as_object() else {
                continue;
            };
            let usb = obj
                .get_array("usb")
                .map(|u| {
                    u.iter()
                        .filter_map(JsonValue::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            out.push(SleepMeasurement {
                mode: obj.get_str("mode").unwrap_or("s2idle").to_string(),
                duration_secs: obj
                    .get_f64("duration")
                    .or_else(|| obj.get_f64("duration_secs"))
                    .unwrap_or(0.0),
                ac_plugged: obj.get_bool("ac").unwrap_or(false),
                deep_share: obj.get_f64("deep_share").or_else(|| obj.get_f64("hw_share")),
                drain_pct_per_hour: obj
                    .get_f64("drain_pct_hr")
                    .or_else(|| obj.get_f64("pct_per_hour")),
                usb_devices: usb,
            });
        }
        Ok(out)
    }

    /// Collect live read-only Linux sleep/lid state from primary `/var/lib/osmund` & `/run/osmund`
    /// paths, falling back read-only to legacy `/var/lib/obuntu` & `/run/obuntu` paths.
    pub fn collect_live(redactor: Redactor) -> Self {
        let hist_raw = std::fs::read_to_string(OSMUND_SLEEP_HISTORY_PATH)
            .or_else(|_| std::fs::read_to_string(LEGACY_OBUNTU_SLEEP_HISTORY_PATH))
            .unwrap_or_default();
        let recent_sleeps = Self::parse_sleep_history_json(&hist_raw).unwrap_or_default();
        let lid_polkit_rule_present = [
            "/etc/polkit-1/rules.d/50-osmund-lid.rules",
            "/etc/polkit-1/rules.d/50-obuntu-lid.rules",
        ]
        .iter()
        .any(|p| std::path::Path::new(p).exists());
        let stale_lidwait_lock = [OSMUND_LIDWAIT_LOCK_PATH, LEGACY_OBUNTU_LIDWAIT_LOCK_PATH]
            .iter()
            .find(|p| std::path::Path::new(p).exists())
            .map(|p| (*p).to_string());
        Self::new(LinuxSleepLidInput {
            recent_sleeps,
            lid_polkit_rule_present,
            stale_lidwait_lock,
            redactor,
        })
    }

    pub fn collect_events(&self) -> Vec<ProblemEvent> {
        let mut events = Vec::new();
        let r = &self.input.redactor;

        // Inspect most recent non-AC sleep >= 10 minutes
        if let Some(last) = self
            .input
            .recent_sleeps
            .iter()
            .rev()
            .find(|s| !s.ac_plugged && s.duration_secs >= SLEEP_SHORT_SECS)
        {
            let usb_note = if last.usb_devices.is_empty() {
                String::new()
            } else {
                format!(" (USB attached: {})", last.usb_devices.join(", "))
            };
            if let Some(share) = last.deep_share {
                if share < SLEEP_DEEP_GOOD_SHARE {
                    let sev = if share < SLEEP_SHALLOW_BAD_SHARE {
                        Severity::Error
                    } else {
                        Severity::Warn
                    };
                    events.push(ProblemEvent {
                        fp: fingerprint("health", "linux-sleep-depth", &last.mode),
                        os: OsKind::Linux,
                        kind: "health".to_string(),
                        subject: "linux-sleep".to_string(),
                        unit: String::new(),
                        title: format!(
                            "Shallow {} sleep detected ({:.0}% deep state){}",
                            last.mode,
                            share * 100.0,
                            r.redact(&usb_note)
                        ),
                        origin: OriginInfo {
                            origin: "osmund".to_string(),
                            component: "osmund-sleep".to_string(),
                            path: "/usr/local/bin/osmund-sleep".to_string(),
                            package: "osmund-core".to_string(),
                        },
                        source: "sleep-probe".to_string(),
                        evidence: vec![
                            ("mode".to_string(), last.mode.clone()),
                            ("deep_share".to_string(), format!("{share:.2}")),
                            ("usb".to_string(), r.redact(&last.usb_devices.join(", "))),
                        ],
                        severity: sev,
                        finding_code: "linux-sleep-shallow".to_string(),
                        auto_fixable: false,
                        quiet: false,
                        no_hooks: false,
                    });
                }
            }

            if let Some(drain) = last.drain_pct_per_hour {
                if drain >= SLEEP_DRAIN_WARN_PCT_HR {
                    let sev = if drain >= SLEEP_DRAIN_ERROR_PCT_HR {
                        Severity::Error
                    } else {
                        Severity::Warn
                    };
                    events.push(ProblemEvent {
                        fp: fingerprint("health", "linux-sleep-drain", &last.mode),
                        os: OsKind::Linux,
                        kind: "health".to_string(),
                        subject: "linux-sleep".to_string(),
                        unit: String::new(),
                        title: format!(
                            "High sleep battery drain ({drain:.1}%/hr in {}){}",
                            last.mode,
                            r.redact(&usb_note)
                        ),
                        origin: OriginInfo {
                            origin: "osmund".to_string(),
                            component: "osmund-sleep".to_string(),
                            path: "/usr/local/bin/osmund-sleep".to_string(),
                            package: "osmund-core".to_string(),
                        },
                        source: "sleep-probe".to_string(),
                        evidence: vec![
                            ("mode".to_string(), last.mode.clone()),
                            ("drain_pct_hr".to_string(), format!("{drain:.2}")),
                            ("usb".to_string(), r.redact(&last.usb_devices.join(", "))),
                        ],
                        severity: sev,
                        finding_code: "linux-sleep-drain".to_string(),
                        auto_fixable: false,
                        quiet: false,
                        no_hooks: false,
                    });
                }
            }
        }

        if let Some(ref lock) = self.input.stale_lidwait_lock {
            if !lock.trim().is_empty() {
                events.push(ProblemEvent {
                    fp: fingerprint("health", "linux-lidwait-lock", "stale"),
                    os: OsKind::Linux,
                    kind: "health".to_string(),
                    subject: "osmund-lid".to_string(),
                    unit: String::new(),
                    title: format!("Stale lid-suspend wait state: {}", r.redact(lock)),
                    origin: OriginInfo {
                        origin: "osmund".to_string(),
                        component: "osmund-lid".to_string(),
                        path: "/usr/local/bin/osmund-lid".to_string(),
                        package: "osmund-core".to_string(),
                    },
                    source: "lid-probe".to_string(),
                    evidence: vec![("file".to_string(), r.redact(lock))],
                    severity: Severity::Warn,
                    finding_code: "linux-lid-stale-lock".to_string(),
                    auto_fixable: true,
                    quiet: false,
                    no_hooks: false,
                });
            }
        }

        events
    }
}

impl DoctorProbe for LinuxSleepLidProbe {
    fn probe_name(&self) -> &'static str {
        "linux-sleep-lid-health"
    }

    fn run(&self) -> Vec<DoctorFinding> {
        self.collect_events()
            .into_iter()
            .map(|e| e.to_finding())
            .collect()
    }
}
