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
    /// names, and configured private names from `input`. Preserves line structure.
    pub fn redact(&self, input: &str) -> String {
        let mut text = redact_pem_blocks(input);
        text = redact_headers_and_urls(&text);
        text = redact_network_quotes(&text);
        text = redact_kv_secrets(&text);
        text = redact_paths(&text);
        text = redact_tokens_and_identifiers(&text);
        text = redact_private_names(&text, &self.private_names);
        text = redact_machine_ids_and_env(&text);
        text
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

fn redact_headers_and_urls(input: &str) -> String {
    let mut lines_out = Vec::new();
    for line in input.split('\n') {
        let mut l = redact_http_headers_line(line);
        l = redact_bearer_basic(&l);
        l = redact_url_credentials(&l);
        l = redact_url_query_secrets(&l);
        lines_out.push(l);
    }
    lines_out.join("\n")
}

fn redact_http_headers_line(line: &str) -> String {
    let lower = line.to_ascii_lowercase();
    for hdr in ["authorization", "set-cookie", "cookie", "x-api-key"] {
        let mut search_from = 0;
        while let Some(rel) = lower[search_from..].find(hdr) {
            let pos = search_from + rel;
            let before_ok = pos == 0 || !is_word_byte(line.as_bytes()[pos - 1]);
            let end = pos + hdr.len();
            if before_ok {
                let mut i = end;
                let bytes = line.as_bytes();
                while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                if i < bytes.len() && (bytes[i] == b':' || bytes[i] == b'=') {
                    let prefix = &line[..pos];
                    let name = &line[pos..end];
                    return format!("{prefix}{name}: <hidden>");
                }
            }
            search_from = end;
        }
    }
    line.to_string()
}

fn redact_bearer_basic(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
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
                    out.push_str(&line[i..i + kw_len]);
                    out.push_str(" <hidden>");
                    i = j;
                    continue;
                }
            }
        }
        let ch = line[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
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

fn redact_url_query_secrets(line: &str) -> String {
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
    let mut out = String::with_capacity(line.len());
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
                    out.push_str(&line[i..=eq_pos]);
                    out.push_str("<hidden>");
                    i = val_end;
                    continue;
                }
            }
        }
        let ch = line[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

// --------------------------------------------------------------------------- Pass 3: Wi-Fi / VPN names

fn redact_network_quotes(input: &str) -> String {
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
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let mut matched_word = None;
        for w in WORDS {
            if starts_word_ci(input, i, w) {
                matched_word = Some(*w);
                break;
            }
        }
        if let Some(w) = matched_word {
            let mut j = i + w.len();
            // optional spaces + optional "name"|"profile" + optional spaces/:/=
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
            // Quoted network name
            if k < bytes.len() && matches!(bytes[k], b'\'' | b'"') {
                let q = bytes[k];
                if let Some(rel_end) = input[k + 1..].find([q as char, '\n', '\r']) {
                    let end_idx = k + 1 + rel_end;
                    if bytes.get(end_idx) == Some(&q) && (1..=64).contains(&rel_end) {
                        out.push_str(&input[i..=k]);
                        out.push_str("<network>");
                        out.push(q as char);
                        i = end_idx + 1;
                        continue;
                    }
                }
            } else if matches!(w, "ssid" | "essid") && has_sep && k < bytes.len() {
                // Unquoted ssid=MyWifi
                let mut end = k;
                while end < bytes.len()
                    && !bytes[end].is_ascii_whitespace()
                    && !matches!(bytes[end], b',' | b';' | b'\'' | b'"')
                {
                    end += 1;
                }
                if end > k {
                    out.push_str(&input[i..j]);
                    out.push_str("=<network>");
                    i = end;
                    continue;
                }
            }
            j = i + w.len();
            out.push_str(&input[i..j]);
            i = j;
            continue;
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

// --------------------------------------------------------------------------- Pass 4: Key=value secrets

fn redact_kv_secrets(input: &str) -> String {
    const KEYS: &[&str] = &[
        "passphrase",
        "password",
        "api_key",
        "api-key",
        "apikey",
        "passwd",
        "secret",
        "bearer",
        "token",
        "psk",
        "pin",
    ];
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let mut matched = None;
        for key in KEYS {
            if starts_word_ci(input, i, key) {
                matched = Some(*key);
                break;
            }
        }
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
                    out.push_str(&input[i..sep_start]);
                    out.push_str("=<REDACTED>");
                    if let Some(q) = quote {
                        if bytes.get(val_end) == Some(&q) {
                            val_end += 1;
                        }
                    }
                    i = val_end;
                    continue;
                }
            }
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

// --------------------------------------------------------------------------- Pass 5: Linux & Windows home paths

fn redact_paths(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        // /home/<user> -> ~
        if input[i..].starts_with("/home/") {
            let mut j = i + 6;
            while j < bytes.len()
                && !matches!(bytes[j], b'/' | b':' | b'"' | b'\'')
                && !bytes[j].is_ascii_whitespace()
            {
                j += 1;
            }
            if j > i + 6 {
                out.push('~');
                i = j;
                continue;
            }
        }
        // /root\b -> ~
        if input[i..].starts_with("/root") {
            let end = i + 5;
            if end == bytes.len() || !is_word_byte(bytes[end]) {
                out.push('~');
                i = end;
                continue;
            }
        }
        // /run/user/<digits> -> /run/user/<uid>
        if input[i..].starts_with("/run/user/") {
            let mut j = i + 10;
            while j < bytes.len() && bytes[j].is_ascii_digit() {
                j += 1;
            }
            if j > i + 10 {
                out.push_str("/run/user/<uid>");
                i = j;
                continue;
            }
        }
        // Windows C:\Users\<name> or C:/Users/<name> -> ~
        if i + 9 <= bytes.len()
            && bytes[i].is_ascii_alphabetic()
            && bytes[i + 1] == b':'
            && (bytes[i + 2] == b'\\' || bytes[i + 2] == b'/')
            && starts_ci(input, i + 3, "users")
            && bytes.get(i + 8).is_some_and(|&c| c == b'\\' || c == b'/')
        {
            let mut j = i + 9;
            while j < bytes.len()
                && !matches!(bytes[j], b'\\' | b'/' | b':' | b'"' | b'\'')
                && !bytes[j].is_ascii_whitespace()
            {
                j += 1;
            }
            if j > i + 9 {
                out.push('~');
                i = j;
                continue;
            }
        }
        // Windows SID S-1-5-21-<digits>-<digits>-<digits>-<digits>
        if input[i..].starts_with("S-1-5-21-") {
            let mut j = i + 9;
            while j < bytes.len() && (bytes[j].is_ascii_digit() || bytes[j] == b'-') {
                j += 1;
            }
            if j > i + 15 {
                out.push_str("<REDACTED_SID>");
                i = j;
                continue;
            }
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

// --------------------------------------------------------------------------- Pass 6: Tokens, emails, IPs, MACs, UUIDs, internal hosts

fn redact_tokens_and_identifiers(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            out.push(b as char);
            i += 1;
            continue;
        }
        // Scan a whitespace-delimited token, then inspect its core (stripping surrounding punctuation)
        let start = i;
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let raw_tok = &input[start..i];
        out.push_str(&redact_single_token(raw_tok));
    }
    out
}

fn redact_single_token(raw: &str) -> String {
    // Handle sub-tokens split on '=' or ',' or ';' or '(' or ')' or '[' or ']' or '"' or '\''
    // first check whole token (important for emails, URLs, IPv6, MACs, UUIDs, secrets)
    let (lead, core, trail) = split_punct(raw);
    if let Some(repl) = classify_secret_or_pii(core) {
        return format!("{lead}{repl}{trail}");
    }
    // Also check segments separated by '=', ',', ';', '(', ')', '[', ']', '{', '}', '"', '\''
    if core.contains(['=', ',', ';', '(', ')', '[', ']', '"', '\'', '/']) {
        let mut out = String::with_capacity(raw.len());
        out.push_str(lead);
        let bytes = core.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            if matches!(
                bytes[i],
                b'=' | b',' | b';' | b'(' | b')' | b'[' | b']' | b'"' | b'\'' | b'/'
            ) {
                out.push(bytes[i] as char);
                i += 1;
                continue;
            }
            let s = i;
            while i < bytes.len()
                && !matches!(
                    bytes[i],
                    b'=' | b',' | b';' | b'(' | b')' | b'[' | b']' | b'"' | b'\'' | b'/'
                )
            {
                i += 1;
            }
            let seg = &core[s..i];
            if let Some(repl) = classify_secret_or_pii(seg) {
                out.push_str(repl);
            } else {
                out.push_str(seg);
            }
        }
        out.push_str(trail);
        return out;
    }
    raw.to_string()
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

fn classify_secret_or_pii(tok: &str) -> Option<&'static str> {
    if tok.is_empty() || (tok.starts_with('<') && tok.ends_with('>')) {
        return None;
    }
    let lower = tok.to_ascii_lowercase();

    // Known provider secrets (strictly compatible with `osmund_core::redact_pii` -> `<REDACTED_SECRET>`)
    if (lower.starts_with("ghp_")
        || lower.starts_with("gho_")
        || lower.starts_with("ghu_")
        || lower.starts_with("ghs_")
        || lower.starts_with("ghr_")
        || lower.starts_with("github_pat_"))
        && tok.len() > 4
    {
        return Some("<REDACTED_SECRET>");
    }
    if (lower.starts_with("sk-ant-")
        || lower.starts_with("sk-proj-")
        || lower.starts_with("sk-or-")
        || lower.starts_with("sk-"))
        && tok.len() > 3
    {
        return Some("<REDACTED_SECRET>");
    }
    if (lower.starts_with("hf_") || lower.starts_with("xoxb-") || lower.starts_with("xoxp-"))
        && tok.len() > 3
    {
        return Some("<REDACTED_SECRET>");
    }
    if tok.starts_with("AIza") && tok.len() >= 34 {
        return Some("<REDACTED_SECRET>");
    }
    if (tok.starts_with("AKIA") || tok.starts_with("ASIA"))
        && tok.len() >= 8
        && tok[4..].bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
    {
        return Some("<REDACTED_SECRET>");
    }

    // JWT: eyJ... . ... . ...
    if tok.starts_with("eyJ") {
        let parts: Vec<&str> = tok.split('.').collect();
        if parts.len() == 3
            && parts[0].len() >= 13
            && parts[1].len() >= 6
            && parts[2].len() >= 6
            && parts
                .iter()
                .all(|p| p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'))
        {
            return Some("<token>");
        }
    }

    // Email address
    if is_email(tok) {
        return Some("<REDACTED_EMAIL>");
    }

    // UUID: 8-4-4-4-12 hex
    if is_uuid(tok) {
        return Some("<uuid>");
    }

    // MAC address: xx:xx:xx:xx:xx:xx
    if is_mac(tok) {
        return Some("<mac>");
    }

    // IPv4 (optionally with :port)
    if is_ipv4(tok) {
        return Some("<REDACTED_IP>");
    }

    // IPv6 (avoids clock times like 10:00:35)
    if is_ipv6(tok) {
        return Some("<ip>");
    }

    // Internal / Tailnet hostnames
    if is_internal_host(&lower) {
        return Some("<host>");
    }

    // Long hex string (>= 32 hex chars)
    if tok.len() >= 32 && tok.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Some("<token>");
    }

    // Long mixed alphanumeric/base64 token (>= 40 chars with both digits and letters, no path/dots)
    if tok.len() >= 40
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

fn is_internal_host(lower: &str) -> bool {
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
        if let Some(prefix) = lower.strip_suffix(suf) {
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

fn redact_machine_ids_and_env(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        // USER= / LOGNAME= / HOSTNAME= / USERNAME= / COMPUTERNAME=
        let mut env_matched = None;
        for var in ["COMPUTERNAME", "HOSTNAME", "USERNAME", "LOGNAME", "USER"] {
            if starts_word_ci(input, i, var) && bytes.get(i + var.len()) == Some(&b'=') {
                env_matched = Some(var.len());
                break;
            }
        }
        if let Some(vlen) = env_matched {
            let eq = i + vlen;
            let mut end = eq + 1;
            while end < bytes.len() && !bytes[end].is_ascii_whitespace() {
                end += 1;
            }
            if end > eq + 1 {
                out.push_str(&input[i..=eq]);
                out.push_str("<name>");
                i = end;
                continue;
            }
        }

        // machine-id / boot_id / serial number
        let mut id_matched = None;
        for key in ["serial number", "machine-id", "machineid", "boot_id", "bootid", "serial"] {
            if starts_word_ci(input, i, key) {
                id_matched = Some(key.len());
                break;
            }
        }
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
                    out.push_str(&input[i..i + klen]);
                    out.push_str("=<id>");
                    i = j;
                    continue;
                }
            }
        }

        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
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
