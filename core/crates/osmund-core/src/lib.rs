#![forbid(unsafe_code)]
//! `osmund-core`: shared OS-agnostic traits and canonical data types implemented by
//! `os/linux`, `os/windows`, and `os/headless`.
//!
//! All hot-path contracts in this crate are static-dispatch friendly (zero `dyn`) and
//! compiled with `#![forbid(unsafe_code)]`.

pub mod biometric;
pub mod biometrics;
pub mod cli;
pub mod companion;
pub mod glass;
pub mod json;
pub mod layout;
pub mod morphglass;
pub mod paths;
pub mod polish;
pub mod pqc;
pub mod privacy;
pub mod safe_area;
pub mod screen_damage;
pub mod sha256;
pub mod snap;

use std::borrow::Cow;
use std::collections::HashSet;
use std::fmt;
use std::str::FromStr;

pub use biometric::{
    verify_with_gate, BiometricAuthenticator, BiometricGate, BiometricKind, BiometricPolicy,
    BiometricState, BiometricVerifyResult, DEFAULT_MAX_BIOMETRIC_FAILS,
};
pub use biometrics::{
    biometric_capability_json, verify_biometric_user, BiometricCapability, BiometricProvider,
    BiometricVerifyOutcome,
};
pub use cli::{
    is_canonical_or_legacy_cli, parse_cli_invocation, CliCommand, CliInvocation, CANONICAL_CLI_NAME,
    LEGACY_CLI_ALIASES,
};
pub use companion::{
    is_private_or_tailscale_host, parse_pairing_uri, CompanionCardKind, PairingPayload,
    COMPANION_DEFAULT_PORT, PAIR_SCHEME_ALT, PAIR_SCHEME_CANONICAL, PAIR_SCHEME_LEGACY,
    PW_HKDF_INFO_V1, PW_HKDF_INFO_V2_PQ, VIEW_HANDSHAKE_BODY, VIEW_HANDSHAKE_BODY_CANONICAL,
    VIEW_HKDF_INFO_V1,
};
pub use glass::{
    glass_spec_for_theme, render_shell_json_with_glass, GlassSpec, GLASS_MAX_SHADOW_ALPHA,
    GLASS_SCRIM_ALPHA, HYPRLAND_IGNORE_ALPHA, LIQUID_GLASS_DARK_ID, LIQUID_GLASS_LIGHT_ID,
    OSMUND_LIQUID_GLASS_DARK, OSMUND_LIQUID_GLASS_DARK_PALETTE, OSMUND_LIQUID_GLASS_LIGHT,
    OSMUND_LIQUID_GLASS_LIGHT_PALETTE,
};
pub use json::{encode_json_string, push_json_string};
pub use layout::{
    apply_builtin_layout, builtin_layout, builtin_layouts, install_validated_addon_layout,
    switch_layout_package, BarPosition, DockMode, FleaLayoutMode, LauncherStyle,
    LayoutPackageManager, LayoutSpec, LayoutSwitchReport, ShellLayoutAdapter, TaskbarMode,
    TitlebarButtons, WindowLayoutMode, BUILTIN_LAYOUT_IDS, DEFAULT_LAYOUT_ID,
    LAYOUT_PACKAGE_MACOS, LAYOUT_PACKAGE_OMARCHY, LAYOUT_PACKAGE_UBUNTU, LAYOUT_PACKAGE_WINDOWS,
};
pub use morphglass::{
    ClusterDivider, DividerAxis, DockEdge, FusionOutcome, MetaballBridge, MorphCluster,
    MorphGlassConfig, MorphGlassEngine, MorphGlassWmAdapter, MorphWindow, MIN_MORPH_WINDOW_H,
    MIN_MORPH_WINDOW_W, MORPHGLASS_CONFIG_SCHEMA,
};
pub use paths::{is_safe_path_segment, OsPaths};
pub use polish::{
    apply_builtin_cursor_theme, builtin_cursor_theme, find_locale, is_rtl_locale,
    CursorThemeAdapter, CursorThemeSpec, LocaleEntry, ScreensaverConfig, ScreensaverPreset,
    SecureBootPosture, BUILTIN_CURSOR_THEMES, DEFAULT_CURSOR_SIZE_PX, DEFAULT_CURSOR_THEME_ID,
    DEFAULT_LOCALE_CODE, DEFAULT_SCREENSAVER_IDLE_SECS, MAX_SCREENSAVER_IDLE_SECS,
    MIN_SCREENSAVER_IDLE_SECS, SUPPORTED_LOCALES,
};
pub use pqc::{
    audit_pqc_posture, parse_ssh_config_ml_kem, parse_tls_groups_ml_kem,
    validate_pqc_update_manifest, PostQuantumAuditor, PqcConsolePosture, PqcKemAlgorithm,
    PqcSigAlgorithm, CE_PQC_CONTROL_ID, CE_PQC_CONTROL_TITLE,
};
pub use privacy::{
    enforce_app_policy, enforce_system_privacy_policy, AppPermission, AppPermissionEnforcer,
    AppPermissionPolicy, IdleRadioPolicy, LocationPrivacyMode, ProfileKind, SystemPrivacyEnforcer,
    SystemPrivacyPolicy,
};
pub use safe_area::{
    is_valid_display_name, DeadZoneRect, DisplaySafeAreaConfig, EdgeInsets, MonitorSafeArea,
    NotchCutout, NotchSplitBar, ScreenRect, DEFAULT_MONITOR_KEY, DISPLAY_SAFE_AREAS_FILENAME,
    MAX_INSET_PX, MIN_USABLE_HEIGHT, MIN_USABLE_WIDTH,
};
pub use screen_damage::{
    DamageChoice, DamagedZone, DisplayDamage, GoodPart, KeptKind, KeptZone, PartLimits,
    ScreenDamageFile,
};
pub use sha256::{sha256, sha256_hex};
pub use snap::{detect_screen_snap_zone, solve_screen_snap_rect, SnapZone};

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

    /// Renders `theme.toml` byte-for-byte identical to `core/scripts/generate-themes.py`.
    pub fn to_linux_theme_toml(&self) -> String {
        format!(
            "[theme]\nname = \"{}\"\ndisplay_name = \"{}\"\nappearance = \"{}\"\n",
            self.id,
            self.display_name,
            self.appearance.as_str()
        )
    }

    /// Renders `colors.toml` byte-for-byte identical to `core/scripts/generate-themes.py`.
    pub fn to_linux_colors_toml(&self) -> String {
        let mut out = String::from("[colors]\n");
        for (key, hex) in self.tokens() {
            out.push_str(key);
            out.push_str(" = \"");
            out.push_str(&hex.to_ascii_lowercase());
            out.push_str("\"\n");
        }
        out
    }

    /// Renders the canonical Quickshell `shell.json` payload consumed by `Theme.qml`,
    /// `shell.qml`, `spacedock/Commons/Color.qml`, and `DesktopMenu.qml`.
    pub fn to_shell_json(&self) -> String {
        render_shell_json_with_glass(self, None)
    }

    /// Renders `shell.json` with an optional Liquid Glass optical `[glass]` table.
    pub fn to_shell_json_with_glass(&self, glass: Option<&GlassSpec>) -> String {
        render_shell_json_with_glass(self, glass)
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

/// Look up a built-in theme by exact canonical ID (solid or Liquid Glass).
pub fn theme_by_id(id: &str) -> Option<&'static ThemePalette> {
    match id {
        DEFAULT_DARK_THEME_ID => Some(&OSMUND_ADMIRALTY),
        DEFAULT_LIGHT_THEME_ID => Some(&OSMUND_WHITE_CLIFFS),
        LIQUID_GLASS_DARK_ID => Some(&OSMUND_LIQUID_GLASS_DARK_PALETTE),
        LIQUID_GLASS_LIGHT_ID => Some(&OSMUND_LIQUID_GLASS_LIGHT_PALETTE),
        _ => None,
    }
}

/// Resolve a built-in theme from either a canonical ID or a mode alias (`"dark"` / `"light"` / `"liquid-glass"`).
pub fn resolve_theme(id_or_mode: &str) -> Option<&'static ThemePalette> {
    match id_or_mode.trim().to_ascii_lowercase().as_str() {
        "dark" | DEFAULT_DARK_THEME_ID => Some(&OSMUND_ADMIRALTY),
        "light" | DEFAULT_LIGHT_THEME_ID => Some(&OSMUND_WHITE_CLIFFS),
        "liquid-glass" | LIQUID_GLASS_DARK_ID => Some(&OSMUND_LIQUID_GLASS_DARK_PALETTE),
        "liquid-glass-light" | LIQUID_GLASS_LIGHT_ID => Some(&OSMUND_LIQUID_GLASS_LIGHT_PALETTE),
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

    /// Serializes a PII-redacted JSON status object for `osmund status --json`.
    pub fn to_json(&self) -> String {
        let mut out = String::with_capacity(192);
        out.push_str("{\"os\":");
        push_json_string(&mut out, self.os.as_str());
        out.push_str(",\"hostname\":");
        push_json_string(&mut out, &redact_pii_cow(&self.hostname));
        out.push_str(&format!(
            ",\"idle_ram_mb\":{},\"telemetry_disabled\":{},\"active_theme_id\":",
            self.idle_ram_mb, self.telemetry_disabled
        ));
        push_json_string(&mut out, &self.active_theme_id);
        out.push('}');
        out
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemSnapshot {
    pub id: String,
    pub created_utc: String,
    pub description: String,
}

impl SystemSnapshot {
    /// Serializes a PII-redacted JSON snapshot record.
    pub fn to_json(&self) -> String {
        let mut out = String::with_capacity(160);
        out.push_str("{\"id\":");
        push_json_string(&mut out, &self.id);
        out.push_str(",\"created_utc\":");
        push_json_string(&mut out, &self.created_utc);
        out.push_str(",\"description\":");
        push_json_string(&mut out, &redact_pii_cow(&self.description));
        out.push('}');
        out
    }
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

impl ControlStatus {
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            ControlStatus::Pass => "pass",
            ControlStatus::Warn => "warn",
            ControlStatus::Fail => "fail",
        }
    }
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

    /// Computes a deterministic NIST FIPS 180-4 SHA-256 hex digest over the canonical
    /// PII-redacted CE+ v3.3.1 findings for tamper-evident evidence bundles.
    pub fn sha256_evidence_digest(&self) -> String {
        let clean = self.redacted();
        let mut canonical = String::with_capacity(256);
        canonical.push_str(clean.os.as_str());
        canonical.push('\n');
        canonical.push_str(clean.standard);
        canonical.push('\n');
        for f in &clean.findings {
            canonical.push_str(f.control.id());
            canonical.push('|');
            canonical.push_str(f.status.as_str());
            canonical.push('|');
            canonical.push_str(&f.evidence);
            canonical.push('\n');
        }
        sha256_hex(canonical.as_bytes())
    }

    /// Exports a standardized, PII-redacted, SHA-256-attested JSON compliance report
    /// shared across Linux, Windows, and Headless (`osmund audit --ce-plus --json`).
    pub fn to_json(&self) -> String {
        let clean = self.redacted();
        let digest = clean.sha256_evidence_digest();
        let missing = clean.missing_controls();
        let mut out = String::with_capacity(512);
        out.push_str("{\"os\":");
        push_json_string(&mut out, clean.os.as_str());
        out.push_str(",\"standard\":");
        push_json_string(&mut out, clean.standard);
        out.push_str(&format!(
            ",\"passed\":{},\"complete_ce_plus_pass\":{},\"evidence_sha256\":",
            clean.passed(),
            clean.is_complete_ce_plus_pass()
        ));
        push_json_string(&mut out, &digest);
        out.push_str(",\"missing_controls\":[");
        for (idx, ctrl) in missing.iter().enumerate() {
            if idx > 0 {
                out.push(',');
            }
            push_json_string(&mut out, ctrl.id());
        }
        out.push_str("],\"findings\":[");
        for (idx, f) in clean.findings.iter().enumerate() {
            if idx > 0 {
                out.push(',');
            }
            out.push_str("{\"control_id\":");
            push_json_string(&mut out, f.control.id());
            out.push_str(",\"title\":");
            push_json_string(&mut out, f.control.title());
            out.push_str(",\"status\":");
            push_json_string(&mut out, f.status.as_str());
            out.push_str(",\"evidence\":");
            push_json_string(&mut out, &f.evidence);
            out.push('}');
        }
        out.push_str("]}");
        out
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

/// Verifiable runtime posture aligned with `TRUST.md` (OSmund Privacy, Security & Zero-Backdoor Charter).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrustPosture {
    pub telemetry_disabled: bool,
    pub local_first_no_cloud_account: bool,
    pub loopback_only_cdp: bool,
    pub pii_redaction_enabled: bool,
    pub human_takeover_gate_enabled: bool,
    pub ce_plus_complete_pass: bool,
}

impl TrustPosture {
    /// Returns `true` only when every `TRUST.md` charter invariant holds simultaneously.
    #[inline]
    pub const fn is_charter_compliant(self) -> bool {
        self.telemetry_disabled
            && self.local_first_no_cloud_account
            && self.loopback_only_cdp
            && self.pii_redaction_enabled
            && self.human_takeover_gate_enabled
            && self.ce_plus_complete_pass
    }

    /// Returns `true` when both the `TRUST.md` charter AND console-level PQC posture hold.
    #[inline]
    pub const fn is_pqc_charter_compliant(self, pqc: PqcConsolePosture) -> bool {
        self.is_charter_compliant() && pqc.is_pqc_ready()
    }
}

const REDACTED_SECRET: &str = "<REDACTED_SECRET>";
const REDACTED_EMAIL: &str = "<REDACTED_EMAIL>";
const REDACTED_USER: &str = "<REDACTED_USER>";
const REDACTED_CARD: &str = "<REDACTED_CARD>";

/// Summary counters returned by [`redact_pii_with_stats`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RedactionStats {
    pub secrets: usize,
    pub emails: usize,
    pub users: usize,
    pub cards: usize,
}

impl RedactionStats {
    #[inline]
    pub const fn total(self) -> usize {
        self.secrets + self.emails + self.users + self.cards
    }
}

/// Redacts PII & secrets and returns both the sanitized string and exact redaction counts.
pub fn redact_pii_with_stats(input: &str) -> (String, RedactionStats) {
    let sanitized = redact_pii(input);
    let count_new = |marker: &str| {
        sanitized
            .matches(marker)
            .count()
            .saturating_sub(input.matches(marker).count())
    };
    let stats = RedactionStats {
        secrets: count_new(REDACTED_SECRET),
        emails: count_new(REDACTED_EMAIL),
        users: count_new(REDACTED_USER),
        cards: count_new(REDACTED_CARD),
    };
    (sanitized, stats)
}

/// Zero-allocation fast-path PII & secret redactor returning `Cow::Borrowed(input)` when
/// no secrets, emails, home paths, or payment cards are present.
pub fn redact_pii_cow(input: &str) -> Cow<'_, str> {
    if input.len() < 27 {
        return redact_tokens_preserving_whitespace_cow(input);
    }
    match redact_pem_blocks(input) {
        Cow::Borrowed(s) => redact_tokens_preserving_whitespace_cow(s),
        Cow::Owned(pem_redacted) => {
            Cow::Owned(redact_tokens_preserving_whitespace_cow(&pem_redacted).into_owned())
        }
    }
}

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
/// - Luhn-validated major-issuer payment card numbers
pub fn redact_pii(input: &str) -> String {
    redact_pii_cow(input).into_owned()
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

const TOK_HAS_EQ: u8 = 1 << 0;
const TOK_HAS_COLON: u8 = 1 << 1;
const TOK_HAS_AT: u8 = 1 << 2;
const TOK_HAS_COMMA: u8 = 1 << 3;
const TOK_HAS_LT: u8 = 1 << 4;
const TOK_HAS_SEP: u8 = 1 << 5;
const TOK_IS_WS: u8 = 1 << 7;

const fn build_byte_class_table() -> [u8; 256] {
    let mut t = [0u8; 256];
    t[b'=' as usize] = TOK_HAS_EQ;
    t[b':' as usize] = TOK_HAS_COLON;
    t[b'@' as usize] = TOK_HAS_AT;
    t[b',' as usize] = TOK_HAS_COMMA;
    t[b'<' as usize] = TOK_HAS_LT;
    t[b'/' as usize] = TOK_HAS_SEP;
    t[b'\\' as usize] = TOK_HAS_SEP;
    t[b' ' as usize] = TOK_IS_WS;
    t[b'\t' as usize] = TOK_IS_WS;
    t[b'\n' as usize] = TOK_IS_WS;
    t[b'\r' as usize] = TOK_IS_WS;
    t[0x0c] = TOK_IS_WS;
    t
}

const fn build_may_start_secret_or_card_table() -> [bool; 256] {
    let mut t = [false; 256];
    let starters = b"gGsSrRhHxXnNaAe23456\"'`([{<";
    let mut i = 0;
    while i < starters.len() {
        t[starters[i] as usize] = true;
        i += 1;
    }
    t
}

const BYTE_CLASS: [u8; 256] = build_byte_class_table();
const MAY_START_SECRET_OR_CARD: [bool; 256] = build_may_start_secret_or_card_table();

fn redact_tokens_preserving_whitespace_cow(input: &str) -> Cow<'_, str> {
    let mut out: Option<String> = None;
    let bytes = input.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    let mut expect_auth_credential = false;

    while i < len {
        let ws_start = i;
        while i < len && (BYTE_CLASS[bytes[i] as usize] & TOK_IS_WS) != 0 {
            if bytes[i] == b'\n' || bytes[i] == b'\r' {
                expect_auth_credential = false;
            }
            i += 1;
        }
        if i > ws_start {
            if let Some(buf) = out.as_mut() {
                buf.push_str(&input[ws_start..i]);
            }
        }
        if i >= len {
            break;
        }

        let tok_start = i;
        let mut flags = 0u8;
        while i < len {
            let cls = BYTE_CLASS[bytes[i] as usize];
            if (cls & TOK_IS_WS) != 0 {
                break;
            }
            flags |= cls;
            i += 1;
        }
        let token = &input[tok_start..i];

        if expect_auth_credential {
            expect_auth_credential = false;
            if (flags & TOK_HAS_LT) != 0 && is_already_redacted(token) {
                if let Some(buf) = out.as_mut() {
                    buf.push_str(token);
                }
                continue;
            }
            let (lead, core, trail) = split_wrappers(token);
            if !core.is_empty() {
                let buf = ensure_buf(&mut out, input, tok_start);
                buf.push_str(lead);
                buf.push_str(REDACTED_SECRET);
                buf.push_str(trail);
                continue;
            }
        }

        if matches!(token.len(), 5..=10) && is_auth_scheme_token(token) {
            if let Some(buf) = out.as_mut() {
                buf.push_str(token);
            }
            expect_auth_credential = true;
            continue;
        }

        // Ultra-fast skip for plain benign words with no structural symbols and non-secret first byte.
        if flags == 0 && !MAY_START_SECRET_OR_CARD[bytes[tok_start] as usize] {
            if let Some(buf) = out.as_mut() {
                buf.push_str(token);
            }
            continue;
        }

        if !try_write_redacted_token(token, flags, &mut out, input, tok_start) {
            if let Some(buf) = out.as_mut() {
                buf.push_str(token);
            }
        }
    }

    match out {
        Some(buf) => Cow::Owned(buf),
        None => Cow::Borrowed(input),
    }
}

#[inline(always)]
fn ensure_buf<'a>(out: &'a mut Option<String>, input: &str, tok_start: usize) -> &'a mut String {
    out.get_or_insert_with(|| {
        let mut s = String::with_capacity(input.len() + 16);
        s.push_str(&input[..tok_start]);
        s
    })
}

#[inline]
fn token_flags(token: &str) -> u8 {
    let mut flags = 0u8;
    for &b in token.as_bytes() {
        flags |= BYTE_CLASS[b as usize];
    }
    flags & !TOK_IS_WS
}

/// Attempts to redact `token` directly into `out` with zero intermediate `format!` allocations.
/// Returns `true` if `token` was modified and written into `out`; `false` if unchanged.
fn try_write_redacted_token(
    token: &str,
    flags: u8,
    out: &mut Option<String>,
    input: &str,
    tok_start: usize,
) -> bool {
    if (flags & TOK_HAS_LT) != 0 && is_already_redacted(token) {
        return false;
    }

    // Compact comma-separated payloads such as JSON objects/arrays (`{"a":"...","b":"..."}`)
    if (flags & TOK_HAS_COMMA) != 0 && token.strip_suffix(',').unwrap_or(token).contains(',') {
        let mut seg_buf: Option<String> = None;
        let mut offset = 0usize;
        for (idx, seg) in token.split(',').enumerate() {
            if idx > 0 {
                if let Some(sb) = seg_buf.as_mut() {
                    sb.push(',');
                }
                offset += 1;
            }
            if !try_write_redacted_token(seg, token_flags(seg), &mut seg_buf, token, offset) {
                if let Some(sb) = seg_buf.as_mut() {
                    sb.push_str(seg);
                }
            }
            offset += seg.len();
        }
        if let Some(redacted) = seg_buf {
            let buf = ensure_buf(out, input, tok_start);
            buf.push_str(&redacted);
            return true;
        }
        return false;
    }

    // `key=value` assignments
    if (flags & TOK_HAS_EQ) != 0 {
        if let Some((key, value)) = token.split_once('=') {
            let (_, clean_key, _) = split_wrappers(key);
            if is_assignment_key(clean_key) && !value.is_empty() {
                if (flags & TOK_HAS_LT) != 0 && is_already_redacted(value) {
                    return false;
                }
                if is_sensitive_key(clean_key) {
                    let (lead, core, trail) = split_wrappers(value);
                    if !core.is_empty() {
                        let buf = ensure_buf(out, input, tok_start);
                        buf.push_str(key);
                        buf.push('=');
                        buf.push_str(lead);
                        buf.push_str(REDACTED_SECRET);
                        buf.push_str(trail);
                        return true;
                    }
                }
                let val_flags = if flags == TOK_HAS_EQ {
                    0
                } else {
                    token_flags(value)
                };
                if val_flags == 0 && !MAY_START_SECRET_OR_CARD[value.as_bytes()[0] as usize] {
                    return false;
                }
                let val_offset = tok_start + key.len() + 1;
                if let Some(buf) = out.as_mut() {
                    let before_len = buf.len();
                    buf.push_str(key);
                    buf.push('=');
                    let mut nested = Some(std::mem::take(buf));
                    let changed = try_write_redacted_token(
                        value,
                        val_flags,
                        &mut nested,
                        input,
                        val_offset,
                    );
                    *buf = nested.unwrap_or_default();
                    if changed {
                        return true;
                    }
                    buf.truncate(before_len);
                    return false;
                } else {
                    return try_write_redacted_token(value, val_flags, out, input, val_offset);
                }
            }
        }
    }

    // `mailto:<email>`, inline `header:secret` (`token:ghp_...`), and JSON `"key":"value"`.
    if (flags & TOK_HAS_COLON) != 0 {
        if let Some((prefix, rest)) = token.split_once(':') {
            let (p_lead, clean_prefix, p_trail) = split_wrappers(prefix);
            let prefix_trail_ok =
                p_trail.is_empty() || p_trail.bytes().all(|b| matches!(b, b'"' | b'\'' | b'`'));
            // Keys/headers/schemes start with ASCII letter or `_`, skipping timestamps (`2026-...:00:00Z`) in 1 cycle.
            let starts_like_key = clean_prefix
                .as_bytes()
                .first()
                .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_');
            if starts_like_key
                && prefix_trail_ok
                && is_assignment_key(clean_prefix)
                && !rest.is_empty()
                && !rest.starts_with("//")
            {
                if (flags & TOK_HAS_LT) != 0 && is_already_redacted(rest) {
                    return false;
                }
                let (r_lead, r_core, r_trail) = split_wrappers(rest);
                if clean_prefix.eq_ignore_ascii_case("mailto") && p_trail.is_empty() {
                    if (flags & TOK_HAS_AT) != 0 && is_email_address(r_core) {
                        let buf = ensure_buf(out, input, tok_start);
                        buf.push_str(p_lead);
                        buf.push_str(clean_prefix);
                        buf.push(':');
                        buf.push_str(r_lead);
                        buf.push_str(REDACTED_EMAIL);
                        buf.push_str(r_trail);
                        return true;
                    }
                } else {
                    if !r_core.is_empty()
                        && (is_secret_token(r_core) || is_sensitive_key(clean_prefix))
                        && !r_core.eq_ignore_ascii_case("bearer")
                        && !r_core.eq_ignore_ascii_case("basic")
                    {
                        let buf = ensure_buf(out, input, tok_start);
                        buf.push_str(p_lead);
                        buf.push_str(clean_prefix);
                        buf.push_str(p_trail);
                        buf.push(':');
                        buf.push_str(r_lead);
                        buf.push_str(REDACTED_SECRET);
                        buf.push_str(r_trail);
                        return true;
                    }
                    if (flags & TOK_HAS_AT) != 0 && is_email_address(r_core) {
                        let buf = ensure_buf(out, input, tok_start);
                        buf.push_str(p_lead);
                        buf.push_str(clean_prefix);
                        buf.push_str(p_trail);
                        buf.push(':');
                        buf.push_str(r_lead);
                        buf.push_str(REDACTED_EMAIL);
                        buf.push_str(r_trail);
                        return true;
                    }
                    if (flags & TOK_HAS_AT) != 0 {
                        if let Some((scheme, host_and_rest)) = split_url_credentials(r_core) {
                            let buf = ensure_buf(out, input, tok_start);
                            buf.push_str(p_lead);
                            buf.push_str(clean_prefix);
                            buf.push_str(p_trail);
                            buf.push(':');
                            buf.push_str(r_lead);
                            buf.push_str(scheme);
                            buf.push_str("://");
                            buf.push_str(REDACTED_SECRET);
                            buf.push('@');
                            buf.push_str(host_and_rest);
                            buf.push_str(r_trail);
                            return true;
                        }
                    }
                    if (flags & TOK_HAS_SEP) != 0 {
                        if let Some((home_prefix, home_suffix)) = split_home_path(r_core) {
                            let buf = ensure_buf(out, input, tok_start);
                            buf.push_str(p_lead);
                            buf.push_str(clean_prefix);
                            buf.push_str(p_trail);
                            buf.push(':');
                            buf.push_str(r_lead);
                            buf.push_str(home_prefix);
                            buf.push_str(REDACTED_USER);
                            buf.push_str(home_suffix);
                            buf.push_str(r_trail);
                            return true;
                        }
                    }
                    if is_luhn_payment_card(r_core) {
                        let buf = ensure_buf(out, input, tok_start);
                        buf.push_str(p_lead);
                        buf.push_str(clean_prefix);
                        buf.push_str(p_trail);
                        buf.push(':');
                        buf.push_str(r_lead);
                        buf.push_str(REDACTED_CARD);
                        buf.push_str(r_trail);
                        return true;
                    }
                }
            }
        }
    }

    let (lead, core, trail) = split_wrappers(token);
    if core.is_empty() {
        return false;
    }

    // URL embedded credentials: `scheme://user:pass@host/path`
    if (flags & (TOK_HAS_AT | TOK_HAS_COLON)) == (TOK_HAS_AT | TOK_HAS_COLON) {
        if let Some((scheme, host_and_rest)) = split_url_credentials(core) {
            let buf = ensure_buf(out, input, tok_start);
            buf.push_str(lead);
            buf.push_str(scheme);
            buf.push_str("://");
            buf.push_str(REDACTED_SECRET);
            buf.push('@');
            buf.push_str(host_and_rest);
            buf.push_str(trail);
            return true;
        }
    }

    // Linux `/home/<user>` and Windows `C:\Users\<user>` paths
    if (flags & TOK_HAS_SEP) != 0 {
        if let Some((home_prefix, home_suffix)) = split_home_path(core) {
            let buf = ensure_buf(out, input, tok_start);
            buf.push_str(lead);
            buf.push_str(home_prefix);
            buf.push_str(REDACTED_USER);
            buf.push_str(home_suffix);
            buf.push_str(trail);
            return true;
        }
    }

    if is_secret_token(core) {
        let buf = ensure_buf(out, input, tok_start);
        buf.push_str(lead);
        buf.push_str(REDACTED_SECRET);
        buf.push_str(trail);
        return true;
    }

    if (flags & TOK_HAS_AT) != 0 && is_email_address(core) {
        let buf = ensure_buf(out, input, tok_start);
        buf.push_str(lead);
        buf.push_str(REDACTED_EMAIL);
        buf.push_str(trail);
        return true;
    }

    if is_luhn_payment_card(core) {
        let buf = ensure_buf(out, input, tok_start);
        buf.push_str(lead);
        buf.push_str(REDACTED_CARD);
        buf.push_str(trail);
        return true;
    }

    false
}

#[inline(always)]
fn is_auth_scheme_token(token: &str) -> bool {
    let bytes = token.as_bytes();
    if bytes.len() < 5 || bytes.len() > 10 {
        return false;
    }
    let (_, core, _) = split_wrappers(token);
    matches!(core.len(), 5 | 6)
        && (core.eq_ignore_ascii_case("bearer") || core.eq_ignore_ascii_case("basic"))
}

#[inline(always)]
fn is_already_redacted(token: &str) -> bool {
    if token.len() < 15 || !token.as_bytes().contains(&b'<') {
        return false;
    }
    let trimmed = token.trim_matches(|c: char| {
        matches!(
            c,
            '"' | '\'' | '`' | '(' | ')' | '[' | ']' | '{' | '}' | ',' | ';' | '.' | ':' | '!' | '?'
        )
    });
    matches!(
        trimmed,
        REDACTED_SECRET | REDACTED_EMAIL | REDACTED_USER | REDACTED_CARD
    )
}

/// Returns `true` when `core` is a major-issuer payment card number (13–19 digits with optional
/// `-` separators) passing the Luhn mod-10 checksum.
#[inline]
fn is_luhn_payment_card(core: &str) -> bool {
    let bytes = core.as_bytes();
    if bytes.len() < 13 || bytes.len() > 23 || !matches!(bytes[0], b'2'..=b'6') {
        return false;
    }
    let mut digits = [0u8; 19];
    let mut len = 0usize;
    let mut prev_sep = false;
    for b in core.bytes() {
        if b.is_ascii_digit() {
            if len >= 19 {
                return false;
            }
            digits[len] = b - b'0';
            len += 1;
            prev_sep = false;
        } else if b == b'-' {
            if len == 0 || prev_sep {
                return false;
            }
            prev_sep = true;
        } else {
            return false;
        }
    }
    if prev_sep || !(13..=19).contains(&len) {
        return false;
    }
    // Check major IIN prefix so arbitrary numeric IDs / timestamps are not falsely flagged.
    let d0 = digits[0];
    let p2 = d0 * 10 + digits[1];
    let p4 = u16::from(p2) * 100 + u16::from(digits[2] * 10 + digits[3]);
    let known_iin = (d0 == 4 && matches!(len, 13 | 16 | 19))
        || (((51..=55).contains(&p2) || (2221..=2720).contains(&p4)) && len == 16)
        || (matches!(p2, 34 | 37) && len == 15)
        || ((p4 == 6011 || p2 == 65) && matches!(len, 16 | 19));
    if !known_iin {
        return false;
    }
    let mut sum = 0u32;
    let mut double = false;
    for &digit in digits[..len].iter().rev() {
        let mut v = digit;
        if double {
            v *= 2;
            if v > 9 {
                v -= 9;
            }
        }
        sum += u32::from(v);
        double = !double;
    }
    sum.is_multiple_of(10)
}

fn split_wrappers(token: &str) -> (&str, &str, &str) {
    let bytes = token.as_bytes();
    let mut start = 0;
    while start < bytes.len()
        && matches!(bytes[start], b'"' | b'\'' | b'`' | b'(' | b'[' | b'{' | b'<')
    {
        if bytes[start] == b'<' {
            let slice = &token[start..];
            if slice.starts_with(REDACTED_SECRET)
                || slice.starts_with(REDACTED_EMAIL)
                || slice.starts_with(REDACTED_USER)
                || slice.starts_with(REDACTED_CARD)
            {
                break;
            }
        }
        start += 1;
    }
    let mut end = bytes.len();
    while end > start {
        let b = bytes[end - 1];
        if b == b'>' {
            let slice = &token[start..end];
            if slice.ends_with(REDACTED_SECRET)
                || slice.ends_with(REDACTED_EMAIL)
                || slice.ends_with(REDACTED_USER)
                || slice.ends_with(REDACTED_CARD)
            {
                break;
            }
        }
        if matches!(
            b,
            b'"' | b'\'' | b'`' | b')' | b']' | b'}' | b'>' | b',' | b';' | b'.' | b':' | b'!' | b'?'
        ) {
            end -= 1;
        } else {
            break;
        }
    }
    (&token[..start], &token[start..end], &token[end..])
}

fn is_assignment_key(key: &str) -> bool {
    !key.is_empty()
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

#[inline]
fn is_sensitive_key(key: &str) -> bool {
    let bytes = key.as_bytes();
    if bytes.len() < 3 {
        return false;
    }
    let last = bytes[bytes.len() - 1].to_ascii_lowercase();
    match last {
        b'd' => {
            key.eq_ignore_ascii_case("password")
                || key.eq_ignore_ascii_case("passwd")
                || key.eq_ignore_ascii_case("pwd")
                || key.eq_ignore_ascii_case("session_id")
                || ends_with_ignore_ascii_case(key, "_password")
                || ends_with_ignore_ascii_case(key, "_passwd")
        }
        b't' => {
            key.eq_ignore_ascii_case("secret")
                || key.eq_ignore_ascii_case("client_secret")
                || ends_with_ignore_ascii_case(key, "_secret")
        }
        b'y' => {
            key.eq_ignore_ascii_case("api_key")
                || key.eq_ignore_ascii_case("apikey")
                || key.eq_ignore_ascii_case("private_key")
                || ends_with_ignore_ascii_case(key, "_api_key")
                || ends_with_ignore_ascii_case(key, "_apikey")
                || ends_with_ignore_ascii_case(key, "_private_key")
        }
        b'n' => {
            key.eq_ignore_ascii_case("token")
                || key.eq_ignore_ascii_case("access_token")
                || key.eq_ignore_ascii_case("refresh_token")
                || key.eq_ignore_ascii_case("auth_token")
                || key.eq_ignore_ascii_case("session_token")
                || ends_with_ignore_ascii_case(key, "_token")
        }
        b'r' => key.eq_ignore_ascii_case("bearer"),
        b'e' => key.eq_ignore_ascii_case("cookie"),
        _ => false,
    }
}

#[inline]
fn split_url_credentials(core: &str) -> Option<(&str, &str)> {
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
    Some((scheme, &after_scheme[at_pos + 1..]))
}

#[inline]
fn split_home_path(core: &str) -> Option<(&str, &str)> {
    let bytes = core.as_bytes();
    if bytes.len() < 7 {
        return None;
    }
    // Linux/Unix: `/home/<user>` or `/home/<user>/...`
    if bytes[0] == b'/' {
        if let Some(after_home) = core.strip_prefix("/home/") {
            let user_end = after_home.find('/').unwrap_or(after_home.len());
            let user = &after_home[..user_end];
            if !user.is_empty() && user != REDACTED_USER {
                return Some(("/home/", &after_home[user_end..]));
            }
        }
        return None;
    }

    // Windows: `C:\Users\<user>...` or `C:/Users/<user>...`
    if bytes.len() >= 10 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic() {
        let sep = bytes[2];
        if (sep == b'\\' || sep == b'/')
            && bytes[3..8].eq_ignore_ascii_case(b"users")
            && bytes[8] == sep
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
                return Some((&core[..9], &after_users[user_end..]));
            }
        }
    }

    None
}

#[inline]
fn is_secret_token(core: &str) -> bool {
    let bytes = core.as_bytes();
    if bytes.len() < 4 {
        return false;
    }
    match bytes[0].to_ascii_lowercase() {
        b'g' => {
            (bytes.len() > 4
                && (starts_with_ignore_ascii_case(core, "ghp_")
                    || starts_with_ignore_ascii_case(core, "gho_")
                    || starts_with_ignore_ascii_case(core, "ghu_")
                    || starts_with_ignore_ascii_case(core, "ghs_")
                    || starts_with_ignore_ascii_case(core, "ghr_")))
                || (bytes.len() > 11 && starts_with_ignore_ascii_case(core, "github_pat_"))
                || (bytes.len() > 6 && starts_with_ignore_ascii_case(core, "glpat-"))
        }
        b's' => {
            (bytes.len() > 3 && starts_with_ignore_ascii_case(core, "sk-"))
                || (bytes.len() > 8
                    && (starts_with_ignore_ascii_case(core, "sk_live_")
                        || starts_with_ignore_ascii_case(core, "sk_test_")))
        }
        b'r' => {
            bytes.len() > 8
                && (starts_with_ignore_ascii_case(core, "rk_live_")
                    || starts_with_ignore_ascii_case(core, "rk_test_"))
        }
        b'h' => bytes.len() > 3 && starts_with_ignore_ascii_case(core, "hf_"),
        b'x' => {
            bytes.len() > 5
                && (starts_with_ignore_ascii_case(core, "xoxb-")
                    || starts_with_ignore_ascii_case(core, "xoxp-")
                    || starts_with_ignore_ascii_case(core, "xoxa-")
                    || starts_with_ignore_ascii_case(core, "xoxr-")
                    || starts_with_ignore_ascii_case(core, "xoxs-"))
        }
        b'n' => bytes.len() >= 10 && starts_with_ignore_ascii_case(core, "npm_"),
        b'a' => {
            (bytes.len() >= 8
                && starts_with_ignore_ascii_case(core, "akia")
                && bytes.iter().all(u8::is_ascii_alphanumeric))
                || (bytes.len() >= 16
                    && core.starts_with("ASIA")
                    && bytes.iter().all(u8::is_ascii_alphanumeric))
                || (bytes.len() >= 20
                    && core.starts_with("AIza")
                    && bytes
                        .iter()
                        .all(|b| b.is_ascii_alphanumeric() || *b == b'_' || *b == b'-'))
        }
        b'e' => {
            if bytes.len() >= 20 && core.starts_with("eyJ") {
                let mut parts = core.split('.');
                if let (Some(h), Some(p), Some(s), None) =
                    (parts.next(), parts.next(), parts.next(), parts.next())
                {
                    let is_b64url = |seg: &str| {
                        !seg.is_empty()
                            && seg.bytes().all(|b| {
                                b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'=')
                            })
                    };
                    return is_b64url(h) && is_b64url(p) && is_b64url(s);
                }
            }
            false
        }
        _ => false,
    }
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
        assert!(
            spec.contains(&format!("\"id\": \"{CE_PQC_CONTROL_ID}\"")),
            "controls-v3.3.1.json missing {CE_PQC_CONTROL_ID}"
        );
        assert!(
            spec.contains(&format!("\"title\": \"{CE_PQC_CONTROL_TITLE}\"")),
            "controls-v3.3.1.json missing {CE_PQC_CONTROL_TITLE}"
        );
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
