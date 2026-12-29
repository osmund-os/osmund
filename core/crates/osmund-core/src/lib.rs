//! `osmund-core`: shared OS-agnostic traits and canonical data types implemented by
//! `os/linux`, `os/windows`, and `os/headless`.

use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OsKind {
    Linux,
    Windows,
    Headless,
}

impl fmt::Display for OsKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OsKind::Linux => write!(f, "linux"),
            OsKind::Windows => write!(f, "windows"),
            OsKind::Headless => write!(f, "headless"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeAppearance {
    Dark,
    Light,
}

/// Canonical 11-colour palette shared across Linux (Hyprland/Quickshell/Foot),
/// Windows (DWM/Quickshell/Terminal), and Web (`osmund.uk`).
#[derive(Debug, Clone, PartialEq, Eq)]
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

/// Default British dark theme — Abyssal & Pantone 280C Royal Navy + Pantone 186C Scarlet.
pub const OSMUND_ADMIRALTY: ThemePalette = ThemePalette {
    id: "osmund-admiralty",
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
    id: "osmund-dover-chalk",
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

pub fn builtin_osmund_themes() -> [&'static ThemePalette; 2] {
    [&OSMUND_ADMIRALTY, &OSMUND_WHITE_CLIFFS]
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HealthSnapshot {
    pub os: OsKind,
    pub hostname: String,
    pub idle_ram_mb: u64,
    pub telemetry_disabled: bool,
    pub active_theme_id: String,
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

/// Platform adapter implemented once per OS delta (`os/linux`, `os/windows`, `os/headless`).
pub trait OsAdapter {
    fn os_kind(&self) -> OsKind;
    fn health_snapshot(&self) -> Result<HealthSnapshot, String>;
    fn list_snapshots(&self) -> Result<Vec<SystemSnapshot>, String>;
    fn create_snapshot(&self, description: &str) -> Result<SystemSnapshot, String>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CePlusControl {
    Firewall,
    DiskEncryption,
    SecurityUpdates,
    ZeroTelemetry,
    LeastPrivilegeSandbox,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditReport {
    pub os: OsKind,
    pub standard: &'static str,
    pub findings: Vec<AuditFinding>,
}

impl AuditReport {
    pub fn passed(&self) -> bool {
        !self.findings.is_empty()
            && self.findings.iter().all(|f| f.status == ControlStatus::Pass)
    }
}

/// Cyber Essentials Plus v3.3.1 auditor implemented natively per OS.
pub trait SecurityAuditor {
    fn audit_ce_plus(&self) -> Result<AuditReport, String>;
}

/// Shared zero-dependency PII & secret redactor used across MCP, Doctor, and logs.
pub fn redact_pii(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for (idx, token) in input.split_whitespace().enumerate() {
        if idx > 0 {
            out.push(' ');
        }
        let lower = token.to_ascii_lowercase();
        let is_secret_prefix = lower.starts_with("ghp_")
            || lower.starts_with("gho_")
            || lower.starts_with("sk-")
            || lower.starts_with("hf_")
            || lower.starts_with("xoxb-")
            || lower.starts_with("akia");
        let is_email = token.contains('@')
            && token
                .split_once('@')
                .map(|(u, d)| !u.is_empty() && d.contains('.'))
                .unwrap_or(false);
        if is_secret_prefix {
            out.push_str("<REDACTED_SECRET>");
        } else if is_email {
            out.push_str("<REDACTED_EMAIL>");
        } else {
            out.push_str(token);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
