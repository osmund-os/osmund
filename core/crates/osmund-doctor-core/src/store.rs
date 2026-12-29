//! Cross-OS problem store with 100% fingerprint & schema parity with `obuntu-doctor`.
//!
//! Stores redacted problem history in `problems.json` (version 1), capped at
//! `MAX_PROBLEMS` (200) and `MAX_BYTES` (1 MB), with atomic writes and regression detection.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::crypto::{to_hex, Sha1Hasher};
use crate::json::{parse_json, JsonObject, JsonValue};
use crate::redact::take_chars;

pub const STORE_SCHEMA_VERSION: i64 = 1;
pub const MAX_PROBLEMS: usize = 200;
pub const MAX_BYTES: usize = 1_000_000;
pub const MAX_EVIDENCE: usize = 6_000;
pub const DEFAULT_KEEP_DAYS: i64 = 30;

/// Current UNIX epoch timestamp as `f64` seconds.
pub fn now_unix_f64() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// Normalise dynamic numbers/hex addresses so `'Update 42 failed at 10:31'` and
/// `'Update 43 failed at 11:02'` collapse into the same fingerprint — byte-for-byte
/// identical to `obuntu-doctor`'s `store::normalise` (single-pass, minimal allocations).
pub fn normalise(text: &str) -> String {
    let trimmed = text.trim();
    let bytes = trimmed.as_bytes();
    let mut out = String::with_capacity(trimmed.len().min(120));
    let mut chars_written = 0usize;
    let mut prev_ws = false;
    let mut i = 0;

    while i < bytes.len() && chars_written < 120 {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            if !prev_ws && chars_written > 0 {
                out.push(' ');
                chars_written += 1;
                prev_ws = true;
            }
            i += 1;
            continue;
        }
        // Match `0x[0-9a-fA-F]+`
        if i + 2 < bytes.len()
            && b == b'0'
            && (bytes[i + 1] == b'x' || bytes[i + 1] == b'X')
            && bytes[i + 2].is_ascii_hexdigit()
        {
            let mut j = i + 2;
            while j < bytes.len() && bytes[j].is_ascii_hexdigit() {
                j += 1;
            }
            out.push('#');
            chars_written += 1;
            prev_ws = false;
            i = j;
            continue;
        }
        // Match `\b\d+\b`
        if b.is_ascii_digit() {
            let before_ok = i == 0 || !is_word_byte(bytes[i - 1]);
            let mut j = i;
            while j < bytes.len() && bytes[j].is_ascii_digit() {
                j += 1;
            }
            let after_ok = j == bytes.len() || !is_word_byte(bytes[j]);
            if before_ok && after_ok {
                out.push('#');
                chars_written += 1;
                prev_ws = false;
                i = j;
                continue;
            }
            for &db in &bytes[i..j] {
                if chars_written >= 120 {
                    break;
                }
                out.push(db as char);
                chars_written += 1;
            }
            prev_ws = false;
            i = j;
            continue;
        }
        if b < 0x80 {
            out.push(b.to_ascii_lowercase() as char);
            chars_written += 1;
            prev_ws = false;
            i += 1;
        } else {
            let ch = trimmed[i..].chars().next().unwrap();
            if ch.is_whitespace() {
                if !prev_ws && chars_written > 0 {
                    out.push(' ');
                    chars_written += 1;
                    prev_ws = true;
                }
            } else {
                for lc in ch.to_lowercase() {
                    if chars_written >= 120 {
                        break;
                    }
                    out.push(lc);
                    chars_written += 1;
                }
                prev_ws = false;
            }
            i += ch.len_utf8();
        }
    }

    if out.ends_with(' ') {
        out.pop();
    }
    out
}

fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// Deterministic 10-hex SHA-1 problem ID matching `obuntu-doctor::store::fingerprint`.
/// Zero intermediate heap allocations on ASCII inputs.
pub fn fingerprint(kind: &str, subject: &str, extra: &str) -> String {
    let mut h = Sha1Hasher::new();
    h.update(kind.as_bytes());
    h.update(b"|");
    if subject.is_ascii() {
        let mut stack_buf = [0u8; 128];
        for chunk in subject.as_bytes().chunks(128) {
            for (dst, &src) in stack_buf.iter_mut().zip(chunk.iter()) {
                *dst = src.to_ascii_lowercase();
            }
            h.update(&stack_buf[..chunk.len()]);
        }
    } else {
        let lower = subject.to_lowercase();
        h.update(lower.as_bytes());
    }
    h.update(b"|");
    if !extra.is_empty() {
        if extra.is_ascii() {
            let mut stack_buf = [0u8; 120];
            let n = normalise_ascii_into(extra, &mut stack_buf);
            h.update(&stack_buf[..n]);
        } else {
            let norm = normalise(extra);
            h.update(norm.as_bytes());
        }
    }
    let digest = h.finalize();
    to_hex(&digest[..5])
}

/// Zero-allocation ASCII fast-path matching [`normalise`] byte-for-byte.
fn normalise_ascii_into(text: &str, out: &mut [u8; 120]) -> usize {
    let bytes = text.trim().as_bytes();
    let mut written = 0usize;
    let mut prev_ws = false;
    let mut i = 0;

    while i < bytes.len() && written < 120 {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            if !prev_ws && written > 0 {
                out[written] = b' ';
                written += 1;
                prev_ws = true;
            }
            i += 1;
            continue;
        }
        if i + 2 < bytes.len()
            && b == b'0'
            && (bytes[i + 1] == b'x' || bytes[i + 1] == b'X')
            && bytes[i + 2].is_ascii_hexdigit()
        {
            let mut j = i + 2;
            while j < bytes.len() && bytes[j].is_ascii_hexdigit() {
                j += 1;
            }
            out[written] = b'#';
            written += 1;
            prev_ws = false;
            i = j;
            continue;
        }
        if b.is_ascii_digit() {
            let before_ok = i == 0 || !is_word_byte(bytes[i - 1]);
            let mut j = i;
            while j < bytes.len() && bytes[j].is_ascii_digit() {
                j += 1;
            }
            let after_ok = j == bytes.len() || !is_word_byte(bytes[j]);
            if before_ok && after_ok {
                out[written] = b'#';
                written += 1;
                prev_ws = false;
                i = j;
                continue;
            }
            for &db in &bytes[i..j] {
                if written >= 120 {
                    break;
                }
                out[written] = db;
                written += 1;
            }
            prev_ws = false;
            i = j;
            continue;
        }
        out[written] = b.to_ascii_lowercase();
        written += 1;
        prev_ws = false;
        i += 1;
    }
    if written > 0 && out[written - 1] == b' ' {
        written -= 1;
    }
    written
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DoctorConfig {
    pub enabled: bool,
    pub notify: bool,
    pub keep_days: i64,
}

impl Default for DoctorConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            notify: true,
            keep_days: DEFAULT_KEEP_DAYS,
        }
    }
}

impl DoctorConfig {
    pub fn from_json(val: &JsonValue) -> Self {
        let mut cfg = Self::default();
        if let Some(obj) = val.as_object() {
            if let Some(v) = obj.get("enabled") {
                cfg.enabled = v.is_truthy();
            }
            if let Some(v) = obj.get("notify") {
                cfg.notify = v.is_truthy();
            }
            if let Some(v) = obj.get("keep_days") {
                cfg.keep_days = match v {
                    JsonValue::Int(i) => *i,
                    JsonValue::Float(f) => *f as i64,
                    JsonValue::Str(s) => s.trim().parse().unwrap_or(DEFAULT_KEEP_DAYS),
                    JsonValue::Bool(b) => *b as i64,
                    _ => DEFAULT_KEEP_DAYS,
                };
            }
        }
        cfg
    }

    pub fn to_json(&self) -> JsonValue {
        let mut obj = JsonObject::new();
        obj.insert("enabled", JsonValue::Bool(self.enabled));
        obj.insert("notify", JsonValue::Bool(self.notify));
        obj.insert("keep_days", JsonValue::Int(self.keep_days));
        JsonValue::Object(obj)
    }
}

#[derive(Debug, Clone)]
pub struct DoctorPaths {
    pub state_dir: PathBuf,
    pub config_dir: PathBuf,
    pub hooks_file: PathBuf,
    pub router_seen_file: PathBuf,
}

impl DoctorPaths {
    /// Resolve default OSmund Doctor paths for the current platform and environment.
    pub fn osmund_default() -> Self {
        let home = user_home_dir();
        let state_base = env_nonempty("OSMUND_DOCTOR_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                if cfg!(windows) {
                    env_nonempty("LOCALAPPDATA")
                        .map(PathBuf::from)
                        .unwrap_or_else(|| home.join("AppData").join("Local"))
                        .join("osmund")
                        .join("doctor")
                } else {
                    env_nonempty("XDG_STATE_HOME")
                        .map(PathBuf::from)
                        .unwrap_or_else(|| home.join(".local").join("state"))
                        .join("osmund")
                        .join("doctor")
                }
            });
        let config_dir = if cfg!(windows) {
            env_nonempty("APPDATA")
                .map(PathBuf::from)
                .unwrap_or_else(|| home.join("AppData").join("Roaming"))
                .join("osmund")
        } else {
            env_nonempty("XDG_CONFIG_HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| home.join(".config"))
                .join("osmund")
        };
        let hooks_file = env_nonempty("OSMUND_DOCTOR_HOOKS")
            .map(PathBuf::from)
            .unwrap_or_else(|| config_dir.join("doctor-hooks.json"));
        let router_seen_file = state_base
            .parent()
            .unwrap_or(&state_base)
            .join("doctor-router-seen.json");
        Self {
            state_dir: state_base,
            config_dir,
            hooks_file,
            router_seen_file,
        }
    }

    /// Resolve legacy `obuntu-doctor` paths (strictly read-only source for migration).
    pub fn legacy_obuntu_default() -> Self {
        let home = user_home_dir();
        let state_parent = env_nonempty("XDG_STATE_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".local").join("state"))
            .join("obuntu");
        let state_dir = env_nonempty("OBUNTU_DOCTOR_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| state_parent.join("doctor"));
        let config_dir = env_nonempty("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".config"))
            .join("obuntu");
        let hooks_file = env_nonempty("OBUNTU_DOCTOR_HOOKS")
            .map(PathBuf::from)
            .unwrap_or_else(|| config_dir.join("doctor-hooks.json"));
        let router_seen_file = state_parent.join("doctor-router-seen.json");
        Self {
            state_dir,
            config_dir,
            hooks_file,
            router_seen_file,
        }
    }

    /// Everything under a single root directory (for tests or isolated runs).
    pub fn under(root: &Path) -> Self {
        let state_parent = root.join("state");
        let config_dir = root.join("config");
        Self {
            state_dir: state_parent.join("doctor"),
            hooks_file: config_dir.join("doctor-hooks.json"),
            router_seen_file: state_parent.join("doctor-router-seen.json"),
            config_dir,
        }
    }

    /// Primary OSmund runtime directory (`$OSMUND_RUNTIME_DIR` -> `$XDG_RUNTIME_DIR/osmund` -> `/run/osmund`).
    pub fn osmund_runtime_dir() -> PathBuf {
        env_nonempty("OSMUND_RUNTIME_DIR")
            .map(PathBuf::from)
            .or_else(|| env_nonempty("XDG_RUNTIME_DIR").map(|d| PathBuf::from(d).join("osmund")))
            .unwrap_or_else(|| {
                if cfg!(windows) {
                    env_nonempty("LOCALAPPDATA")
                        .map(PathBuf::from)
                        .unwrap_or_else(|| user_home_dir().join("AppData").join("Local"))
                        .join("osmund")
                        .join("run")
                } else {
                    PathBuf::from("/run/osmund")
                }
            })
    }

    /// Primary OSmund log directory (`/var/log/osmund` on Linux/Headless, `%LOCALAPPDATA%\osmund\logs` on Windows).
    pub fn osmund_log_dir() -> PathBuf {
        if cfg!(windows) {
            env_nonempty("LOCALAPPDATA")
                .map(PathBuf::from)
                .unwrap_or_else(|| user_home_dir().join("AppData").join("Local"))
                .join("osmund")
                .join("logs")
        } else {
            PathBuf::from("/var/log/osmund")
        }
    }

    pub fn problems_file(&self) -> PathBuf {
        self.state_dir.join("problems.json")
    }

    pub fn drafts_dir(&self) -> PathBuf {
        self.state_dir.join("drafts")
    }

    pub fn config_file(&self) -> PathBuf {
        self.config_dir.join("doctor.json")
    }

    pub fn migration_marker_file(&self) -> PathBuf {
        self.state_dir.join("migration.json")
    }
}

pub fn env_nonempty(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.trim().is_empty())
}

pub fn user_home_dir() -> PathBuf {
    env_nonempty("HOME")
        .or_else(|| env_nonempty("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Write `content` atomically to `path` (temp file in same dir + rename), with private
/// permissions (`0o700` dir, `0o600` file) on Unix.
pub fn atomic_write(path: &Path, content: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        create_private_dir_all(parent)?;
    }
    let tmp = path.with_extension(format!(
        "tmp.{}.{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    fs::write(&tmp, content.as_bytes())?;
    set_private_file_perms(&tmp);
    fs::rename(&tmp, path)?;
    Ok(())
}

pub fn create_private_dir_all(dir: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

fn set_private_file_perms(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
}

/// Persistent problem store backed by `problems.json`.
#[derive(Debug, Clone)]
pub struct ProblemStore {
    pub paths: DoctorPaths,
}

impl ProblemStore {
    pub fn new(paths: DoctorPaths) -> Self {
        Self { paths }
    }

    pub fn load_config(&self) -> DoctorConfig {
        match fs::read_to_string(self.paths.config_file())
            .ok()
            .and_then(|s| parse_json(&s).ok())
        {
            Some(v) => DoctorConfig::from_json(&v),
            None => DoctorConfig::default(),
        }
    }

    pub fn save_config(&self, cfg: &DoctorConfig) -> std::io::Result<()> {
        atomic_write(&self.paths.config_file(), &cfg.to_json().to_pretty_string(2))
    }

    pub fn read_raw(&self) -> JsonObject {
        if let Ok(text) = fs::read_to_string(self.paths.problems_file()) {
            if let Ok(JsonValue::Object(obj)) = parse_json(&text) {
                if obj.get_object("problems").is_some() {
                    return obj;
                }
            }
        }
        empty_store_doc()
    }

    pub fn write_raw(&self, doc: &mut JsonObject, now: f64) -> std::io::Result<()> {
        self.trim(doc, now);
        atomic_write(
            &self.paths.problems_file(),
            &JsonValue::Object(doc.clone()).to_compact_string(),
        )
    }

    fn trim(&self, doc: &mut JsonObject, now: f64) {
        let keep_days = self.load_config().keep_days;
        let cutoff = now - (keep_days * 86_400) as f64;

        let expired: Vec<String> = doc
            .get_object("problems")
            .map(|probs| {
                probs
                    .iter()
                    .filter(|(_, v)| {
                        let Some(o) = v.as_object() else { return false };
                        let last_seen = o.get_f64("last_seen").unwrap_or(0.0);
                        let status = o.get_str("status").unwrap_or("new");
                        last_seen < cutoff && status != "new"
                    })
                    .map(|(k, _)| k.to_string())
                    .collect()
            })
            .unwrap_or_default();

        if let Some(JsonValue::Object(probs)) = doc.get_mut("problems") {
            for pid in expired {
                self.drop_drafts(&pid);
                probs.remove(&pid);
            }
        }

        // Size & count cap: evict oldest handled problems first, newest unhandled last.
        let mut order: Vec<(String, bool, f64)> = doc
            .get_object("problems")
            .map(|probs| {
                probs
                    .iter()
                    .map(|(k, v)| {
                        let is_new = v
                            .as_object()
                            .and_then(|o| o.get_str("status"))
                            .unwrap_or("new")
                            == "new";
                        let last_seen = v
                            .as_object()
                            .and_then(|o| o.get_f64("last_seen"))
                            .unwrap_or(0.0);
                        (k.to_string(), is_new, last_seen)
                    })
                    .collect()
            })
            .unwrap_or_default();

        order.sort_by(|a, b| {
            a.1.cmp(&b.1)
                .then_with(|| a.2.partial_cmp(&b.2).unwrap_or(std::cmp::Ordering::Equal))
        });

        for (victim, _, _) in order {
            let count = doc
                .get_object("problems")
                .map(JsonObject::len)
                .unwrap_or(0);
            if count <= MAX_PROBLEMS {
                if count <= 1 {
                    break;
                }
                let encoded_len = JsonValue::Object(doc.clone()).to_compact_string().len();
                if encoded_len <= MAX_BYTES {
                    break;
                }
            }
            self.drop_drafts(&victim);
            if let Some(JsonValue::Object(probs)) = doc.get_mut("problems") {
                probs.remove(&victim);
            }
        }
    }

    /// Record a redacted event object into `problems.json`.
    /// Returns `(problem_obj, is_new)` where `is_new` is true for a brand-new problem
    /// or one that regressed after being marked `"fixed"`.
    pub fn record(&self, ev: &JsonObject, now: Option<f64>) -> Result<(JsonObject, bool), String> {
        let now = now.filter(|t| *t != 0.0).unwrap_or_else(now_unix_f64);
        let mut doc = self.read_raw();
        let pid = ev
            .get_str("fp")
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "event missing non-empty 'fp' fingerprint".to_string())?
            .to_string();

        let existing = doc
            .get_object("problems")
            .and_then(|m| m.get(&pid))
            .and_then(JsonValue::as_object)
            .cloned();

        let is_new = existing
            .as_ref()
            .map(|p| p.get_str("status") == Some("fixed"))
            .unwrap_or(true);

        let mut prob = match existing {
            None => {
                let mut o = JsonObject::new();
                o.insert("id", JsonValue::Str(pid.clone()));
                o.insert("first_seen", JsonValue::Float(now));
                o.insert("count", JsonValue::Int(0));
                o.insert("status", JsonValue::Str("new".to_string()));
                o.insert("fixes_applied", JsonValue::Array(Vec::new()));
                o.insert("reports", JsonValue::Array(Vec::new()));
                o
            }
            Some(mut p) => {
                if p.get_str("status") == Some("fixed") {
                    let reg = p.get_i64("regressed").unwrap_or(0) + 1;
                    p.insert("status", JsonValue::Str("new".to_string()));
                    p.insert("regressed", JsonValue::Int(reg));
                    p.insert("diagnosis", JsonValue::Null);
                }
                p
            }
        };

        for k in ["kind", "title", "subject", "unit", "origin", "source", "os"] {
            if let Some(v) = ev.get(k) {
                prob.insert(k, v.clone());
            }
        }
        prob.insert("last_seen", JsonValue::Float(now));
        let add = ev.get_i64("count").unwrap_or(1);
        let prev_count = prob.get_i64("count").unwrap_or(0);
        prob.insert("count", JsonValue::Int(prev_count + add));

        if let Some(evid) = ev.get_object("evidence") {
            let mut capped = JsonObject::new();
            for (k, v) in evid.iter() {
                let s = match v {
                    JsonValue::Str(s) => s.clone(),
                    other => other.to_compact_string(),
                };
                capped.insert(k, JsonValue::Str(take_chars(&s, MAX_EVIDENCE)));
            }
            prob.insert("evidence", JsonValue::Object(capped));
        }

        if let Some(JsonValue::Object(probs)) = doc.get_mut("problems") {
            probs.insert(pid, JsonValue::Object(prob.clone()));
        }
        self.write_raw(&mut doc, now)
            .map_err(|e| format!("failed to persist problems.json: {e}"))?;
        Ok((prob, is_new))
    }

    pub fn all(&self) -> Vec<JsonObject> {
        let doc = self.read_raw();
        let mut items: Vec<JsonObject> = doc
            .get_object("problems")
            .map(|m| {
                m.values()
                    .filter_map(JsonValue::as_object)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        items.sort_by(|a, b| {
            let ta = a.get_f64("last_seen").unwrap_or(0.0);
            let tb = b.get_f64("last_seen").unwrap_or(0.0);
            tb.partial_cmp(&ta).unwrap_or(std::cmp::Ordering::Equal)
        });
        items
    }

    pub fn get(&self, pid: &str) -> Option<JsonObject> {
        let doc = self.read_raw();
        let probs = doc.get_object("problems")?;
        if let Some(v) = probs.get(pid).and_then(JsonValue::as_object) {
            return Some(v.clone());
        }
        if pid.chars().count() >= 4 {
            let hits: Vec<&JsonObject> = probs
                .iter()
                .filter(|(k, _)| k.starts_with(pid))
                .filter_map(|(_, v)| v.as_object())
                .collect();
            if hits.len() == 1 {
                return Some(hits[0].clone());
            }
        }
        None
    }

    pub fn update(&self, pid: &str, fields: Vec<(&str, JsonValue)>) -> Option<JsonObject> {
        self.update_at(pid, fields, now_unix_f64())
    }

    pub fn update_at(
        &self,
        pid: &str,
        fields: Vec<(&str, JsonValue)>,
        now: f64,
    ) -> Option<JsonObject> {
        let mut doc = self.read_raw();
        let updated = {
            let probs = doc.get_mut("problems")?.as_object_mut()?;
            let prob = probs.get_mut(pid)?.as_object_mut()?;
            for (k, v) in fields {
                prob.insert(k, v);
            }
            prob.clone()
        };
        let _ = self.write_raw(&mut doc, now);
        Some(updated)
    }

    pub fn meta(&self, key: &str) -> Option<JsonValue> {
        self.read_raw().get_object("meta")?.get(key).cloned()
    }

    pub fn set_meta(&self, key: &str, value: JsonValue) -> std::io::Result<()> {
        let mut doc = self.read_raw();
        if !matches!(doc.get("meta"), Some(JsonValue::Object(_))) {
            doc.insert("meta", JsonValue::Object(JsonObject::new()));
        }
        if let Some(JsonValue::Object(meta)) = doc.get_mut("meta") {
            meta.insert(key, value);
        }
        self.write_raw(&mut doc, now_unix_f64())
    }

    pub fn forget(&self, pid: Option<&str>) -> usize {
        let mut doc = self.read_raw();
        let ids: Vec<String> = match pid {
            None => doc
                .get_object("problems")
                .map(|m| m.keys().map(str::to_string).collect())
                .unwrap_or_default(),
            Some(id) => {
                if doc.get_object("problems").and_then(|m| m.get(id)).is_some() {
                    vec![id.to_string()]
                } else {
                    Vec::new()
                }
            }
        };
        if let Some(JsonValue::Object(probs)) = doc.get_mut("problems") {
            for id in &ids {
                self.drop_drafts(id);
                probs.remove(id);
            }
        }
        if pid.is_none() {
            doc.insert("meta", JsonValue::Object(JsonObject::new()));
        }
        let _ = self.write_raw(&mut doc, now_unix_f64());
        ids.len()
    }

    pub fn append_list(&self, pid: &str, key: &str, item: JsonValue) -> Option<JsonObject> {
        let prob = self.get(pid)?;
        let mut list = prob
            .get_array(key)
            .map(|a| a.to_vec())
            .unwrap_or_default();
        if list.len() >= 20 {
            let drain_n = list.len() - 19;
            list.drain(0..drain_n);
        }
        list.push(item);
        self.update(pid, vec![(key, JsonValue::Array(list))])
    }

    pub fn save_draft(&self, pid: &str, name: &str, text: &str) -> std::io::Result<PathBuf> {
        let p = self.paths.drafts_dir().join(format!("{pid}.{name}"));
        atomic_write(&p, text)?;
        Ok(p)
    }

    pub fn load_draft(&self, pid: &str, name: &str) -> Option<String> {
        fs::read_to_string(self.paths.drafts_dir().join(format!("{pid}.{name}"))).ok()
    }

    fn drop_drafts(&self, pid: &str) {
        let dir = self.paths.drafts_dir();
        if let Ok(rd) = fs::read_dir(&dir) {
            let prefix = format!("{pid}.");
            for entry in rd.flatten() {
                if entry.file_name().to_string_lossy().starts_with(&prefix) {
                    let _ = fs::remove_file(entry.path());
                }
            }
        }
    }
}

pub fn empty_store_doc() -> JsonObject {
    let mut doc = JsonObject::new();
    doc.insert("version", JsonValue::Int(STORE_SCHEMA_VERSION));
    doc.insert("problems", JsonValue::Object(JsonObject::new()));
    doc.insert("meta", JsonValue::Object(JsonObject::new()));
    doc
}
