#![forbid(unsafe_code)]
//! Canonical cross-OS configuration, runtime, HUD, theme, and audit path resolution
//! with transitional `obuntu` fallback and strict path-traversal rejection.

use crate::OsKind;
use std::path::PathBuf;

/// Canonical cross-OS directory and file locations for OSmund (plus legacy `obuntu` fallback).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OsPaths {
    pub os: OsKind,
    pub config_dir: PathBuf,
    pub legacy_config_dir: PathBuf,
    pub runtime_dir: PathBuf,
    pub legacy_runtime_dir: PathBuf,
    pub state_dir: PathBuf,
}

impl OsPaths {
    /// Resolves canonical OSmund paths deterministically from explicit environment inputs
    /// (pure function — zero ambient global state, safe for sandboxed & cross-OS tests).
    pub fn resolve(
        os: OsKind,
        home: &str,
        xdg_config_home: Option<&str>,
        xdg_runtime_dir: Option<&str>,
        xdg_state_home: Option<&str>,
    ) -> Self {
        match os {
            OsKind::Windows => {
                let base_config = match xdg_config_home.filter(|s| !s.trim().is_empty()) {
                    Some(v) => PathBuf::from(v),
                    None => PathBuf::from(home).join("AppData").join("Roaming"),
                };
                let base_local = match xdg_runtime_dir.filter(|s| !s.trim().is_empty()) {
                    Some(v) => PathBuf::from(v),
                    None => PathBuf::from(home).join("AppData").join("Local"),
                };
                Self {
                    os,
                    config_dir: base_config.join("OSmund"),
                    legacy_config_dir: base_config.join("Obuntu"),
                    runtime_dir: base_local.join("OSmund").join("run"),
                    legacy_runtime_dir: base_local.join("Obuntu").join("run"),
                    state_dir: base_local.join("OSmund").join("state"),
                }
            }
            OsKind::Linux | OsKind::Headless => {
                let base_config = match xdg_config_home.filter(|s| !s.trim().is_empty()) {
                    Some(v) => PathBuf::from(v),
                    None => PathBuf::from(home).join(".config"),
                };
                let base_state = match xdg_state_home.filter(|s| !s.trim().is_empty()) {
                    Some(v) => PathBuf::from(v),
                    None => PathBuf::from(home).join(".local").join("state"),
                };
                let base_runtime = match xdg_runtime_dir.filter(|s| !s.trim().is_empty()) {
                    Some(v) => PathBuf::from(v),
                    None => base_state.clone(),
                };
                Self {
                    os,
                    config_dir: base_config.join("osmund"),
                    legacy_config_dir: base_config.join("obuntu"),
                    runtime_dir: base_runtime.join("osmund"),
                    legacy_runtime_dir: base_runtime.join("obuntu"),
                    state_dir: base_state.join("osmund"),
                }
            }
        }
    }

    pub fn shell_theme_json(&self) -> PathBuf {
        self.config_dir.join("current").join("shell.json")
    }

    pub fn legacy_shell_theme_json(&self) -> PathBuf {
        self.legacy_config_dir.join("current").join("shell.json")
    }

    pub fn layout_json(&self) -> PathBuf {
        self.config_dir.join("current").join("layout.json")
    }

    pub fn legacy_layout_json(&self) -> PathBuf {
        self.legacy_config_dir.join("current").join("layout.json")
    }

    pub fn addon_layouts_dir(&self) -> PathBuf {
        self.config_dir.join("layouts")
    }

    pub fn display_safe_areas_json(&self) -> PathBuf {
        self.config_dir.join("display-safe-areas.json")
    }

    pub fn legacy_display_safe_areas_json(&self) -> PathBuf {
        self.legacy_config_dir.join("display-safe-areas.json")
    }

    pub fn morphglass_json(&self) -> PathBuf {
        self.config_dir.join("morphglass.json")
    }

    pub fn legacy_morphglass_json(&self) -> PathBuf {
        self.legacy_config_dir.join("morphglass.json")
    }

    pub fn appearance_json(&self) -> PathBuf {
        self.config_dir.join("appearance.json")
    }

    pub fn computer_hud_json(&self) -> PathBuf {
        self.runtime_dir.join("computer").join("hud.json")
    }

    pub fn legacy_computer_hud_json(&self) -> PathBuf {
        self.legacy_runtime_dir.join("computer").join("hud.json")
    }

    pub fn ce_plus_report_json(&self) -> PathBuf {
        self.state_dir.join("audit").join("ce-plus-v3.3.1.json")
    }

    /// Canonical system shared-asset root (`/usr/share/osmund` on Linux/Headless,
    /// `C:\Program Files\OSmund` on Windows).
    pub fn system_share_dir(&self) -> PathBuf {
        match self.os {
            OsKind::Windows => PathBuf::from(r"C:\Program Files\OSmund"),
            OsKind::Linux | OsKind::Headless => PathBuf::from("/usr/share/osmund"),
        }
    }

    /// Transitional legacy shared-asset fallback root (`/usr/share/obuntu` on Linux/Headless).
    pub fn legacy_system_share_dir(&self) -> PathBuf {
        match self.os {
            OsKind::Windows => PathBuf::from(r"C:\Program Files\Obuntu"),
            OsKind::Linux | OsKind::Headless => PathBuf::from("/usr/share/obuntu"),
        }
    }

    /// Canonical system-wide ephemeral telemetry directory (`/run/osmund` on Linux/Headless).
    pub fn system_run_dir(&self) -> PathBuf {
        match self.os {
            OsKind::Windows => self.runtime_dir.clone(),
            OsKind::Linux | OsKind::Headless => PathBuf::from("/run/osmund"),
        }
    }

    /// Transitional legacy system-wide telemetry directory (`/run/obuntu` on Linux/Headless).
    pub fn legacy_system_run_dir(&self) -> PathBuf {
        match self.os {
            OsKind::Windows => self.legacy_runtime_dir.clone(),
            OsKind::Linux | OsKind::Headless => PathBuf::from("/run/obuntu"),
        }
    }

    pub fn diagnostics_json(&self) -> PathBuf {
        self.system_run_dir().join("diagnostics.json")
    }

    pub fn monitor_json(&self) -> PathBuf {
        self.system_run_dir().join("monitor.json")
    }

    pub fn trivy_json(&self) -> PathBuf {
        self.system_run_dir().join("trivy.json")
    }
}

/// Validates that `segment` is a safe single path component (non-empty, ASCII alnum/`-`/`_`/`.`,
/// never `.` / `..`, never contains path separators or NUL bytes).
#[inline]
pub fn is_safe_path_segment(segment: &str) -> bool {
    !segment.is_empty()
        && segment.len() <= 128
        && segment != "."
        && segment != ".."
        && !segment.contains("..")
        && segment
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}
