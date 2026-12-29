//! Redacted cross-OS diagnostic context pack (`ContextPack`) and local-first AI explanation
//! preview/gating for OSmund Doctor.
//!
//! Every section is redacted and bounded (`CAP_TOTAL = 9000` chars). Nothing leaves the
//! machine unless the user explicitly approves a preview. AI responses are words-only and
//! never executed as commands.

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use osmund_core::OsKind;

use crate::json::{JsonObject, JsonValue};
use crate::playbooks::{is_valid_linux_unit, is_valid_pkg_name, is_valid_windows_service};
use crate::redact::{cap_lines, tail_chars, take_chars, Redactor};
use crate::store::{now_unix_f64, ProblemStore};

pub const CAP_TOTAL: usize = 9_000;
pub const AI_CAP_TOTAL: usize = 8_000;
pub const APT_HISTORY_PATH: &str = "/var/log/apt/history.log";
pub const OSMUND_RELEASE_PATH: &str = "/etc/osmund/release";
pub const OBUNTU_RELEASE_PATH: &str = "/etc/obuntu/release";
pub const OS_RELEASE_PATH: &str = "/etc/os-release";
pub const RECENT_DAYS: f64 = 3.0;

pub const AI_SYSTEM_PROMPT: &str = "You are OSmund Doctor (cross-OS diagnostics for Linux, Windows, and Headless). \
Something went wrong on this machine. Explain the most likely cause in plain words (2-4 sentences), \
state your confidence, and suggest safe next steps. Prefer OSmund's own actions; never suggest a \
destructive command. If a known fix playbook is listed, say whether it fits. Names, addresses, and \
tokens were redacted on purpose.";

/// Injectable read-only command runner (`argv -> stdout`).
pub type CommandRunner<'a> = &'a dyn Fn(&[&str]) -> String;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextSection {
    pub name: String,
    pub text: String,
}

impl ContextSection {
    pub fn to_json(&self) -> JsonValue {
        let mut o = JsonObject::new();
        o.insert("name", JsonValue::from(self.name.as_str()));
        o.insert("text", JsonValue::from(self.text.as_str()));
        JsonValue::Object(o)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageUpgrade {
    pub pkg: String,
    pub old: String,
    pub new: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PackageChange {
    pub ts: f64,
    pub date: String,
    pub command: String,
    pub upgraded: Vec<PackageUpgrade>,
    pub installed: Vec<String>,
    pub removed: Vec<String>,
}

/// Structured facts extracted during context building (feeds deterministic playbook rules).
#[derive(Debug, Clone, Default)]
pub struct ContextFacts {
    pub os: Option<OsKind>,
    pub kind: String,
    pub unit: String,
    pub scope: String,
    pub origin: String,
    pub package: String,
    pub subject: String,
    pub signal: String,
    pub executable: String,
    pub unit_state: Option<HashMap<String, String>>,
    pub log_text: String,
    pub recent_changes: Vec<PackageChange>,
    pub versions: Vec<(String, String)>,
}

#[derive(Debug, Clone, Default)]
pub struct DiagnosticContext {
    pub sections: Vec<ContextSection>,
    pub facts: ContextFacts,
}

impl DiagnosticContext {
    pub fn sections_json(&self) -> JsonValue {
        JsonValue::Array(self.sections.iter().map(ContextSection::to_json).collect())
    }

    pub fn render_markdown(&self) -> String {
        render_sections(&self.sections)
    }
}

pub fn render_sections(sections: &[ContextSection]) -> String {
    sections
        .iter()
        .map(|s| format!("## {}\n{}", s.name, s.text))
        .collect::<Vec<_>>()
        .join("\n\n")
}

pub fn render_sections_json(sections: &JsonValue) -> String {
    let Some(arr) = sections.as_array() else {
        return String::new();
    };
    arr.iter()
        .filter_map(JsonValue::as_object)
        .map(|o| {
            format!(
                "## {}\n{}",
                o.get_str("name").unwrap_or(""),
                o.get_str("text").unwrap_or("")
            )
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

// --------------------------------------------------------------------------- Pure-Rust UTC date math (zero unsafe)

/// Convert UTC calendar `(year, month 1..=12, day 1..=31, hour, min, sec)` to Unix epoch seconds
/// using Howard Hinnant's civil-to-days algorithm.
pub fn utc_datetime_to_unix(
    year: i32,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
    second: u32,
) -> Option<f64> {
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 60
    {
        return None;
    }
    let y = i64::from(year) - i64::from(month <= 2);
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400; // [0, 399]
    let m = i64::from(month);
    let d = i64::from(day);
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1; // [0, 365]
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy; // [0, 146096]
    let days_since_epoch = era * 146_097 + doe - 719_468;
    let secs = days_since_epoch * 86_400
        + i64::from(hour) * 3_600
        + i64::from(minute) * 60
        + i64::from(second);
    Some(secs as f64)
}

/// Format Unix epoch seconds as `YYYY-MM-DD HH:MM` UTC (zero `libc`, deterministic across timezones).
pub fn format_utc_ymd_hm(ts: f64) -> String {
    if !ts.is_finite() || ts <= 0.0 {
        return "unknown".to_string();
    }
    let total_secs = ts as i64;
    let days = total_secs.div_euclid(86_400);
    let rem = total_secs.rem_euclid(86_400);
    let hour = rem / 3_600;
    let minute = (rem % 3_600) / 60;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    let year = y + i64::from(m <= 2);
    format!("{year:04}-{m:02}-{d:02} {hour:02}:{minute:02} UTC")
}

/// Parse `YYYY-MM-DD HH:MM:SS` (including APT's double-space `YYYY-MM-DD  HH:MM:SS`
/// and ISO-8601 `YYYY-MM-DDTHH:MM:SS[Z]`) into Unix seconds.
pub fn parse_iso_datetime(s: &str) -> Option<f64> {
    let trimmed = s.trim();
    if trimmed.len() < 19 {
        return None;
    }
    let (date_part, rest) = if let Some((d, t)) = trimmed.split_once('T') {
        (d, t)
    } else {
        let mut parts = trimmed.split_whitespace();
        (parts.next()?, parts.next()?)
    };
    let db = date_part.as_bytes();
    let tb = rest.as_bytes();
    if db.len() != 10 || db[4] != b'-' || db[7] != b'-' {
        return None;
    }
    if tb.len() < 8 || tb[2] != b':' || tb[5] != b':' {
        return None;
    }
    let y: i32 = date_part[0..4].parse().ok()?;
    let mo: u32 = date_part[5..7].parse().ok()?;
    let d: u32 = date_part[8..10].parse().ok()?;
    let h: u32 = rest[0..2].parse().ok()?;
    let mi: u32 = rest[3..5].parse().ok()?;
    let sec: u32 = rest[6..8].parse().ok()?;
    utc_datetime_to_unix(y, mo, d, h, mi, sec)
}

// --------------------------------------------------------------------------- Collectors

/// Extract signal, command line, executable, and top 14 crashing-thread frames from `coredumpctl info`.
pub fn collect_coredump_backtrace(pid: &str, run: CommandRunner<'_>) -> String {
    if pid.is_empty() || pid.len() > 9 || !pid.bytes().all(|b| b.is_ascii_digit()) {
        return String::new();
    }
    let txt = run(&["coredumpctl", "info", pid, "--no-pager"]);
    let mut keep = Vec::new();
    let mut frames = 0usize;
    let mut in_trace = false;
    for line in txt.lines() {
        let s = line.trim();
        if s.starts_with("Signal:")
            || s.starts_with("Command Line:")
            || s.starts_with("Executable:")
        {
            keep.push(s.to_string());
        } else if s.starts_with("Stack trace of thread") {
            if frames > 0 {
                break;
            }
            in_trace = true;
            keep.push(s.to_string());
        } else if in_trace
            && s.starts_with('#')
            && s[1..].bytes().next().is_some_and(|b| b.is_ascii_digit())
        {
            if frames < 14 {
                keep.push(s.to_string());
            }
            frames += 1;
        }
    }
    keep.join("\n")
}

/// Parse recent APT upgrades/installs/removals from `/var/log/apt/history.log`.
pub fn parse_apt_history(text: &str, now_unix: f64, days: f64) -> Vec<PackageChange> {
    let mut out = Vec::new();
    for block in text.split("\n\n") {
        let mut fields: HashMap<String, String> = HashMap::new();
        for line in block.trim().lines() {
            if let Some((k, v)) = line.split_once(": ") {
                fields.insert(k.trim().to_string(), v.trim().to_string());
            }
        }
        let Some(start) = fields.get("Start-Date") else {
            continue;
        };
        let Some(ts) = parse_iso_datetime(start) else {
            continue;
        };
        if now_unix - ts > days * 86_400.0 || ts > now_unix + 3_600.0 {
            continue;
        }
        let upgraded = fields
            .get("Upgrade")
            .map(|s| parse_apt_upgrades(s))
            .unwrap_or_default();
        let installed = fields
            .get("Install")
            .map(|s| parse_apt_pkg_list(s))
            .unwrap_or_default();
        let removed = fields
            .get("Remove")
            .map(|s| parse_apt_pkg_list(s))
            .unwrap_or_default();
        out.push(PackageChange {
            ts,
            date: start.clone(),
            command: fields.get("Commandline").cloned().unwrap_or_default(),
            upgraded,
            installed,
            removed,
        });
    }
    out
}

pub fn recent_apt_changes(history_path: &Path, now_unix: Option<f64>, days: f64) -> Vec<PackageChange> {
    let now = now_unix.filter(|t| *t > 0.0).unwrap_or_else(now_unix_f64);
    let Ok(bytes) = fs::read(history_path) else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&bytes);
    parse_apt_history(&text, now, days)
}

fn parse_apt_upgrades(raw: &str) -> Vec<PackageUpgrade> {
    let mut out = Vec::new();
    let mut rest = raw.trim();
    while !rest.is_empty() {
        let Some(open) = rest.find(" (") else {
            break;
        };
        let pkg_full = rest[..open].trim().trim_start_matches(',').trim();
        let after_open = &rest[open + 2..];
        let Some(close) = after_open.find(')') else {
            break;
        };
        let inside = &after_open[..close];
        if let Some((old, new)) = inside.split_once(", ") {
            let pkg = pkg_full.split(':').next().unwrap_or("").trim();
            if !pkg.is_empty() && !old.trim().is_empty() && !new.trim().is_empty() {
                out.push(PackageUpgrade {
                    pkg: pkg.to_string(),
                    old: old.trim().to_string(),
                    new: new.trim().to_string(),
                });
            }
        }
        rest = after_open[close + 1..].trim_start_matches(',').trim();
    }
    out
}

fn parse_apt_pkg_list(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = raw.trim();
    while !rest.is_empty() && out.len() < 8 {
        let Some(open) = rest.find(" (") else {
            break;
        };
        let pkg_full = rest[..open].trim().trim_start_matches(',').trim();
        let pkg = pkg_full.split(':').next().unwrap_or("").trim();
        if !pkg.is_empty() {
            out.push(pkg.to_string());
        }
        let after_open = &rest[open + 2..];
        let Some(close) = after_open.find(')') else {
            break;
        };
        rest = after_open[close + 1..].trim_start_matches(',').trim();
    }
    out
}

/// Collect OS, kernel, and package version metadata safely across Linux, Windows, and Headless.
pub fn collect_versions(
    os: OsKind,
    package: &str,
    run: CommandRunner<'_>,
    release_path: &Path,
) -> Vec<(String, String)> {
    let mut versions = Vec::new();
    match os {
        OsKind::Windows => {
            versions.push(("OS".to_string(), "OSmund Windows".to_string()));
            let build = run(&["cmd.exe", "/C", "ver"]).trim().to_string();
            if !build.is_empty() {
                versions.push(("Windows".to_string(), build));
            }
            if !package.is_empty() {
                versions.push(("Component".to_string(), package.to_string()));
            }
        }
        OsKind::Linux | OsKind::Headless => {
            let mut rel = HashMap::new();
            for candidate in [
                release_path,
                Path::new(OBUNTU_RELEASE_PATH),
                Path::new(OS_RELEASE_PATH),
            ] {
                if let Ok(text) = fs::read_to_string(candidate) {
                    for line in text.lines() {
                        if let Some((k, v)) = line.split_once('=') {
                            let val = v.trim().trim_matches('"').trim_matches('\'').to_string();
                            rel.entry(k.trim().to_string()).or_insert(val);
                        }
                    }
                    if !rel.is_empty() {
                        break;
                    }
                }
            }
            let osmund_ver = rel
                .get("OSMUND_VERSION")
                .or_else(|| rel.get("OBUNTU_VERSION"))
                .or_else(|| rel.get("VERSION_ID"))
                .cloned()
                .unwrap_or_else(|| "0.1.0".to_string());
            let base = rel
                .get("OSMUND_BASE_OS")
                .or_else(|| rel.get("OBUNTU_BASE_OS"))
                .or_else(|| rel.get("PRETTY_NAME"))
                .cloned()
                .unwrap_or_else(|| "Ubuntu 26.04 LTS".to_string());
            versions.push((
                if os == OsKind::Headless {
                    "OSmund Headless".to_string()
                } else {
                    "OSmund".to_string()
                },
                osmund_ver,
            ));
            versions.push(("Base".to_string(), base));
            let kernel = run(&["uname", "-r"]).trim().to_string();
            versions.push((
                "Kernel".to_string(),
                if kernel.is_empty() {
                    "unknown".to_string()
                } else {
                    kernel
                },
            ));
            if !package.is_empty() && is_valid_pkg_name(package) {
                let pv = run(&["dpkg-query", "-W", "-f=${Version}", package])
                    .trim()
                    .to_string();
                if !pv.is_empty() {
                    versions.push((format!("Package {package}"), pv));
                }
            }
        }
    }
    versions
}

pub struct ContextBuildOptions<'a> {
    pub os: OsKind,
    pub history_path: &'a Path,
    pub release_path: &'a Path,
    pub now_unix: Option<f64>,
    pub redactor: &'a Redactor,
}

impl<'a> ContextBuildOptions<'a> {
    pub fn default_for(os: OsKind, redactor: &'a Redactor) -> Self {
        Self {
            os,
            history_path: Path::new(APT_HISTORY_PATH),
            release_path: Path::new(OSMUND_RELEASE_PATH),
            now_unix: None,
            redactor,
        }
    }
}

/// Build a redacted, size-capped [`DiagnosticContext`] for problem `prob`.
pub fn build_context(
    prob: &JsonObject,
    run: CommandRunner<'_>,
    opts: &ContextBuildOptions<'_>,
) -> DiagnosticContext {
    let os = prob
        .get_str("os")
        .and_then(parse_os_kind)
        .unwrap_or(opts.os);
    let empty_obj = JsonObject::new();
    let ev = prob.get_object("evidence").unwrap_or(&empty_obj);
    let org = prob.get_object("origin").unwrap_or(&empty_obj);

    let kind = prob.get_str("kind").unwrap_or("crash").to_string();
    let subject = prob.get_str("subject").unwrap_or("").to_string();
    let unit = prob
        .get_str("unit")
        .filter(|s| !s.is_empty())
        .or_else(|| ev.get_str("unit"))
        .or_else(|| ev.get_str("service"))
        .unwrap_or("")
        .to_string();
    let scope = ev
        .get_str("scope")
        .filter(|s| !s.is_empty())
        .unwrap_or("system")
        .to_string();

    let mut facts = ContextFacts {
        os: Some(os),
        kind: kind.clone(),
        unit: unit.clone(),
        scope: scope.clone(),
        origin: org.get_str("origin").unwrap_or("unknown").to_string(),
        package: org.get_str("package").unwrap_or("").to_string(),
        subject: subject.clone(),
        signal: ev.get_str("signal").unwrap_or("").to_string(),
        executable: ev.get_str("executable").unwrap_or("").to_string(),
        ..Default::default()
    };

    let mut raw_sections: Vec<(String, String)> = Vec::new();
    let count = prob.get_i64("count").unwrap_or(1);
    let comp = org
        .get_str("component")
        .filter(|s| !s.is_empty())
        .unwrap_or(subject.as_str());
    let regressed_note = if prob.get_i64("regressed").unwrap_or(0) > 0 {
        "  (came back after a fix)"
    } else {
        ""
    };
    let owner_desc = match org.get_str("origin").unwrap_or("") {
        "osmund" => "OSmund itself",
        "obuntu" => "OSmund (legacy Obuntu component)",
        _ => "third-party program",
    };
    let pkg_note = if facts.package.is_empty() {
        String::new()
    } else {
        format!(", package {}", facts.package)
    };
    raw_sections.push((
        "Problem".to_string(),
        format!(
            "{}\nos: {os}  kind: {kind}  seen {count}x{regressed_note}\nbelongs to: {owner_desc} ({comp}{pkg_note})",
            prob.get_str("title").unwrap_or("")
        ),
    ));

    let recorded: Vec<String> = ev
        .iter()
        .filter(|(k, v)| *k != "log" && v.is_truthy())
        .map(|(k, v)| format!("{k}: {}", json_scalar_str(v)))
        .collect();
    if !recorded.is_empty() {
        raw_sections.push(("What was recorded".to_string(), recorded.join("\n")));
    }

    let bt = if os != OsKind::Windows && kind == "crash" {
        collect_coredump_backtrace(ev.get_str("pid").unwrap_or(""), run)
    } else {
        String::new()
    };
    if !bt.is_empty() {
        raw_sections.push(("Backtrace (top frames)".to_string(), bt.clone()));
    }

    let mut log = ev.get_str("log").unwrap_or("").to_string();
    match os {
        OsKind::Windows => {
            if !unit.is_empty() && is_valid_windows_service(&unit) {
                let sc_out = run(&["sc.exe", "query", &unit]);
                if !sc_out.trim().is_empty() {
                    raw_sections.push((
                        "Service state".to_string(),
                        cap_lines(&sc_out, 20, 1200).0,
                    ));
                    let mut st = HashMap::new();
                    st.insert(
                        "ActiveState".to_string(),
                        if sc_out.to_ascii_uppercase().contains("RUNNING") {
                            "active".to_string()
                        } else {
                            "inactive".to_string()
                        },
                    );
                    facts.unit_state = Some(st);
                }
            }
        }
        OsKind::Linux | OsKind::Headless => {
            if !unit.is_empty() && is_valid_linux_unit(&unit) {
                let mut argv = vec!["systemctl"];
                if scope == "user" {
                    argv.push("--user");
                }
                argv.extend([
                    "show",
                    &unit,
                    "-p",
                    "ActiveState,SubState,Result,ExecMainStatus,NRestarts,LoadState,UnitFileState",
                ]);
                let st = parse_kv_lines(&run(&argv));
                if !st.is_empty() {
                    let mut lines: Vec<String> =
                        st.iter().map(|(k, v)| format!("{k}: {v}")).collect();
                    lines.sort();
                    raw_sections.push(("Service state".to_string(), lines.join("\n")));
                }
                facts.unit_state = Some(st);

                let mut jargv = vec!["journalctl"];
                if scope == "user" {
                    jargv.push("--user");
                }
                jargv.extend(["-u", &unit, "-n", "25", "--no-pager", "-o", "short"]);
                let l = run(&jargv);
                if !l.trim().is_empty() {
                    log = l;
                }
            } else if kind == "crash" && !subject.is_empty() {
                let comm: String = subject
                    .chars()
                    .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '-'))
                    .take(60)
                    .collect();
                if !comm.is_empty() {
                    let l = run(&[
                        "journalctl",
                        "-t",
                        &comm,
                        "-n",
                        "25",
                        "--no-pager",
                        "-o",
                        "short",
                        "--since",
                        "30 min ago",
                    ]);
                    if !l.trim().is_empty() {
                        log = l;
                    }
                }
            }
        }
    }

    if !log.trim().is_empty() {
        raw_sections.push(("Recent log".to_string(), cap_lines(&log, 30, 2600).0));
    }
    facts.log_text = format!(
        "{}\n{}\n{}",
        log,
        bt,
        ev.get_str("message").unwrap_or("")
    )
    .to_ascii_lowercase();

    if os != OsKind::Windows {
        let changes = recent_apt_changes(opts.history_path, opts.now_unix, RECENT_DAYS);
        if !changes.is_empty() {
            let start = changes.len().saturating_sub(5);
            let lines: Vec<String> = changes[start..]
                .iter()
                .map(|c| {
                    let mut s = format!("{}: {}", c.date, take_chars(&c.command, 70));
                    if !c.upgraded.is_empty() {
                        let pkgs: Vec<&str> =
                            c.upgraded.iter().take(6).map(|u| u.pkg.as_str()).collect();
                        s.push_str(&format!("; upgraded {}", pkgs.join(", ")));
                    }
                    if !c.installed.is_empty() {
                        let pkgs: Vec<&str> =
                            c.installed.iter().take(5).map(String::as_str).collect();
                        s.push_str(&format!("; installed {}", pkgs.join(", ")));
                    }
                    s
                })
                .collect();
            raw_sections.push((
                format!("Recent changes (last {} days)", RECENT_DAYS as i64),
                lines.join("\n"),
            ));
        }
        facts.recent_changes = changes;
    }

    let vers = collect_versions(os, &facts.package, run, opts.release_path);
    if !vers.is_empty() {
        let lines: Vec<String> = vers.iter().map(|(k, v)| format!("{k}: {v}")).collect();
        raw_sections.push(("Versions".to_string(), lines.join("\n")));
    }
    facts.versions = vers;

    // Redact every section and enforce global CAP_TOTAL budget by shrinking the largest section.
    let mut sections: Vec<ContextSection> = raw_sections
        .into_iter()
        .filter(|(_, t)| !t.trim().is_empty())
        .map(|(name, text)| ContextSection {
            name,
            text: opts.redactor.redact(&text).trim().to_string(),
        })
        .collect();

    loop {
        let total: usize = sections.iter().map(|s| s.text.chars().count()).sum();
        if total <= CAP_TOTAL || sections.is_empty() {
            break;
        }
        let mut largest = 0;
        for (idx, s) in sections.iter().enumerate() {
            if s.text.chars().count() > sections[largest].text.chars().count() {
                largest = idx;
            }
        }
        let cur_len = sections[largest].text.chars().count();
        let target = 200.max(cur_len / 2);
        let shrunk = format!("…{}", tail_chars(&sections[largest].text, target));
        if shrunk.chars().count() >= cur_len {
            break;
        }
        sections[largest].text = shrunk;
    }

    DiagnosticContext { sections, facts }
}

// --------------------------------------------------------------------------- Local-first AI Advisor

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiRoute {
    pub ok: bool,
    pub local: bool,
    pub provider: String,
    pub model: String,
    pub label: String,
    pub note: String,
}

impl AiRoute {
    pub fn to_json(&self) -> JsonValue {
        let mut o = JsonObject::new();
        o.insert("ok", JsonValue::Bool(self.ok));
        o.insert("local", JsonValue::Bool(self.local));
        o.insert("provider", JsonValue::from(self.provider.as_str()));
        o.insert("model", JsonValue::from(self.model.as_str()));
        o.insert("label", JsonValue::from(self.label.as_str()));
        o.insert("note", JsonValue::from(self.note.as_str()));
        JsonValue::Object(o)
    }
}

/// Optional local-first AI explainer (answers in words only; NEVER executes commands).
pub trait AiAdvisor {
    fn route(&self) -> AiRoute;
    fn explain(
        &self,
        prompt: &str,
        system_prompt: &str,
        route: &AiRoute,
    ) -> Result<(String, String), String>;
}

/// Offline default advisor when no local/cloud model backend is configured.
#[derive(Debug, Clone, Copy, Default)]
pub struct OfflineNoAiAdvisor;

impl AiAdvisor for OfflineNoAiAdvisor {
    fn route(&self) -> AiRoute {
        AiRoute {
            ok: false,
            local: true,
            provider: "none".to_string(),
            model: String::new(),
            label: "Offline (deterministic rules only)".to_string(),
            note: "No local AI backend configured; deterministic diagnosis and playbooks remain fully available."
                .to_string(),
        }
    }

    fn explain(
        &self,
        _prompt: &str,
        _system_prompt: &str,
        _route: &AiRoute,
    ) -> Result<(String, String), String> {
        Err("no AI backend configured".to_string())
    }
}

/// Build the exact redacted preview text and route metadata shown BEFORE anything is sent to AI.
pub fn ai_preview<A: AiAdvisor + ?Sized>(
    sections: &JsonValue,
    advisor: &A,
    redactor: &Redactor,
) -> JsonObject {
    let raw = format!(
        "{}\n\nQuestion: What most likely went wrong, and what should I try?",
        render_sections_json(sections)
    );
    let text = redactor.redact(&raw);
    let bytes = text.len();
    let mut out = JsonObject::new();
    out.insert("route", advisor.route().to_json());
    out.insert("bytes", JsonValue::from(bytes));
    out.insert("text", JsonValue::from(text));
    out
}

/// Filter out local-only settings/config sections before sending context to a cloud AI route
/// (per OSmund `AI-FIX.md`: settings files are strictly local-AI-only and never leave the device).
pub fn filter_sections_for_cloud(sections: &JsonValue) -> (JsonValue, usize) {
    let Some(arr) = sections.as_array() else {
        return (sections.clone(), 0);
    };
    let mut kept = Vec::with_capacity(arr.len());
    let mut omitted = 0usize;
    for item in arr {
        if let Some(obj) = item.as_object() {
            let name_low = obj.get_str("name").unwrap_or("").to_ascii_lowercase();
            let is_local_only = obj.get_bool("local_only").unwrap_or(false)
                || name_low.contains("settings file")
                || name_low.contains("config file")
                || obj
                    .get_str("path")
                    .is_some_and(crate::ai_fix::is_local_only_settings_path);
            if is_local_only {
                omitted += 1;
                continue;
            }
        }
        kept.push(item.clone());
    }
    (JsonValue::Array(kept), omitted)
}

/// Request a words-only AI explanation, enforcing cloud consent, local-only settings isolation,
/// and double-redaction.
pub fn ai_explain<A: AiAdvisor + ?Sized>(
    prob: &JsonObject,
    store: &ProblemStore,
    advisor: &A,
    redactor: &Redactor,
    allow_cloud: bool,
    edited_text: Option<&str>,
) -> JsonObject {
    let Some(mut diag) = prob.get_object("diagnosis").cloned() else {
        return err_obj("Diagnose first.", false, None);
    };
    let route = advisor.route();
    if !route.ok {
        return err_obj(&route.note, false, Some(route.to_json()));
    }
    if !route.local && !allow_cloud {
        return err_obj(&route.note, true, Some(route.to_json()));
    }
    let ctx_val = diag
        .get("context")
        .cloned()
        .unwrap_or_else(|| JsonValue::Array(Vec::new()));
    let (effective_sections, omitted_local_only) = if route.local {
        (ctx_val, 0)
    } else {
        filter_sections_for_cloud(&ctx_val)
    };
    let raw = match edited_text {
        Some(t) => t.to_string(),
        None => format!(
            "{}\n\nQuestion: What most likely went wrong, and what should I try?",
            render_sections_json(&effective_sections)
        ),
    };
    let prompt = take_chars(&redactor.redact(&raw), AI_CAP_TOTAL + 600);
    let (answer, backend) = match advisor.explain(&prompt, AI_SYSTEM_PROMPT, &route) {
        Ok(res) => res,
        Err(e) => return err_obj(&e, false, Some(route.to_json())),
    };

    let mut rec = JsonObject::new();
    rec.insert("ts", JsonValue::Int(now_unix_f64() as i64));
    rec.insert("answer", JsonValue::from(take_chars(&redactor.redact(&answer), 3000)));
    rec.insert("backend", JsonValue::from(backend));
    rec.insert("local", JsonValue::Bool(route.local));
    if omitted_local_only > 0 {
        rec.insert(
            "cloud_omitted_local_sections",
            JsonValue::from(omitted_local_only),
        );
    }
    diag.insert("ai", JsonValue::Object(rec.clone()));
    if let Some(pid) = prob.get_str("id") {
        store.update(pid, vec![("diagnosis", JsonValue::Object(diag))]);
    }

    let mut out = JsonObject::new();
    out.insert("ok", JsonValue::Bool(true));
    for (k, v) in rec.iter() {
        out.insert(k, v.clone());
    }
    out.insert("route", route.to_json());
    out
}

fn err_obj(msg: &str, needs_consent: bool, route: Option<JsonValue>) -> JsonObject {
    let mut o = JsonObject::new();
    o.insert("ok", JsonValue::Bool(false));
    if needs_consent {
        o.insert("needs_consent", JsonValue::Bool(true));
    }
    o.insert("error", JsonValue::from(msg));
    if let Some(r) = route {
        o.insert("route", r);
    }
    o
}

fn parse_kv_lines(text: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for line in text.lines() {
        if let Some((k, v)) = line.split_once('=') {
            out.insert(k.trim().to_string(), v.trim().to_string());
        }
    }
    out
}

pub fn parse_os_kind(s: &str) -> Option<OsKind> {
    match s.trim().to_ascii_lowercase().as_str() {
        "linux" => Some(OsKind::Linux),
        "windows" => Some(OsKind::Windows),
        "headless" => Some(OsKind::Headless),
        _ => None,
    }
}

pub fn json_scalar_str(v: &JsonValue) -> String {
    match v {
        JsonValue::Null => "none".to_string(),
        JsonValue::Bool(b) => b.to_string(),
        JsonValue::Int(i) => i.to_string(),
        JsonValue::Float(f) => f.to_string(),
        JsonValue::Str(s) => s.clone(),
        other => other.to_compact_string(),
    }
}
