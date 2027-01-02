#![forbid(unsafe_code)]
//! Per-app sandboxed Android storage jail (`files/`, `cache/`, `shared_prefs/`) and
//! OSmund Flea file-picker bridge (`FleaDialogBackend`).
//!
//! Zero `dyn`, zero unsafe, zero C shims, zero third-party crates.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use osmund_abi_core::{
    FileDialogMode, FileDialogRequest, FileDialogResponse, FleaDialogBackend,
};

/// Sandboxed per-APK storage directory (`/data/data/<package_name>/` equivalent)
/// portable across Linux, Windows, and Mobile.
#[derive(Debug, Clone)]
pub struct AppStorageJail {
    package_name: String,
    root: PathBuf,
}

impl AppStorageJail {
    pub fn open(base_dir: &Path, package_name: impl Into<String>) -> Result<Self, String> {
        let package_name = package_name.into();
        if package_name.trim().is_empty()
            || package_name.contains('/')
            || package_name.contains('\\')
            || package_name.contains("..")
            || package_name.contains('\0')
        {
            return Err(format!("invalid Android package_name for storage jail: {package_name:?}"));
        }
        let root = base_dir.join(&package_name);
        fs::create_dir_all(root.join("files"))
            .map_err(|e| format!("failed to create files dir: {e}"))?;
        fs::create_dir_all(root.join("cache"))
            .map_err(|e| format!("failed to create cache dir: {e}"))?;
        fs::create_dir_all(root.join("shared_prefs"))
            .map_err(|e| format!("failed to create shared_prefs dir: {e}"))?;
        Ok(Self { package_name, root })
    }

    pub fn package_name(&self) -> &str {
        &self.package_name
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn root_string(&self) -> String {
        self.root.to_string_lossy().into_owned()
    }

    /// Resolves a relative path inside `files/` while rejecting traversal or absolute paths.
    pub fn resolve_file(&self, rel: &str) -> Result<PathBuf, String> {
        validate_relative_path(rel)?;
        Ok(self.root.join("files").join(rel))
    }

    pub fn write_file(&self, rel: &str, bytes: &[u8]) -> Result<PathBuf, String> {
        let target = self.resolve_file(rel)?;
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("failed to create parent dirs: {e}"))?;
        }
        fs::write(&target, bytes).map_err(|e| format!("failed to write '{rel}': {e}"))?;
        Ok(target)
    }

    pub fn read_file(&self, rel: &str) -> Result<Vec<u8>, String> {
        let target = self.resolve_file(rel)?;
        fs::read(&target).map_err(|e| format!("failed to read '{rel}': {e}"))
    }

    /// Persists Android `SharedPreferences` key-value pairs inside `shared_prefs/<name>.prefs`.
    pub fn save_shared_prefs(
        &self,
        prefs_name: &str,
        values: &BTreeMap<String, String>,
    ) -> Result<(), String> {
        validate_relative_path(prefs_name)?;
        let path = self.root.join("shared_prefs").join(format!("{prefs_name}.prefs"));
        let mut out = String::new();
        for (k, v) in values {
            let safe_k = k.replace(['\n', '='], "_");
            let safe_v = v.replace('\n', "\\n");
            out.push_str(&format!("{safe_k}={safe_v}\n"));
        }
        fs::write(&path, out.as_bytes())
            .map_err(|e| format!("failed to save shared_prefs '{prefs_name}': {e}"))
    }

    pub fn load_shared_prefs(&self, prefs_name: &str) -> Result<BTreeMap<String, String>, String> {
        validate_relative_path(prefs_name)?;
        let path = self.root.join("shared_prefs").join(format!("{prefs_name}.prefs"));
        if !path.is_file() {
            return Ok(BTreeMap::new());
        }
        let text = fs::read_to_string(&path)
            .map_err(|e| format!("failed to load shared_prefs '{prefs_name}': {e}"))?;
        let mut map = BTreeMap::new();
        for line in text.lines() {
            if let Some((k, v)) = line.split_once('=') {
                map.insert(k.to_string(), v.replace("\\n", "\n"));
            }
        }
        Ok(map)
    }
}

fn validate_relative_path(rel: &str) -> Result<(), String> {
    if rel.trim().is_empty()
        || rel.starts_with('/')
        || rel.starts_with('\\')
        || rel.contains('\0')
        || rel.contains(':')
    {
        return Err(format!("unsafe relative storage path: {rel:?}"));
    }
    for seg in rel.split(['/', '\\']) {
        if seg == ".." || seg.is_empty() {
            return Err(format!("path traversal rejected in storage path: {rel:?}"));
        }
    }
    Ok(())
}

/// Host Flea file-picker bridge: routes Android document intents (`ACTION_OPEN_DOCUMENT`,
/// `ACTION_CREATE_DOCUMENT`) to `osmund-flea` when running interactively, or returns a
/// deterministic sandbox-validated response in scripted/headless mode.
#[derive(Debug, Clone)]
pub struct FleaHostPicker {
    scripted_response: Option<FileDialogResponse>,
    flea_binary: String,
}

impl Default for FleaHostPicker {
    fn default() -> Self {
        Self::new()
    }
}

impl FleaHostPicker {
    pub fn new() -> Self {
        Self {
            scripted_response: None,
            flea_binary: "flea".into(),
        }
    }

    pub fn scripted(response: FileDialogResponse) -> Self {
        Self {
            scripted_response: Some(response),
            flea_binary: "flea".into(),
        }
    }

    pub fn set_scripted_response(&mut self, response: Option<FileDialogResponse>) {
        self.scripted_response = response;
    }
}

impl FleaDialogBackend for FleaHostPicker {
    fn backend_name(&self) -> &'static str {
        "osmund-apk-flea-picker"
    }

    fn run_file_dialog(&self, request: &FileDialogRequest) -> Result<FileDialogResponse, String> {
        if let Some(resp) = &self.scripted_response {
            return Ok(resp.clone());
        }
        let mode_arg = match request.mode {
            FileDialogMode::OpenFile => "open",
            FileDialogMode::OpenMultiple => "open-multiple",
            FileDialogMode::SaveFile => "save",
            FileDialogMode::SelectDirectory => "directory",
        };
        let mut cmd = Command::new(&self.flea_binary);
        cmd.arg("--pick").arg(mode_arg).arg("--title").arg(&request.title);
        if let Some(dir) = &request.initial_dir {
            cmd.arg("--dir").arg(dir);
        }
        if let Some(name) = &request.suggested_name {
            cmd.arg("--name").arg(name);
        }
        let output = cmd.output().map_err(|e| {
            format!(
                "failed to launch OSmund Flea picker '{}': {e}",
                self.flea_binary
            )
        })?;
        if !output.status.success() {
            return Ok(FileDialogResponse::cancelled());
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        let paths: Vec<String> = stdout
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(str::to_string)
            .collect();
        if paths.is_empty() {
            Ok(FileDialogResponse::cancelled())
        } else {
            Ok(FileDialogResponse::selected(paths))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn storage_jail_persists_files_shared_prefs_and_blocks_traversal() {
        let base = std::env::temp_dir().join(format!("osmund-apk-jail-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let jail = AppStorageJail::open(&base, "uk.osmund.notes").unwrap();
        jail.write_file("drafts/note1.txt", b"hello osmund").unwrap();
        assert_eq!(jail.read_file("drafts/note1.txt").unwrap(), b"hello osmund");
        assert!(jail.write_file("../escape.txt", b"nope").is_err());
        assert!(jail.read_file("/etc/passwd").is_err());

        let mut prefs = BTreeMap::new();
        prefs.insert("theme".into(), "admiralty-dark".into());
        prefs.insert("font_scale".into(), "1.25".into());
        jail.save_shared_prefs("settings", &prefs).unwrap();
        assert_eq!(jail.load_shared_prefs("settings").unwrap(), prefs);

        let _ = fs::remove_dir_all(&base);
    }
}
