//! Report drafting, developer bundles, upstream routing, enterprise managed-policy gates,
//! and strict draft-PR patch validation for OSmund Doctor.
//!
//! Nothing is ever sent automatically: every report draft carries a SHA-256 approval hash,
//! is fully redacted before display, and respects managed organisation policy
//! (`ai.allow_problem_reports = false`).

use std::fs;
use std::path::Path;

use osmund_core::OsKind;

use crate::context::{format_utc_ymd_hm, json_scalar_str, parse_os_kind, CommandRunner};
use crate::crypto::sha256_hex;
use crate::json::{parse_json, JsonObject, JsonValue};
use crate::playbooks::is_valid_pkg_name;
use crate::redact::{take_chars, Redactor};

pub const OSMUND_REPO: &str = "osmund-os/osmund";
pub const OSMUND_URL: &str = "https://osmund.uk";
pub const OSMUND_REPO_URL: &str = "https://github.com/osmund-os/osmund";
/// Primary freedesktop icon name / bundled OSmund Ring + Scarlet Arc logo asset.
pub const OSMUND_ICON_NAME: &str = "osmund";
pub const OSMUND_BRAND_ICON_PATHS: &[&str] = &[
    "/usr/share/icons/hicolor/scalable/apps/osmund.svg",
    "/usr/share/osmund/brand/svg/osmund-logo-scarlet.svg",
    "/usr/share/osmund/brand/icons/osmund-icon-dark-128.png",
];
pub const MAX_PATCH_FILES: usize = 3;
pub const MAX_PATCH_LINES: usize = 60;
pub const ALLOWED_PATCH_ROOTS: &[&str] = &["core/", "os/", "overlay/", "tests/"];
pub const MANAGED_AI_OSMUND_PATH: &str = "/etc/osmund/managed/ai.json";
pub const MANAGED_AI_OBUNTU_PATH: &str = "/etc/obuntu/managed/ai.json";
pub const MANAGED_AI_WINDOWS_PATH: &str = r"C:\ProgramData\OSmund\managed\ai.json";

pub const REPORT_FOOTER: &str = "_Prepared by [OSmund Doctor](https://osmund.uk) ([osmund-os/osmund](https://github.com/osmund-os/osmund)) on the reporter's computer. Logs are redacted (names, addresses, tokens, home folder). The reporter read and approved this text before it was sent._";

/// Check managed organisation policy JSON (`{"managed": true, "org": "...", "ai": {"allow_problem_reports": false}}`).
pub fn reporting_allowed_from(managed: Option<&JsonObject>) -> (bool, String) {
    if let Some(m) = managed {
        if m.get("managed").is_some_and(JsonValue::is_truthy) {
            let allowed = m
                .get_object("ai")
                .and_then(|a| a.get_bool("allow_problem_reports"))
                .unwrap_or(true);
            if !allowed {
                let org = m
                    .get_str("org")
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("Your organisation");
                return (false, format!("{org} has turned off problem reporting."));
            }
        }
    }
    (true, String::new())
}

/// Load managed AI policy from `path` (returns `None` when unmanaged or absent).
pub fn load_managed_policy(path: &Path) -> Option<JsonObject> {
    let text = fs::read_to_string(path).ok()?;
    let JsonValue::Object(obj) = parse_json(&text).ok()? else {
        return None;
    };
    if obj.get("managed").is_some_and(JsonValue::is_truthy) {
        Some(obj)
    } else {
        None
    }
}

/// Check host managed policy across standard OSmund (and transitional Obuntu) policy paths.
pub fn reporting_allowed_system() -> (bool, String) {
    let paths: &[&str] = if cfg!(windows) {
        &[MANAGED_AI_WINDOWS_PATH]
    } else {
        &[MANAGED_AI_OSMUND_PATH, MANAGED_AI_OBUNTU_PATH]
    };
    for p in paths {
        if let Some(pol) = load_managed_policy(Path::new(p)) {
            return reporting_allowed_from(Some(&pol));
        }
    }
    (true, String::new())
}

/// Short 16-hex SHA-256 content hash used to verify approved report text has not changed.
pub fn text_hash(text: &str) -> String {
    take_chars(&sha256_hex(text.as_bytes()), 16)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssueDraft {
    pub repo: String,
    pub title: String,
    pub body: String,
    pub hash: String,
    pub upstream: Option<UpstreamTarget>,
}

impl IssueDraft {
    pub fn to_json(&self) -> JsonValue {
        let mut o = JsonObject::new();
        o.insert("repo", JsonValue::from(self.repo.as_str()));
        o.insert("title", JsonValue::from(self.title.as_str()));
        o.insert("body", JsonValue::from(self.body.as_str()));
        o.insert("hash", JsonValue::from(self.hash.as_str()));
        if let Some(ref u) = self.upstream {
            o.insert("target", u.to_json());
        }
        JsonValue::Object(o)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpstreamTarget {
    pub where_to: String,
    pub url: String,
    pub how: String,
}

impl UpstreamTarget {
    pub fn to_json(&self) -> JsonValue {
        let mut o = JsonObject::new();
        o.insert("where", JsonValue::from(self.where_to.as_str()));
        o.insert("url", JsonValue::from(self.url.as_str()));
        o.insert("how", JsonValue::from(self.how.as_str()));
        JsonValue::Object(o)
    }
}

fn reproduction_steps(prob: &JsonObject, os: OsKind) -> (String, String) {
    let empty = JsonObject::new();
    let ev = prob.get_object("evidence").unwrap_or(&empty);
    let hint = "<!-- Reporter: add what you were doing when it happened. -->";
    let pick = |a: Option<&str>, b: &str| -> String {
        match a {
            Some(s) if !s.trim().is_empty() => s.to_string(),
            _ => b.to_string(),
        }
    };
    let subject = prob.get_str("subject").unwrap_or("");
    match prob.get_str("kind").unwrap_or("crash") {
        "crash" => {
            let exe = pick(ev.get_str("executable"), subject);
            let cmd = pick(ev.get_str("command line"), &exe);
            let sig = pick(
                ev.get_str("signal").or_else(|| ev.get_str("exception_code")),
                "a crash",
            );
            (
                format!(
                    "1. Start `{cmd}`.\n2. Use it as you normally would. {hint}\n3. It terminates with {sig}."
                ),
                "The program keeps running without crashing.".to_string(),
            )
        }
        "unit" => {
            let unit = pick(prob.get_str("unit"), subject);
            if os == OsKind::Windows {
                (
                    format!("1. Run `sc.exe start {unit}`.\n2. Run `sc.exe query {unit}`. {hint}"),
                    "The Windows service starts and stays RUNNING.".to_string(),
                )
            } else {
                let scope = if ev.get_str("scope") == Some("user") {
                    "--user "
                } else {
                    ""
                };
                (
                    format!(
                        "1. Run `systemctl {scope}restart {unit}`.\n2. Run `systemctl {scope}status {unit}`. {hint}"
                    ),
                    "The service starts and stays active.".to_string(),
                )
            }
        }
        "task" => (
            format!(
                "1. In OSmund, run: {}.\n2. Wait for it to finish. {hint}",
                pick(ev.get_str("task"), subject)
            ),
            "The task completes without an error.".to_string(),
        ),
        "health" => (
            format!(
                "1. Run `osmund-doctor probe --os {os}`.\n2. Observe the health finding for `{subject}`. {hint}"
            ),
            "The health probe reports no warnings or errors.".to_string(),
        ),
        _ => (
            format!(
                "1. Perform the action that showed \"{}\". {hint}",
                prob.get_str("title").unwrap_or("")
            ),
            "The action completes without an error message.".to_string(),
        ),
    }
}

/// Draft a fully redacted GitHub issue for `osmund-os/osmund` with an approval hash.
pub fn draft_issue(
    prob: &JsonObject,
    diag_override: Option<&JsonObject>,
    redactor: &Redactor,
) -> IssueDraft {
    let empty = JsonObject::new();
    let diag = diag_override
        .or_else(|| prob.get_object("diagnosis"))
        .unwrap_or(&empty);
    let ev = prob.get_object("evidence").unwrap_or(&empty);
    let org = prob.get_object("origin").unwrap_or(&empty);
    let os = prob
        .get_str("os")
        .and_then(parse_os_kind)
        .unwrap_or(OsKind::Linux);

    let (steps_md, expected) = reproduction_steps(prob, os);
    let comp = org
        .get_str("component")
        .filter(|s| !s.is_empty())
        .or_else(|| prob.get_str("subject"))
        .unwrap_or("unknown");
    let title = take_chars(
        &redactor.redact(&format!("{comp}: {}", prob.get_str("title").unwrap_or(""))),
        100,
    );

    let versions_md = diag
        .get_object("facts")
        .and_then(|f| f.get_object("versions"))
        .filter(|v| !v.is_empty())
        .map(|v| {
            v.iter()
                .map(|(k, val)| format!("- {k}: {}", json_scalar_str(val)))
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_else(|| "- (not collected)".to_string());

    let mut actual = vec![prob.get_str("title").unwrap_or("").to_string()];
    for k in ["signal", "exception_code", "result", "exit code", "message"] {
        if let Some(v) = ev.get(k).filter(|v| v.is_truthy()) {
            actual.push(format!("{k}: {}", json_scalar_str(v)));
        }
    }
    let actual_md = actual
        .into_iter()
        .filter(|a| !a.is_empty())
        .map(|a| format!("- {a}"))
        .collect::<Vec<_>>()
        .join("\n");

    let tried: Vec<String> = prob
        .get_array("fixes_applied")
        .map(|arr| {
            arr.iter()
                .filter_map(JsonValue::as_object)
                .map(|f| {
                    let ok = f.get("ok").is_some_and(JsonValue::is_truthy);
                    format!(
                        "- {}: {}",
                        f.get_str("title").or_else(|| f.get_str("id")).unwrap_or("fix"),
                        if ok { "worked" } else { "did not work" }
                    )
                })
                .collect()
        })
        .unwrap_or_default();

    let ai_answer = diag
        .get_object("ai")
        .and_then(|a| a.get_str("answer"))
        .unwrap_or("");

    let logs_md = diag
        .get_array("context")
        .map(|arr| {
            arr.iter()
                .filter_map(JsonValue::as_object)
                .filter(|s| {
                    matches!(
                        s.get_str("name").unwrap_or(""),
                        "Backtrace (top frames)"
                            | "Recent log"
                            | "What was recorded"
                            | "Service state"
                    )
                })
                .map(|s| {
                    format!(
                        "**{}**\n```\n{}\n```",
                        s.get_str("name").unwrap_or(""),
                        s.get_str("text").unwrap_or("")
                    )
                })
                .collect::<Vec<_>>()
                .join("\n\n")
        })
        .unwrap_or_default();

    let count = prob.get_i64("count").unwrap_or(1);
    let first_seen = format_utc_ymd_hm(prob.get_f64("first_seen").unwrap_or(0.0));
    let pkg_note = org
        .get_str("package")
        .filter(|s| !s.is_empty())
        .map(|p| format!(" (package `{p}`)"))
        .unwrap_or_default();

    let mut body = format!(
        "## Summary\nOSmund Doctor recorded this problem {count} time(s) on `{os}` (first seen {first_seen}).\nComponent: `{comp}`{pkg_note}\n\n## Steps to reproduce\n{steps_md}\n\n## Expected\n{expected}\n\n## Actual\n{actual_md}\n\n## Versions\n{versions_md}\n\n"
    );
    if !tried.is_empty() {
        body.push_str(&format!("## What I tried\n{}\n\n", tried.join("\n")));
    }
    if !ai_answer.is_empty() {
        body.push_str(&format!(
            "## Local AI analysis (unverified)\n{ai_answer}\n\n"
        ));
    }
    if !logs_md.is_empty() {
        body.push_str(&format!("## Logs (redacted)\n{logs_md}\n\n"));
    }
    body.push_str(REPORT_FOOTER);
    body.push('\n');

    let body = redactor.redact(&body);
    let hash = text_hash(&format!("{title}\n{body}"));
    IssueDraft {
        repo: OSMUND_REPO.to_string(),
        title,
        body,
        hash,
        upstream: None,
    }
}

/// Determine where a third-party problem should be reported (Launchpad, project homepage, or app vendor).
pub fn upstream_target(prob: &JsonObject, run: CommandRunner<'_>) -> UpstreamTarget {
    let empty = JsonObject::new();
    let org = prob.get_object("origin").unwrap_or(&empty);
    let ev = prob.get_object("evidence").unwrap_or(&empty);
    let os = prob
        .get_str("os")
        .and_then(parse_os_kind)
        .unwrap_or(OsKind::Linux);
    let pkg = org.get_str("package").unwrap_or("");
    let exe = ev.get_str("executable").unwrap_or("");

    if os == OsKind::Windows {
        return UpstreamTarget {
            where_to: "the Windows app's vendor".to_string(),
            url: String::new(),
            how: "Check the app's Help -> About or WinGet manifest page for its issue tracker and paste this redacted text."
                .to_string(),
        };
    }

    if !pkg.is_empty() && is_valid_pkg_name(pkg) {
        let out = run(&[
            "dpkg-query",
            "-W",
            "-f=${Source}\t${Homepage}\t${Maintainer}\n",
            pkg,
        ]);
        let parts: Vec<&str> = out.trim().split('\t').collect();
        let src_raw = parts.first().copied().unwrap_or("");
        let src = src_raw
            .split_whitespace()
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or(pkg);
        let homepage = parts.get(1).copied().unwrap_or("").trim();
        let maint = parts.get(2).copied().unwrap_or("").to_ascii_lowercase();
        if maint.contains("ubuntu") || maint.contains("debian") || homepage.is_empty() {
            return UpstreamTarget {
                where_to: "Launchpad (Ubuntu)".to_string(),
                url: format!("https://bugs.launchpad.net/ubuntu/+source/{src}/+filebug"),
                how: format!("Run `ubuntu-bug {pkg}` or open the link and paste this text."),
            };
        }
        return UpstreamTarget {
            where_to: "the app's own project".to_string(),
            url: homepage.to_string(),
            how: "Look for an Issues / Bug tracker link there and paste this text.".to_string(),
        };
    }

    if exe.contains("/flatpak/") || exe.contains("/snap/") || exe.ends_with(".AppImage") {
        return UpstreamTarget {
            where_to: "the app's own project".to_string(),
            url: String::new(),
            how: "Open the app's Help or About page for its bug tracker and paste this text."
                .to_string(),
        };
    }

    UpstreamTarget {
        where_to: "the app's maker".to_string(),
        url: String::new(),
        how: "Check the app's website or Help menu for where to report bugs, then paste this text."
            .to_string(),
    }
}

/// Draft a third-party upstream bug report (no `osmund-os/osmund` repo target).
pub fn draft_upstream(
    prob: &JsonObject,
    run: CommandRunner<'_>,
    diag_override: Option<&JsonObject>,
    redactor: &Redactor,
) -> IssueDraft {
    let mut draft = draft_issue(prob, diag_override, redactor);
    draft.repo.clear();
    let target = upstream_target(prob, run);
    draft.body = draft
        .body
        .replace(
            "OSmund Doctor recorded this problem",
            "This problem was recorded on OSmund",
        )
        .replace(
            REPORT_FOOTER,
            "_Prepared locally on the reporter's computer. Logs are redacted (names, addresses, tokens, home folder). The reporter read and approved this text before it was sent._",
        );
    draft.hash = text_hash(&format!("{}\n{}", draft.title, draft.body));
    draft.upstream = Some(target);
    draft
}

/// Render a complete, redacted developer bundle Markdown document suitable for issue attachments.
pub fn developer_bundle(
    prob: &JsonObject,
    diag_override: Option<&JsonObject>,
    upstream: Option<&UpstreamTarget>,
    redactor: &Redactor,
) -> String {
    let empty = JsonObject::new();
    let diag = diag_override
        .or_else(|| prob.get_object("diagnosis"))
        .unwrap_or(&empty);
    let org = prob.get_object("origin").unwrap_or(&empty);
    let count = prob.get_i64("count").unwrap_or(1);
    let os = prob.get_str("os").unwrap_or("linux");

    let regressed = prob
        .get_i64("regressed")
        .filter(|&n| n > 0)
        .map(|n| format!(", came back after a fix {n}x"))
        .unwrap_or_default();

    let origin_label = match org.get_str("origin").unwrap_or("") {
        "osmund" => "OSmund",
        "obuntu" => "OSmund (legacy Obuntu)",
        _ => "third party",
    };

    let mut lines = vec![
        format!("# OSmund Doctor report: {}", prob.get_str("title").unwrap_or("")),
        String::new(),
        format!(
            "- id: `{}`  os: `{}`  kind: {}  status: {}",
            prob.get_str("id").unwrap_or(""),
            os,
            prob.get_str("kind").unwrap_or(""),
            prob.get_str("status").unwrap_or("new")
        ),
        format!(
            "- seen {count}x, first {}, last {}{regressed}",
            format_utc_ymd_hm(prob.get_f64("first_seen").unwrap_or(0.0)),
            format_utc_ymd_hm(prob.get_f64("last_seen").unwrap_or(0.0))
        ),
        format!(
            "- belongs to: {origin_label}: `{}` path `{}` package `{}`",
            org.get_str("component").unwrap_or(""),
            org.get_str("path").unwrap_or(""),
            org.get_str("package").filter(|s| !s.is_empty()).unwrap_or("-")
        ),
        format!("- source: {}", prob.get_str("source").unwrap_or("")),
        String::new(),
    ];

    if let Some(secs) = diag.get_array("context") {
        for sec in secs.iter().filter_map(JsonValue::as_object) {
            lines.push(format!("## {}", sec.get_str("name").unwrap_or("")));
            lines.push("```text".to_string());
            lines.push(sec.get_str("text").unwrap_or("").to_string());
            lines.push("```".to_string());
            lines.push(String::new());
        }
    }

    if let Some(fixes) = diag.get_array("fixes").filter(|a| !a.is_empty()) {
        lines.push("## Known fixes proposed".to_string());
        lines.push(String::new());
        for f in fixes.iter().filter_map(JsonValue::as_object) {
            let cmd = f
                .get_array("steps")
                .map(|steps| {
                    steps
                        .iter()
                        .filter_map(JsonValue::as_array)
                        .map(|argv| {
                            argv.iter()
                                .filter_map(JsonValue::as_str)
                                .collect::<Vec<_>>()
                                .join(" ")
                        })
                        .collect::<Vec<_>>()
                        .join("; ")
                })
                .unwrap_or_default();
            lines.push(format!(
                "- **{}** ({}): {}\n  `{cmd}`",
                f.get_str("title").unwrap_or(""),
                f.get_str("rule").unwrap_or(""),
                f.get_str("why").unwrap_or("")
            ));
        }
        lines.push(String::new());
    }

    if let Some(done) = prob.get_array("fixes_applied").filter(|a| !a.is_empty()) {
        lines.push("## Fixes tried".to_string());
        lines.push(String::new());
        for f in done.iter().filter_map(JsonValue::as_object) {
            let ok = f.get("ok").is_some_and(JsonValue::is_truthy);
            lines.push(format!(
                "- {}: {} {}",
                f.get_str("title").or_else(|| f.get_str("id")).unwrap_or("fix"),
                if ok { "ok" } else { "failed" },
                f.get_str("verified").unwrap_or("")
            ));
        }
        lines.push(String::new());
    }

    if let Some(ans) = diag
        .get_object("ai")
        .and_then(|a| a.get_str("answer"))
        .filter(|s| !s.is_empty())
    {
        lines.push("## Local AI analysis (unverified)".to_string());
        lines.push(ans.to_string());
        lines.push(String::new());
    }

    if let Some(u) = upstream {
        lines.push("## Where to report".to_string());
        lines.push(format!(
            "{}: {}",
            u.where_to,
            if u.url.is_empty() { "-" } else { &u.url }
        ));
        lines.push(String::new());
    }

    lines.push(
        "_Prepared by OSmund Doctor (https://osmund.uk · https://github.com/osmund-os/osmund). Redacted on the reporter's computer: names, addresses, tokens, Wi-Fi/VPN names and the home folder are hidden._"
            .to_string(),
    );
    lines.push(String::new());

    redactor.redact(&lines.join("\n"))
}

// --------------------------------------------------------------------------- Draft-PR Patch Guardrails

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatchValidation {
    pub valid: bool,
    pub reason: String,
    pub files: Vec<String>,
    pub changed_lines: usize,
}

/// Strictly validate a unified diff before any draft-PR preview:
/// - No new or deleted files (`/dev/null`)
/// - No path traversal (`..`) or absolute paths
/// - Only allowed repository roots (`core/`, `os/`, `overlay/`, `tests/`)
/// - No binary patches, file mode changes, renames, or copies
/// - At most `MAX_PATCH_FILES` (3) files and `MAX_PATCH_LINES` (60) changed lines.
pub fn validate_patch(diff: &str) -> PatchValidation {
    let mut files = Vec::new();
    let mut changed = 0usize;

    for line in diff.lines() {
        if line.starts_with("--- ") || line.starts_with("+++ ") {
            let raw = line[4..].split('\t').next().unwrap_or("").trim();
            if raw == "/dev/null" {
                return PatchValidation {
                    valid: false,
                    reason: "new or deleted files are not allowed in an automatic patch"
                        .to_string(),
                    files: Vec::new(),
                    changed_lines: changed,
                };
            }
            let path = raw
                .strip_prefix("a/")
                .or_else(|| raw.strip_prefix("b/"))
                .unwrap_or(raw);
            if path.split('/').any(|s| s == "..")
                || path.starts_with('/')
                || path.contains('\\')
                || !ALLOWED_PATCH_ROOTS.iter().any(|r| path.starts_with(r))
            {
                return PatchValidation {
                    valid: false,
                    reason: format!(
                        "{path}: only files under core/, os/, overlay/, or tests/ may change"
                    ),
                    files: Vec::new(),
                    changed_lines: changed,
                };
            }
            if line.starts_with("+++ ") {
                files.push(path.to_string());
            }
        } else if [
            "GIT binary patch",
            "old mode",
            "new mode",
            "rename ",
            "copy ",
            "deleted file",
            "new file",
        ]
        .iter()
        .any(|bad| line.starts_with(bad))
        {
            return PatchValidation {
                valid: false,
                reason: "binary, mode, or rename changes are not allowed".to_string(),
                files: Vec::new(),
                changed_lines: changed,
            };
        } else if (line.starts_with('+') || line.starts_with('-'))
            && !line.starts_with("+++")
            && !line.starts_with("---")
        {
            changed += 1;
        }
    }

    if files.is_empty() {
        return PatchValidation {
            valid: false,
            reason: "no file changes found".to_string(),
            files: Vec::new(),
            changed_lines: 0,
        };
    }

    files.sort();
    files.dedup();
    if files.len() > MAX_PATCH_FILES || changed > MAX_PATCH_LINES {
        return PatchValidation {
            valid: false,
            reason: format!(
                "patch exceeds automatic size limit ({} files, {changed} lines; max {MAX_PATCH_FILES} files / {MAX_PATCH_LINES} lines)",
                files.len()
            ),
            files,
            changed_lines: changed,
        };
    }

    PatchValidation {
        valid: true,
        reason: String::new(),
        files,
        changed_lines: changed,
    }
}
