#![forbid(unsafe_code)]
//! OS-agnostic polish contracts for OSmund: themeable cursors, pickable screensavers,
//! 55+ built-in BCP-47 locales (with RTL metadata), and out-of-the-box Secure Boot posture.
//!
//! Pure Rust, zero `unsafe`, zero `dyn` on hot paths, zero external dependencies.

use crate::json::{push_json_string, Json};
use std::fmt;
use std::str::FromStr;

/// Default built-in cursor theme ID (matches `DEFAULT_DARK_THEME_ID`).
pub const DEFAULT_CURSOR_THEME_ID: &str = "osmund-admiralty";
/// Default pointer size in logical pixels for standard cursor themes.
pub const DEFAULT_CURSOR_SIZE_PX: u16 = 24;
/// Default BCP-47 locale code (British English).
pub const DEFAULT_LOCALE_CODE: &str = "en-GB";
/// Default idle timeout before the screensaver activates (5 minutes).
pub const DEFAULT_SCREENSAVER_IDLE_SECS: u32 = 300;
/// Minimum permitted screensaver idle timeout in seconds.
pub const MIN_SCREENSAVER_IDLE_SECS: u32 = 15;
/// Maximum permitted screensaver idle timeout in seconds (24 hours).
pub const MAX_SCREENSAVER_IDLE_SECS: u32 = 86_400;

/// Specification for a themeable OSmund cursor pack shared across Linux, Windows, and shell configs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CursorThemeSpec {
    pub id: &'static str,
    pub display_name: &'static str,
    pub xcursor_name: &'static str,
    pub default_size_px: u16,
    pub high_contrast: bool,
}

impl CursorThemeSpec {
    /// Serialises this cursor theme specification to a canonical RFC 8259 JSON object.
    pub fn to_json(&self) -> String {
        let mut out = String::with_capacity(144);
        out.push_str("{\"id\":");
        push_json_string(&mut out, self.id);
        out.push_str(",\"display_name\":");
        push_json_string(&mut out, self.display_name);
        out.push_str(",\"xcursor_name\":");
        push_json_string(&mut out, self.xcursor_name);
        out.push_str(&format!(
            ",\"default_size_px\":{},\"high_contrast\":{}}}",
            self.default_size_px, self.high_contrast
        ));
        out
    }
}

/// Built-in OSmund cursor themes shipped out of the box.
pub const BUILTIN_CURSOR_THEMES: [CursorThemeSpec; 3] = [
    CursorThemeSpec {
        id: "osmund-admiralty",
        display_name: "OSmund Admiralty",
        xcursor_name: "osmund-admiralty",
        default_size_px: DEFAULT_CURSOR_SIZE_PX,
        high_contrast: false,
    },
    CursorThemeSpec {
        id: "osmund-dover-chalk",
        display_name: "OSmund Dover Chalk",
        xcursor_name: "osmund-dover-chalk",
        default_size_px: DEFAULT_CURSOR_SIZE_PX,
        high_contrast: false,
    },
    CursorThemeSpec {
        id: "osmund-high-contrast",
        display_name: "OSmund High Contrast",
        xcursor_name: "osmund-high-contrast",
        default_size_px: 32,
        high_contrast: true,
    },
];

/// Looks up a built-in cursor theme by ID (case-insensitive, trimmed).
pub fn builtin_cursor_theme(id: &str) -> Option<&'static CursorThemeSpec> {
    let needle = id.trim();
    BUILTIN_CURSOR_THEMES
        .iter()
        .find(|theme| theme.id.eq_ignore_ascii_case(needle))
}

/// Platform adapter for applying and querying the active cursor theme without dynamic dispatch.
pub trait CursorThemeAdapter {
    fn apply_cursor_theme(&self, theme: &CursorThemeSpec) -> Result<(), String>;
    fn active_cursor_theme(&self) -> Result<String, String>;
}

/// Static-dispatch helper that resolves a built-in cursor theme ID and applies it to `adapter`.
#[inline]
pub fn apply_builtin_cursor_theme<A: CursorThemeAdapter>(
    adapter: &A,
    theme_id: &str,
) -> Result<&'static CursorThemeSpec, String> {
    let theme = builtin_cursor_theme(theme_id)
        .ok_or_else(|| format!("unknown OSmund cursor theme: {}", theme_id.trim()))?;
    adapter.apply_cursor_theme(theme)?;
    Ok(theme)
}

/// Built-in pickable screensaver presets for OSmund desktop sessions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ScreensaverPreset {
    #[default]
    DriftGlows,
    ClockMinimal,
    AdmiraltyRadar,
    Starfield,
    Blank,
}

impl ScreensaverPreset {
    pub const ALL: [ScreensaverPreset; 5] = [
        ScreensaverPreset::DriftGlows,
        ScreensaverPreset::ClockMinimal,
        ScreensaverPreset::AdmiraltyRadar,
        ScreensaverPreset::Starfield,
        ScreensaverPreset::Blank,
    ];

    #[inline(always)]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::DriftGlows => "drift-glows",
            Self::ClockMinimal => "clock-minimal",
            Self::AdmiraltyRadar => "admiralty-radar",
            Self::Starfield => "starfield",
            Self::Blank => "blank",
        }
    }

    #[inline(always)]
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::DriftGlows => "Drift Glows",
            Self::ClockMinimal => "Clock Minimal",
            Self::AdmiraltyRadar => "Admiralty Radar",
            Self::Starfield => "Starfield",
            Self::Blank => "Blank",
        }
    }
}

impl fmt::Display for ScreensaverPreset {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ScreensaverPreset {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "drift-glows" | "drift_glows" | "driftglows" => Ok(Self::DriftGlows),
            "clock-minimal" | "clock_minimal" | "clockminimal" => Ok(Self::ClockMinimal),
            "admiralty-radar" | "admiralty_radar" | "admiraltyradar" => Ok(Self::AdmiraltyRadar),
            "starfield" => Ok(Self::Starfield),
            "blank" => Ok(Self::Blank),
            other => Err(format!("unknown screensaver preset: {other}")),
        }
    }
}

/// Persistent screensaver configuration shared between CLI, Quickshell settings, and idle daemon.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ScreensaverConfig {
    pub preset: ScreensaverPreset,
    pub idle_timeout_secs: u32,
    pub show_clock: bool,
}

impl Default for ScreensaverConfig {
    fn default() -> Self {
        Self {
            preset: ScreensaverPreset::DriftGlows,
            idle_timeout_secs: DEFAULT_SCREENSAVER_IDLE_SECS,
            show_clock: true,
        }
    }
}

impl ScreensaverConfig {
    /// Validates bounds for all fields in this screensaver configuration.
    pub fn validate(&self) -> Result<(), String> {
        if self.idle_timeout_secs < MIN_SCREENSAVER_IDLE_SECS
            || self.idle_timeout_secs > MAX_SCREENSAVER_IDLE_SECS
        {
            return Err(format!(
                "idle_timeout_secs must be between {} and {} (got {})",
                MIN_SCREENSAVER_IDLE_SECS, MAX_SCREENSAVER_IDLE_SECS, self.idle_timeout_secs
            ));
        }
        Ok(())
    }

    /// Serialises this configuration to a canonical RFC 8259 JSON object.
    pub fn to_json(&self) -> String {
        let mut out = String::with_capacity(96);
        out.push_str("{\"preset\":");
        push_json_string(&mut out, self.preset.as_str());
        out.push_str(&format!(
            ",\"idle_timeout_secs\":{},\"show_clock\":{}}}",
            self.idle_timeout_secs, self.show_clock
        ));
        out
    }

    /// Parses and validates a [`ScreensaverConfig`] from a JSON object string.
    pub fn from_json(raw: &str) -> Result<Self, String> {
        let doc = Json::parse(raw)?;
        if !matches!(doc, Json::Obj(_)) {
            return Err("screensaver config must be a JSON object".into());
        }

        let preset_raw = doc
            .get("preset")
            .and_then(Json::as_str)
            .ok_or_else(|| "missing or non-string 'preset' field".to_string())?;
        let preset = ScreensaverPreset::from_str(preset_raw)?;

        let idle_timeout_secs = match doc.get("idle_timeout_secs") {
            Some(Json::Num(text)) => text
                .parse::<u32>()
                .map_err(|_| format!("invalid integer 'idle_timeout_secs': {text}"))?,
            Some(_) => return Err("'idle_timeout_secs' must be an integer".into()),
            None => return Err("missing 'idle_timeout_secs' field".into()),
        };

        let show_clock = doc
            .get("show_clock")
            .and_then(Json::as_bool)
            .ok_or_else(|| "missing or non-boolean 'show_clock' field".to_string())?;

        let cfg = Self {
            preset,
            idle_timeout_secs,
            show_clock,
        };
        cfg.validate()?;
        Ok(cfg)
    }
}

/// Metadata for a supported BCP-47 locale in OSmund.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LocaleEntry {
    pub code: &'static str,
    pub english_name: &'static str,
    pub native_name: &'static str,
    pub rtl: bool,
}

impl LocaleEntry {
    /// Serialises this locale entry to a canonical RFC 8259 JSON object.
    pub fn to_json(&self) -> String {
        let mut out = String::with_capacity(128);
        out.push_str("{\"code\":");
        push_json_string(&mut out, self.code);
        out.push_str(",\"english_name\":");
        push_json_string(&mut out, self.english_name);
        out.push_str(",\"native_name\":");
        push_json_string(&mut out, self.native_name);
        out.push_str(&format!(",\"rtl\":{}}}", self.rtl));
        out
    }
}

/// Built-in BCP-47 locales supported across OSmund installer, settings, and shell UI.
///
/// Defaults to British English (`en-GB`) and includes UK/Celtic languages, major European,
/// Asian, African, and right-to-left (RTL) locales.
pub const SUPPORTED_LOCALES: &[LocaleEntry] = &[
    // United Kingdom, Ireland & English variants
    LocaleEntry { code: "en-GB", english_name: "English (United Kingdom)", native_name: "English (UK)", rtl: false },
    LocaleEntry { code: "cy-GB", english_name: "Welsh", native_name: "Cymraeg", rtl: false },
    LocaleEntry { code: "gd-GB", english_name: "Scottish Gaelic", native_name: "Gàidhlig", rtl: false },
    LocaleEntry { code: "ga-IE", english_name: "Irish", native_name: "Gaeilge", rtl: false },
    LocaleEntry { code: "en-US", english_name: "English (United States)", native_name: "English (US)", rtl: false },
    LocaleEntry { code: "en-AU", english_name: "English (Australia)", native_name: "English (Australia)", rtl: false },
    LocaleEntry { code: "en-CA", english_name: "English (Canada)", native_name: "English (Canada)", rtl: false },
    // Major European languages
    LocaleEntry { code: "fr-FR", english_name: "French (France)", native_name: "Français (France)", rtl: false },
    LocaleEntry { code: "fr-CA", english_name: "French (Canada)", native_name: "Français (Canada)", rtl: false },
    LocaleEntry { code: "de-DE", english_name: "German", native_name: "Deutsch", rtl: false },
    LocaleEntry { code: "es-ES", english_name: "Spanish (Spain)", native_name: "Español (España)", rtl: false },
    LocaleEntry { code: "es-MX", english_name: "Spanish (Mexico)", native_name: "Español (México)", rtl: false },
    LocaleEntry { code: "pt-PT", english_name: "Portuguese (Portugal)", native_name: "Português (Portugal)", rtl: false },
    LocaleEntry { code: "pt-BR", english_name: "Portuguese (Brazil)", native_name: "Português (Brasil)", rtl: false },
    LocaleEntry { code: "it-IT", english_name: "Italian", native_name: "Italiano", rtl: false },
    LocaleEntry { code: "nl-NL", english_name: "Dutch", native_name: "Nederlands", rtl: false },
    LocaleEntry { code: "sv-SE", english_name: "Swedish", native_name: "Svenska", rtl: false },
    LocaleEntry { code: "nb-NO", english_name: "Norwegian Bokmål", native_name: "Norsk bokmål", rtl: false },
    LocaleEntry { code: "da-DK", english_name: "Danish", native_name: "Dansk", rtl: false },
    LocaleEntry { code: "fi-FI", english_name: "Finnish", native_name: "Suomi", rtl: false },
    LocaleEntry { code: "is-IS", english_name: "Icelandic", native_name: "Íslenska", rtl: false },
    LocaleEntry { code: "pl-PL", english_name: "Polish", native_name: "Polski", rtl: false },
    LocaleEntry { code: "cs-CZ", english_name: "Czech", native_name: "Čeština", rtl: false },
    LocaleEntry { code: "sk-SK", english_name: "Slovak", native_name: "Slovenčina", rtl: false },
    LocaleEntry { code: "hu-HU", english_name: "Hungarian", native_name: "Magyar", rtl: false },
    LocaleEntry { code: "ro-RO", english_name: "Romanian", native_name: "Română", rtl: false },
    LocaleEntry { code: "bg-BG", english_name: "Bulgarian", native_name: "Български", rtl: false },
    LocaleEntry { code: "hr-HR", english_name: "Croatian", native_name: "Hrvatski", rtl: false },
    LocaleEntry { code: "sl-SI", english_name: "Slovenian", native_name: "Slovenščina", rtl: false },
    LocaleEntry { code: "sr-RS", english_name: "Serbian", native_name: "Српски", rtl: false },
    LocaleEntry { code: "el-GR", english_name: "Greek", native_name: "Ελληνικά", rtl: false },
    LocaleEntry { code: "uk-UA", english_name: "Ukrainian", native_name: "Українська", rtl: false },
    LocaleEntry { code: "ru-RU", english_name: "Russian", native_name: "Русский", rtl: false },
    LocaleEntry { code: "lt-LT", english_name: "Lithuanian", native_name: "Lietuvių", rtl: false },
    LocaleEntry { code: "lv-LV", english_name: "Latvian", native_name: "Latviešu", rtl: false },
    LocaleEntry { code: "et-EE", english_name: "Estonian", native_name: "Eesti", rtl: false },
    LocaleEntry { code: "ca-ES", english_name: "Catalan", native_name: "Català", rtl: false },
    LocaleEntry { code: "eu-ES", english_name: "Basque", native_name: "Euskara", rtl: false },
    LocaleEntry { code: "tr-TR", english_name: "Turkish", native_name: "Türkçe", rtl: false },
    // Right-to-left (RTL) locales
    LocaleEntry { code: "ar-SA", english_name: "Arabic (Saudi Arabia)", native_name: "العربية (السعودية)", rtl: true },
    LocaleEntry { code: "ar-EG", english_name: "Arabic (Egypt)", native_name: "العربية (مصر)", rtl: true },
    LocaleEntry { code: "he-IL", english_name: "Hebrew", native_name: "עברית", rtl: true },
    LocaleEntry { code: "fa-IR", english_name: "Persian", native_name: "فارسی", rtl: true },
    LocaleEntry { code: "ur-PK", english_name: "Urdu", native_name: "اردو", rtl: true },
    // Asian & Pacific languages
    LocaleEntry { code: "zh-CN", english_name: "Chinese (Simplified)", native_name: "简体中文", rtl: false },
    LocaleEntry { code: "zh-TW", english_name: "Chinese (Traditional)", native_name: "繁體中文", rtl: false },
    LocaleEntry { code: "ja-JP", english_name: "Japanese", native_name: "日本語", rtl: false },
    LocaleEntry { code: "ko-KR", english_name: "Korean", native_name: "한국어", rtl: false },
    LocaleEntry { code: "hi-IN", english_name: "Hindi", native_name: "हिन्दी", rtl: false },
    LocaleEntry { code: "bn-BD", english_name: "Bengali", native_name: "বাংলা", rtl: false },
    LocaleEntry { code: "ta-IN", english_name: "Tamil", native_name: "தமிழ்", rtl: false },
    LocaleEntry { code: "te-IN", english_name: "Telugu", native_name: "తెలుగు", rtl: false },
    LocaleEntry { code: "mr-IN", english_name: "Marathi", native_name: "मराठी", rtl: false },
    LocaleEntry { code: "pa-IN", english_name: "Punjabi", native_name: "ਪੰਜਾਬੀ", rtl: false },
    LocaleEntry { code: "th-TH", english_name: "Thai", native_name: "ไทย", rtl: false },
    LocaleEntry { code: "vi-VN", english_name: "Vietnamese", native_name: "Tiếng Việt", rtl: false },
    LocaleEntry { code: "id-ID", english_name: "Indonesian", native_name: "Bahasa Indonesia", rtl: false },
    LocaleEntry { code: "ms-MY", english_name: "Malay", native_name: "Bahasa Melayu", rtl: false },
    LocaleEntry { code: "fil-PH", english_name: "Filipino", native_name: "Filipino", rtl: false },
    // African languages
    LocaleEntry { code: "sw-KE", english_name: "Swahili", native_name: "Kiswahili", rtl: false },
    LocaleEntry { code: "am-ET", english_name: "Amharic", native_name: "አማርኛ", rtl: false },
    LocaleEntry { code: "yo-NG", english_name: "Yoruba", native_name: "Yorùbá", rtl: false },
    LocaleEntry { code: "zu-ZA", english_name: "Zulu", native_name: "isiZulu", rtl: false },
    LocaleEntry { code: "af-ZA", english_name: "Afrikaans", native_name: "Afrikaans", rtl: false },
];

/// Finds a supported locale by BCP-47 tag (case-insensitive, accepting `-` or `_` separators).
pub fn find_locale(code: &str) -> Option<&'static LocaleEntry> {
    let trimmed = code.trim();
    if trimmed.is_empty() {
        return None;
    }
    SUPPORTED_LOCALES.iter().find(|entry| {
        entry.code.len() == trimmed.len()
            && entry
                .code
                .bytes()
                .zip(trimmed.bytes())
                .all(|(a, b)| a.eq_ignore_ascii_case(if b == b'_' { &b'-' } else { &b }))
    })
}

/// Returns `true` when `code` matches a supported right-to-left (RTL) locale.
#[inline]
pub fn is_rtl_locale(code: &str) -> bool {
    find_locale(code).is_some_and(|entry| entry.rtl)
}

/// Verifiable out-of-the-box UEFI Secure Boot and measured boot posture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct SecureBootPosture {
    pub uefi_secure_boot: bool,
    pub tpm2_active: bool,
    pub enrolled_platform_keys: bool,
    pub measured_boot_ok: bool,
}

impl SecureBootPosture {
    /// Returns `true` only when UEFI Secure Boot, TPM 2.0, enrolled platform keys,
    /// and measured boot are all simultaneously active and verified.
    #[inline(always)]
    pub const fn is_out_of_box_ready(&self) -> bool {
        self.uefi_secure_boot
            && self.tpm2_active
            && self.enrolled_platform_keys
            && self.measured_boot_ok
    }

    /// Serialises this Secure Boot posture to a canonical RFC 8259 JSON object.
    pub fn to_json(&self) -> String {
        format!(
            "{{\"uefi_secure_boot\":{},\"tpm2_active\":{},\"enrolled_platform_keys\":{},\"measured_boot_ok\":{},\"out_of_box_ready\":{}}}",
            self.uefi_secure_boot,
            self.tpm2_active,
            self.enrolled_platform_keys,
            self.measured_boot_ok,
            self.is_out_of_box_ready()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::HashSet;

    struct MemoryCursorAdapter {
        active: RefCell<String>,
    }

    impl MemoryCursorAdapter {
        fn new(initial: &str) -> Self {
            Self {
                active: RefCell::new(initial.to_string()),
            }
        }
    }

    impl CursorThemeAdapter for MemoryCursorAdapter {
        fn apply_cursor_theme(&self, theme: &CursorThemeSpec) -> Result<(), String> {
            *self.active.borrow_mut() = theme.id.to_string();
            Ok(())
        }

        fn active_cursor_theme(&self) -> Result<String, String> {
            Ok(self.active.borrow().clone())
        }
    }

    #[test]
    fn supported_locales_count_uniqueness_and_required_entries() {
        assert!(
            SUPPORTED_LOCALES.len() >= 55,
            "expected at least 55 locales, got {}",
            SUPPORTED_LOCALES.len()
        );

        let mut seen = HashSet::new();
        for entry in SUPPORTED_LOCALES {
            let lower = entry.code.to_ascii_lowercase();
            assert!(
                seen.insert(lower),
                "duplicate locale code detected: {}",
                entry.code
            );
            assert!(
                !entry.english_name.trim().is_empty(),
                "empty english_name for {}",
                entry.code
            );
            assert!(
                !entry.native_name.trim().is_empty(),
                "empty native_name for {}",
                entry.code
            );
        }

        assert_eq!(SUPPORTED_LOCALES[0].code, DEFAULT_LOCALE_CODE);
        for required in [
            "en-GB", "cy-GB", "gd-GB", "fr-FR", "de-DE", "ja-JP", "sw-KE", "ar-SA", "he-IL",
            "fa-IR", "ur-PK",
        ] {
            assert!(
                find_locale(required).is_some(),
                "missing required locale {required}"
            );
        }
    }

    #[test]
    fn locale_lookup_and_rtl_detection() {
        assert_eq!(find_locale("en-gb").unwrap().code, "en-GB");
        assert_eq!(find_locale("en_GB").unwrap().code, "en-GB");
        assert_eq!(find_locale("  cy-GB  ").unwrap().english_name, "Welsh");
        assert!(find_locale("").is_none());
        assert!(find_locale("xx-ZZ").is_none());

        for rtl in ["ar-SA", "ar-EG", "he-IL", "fa-IR", "ur-PK", "ar_sa"] {
            assert!(is_rtl_locale(rtl), "{rtl} must be detected as RTL");
        }
        for ltr in ["en-GB", "cy-GB", "gd-GB", "fr-FR", "ja-JP", "sw-KE", "unknown"] {
            assert!(!is_rtl_locale(ltr), "{ltr} must not be detected as RTL");
        }

        let gb = find_locale("en-GB").unwrap();
        let gb_json = gb.to_json();
        assert!(gb_json.contains("\"code\":\"en-GB\""));
        assert!(gb_json.contains("\"rtl\":false"));
    }

    #[test]
    fn screensaver_config_json_round_trip_and_validation() {
        for preset in ScreensaverPreset::ALL {
            let cfg = ScreensaverConfig {
                preset,
                idle_timeout_secs: 180,
                show_clock: preset != ScreensaverPreset::Blank,
            };
            let json = cfg.to_json();
            let decoded = ScreensaverConfig::from_json(&json).expect("valid round-trip JSON");
            assert_eq!(decoded, cfg);
            assert_eq!(preset.to_string(), preset.as_str());
            assert_eq!(ScreensaverPreset::from_str(preset.as_str()).unwrap(), preset);
        }

        let default_cfg = ScreensaverConfig::default();
        assert_eq!(default_cfg.preset, ScreensaverPreset::DriftGlows);
        assert_eq!(default_cfg.idle_timeout_secs, DEFAULT_SCREENSAVER_IDLE_SECS);
        assert!(default_cfg.show_clock);
        assert!(default_cfg.validate().is_ok());

        // Validation rejects out-of-range timeouts
        let too_short = ScreensaverConfig {
            idle_timeout_secs: MIN_SCREENSAVER_IDLE_SECS - 1,
            ..default_cfg
        };
        assert!(too_short.validate().is_err());
        assert!(ScreensaverConfig::from_json(&too_short.to_json()).is_err());

        let too_long = ScreensaverConfig {
            idle_timeout_secs: MAX_SCREENSAVER_IDLE_SECS + 1,
            ..default_cfg
        };
        assert!(too_long.validate().is_err());
        assert!(ScreensaverConfig::from_json(&too_long.to_json()).is_err());

        // Invalid JSON inputs fail cleanly
        for bad in [
            "",
            "[]",
            "{}",
            r#"{"preset":"unknown","idle_timeout_secs":300,"show_clock":true}"#,
            r#"{"preset":"starfield","idle_timeout_secs":-5,"show_clock":true}"#,
            r#"{"preset":"starfield","idle_timeout_secs":30.5,"show_clock":true}"#,
            r#"{"preset":"starfield","idle_timeout_secs":300,"show_clock":"yes"}"#,
        ] {
            assert!(
                ScreensaverConfig::from_json(bad).is_err(),
                "expected error for malformed config: {bad}"
            );
        }
    }

    #[test]
    fn cursor_theme_adapter_static_dispatch_and_builtins() {
        assert_eq!(BUILTIN_CURSOR_THEMES.len(), 3);
        let ids: Vec<&str> = BUILTIN_CURSOR_THEMES.iter().map(|t| t.id).collect();
        assert_eq!(
            ids,
            vec!["osmund-admiralty", "osmund-dover-chalk", "osmund-high-contrast"]
        );
        assert!(builtin_cursor_theme("osmund-high-contrast").unwrap().high_contrast);
        assert!(!builtin_cursor_theme("osmund-admiralty").unwrap().high_contrast);

        let adapter = MemoryCursorAdapter::new(DEFAULT_CURSOR_THEME_ID);
        assert_eq!(adapter.active_cursor_theme().unwrap(), "osmund-admiralty");

        let applied = apply_builtin_cursor_theme(&adapter, "osmund-dover-chalk").unwrap();
        assert_eq!(applied.id, "osmund-dover-chalk");
        assert_eq!(adapter.active_cursor_theme().unwrap(), "osmund-dover-chalk");

        let applied_hc = apply_builtin_cursor_theme(&adapter, "OSMUND-HIGH-CONTRAST").unwrap();
        assert_eq!(applied_hc.id, "osmund-high-contrast");
        assert_eq!(adapter.active_cursor_theme().unwrap(), "osmund-high-contrast");
        assert!(applied_hc.to_json().contains("\"high_contrast\":true"));

        assert!(apply_builtin_cursor_theme(&adapter, "nonexistent-cursor").is_err());
        assert_eq!(adapter.active_cursor_theme().unwrap(), "osmund-high-contrast");
    }

    #[test]
    fn secure_boot_posture_readiness_and_json() {
        let ready = SecureBootPosture {
            uefi_secure_boot: true,
            tpm2_active: true,
            enrolled_platform_keys: true,
            measured_boot_ok: true,
        };
        assert!(ready.is_out_of_box_ready());
        let json = ready.to_json();
        assert_eq!(
            json,
            r#"{"uefi_secure_boot":true,"tpm2_active":true,"enrolled_platform_keys":true,"measured_boot_ok":true,"out_of_box_ready":true}"#
        );

        let missing_each = [
            SecureBootPosture { uefi_secure_boot: false, ..ready },
            SecureBootPosture { tpm2_active: false, ..ready },
            SecureBootPosture { enrolled_platform_keys: false, ..ready },
            SecureBootPosture { measured_boot_ok: false, ..ready },
        ];
        for posture in missing_each {
            assert!(!posture.is_out_of_box_ready());
            assert!(posture.to_json().contains("\"out_of_box_ready\":false"));
        }

        let default_posture = SecureBootPosture::default();
        assert!(!default_posture.is_out_of_box_ready());
    }
}
