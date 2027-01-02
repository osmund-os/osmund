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
        // Settings live in `~/.config/osmund` on every OS: the shared QML and the Windows apps both
        // read them there, so `%APPDATA%` would point at a folder nothing uses.
        let base_config = match xdg_config_home.filter(|s| !s.trim().is_empty()) {
            Some(v) => PathBuf::from(v),
            None => PathBuf::from(home).join(".config"),
        };
        let config_dir = base_config.join("osmund");
        let legacy_config_dir = base_config.join("obuntu");
        match os {
            OsKind::Windows => {
                let base_local = match xdg_runtime_dir.filter(|s| !s.trim().is_empty()) {
                    Some(v) => PathBuf::from(v),
                    None => PathBuf::from(home).join("AppData").join("Local"),
                };
                Self {
                    os,
                    config_dir,
                    legacy_config_dir,
                    runtime_dir: base_local.join("OSmund").join("run"),
                    legacy_runtime_dir: base_local.join("Obuntu").join("run"),
                    state_dir: base_local.join("OSmund").join("state"),
                }
            }
            OsKind::Linux | OsKind::Headless => {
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
                    config_dir,
                    legacy_config_dir,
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

    /// Canonical system-wide persistent state directory (`/var/lib/osmund` on Linux/Headless).
    pub fn system_state_dir(&self) -> PathBuf {
        match self.os {
            OsKind::Windows => self.state_dir.clone(),
            OsKind::Linux | OsKind::Headless => PathBuf::from("/var/lib/osmund"),
        }
    }

    /// Live runtime mobile state JSON (`/run/osmund/mobile-state.json` on Linux/Headless).
    pub fn mobile_state_json(&self) -> PathBuf {
        self.system_run_dir().join("mobile-state.json")
    }

    /// Live runtime copy of display safe-area configuration (`/run/osmund/display-safe-areas.json`).
    pub fn display_safe_areas_run_json(&self) -> PathBuf {
        self.system_run_dir().join("display-safe-areas.json")
    }

    /// System-wide fingerprint state directory (`/var/lib/osmund/fingerprint` on Linux/Headless).
    pub fn fingerprint_state_dir(&self) -> PathBuf {
        self.system_state_dir().join("fingerprint")
    }

    /// System-wide fingerprint owner UID file (`/var/lib/osmund/fingerprint/owner`).
    pub fn fingerprint_owner_file(&self) -> PathBuf {
        self.fingerprint_state_dir().join("owner")
    }

    /// System-wide extracted fingerprint vendor files directory (`/var/lib/osmund/fingerprint-files`).
    pub fn fingerprint_files_dir(&self) -> PathBuf {
        self.system_state_dir().join("fingerprint-files")
    }

    /// System-wide fingerprint runtime directory (`/run/osmund-fingerprint` on Linux/Headless).
    pub fn fingerprint_run_dir(&self) -> PathBuf {
        match self.os {
            OsKind::Windows => self.runtime_dir.join("fingerprint"),
            OsKind::Linux | OsKind::Headless => PathBuf::from("/run/osmund-fingerprint"),
        }
    }

    /// System-wide fingerprint bridge socket (`/run/osmund-fingerprint/bridge/socket`).
    pub fn fingerprint_bridge_socket(&self) -> PathBuf {
        self.fingerprint_run_dir().join("bridge").join("socket")
    }

    /// System-wide fingerprint reader IPC socket (`/run/osmund-finger.sock` on Linux/Headless).
    pub fn fingerprint_socket(&self) -> PathBuf {
        match self.os {
            OsKind::Windows => self.runtime_dir.join("osmund-finger.sock"),
            OsKind::Linux | OsKind::Headless => PathBuf::from("/run/osmund-finger.sock"),
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mobile_and_fingerprint_paths_resolve_deterministically() {
        let linux = OsPaths::resolve(OsKind::Linux, "/home/alice", None, None, None);
        assert_eq!(linux.system_state_dir(), PathBuf::from("/var/lib/osmund"));
        assert_eq!(
            linux.mobile_state_json(),
            PathBuf::from("/run/osmund/mobile-state.json")
        );
        assert_eq!(
            linux.display_safe_areas_run_json(),
            PathBuf::from("/run/osmund/display-safe-areas.json")
        );
        assert_eq!(
            linux.fingerprint_state_dir(),
            PathBuf::from("/var/lib/osmund/fingerprint")
        );
        assert_eq!(
            linux.fingerprint_owner_file(),
            PathBuf::from("/var/lib/osmund/fingerprint/owner")
        );
        assert_eq!(
            linux.fingerprint_files_dir(),
            PathBuf::from("/var/lib/osmund/fingerprint-files")
        );
        assert_eq!(
            linux.fingerprint_run_dir(),
            PathBuf::from("/run/osmund-fingerprint")
        );
        assert_eq!(
            linux.fingerprint_bridge_socket(),
            PathBuf::from("/run/osmund-fingerprint/bridge/socket")
        );
        assert_eq!(
            linux.fingerprint_socket(),
            PathBuf::from("/run/osmund-finger.sock")
        );

        let windows = OsPaths::resolve(OsKind::Windows, r"C:\Users\alice", None, None, None);
        assert!(windows
            .fingerprint_socket()
            .to_string_lossy()
            .ends_with("osmund-finger.sock"));
        assert!(windows
            .fingerprint_owner_file()
            .to_string_lossy()
            .ends_with("owner"));
    }
}
