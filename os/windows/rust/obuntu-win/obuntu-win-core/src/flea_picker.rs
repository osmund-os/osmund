//! Zero-Injection Global Flea File Picker Redirector — Pure Core Logic.
//!
//! Classifies Windows `#32770` Open/Upload dialogs cleanly so `osmund-win-wm`
//! can intercept file-upload dialogs with zero DLL injection and hand them to
//! `osmund-win-files.exe --pick`, while never touching MessageBoxes, Properties,
//! Print, Run, or Credential prompts.

#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const FLEA_PICKER_SCHEMA: &str = "osmund.flea-picker/v1";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FleaPickerConfig {
    pub schema: String,
    pub enabled: bool,
    #[serde(default)]
    pub intercept_save_dialogs: bool,
    #[serde(default = "default_excluded_processes")]
    pub excluded_processes: Vec<String>,
}

fn default_excluded_processes() -> Vec<String> {
    vec![
        "osmund-win-files.exe".into(),
        "flea-gui.exe".into(),
        "osmund-win.exe".into(),
        "osmund-win-shell.exe".into(),
        "osmund-win-wm.exe".into(),
        // Still running, or installed, on a PC that has not finished the rename.
        "obuntu-win-files.exe".into(),
        "obuntu-win.exe".into(),
        "obuntu-win-shell.exe".into(),
        "obuntu-win-wm.exe".into(),
    ]
}

impl Default for FleaPickerConfig {
    fn default() -> Self {
        Self {
            schema: FLEA_PICKER_SCHEMA.into(),
            enabled: true,
            intercept_save_dialogs: false,
            excluded_processes: default_excluded_processes(),
        }
    }
}

impl FleaPickerConfig {
    pub fn is_process_excluded(&self, proc_name: &str) -> bool {
        let lower = proc_name.trim().to_ascii_lowercase();
        if lower.is_empty() {
            return false;
        }
        self.excluded_processes
            .iter()
            .any(|p| p.eq_ignore_ascii_case(&lower))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DialogAction {
    InterceptOpen,
    InterceptSave,
    Ignore,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum FleaPickerResult {
    Picked { paths: Vec<String> },
    Cancelled,
    FallbackToWindows,
}

/// Strictly classifies a Win32 `#32770` dialog so we ONLY intercept real file open/upload
/// (and optionally Save As) dialogs — never MessageBoxes, Properties, Print, or Run dialogs.
pub fn classify_windows_dialog(
    class_name: &str,
    title: &str,
    has_file_edit: bool,
    has_open_button: bool,
    has_shell_view: bool,
    config: &FleaPickerConfig,
) -> DialogAction {
    if !config.enabled {
        return DialogAction::Ignore;
    }
    if class_name != "#32770" {
        return DialogAction::Ignore;
    }
    // Must have real IFileDialog / GetOpenFileName child structure
    if !has_file_edit || !has_open_button || !has_shell_view {
        return DialogAction::Ignore;
    }

    let tl = title.trim().to_ascii_lowercase();
    let is_save = tl.starts_with("save")
        || tl.contains("save as")
        || tl.contains("export")
        || tl.contains("download as");
    if is_save {
        return if config.intercept_save_dialogs {
            DialogAction::InterceptSave
        } else {
            DialogAction::Ignore
        };
    }

    DialogAction::InterceptOpen
}

/// Formats one or more picked file paths for Win32 `IFileOpenDialog` / `comdlg32`
/// filename edit control (`WM_SETTEXT`).
pub fn format_win32_file_dialog_edit_text(paths: &[String]) -> String {
    match paths {
        [] => String::new(),
        [single] => single.trim().to_string(),
        many => many
            .iter()
            .filter_map(|p| {
                let t = p.trim();
                if t.is_empty() {
                    None
                } else {
                    Some(format!("\"{t}\""))
                }
            })
            .collect::<Vec<_>>()
            .join(" "),
    }
}

pub fn flea_picker_config_path(state_root: &Path) -> PathBuf {
    state_root.join("current").join("flea-picker.json")
}

pub fn load_flea_picker_config(state_root: &Path) -> FleaPickerConfig {
    let path = flea_picker_config_path(state_root);
    std::fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save_flea_picker_config(state_root: &Path, cfg: &FleaPickerConfig) -> Result<(), String> {
    let path = flea_picker_config_path(state_root);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string_pretty(cfg).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        e.to_string()
    })
}

pub fn write_picker_result(path: &Path, result: &FleaPickerResult) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string(result).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        e.to_string()
    })
}

pub fn read_picker_result(path: &Path) -> Option<FleaPickerResult> {
    let raw = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&raw).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_open_upload_vs_save_and_ignores_non_file_dialogs() {
        let cfg = FleaPickerConfig::default();
        assert!(cfg.enabled);
        assert!(!cfg.intercept_save_dialogs);

        // Real browser upload / Open dialog -> InterceptOpen
        assert_eq!(
            classify_windows_dialog("#32770", "File Upload", true, true, true, &cfg),
            DialogAction::InterceptOpen
        );
        assert_eq!(
            classify_windows_dialog("#32770", "Open", true, true, true, &cfg),
            DialogAction::InterceptOpen
        );

        // Save As ignored by default unless opted in
        assert_eq!(
            classify_windows_dialog("#32770", "Save As", true, true, true, &cfg),
            DialogAction::Ignore
        );
        let mut save_cfg = cfg.clone();
        save_cfg.intercept_save_dialogs = true;
        assert_eq!(
            classify_windows_dialog("#32770", "Save As", true, true, true, &save_cfg),
            DialogAction::InterceptSave
        );

        // MessageBox / Properties / non-#32770 -> ALWAYS Ignore
        assert_eq!(
            classify_windows_dialog("#32770", "Confirm Delete", false, true, false, &cfg),
            DialogAction::Ignore
        );
        assert_eq!(
            classify_windows_dialog("MozillaWindowClass", "Open", true, true, true, &cfg),
            DialogAction::Ignore
        );

        // Disabled config -> Ignore everything
        let mut off = cfg.clone();
        off.enabled = false;
        assert_eq!(
            classify_windows_dialog("#32770", "File Upload", true, true, true, &off),
            DialogAction::Ignore
        );
    }

    #[test]
    fn formats_single_and_multi_file_paths_and_roundtrips_result_json() {
        assert_eq!(
            format_win32_file_dialog_edit_text(&[r"C:\Users\Jordan\photo.png".into()]),
            r"C:\Users\Jordan\photo.png"
        );
        assert_eq!(
            format_win32_file_dialog_edit_text(&[
                r"C:\Users\Jordan\a.png".into(),
                r"C:\Users\Jordan\b.png".into()
            ]),
            "\"C:\\Users\\Jordan\\a.png\" \"C:\\Users\\Jordan\\b.png\""
        );

        let res = FleaPickerResult::Picked {
            paths: vec![r"C:\Users\Jordan\doc.pdf".into()],
        };
        let s = serde_json::to_string(&res).unwrap();
        assert_eq!(serde_json::from_str::<FleaPickerResult>(&s).unwrap(), res);
        assert!(FleaPickerConfig::default().is_process_excluded("osmund-win-files.exe"));
        assert!(!FleaPickerConfig::default().is_process_excluded("zen.exe"));
    }
}
