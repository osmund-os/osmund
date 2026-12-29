#![forbid(unsafe_code)]
//! `osmund-core`: shared OS-agnostic traits and canonical data types implemented by
//! `os/linux`, `os/windows`, and `os/headless`.
//!
//! All hot-path contracts in this crate are static-dispatch friendly (zero `dyn`) and
//! compiled with `#![forbid(unsafe_code)]`.

use std::borrow::Cow;
use std::collections::HashSet;
use std::fmt;
use std::str::FromStr;

pub const DEFAULT_DARK_THEME_ID: &str = "osmund-admiralty";
pub const DEFAULT_LIGHT_THEME_ID: &str = "osmund-dover-chalk";
pub const CE_PLUS_STANDARD: &str = "Cyber Essentials Plus v3.3.1";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum OsKind {
    Linux,
    Windows,
    Headless,
}

impl OsKind {
    pub const ALL: [OsKind; 3] = [OsKind::Linux, OsKind::Windows, OsKind::Headless];

    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            OsKind::Linux => "linux",
            OsKind::Windows => "windows",
            OsKind::Headless => "headless",
        }
    }

    #[inline]
    pub const fn has_gui(self) -> bool {
        matches!(self, OsKind::Linux | OsKind::Windows)
    }
}

impl fmt::Display for OsKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for OsKind {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "linux" => Ok(OsKind::Linux),
            "windows" => Ok(OsKind::Windows),
            "headless" => Ok(OsKind::Headless),
            other => Err(format!("unknown OSmund OS kind: {other}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ThemeAppearance {
    Dark,
    Light,
}

impl ThemeAppearance {
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            ThemeAppearance::Dark => "dark",
            ThemeAppearance::Light => "light",
        }
    }
}

/// Canonical 11-colour palette shared across Linux (Hyprland/Quickshell/Foot),
/// Windows (DWM/Quickshell/Terminal), and Web (`osmund.uk`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ThemePalette {
    pub id: &'static str,
    pub display_name: &'static str,
    pub appearance: ThemeAppearance,
    pub bg: &'static str,
    pub surface: &'static str,
    pub fg: &'static str,
    pub muted: &'static str,
    pub accent: &'static str,
    pub accent2: &'static str,
    pub border: &'static str,
    pub red: &'static str,
    pub green: &'static str,
    pub yellow: &'static str,
    pub cyan: &'static str,
}

impl ThemePalette {
    /// Returns all 11 canonical palette tokens in the exact schema order used by
    /// `core/themes/manifest.json` and `core/scripts/generate-themes.py`.
    #[inline]
    pub const fn tokens(&self) -> [(&'static str, &'static str); 11] {
        [
            ("bg", self.bg),
            ("surface", self.surface),
            ("fg", self.fg),
            ("muted", self.muted),
            ("accent", self.accent),
            ("accent2", self.accent2),
            ("border", self.border),
            ("red", self.red),
            ("green", self.green),
            ("yellow", self.yellow),
            ("cyan", self.cyan),
        ]
    }

    /// Returns `true` when every colour token is a valid 7-character `#rrggbb` hex colour.
    pub fn has_valid_hex_tokens(&self) -> bool {
        self.tokens().iter().all(|(_, hex)| is_valid_hex_color(hex))
    }
}

/// Default British dark theme — Abyssal & Pantone 280C Royal Navy + Pantone 186C Scarlet.
pub const OSMUND_ADMIRALTY: ThemePalette = ThemePalette {
    id: DEFAULT_DARK_THEME_ID,
    display_name: "OSmund Admiralty",
    appearance: ThemeAppearance::Dark,
    bg: "#040b1c",
    surface: "#06132e",
    fg: "#f8fafc",
    muted: "#94a3b8",
    accent: "#c8102e",
    accent2: "#012169",
    border: "#1e3e82",
    red: "#c8102e",
    green: "#22c55e",
    yellow: "#d97706",
    cyan: "#3b82f6",
};

/// Out-of-the-box British light theme — White Cliffs of Dover warm chalk limestone.
pub const OSMUND_WHITE_CLIFFS: ThemePalette = ThemePalette {
    id: DEFAULT_LIGHT_THEME_ID,
    display_name: "OSmund White Cliffs",
    appearance: ThemeAppearance::Light,
    bg: "#f7f5f0",
    surface: "#efece4",
    fg: "#0d1b2a",
    muted: "#4b5b6b",
    accent: "#c8102e",
    accent2: "#012169",
    border: "#d8d2c5",
    red: "#c8102e",
    green: "#2e5e4e",
    yellow: "#9a6b20",
    cyan: "#2b5f75",
};

#[inline]
pub fn builtin_osmund_themes() -> [&'static ThemePalette; 2] {
    [&OSMUND_ADMIRALTY, &OSMUND_WHITE_CLIFFS]
}

/// Look up a built-in theme by exact canonical ID.
pub fn theme_by_id(id: &str) -> Option<&'static ThemePalette> {
    builtin_osmund_themes()
        .into_iter()
        .find(|palette| palette.id == id)
}

/// Resolve a built-in theme from either a canonical ID or a mode alias (`"dark"` / `"light"`).
pub fn resolve_theme(id_or_mode: &str) -> Option<&'static ThemePalette> {
    match id_or_mode.trim().to_ascii_lowercase().as_str() {
        "dark" | DEFAULT_DARK_THEME_ID => Some(&OSMUND_ADMIRALTY),
        "light" | DEFAULT_LIGHT_THEME_ID => Some(&OSMUND_WHITE_CLIFFS),
        _ => None,
    }
}

/// Returns `true` if `s` is a valid `#rrggbb` hexadecimal colour string.
pub fn is_valid_hex_color(s: &str) -> bool {
    parse_hex_rgb(s).is_some()
}

/// Parses a `#rrggbb` hex colour string into `(r, g, b)` channels.
pub fn parse_hex_rgb(s: &str) -> Option<(u8, u8, u8)> {
    let bytes = s.as_bytes();
    if bytes.len() != 7 || bytes[0] != b'#' {
        return None;
    }
    let hex_nibble = |b: u8| -> Option<u8> {
        match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            b'A'..=b'F' => Some(b - b'A' + 10),
            _ => None,
        }
    };
    let pair = |hi: u8, lo: u8| -> Option<u8> { Some((hex_nibble(hi)? << 4) | hex_nibble(lo)?) };
    Some((
        pair(bytes[1], bytes[2])?,
        pair(bytes[3], bytes[4])?,
        pair(bytes[5], bytes[6])?,
    ))
}

/// Computes WCAG 2.1 relative luminance for an sRGB triple.
pub fn relative_luminance(rgb: (u8, u8, u8)) -> f64 {
    let linearize = |channel: u8| -> f64 {
        let v = f64::from(channel) / 255.0;
        if v <= 0.03928 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linearize(rgb.0) + 0.7152 * linearize(rgb.1) + 0.0722 * linearize(rgb.2)
}

/// Computes the WCAG 2.1 contrast ratio (`1.0..=21.0`) between two `#rrggbb` colours.
pub fn wcag_contrast_ratio(hex_a: &str, hex_b: &str) -> Option<f64> {
    let la = relative_luminance(parse_hex_rgb(hex_a)?);
    let lb = relative_luminance(parse_hex_rgb(hex_b)?);
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    Some((hi + 0.05) / (lo + 0.05))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HealthSnapshot {
    pub os: OsKind,
    pub hostname: String,
    pub idle_ram_mb: u64,
    pub telemetry_disabled: bool,
    pub active_theme_id: String,
}

impl HealthSnapshot {
    /// Returns a copy with PII redacted from free-form text fields.
    pub fn redacted(&self) -> Self {
        Self {
            os: self.os,
            hostname: redact_pii(&self.hostname),
            idle_ram_mb: self.idle_ram_mb,
            telemetry_disabled: self.telemetry_disabled,
            active_theme_id: self.active_theme_id.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemSnapshot {
    pub id: String,
    pub created_utc: String,
    pub description: String,
}

/// Platform-specific theme application target (Hyprland/Quickshell on Linux,
/// DWM/Quickshell/Terminal on Windows, no-op on Headless).
pub trait ThemeTarget {
    fn apply_theme(&self, palette: &ThemePalette) -> Result<(), String>;
    fn current_theme_id(&self) -> Result<String, String>;
}

/// Zero-`dyn` helper that resolves a built-in theme (or `"dark"`/`"light"` alias)
/// and applies it directly via static monomorphisation.
#[inline]
pub fn apply_builtin_theme<T: ThemeTarget>(
    target: &T,
    id_or_mode: &str,
) -> Result<&'static ThemePalette, String> {
    let palette = resolve_theme(id_or_mode)
        .ok_or_else(|| format!("unknown OSmund theme: {}", id_or_mode.trim()))?;
    target.apply_theme(palette)?;
    Ok(palette)
}

/// Platform adapter implemented once per OS delta (`os/linux`, `os/windows`, `os/headless`).
pub trait OsAdapter {
    fn os_kind(&self) -> OsKind;
    fn health_snapshot(&self) -> Result<HealthSnapshot, String>;
    fn list_snapshots(&self) -> Result<Vec<SystemSnapshot>, String>;
    fn create_snapshot(&self, description: &str) -> Result<SystemSnapshot, String>;
}

/// Zero-`dyn` helper that captures a redacted health snapshot from any `OsAdapter`.
#[inline]
pub fn health_snapshot_redacted<A: OsAdapter>(adapter: &A) -> Result<HealthSnapshot, String> {
    adapter.health_snapshot().map(|snap| snap.redacted())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CePlusControl {
    Firewall,
    DiskEncryption,
    SecurityUpdates,
    ZeroTelemetry,
    LeastPrivilegeSandbox,
}

impl CePlusControl {
    pub const ALL: [CePlusControl; 5] = [
        CePlusControl::Firewall,
        CePlusControl::DiskEncryption,
        CePlusControl::SecurityUpdates,
        CePlusControl::ZeroTelemetry,
        CePlusControl::LeastPrivilegeSandbox,
    ];

    /// Canonical control ID matching `core/security/ce-plus/controls-v3.3.1.json`.
    #[inline]
    pub const fn id(self) -> &'static str {
        match self {
            CePlusControl::Firewall => "ce-firewall",
            CePlusControl::DiskEncryption => "ce-encryption",
            CePlusControl::SecurityUpdates => "ce-updates",
            CePlusControl::ZeroTelemetry => "ce-telemetry",
            CePlusControl::LeastPrivilegeSandbox => "ce-isolation",
        }
    }

    /// Human-readable control title matching `core/security/ce-plus/controls-v3.3.1.json`.
    #[inline]
    pub const fn title(self) -> &'static str {
        match self {
            CePlusControl::Firewall => "Host Firewall Enabled & Default-Deny Inbound",
            CePlusControl::DiskEncryption => "Full Disk Encryption Active",
            CePlusControl::SecurityUpdates => {
                "Automatic Security Updates & Supported Upstream Base"
            }
            CePlusControl::ZeroTelemetry => "Zero Consumer Ads & Telemetry",
            CePlusControl::LeastPrivilegeSandbox => "Least Privilege & Agent Sandboxing",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ControlStatus {
    Pass,
    Warn,
    Fail,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditFinding {
    pub control: CePlusControl,
    pub status: ControlStatus,
    pub evidence: String,
}

impl AuditFinding {
    pub fn redacted(&self) -> Self {
        Self {
            control: self.control,
            status: self.status,
            evidence: redact_pii(&self.evidence),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditReport {
    pub os: OsKind,
    pub standard: &'static str,
    pub findings: Vec<AuditFinding>,
}

impl AuditReport {
    /// Returns `true` when the report has at least one finding and all reported
    /// findings have `ControlStatus::Pass`.
    pub fn passed(&self) -> bool {
        !self.findings.is_empty()
            && self.findings.iter().all(|f| f.status == ControlStatus::Pass)
    }

    /// Returns `true` when any finding has `ControlStatus::Fail`.
    pub fn has_failures(&self) -> bool {
        self.findings
            .iter()
            .any(|f| f.status == ControlStatus::Fail)
    }

    /// Returns `true` when any finding has `ControlStatus::Warn`.
    pub fn has_warnings(&self) -> bool {
        self.findings
            .iter()
            .any(|f| f.status == ControlStatus::Warn)
    }

    /// Returns all mandatory CE+ v3.3.1 controls missing from this report in canonical order.
    pub fn missing_controls(&self) -> Vec<CePlusControl> {
        let present: HashSet<CePlusControl> = self.findings.iter().map(|f| f.control).collect();
        CePlusControl::ALL
            .into_iter()
            .filter(|c| !present.contains(c))
            .collect()
    }

    /// Returns controls reported more than once in this report (sorted, deduplicated).
    pub fn duplicate_controls(&self) -> Vec<CePlusControl> {
        let mut seen = HashSet::new();
        let mut dupes = HashSet::new();
        for f in &self.findings {
            if !seen.insert(f.control) {
                dupes.insert(f.control);
            }
        }
        let mut out: Vec<CePlusControl> = dupes.into_iter().collect();
        out.sort();
        out
    }

    /// Strict Cyber Essentials Plus v3.3.1 completeness check:
    /// - Standard matches `CE_PLUS_STANDARD`
    /// - All 5 mandatory controls are present exactly once (no omissions or duplicates)
    /// - Every finding passes with non-empty evidence
    pub fn is_complete_ce_plus_pass(&self) -> bool {
        self.standard == CE_PLUS_STANDARD
            && self.missing_controls().is_empty()
            && self.duplicate_controls().is_empty()
            && self.passed()
            && self
                .findings
                .iter()
                .all(|f| !f.evidence.trim().is_empty())
    }

    /// Returns a copy of this report with PII & secrets redacted from all evidence lines.
    pub fn redacted(&self) -> Self {
        Self {
            os: self.os,
            standard: self.standard,
            findings: self.findings.iter().map(AuditFinding::redacted).collect(),
        }
    }
}

/// Cyber Essentials Plus v3.3.1 auditor implemented natively per OS.
pub trait SecurityAuditor {
    fn audit_ce_plus(&self) -> Result<AuditReport, String>;
}

/// Zero-`dyn` helper that executes a `SecurityAuditor` and redacts PII from all evidence.
#[inline]
pub fn audit_ce_plus_redacted<A: SecurityAuditor>(auditor: &A) -> Result<AuditReport, String> {
    auditor.audit_ce_plus().map(|report| report.redacted())
}

const REDACTED_SECRET: &str = "<REDACTED_SECRET>";
const REDACTED_EMAIL: &str = "<REDACTED_EMAIL>";
const REDACTED_USER: &str = "<REDACTED_USER>";

/// Shared zero-dependency PII & secret redactor used across MCP, Doctor, and logs.
///
/// Preserves original whitespace and line breaks while redacting:
/// - PEM private key blocks (complete or truncated)
/// - Common API keys, OAuth/PAT tokens, AWS keys, Google API keys, and JWTs
/// - `Bearer` / `Basic` authorization credentials
/// - Sensitive `key=value` assignments (`password=...`, `token=...`, `api_key=...`, `secret=...`)
/// - URL embedded credentials (`https://user:pass@host/path`)
/// - Email addresses (including `mailto:` and punctuation-wrapped forms)
/// - Cross-OS home directory usernames (`/home/<user>` and `C:\Users\<user>`)
pub fn redact_pii(input: &str) -> String {
    let without_pem = redact_pem_blocks(input);
    redact_tokens_preserving_whitespace(&without_pem)
}

#[inline]
fn starts_with_ignore_ascii_case(haystack: &str, prefix: &str) -> bool {
    haystack.len() >= prefix.len()
        && haystack.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
}

#[inline]
fn ends_with_ignore_ascii_case(haystack: &str, suffix: &str) -> bool {
    haystack.len() >= suffix.len()
        && haystack.as_bytes()[haystack.len() - suffix.len()..]
            .eq_ignore_ascii_case(suffix.as_bytes())
}

fn redact_pem_blocks(input: &str) -> Cow<'_, str> {
    const BEGIN_PREFIX: &str = "-----BEGIN ";
    const PRIVATE_KEY_SUFFIX: &str = "PRIVATE KEY-----";
    const END_PREFIX: &str = "-----END ";

    if !input.contains(PRIVATE_KEY_SUFFIX) {
        return Cow::Borrowed(input);
    }

    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(begin_pos) = rest.find(BEGIN_PREFIX) {
        let after_begin = &rest[begin_pos..];
        let Some(header_end_rel) = after_begin.find(PRIVATE_KEY_SUFFIX) else {
            out.push_str(&rest[..begin_pos + BEGIN_PREFIX.len()]);
            rest = &rest[begin_pos + BEGIN_PREFIX.len()..];
            continue;
        };
        // Ensure PRIVATE KEY----- is on the same header line as -----BEGIN
        let header_slice = &after_begin[..header_end_rel];
        if header_slice.contains('\n') || header_slice.contains('\r') {
            out.push_str(&rest[..begin_pos + BEGIN_PREFIX.len()]);
            rest = &rest[begin_pos + BEGIN_PREFIX.len()..];
            continue;
        }

        out.push_str(&rest[..begin_pos]);
        out.push_str(REDACTED_SECRET);

        let body_start = begin_pos + header_end_rel + PRIVATE_KEY_SUFFIX.len();
        let after_header = &rest[body_start..];
        if let Some(end_begin_rel) = after_header.find(END_PREFIX) {
            let from_end = &after_header[end_begin_rel..];
            if let Some(end_suffix_rel) = from_end.find(PRIVATE_KEY_SUFFIX) {
                rest = &from_end[end_suffix_rel + PRIVATE_KEY_SUFFIX.len()..];
                continue;
            }
        }
        // Truncated private key block: redact through the end of input so key material never leaks.
        return Cow::Owned(out);
    }
    out.push_str(rest);
    Cow::Owned(out)
}

fn redact_tokens_preserving_whitespace(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0;
    let mut expect_auth_credential = false;

    while i < bytes.len() {
        let ws_start = i;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            if bytes[i] == b'\n' || bytes[i] == b'\r' {
                expect_auth_credential = false;
            }
            i += 1;
        }
        if i > ws_start {
            out.push_str(&input[ws_start..i]);
        }
        if i >= bytes.len() {
            break;
        }

        let tok_start = i;
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let token = &input[tok_start..i];

        if expect_auth_credential {
            expect_auth_credential = false;
            if is_already_redacted(token) {
                out.push_str(token);
                continue;
            }
            let (lead, core, trail) = split_wrappers(token);
            if !core.is_empty() {
                out.push_str(lead);
                out.push_str(REDACTED_SECRET);
                out.push_str(trail);
                continue;
            }
        }

        if is_auth_scheme_token(token) {
            out.push_str(token);
            expect_auth_credential = true;
            continue;
        }

        out.push_str(&redact_single_token(token));
    }

    out
}

fn is_auth_scheme_token(token: &str) -> bool {
    let (_, core, _) = split_wrappers(token);
    core.eq_ignore_ascii_case("bearer") || core.eq_ignore_ascii_case("basic")
}

fn is_already_redacted(token: &str) -> bool {
    let trimmed = token.trim_matches(|c: char| {
        matches!(
            c,
            '"' | '\'' | '`' | '(' | ')' | '[' | ']' | '{' | '}' | ',' | ';' | '.' | ':' | '!' | '?'
        )
    });
    matches!(trimmed, REDACTED_SECRET | REDACTED_EMAIL | REDACTED_USER)
}

fn redact_single_token(token: &str) -> Cow<'_, str> {
    if is_already_redacted(token) {
        return Cow::Borrowed(token);
    }

    // Handle compact comma-separated payloads such as JSON objects/arrays (`{"a":"...","b":"..."}`)
    // when commas appear inside the token (not just a single trailing comma).
    if token.strip_suffix(',').unwrap_or(token).contains(',') {
        let mut changed = false;
        let mut parts: Vec<Cow<'_, str>> = Vec::new();
        for seg in token.split(',') {
            let redacted = redact_single_token(seg);
            if matches!(redacted, Cow::Owned(_)) {
                changed = true;
            }
            parts.push(redacted);
        }
        if changed {
            let mut out = String::with_capacity(token.len());
            for (idx, part) in parts.iter().enumerate() {
                if idx > 0 {
                    out.push(',');
                }
                out.push_str(part);
            }
            return Cow::Owned(out);
        }
        return Cow::Borrowed(token);
    }

    // Handle inline `Authorization:Bearer` / `key=value` assignments first.
    if let Some((key, value)) = token.split_once('=') {
        let (_, clean_key, _) = split_wrappers(key);
        if is_assignment_key(clean_key) && !value.is_empty() {
            if is_already_redacted(value) {
                return Cow::Borrowed(token);
            }
            if is_sensitive_key(clean_key) {
                let (lead, core, trail) = split_wrappers(value);
                if !core.is_empty() {
                    return Cow::Owned(format!("{key}={lead}{REDACTED_SECRET}{trail}"));
                }
            }
            return match redact_single_token(value) {
                Cow::Borrowed(_) => Cow::Borrowed(token),
                Cow::Owned(redacted_val) => Cow::Owned(format!("{key}={redacted_val}")),
            };
        }
    }

    // Handle `mailto:<email>`, inline `header:secret` (`token:ghp_...`), and JSON `"key":"value"`.
    if let Some((prefix, rest)) = token.split_once(':') {
        let (p_lead, clean_prefix, p_trail) = split_wrappers(prefix);
        let prefix_trail_ok =
            p_trail.is_empty() || p_trail.bytes().all(|b| matches!(b, b'"' | b'\'' | b'`'));
        if prefix_trail_ok
            && is_assignment_key(clean_prefix)
            && !rest.is_empty()
            && !rest.starts_with("//")
        {
            if clean_prefix.eq_ignore_ascii_case("mailto") && p_trail.is_empty() {
                if is_already_redacted(rest) {
                    return Cow::Borrowed(token);
                }
                let (r_lead, r_core, r_trail) = split_wrappers(rest);
                if is_email_address(r_core) {
                    return Cow::Owned(format!(
                        "{p_lead}{clean_prefix}:{r_lead}{REDACTED_EMAIL}{r_trail}"
                    ));
                }
            } else {
                if is_already_redacted(rest) {
                    return Cow::Borrowed(token);
                }
                let (r_lead, r_core, r_trail) = split_wrappers(rest);
                if !r_core.is_empty()
                    && (is_secret_token(r_core) || is_sensitive_key(clean_prefix))
                    && !r_core.eq_ignore_ascii_case("bearer")
                    && !r_core.eq_ignore_ascii_case("basic")
                {
                    return Cow::Owned(format!(
                        "{p_lead}{clean_prefix}{p_trail}:{r_lead}{REDACTED_SECRET}{r_trail}"
                    ));
                }
                if is_email_address(r_core) {
                    return Cow::Owned(format!(
                        "{p_lead}{clean_prefix}{p_trail}:{r_lead}{REDACTED_EMAIL}{r_trail}"
                    ));
                }
                if let Some(redacted_url) = redact_url_credentials(r_core) {
                    return Cow::Owned(format!(
                        "{p_lead}{clean_prefix}{p_trail}:{r_lead}{redacted_url}{r_trail}"
                    ));
                }
                if let Some(redacted_path) = redact_home_path(r_core) {
                    return Cow::Owned(format!(
                        "{p_lead}{clean_prefix}{p_trail}:{r_lead}{redacted_path}{r_trail}"
                    ));
                }
            }
        }
    }

    let (lead, core, trail) = split_wrappers(token);
    if core.is_empty() {
        return Cow::Borrowed(token);
    }

    // Handle URL embedded credentials: `scheme://user:pass@host/path`
    if let Some(redacted_url) = redact_url_credentials(core) {
        return Cow::Owned(format!("{lead}{redacted_url}{trail}"));
    }

    // Handle Linux `/home/<user>` and Windows `C:\Users\<user>` paths
    if let Some(redacted_path) = redact_home_path(core) {
        return Cow::Owned(format!("{lead}{redacted_path}{trail}"));
    }

    if is_secret_token(core) {
        return Cow::Owned(format!("{lead}{REDACTED_SECRET}{trail}"));
    }

    if is_email_address(core) {
        return Cow::Owned(format!("{lead}{REDACTED_EMAIL}{trail}"));
    }

    Cow::Borrowed(token)
}

fn split_wrappers(token: &str) -> (&str, &str, &str) {
    let bytes = token.as_bytes();
    let mut start = 0;
    while start < bytes.len() && matches!(bytes[start], b'"' | b'\'' | b'`' | b'(' | b'[' | b'{' | b'<') {
        start += 1;
    }
    let mut end = bytes.len();
    while end > start
        && matches!(
            bytes[end - 1],
            b'"' | b'\'' | b'`' | b')' | b']' | b'}' | b'>' | b',' | b';' | b'.' | b':' | b'!' | b'?'
        )
    {
        end -= 1;
    }
    (&token[..start], &token[start..end], &token[end..])
}

fn is_assignment_key(key: &str) -> bool {
    !key.is_empty()
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

fn is_sensitive_key(key: &str) -> bool {
    const EXACT: [&str; 16] = [
        "password",
        "passwd",
        "pwd",
        "secret",
        "client_secret",
        "api_key",
        "apikey",
        "access_token",
        "refresh_token",
        "auth_token",
        "private_key",
        "token",
        "bearer",
        "cookie",
        "session_id",
        "session_token",
    ];
    const SUFFIXES: [&str; 7] = [
        "_token",
        "_secret",
        "_password",
        "_passwd",
        "_api_key",
        "_apikey",
        "_private_key",
    ];
    EXACT.iter().any(|k| key.eq_ignore_ascii_case(k))
        || SUFFIXES
            .iter()
            .any(|s| ends_with_ignore_ascii_case(key, s))
}

fn redact_url_credentials(core: &str) -> Option<String> {
    let scheme_end = core.find("://")?;
    let scheme = &core[..scheme_end];
    if scheme.is_empty()
        || !scheme
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
    {
        return None;
    }
    let after_scheme = &core[scheme_end + 3..];
    let authority_end = after_scheme
        .find(['/', '?', '#'])
        .unwrap_or(after_scheme.len());
    let authority = &after_scheme[..authority_end];
    let at_pos = authority.rfind('@')?;
    let userinfo = &authority[..at_pos];
    let host = &authority[at_pos + 1..];
    if userinfo.is_empty() || host.is_empty() {
        return None;
    }
    let rest = &after_scheme[authority_end..];
    Some(format!("{scheme}://{REDACTED_SECRET}@{host}{rest}"))
}

fn redact_home_path(core: &str) -> Option<String> {
    // Linux/Unix: `/home/<user>` or `/home/<user>/...`
    if let Some(after_home) = core.strip_prefix("/home/") {
        let user_end = after_home.find('/').unwrap_or(after_home.len());
        let user = &after_home[..user_end];
        if !user.is_empty() && user != REDACTED_USER {
            let suffix = &after_home[user_end..];
            return Some(format!("/home/{REDACTED_USER}{suffix}"));
        }
    }

    // Windows: `C:\Users\<user>...` or `C:/Users/<user>...`
    let bytes = core.as_bytes();
    if bytes.len() >= 10 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        let sep = bytes[2];
        if (sep == b'\\' || sep == b'/')
            && core[3..].len() >= 6
            && core[3..8].eq_ignore_ascii_case("users")
            && core.as_bytes()[8] == sep
        {
            let after_users = &core[9..];
            let sep_char = sep as char;
            let user_end = after_users.find(sep_char).unwrap_or(after_users.len());
            let user = &after_users[..user_end];
            if !user.is_empty()
                && user != REDACTED_USER
                && !user.eq_ignore_ascii_case("public")
                && !user.eq_ignore_ascii_case("default")
                && !user.eq_ignore_ascii_case("default user")
                && !user.eq_ignore_ascii_case("all users")
            {
                let prefix = &core[..9];
                let suffix = &after_users[user_end..];
                return Some(format!("{prefix}{REDACTED_USER}{suffix}"));
            }
        }
    }

    None
}

fn is_secret_token(core: &str) -> bool {
    const PREFIXES: [&str; 17] = [
        "ghp_",
        "gho_",
        "ghu_",
        "ghs_",
        "ghr_",
        "github_pat_",
        "sk-",
        "sk_live_",
        "sk_test_",
        "rk_live_",
        "rk_test_",
        "hf_",
        "xoxb-",
        "xoxp-",
        "xoxa-",
        "xoxr-",
        "xoxs-",
    ];
    if PREFIXES
        .iter()
        .any(|p| core.len() > p.len() && starts_with_ignore_ascii_case(core, p))
    {
        return true;
    }

    if core.len() > 6 && starts_with_ignore_ascii_case(core, "glpat-") {
        return true;
    }

    if core.len() >= 10 && starts_with_ignore_ascii_case(core, "npm_") {
        return true;
    }

    // AWS Access Key IDs: `AKIA...` (or lowercase test fixtures) / `ASIA...` (20-char alnum)
    if core.len() >= 8
        && starts_with_ignore_ascii_case(core, "akia")
        && core.bytes().all(|b| b.is_ascii_alphanumeric())
    {
        return true;
    }
    if core.len() >= 16
        && core.starts_with("ASIA")
        && core.bytes().all(|b| b.is_ascii_alphanumeric())
    {
        return true;
    }

    // Google API keys: `AIza...`
    if core.len() >= 20
        && core.starts_with("AIza")
        && core
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return true;
    }

    // JWTs: `eyJ<b64>.<b64>.<b64>`
    if core.len() >= 20 && core.starts_with("eyJ") {
        let mut parts = core.split('.');
        if let (Some(h), Some(p), Some(s), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        {
            let is_b64url = |seg: &str| {
                !seg.is_empty()
                    && seg
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'='))
            };
            if is_b64url(h) && is_b64url(p) && is_b64url(s) {
                return true;
            }
        }
    }

    false
}

fn is_email_address(core: &str) -> bool {
    let Some((local, domain)) = core.split_once('@') else {
        return false;
    };
    if domain.contains('@') || local.is_empty() || domain.is_empty() {
        return false;
    }
    let lb = local.as_bytes();
    if !lb[0].is_ascii_alphanumeric() || !lb[lb.len() - 1].is_ascii_alphanumeric() {
        return false;
    }
    if !lb
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'%' | b'+' | b'-'))
    {
        return false;
    }
    if domain.starts_with('.') || domain.ends_with('.') || domain.contains("..") {
        return false;
    }
    let mut label_count = 0usize;
    let mut last_label = "";
    for label in domain.split('.') {
        if label.is_empty()
            || label.starts_with('-')
            || label.ends_with('-')
            || !label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return false;
        }
        label_count += 1;
        last_label = label;
    }
    label_count >= 2
        && last_label.len() >= 2
        && last_label.bytes().all(|b| b.is_ascii_alphabetic())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn canonical_themes_have_expected_tokens() {
        let themes = builtin_osmund_themes();
        assert_eq!(themes.len(), 2);
        assert_eq!(OSMUND_ADMIRALTY.bg, "#040b1c");
        assert_eq!(OSMUND_ADMIRALTY.accent, "#c8102e");
        assert_eq!(OSMUND_ADMIRALTY.appearance, ThemeAppearance::Dark);
        assert_eq!(OSMUND_WHITE_CLIFFS.bg, "#f7f5f0");
        assert_eq!(OSMUND_WHITE_CLIFFS.fg, "#0d1b2a");
        assert_eq!(OSMUND_WHITE_CLIFFS.appearance, ThemeAppearance::Light);
        for theme in themes {
            assert!(theme.has_valid_hex_tokens());
        }
    }

    #[test]
    fn themes_meet_wcag_contrast_ratios() {
        for theme in builtin_osmund_themes() {
            let fg_bg = wcag_contrast_ratio(theme.fg, theme.bg).unwrap();
            let fg_surface = wcag_contrast_ratio(theme.fg, theme.surface).unwrap();
            let muted_bg = wcag_contrast_ratio(theme.muted, theme.bg).unwrap();
            let muted_surface = wcag_contrast_ratio(theme.muted, theme.surface).unwrap();
            assert!(
                fg_bg >= 7.0,
                "{} fg/bg contrast too low: {fg_bg:.2}",
                theme.id
            );
            assert!(
                fg_surface >= 7.0,
                "{} fg/surface contrast too low: {fg_surface:.2}",
                theme.id
            );
            assert!(
                muted_bg >= 4.5,
                "{} muted/bg contrast too low: {muted_bg:.2}",
                theme.id
            );
            assert!(
                muted_surface >= 4.5,
                "{} muted/surface contrast too low: {muted_surface:.2}",
                theme.id
            );
        }
    }

    #[test]
    fn theme_lookup_and_aliases_work_across_os() {
        assert_eq!(theme_by_id("osmund-admiralty"), Some(&OSMUND_ADMIRALTY));
        assert_eq!(theme_by_id("osmund-dover-chalk"), Some(&OSMUND_WHITE_CLIFFS));
        assert_eq!(theme_by_id("dark"), None);

        assert_eq!(resolve_theme("dark"), Some(&OSMUND_ADMIRALTY));
        assert_eq!(resolve_theme(" LIGHT "), Some(&OSMUND_WHITE_CLIFFS));
        assert_eq!(resolve_theme("OSMUND-ADMIRALTY"), Some(&OSMUND_ADMIRALTY));
        assert_eq!(
            resolve_theme("osmund-dover-chalk"),
            Some(&OSMUND_WHITE_CLIFFS)
        );
        assert_eq!(resolve_theme("nonexistent"), None);
    }

    #[test]
    fn theme_manifest_and_generated_targets_match_rust_palettes() {
        let manifest = include_str!("../../../themes/manifest.json");
        let linux_dark_colors = include_str!("../../../themes/linux/osmund-admiralty/colors.toml");
        let linux_dark_theme = include_str!("../../../themes/linux/osmund-admiralty/theme.toml");
        let linux_light_colors =
            include_str!("../../../themes/linux/osmund-dover-chalk/colors.toml");
        let linux_light_theme = include_str!("../../../themes/linux/osmund-dover-chalk/theme.toml");
        let windows_json = include_str!("../../../themes/windows/osmund-themes.json");
        let web_css = include_str!("../../../themes/web/tokens.css");
        let qml_theme = include_str!("../../../ui/quickshell/theme/Theme.qml");

        assert!(manifest.contains(&format!("\"default_dark\": \"{DEFAULT_DARK_THEME_ID}\"")));
        assert!(manifest.contains(&format!("\"default_light\": \"{DEFAULT_LIGHT_THEME_ID}\"")));
        assert!(windows_json.contains(&format!("\"default_theme\": \"{DEFAULT_DARK_THEME_ID}\"")));
        assert!(
            windows_json.contains(&format!("\"default_light_theme\": \"{DEFAULT_LIGHT_THEME_ID}\""))
        );

        for (palette, colors_toml, theme_toml) in [
            (&OSMUND_ADMIRALTY, linux_dark_colors, linux_dark_theme),
            (&OSMUND_WHITE_CLIFFS, linux_light_colors, linux_light_theme),
        ] {
            assert!(manifest.contains(&format!("\"id\": \"{}\"", palette.id)));
            assert!(manifest.contains(&format!("\"name\": \"{}\"", palette.display_name)));
            assert!(
                manifest.contains(&format!("\"appearance\": \"{}\"", palette.appearance.as_str()))
            );
            assert!(theme_toml.contains(&format!("name = \"{}\"", palette.id)));
            assert!(theme_toml.contains(&format!("display_name = \"{}\"", palette.display_name)));
            assert!(
                theme_toml.contains(&format!("appearance = \"{}\"", palette.appearance.as_str()))
            );
            assert!(windows_json.contains(&format!("\"id\": \"{}\"", palette.id)));
            assert!(windows_json.contains(&format!("\"mode\": \"{}\"", palette.appearance.as_str())));

            for (key, hex) in palette.tokens() {
                assert!(
                    manifest.contains(&format!("\"{key}\": \"{hex}\"")),
                    "manifest.json missing {key}={hex} for {}",
                    palette.id
                );
                assert!(
                    colors_toml.contains(&format!("{key} = \"{hex}\"")),
                    "colors.toml missing {key}={hex} for {}",
                    palette.id
                );
                assert!(
                    windows_json.contains(&format!("\"{key}\": \"{hex}\"")),
                    "osmund-themes.json missing {key}={hex} for {}",
                    palette.id
                );
                if key != "red" {
                    assert!(
                        web_css.contains(&hex.to_ascii_uppercase()),
                        "tokens.css missing {} ({key}) for {}",
                        hex.to_ascii_uppercase(),
                        palette.id
                    );
                }
            }
        }

        // Verify shared Quickshell Theme.qml default fallback matches Admiralty Dark
        for (key, hex) in OSMUND_ADMIRALTY.tokens() {
            assert!(
                qml_theme.contains(&format!("{key}: \"{hex}\"")),
                "Theme.qml default fallback drifted on {key}: expected {hex}"
            );
        }
    }

    #[test]
    fn ce_plus_controls_match_json_specification() {
        let spec = include_str!("../../../security/ce-plus/controls-v3.3.1.json");
        assert!(spec.contains(&format!("\"standard\": \"{CE_PLUS_STANDARD}\"")));
        for control in CePlusControl::ALL {
            assert!(
                spec.contains(&format!("\"id\": \"{}\"", control.id())),
                "controls-v3.3.1.json missing id {}",
                control.id()
            );
            assert!(
                spec.contains(&format!("\"title\": \"{}\"", control.title())),
                "controls-v3.3.1.json missing title {}",
                control.title()
            );
        }
    }

    #[test]
    fn ce_plus_audit_report_checks_completeness_duplicates_and_redaction() {
        let full_pass = AuditReport {
            os: OsKind::Linux,
            standard: CE_PLUS_STANDARD,
            findings: CePlusControl::ALL
                .into_iter()
                .map(|control| AuditFinding {
                    control,
                    status: ControlStatus::Pass,
                    evidence: format!(
                        "{} verified by admin@osmund.uk with token ghp_abc123456",
                        control.id()
                    ),
                })
                .collect(),
        };
        assert!(full_pass.passed());
        assert!(!full_pass.has_failures());
        assert!(!full_pass.has_warnings());
        assert!(full_pass.missing_controls().is_empty());
        assert!(full_pass.duplicate_controls().is_empty());
        assert!(full_pass.is_complete_ce_plus_pass());

        let clean = full_pass.redacted();
        for f in &clean.findings {
            assert!(!f.evidence.contains("admin@osmund.uk"));
            assert!(!f.evidence.contains("ghp_abc123456"));
            assert!(f.evidence.contains(REDACTED_EMAIL));
            assert!(f.evidence.contains(REDACTED_SECRET));
        }

        // Empty findings must fail
        let empty = AuditReport {
            os: OsKind::Windows,
            standard: CE_PLUS_STANDARD,
            findings: Vec::new(),
        };
        assert!(!empty.passed());
        assert!(!empty.is_complete_ce_plus_pass());
        assert_eq!(empty.missing_controls().len(), 5);

        // Partial passing report passes `passed()` (backwards-compat) but fails `is_complete_ce_plus_pass()`
        let partial = AuditReport {
            os: OsKind::Headless,
            standard: CE_PLUS_STANDARD,
            findings: vec![AuditFinding {
                control: CePlusControl::Firewall,
                status: ControlStatus::Pass,
                evidence: "nftables default deny".into(),
            }],
        };
        assert!(partial.passed());
        assert!(!partial.is_complete_ce_plus_pass());
        assert_eq!(partial.missing_controls().len(), 4);

        // Duplicate controls must fail strict completeness
        let mut duplicated = full_pass.clone();
        duplicated.findings.push(AuditFinding {
            control: CePlusControl::Firewall,
            status: ControlStatus::Pass,
            evidence: "duplicate".into(),
        });
        assert_eq!(duplicated.duplicate_controls(), vec![CePlusControl::Firewall]);
        assert!(!duplicated.is_complete_ce_plus_pass());

        // Blank evidence must fail strict completeness
        let mut blank_evidence = full_pass.clone();
        blank_evidence.findings[0].evidence = "   ".into();
        assert!(!blank_evidence.is_complete_ce_plus_pass());

        // Warning or Fail flips flags
        let mut warned = full_pass.clone();
        warned.findings[1].status = ControlStatus::Warn;
        assert!(!warned.passed());
        assert!(warned.has_warnings());
        assert!(!warned.has_failures());
        assert!(!warned.is_complete_ce_plus_pass());

        let mut failed = full_pass;
        failed.findings[2].status = ControlStatus::Fail;
        assert!(!failed.passed());
        assert!(failed.has_failures());
        assert!(!failed.is_complete_ce_plus_pass());
    }

    #[test]
    fn redacts_tokens_and_emails() {
        let raw = "user jordan@example.com used gho_1234567890abcdef and sk-live-secret safely";
        let clean = redact_pii(raw);
        assert_eq!(
            clean,
            "user <REDACTED_EMAIL> used <REDACTED_SECRET> and <REDACTED_SECRET> safely"
        );
    }

    #[test]
    fn redacts_wrapped_secrets_assignments_headers_urls_jws_pems_and_paths() {
        // Punctuation/quotes wrapped
        assert_eq!(
            redact_pii("token=\"ghp_abc123\", user=(alice@osmund.uk)."),
            "token=\"<REDACTED_SECRET>\", user=(<REDACTED_EMAIL>)."
        );

        // Bearer / Basic headers and JWTs
        let jwt = "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U";
        assert_eq!(
            redact_pii(&format!("Authorization: Bearer {jwt}")),
            "Authorization: Bearer <REDACTED_SECRET>"
        );
        assert_eq!(
            redact_pii("Authorization: Basic dXNlcjpwYXNz"),
            "Authorization: Basic <REDACTED_SECRET>"
        );
        assert_eq!(
            redact_pii(&format!("raw jwt {jwt} logged")),
            "raw jwt <REDACTED_SECRET> logged"
        );

        // Key=value sensitive fields
        assert_eq!(
            redact_pii("GITHUB_TOKEN=ghp_xyz123 password=hunter2 api_key=abc999"),
            "GITHUB_TOKEN=<REDACTED_SECRET> password=<REDACTED_SECRET> api_key=<REDACTED_SECRET>"
        );

        // AWS, Google, Slack, GitLab, HuggingFace, npm
        assert_eq!(
            redact_pii("AKIAIOSFODNN7EXAMPLE AIzaSyD-1234567890abcdef12345 xoxp-123 glpat-secret hf_tok123 npm_abcdefghij"),
            "<REDACTED_SECRET> <REDACTED_SECRET> <REDACTED_SECRET> <REDACTED_SECRET> <REDACTED_SECRET> <REDACTED_SECRET>"
        );

        // URL credentials
        assert_eq!(
            redact_pii("clone https://bob:s3cr3t@git.osmund.uk/osmund-os/osmund failed"),
            "clone https://<REDACTED_SECRET>@git.osmund.uk/osmund-os/osmund failed"
        );

        // mailto:
        assert_eq!(
            redact_pii("contact mailto:ops@osmund.uk"),
            "contact mailto:<REDACTED_EMAIL>"
        );

        // Cross-OS home paths & newline preservation
        let multiline = "linux=/home/jordan/.config/osmund/hud.json\nwindows=C:\\Users\\Jordan\\AppData\\Local\\osmund\npublic=C:\\Users\\Public\\osmund";
        assert_eq!(
            redact_pii(multiline),
            "linux=/home/<REDACTED_USER>/.config/osmund/hud.json\nwindows=C:\\Users\\<REDACTED_USER>\\AppData\\Local\\osmund\npublic=C:\\Users\\Public\\osmund"
        );

        // PEM private key block (complete & truncated)
        let pem = "start\n-----BEGIN RSA PRIVATE KEY-----\nMIIEowIBAAKCAQEA\nsecretbody\n-----END RSA PRIVATE KEY-----\nend";
        assert_eq!(redact_pii(pem), "start\n<REDACTED_SECRET>\nend");

        let truncated_pem = "oops -----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjE=";
        assert_eq!(redact_pii(truncated_pem), "oops <REDACTED_SECRET>");
    }

    #[test]
    fn redactor_avoids_false_positives_on_system_strings() {
        let benign = "osmund@0.1.0 listening on 127.0.0.1 (Cyber Essentials Plus v3.3.1) asian akita foo@.bar foo@bar.";
        assert_eq!(redact_pii(benign), benign);
    }

    #[test]
    fn os_kind_parsing_and_gui_capabilities() {
        assert_eq!(OsKind::ALL.len(), 3);
        assert!(OsKind::Linux.has_gui());
        assert!(OsKind::Windows.has_gui());
        assert!(!OsKind::Headless.has_gui());

        for kind in OsKind::ALL {
            assert_eq!(OsKind::from_str(&kind.to_string()).unwrap(), kind);
            assert_eq!(
                OsKind::from_str(&kind.as_str().to_ascii_uppercase()).unwrap(),
                kind
            );
        }
        assert!(OsKind::from_str("solaris").is_err());
    }

    #[test]
    fn zero_dyn_cross_os_adapters_work_statically() {
        struct MockTarget {
            active: RefCell<String>,
        }
        impl ThemeTarget for MockTarget {
            fn apply_theme(&self, palette: &ThemePalette) -> Result<(), String> {
                *self.active.borrow_mut() = palette.id.to_string();
                Ok(())
            }
            fn current_theme_id(&self) -> Result<String, String> {
                Ok(self.active.borrow().clone())
            }
        }

        struct MockOs {
            kind: OsKind,
            hostname: String,
        }
        impl OsAdapter for MockOs {
            fn os_kind(&self) -> OsKind {
                self.kind
            }
            fn health_snapshot(&self) -> Result<HealthSnapshot, String> {
                Ok(HealthSnapshot {
                    os: self.kind,
                    hostname: self.hostname.clone(),
                    idle_ram_mb: if self.kind.has_gui() { 720 } else { 260 },
                    telemetry_disabled: true,
                    active_theme_id: if self.kind.has_gui() {
                        DEFAULT_DARK_THEME_ID.into()
                    } else {
                        "none-headless".into()
                    },
                })
            }
            fn list_snapshots(&self) -> Result<Vec<SystemSnapshot>, String> {
                Ok(Vec::new())
            }
            fn create_snapshot(&self, description: &str) -> Result<SystemSnapshot, String> {
                Ok(SystemSnapshot {
                    id: "snap-1".into(),
                    created_utc: "2026-12-29T12:00:00Z".into(),
                    description: description.into(),
                })
            }
        }
        impl SecurityAuditor for MockOs {
            fn audit_ce_plus(&self) -> Result<AuditReport, String> {
                Ok(AuditReport {
                    os: self.kind,
                    standard: CE_PLUS_STANDARD,
                    findings: CePlusControl::ALL
                        .into_iter()
                        .map(|control| AuditFinding {
                            control,
                            status: ControlStatus::Pass,
                            evidence: format!(
                                "{} {} ok (owner=ops@osmund.uk)",
                                self.kind,
                                control.id()
                            ),
                        })
                        .collect(),
                })
            }
        }

        let target = MockTarget {
            active: RefCell::new(DEFAULT_DARK_THEME_ID.into()),
        };
        let applied = apply_builtin_theme(&target, "light").unwrap();
        assert_eq!(applied, &OSMUND_WHITE_CLIFFS);
        assert_eq!(target.current_theme_id().unwrap(), DEFAULT_LIGHT_THEME_ID);
        assert!(apply_builtin_theme(&target, "unknown-theme").is_err());

        for kind in OsKind::ALL {
            let os = MockOs {
                kind,
                hostname: format!("{kind}-node-user@osmund.uk"),
            };
            let snap = health_snapshot_redacted(&os).unwrap();
            assert_eq!(snap.os, kind);
            assert!(snap.telemetry_disabled);
            assert!(!snap.hostname.contains("osmund.uk"));

            let report = audit_ce_plus_redacted(&os).unwrap();
            assert!(report.is_complete_ce_plus_pass());
            assert!(report
                .findings
                .iter()
                .all(|f| !f.evidence.contains("ops@osmund.uk")));
        }
    }
}
