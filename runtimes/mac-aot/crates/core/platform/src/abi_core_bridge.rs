//! Zero-`dyn` bridge between `obuntu-platform` and `osmund-abi-core` (`runtimes/abi-core`).
//!
//! Wires OSmund's shared cross-runtime contracts (`FleaDialogBackend`, `SandboxBackend`,
//! `SandboxProfile`, `AppPackageKind`, `SurfaceMaterial`, `WindowSurfaceOptions`, `TouchEvent`)
//! directly onto `mac-aot`'s concrete static native OS backends with zero runtime overhead.

use crate::desktop::FileDialogDesc;
use osmund_abi_core::{
    AppPackageKind, FileDialogMode, FileDialogRequest, FileDialogResponse, FileFilter,
    FleaDialogBackend, SandboxBackend, SandboxProfile, SurfaceMaterial, WindowChromeStyle,
    WindowSurfaceOptions,
};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

/// Converts `obuntu-platform`'s `FileDialogDesc` into a validated `osmund-abi-core` Flea request.
pub fn to_flea_request(desc: &FileDialogDesc) -> FileDialogRequest {
    let mode = if desc.save {
        FileDialogMode::SaveFile
    } else if desc.directories {
        FileDialogMode::SelectDirectory
    } else if desc.multiple {
        FileDialogMode::OpenMultiple
    } else {
        FileDialogMode::OpenFile
    };
    let title = if desc.title.trim().is_empty() {
        if desc.save {
            "Save File".to_owned()
        } else if desc.directories {
            "Select Folder".to_owned()
        } else {
            "Open File".to_owned()
        }
    } else {
        desc.title.clone()
    };
    let filters = desc
        .filters
        .iter()
        .filter(|(label, exts)| !label.trim().is_empty() && !exts.is_empty())
        .map(|(label, exts)| {
            FileFilter::new(
                label.clone(),
                exts.iter()
                    .map(|e| e.trim_start_matches("*.").trim_start_matches('.').to_owned())
                    .filter(|e| !e.is_empty()),
            )
        })
        .collect();
    FileDialogRequest {
        mode,
        title,
        initial_dir: desc
            .initial_dir
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned()),
        suggested_name: None,
        filters,
        allow_hidden: false,
        sandbox_root: None,
    }
}

/// Converts a validated `FileDialogRequest` back into `FileDialogDesc` for native OS pickers.
pub fn from_flea_request(req: &FileDialogRequest) -> FileDialogDesc {
    FileDialogDesc {
        title: req.title.clone(),
        save: req.mode == FileDialogMode::SaveFile,
        multiple: req.mode == FileDialogMode::OpenMultiple,
        directories: req.mode == FileDialogMode::SelectDirectory,
        initial_dir: req.initial_dir.as_ref().map(std::path::PathBuf::from),
        filters: req
            .filters
            .iter()
            .map(|f| (f.label.clone(), f.extensions.clone()))
            .collect(),
    }
}

/// Converts a native filesystem path (POSIX `/home/...` or Windows `C:\...`) into an RFC 8089 `file://` URI.
pub fn path_to_file_uri(path: &str) -> String {
    if path.starts_with("file://") {
        return path.to_owned();
    }
    let normalized = path.replace('\\', "/");
    let mut out = String::with_capacity(normalized.len() + 12);
    out.push_str("file://");
    if !normalized.starts_with('/') {
        out.push('/');
    }
    for b in normalized.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' | b':' => {
                out.push(b as char);
            }
            _ => {
                use std::fmt::Write;
                let _ = write!(&mut out, "%{b:02X}");
            }
        }
    }
    out
}

/// Maps macOS/iOS vibrancy material settings onto OSmund's Liquid Glass `SurfaceMaterial`.
#[inline(always)]
pub const fn surface_material_for_vibrancy(dark: bool, radius_px: u16) -> SurfaceMaterial {
    let clamped = if radius_px > 48 { 48 } else { radius_px };
    SurfaceMaterial::LiquidGlass {
        radius_px: clamped,
        dark,
    }
}

/// Builds a validated `WindowSurfaceOptions` for a native macOS/iOS window backed by `mac-aot`.
#[inline(always)]
pub const fn window_surface_options(
    width: u32,
    height: u32,
    hidpi_scale_milli: u32,
    dark_glass: Option<bool>,
    borderless: bool,
) -> WindowSurfaceOptions {
    let material = match dark_glass {
        Some(dark) => surface_material_for_vibrancy(dark, 14),
        None => SurfaceMaterial::Solid,
    };
    let chrome = if borderless {
        WindowChromeStyle::Borderless
    } else {
        WindowChromeStyle::UnifiedTitlebar
    };
    WindowSurfaceOptions {
        spec: osmund_abi_core::SurfaceSpec {
            width,
            height,
            hidpi_scale_milli,
        },
        material,
        chrome,
    }
}

/// Invokes the OSmund Flea file picker binary if available (`OSMUND_FLEA_BIN` or `flea` on `PATH`)
/// when a display session is active; returns `Ok(None)` when Flea is unavailable so callers can
/// fall back to XDG FileChooser portal or headless cancellation.
#[cfg(target_os = "linux")]
pub fn try_invoke_flea_picker(request: &FileDialogRequest) -> Result<Option<FileDialogResponse>, String> {
    let explicit_bin = std::env::var_os("OSMUND_FLEA_BIN");
    let has_display =
        std::env::var_os("WAYLAND_DISPLAY").is_some() || std::env::var_os("DISPLAY").is_some();
    if explicit_bin.is_none() && !has_display {
        return Ok(None);
    }
    let bin = explicit_bin.unwrap_or_else(|| std::ffi::OsString::from("flea"));
    let mode_arg = match request.mode {
        FileDialogMode::OpenFile => "open",
        FileDialogMode::OpenMultiple => "open-multiple",
        FileDialogMode::SaveFile => "save",
        FileDialogMode::SelectDirectory => "directory",
    };
    let mut cmd = std::process::Command::new(&bin);
    cmd.arg("--picker")
        .arg(mode_arg)
        .arg("--title")
        .arg(&request.title);
    if let Some(dir) = &request.initial_dir {
        cmd.arg("--dir").arg(dir);
    }
    if let Some(name) = &request.suggested_name {
        cmd.arg("--suggested").arg(name);
    }
    if request.allow_hidden {
        cmd.arg("--hidden");
    }
    match cmd.output() {
        Ok(out) => {
            if !out.status.success() {
                return Ok(Some(FileDialogResponse::cancelled()));
            }
            let stdout = String::from_utf8_lossy(&out.stdout);
            let paths: Vec<String> = stdout
                .lines()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
                .collect();
            if paths.is_empty() {
                Ok(Some(FileDialogResponse::cancelled()))
            } else {
                Ok(Some(FileDialogResponse::selected(paths)))
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("flea picker invocation failed: {e}")),
    }
}

#[cfg(target_os = "linux")]
impl FleaDialogBackend for crate::linux::desktop::LinuxDesktop {
    fn backend_name(&self) -> &'static str {
        "osmund-flea-linux"
    }

    fn run_file_dialog(&self, request: &FileDialogRequest) -> Result<FileDialogResponse, String> {
        if let Some(resp) = try_invoke_flea_picker(request)? {
            return Ok(resp);
        }
        Ok(FileDialogResponse::cancelled())
    }
}

#[cfg(target_os = "windows")]
impl FleaDialogBackend for crate::windows::desktop::WindowsDesktop {
    fn backend_name(&self) -> &'static str {
        "osmund-flea-win32"
    }

    fn run_file_dialog(&self, request: &FileDialogRequest) -> Result<FileDialogResponse, String> {
        let desc = from_flea_request(request);
        let paths = crate::desktop::HostDesktop::open_file_dialog(self, &desc)?;
        if paths.is_empty() {
            Ok(FileDialogResponse::cancelled())
        } else {
            Ok(FileDialogResponse::selected(
                paths
                    .into_iter()
                    .map(|p| p.to_string_lossy().into_owned())
                    .collect(),
            ))
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
impl FleaDialogBackend for crate::registry::StaticDesktop {
    #[inline(always)]
    fn backend_name(&self) -> &'static str {
        FleaDialogBackend::backend_name(&self.0)
    }

    #[inline(always)]
    fn run_file_dialog(&self, request: &FileDialogRequest) -> Result<FileDialogResponse, String> {
        FleaDialogBackend::run_file_dialog(&self.0, request)
    }
}

/// Concrete zero-`dyn` CE+ sandbox tracker implementing `osmund_abi_core::SandboxBackend`
/// for `mac-aot` (`.app`) and shared `ios-aot` (`.ipa`) guest instances.
pub struct MacAotSandbox {
    next_id: AtomicU64,
    active: Mutex<HashMap<u64, SandboxProfile>>,
}

impl MacAotSandbox {
    pub fn new() -> Self {
        Self {
            next_id: AtomicU64::new(1),
            active: Mutex::new(HashMap::new()),
        }
    }

    /// Creates a strict CE+-compliant `SandboxProfile` for a macOS `.app` or iOS `.ipa`.
    pub fn strict_profile(app_id: &str, is_ios: bool, storage_root: &str) -> SandboxProfile {
        let kind = if is_ios {
            AppPackageKind::IosIpa
        } else {
            AppPackageKind::MacOsApp
        };
        SandboxProfile::strict_for_package(app_id, kind, storage_root)
    }

    /// Returns the number of currently active sandboxed guest instances.
    pub fn active_count(&self) -> usize {
        self.active.lock().unwrap_or_else(|e| e.into_inner()).len()
    }
}

impl Default for MacAotSandbox {
    fn default() -> Self {
        Self::new()
    }
}

impl SandboxBackend for MacAotSandbox {
    fn backend_name(&self) -> &'static str {
        #[cfg(target_os = "windows")]
        {
            "osmund-mac-aot-sandbox-win32"
        }
        #[cfg(not(target_os = "windows"))]
        {
            "osmund-mac-aot-sandbox-linux"
        }
    }

    fn apply_profile(&self, profile: &SandboxProfile) -> Result<u64, String> {
        profile.validate()?;
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        self.active
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id, profile.clone());
        Ok(id)
    }

    fn release_sandbox(&self, sandbox_id: u64) -> Result<(), String> {
        let removed = self
            .active
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&sandbox_id);
        if removed.is_some() {
            Ok(())
        } else {
            Err(format!("unknown sandbox id {sandbox_id}"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use osmund_abi_core::request_validated_file_dialog;

    #[test]
    fn flea_desc_conversion_covers_all_four_modes() {
        let open_desc = FileDialogDesc {
            title: "Choose Image".into(),
            save: false,
            multiple: false,
            directories: false,
            initial_dir: Some(std::path::PathBuf::from("/tmp")),
            filters: vec![("Images".into(), vec!["*.png".into(), ".jpg".into()])],
        };
        let req = to_flea_request(&open_desc);
        assert_eq!(req.mode, FileDialogMode::OpenFile);
        assert_eq!(req.filters[0].extensions, vec!["png", "jpg"]);
        assert!(req.validate().is_ok());

        let multi = FileDialogDesc { multiple: true, ..open_desc.clone() };
        assert_eq!(to_flea_request(&multi).mode, FileDialogMode::OpenMultiple);

        let dir = FileDialogDesc { directories: true, ..open_desc.clone() };
        assert_eq!(to_flea_request(&dir).mode, FileDialogMode::SelectDirectory);

        let save = FileDialogDesc { save: true, title: String::new(), ..open_desc };
        let save_req = to_flea_request(&save);
        assert_eq!(save_req.mode, FileDialogMode::SaveFile);
        assert_eq!(save_req.title, "Save File");
        assert!(save_req.validate().is_ok());
    }

    #[test]
    fn path_to_file_uri_handles_posix_and_windows_paths() {
        assert_eq!(
            path_to_file_uri("/home/user/My App.pdf"),
            "file:///home/user/My%20App.pdf"
        );
        assert_eq!(
            path_to_file_uri(r"C:\Users\Jordan\Doc 1.txt"),
            "file:///C:/Users/Jordan/Doc%201.txt"
        );
        assert_eq!(
            path_to_file_uri("file:///already/encoded"),
            "file:///already/encoded"
        );
    }

    #[test]
    fn sandbox_enforces_ce_plus_and_tracks_lifecycle() {
        let sb = MacAotSandbox::new();
        let mac_prof = MacAotSandbox::strict_profile("uk.osmund.Notes", false, "/tmp/osmund-notes");
        assert_eq!(mac_prof.package_kind, AppPackageKind::MacOsApp);
        assert!(mac_prof.policy.is_ce_plus_compliant());

        let ios_prof = MacAotSandbox::strict_profile("uk.osmund.MobileDemo", true, "/tmp/osmund-ios");
        assert_eq!(ios_prof.package_kind, AppPackageKind::IosIpa);

        let id1 = sb.apply_profile(&mac_prof).unwrap();
        let id2 = sb.apply_profile(&ios_prof).unwrap();
        assert_eq!(sb.active_count(), 2);
        sb.release_sandbox(id1).unwrap();
        sb.release_sandbox(id2).unwrap();
        assert_eq!(sb.active_count(), 0);
        assert!(sb.release_sandbox(id1).is_err());

        // Reject path-traversal storage_root and non-W^X policy
        let bad = MacAotSandbox::strict_profile("uk.osmund.Evil", false, "/tmp/../etc");
        assert!(sb.apply_profile(&bad).is_err());
    }

    #[test]
    fn vibrancy_maps_to_valid_liquid_glass_window_options() {
        let opts = window_surface_options(1280, 800, 2000, Some(true), false);
        assert!(opts.is_valid());
        assert!(opts.material.backdrop_blur().is_some());
        let solid = window_surface_options(390, 844, 3000, None, true);
        assert!(solid.is_valid());
        assert!(solid.material.backdrop_blur().is_none());
    }

    #[test]
    fn static_desktop_rejects_traversal_in_flea_dialog() {
        let mut bad_req = FileDialogRequest::open_file("Open");
        bad_req.initial_dir = Some("/home/user/../../etc".into());
        let desk = &crate::platform().desktop;
        assert!(request_validated_file_dialog(desk, &bad_req).is_err());
    }
}
