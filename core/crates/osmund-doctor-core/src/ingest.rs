//! Event ingestion pipeline, crash+unit folding, calm notification rate-limiting,
//! and streaming journald daemon loop (`#![forbid(unsafe_code)]`).

use std::io::BufRead;

use osmund_core::OsKind;

use crate::json::{JsonObject, JsonValue};
use crate::probes::{
    basename, classify_origin, parse_journal_json_line, LinuxProbeInput, LinuxSystemdProbe,
    ProblemEvent,
};
use crate::redact::{cap_lines, take_chars, Redactor};
use crate::store::{fingerprint, now_unix_f64, ProblemStore};
use crate::Severity;

pub const FOLD_SECONDS: f64 = 120.0;
pub const NOTIFY_WINDOW_SECS: f64 = 600.0;
pub const NOTIFY_MAX_IN_WINDOW: usize = 2;

/// Build a quiet event from a desktop/CLI error notification (`record --source notification`).
pub fn event_from_notification(
    os: OsKind,
    title: &str,
    body: &str,
    component: &str,
    redactor: &Redactor,
) -> ProblemEvent {
    let comp = match basename(component).as_str() {
        "" => "osmund".to_string(),
        c => c.to_string(),
    };
    let clean_title = title.trim();
    let mut origin = classify_origin(os, "", "", "", &comp, "", "");
    if origin.path.is_empty() && comp.starts_with("osmund") {
        origin.origin = "osmund".to_string();
    } else if origin.path.is_empty() && comp.starts_with("obuntu") {
        origin.origin = "obuntu".to_string();
    }
    let msg = format!("{title}\n{body}").trim().to_string();
    ProblemEvent {
        fp: fingerprint("error", &comp, title),
        os,
        kind: "error".to_string(),
        subject: comp.clone(),
        unit: String::new(),
        title: take_chars(
            &redactor.redact(if clean_title.is_empty() {
                "An error"
            } else {
                clean_title
            }),
            120,
        ),
        origin,
        source: "notification".to_string(),
        evidence: vec![
            ("message".to_string(), redactor.redact(&msg)),
            ("program".to_string(), redactor.redact(&comp)),
        ],
        severity: Severity::Error,
        finding_code: format!("error:{}", comp.to_ascii_lowercase()),
        auto_fixable: false,
        quiet: true,
        no_hooks: false,
    }
}

/// Build a quiet event from a failed panel/CLI task (`record --source task`).
pub fn event_from_task(
    os: OsKind,
    title: &str,
    log: &str,
    exit_code: Option<i64>,
    redactor: &Redactor,
) -> ProblemEvent {
    let mut origin = classify_origin(os, "", "", "", "osmund", "", "");
    origin.origin = "osmund".to_string();
    let (capped_log, _) = cap_lines(&redactor.redact(log), 40, 3000);
    let mut evidence = vec![
        ("task".to_string(), redactor.redact(title)),
        ("log".to_string(), capped_log),
    ];
    if let Some(code) = exit_code {
        evidence.push(("exit code".to_string(), code.to_string()));
    }
    ProblemEvent {
        fp: fingerprint("task", title, title),
        os,
        kind: "task".to_string(),
        subject: title.to_string(),
        unit: String::new(),
        title: take_chars(&redactor.redact(&format!("{title} failed")), 120),
        origin,
        source: "task".to_string(),
        evidence,
        severity: Severity::Error,
        finding_code: format!("task:{}", fingerprint("task", title, "")),
        auto_fixable: false,
        quiet: true,
        no_hooks: false,
    }
}

// --------------------------------------------------------------------------- Calm notification rate-limiter

/// Platform notification sink (Linux `notify-send`, Windows toast, Headless no-op, or test recorder).
pub trait DoctorNotifier {
    fn show(&mut self, title: &str, body: &str, problem_id: &str);
}

/// No-op notifier for Headless nodes and quiet CLI runs.
#[derive(Debug, Default)]
pub struct NoopNotifier;

impl DoctorNotifier for NoopNotifier {
    fn show(&mut self, _title: &str, _body: &str, _problem_id: &str) {}
}

/// Resolve the OSmund Ring + Scarlet Arc icon path (falling back to freedesktop icon `"osmund"`).
pub fn resolve_osmund_icon() -> String {
    for p in crate::report::OSMUND_BRAND_ICON_PATHS {
        if std::path::Path::new(p).is_file() {
            return (*p).to_string();
        }
    }
    crate::report::OSMUND_ICON_NAME.to_string()
}

/// Build the `notify-send` argv for an OSmund Doctor desktop notification using the OSmund
/// Ring + Scarlet Arc icon and `"OSmund Doctor"` app title.
pub fn build_desktop_notify_argv(title: &str, body: &str, icon: &str) -> Vec<String> {
    vec![
        "notify-send".to_string(),
        "--app-name=OSmund Doctor".to_string(),
        format!("--icon={icon}"),
        "--urgency=normal".to_string(),
        title.to_string(),
        body.to_string(),
    ]
}

/// Linux desktop notifier using `notify-send` with the OSmund Ring + Scarlet Arc brand icon.
#[derive(Debug, Default)]
pub struct DesktopNotifier;

impl DoctorNotifier for DesktopNotifier {
    fn show(&mut self, title: &str, body: &str, _problem_id: &str) {
        if cfg!(windows) {
            return;
        }
        let icon = resolve_osmund_icon();
        let argv = build_desktop_notify_argv(title, body, &icon);
        if let Some((prog, args)) = argv.split_first() {
            let _ = std::process::Command::new(prog)
                .args(args)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn();
        }
    }
}

/// Enforce the calm notification policy:
/// at most `NOTIFY_MAX_IN_WINDOW` (2) individual pop-ups per 10 minutes; subsequent new problems
/// fold into `"N more problems found"` (emitted on the 1st and every 5th held problem).
/// Returns `true` if an individual problem pop-up was shown.
pub fn notify_calm<N: DoctorNotifier + ?Sized>(
    prob: &JsonObject,
    store: &ProblemStore,
    notifier: &mut N,
    now_unix: Option<f64>,
) -> bool {
    let now = now_unix.filter(|t| *t > 0.0).unwrap_or_else(now_unix_f64);
    let mut recent: Vec<f64> = store
        .meta("notified")
        .and_then(|v| v.as_array().map(|a| a.to_vec()))
        .unwrap_or_default()
        .iter()
        .filter_map(JsonValue::as_f64)
        .filter(|&t| now - t < NOTIFY_WINDOW_SECS)
        .collect();

    if recent.len() >= NOTIFY_MAX_IN_WINDOW {
        let held = store.meta("held").and_then(|v| v.as_i64()).unwrap_or(0) + 1;
        let _ = store.set_meta("held", JsonValue::Int(held));
        if held == 1 || held % 5 == 0 {
            notifier.show(
                &format!("{held} more problems found"),
                "Open Problems to see them.",
                "",
            );
            recent.push(now);
            let _ = store.set_meta(
                "notified",
                JsonValue::Array(recent.into_iter().map(JsonValue::Float).collect()),
            );
        }
        return false;
    }

    recent.push(now);
    let _ = store.set_meta(
        "notified",
        JsonValue::Array(recent.into_iter().map(JsonValue::Float).collect()),
    );
    let _ = store.set_meta("held", JsonValue::Int(0));

    let why = match prob.get_str("kind").unwrap_or("") {
        "crash" => "It crashed.",
        "unit" => "A background service stopped working.",
        "health" => "A system health check flagged an issue.",
        _ => "",
    };
    let body = format!(
        "{why} OSmund Doctor can look into it. Nothing changes until you approve."
    );
    notifier.show(
        prob.get_str("title").unwrap_or("Problem detected"),
        body.trim(),
        prob.get_str("id").unwrap_or(""),
    );
    true
}

// --------------------------------------------------------------------------- Ingestion & folding

#[derive(Debug, Clone)]
pub struct IngestOutcome {
    pub problem: JsonObject,
    pub is_new: bool,
    pub notified: bool,
    pub hooks_triggered: bool,
}

/// Record one [`ProblemEvent`] into [`ProblemStore`], folding crash+unit-failure duplicates
/// within [`FOLD_SECONDS`], notifying calmly when new & not quiet, and invoking `on_hook` when
/// not suppressed by `no_hooks`.
pub fn ingest_event<N, H>(
    event: &ProblemEvent,
    store: &ProblemStore,
    notifier: Option<&mut N>,
    mut on_hook: H,
    now_unix: Option<f64>,
) -> Option<IngestOutcome>
where
    N: DoctorNotifier + ?Sized,
    H: FnMut(&JsonObject, bool),
{
    let cfg = store.load_config();
    if !cfg.enabled {
        return None;
    }
    let now = now_unix.filter(|t| *t > 0.0).unwrap_or_else(now_unix_f64);

    // Fold crash + unit core-dump/signal failure for the same service within FOLD_SECONDS.
    if !event.unit.is_empty() && event.kind == "crash" {
        let _ = store.set_meta(&format!("crash:{}", event.unit), JsonValue::Float(now));
        if let Some(arr) = store
            .meta(&format!("unitfail:{}", event.unit))
            .and_then(|v| v.as_array().map(|a| a.to_vec()))
        {
            let prev_t = arr.first().and_then(JsonValue::as_f64).unwrap_or(0.0);
            let prev_fp = arr.get(1).and_then(JsonValue::as_str).unwrap_or("");
            if now - prev_t < FOLD_SECONDS && !prev_fp.is_empty() {
                if let Some(old) = store.get(prev_fp) {
                    if old.get_i64("count") == Some(1) && old.get_str("status") == Some("new") {
                        store.forget(old.get_str("id"));
                    }
                }
            }
        }
    } else if !event.unit.is_empty()
        && event.kind == "unit"
        && event
            .evidence
            .iter()
            .any(|(k, v)| k == "result" && matches!(v.as_str(), "core-dump" | "signal"))
    {
        if let Some(crash_t) = store
            .meta(&format!("crash:{}", event.unit))
            .and_then(|v| v.as_f64())
        {
            if now - crash_t < FOLD_SECONDS {
                return None;
            }
        }
        let _ = store.set_meta(
            &format!("unitfail:{}", event.unit),
            JsonValue::Array(vec![
                JsonValue::Float(now),
                JsonValue::Str(event.fp.clone()),
            ]),
        );
    }

    let store_ev = event.to_store_event();
    let (prob, is_new) = store.record(&store_ev, Some(now)).ok()?;

    let mut notified = false;
    if is_new && cfg.notify && !event.quiet {
        if let Some(n) = notifier {
            notified = notify_calm(&prob, store, n, Some(now));
        }
    }

    let hooks_triggered = !event.no_hooks;
    if hooks_triggered {
        on_hook(&prob, is_new);
    }

    Some(IngestOutcome {
        problem: prob,
        is_new,
        notified,
        hooks_triggered,
    })
}

/// Stream NDJSON lines (e.g. from `journalctl --follow --lines=0 --output=json`),
/// ingesting each valid coredump or unit-failure event without ever panicking on malformed lines.
pub fn ingest_journal_stream<R, N, H>(
    reader: R,
    self_uid: u32,
    coredump_available: bool,
    redactor: Redactor,
    store: &ProblemStore,
    mut notifier: Option<&mut N>,
    mut on_hook: H,
) -> usize
where
    R: BufRead,
    N: DoctorNotifier + ?Sized,
    H: FnMut(&JsonObject, bool),
{
    let probe = LinuxSystemdProbe::new(LinuxProbeInput {
        self_uid,
        coredump_available,
        redactor,
        ..Default::default()
    });
    let mut ingested = 0usize;
    for line in reader.lines() {
        let Ok(raw) = line else { break };
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Some(entry) = parse_journal_json_line(trimmed) else {
            continue;
        };
        let Some(ev) = probe.event_from_journal_entry(&entry) else {
            continue;
        };
        if ingest_event(
            &ev,
            store,
            notifier.as_deref_mut(),
            &mut on_hook,
            None,
        )
        .is_some()
        {
            ingested += 1;
        }
    }
    ingested
}
