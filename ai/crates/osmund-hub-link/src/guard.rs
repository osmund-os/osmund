//! Limits, old requests, and the log.

use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::hash::Hash;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::sync::Mutex;
use std::time::Instant;

use osmund_ai_core::link::auth;
use serde_json::{json, Value};

use crate::settings;

/// Poisoning means another connection's thread panicked; what it held is still whole.
pub fn held<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// So many at once, then so many a minute.
pub struct Bucket<K> {
    burst: f64,
    a_minute: f64,
    at: Mutex<HashMap<K, (f64, Instant)>>,
}

impl<K: Hash + Eq> Bucket<K> {
    pub fn new(burst: u32, a_minute: u32) -> Self {
        Bucket { burst: burst.into(), a_minute: a_minute.into(), at: Mutex::default() }
    }
    pub fn take(&self, who: K) -> bool {
        self.take_at(who, Instant::now(), 1.0)
    }
    /// Is there room, without using it?
    pub fn has_room(&self, who: K) -> bool {
        self.take_at(who, Instant::now(), 0.0)
    }
    fn take_at(&self, who: K, now: Instant, cost: f64) -> bool {
        let mut m = held(&self.at);
        if m.len() > 1000 {
            m.retain(|_, (_, t)| now.duration_since(*t).as_secs() < 600);
        }
        let (left, t) = m.get(&who).copied().unwrap_or((self.burst, now));
        let left = (left + now.duration_since(t).as_secs_f64() * self.a_minute / 60.0).min(self.burst);
        let ok = left >= cost.max(1.0);
        m.insert(who, (if ok { left - cost } else { left }, now));
        ok
    }
}

/// Every request counts once.
pub struct Nonces {
    pub epoch: String,
    seen: Mutex<HashMap<(String, String), u64>>,
}

impl Nonces {
    pub fn new() -> std::io::Result<Self> {
        Ok(Nonces { epoch: auth::new_nonce()?, seen: Mutex::default() })
    }
    pub fn fresh(&self, device: &str, epoch: &str, ts: u64, nonce: &str) -> bool {
        self.fresh_at(device, epoch, ts, nonce, auth::now())
    }
    fn fresh_at(&self, device: &str, epoch: &str, ts: u64, nonce: &str, now: u64) -> bool {
        if epoch != self.epoch || ts.abs_diff(now) > auth::SKEW_SECS {
            return false;
        }
        let mut m = held(&self.seen);
        m.retain(|_, until| *until >= now);
        m.len() < 20_000 && m.insert((device.into(), nonce.into()), now + 2 * auth::SKEW_SECS).is_none()
    }
}

/// One line of what happened: which phone, what, on which thread. Never the words.
pub fn log(device: &str, name: &str, op: &str, thread: &str, result: &str) {
    static WRITING: Mutex<()> = Mutex::new(());
    let _one = held(&WRITING);
    let dir = settings::state_dir();
    let file = dir.join("log.jsonl");
    if settings::private_dir(&dir).is_err() {
        return;
    }
    if fs::metadata(&file).is_ok_and(|m| m.len() > 1024 * 1024) {
        let _ = fs::rename(&file, dir.join("log.1.jsonl"));
    }
    if let Ok(mut f) = OpenOptions::new().append(true).create(true).mode(0o600).open(file) {
        let line = json!({"ts": auth::now(), "device": device, "name": name, "op": op, "thread": thread, "result": result});
        let _ = writeln!(f, "{line}");
    }
}

pub fn read_log(last: usize) -> Vec<Value> {
    let dir = settings::state_dir();
    let text: String =
        ["log.1.jsonl", "log.jsonl"].iter().filter_map(|n| fs::read_to_string(dir.join(n)).ok()).collect();
    let all: Vec<Value> = text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
    all[all.len().saturating_sub(last)..].to_vec()
}

/// Blanks what looks like a key or token in every string, as the hub does when it writes events.
/// This is the second look: titles, prompts, diffs and tool output come by here too.
pub fn blank_secrets(v: &mut Value) {
    match v {
        Value::String(s) => {
            if let Some(clean) = blanked(s) {
                *s = clean;
            }
        }
        Value::Array(a) => a.iter_mut().for_each(blank_secrets),
        Value::Object(o) => o.values_mut().for_each(blank_secrets),
        _ => {}
    }
}

fn is_secret(word: &str) -> bool {
    const STARTS: [(&str, usize); 15] = [
        ("sk-", 19), ("ya29.", 21), ("ghp_", 24), ("gho_", 24), ("ghu_", 24), ("ghs_", 24), ("ghr_", 24), ("github_pat_", 30),
        ("AIza", 34), ("xai-", 24), ("xoxb-", 20), ("xoxp-", 20), ("AKIA", 20), ("glpat-", 20), ("hf_", 24),
    ];
    STARTS.iter().any(|(p, n)| word.len() >= *n && word.starts_with(p))
        || (word.starts_with("eyJ") && word.len() > 40 && word.split('.').count() == 3)
}

/// None when there is nothing to blank.
fn blanked(s: &str) -> Option<String> {
    let mut out = String::new();
    let mut found = false;
    let mut rest = s;
    while !rest.is_empty() {
        let word_len = rest.find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))).unwrap_or(rest.len());
        let (word, after) = rest.split_at(word_len);
        found |= is_secret(word);
        out.push_str(if is_secret(word) { "[redacted]" } else { word });
        let gap = after.find(|c: char| c.is_ascii_alphanumeric()).unwrap_or(after.len());
        out.push_str(&after[..gap]);
        rest = &after[gap..];
    }
    while let Some(a) = out.find("-----BEGIN ").filter(|a| out[*a..].lines().next().is_some_and(|l| l.contains("PRIVATE KEY"))) {
        let end = out[a..].find("-----END ").map(|e| a + e).unwrap_or(out.len());
        let end = out[end..].find('\n').map(|n| end + n).unwrap_or(out.len());
        out.replace_range(a..end, "[redacted]");
        found = true;
    }
    found.then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn a_bucket_fills_up_again() {
        let b = Bucket::new(2, 60);
        let t = Instant::now();
        assert!(b.take_at("a", t, 1.0) && b.take_at("a", t, 1.0) && !b.take_at("a", t, 1.0));
        assert!(b.take_at("b", t, 1.0));
        assert!(b.take_at("a", t + Duration::from_secs(1), 1.0));
    }

    #[test]
    fn old_and_repeated_requests() {
        let n = Nonces::new().unwrap();
        let e = n.epoch.clone();
        assert!(n.fresh_at("d", &e, 1000, "a", 1000));
        assert!(!n.fresh_at("d", &e, 1000, "a", 1000), "again");
        assert!(n.fresh_at("other", &e, 1000, "a", 1000));
        assert!(!n.fresh_at("d", &e, 1000, "b", 1061), "old");
        assert!(!n.fresh_at("d", &e, 1100, "c", 1000), "from the future");
        assert!(!n.fresh_at("d", "another", 1000, "d", 1000), "from before a restart");
        assert!(!n.fresh_at("d", &e, 1000, "a", 1060), "still remembered while it could count");
    }

    #[test]
    fn keys_are_blanked_and_words_are_not() {
        let s = |x: &str| blanked(x).unwrap_or_else(|| x.into());
        assert_eq!(s("key=sk-ant-abcdefghijklmnopqrstu, ok"), "key=[redacted], ok");
        assert_eq!(s("\"ghp_abcdefghijklmnopqrstuvwxyz\""), "\"[redacted]\"");
        assert_eq!(s("a\n-----BEGIN OPENSSH PRIVATE KEY-----\nabc\n-----END OPENSSH PRIVATE KEY-----\nb"), "a\n[redacted]\nb");
        for plain in ["sk-", "a sketch of näive — text… 你好", "v1.2.3", "../x", ""] {
            assert_eq!(blanked(plain), None, "{plain}");
        }
    }
}
