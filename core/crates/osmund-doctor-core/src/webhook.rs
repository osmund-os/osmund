//! Zero-PII webhook event formatting, HMAC-SHA256 signing, HTTPS enforcement,
//! milestone throttling, and JSON/Markdown diagnostic report formatting.

use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use osmund_core::OsKind;

use crate::crypto::{hmac_sha256_hex, sha1_hex};
use crate::json::{parse_json, JsonObject, JsonValue};
use crate::redact::{redact_text, take_chars};
use crate::store::{atomic_write, now_unix_f64, ProblemStore};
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

// --------------------------------------------------------------------------- Hooks Config & Delivery

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebhookEndpoint {
    pub name: String,
    pub url: String,
    pub secret: String,
    pub enabled: bool,
    pub min_repeat_delta: i64,
    pub min_repeat_seconds: i64,
    pub legacy_compat: bool,
}

impl WebhookEndpoint {
    pub fn from_json(obj: &JsonObject) -> Option<Self> {
        let url = obj.get_str("url")?.trim().to_string();
        if url.is_empty() {
            return None;
        }
        Some(Self {
            name: obj.get_str("name").unwrap_or("").trim().to_string(),
            url,
            secret: obj.get_str("secret").unwrap_or("").to_string(),
            enabled: obj.get("enabled").map(JsonValue::is_truthy).unwrap_or(true),
            min_repeat_delta: obj
                .get_i64("min_repeat_delta")
                .unwrap_or(DEFAULT_MIN_REPEAT_DELTA),
            min_repeat_seconds: obj
                .get_i64("min_repeat_seconds")
                .unwrap_or(DEFAULT_MIN_REPEAT_SECONDS),
            legacy_compat: obj
                .get("legacy_compat")
                .map(JsonValue::is_truthy)
                .unwrap_or(true),
        })
    }

    pub fn to_json(&self) -> JsonValue {
        let mut o = JsonObject::new();
        o.insert("name", JsonValue::from(self.name.as_str()));
        o.insert("url", JsonValue::from(self.url.as_str()));
        if !self.secret.is_empty() {
            o.insert("secret", JsonValue::from(self.secret.as_str()));
        }
        o.insert("enabled", JsonValue::Bool(self.enabled));
        o.insert("min_repeat_delta", JsonValue::Int(self.min_repeat_delta));
        o.insert("min_repeat_seconds", JsonValue::Int(self.min_repeat_seconds));
        JsonValue::Object(o)
    }

    /// Safe display view with URL tokens masked and secret replaced by a boolean indicator.
    pub fn to_redacted_json(&self) -> JsonValue {
        let mut o = JsonObject::new();
        o.insert("name", JsonValue::from(self.display_name()));
        o.insert("url", JsonValue::from(redact_url(&self.url)));
        o.insert("signed", JsonValue::Bool(!self.secret.is_empty()));
        o.insert("enabled", JsonValue::Bool(self.enabled));
        o.insert("min_repeat_delta", JsonValue::Int(self.min_repeat_delta));
        o.insert("min_repeat_seconds", JsonValue::Int(self.min_repeat_seconds));
        JsonValue::Object(o)
    }

    pub fn display_name(&self) -> String {
        if self.name.is_empty() {
            redact_url(&self.url)
        } else {
            self.name.clone()
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HooksConfig {
    pub webhooks: Vec<WebhookEndpoint>,
    pub commands: Vec<Vec<String>>,
}

impl HooksConfig {
    pub fn load(path: &Path) -> Self {
        if !path.is_file() {
            return Self::default();
        }
        let Ok(text) = fs::read_to_string(path) else {
            return Self::default();
        };
        let Ok(JsonValue::Object(obj)) = parse_json(&text) else {
            return Self::default();
        };
        let webhooks = obj
            .get_array("webhooks")
            .map(|arr| {
                arr.iter()
                    .filter_map(JsonValue::as_object)
                    .filter_map(WebhookEndpoint::from_json)
                    .collect()
            })
            .unwrap_or_default();
        let commands = obj
            .get_array("commands")
            .map(|arr| {
                arr.iter()
                    .filter_map(JsonValue::as_array)
                    .filter(|cmd| !cmd.is_empty() && cmd.iter().all(|a| a.as_str().is_some()))
                    .map(|cmd| {
                        cmd.iter()
                            .filter_map(JsonValue::as_str)
                            .map(str::to_string)
                            .collect()
                    })
                    .collect()
            })
            .unwrap_or_default();
        Self { webhooks, commands }
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let mut obj = JsonObject::new();
        obj.insert(
            "webhooks",
            JsonValue::Array(self.webhooks.iter().map(WebhookEndpoint::to_json).collect()),
        );
        obj.insert(
            "commands",
            JsonValue::Array(
                self.commands
                    .iter()
                    .map(|argv| {
                        JsonValue::Array(argv.iter().map(|a| JsonValue::from(a.as_str())).collect())
                    })
                    .collect(),
            ),
        );
        atomic_write(path, &(JsonValue::Object(obj).to_pretty_string(2) + "\n"))
    }

    /// Add or update a named webhook endpoint after enforcing HTTPS/loopback URL rules.
    pub fn add_webhook(&mut self, endpoint: WebhookEndpoint) -> Result<(), String> {
        if endpoint.name.trim().is_empty() {
            return Err("webhook --name is required".to_string());
        }
        if !url_allowed(&endpoint.url) {
            return Err(format!(
                "refused non-HTTPS webhook URL ({})",
                redact_url(&endpoint.url)
            ));
        }
        if let Some(existing) = self
            .webhooks
            .iter_mut()
            .find(|w| w.name == endpoint.name)
        {
            *existing = endpoint;
        } else {
            self.webhooks.push(endpoint);
        }
        Ok(())
    }

    pub fn remove_webhook(&mut self, name: &str) -> bool {
        let before = self.webhooks.len();
        self.webhooks.retain(|w| w.name != name);
        self.webhooks.len() != before
    }

    pub fn to_redacted_json(&self) -> JsonValue {
        let mut obj = JsonObject::new();
        obj.insert(
            "webhooks",
            JsonValue::Array(
                self.webhooks
                    .iter()
                    .map(WebhookEndpoint::to_redacted_json)
                    .collect(),
            ),
        );
        obj.insert(
            "commands",
            JsonValue::Array(
                self.commands
                    .iter()
                    .map(|argv| {
                        JsonValue::Array(argv.iter().map(|a| JsonValue::from(a.as_str())).collect())
                    })
                    .collect(),
            ),
        );
        JsonValue::Object(obj)
    }
}

/// Delivery transport for webhooks and local hook commands (real `curl`/process or test double).
pub trait HookTransport {
    fn post_webhook(
        &mut self,
        url: &str,
        headers: &[(String, String)],
        body: &[u8],
    ) -> Result<u16, String>;
    fn spawn_command(
        &mut self,
        argv: &[String],
        extra_env: &HashMap<String, String>,
    ) -> Result<(), String>;
}

/// Production transport delivering webhooks via `curl -q -K -` (secrets on stdin, never argv)
/// and spawning local hook commands with `OSMUND_DOCTOR_*` + legacy `OBUNTU_DOCTOR_*` env vars.
#[derive(Debug, Default)]
pub struct SystemHookTransport;

impl HookTransport for SystemHookTransport {
    fn post_webhook(
        &mut self,
        url: &str,
        headers: &[(String, String)],
        body: &[u8],
    ) -> Result<u16, String> {
        let cfg = curl_stdin_config(url, headers, body);
        let mut child = Command::new("curl")
            .args(["-q", "-K", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("failed to launch curl: {e}"))?;
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(cfg.as_bytes());
        }
        let output = child
            .wait_with_output()
            .map_err(|e| format!("curl wait failed: {e}"))?;
        if !output.status.success() {
            let err = String::from_utf8_lossy(&output.stderr);
            let msg = err.lines().last().unwrap_or("curl failed").trim().to_string();
            return Err(msg);
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        stdout
            .trim()
            .parse::<u16>()
            .map_err(|_| "no HTTP status returned from curl".to_string())
    }

    fn spawn_command(
        &mut self,
        argv: &[String],
        extra_env: &HashMap<String, String>,
    ) -> Result<(), String> {
        let Some((prog, args)) = argv.split_first() else {
            return Err("empty hook command".to_string());
        };
        Command::new(prog)
            .args(args)
            .envs(extra_env)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("failed to spawn {prog}: {e}"))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookDeliveryResult {
    pub target: String,
    pub event: String,
    pub ok: bool,
    pub status: Option<u16>,
    pub error: Option<String>,
}

impl HookDeliveryResult {
    pub fn to_json(&self) -> JsonValue {
        let mut o = JsonObject::new();
        o.insert("target", JsonValue::from(self.target.as_str()));
        o.insert("event", JsonValue::from(self.event.as_str()));
        o.insert("ok", JsonValue::Bool(self.ok));
        if let Some(st) = self.status {
            o.insert("status", JsonValue::Int(i64::from(st)));
        }
        if let Some(ref e) = self.error {
            o.insert("error", JsonValue::from(e.as_str()));
        }
        JsonValue::Object(o)
    }
}

/// Deliver one webhook endpoint with strict HTTPS check and HMAC-SHA256 signing.
pub fn deliver_webhook_endpoint<T: HookTransport + ?Sized>(
    hook: &WebhookEndpoint,
    payload: &JsonValue,
    event: WebhookEventKind,
    transport: &mut T,
) -> HookDeliveryResult {
    let name = hook.display_name();
    if !url_allowed(&hook.url) {
        return HookDeliveryResult {
            target: name,
            event: event.as_str().to_string(),
            ok: false,
            status: None,
            error: Some(format!(
                "refused non-HTTPS webhook URL ({})",
                redact_url(&hook.url)
            )),
        };
    }
    let body = payload.to_compact_string().into_bytes();
    let headers = build_webhook_headers(
        if hook.secret.is_empty() {
            None
        } else {
            Some(hook.secret.as_str())
        },
        &body,
        hook.legacy_compat,
    );
    match transport.post_webhook(&hook.url, &headers, &body) {
        Ok(code) => HookDeliveryResult {
            target: name,
            event: event.as_str().to_string(),
            ok: (200..300).contains(&code),
            status: Some(code),
            error: None,
        },
        Err(e) => HookDeliveryResult {
            target: name,
            event: event.as_str().to_string(),
            ok: false,
            status: None,
            error: Some(e),
        },
    }
}

/// Deliver one local command hook with zero-PII metadata environment variables
/// (`OSMUND_DOCTOR_*` plus transitional `OBUNTU_DOCTOR_*`).
pub fn deliver_local_command<T: HookTransport + ?Sized>(
    argv: &[String],
    problem: &JsonObject,
    event: WebhookEventKind,
    os: OsKind,
    transport: &mut T,
) -> HookDeliveryResult {
    let prog = argv.first().cloned().unwrap_or_default();
    if argv.is_empty() {
        return HookDeliveryResult {
            target: prog,
            event: event.as_str().to_string(),
            ok: false,
            status: None,
            error: Some("empty command".to_string()),
        };
    }
    let pid = non_empty_or(problem.get_str("id"), "test").to_string();
    let count = problem
        .get_i64("count")
        .filter(|&n| n > 0)
        .unwrap_or(1)
        .to_string();
    let kind = non_empty_or(problem.get_str("kind"), "crash").to_string();
    let origin = extract_origin_tag(problem).to_string();
    let ev = event.as_str().to_string();

    let mut env = HashMap::new();
    for prefix in ["OSMUND_DOCTOR", "OBUNTU_DOCTOR"] {
        env.insert(format!("{prefix}_PROBLEM_ID"), pid.clone());
        env.insert(format!("{prefix}_EVENT"), ev.clone());
        env.insert(format!("{prefix}_COUNT"), count.clone());
        env.insert(format!("{prefix}_KIND"), kind.clone());
        env.insert(format!("{prefix}_ORIGIN"), origin.clone());
        env.insert(format!("{prefix}_OS"), os.to_string());
    }
    match transport.spawn_command(argv, &env) {
        Ok(()) => HookDeliveryResult {
            target: prog,
            event: ev,
            ok: true,
            status: None,
            error: None,
        },
        Err(e) => HookDeliveryResult {
            target: prog,
            event: ev,
            ok: false,
            status: None,
            error: Some(e),
        },
    }
}

/// Evaluate all enabled webhooks & local commands for one ingested problem, respecting
/// per-hook milestone throttling stored in `store.meta`.
pub fn dispatch_hooks<T: HookTransport + ?Sized>(
    problem: &JsonObject,
    is_new: bool,
    os: OsKind,
    store: &ProblemStore,
    now_unix: Option<f64>,
    transport: &mut T,
) -> Vec<HookDeliveryResult> {
    let cfg = HooksConfig::load(&store.paths.hooks_file);
    if cfg.webhooks.is_empty() && cfg.commands.is_empty() {
        return Vec::new();
    }
    let now = now_unix.filter(|t| *t > 0.0).unwrap_or_else(now_unix_f64);
    let pid = non_empty_or(problem.get_str("id"), "test");
    let count = problem.get_i64("count").filter(|&n| n > 0).unwrap_or(1);

    let mut results = Vec::new();
    for (idx, hook) in cfg.webhooks.iter().enumerate() {
        if !hook.enabled {
            continue;
        }
        let key = hook_meta_key(
            if hook.name.is_empty() {
                None
            } else {
                Some(hook.name.as_str())
            },
            &hook.url,
            idx,
        );
        if let Some(event) = decide_webhook_event(
            &key,
            pid,
            count,
            is_new,
            hook.min_repeat_delta,
            hook.min_repeat_seconds as f64,
            store,
            now,
        ) {
            let payload = build_webhook_payload(problem, event, os, Some(now));
            results.push(deliver_webhook_endpoint(hook, &payload, event, transport));
        }
    }
    for (idx, argv) in cfg.commands.iter().enumerate() {
        let key = format!("cmd:{idx}");
        if let Some(event) = decide_webhook_event(
            &key,
            pid,
            count,
            is_new,
            DEFAULT_MIN_REPEAT_DELTA,
            DEFAULT_MIN_REPEAT_SECONDS as f64,
            store,
            now,
        ) {
            results.push(deliver_local_command(argv, problem, event, os, transport));
        }
    }
    results
}

/// Synchronously deliver a zero-PII `problem.test` event to enabled hooks (or one named webhook).
pub fn test_hooks<T: HookTransport + ?Sized>(
    problem: Option<&JsonObject>,
    name_filter: Option<&str>,
    hooks_path: &Path,
    os: OsKind,
    transport: &mut T,
) -> Vec<HookDeliveryResult> {
    let cfg = HooksConfig::load(hooks_path);
    let fallback = {
        let mut o = JsonObject::new();
        o.insert("id", JsonValue::from("hook-test"));
        o.insert("kind", JsonValue::from("crash"));
        o.insert("count", JsonValue::Int(1));
        o.insert("origin", JsonValue::from("osmund"));
        o
    };
    let prob = problem.unwrap_or(&fallback);
    let payload = build_webhook_payload(prob, WebhookEventKind::ProblemTest, os, None);

    let mut results = Vec::new();
    for hook in &cfg.webhooks {
        if let Some(name) = name_filter {
            if hook.name != name {
                continue;
            }
        } else if !hook.enabled {
            continue;
        }
        results.push(deliver_webhook_endpoint(
            hook,
            &payload,
            WebhookEventKind::ProblemTest,
            transport,
        ));
    }
    if name_filter.is_none() {
        for argv in &cfg.commands {
            results.push(deliver_local_command(
                argv,
                prob,
                WebhookEventKind::ProblemTest,
                os,
                transport,
            ));
        }
    }
    results
}
