#![forbid(unsafe_code)]
//! Unified Flea file-dialog hooks shared across `win-aot` (`.exe`), `mac-aot` (`.app`),
//! `apk-aot` (`.apk`), and `ios-aot` (`.ipa`) on Linux, Windows, and Mobile.
//!
//! Zero `dyn`, zero unsafe, zero third-party crates. Every request and response is
//! validated against path-traversal (`..`), NUL bytes, and optional per-app sandbox roots.

/// File dialog interaction mode routed to OSmund Flea.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FileDialogMode {
    OpenFile,
    OpenMultiple,
    SaveFile,
    SelectDirectory,
}

/// Extension filter presented in the Flea file picker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileFilter {
    pub label: String,
    pub extensions: Vec<String>,
}

impl FileFilter {
    pub fn new(label: impl Into<String>, extensions: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self {
            label: label.into(),
            extensions: extensions.into_iter().map(Into::into).collect(),
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.label.trim().is_empty() {
            return Err("file filter label must not be empty".into());
        }
        if self.label.contains('\0') {
            return Err("file filter label must not contain NUL".into());
        }
        for ext in &self.extensions {
            if ext.is_empty()
                || ext.contains('\0')
                || ext.contains('/')
                || ext.contains('\\')
                || ext.contains("..")
            {
                return Err(format!("invalid file filter extension: {ext:?}"));
            }
        }
        Ok(())
    }
}

/// Validated file-dialog request issued by a guest runtime to the host Flea picker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileDialogRequest {
    pub mode: FileDialogMode,
    pub title: String,
    pub initial_dir: Option<String>,
    pub suggested_name: Option<String>,
    pub filters: Vec<FileFilter>,
    pub allow_hidden: bool,
    /// Optional sandbox root prefix; when set, all returned paths must stay inside this directory.
    pub sandbox_root: Option<String>,
}

impl FileDialogRequest {
    pub fn open_file(title: impl Into<String>) -> Self {
        Self {
            mode: FileDialogMode::OpenFile,
            title: title.into(),
            initial_dir: None,
            suggested_name: None,
            filters: Vec::new(),
            allow_hidden: false,
            sandbox_root: None,
        }
    }

    pub fn save_file(title: impl Into<String>, suggested_name: impl Into<String>) -> Self {
        Self {
            mode: FileDialogMode::SaveFile,
            title: title.into(),
            initial_dir: None,
            suggested_name: Some(suggested_name.into()),
            filters: Vec::new(),
            allow_hidden: false,
            sandbox_root: None,
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.title.trim().is_empty() || self.title.contains('\0') {
            return Err("file dialog title must be non-empty and free of NUL bytes".into());
        }
        if let Some(dir) = &self.initial_dir {
            validate_safe_path(dir, "initial_dir")?;
        }
        if let Some(root) = &self.sandbox_root {
            validate_safe_path(root, "sandbox_root")?;
        }
        if let Some(name) = &self.suggested_name {
            if name.trim().is_empty()
                || name.contains('\0')
                || name.contains('/')
                || name.contains('\\')
                || name.contains("..")
            {
                return Err("suggested_name must be a single safe filename".into());
            }
        }
        for filter in &self.filters {
            filter.validate()?;
        }
        Ok(())
    }
}

/// Result returned by the host Flea file picker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileDialogResponse {
    pub cancelled: bool,
    pub selected_paths: Vec<String>,
}

impl FileDialogResponse {
    pub fn cancelled() -> Self {
        Self {
            cancelled: true,
            selected_paths: Vec::new(),
        }
    }

    pub fn selected(paths: Vec<String>) -> Self {
        Self {
            cancelled: false,
            selected_paths: paths,
        }
    }

    /// Verifies that the host response respects the dialog mode and sandbox boundary.
    pub fn validate_against(&self, request: &FileDialogRequest) -> Result<(), String> {
        if self.cancelled {
            return Ok(());
        }
        if self.selected_paths.is_empty() {
            return Err("non-cancelled file dialog response must contain at least one path".into());
        }
        if request.mode != FileDialogMode::OpenMultiple && self.selected_paths.len() > 1 {
            return Err("single-selection file dialog returned multiple paths".into());
        }
        for path in &self.selected_paths {
            validate_safe_path(path, "selected_path")?;
            if let Some(root) = &request.sandbox_root {
                let norm_root = root.trim_end_matches(['/', '\\']);
                let within = path == norm_root
                    || path
                        .strip_prefix(norm_root)
                        .is_some_and(|rest| rest.starts_with('/') || rest.starts_with('\\'));
                if !within {
                    return Err(format!(
                        "selected path '{path}' escapes sandbox_root '{norm_root}'"
                    ));
                }
            }
        }
        Ok(())
    }
}

/// Zero-`dyn` host Flea file-dialog bridge implemented per OS (Linux, Windows, Mobile).
pub trait FleaDialogBackend {
    fn backend_name(&self) -> &'static str;
    fn run_file_dialog(&self, request: &FileDialogRequest) -> Result<FileDialogResponse, String>;
}

/// Validates `request`, invokes the host Flea dialog via static dispatch, and validates the response.
#[inline]
pub fn request_validated_file_dialog<F: FleaDialogBackend>(
    backend: &F,
    request: &FileDialogRequest,
) -> Result<FileDialogResponse, String> {
    request.validate()?;
    let response = backend.run_file_dialog(request)?;
    response.validate_against(request)?;
    Ok(response)
}

fn validate_safe_path(path: &str, field: &str) -> Result<(), String> {
    if path.trim().is_empty() || path.contains('\0') {
        return Err(format!("{field} must be non-empty and free of NUL bytes"));
    }
    for segment in path.split(['/', '\\']) {
        if segment == ".." {
            return Err(format!("{field} must not contain parent-directory traversal ('..')"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct MockFlea {
        response: FileDialogResponse,
    }

    impl FleaDialogBackend for MockFlea {
        fn backend_name(&self) -> &'static str {
            "osmund-flea-mock"
        }

        fn run_file_dialog(&self, _request: &FileDialogRequest) -> Result<FileDialogResponse, String> {
            Ok(self.response.clone())
        }
    }

    #[test]
    fn flea_dialog_validates_request_and_sandbox_root() {
        let mut req = FileDialogRequest::open_file("Open Document");
        req.sandbox_root = Some("/home/user/Sandbox".into());
        req.filters.push(FileFilter::new("Documents", ["pdf", "txt"]));

        let ok_backend = MockFlea {
            response: FileDialogResponse::selected(vec!["/home/user/Sandbox/notes.pdf".into()]),
        };
        let resp = request_validated_file_dialog(&ok_backend, &req).unwrap();
        assert!(!resp.cancelled);
        assert_eq!(resp.selected_paths, vec!["/home/user/Sandbox/notes.pdf"]);

        let escape_backend = MockFlea {
            response: FileDialogResponse::selected(vec!["/etc/passwd".into()]),
        };
        assert!(request_validated_file_dialog(&escape_backend, &req).is_err());

        let traversal_backend = MockFlea {
            response: FileDialogResponse::selected(vec!["/home/user/Sandbox/../secret".into()]),
        };
        assert!(request_validated_file_dialog(&traversal_backend, &req).is_err());
    }

    #[test]
    fn flea_dialog_rejects_bad_suggested_name_and_multi_select_mismatch() {
        let bad_save = FileDialogRequest::save_file("Save", "../evil.txt");
        assert!(bad_save.validate().is_err());

        let single_req = FileDialogRequest::open_file("Pick one");
        let multi_backend = MockFlea {
            response: FileDialogResponse::selected(vec!["/a".into(), "/b".into()]),
        };
        assert!(request_validated_file_dialog(&multi_backend, &single_req).is_err());

        let cancelled_backend = MockFlea {
            response: FileDialogResponse::cancelled(),
        };
        let cancelled = request_validated_file_dialog(&cancelled_backend, &single_req).unwrap();
        assert!(cancelled.cancelled);
    }
}
