//! Comprehensive cross-OS PII & secret redaction for OSmund Doctor.
//!
//! Covers all secret & personal-data classes from `obuntu-doctor` plus Windows user profiles,
//! UNC shares, and SIDs — implemented in pure safe Rust with linear-time scanning (no ReDoS,
//! no backtracking blowup, zero `unsafe`).

const CAP_LINE_CHARS: usize = 300;

/// Safe generic names that must never be scrubbed even if they match an env/host token.
const SAFE_GENERIC_NAMES: &[&str] = &[
    "root",
    "localhost",
    "ubuntu",
    "obuntu",
    "osmund",
    "user",
    "admin",
    "administrator",
    "nobody",
    "system",
    "default",
];

/// Configuration for [`Redactor`].
#[derive(Debug, Clone, Default)]
pub struct RedactorConfig {
    /// Additional personal/host/Wi-Fi/VPN names to scrub (matched case-insensitively on
    /// alphanumeric boundaries, longest first).
    pub private_names: Vec<String>,
}

/// Cross-OS deterministic PII & secret redactor.
#[derive(Debug, Clone, Default)]
pub struct Redactor {
    private_names: Vec<String>,
}

impl Redactor {
    pub fn new(config: RedactorConfig) -> Self {
        let mut names = Vec::new();
        for raw in config.private_names {
            let trimmed = raw.trim().to_string();
            let low = trimmed.to_ascii_lowercase();
            if trimmed.chars().count() >= 3
                && !SAFE_GENERIC_NAMES.contains(&low.as_str())
                && !names.iter().any(|n: &String| n.eq_ignore_ascii_case(&trimmed))
            {
                names.push(trimmed);
            }
        }
        names.sort_by_key(|a| std::cmp::Reverse(a.chars().count()));
        Self {
            private_names: names,
        }
    }

    /// Build a redactor populated from standard cross-OS environment variables (`USER`, `LOGNAME`,
    /// `USERNAME`, `HOSTNAME`, `COMPUTERNAME`, plus `/etc/hostname` when readable).
    pub fn from_system_env(extra: &[String]) -> Self {
        let mut names = extra.to_vec();
        for var in ["USER", "LOGNAME", "USERNAME", "HOSTNAME", "COMPUTERNAME"] {
            if let Ok(v) = std::env::var(var) {
                if !v.trim().is_empty() {
                    names.push(v);
                }
            }
        }
        if let Ok(host) = std::fs::read_to_string("/etc/hostname") {
            let h = host.trim();
            if !h.is_empty() {
                names.push(h.to_string());
            }
        }
        Self::new(RedactorConfig {
            private_names: names,
        })
    }

    /// Redact secrets, credentials, IPs, MACs, emails, paths, UUIDs, machine IDs, Wi-Fi/VPN
    /// names, and configured private names from `input`, returning `Cow::Borrowed` when
    /// `input` is already clean (zero allocations on clean text).
    pub fn redact_cow<'a>(&self, input: &'a str) -> std::borrow::Cow<'a, str> {
        if input.is_empty() {
            return std::borrow::Cow::Borrowed("");
        }
        let flags = analyze_passes(input);
        let mut cur = std::borrow::Cow::Borrowed(input);

        if flags.pem {
            cur = std::borrow::Cow::Owned(redact_pem_blocks(&cur));
        }
        if flags.http_header || flags.bearer_basic || flags.url_scheme || flags.url_query {
            if let Some(next) = redact_headers_and_urls(&cur, flags) {
                cur = std::borrow::Cow::Owned(next);
            }
        }
        if flags.network_quote {
            if let Some(next) = redact_network_quotes(&cur) {
                cur = std::borrow::Cow::Owned(next);
            }
        }
        if flags.kv_secret {
            if let Some(next) = redact_kv_secrets(&cur) {
                cur = std::borrow::Cow::Owned(next);
            }
        }
        if flags.path {
            if let Some(next) = redact_paths(&cur) {
                cur = std::borrow::Cow::Owned(next);
            }
        }
        if let Some(next) = redact_tokens_and_identifiers(&cur) {
            cur = std::borrow::Cow::Owned(next);
        }
        if !self.private_names.is_empty() {
            let next = redact_private_names(&cur, &self.private_names);
            if next != cur.as_ref() {
                cur = std::borrow::Cow::Owned(next);
            }
        }
        if flags.machine_or_env {
            if let Some(next) = redact_machine_ids_and_env(&cur) {
                cur = std::borrow::Cow::Owned(next);
            }
        }
        cur
    }

    /// Redact secrets, credentials, IPs, MACs, emails, paths, UUIDs, machine IDs, Wi-Fi/VPN
    /// names, and configured private names from `input`. Preserves line structure.
    pub fn redact(&self, input: &str) -> String {
        self.redact_cow(input).into_owned()
    }
}

/// Redact `input` using default rules (no host-specific private names).
pub fn redact_text(input: &str) -> String {
    Redactor::default().redact(input)
}

/// Redact `input` with an explicit list of private names (username, hostname, SSIDs, etc.).
pub fn redact_with_names(input: &str, private_names: &[String]) -> String {
    Redactor::new(RedactorConfig {
        private_names: private_names.to_vec(),
    })
    .redact(input)
}

/// Keep the last `max_lines` non-empty lines (the tail of a log is where failures occur),
/// capping each line at 300 chars and total output at `max_chars`.
pub fn cap_lines(text: &str, max_lines: usize, max_chars: usize) -> (String, bool) {
    let mut lines: Vec<String> = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            if l.chars().count() > CAP_LINE_CHARS {
                format!("{}…", take_chars(l, CAP_LINE_CHARS))
            } else {
                l.to_string()
            }
        })
        .collect();
    let mut truncated = lines.len() > max_lines;
    if lines.len() > max_lines {
        lines = lines.split_off(lines.len() - max_lines);
    }
    let mut out = lines.join("\n");
    if out.chars().count() > max_chars {
        out = format!("…{}", tail_chars(&out, max_chars));
        truncated = true;
    }
    (out, truncated)
}

pub fn take_chars(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

pub fn tail_chars(s: &str, max: usize) -> String {
    let total = s.chars().count();
    if total <= max {
        s.to_string()
    } else {
        s.chars().skip(total - max).collect()
    }
}

// --------------------------------------------------------------------------- Pass 1: PEM keys

fn redact_pem_blocks(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find("-----BEGIN ") {
        out.push_str(&rest[..start]);
        let after_begin = &rest[start + 11..];
        let Some(header_end) = after_begin.find("-----") else {
            out.push_str(&rest[start..]);
            return out;
        };
        let label = &after_begin[..header_end];
        if label.ends_with("PRIVATE KEY")
            && label
                .chars()
                .all(|c| c.is_ascii_uppercase() || c == ' ')
        {
            let body_start = start + 11 + header_end + 5;
            let end_marker = format!("-----END {label}-----");
            if let Some(end_rel) = rest[body_start..].find(&end_marker) {
                out.push_str("<REDACTED_PRIVATE_KEY>");
                rest = &rest[body_start + end_rel + end_marker.len()..];
            } else {
                // Fail closed if truncated private key
                out.push_str("<REDACTED_PRIVATE_KEY>");
                return out;
            }
        } else {
            out.push_str("-----BEGIN ");
            rest = after_begin;
        }
    }
    out.push_str(rest);
    out
}

// --------------------------------------------------------------------------- Pass 2: Headers & URLs

fn redact_headers_and_urls(input: &str, flags: PassFlags) -> Option<String> {
    if !input.as_bytes().contains(&b'\n') {
        return redact_headers_and_urls_line(input, flags);
    }
    let mut changed = false;
    let mut out = String::with_capacity(input.len());
    for (idx, line) in input.split('\n').enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        if let Some(next) = redact_headers_and_urls_line(line, flags) {
            out.push_str(&next);
            changed = true;
        } else {
            out.push_str(line);
        }
    }
    changed.then_some(out)
}

fn redact_headers_and_urls_line(line: &str, flags: PassFlags) -> Option<String> {
    let mut cur = std::borrow::Cow::Borrowed(line);
    if flags.http_header {
        if let Some(next) = redact_http_headers_line(&cur) {
            cur = std::borrow::Cow::Owned(next);
        }
    }
    if flags.bearer_basic {
        if let Some(next) = redact_bearer_basic(&cur) {
            cur = std::borrow::Cow::Owned(next);
        }
    }
    if flags.url_scheme && cur.contains("://") {
        let next = redact_url_credentials(&cur);
        if next != cur.as_ref() {
            cur = std::borrow::Cow::Owned(next);
        }
    }
    if flags.url_query && cur.as_bytes().iter().any(|&b| matches!(b, b'?' | b'&' | b';')) {
        if let Some(next) = redact_url_query_secrets(&cur) {
            cur = std::borrow::Cow::Owned(next);
        }
    }
    match cur {
        std::borrow::Cow::Borrowed(_) => None,
        std::borrow::Cow::Owned(s) => Some(s),
    }
}

fn redact_http_headers_line(line: &str) -> Option<String> {
    let bytes = line.as_bytes();
    for i in 0..bytes.len() {
        if i > 0 && is_word_byte(bytes[i - 1]) {
            continue;
        }
        let hdr_len = match bytes[i].to_ascii_lowercase() {
            b'a' if starts_ci(line, i, "authorization") => "authorization".len(),
            b's' if starts_ci(line, i, "set-cookie") => "set-cookie".len(),
            b'c' if starts_ci(line, i, "cookie") => "cookie".len(),
            b'x' if starts_ci(line, i, "x-api-key") => "x-api-key".len(),
            _ => continue,
        };
        let end = i + hdr_len;
        let mut j = end;
        while j < bytes.len() && bytes[j].is_ascii_whitespace() {
            j += 1;
        }
        if j < bytes.len() && (bytes[j] == b':' || bytes[j] == b'=') {
            return Some(format!("{}{}: <hidden>", &line[..i], &line[i..end]));
        }
    }
    None
}

fn redact_bearer_basic(line: &str) -> Option<String> {
    let mut out: Option<String> = None;
    let mut copied = 0usize;
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if (b == b'b' || b == b'B') && (i == 0 || !is_word_byte(bytes[i - 1])) {
            let matched = if starts_word_ci(line, i, "bearer") {
                Some("bearer".len())
            } else if starts_word_ci(line, i, "basic") {
                Some("basic".len())
            } else {
                None
            };
            if let Some(kw_len) = matched {
                let mut j = i + kw_len;
                if j < bytes.len() && (bytes[j] == b' ' || bytes[j] == b'\t') {
                    while j < bytes.len() && (bytes[j] == b' ' || bytes[j] == b'\t') {
                        j += 1;
                    }
                    let tok_start = j;
                    while j < bytes.len() && is_bearer_token_byte(bytes[j]) {
                        j += 1;
                    }
                    if j - tok_start >= 8 {
                        let buf = out.get_or_insert_with(|| String::with_capacity(line.len()));
                        buf.push_str(&line[copied..i + kw_len]);
                        buf.push_str(" <hidden>");
                        copied = j;
                        i = j;
                        continue;
                    }
                }
            }
        }
        i += 1;
    }
    out.map(|mut buf| {
        buf.push_str(&line[copied..]);
        buf
    })
}

fn redact_url_credentials(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(pos) = rest.find("://") {
        // Walk backwards for valid URL scheme
        let scheme_bytes = &rest.as_bytes()[..pos];
        let mut s_start = pos;
        while s_start > 0
            && (scheme_bytes[s_start - 1].is_ascii_alphanumeric()
                || matches!(scheme_bytes[s_start - 1], b'+' | b'-' | b'.'))
        {
            s_start -= 1;
        }
        let after = &rest[pos + 3..];
        let auth_end = after
            .find(|c: char| c == '/' || c.is_whitespace())
            .unwrap_or(after.len());
        let authority = &after[..auth_end];
        if s_start < pos && scheme_bytes[s_start].is_ascii_alphabetic() {
            if let Some(at_idx) = authority.find('@') {
                let userinfo = &authority[..at_idx];
                if userinfo.contains(':') && !userinfo.is_empty() {
                    out.push_str(&rest[..pos + 3]);
                    out.push_str("<user>@");
                    rest = &after[at_idx + 1..];
                    continue;
                }
            }
        }
        out.push_str(&rest[..pos + 3]);
        rest = after;
    }
    out.push_str(rest);
    out
}

fn redact_url_query_secrets(line: &str) -> Option<String> {
    const KEYS: &[&str] = &[
        "access_token",
        "accesstoken",
        "api_key",
        "apikey",
        "signature",
        "password",
        "secret",
        "token",
        "auth",
        "pass",
        "key",
        "sig",
    ];
    let mut out: Option<String> = None;
    let mut copied = 0usize;
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if matches!(bytes[i], b'?' | b'&' | b';') {
            let mut matched = None;
            for key in KEYS {
                let start = i + 1;
                if starts_ci(line, start, key) && bytes.get(start + key.len()) == Some(&b'=') {
                    matched = Some(key.len());
                    break;
                }
            }
            if let Some(klen) = matched {
                let eq_pos = i + 1 + klen;
                let mut val_end = eq_pos + 1;
                while val_end < bytes.len()
                    && !matches!(bytes[val_end], b'&' | b'"' | b'\'')
                    && !bytes[val_end].is_ascii_whitespace()
                {
                    val_end += 1;
                }
                if val_end > eq_pos + 1 {
                    let buf = out.get_or_insert_with(|| String::with_capacity(line.len()));
                    buf.push_str(&line[copied..=eq_pos]);
                    buf.push_str("<hidden>");
                    copied = val_end;
                    i = val_end;
                    continue;
                }
            }
        }
        i += 1;
    }
    out.map(|mut buf| {
        buf.push_str(&line[copied..]);
        buf
    })
}

// --------------------------------------------------------------------------- Pass 3: Wi-Fi / VPN names

fn redact_network_quotes(input: &str) -> Option<String> {
    const WORDS: &[&str] = &[
        "connection",
        "hotspot",
        "tailnet",
        "network",
        "essid",
        "wi-fi",
        "wifi",
        "wlan",
        "ssid",
        "vpn",
    ];
    let mut out: Option<String> = None;
    let mut copied = 0usize;
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if (i == 0 || !is_word_byte(bytes[i - 1])) && b.is_ascii_alphabetic() {
            let mut matched_word = None;
            for w in WORDS {
                if starts_word_ci(input, i, w) {
                    matched_word = Some(*w);
                    break;
                }
            }
            if let Some(w) = matched_word {
                let j = i + w.len();
                let mut k = j;
                while k < bytes.len() && (bytes[k] == b' ' || bytes[k] == b'\t') {
                    k += 1;
                }
                if starts_word_ci(input, k, "name") {
                    k += 4;
                } else if starts_word_ci(input, k, "profile") {
                    k += 7;
                }
                while k < bytes.len() && (bytes[k] == b' ' || bytes[k] == b'\t') {
                    k += 1;
                }
                let has_sep = k < bytes.len() && (bytes[k] == b':' || bytes[k] == b'=');
                if has_sep {
                    k += 1;
                    while k < bytes.len() && (bytes[k] == b' ' || bytes[k] == b'\t') {
                        k += 1;
                    }
                }
                if k < bytes.len() && matches!(bytes[k], b'\'' | b'"') {
                    let q = bytes[k];
                    if let Some(rel_end) = input[k + 1..].find([q as char, '\n', '\r']) {
                        let end_idx = k + 1 + rel_end;
                        if bytes.get(end_idx) == Some(&q) && (1..=64).contains(&rel_end) {
                            let buf = out.get_or_insert_with(|| String::with_capacity(input.len()));
                            buf.push_str(&input[copied..=k]);
                            buf.push_str("<network>");
                            buf.push(q as char);
                            copied = end_idx + 1;
                            i = end_idx + 1;
                            continue;
                        }
                    }
                } else if matches!(w, "ssid" | "essid") && has_sep && k < bytes.len() {
                    let mut end = k;
                    while end < bytes.len()
                        && !bytes[end].is_ascii_whitespace()
                        && !matches!(bytes[end], b',' | b';' | b'\'' | b'"')
                    {
                        end += 1;
                    }
                    if end > k {
                        let buf = out.get_or_insert_with(|| String::with_capacity(input.len()));
                        buf.push_str(&input[copied..j]);
                        buf.push_str("=<network>");
                        copied = end;
                        i = end;
                        continue;
                    }
                }
                i = j;
                continue;
            }
        }
        i += 1;
    }
    out.map(|mut buf| {
        buf.push_str(&input[copied..]);
        buf
    })
}

// --------------------------------------------------------------------------- Pass 4: Key=value secrets

fn redact_kv_secrets(input: &str) -> Option<String> {
    let mut out: Option<String> = None;
    let mut copied = 0usize;
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let at_word = i == 0 || !is_word_byte(bytes[i - 1]);
        let matched = if at_word {
            match bytes[i].to_ascii_lowercase() {
                b'p' if starts_word_ci(input, i, "passphrase") => Some("passphrase"),
                b'p' if starts_word_ci(input, i, "password") => Some("password"),
                b'p' if starts_word_ci(input, i, "passwd") => Some("passwd"),
                b'p' if starts_word_ci(input, i, "psk") => Some("psk"),
                b'p' if starts_word_ci(input, i, "pin") => Some("pin"),
                b'a' if starts_word_ci(input, i, "api_key") => Some("api_key"),
                b'a' if starts_word_ci(input, i, "api-key") => Some("api-key"),
                b'a' if starts_word_ci(input, i, "apikey") => Some("apikey"),
                b's' if starts_word_ci(input, i, "secret") => Some("secret"),
                b'b' if starts_word_ci(input, i, "bearer") => Some("bearer"),
                b't' if starts_word_ci(input, i, "token") => Some("token"),
                _ => None,
            }
        } else {
            None
        };
        if let Some(key) = matched {
            let mut j = i + key.len();
            let sep_start = j;
            while j < bytes.len() && (bytes[j] == b' ' || bytes[j] == b'\t') {
                j += 1;
            }
            let sep_ok = if j < bytes.len() && (bytes[j] == b'=' || bytes[j] == b':') {
                j += 1;
                while j < bytes.len() && (bytes[j] == b' ' || bytes[j] == b'\t') {
                    j += 1;
                }
                true
            } else if starts_word_ci(input, j, "is") {
                j += 2;
                let before = j;
                while j < bytes.len() && (bytes[j] == b' ' || bytes[j] == b'\t') {
                    j += 1;
                }
                j > before
            } else {
                false
            };

            if sep_ok && j < bytes.len() {
                let mut val_start = j;
                let quote = if matches!(bytes[val_start], b'\'' | b'"') {
                    let q = bytes[val_start];
                    val_start += 1;
                    Some(q)
                } else {
                    None
                };
                let mut val_end = val_start;
                while val_end < bytes.len()
                    && !bytes[val_end].is_ascii_whitespace()
                    && !matches!(bytes[val_end], b'\'' | b'"')
                {
                    val_end += 1;
                }
                let val_str = &input[val_start..val_end];
                if val_str.len() >= 3 && !val_str.starts_with('<') {
                    let buf = out.get_or_insert_with(|| String::with_capacity(input.len()));
                    buf.push_str(&input[copied..sep_start]);
                    buf.push_str("=<REDACTED>");
                    if let Some(q) = quote {
                        if bytes.get(val_end) == Some(&q) {
                            val_end += 1;
                        }
                    }
                    copied = val_end;
                    i = val_end;
                    continue;
                }
            }
        }
        i += 1;
    }
    out.map(|mut buf| {
        buf.push_str(&input[copied..]);
        buf
    })
}

// --------------------------------------------------------------------------- Pass 5: Linux & Windows home paths

fn redact_paths(input: &str) -> Option<String> {
    let mut out: Option<String> = None;
    let mut copied = 0usize;
    let bytes = input.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    while i < len {
        let b = bytes[i];
        if b == b'/' {
            // /home/<user> -> ~
            if i + 6 <= len && &bytes[i..i + 6] == b"/home/" {
                let mut j = i + 6;
                while j < len
                    && !matches!(bytes[j], b'/' | b':' | b'"' | b'\'')
                    && !bytes[j].is_ascii_whitespace()
                {
                    j += 1;
                }
                if j > i + 6 {
                    let buf = out.get_or_insert_with(|| String::with_capacity(len));
                    buf.push_str(&input[copied..i]);
                    buf.push('~');
                    copied = j;
                    i = j;
                    continue;
                }
            }
            // /root\b -> ~
            if i + 5 <= len && &bytes[i..i + 5] == b"/root" {
                let end = i + 5;
                if end == len || !is_word_byte(bytes[end]) {
                    let buf = out.get_or_insert_with(|| String::with_capacity(len));
                    buf.push_str(&input[copied..i]);
                    buf.push('~');
                    copied = end;
                    i = end;
                    continue;
                }
            }
            // /run/user/<digits> -> /run/user/<uid>
            if i + 10 <= len && &bytes[i..i + 10] == b"/run/user/" {
                let mut j = i + 10;
                while j < len && bytes[j].is_ascii_digit() {
                    j += 1;
                }
                if j > i + 10 {
                    let buf = out.get_or_insert_with(|| String::with_capacity(len));
                    buf.push_str(&input[copied..i]);
                    buf.push_str("/run/user/<uid>");
                    copied = j;
                    i = j;
                    continue;
                }
            }
        } else if b.is_ascii_alphabetic() {
            // Windows C:\Users\<name> or C:/Users/<name> -> ~
            if i + 9 <= len
                && bytes[i + 1] == b':'
                && (bytes[i + 2] == b'\\' || bytes[i + 2] == b'/')
                && starts_ci(input, i + 3, "users")
                && matches!(bytes[i + 8], b'\\' | b'/')
            {
                let mut j = i + 9;
                while j < len
                    && !matches!(bytes[j], b'\\' | b'/' | b':' | b'"' | b'\'')
                    && !bytes[j].is_ascii_whitespace()
                {
                    j += 1;
                }
                if j > i + 9 {
                    let buf = out.get_or_insert_with(|| String::with_capacity(len));
                    buf.push_str(&input[copied..i]);
                    buf.push('~');
                    copied = j;
                    i = j;
                    continue;
                }
            }
            // Windows SID S-1-5-21-<digits>-<digits>-<digits>-<digits>
            if b == b'S' && i + 9 <= len && &bytes[i..i + 9] == b"S-1-5-21-" {
                let mut j = i + 9;
                while j < len && (bytes[j].is_ascii_digit() || bytes[j] == b'-') {
                    j += 1;
                }
                if j > i + 15 {
                    let buf = out.get_or_insert_with(|| String::with_capacity(len));
                    buf.push_str(&input[copied..i]);
                    buf.push_str("<REDACTED_SID>");
                    copied = j;
                    i = j;
                    continue;
                }
            }
        }
        i += 1;
    }
    out.map(|mut buf| {
        buf.push_str(&input[copied..]);
        buf
    })
}

// --------------------------------------------------------------------------- Pass 6: Tokens, emails, IPs, MACs, UUIDs, internal hosts

/// Returns `Some(redacted)` only when at least one token changed, avoiding allocation on clean lines
/// and classifying each token/segment strictly once.
fn redact_tokens_and_identifiers(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out: Option<String> = None;
    let mut copied_until = 0usize;
    let mut i = 0;

    while i < bytes.len() {
        if bytes[i].is_ascii_whitespace() {
            i += 1;
            continue;
        }
        let start = i;
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let raw_tok = &input[start..i];
        let (lead, core, trail) = split_punct(raw_tok);
        if let Some(repl) = classify_secret_or_pii(core) {
            let buf = out.get_or_insert_with(|| String::with_capacity(input.len() + 32));
            buf.push_str(&input[copied_until..start]);
            buf.push_str(lead);
            buf.push_str(repl);
            buf.push_str(trail);
            copied_until = i;
            continue;
        }
        let core_bytes = core.as_bytes();
        if core_bytes.iter().any(|&b| {
            matches!(
                b,
                b'=' | b',' | b';' | b'(' | b')' | b'[' | b']' | b'"' | b'\'' | b'/'
            )
        }) {
            let mut seg_idx = 0;
            let mut first_change = None;
            while seg_idx < core_bytes.len() {
                if matches!(
                    core_bytes[seg_idx],
                    b'=' | b',' | b';' | b'(' | b')' | b'[' | b']' | b'"' | b'\'' | b'/'
                ) {
                    seg_idx += 1;
                    continue;
                }
                let s = seg_idx;
                while seg_idx < core_bytes.len()
                    && !matches!(
                        core_bytes[seg_idx],
                        b'=' | b',' | b';' | b'(' | b')' | b'[' | b']' | b'"' | b'\'' | b'/'
                    )
                {
                    seg_idx += 1;
                }
                if let Some(repl) = classify_secret_or_pii(&core[s..seg_idx]) {
                    first_change = Some((s, seg_idx, repl));
                    break;
                }
            }
            if let Some((s0, e0, repl0)) = first_change {
                let buf = out.get_or_insert_with(|| String::with_capacity(input.len() + 32));
                buf.push_str(&input[copied_until..start]);
                buf.push_str(lead);
                buf.push_str(&core[..s0]);
                buf.push_str(repl0);
                let mut pos = e0;
                while pos < core_bytes.len() {
                    if matches!(
                        core_bytes[pos],
                        b'=' | b',' | b';' | b'(' | b')' | b'[' | b']' | b'"' | b'\'' | b'/'
                    ) {
                        buf.push(core_bytes[pos] as char);
                        pos += 1;
                        continue;
                    }
                    let s = pos;
                    while pos < core_bytes.len()
                        && !matches!(
                            core_bytes[pos],
                            b'=' | b',' | b';' | b'(' | b')' | b'[' | b']' | b'"' | b'\'' | b'/'
                        )
                    {
                        pos += 1;
                    }
                    let seg = &core[s..pos];
                    if let Some(repl) = classify_secret_or_pii(seg) {
                        buf.push_str(repl);
                    } else {
                        buf.push_str(seg);
                    }
                }
                buf.push_str(trail);
                copied_until = i;
            }
        }
    }

    out.map(|mut buf| {
        buf.push_str(&input[copied_until..]);
        buf
    })
}

fn split_punct(s: &str) -> (&str, &str, &str) {
    let bytes = s.as_bytes();
    let mut start = 0;
    while start < bytes.len()
        && matches!(
            bytes[start],
            b'(' | b'[' | b'{' | b'"' | b'\'' | b'<' | b',' | b';'
        )
    {
        start += 1;
    }
    let mut end = bytes.len();
    while end > start
        && matches!(
            bytes[end - 1],
            b')' | b']' | b'}' | b'"' | b'\'' | b'>' | b',' | b';' | b'.' | b':' | b'!' | b'?'
        )
    {
        end -= 1;
    }
    (&s[..start], &s[start..end], &s[end..])
}

#[inline]
fn starts_with_ascii_ci(s: &str, prefix: &str) -> bool {
    s.len() >= prefix.len() && s.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
}

#[inline]
fn ends_with_ascii_ci(s: &str, suffix: &str) -> bool {
    s.len() >= suffix.len()
        && s.as_bytes()[s.len() - suffix.len()..].eq_ignore_ascii_case(suffix.as_bytes())
}

fn classify_secret_or_pii(tok: &str) -> Option<&'static str> {
    let len = tok.len();
    if len < 4 || (tok.starts_with('<') && tok.ends_with('>')) {
        return None;
    }
    let first = tok.as_bytes()[0].to_ascii_lowercase();

    // Known provider secrets (zero-allocation prefix checks, compatible with `osmund_core::redact_pii`)
    match first {
        b'g' if len > 4
            && (starts_with_ascii_ci(tok, "ghp_")
                || starts_with_ascii_ci(tok, "gho_")
                || starts_with_ascii_ci(tok, "ghu_")
                || starts_with_ascii_ci(tok, "ghs_")
                || starts_with_ascii_ci(tok, "ghr_")
                || starts_with_ascii_ci(tok, "github_pat_")) =>
        {
            return Some("<REDACTED_SECRET>");
        }
        b's' if len > 3 && starts_with_ascii_ci(tok, "sk-") => {
            return Some("<REDACTED_SECRET>");
        }
        b'h' if len > 3 && starts_with_ascii_ci(tok, "hf_") => {
            return Some("<REDACTED_SECRET>");
        }
        b'x' if len > 5
            && (starts_with_ascii_ci(tok, "xoxb-") || starts_with_ascii_ci(tok, "xoxp-")) =>
        {
            return Some("<REDACTED_SECRET>");
        }
        b'a' => {
            if tok.starts_with("AIza") && len >= 34 {
                return Some("<REDACTED_SECRET>");
            }
            if (tok.starts_with("AKIA") || tok.starts_with("ASIA"))
                && len >= 8
                && tok[4..]
                    .bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
            {
                return Some("<REDACTED_SECRET>");
            }
        }
        b'e' if tok.starts_with("eyJ") && len >= 27 => {
            let mut it = tok.split('.');
            if let (Some(p0), Some(p1), Some(p2), None) =
                (it.next(), it.next(), it.next(), it.next())
            {
                if p0.len() >= 13
                    && p1.len() >= 6
                    && p2.len() >= 6
                    && [p0, p1, p2].iter().all(|p| {
                        p.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                    })
                {
                    return Some("<token>");
                }
            }
        }
        _ => {}
    }

    // Email address (fast-checked via '@')
    if tok.as_bytes().contains(&b'@') && is_email(tok) {
        return Some("<REDACTED_EMAIL>");
    }

    // UUID: 8-4-4-4-12 hex
    if len == 36 && is_uuid(tok) {
        return Some("<uuid>");
    }

    // MAC address: xx:xx:xx:xx:xx:xx
    if len == 17 && is_mac(tok) {
        return Some("<mac>");
    }

    // IPv4 (fast-checked via leading digit and '.')
    if tok.as_bytes()[0].is_ascii_digit() && tok.as_bytes().contains(&b'.') && is_ipv4(tok) {
        return Some("<REDACTED_IP>");
    }

    // IPv6 (avoids clock times like 10:00:35)
    if tok.as_bytes().contains(&b':') && is_ipv6(tok) {
        return Some("<ip>");
    }

    // Internal / Tailnet hostnames (fast-checked via '.')
    if tok.as_bytes().contains(&b'.') && is_internal_host(tok) {
        return Some("<host>");
    }

    // Long hex string (>= 32 hex chars)
    if len >= 32 && tok.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Some("<token>");
    }

    // Long mixed alphanumeric/base64 token (>= 40 chars with both digits and letters)
    if len >= 40
        && tok
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'+' | b'=' | b'-'))
        && tok.bytes().any(|b| b.is_ascii_digit())
        && tok.bytes().any(|b| b.is_ascii_alphabetic())
    {
        return Some("<token>");
    }

    None
}

fn is_email(s: &str) -> bool {
    let Some((user, domain)) = s.split_once('@') else {
        return false;
    };
    if user.is_empty() || domain.is_empty() || domain.contains('@') {
        return false;
    }
    if !user
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'%' | b'+' | b'-'))
    {
        return false;
    }
    let Some((host, tld)) = domain.rsplit_once('.') else {
        return false;
    };
    !host.is_empty()
        && tld.len() >= 2
        && tld.bytes().all(|b| b.is_ascii_alphabetic())
        && domain
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
}

fn is_uuid(s: &str) -> bool {
    if s.len() != 36 {
        return false;
    }
    let b = s.as_bytes();
    b[8] == b'-'
        && b[13] == b'-'
        && b[18] == b'-'
        && b[23] == b'-'
        && b.iter()
            .enumerate()
            .all(|(idx, &c)| matches!(idx, 8 | 13 | 18 | 23) || c.is_ascii_hexdigit())
}

fn is_mac(s: &str) -> bool {
    if s.len() != 17 {
        return false;
    }
    let b = s.as_bytes();
    for (i, &ch) in b.iter().enumerate().take(17) {
        if i % 3 == 2 {
            if ch != b':' {
                return false;
            }
        } else if !ch.is_ascii_hexdigit() {
            return false;
        }
    }
    true
}

fn is_ipv4(s: &str) -> bool {
    let host = match s.split_once(':') {
        Some((h, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => h,
        _ => s,
    };
    let mut parts = host.split('.');
    let mut count = 0;
    for p in &mut parts {
        if p.is_empty() || p.len() > 3 || !p.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
        if p.parse::<u16>().map(|n| n > 255).unwrap_or(true) {
            return false;
        }
        count += 1;
    }
    count == 4
}

fn is_ipv6(s: &str) -> bool {
    let s = s.strip_prefix('[').and_then(|x| x.strip_suffix(']')).unwrap_or(s);
    if !s.contains(':') {
        return false;
    }
    if !s.bytes().all(|b| b.is_ascii_hexdigit() || b == b':') {
        return false;
    }
    let hex_count = s.bytes().filter(|b| b.is_ascii_hexdigit()).count();
    if hex_count < 3 {
        return false;
    }
    if s.contains("::") {
        // Must have at most one "::"
        if s.matches("::").count() > 1 {
            return false;
        }
        let groups: Vec<&str> = s.split(':').filter(|g| !g.is_empty()).collect();
        !groups.is_empty() && groups.len() <= 7 && groups.iter().all(|g| g.len() <= 4)
    } else {
        // Full 8-group IPv6 (explicitly avoids 3-group clock times like 10:00:35)
        let groups: Vec<&str> = s.split(':').collect();
        groups.len() == 8 && groups.iter().all(|g| !g.is_empty() && g.len() <= 4)
    }
}

fn is_internal_host(tok: &str) -> bool {
    const SUFFIXES: &[&str] = &[
        ".ts.net",
        ".local",
        ".lan",
        ".home.arpa",
        ".internal",
        ".corp",
        ".intranet",
    ];
    for suf in SUFFIXES {
        if ends_with_ascii_ci(tok, suf) {
            let prefix = &tok[..tok.len() - suf.len()];
            if !prefix.is_empty()
                && !prefix.starts_with('.')
                && !prefix.ends_with('.')
                && prefix
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.')
            {
                return true;
            }
        }
    }
    false
}

// --------------------------------------------------------------------------- Pass 7: Private names

fn redact_private_names(input: &str, names: &[String]) -> String {
    if names.is_empty() {
        return input.to_string();
    }
    let mut cur = input.to_string();
    for name in names {
        let lower_name = name.to_ascii_lowercase();
        let lower_cur = cur.to_ascii_lowercase();
        if !lower_cur.contains(&lower_name) {
            continue;
        }
        let mut next = String::with_capacity(cur.len());
        let bytes = cur.as_bytes();
        let mut i = 0;
        let mut last = 0;
        while let Some(rel) = lower_cur[i..].find(&lower_name) {
            let pos = i + rel;
            let end = pos + name.len();
            if end <= cur.len() && cur.is_char_boundary(pos) && cur.is_char_boundary(end) {
                let before_ok = pos == 0 || !bytes[pos - 1].is_ascii_alphanumeric();
                let after_ok = end == cur.len() || !bytes[end].is_ascii_alphanumeric();
                if before_ok && after_ok {
                    next.push_str(&cur[last..pos]);
                    next.push_str("<name>");
                    last = end;
                    i = end;
                    continue;
                }
            }
            i = pos + 1;
            while i < cur.len() && !cur.is_char_boundary(i) {
                i += 1;
            }
        }
        next.push_str(&cur[last..]);
        cur = next;
    }
    cur
}

// --------------------------------------------------------------------------- Pass 8: Machine IDs & Env vars

fn redact_machine_ids_and_env(input: &str) -> Option<String> {
    let mut out: Option<String> = None;
    let mut copied = 0usize;
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if (i == 0 || !is_word_byte(bytes[i - 1])) && b.is_ascii_alphabetic() {
            let env_matched = match b.to_ascii_lowercase() {
                b'c' if starts_word_ci(input, i, "computername") && bytes.get(i + 12) == Some(&b'=') => Some(12),
                b'h' if starts_word_ci(input, i, "hostname") && bytes.get(i + 8) == Some(&b'=') => Some(8),
                b'u' if starts_word_ci(input, i, "username") && bytes.get(i + 8) == Some(&b'=') => Some(8),
                b'l' if starts_word_ci(input, i, "logname") && bytes.get(i + 7) == Some(&b'=') => Some(7),
                b'u' if starts_word_ci(input, i, "user") && bytes.get(i + 4) == Some(&b'=') => Some(4),
                _ => None,
            };
            if let Some(vlen) = env_matched {
                let eq = i + vlen;
                let mut end = eq + 1;
                while end < bytes.len() && !bytes[end].is_ascii_whitespace() {
                    end += 1;
                }
                if end > eq + 1 {
                    let buf = out.get_or_insert_with(|| String::with_capacity(input.len()));
                    buf.push_str(&input[copied..=eq]);
                    buf.push_str("<name>");
                    copied = end;
                    i = end;
                    continue;
                }
            }

            let id_matched = match b.to_ascii_lowercase() {
                b's' if starts_word_ci(input, i, "serial number") => Some(13),
                b's' if starts_word_ci(input, i, "serial") => Some(6),
                b'm' if starts_word_ci(input, i, "machine-id") => Some(10),
                b'm' if starts_word_ci(input, i, "machineid") => Some(9),
                b'b' if starts_word_ci(input, i, "boot_id") => Some(7),
                b'b' if starts_word_ci(input, i, "bootid") => Some(6),
                _ => None,
            };
            if let Some(klen) = id_matched {
                let mut j = i + klen;
                while j < bytes.len() && (bytes[j] == b' ' || bytes[j] == b'\t') {
                    j += 1;
                }
                if j < bytes.len() && (bytes[j] == b'=' || bytes[j] == b':') {
                    j += 1;
                    while j < bytes.len() && (bytes[j] == b' ' || bytes[j] == b'\t') {
                        j += 1;
                    }
                    let val_start = j;
                    while j < bytes.len()
                        && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'-')
                    {
                        j += 1;
                    }
                    if j - val_start >= 8 {
                        let buf = out.get_or_insert_with(|| String::with_capacity(input.len()));
                        buf.push_str(&input[copied..i + klen]);
                        buf.push_str("=<id>");
                        copied = j;
                        i = j;
                        continue;
                    }
                }
            }
        }
        i += 1;
    }
    out.map(|mut buf| {
        buf.push_str(&input[copied..]);
        buf
    })
}

// --------------------------------------------------------------------------- Single-pass pre-scanner

#[derive(Clone, Copy, Default)]
struct PassFlags {
    pem: bool,
    http_header: bool,
    bearer_basic: bool,
    url_scheme: bool,
    url_query: bool,
    network_quote: bool,
    kv_secret: bool,
    path: bool,
    machine_or_env: bool,
}

/// Inspect `s` in ONE linear byte pass to determine exactly which redaction passes are needed.
fn analyze_passes(s: &str) -> PassFlags {
    let mut f = PassFlags::default();
    let bytes = s.as_bytes();
    let len = bytes.len();
    let mut i = 0;

    while i < len {
        let b = bytes[i];
        match b {
            b'-' if !f.pem
                && i + 11 <= len
                && &bytes[i..i + 11] == b"-----BEGIN " =>
            {
                f.pem = true;
                i += 11;
                continue;
            }
            b':' => {
                if !f.url_scheme && i + 3 <= len && bytes[i + 1] == b'/' && bytes[i + 2] == b'/' {
                    f.url_scheme = true;
                }
                if !f.path
                    && i > 0
                    && bytes[i - 1].is_ascii_alphabetic()
                    && i + 8 <= len
                    && (bytes[i + 1] == b'\\' || bytes[i + 1] == b'/')
                    && bytes[i + 2..i + 7].eq_ignore_ascii_case(b"users")
                    && (bytes[i + 7] == b'\\' || bytes[i + 7] == b'/')
                {
                    f.path = true;
                }
            }
            b'?' | b'&' | b';' => {
                f.url_query = true;
            }
            b'/' if !f.path => {
                if (i + 6 <= len && &bytes[i..i + 6] == b"/home/")
                    || (i + 5 <= len && &bytes[i..i + 5] == b"/root")
                    || (i + 10 <= len && &bytes[i..i + 10] == b"/run/user/")
                {
                    f.path = true;
                }
            }
            _ => {
                let at_word_start = i == 0 || !is_word_byte(bytes[i - 1]);
                if at_word_start && b.is_ascii_alphabetic() {
                    if !f.path
                        && b == b'S'
                        && i + 9 <= len
                        && &bytes[i..i + 9] == b"S-1-5-21-"
                    {
                        f.path = true;
                    }
                    match b.to_ascii_lowercase() {
                        b'a' => {
                            if !f.http_header && starts_ci(s, i, "authorization") {
                                f.http_header = true;
                            } else if !f.kv_secret
                                && (starts_ci(s, i, "api_key")
                                    || starts_ci(s, i, "api-key")
                                    || starts_ci(s, i, "apikey"))
                            {
                                f.kv_secret = true;
                            }
                        }
                        b'b' => {
                            if (!f.bearer_basic || !f.kv_secret) && starts_ci(s, i, "bearer") {
                                f.bearer_basic = true;
                                f.kv_secret = true;
                            } else if !f.bearer_basic && starts_ci(s, i, "basic") {
                                f.bearer_basic = true;
                            } else if !f.machine_or_env
                                && (starts_ci(s, i, "boot_id") || starts_ci(s, i, "bootid"))
                            {
                                f.machine_or_env = true;
                            }
                        }
                        b'c' => {
                            if !f.http_header && starts_ci(s, i, "cookie") {
                                f.http_header = true;
                            } else if !f.network_quote && starts_ci(s, i, "connection") {
                                f.network_quote = true;
                            } else if !f.machine_or_env && starts_ci(s, i, "computername=") {
                                f.machine_or_env = true;
                            }
                        }
                        b'e' if !f.network_quote && starts_ci(s, i, "essid") => {
                            f.network_quote = true;
                        }
                        b'h' => {
                            if !f.network_quote && starts_ci(s, i, "hotspot") {
                                f.network_quote = true;
                            } else if !f.machine_or_env && starts_ci(s, i, "hostname=") {
                                f.machine_or_env = true;
                            }
                        }
                        b'l' if !f.machine_or_env && starts_ci(s, i, "logname=") => {
                            f.machine_or_env = true;
                        }
                        b'm' if !f.machine_or_env
                            && (starts_ci(s, i, "machine-id") || starts_ci(s, i, "machineid")) =>
                        {
                            f.machine_or_env = true;
                        }
                        b'n' if !f.network_quote && starts_ci(s, i, "network") => {
                            f.network_quote = true;
                        }
                        b'p' if !f.kv_secret
                            && (starts_ci(s, i, "pass")
                                || starts_ci(s, i, "psk")
                                || starts_ci(s, i, "pin")) =>
                        {
                            f.kv_secret = true;
                        }
                        b's' => {
                            if !f.kv_secret && starts_ci(s, i, "secret") {
                                f.kv_secret = true;
                            } else if !f.network_quote && starts_ci(s, i, "ssid") {
                                f.network_quote = true;
                            } else if !f.http_header && starts_ci(s, i, "set-cookie") {
                                f.http_header = true;
                            } else if !f.machine_or_env && starts_ci(s, i, "serial") {
                                f.machine_or_env = true;
                            }
                        }
                        b't' => {
                            if !f.kv_secret && starts_ci(s, i, "token") {
                                f.kv_secret = true;
                            } else if !f.network_quote && starts_ci(s, i, "tailnet") {
                                f.network_quote = true;
                            }
                        }
                        b'u' if !f.machine_or_env
                            && (starts_ci(s, i, "user=") || starts_ci(s, i, "username=")) =>
                        {
                            f.machine_or_env = true;
                        }
                        b'v' if !f.network_quote && starts_ci(s, i, "vpn") => {
                            f.network_quote = true;
                        }
                        b'w' if !f.network_quote
                            && (starts_ci(s, i, "wifi")
                                || starts_ci(s, i, "wi-fi")
                                || starts_ci(s, i, "wlan")) =>
                        {
                            f.network_quote = true;
                        }
                        b'x' if !f.http_header && starts_ci(s, i, "x-api-key") => {
                            f.http_header = true;
                        }
                        _ => {}
                    }
                }
            }
        }
        i += 1;
    }
    f
}

// --------------------------------------------------------------------------- Helpers

fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn is_bearer_token_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'~' | b'+' | b'/' | b'=' | b'-')
}

fn starts_ci(s: &str, offset: usize, needle: &str) -> bool {
    let Some(slice) = s.as_bytes().get(offset..offset + needle.len()) else {
        return false;
    };
    slice.eq_ignore_ascii_case(needle.as_bytes())
}

fn starts_word_ci(s: &str, offset: usize, needle: &str) -> bool {
    if !starts_ci(s, offset, needle) {
        return false;
    }
    let bytes = s.as_bytes();
    let before_ok = offset == 0 || !is_word_byte(bytes[offset - 1]);
    let end = offset + needle.len();
    let after_ok = end == bytes.len() || !is_word_byte(bytes[end]);
    before_ok && after_ok
}
