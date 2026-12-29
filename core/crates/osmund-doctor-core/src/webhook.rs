//! Zero-PII webhook event formatting, HMAC-SHA256 signing, HTTPS enforcement,
//! milestone throttling, and JSON/Markdown diagnostic report formatting.

use osmund_core::OsKind;

use crate::crypto::{hmac_sha256_hex, sha1_hex};
use crate::json::{JsonObject, JsonValue};
use crate::redact::{redact_text, take_chars};
use crate::store::{now_unix_f64, ProblemStore};
use crate::{DoctorFinding, RedactedCrashReport, RepairOutcome, Severity};

pub const WEBHOOK_SCHEMA_VERSION: i64 = 1;
pub const DEFAULT_MIN_REPEAT_DELTA: i64 = 10;
pub const DEFAULT_MIN_REPEAT_SECONDS: i64 = 1800;
pub const WEBHOOK_TIMEOUT_SECS: u64 = 5;
pub const MAX_META_KEYS: usize = 250;

pub const HEADER_OSMUND_SIGNATURE: &str = "X-OSmund-Doctor-Signature";
pub const HEADER_OBUNTU_SIGNATURE: &str = "X-Obuntu-Doctor-Signature";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WebhookEventKind {
    ProblemNew,
    ProblemMilestone,
    ProblemTest,
}

impl WebhookEventKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            WebhookEventKind::ProblemNew => "problem.new",
            WebhookEventKind::ProblemMilestone => "problem.milestone",
            WebhookEventKind::ProblemTest => "problem.test",
        }
    }
}

/// Strict zero-PII webhook envelope (OSmund v1).
///
/// Only `schema_version`, `event_id`, `event`, `os`, and `problem.{id, kind, count, origin}`
/// are included — NO titles, logs, stack traces, file paths, command lines, usernames,
/// IPs, or hostnames ever leave the machine.
pub fn build_webhook_payload(
    problem: &JsonObject,
    event: WebhookEventKind,
    os: OsKind,
    now_unix: Option<f64>,
) -> JsonValue {
    let ts = now_unix.unwrap_or_else(now_unix_f64) as i64;
    let pid = non_empty_or(problem.get_str("id"), "test");
    let count = problem.get_i64("count").filter(|&n| n > 0).unwrap_or(1);
    let kind = non_empty_or(problem.get_str("kind"), "crash");
    let origin = extract_origin_tag(problem);

    let mut prob_obj = JsonObject::new();
    prob_obj.insert("id", JsonValue::from(pid));
    prob_obj.insert("kind", JsonValue::from(kind));
    prob_obj.insert("count", JsonValue::Int(count));
    prob_obj.insert("origin", JsonValue::from(origin));

    let mut root = JsonObject::new();
    root.insert("schema_version", JsonValue::Int(WEBHOOK_SCHEMA_VERSION));
    root.insert("event_id", JsonValue::from(format!("{pid}:{count}:{ts}")));
    root.insert("event", JsonValue::from(event.as_str()));
    root.insert("os", JsonValue::from(os.to_string()));
    root.insert("problem", JsonValue::Object(prob_obj));
    JsonValue::Object(root)
}

/// Legacy `obuntu-doctor` 3-field zero-PII payload shape for drop-in compatibility with
/// existing `obuntu-doctor` webhook receivers (such as `t3-doctor-router`).
pub fn build_legacy_obuntu_payload(
    problem: &JsonObject,
    event: WebhookEventKind,
    now_unix: Option<f64>,
) -> JsonValue {
    let ts = now_unix.unwrap_or_else(now_unix_f64) as i64;
    let pid = non_empty_or(problem.get_str("id"), "test");
    let count = problem.get_i64("count").filter(|&n| n > 0).unwrap_or(1);
    let kind = non_empty_or(problem.get_str("kind"), "crash");
    let origin = extract_origin_tag(problem);

    let mut prob_obj = JsonObject::new();
    prob_obj.insert("id", JsonValue::from(pid));
    prob_obj.insert("kind", JsonValue::from(kind));
    prob_obj.insert("count", JsonValue::Int(count));
    prob_obj.insert("origin", JsonValue::from(origin));

    let mut root = JsonObject::new();
    root.insert("event_id", JsonValue::from(format!("{pid}:{count}:{ts}")));
    root.insert("event", JsonValue::from(event.as_str()));
    root.insert("problem", JsonValue::Object(prob_obj));
    JsonValue::Object(root)
}

/// Compute `sha256=<64-lowercase-hex>` HMAC-SHA256 signature over raw UTF-8 JSON bytes.
pub fn sign_webhook_body(secret: &str, body: &[u8]) -> String {
    format!("sha256={}", hmac_sha256_hex(secret.as_bytes(), body))
}

/// Build HTTP headers for webhook delivery (optionally emitting legacy `X-Obuntu-Doctor-Signature`
/// alongside `X-OSmund-Doctor-Signature` during transition).
pub fn build_webhook_headers(
    secret: Option<&str>,
    body: &[u8],
    include_legacy_signature_header: bool,
) -> Vec<(String, String)> {
    let mut headers = vec![
        ("Content-Type".to_string(), "application/json".to_string()),
        ("User-Agent".to_string(), "osmund-doctor/1".to_string()),
    ];
    if let Some(sec) = secret.filter(|s| !s.is_empty()) {
        let sig = sign_webhook_body(sec, body);
        headers.push((HEADER_OSMUND_SIGNATURE.to_string(), sig.clone()));
        if include_legacy_signature_header {
            headers.push((HEADER_OBUNTU_SIGNATURE.to_string(), sig));
        }
    }
    headers
}

// --------------------------------------------------------------------------- URL safety & redaction

#[derive(Debug, Clone)]
struct ParsedUrl {
    scheme: String,
    netloc: String,
    path: String,
    hostname: String,
}

fn split_url(raw: &str) -> ParsedUrl {
    let cleaned: String = raw
        .trim()
        .chars()
        .filter(|c| !matches!(c, '\t' | '\r' | '\n'))
        .collect();
    let mut scheme = String::new();
    let mut rest = cleaned.as_str();
    if let Some(idx) = cleaned.find(':') {
        let s = &cleaned[..idx];
        if !s.is_empty()
            && s.as_bytes()[0].is_ascii_alphabetic()
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
        {
            scheme = s.to_ascii_lowercase();
            rest = &cleaned[idx + 1..];
        }
    }
    let mut netloc = String::new();
    if let Some(after) = rest.strip_prefix("//") {
        let end = after.find(['/', '?', '#']).unwrap_or(after.len());
        netloc = after[..end].to_string();
        rest = &after[end..];
    }
    let path_end = rest.find(['?', '#']).unwrap_or(rest.len());
    let path = rest[..path_end].to_string();
    let hostport = netloc.rsplit('@').next().unwrap_or("");
    let host = if let Some(after_bracket) = hostport.strip_prefix('[') {
        after_bracket.split(']').next().unwrap_or("").to_string()
    } else {
        hostport.split(':').next().unwrap_or("").to_string()
    };
    ParsedUrl {
        scheme,
        netloc,
        path,
        hostname: host.to_ascii_lowercase(),
    }
}

/// Allow only `https://` URLs with a host, or loopback `http://` (`127.0.0.1`, `localhost`, `::1`).
/// Rejects remote cleartext HTTP and control characters.
pub fn url_allowed(url: &str) -> bool {
    if url.trim().chars().any(|c| (c as u32) < 0x20 || c == '\x7f') {
        return false;
    }
    let u = split_url(url);
    if u.scheme == "https" && !u.netloc.is_empty() && !u.hostname.is_empty() {
        return true;
    }
    u.scheme == "http" && matches!(u.hostname.as_str(), "127.0.0.1" | "localhost" | "::1")
}

/// Keep scheme + host visible for diagnostics while hiding credentials, query strings, and path tokens.
pub fn redact_url(url: &str) -> String {
    let u = split_url(url);
    if u.scheme.is_empty() || u.netloc.is_empty() {
        return "<invalid>".to_string();
    }
    let segs: Vec<&str> = u.path.split('/').filter(|s| !s.is_empty()).collect();
    let masked = if segs.len() > 1 {
        format!("/{}/***", segs[0])
    } else if !segs.is_empty() {
        "/***".to_string()
    } else {
        String::new()
    };
    let host = u.netloc.rsplit('@').next().unwrap_or("");
    format!("{}://{}{}", u.scheme, host, masked)
}

/// Build a `curl -q -K -` stdin configuration so URL tokens, HMAC signatures, and JSON body
/// never appear in process `argv`.
pub fn curl_stdin_config(url: &str, headers: &[(String, String)], body: &[u8]) -> String {
    let mut cfg = String::new();
    cfg.push_str("silent\nshow-error\n");
    cfg.push_str(&format!(
        "max-time = {WEBHOOK_TIMEOUT_SECS}\nconnect-timeout = {WEBHOOK_TIMEOUT_SECS}\n"
    ));
    cfg.push_str(
        "proto = \"=https,http\"\nrequest = \"POST\"\noutput = \"/dev/null\"\nwrite-out = \"%{http_code}\"\n",
    );
    cfg.push_str(&format!("url = {}\n", curl_quote(url)));
    for (k, v) in headers {
        cfg.push_str(&format!("header = {}\n", curl_quote(&format!("{k}: {v}"))));
    }
    cfg.push_str(&format!(
        "data-binary = {}\n",
        curl_quote(&String::from_utf8_lossy(body))
    ));
    cfg
}

fn curl_quote(s: &str) -> String {
    let mut out = String::from("\"");
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\x0b' => out.push_str("\\v"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

// --------------------------------------------------------------------------- Milestone throttling

pub fn hook_meta_key(name: Option<&str>, url: &str, index: usize) -> String {
    if let Some(n) = name.map(str::trim).filter(|s| !s.is_empty()) {
        return format!("hook:{n}");
    }
    let basis = if url.is_empty() {
        index.to_string()
    } else {
        url.to_string()
    };
    let hash = sha1_hex(basis.as_bytes());
    format!("hook:anon-{}", take_chars(&hash, 8))
}

/// Decide whether a problem event should trigger a webhook (`ProblemNew`, `ProblemMilestone`, or `None`)
/// and update bounded per-hook throttle state in [`ProblemStore`].
#[allow(clippy::too_many_arguments)]
pub fn decide_webhook_event(
    meta_key: &str,
    pid: &str,
    count: i64,
    is_new: bool,
    min_delta: i64,
    min_seconds: f64,
    store: &ProblemStore,
    now_unix: f64,
) -> Option<WebhookEventKind> {
    let mut state = match store.meta(meta_key) {
        Some(JsonValue::Object(m)) => m,
        _ => JsonObject::new(),
    };
    let prev = state.get_object(pid).cloned();
    let event = if is_new {
        Some(WebhookEventKind::ProblemNew)
    } else if let Some(prev_obj) = prev {
        let prev_count = prev_obj.get_i64("count").unwrap_or(0);
        let prev_ts = prev_obj.get_f64("ts").unwrap_or(0.0);
        if (count - prev_count) >= min_delta.max(1)
            && (now_unix - prev_ts) >= min_seconds.max(0.0)
        {
            Some(WebhookEventKind::ProblemMilestone)
        } else {
            None
        }
    } else if count >= min_delta.max(1) {
        Some(WebhookEventKind::ProblemMilestone)
    } else {
        None
    };

    if event.is_some() {
        let mut entry = JsonObject::new();
        entry.insert("count", JsonValue::Int(count));
        entry.insert("ts", JsonValue::Float(now_unix));
        state.insert(pid.to_string(), JsonValue::Object(entry));

        if state.len() > MAX_META_KEYS {
            let mut entries: Vec<(String, f64)> = state
                .iter()
                .map(|(k, v)| {
                    let ts = v
                        .as_object()
                        .and_then(|o| o.get_f64("ts"))
                        .unwrap_or(0.0);
                    (k.to_string(), ts)
                })
                .collect();
            entries.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
            let drop_n = state.len() - MAX_META_KEYS;
            for (k, _) in entries.into_iter().take(drop_n) {
                state.remove(&k);
            }
        }
        let _ = store.set_meta(meta_key, JsonValue::Object(state));
    }
    event
}

// --------------------------------------------------------------------------- JSON & Markdown formatting

pub fn severity_str(s: Severity) -> &'static str {
    match s {
        Severity::Info => "info",
        Severity::Warn => "warn",
        Severity::Error => "error",
        Severity::Critical => "critical",
    }
}

pub fn finding_to_json(f: &DoctorFinding) -> JsonValue {
    let mut o = JsonObject::new();
    o.insert("code", JsonValue::from(f.code.as_str()));
    o.insert("severity", JsonValue::from(severity_str(f.severity)));
    o.insert("summary", JsonValue::from(redact_text(&f.summary)));
    o.insert("auto_fixable", JsonValue::Bool(f.auto_fixable));
    JsonValue::Object(o)
}

pub fn repair_outcome_to_json(r: &RepairOutcome) -> JsonValue {
    let mut o = JsonObject::new();
    o.insert("code", JsonValue::from(r.code.as_str()));
    o.insert("fixed", JsonValue::Bool(r.fixed));
    o.insert("detail", JsonValue::from(redact_text(&r.detail)));
    JsonValue::Object(o)
}

pub fn crash_report_to_json(r: &RedactedCrashReport) -> JsonValue {
    let mut o = JsonObject::new();
    o.insert("os", JsonValue::from(r.os.to_string()));
    o.insert("component", JsonValue::from(redact_text(&r.component)));
    o.insert("sanitized_excerpt", JsonValue::from(r.sanitized_excerpt.as_str()));
    JsonValue::Object(o)
}

/// Format a full diagnostic run (OS, findings, and optional repair outcomes) as deterministic JSON.
pub fn format_diagnostics_json(
    os: OsKind,
    findings: &[DoctorFinding],
    outcomes: &[RepairOutcome],
) -> String {
    let mut root = JsonObject::new();
    root.insert("schema_version", JsonValue::Int(WEBHOOK_SCHEMA_VERSION));
    root.insert("os", JsonValue::from(os.to_string()));
    root.insert(
        "findings",
        JsonValue::Array(findings.iter().map(finding_to_json).collect()),
    );
    root.insert(
        "repairs",
        JsonValue::Array(outcomes.iter().map(repair_outcome_to_json).collect()),
    );
    JsonValue::Object(root).to_pretty_string(2)
}

/// Format a redacted developer Markdown report safe to paste into GitHub issues.
pub fn format_developer_markdown(
    os: OsKind,
    findings: &[DoctorFinding],
    crash: Option<&RedactedCrashReport>,
) -> String {
    let mut md = String::new();
    md.push_str("# OSmund Doctor Diagnostic Report\n\n");
    md.push_str(&format!("- **OS**: `{os}`\n"));
    md.push_str(&format!("- **Findings**: {}\n\n", findings.len()));

    if !findings.is_empty() {
        md.push_str("## Findings\n\n");
        for f in findings {
            md.push_str(&format!(
                "- **[{}]** `{}` — {} *(auto-fixable: {})*\n",
                severity_str(f.severity).to_ascii_uppercase(),
                f.code,
                redact_text(&f.summary),
                if f.auto_fixable { "yes" } else { "no" }
            ));
        }
        md.push('\n');
    }

    if let Some(c) = crash {
        md.push_str("## Redacted Crash Excerpt\n\n");
        md.push_str(&format!("- **Component**: `{}`\n\n", redact_text(&c.component)));
        md.push_str("```text\n");
        md.push_str(&c.sanitized_excerpt);
        if !c.sanitized_excerpt.ends_with('\n') {
            md.push('\n');
        }
        md.push_str("```\n");
    }

    md
}

fn non_empty_or<'a>(opt: Option<&'a str>, fallback: &'a str) -> &'a str {
    match opt {
        Some(s) if !s.trim().is_empty() => s,
        _ => fallback,
    }
}

fn extract_origin_tag(problem: &JsonObject) -> &str {
    match problem.get("origin") {
        Some(JsonValue::Object(o)) => non_empty_or(o.get_str("origin"), "unknown"),
        Some(JsonValue::Str(s)) if !s.trim().is_empty() => s.as_str(),
        _ => "unknown",
    }
}
