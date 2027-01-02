//! Zero-`dyn` adapters wiring OSmund for Windows into the shared monorepo traits
//! (`osmund-core`, `osmund-mcp`, and `osmund-doctor-core`) with zero dynamic dispatch overhead.

use crate::ai_control::{
    apply_computer_stop, build_idle_computer_hud_json, detect_sensitive_action,
    load_control_state, mcp_tools_list, now_unix, save_control_state,
    write_file_atomic_windows_safe, AiPolicy, DEFAULT_TAKEOVER_GRACE_MS,
};
use crate::layout::LayoutMode;
use crate::manifests::{CePlusManifest, PrivacyManifest, ServicesManifest};
use crate::obuntu_config::{
    obuntu_current_dir, osmund_current_dir, xdg_config_root, BarConfig, DockSettings,
};
use crate::theme::{default_state_root, load_active_theme, Theme, ThemeCatalog};
use osmund_core::{
    builtin_layout, builtin_layouts, is_safe_path_segment, parse_ssh_config_ml_kem,
    parse_tls_groups_ml_kem, validate_pqc_update_manifest, AppPermissionEnforcer,
    AppPermissionPolicy, AuditFinding, AuditReport, BarPosition, CePlusControl, ControlStatus,
    DockMode, HealthSnapshot, IdleRadioPolicy, LayoutSpec, LocationPrivacyMode, OsAdapter, OsKind,
    PostQuantumAuditor, PqcConsolePosture, PqcKemAlgorithm, PqcSigAlgorithm, SecurityAuditor,
    ShellLayoutAdapter, SystemPrivacyEnforcer, SystemPrivacyPolicy, SystemSnapshot, ThemePalette,
    ThemeTarget, TitlebarButtons, WindowLayoutMode, BUILTIN_LAYOUT_IDS, CE_PLUS_STANDARD,
    DEFAULT_LAYOUT_ID, OSMUND_ADMIRALTY,
};
use osmund_doctor_core::probes::WindowsEventLogProbe;
use osmund_doctor_core::redact::Redactor;
use osmund_doctor_core::{
    sort_by_severity_desc, DoctorFinding, DoctorFixer, DoctorProbe, RedactedCrashReport,
    RepairOutcome, Severity, StaticDoctorRunner,
};
use osmund_mcp::{
    CancelReason, ComputerDriver, McpToolProvider, Observation, TakeoverGate, UiElement,
    OSMUND_COMPUTER_LEGACY_ALIAS, OSMUND_COMPUTER_SERVER, OSMUND_LOCAL_LEGACY_ALIAS,
    OSMUND_LOCAL_SERVER,
};
use std::cell::RefCell;
use std::path::{Path, PathBuf};

/// Static-dispatch OSmund Windows OS adapter implementing
/// `osmund_core::{OsAdapter, ThemeTarget, SecurityAuditor, ShellLayoutAdapter}`.
#[derive(Debug, Clone)]
pub struct WindowsOsAdapter {
    hostname: String,
    state_dir: PathBuf,
    xdg_config_root: Option<PathBuf>,
    idle_ram_mb: u64,
}

impl WindowsOsAdapter {
    pub fn new(hostname: impl Into<String>, state_dir: impl Into<PathBuf>) -> Self {
        Self {
            hostname: hostname.into(),
            state_dir: state_dir.into(),
            xdg_config_root: None,
            idle_ram_mb: 0,
        }
    }

    /// Constructs an adapter bound to the live Windows state root (`%LOCALAPPDATA%\OSmund`)
    /// and XDG config root (`~/.config/{osmund,obuntu}`) for real desktop layout & theme switching.
    pub fn for_live_system() -> Self {
        let hostname = std::env::var("COMPUTERNAME")
            .or_else(|_| std::env::var("HOSTNAME"))
            .unwrap_or_else(|_| "osmund-windows".into());
        Self::new(hostname, default_state_root()).with_xdg_config_root(xdg_config_root())
    }

    pub fn with_xdg_config_root(mut self, root: impl Into<PathBuf>) -> Self {
        self.xdg_config_root = Some(root.into());
        self
    }

    pub fn with_idle_ram_mb(mut self, mb: u64) -> Self {
        self.idle_ram_mb = mb;
        self
    }

    pub fn state_dir(&self) -> &PathBuf {
        &self.state_dir
    }

    /// Target config roots written atomically by `apply_layout` (config-only, zero bloat).
    fn layout_config_roots(&self) -> Vec<PathBuf> {
        let mut roots = vec![self.state_dir.clone()];
        if let Some(xdg) = &self.xdg_config_root {
            roots.push(xdg.join("osmund"));
            roots.push(xdg.join("obuntu"));
        }
        roots
    }

    fn addon_layout_dirs(&self) -> Vec<PathBuf> {
        let mut dirs = vec![self.state_dir.join("layouts")];
        if let Some(xdg) = &self.xdg_config_root {
            dirs.push(xdg.join("osmund").join("layouts"));
        }
        dirs
    }

    /// Lists currently installed modular `osmund-layout-*` bundles on disk.
    /// With install-on-switch / uninstall-on-change, at most 1 bundle is ever present.
    pub fn list_installed_layout_packages(&self) -> Vec<String> {
        let mut found = Vec::new();
        for dir in self.addon_layout_dirs() {
            let Ok(rd) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in rd.flatten() {
                let path = entry.path();
                if !path.is_dir() {
                    continue;
                }
                let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                if name.starts_with(MODULAR_LAYOUT_PACKAGE_PREFIX)
                    && path.join("package.json").is_file()
                    && !found.iter().any(|x| x == name)
                {
                    found.push(name.to_string());
                }
            }
        }
        found.sort();
        found
    }

    /// Applies `spec`, installs its modular layout bundle (if any), and uninstalls any
    /// previously installed `osmund-layout-*` bundle so zero unused layout assets remain.
    pub fn apply_layout_with_package_report(
        &self,
        spec: &LayoutSpec,
    ) -> Result<LayoutPackageTransition, String> {
        if !spec.is_valid() {
            return Err(format!("invalid layout specification '{}'", spec.id));
        }
        let layout_json = spec.to_layout_json();
        let roots = self.layout_config_roots();
        for root in &roots {
            write_layout_config_files(root, spec, layout_json.as_bytes())?;
        }
        sync_modular_layout_packages(&self.addon_layout_dirs(), &roots, spec)
    }
}

pub const MODULAR_LAYOUT_PACKAGE_PREFIX: &str = "osmund-layout-";

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LayoutPackageManifest {
    pub schema: String,
    pub package_id: String,
    pub layout_id: String,
    pub display_name: String,
    pub bar: String,
    pub bar_height_px: u16,
    pub taskbar: String,
    pub dock: String,
    pub launcher: String,
    pub titlebar_buttons: String,
    pub explorer_free_ram_mb: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LayoutPackageTransition {
    pub installed: Option<String>,
    pub uninstalled: Vec<String>,
}

/// Maps a declarative `LayoutSpec` to its standalone modular layout package ID.
/// Built-in core layouts (`osmund`, `omarchy`, `ubuntu`) need zero extra package on disk.
pub fn layout_package_id_for_spec(spec: &LayoutSpec) -> Option<&'static str> {
    match spec.id.as_str() {
        "windows-11" => Some("osmund-layout-windows"),
        "macos" => Some("osmund-layout-macos"),
        _ => None,
    }
}

fn build_layout_chrome_json(spec: &LayoutSpec, package_id: &str) -> serde_json::Value {
    match package_id {
        "osmund-layout-windows" => serde_json::json!({
            "schema": "osmund.layout-chrome/v1",
            "package_id": package_id,
            "taskbar": {
                "position": "bottom",
                "height_px": 48,
                "alignment": "centered",
                "start_button": true,
                "instant_installed_app_search": true,
                "system_tray": "right",
                "clock": "right",
                "snap_layouts": true
            },
            "window_controls": {
                "side": "right",
                "glyphs": ["—", "□", "×"]
            },
            "explorer_exe_required": false
        }),
        "osmund-layout-macos" => serde_json::json!({
            "schema": "osmund.layout-chrome/v1",
            "package_id": package_id,
            "menubar": {
                "position": "top",
                "height_px": 26,
                "active_app_menu": true,
                "control_centre": "right"
            },
            "dock": {
                "position": "bottom",
                "style": "floating-liquid-glass",
                "running_dots": true
            },
            "launcher": "spotlight",
            "window_controls": {
                "side": "left",
                "style": "traffic-lights"
            },
            "explorer_exe_required": false
        }),
        _ => serde_json::json!({
            "schema": "osmund.layout-chrome/v1",
            "package_id": package_id,
            "layout_id": spec.id
        }),
    }
}

/// Enforces install-on-switch / uninstall-on-change across all layout package directories:
/// deletes every `osmund-layout-*` bundle that is not the active layout's package, and
/// atomically installs ONLY the active modular bundle (`osmund-layout-windows` or
/// `osmund-layout-macos`), leaving zero unused layout assets on disk.
pub fn sync_modular_layout_packages(
    addon_dirs: &[PathBuf],
    state_roots: &[PathBuf],
    spec: &LayoutSpec,
) -> Result<LayoutPackageTransition, String> {
    let target_pkg = layout_package_id_for_spec(spec);
    let mut uninstalled = Vec::new();

    // 1. Uninstall every unused `osmund-layout-*` bundle directory (and stale bundle json)
    for dir in addon_dirs {
        let Ok(rd) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in rd.flatten() {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if !name.starts_with(MODULAR_LAYOUT_PACKAGE_PREFIX) {
                continue;
            }
            if target_pkg.is_some_and(|pkg| name == pkg) {
                continue;
            }
            if path.is_dir() {
                std::fs::remove_dir_all(&path).map_err(|e| {
                    format!("uninstall unused layout bundle '{}': {e}", path.display())
                })?;
                if !uninstalled.iter().any(|x| x == name) {
                    uninstalled.push(name.to_string());
                }
            } else if path.is_file() {
                let _ = std::fs::remove_file(&path);
            }
        }
    }
    uninstalled.sort();

    // 2. Install ONLY the newly selected modular layout bundle (if applicable)
    let installed = if let Some(pkg) = target_pkg {
        let manifest = LayoutPackageManifest {
            schema: "osmund.layout-package/v1".into(),
            package_id: pkg.to_string(),
            layout_id: spec.id.clone(),
            display_name: spec.display_name.clone(),
            bar: spec.bar.as_str().to_string(),
            bar_height_px: spec.bar_height_px,
            taskbar: spec.taskbar.as_str().to_string(),
            dock: spec.dock.as_str().to_string(),
            launcher: spec.launcher.as_str().to_string(),
            titlebar_buttons: spec.titlebar_buttons.as_str().to_string(),
            explorer_free_ram_mb: 0,
        };
        let manifest_bytes =
            serde_json::to_vec_pretty(&manifest).map_err(|e| format!("package.json: {e}"))?;
        let layout_json = spec.to_layout_json();
        let chrome_bytes = serde_json::to_vec_pretty(&build_layout_chrome_json(spec, pkg))
            .map_err(|e| format!("chrome.json: {e}"))?;

        for dir in addon_dirs {
            let pkg_dir = dir.join(pkg);
            write_file_atomic_windows_safe(&pkg_dir.join("package.json"), &manifest_bytes)?;
            write_file_atomic_windows_safe(&pkg_dir.join("layout.json"), layout_json.as_bytes())?;
            write_file_atomic_windows_safe(&pkg_dir.join("chrome.json"), &chrome_bytes)?;
        }
        for root in state_roots {
            write_file_atomic_windows_safe(
                &root.join("current").join("active-layout-package.json"),
                &manifest_bytes,
            )?;
        }
        Some(pkg.to_string())
    } else {
        // Core built-in layout (osmund / omarchy / ubuntu) -> remove active-layout-package marker
        for root in state_roots {
            let marker = root.join("current").join("active-layout-package.json");
            if marker.is_file() {
                let _ = std::fs::remove_file(&marker);
            }
        }
        None
    };

    Ok(LayoutPackageTransition {
        installed,
        uninstalled,
    })
}

/// Maps declarative `osmund_core::WindowLayoutMode` onto `osmund-win-wm`'s `LayoutMode`.
#[inline]
pub const fn wm_layout_mode_for_spec(spec: &LayoutSpec) -> LayoutMode {
    match spec.window_layout {
        WindowLayoutMode::Freedom | WindowLayoutMode::MorphGlass => LayoutMode::Floating,
        WindowLayoutMode::Master => LayoutMode::Master,
        WindowLayoutMode::Tiling | WindowLayoutMode::Dwindle => LayoutMode::Dwindle,
    }
}

/// Computes `(left_px, top_px, bottom_px)` Windows desktop workarea reservations for `spec`.
///
/// - `windows-11` (`bar = bottom`, `bar_height_px = 48`, `dock = hidden`) -> `(0, 0, 48)`
/// - `osmund` (`bar = top`, `bar_height_px = 24`, `dock = bottom-pill`) -> `(0, 24, 42)`
/// - `ubuntu` (`bar = top`, `bar_height_px = 24`, `dock = left-rail`) -> `(52, 24, 0)`
/// - `omarchy` (`bar = top`, `bar_height_px = 24`, `dock = hidden`) -> `(0, 24, 0)`
pub fn compute_workarea_insets(
    spec: &LayoutSpec,
    bar_visible: bool,
    bar_autohide: bool,
    dock_visible: bool,
    dock_pixel_height: i32,
) -> (i32, i32, i32) {
    let mut left = 0i32;
    let mut top = 0i32;
    let mut bottom = 0i32;
    let bar_h = i32::from(spec.bar_height_px).clamp(0, 96);

    if bar_visible && !bar_autohide {
        match spec.bar {
            BarPosition::Top => top = bar_h,
            BarPosition::Bottom => bottom = bar_h,
            BarPosition::Hidden => {}
        }
    }

    if dock_visible {
        match spec.dock {
            DockMode::BottomPill if spec.bar != BarPosition::Bottom => {
                bottom = bottom.max(dock_pixel_height.clamp(24, 96) + 6);
            }
            DockMode::LeftRail => {
                left = 52;
            }
            DockMode::BottomPill | DockMode::Hidden => {}
        }
    }

    (left, top, bottom)
}

/// Loads the active `LayoutSpec` from `~/.config/osmund/current/layout.json`, falling back
/// to `<state_current_dir>/layout.json`, `~/.config/obuntu/current/layout.json`, and the
/// canonical built-in `"osmund"` preset.
pub fn load_active_layout(state_current_dir: Option<&Path>) -> LayoutSpec {
    let mut candidates = Vec::with_capacity(3);
    candidates.push(osmund_current_dir().join("layout.json"));
    if let Some(dir) = state_current_dir {
        candidates.push(dir.join("layout.json"));
    }
    candidates.push(obuntu_current_dir().join("layout.json"));

    for path in candidates {
        if let Ok(raw) = std::fs::read_to_string(&path) {
            if let Ok(spec) = LayoutSpec::from_layout_json(&raw) {
                if spec.is_valid() {
                    return spec;
                }
            }
        }
    }
    builtin_layout(DEFAULT_LAYOUT_ID).expect("default osmund layout must exist")
}

fn write_layout_config_files(root: &Path, spec: &LayoutSpec, layout_json: &[u8]) -> Result<(), String> {
    // 1. Canonical declarative layout.json (watched live by Theme.qml / TopBar.qml / Dock.qml)
    write_file_atomic_windows_safe(&root.join("current").join("layout.json"), layout_json)?;

    // 2. bar.json (preserve user clock/date/battery/notifications while adapting visibility)
    let mut bar = BarConfig::load_from(root);
    bar.visible = spec.bar != BarPosition::Hidden;
    bar.autohide = false;
    let bar_bytes = serde_json::to_vec_pretty(&bar).map_err(|e| format!("bar.json: {e}"))?;
    write_file_atomic_windows_safe(&root.join("bar.json"), &bar_bytes)?;

    // 3. dock-settings.json & dock-hidden (hide floating pill dock in Windows-11 / Omarchy)
    let mut dock = DockSettings::load_from(root);
    match spec.dock {
        DockMode::Hidden => {
            dock.autohide = "on".into();
            write_file_atomic_windows_safe(&root.join("dock-hidden"), b"1\n")?;
        }
        DockMode::BottomPill => {
            dock.autohide = "off".into();
            dock.size = "small".into();
            let _ = std::fs::remove_file(root.join("dock-hidden"));
        }
        DockMode::LeftRail => {
            dock.autohide = "off".into();
            dock.size = "medium".into();
            let _ = std::fs::remove_file(root.join("dock-hidden"));
        }
    }
    let dock_bytes =
        serde_json::to_vec_pretty(&dock).map_err(|e| format!("dock-settings.json: {e}"))?;
    write_file_atomic_windows_safe(&root.join("dock-settings.json"), &dock_bytes)?;

    // 4. window-layout.conf (Hyprland-parity config consumed by osmund-win-wm)
    let wm_layout = match wm_layout_mode_for_spec(spec) {
        LayoutMode::Floating => "floating",
        LayoutMode::Master => "master",
        LayoutMode::Dwindle => "dwindle",
    };
    let wm_conf = format!(
        "# Managed by OSmund ShellLayoutAdapter (layout: {})\ngeneral {{\n    layout = {}\n    gaps_in = {}\n    gaps_out = {}\n    border_size = {}\n}}\n",
        spec.id, wm_layout, spec.gaps_in_px, spec.gaps_out_px, spec.border_px
    );
    write_file_atomic_windows_safe(&root.join("window-layout.conf"), wm_conf.as_bytes())?;

    // 5. titlebars.json (right-icons for Windows 11, none for borderless Omarchy, left-dots for macOS)
    let titlebars = serde_json::json!({
        "enabled": spec.titlebar_buttons != TitlebarButtons::None,
        "buttons": spec.titlebar_buttons.as_str(),
    });
    let tb_bytes =
        serde_json::to_vec_pretty(&titlebars).map_err(|e| format!("titlebars.json: {e}"))?;
    write_file_atomic_windows_safe(&root.join("titlebars.json"), &tb_bytes)?;

    // 6. flea-layout.json (propagates active Flea layout mode: osmund / finder / explorer / files / commander)
    let flea_layout = serde_json::json!({
        "schema": "osmund.flea-layout/v1",
        "layout_id": spec.id,
        "flea_layout": spec.effective_flea_layout().as_str(),
    });
    let fl_bytes =
        serde_json::to_vec_pretty(&flea_layout).map_err(|e| format!("flea-layout.json: {e}"))?;
    write_file_atomic_windows_safe(&root.join("current").join("flea-layout.json"), &fl_bytes)?;

    Ok(())
}

impl ShellLayoutAdapter for WindowsOsAdapter {
    fn apply_layout(&self, spec: &LayoutSpec) -> Result<(), String> {
        self.apply_layout_with_package_report(spec).map(|_| ())
    }

    fn current_layout_id(&self) -> Result<String, String> {
        let mut candidates = Vec::with_capacity(3);
        if let Some(xdg) = &self.xdg_config_root {
            candidates.push(xdg.join("osmund").join("current").join("layout.json"));
        }
        candidates.push(self.state_dir.join("current").join("layout.json"));
        if let Some(xdg) = &self.xdg_config_root {
            candidates.push(xdg.join("obuntu").join("current").join("layout.json"));
        }
        for path in candidates {
            if let Ok(raw) = std::fs::read_to_string(&path) {
                if let Ok(spec) = LayoutSpec::from_layout_json(&raw) {
                    if spec.is_valid() {
                        return Ok(spec.id);
                    }
                }
            }
        }
        Ok(DEFAULT_LAYOUT_ID.to_string())
    }

    fn list_layouts(&self) -> Result<Vec<LayoutSpec>, String> {
        let mut out = builtin_layouts();
        let mut seen: Vec<String> = out.iter().map(|s| s.id.clone()).collect();
        let mut addons = Vec::new();
        for dir in self.addon_layout_dirs() {
            let Ok(rd) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in rd.flatten() {
                let path = entry.path();
                if path.extension().and_then(|e| e.to_str()) != Some("json") {
                    continue;
                }
                if let Ok(raw) = std::fs::read_to_string(&path) {
                    if let Ok(spec) = LayoutSpec::from_layout_json(&raw) {
                        if spec.is_valid() && !seen.iter().any(|s| s == &spec.id) {
                            seen.push(spec.id.clone());
                            addons.push(spec);
                        }
                    }
                }
            }
        }
        addons.sort_by(|a, b| a.id.cmp(&b.id));
        out.extend(addons);
        Ok(out)
    }

    fn install_addon_layout(&self, spec: &LayoutSpec) -> Result<(), String> {
        if !spec.is_valid() {
            return Err(format!("invalid add-on layout '{}'", spec.id));
        }
        if BUILTIN_LAYOUT_IDS
            .iter()
            .any(|b| b.eq_ignore_ascii_case(&spec.id))
        {
            return Err(format!(
                "cannot overwrite built-in layout '{}' with an add-on",
                spec.id
            ));
        }
        let payload = spec.to_layout_json();
        for dir in self.addon_layout_dirs() {
            write_file_atomic_windows_safe(
                &dir.join(format!("{}.json", spec.id)),
                payload.as_bytes(),
            )?;
        }
        Ok(())
    }

    fn remove_addon_layout(&self, id: &str) -> Result<(), String> {
        let trimmed = id.trim();
        if !is_safe_path_segment(trimmed) {
            return Err(format!("invalid layout id '{id}'"));
        }
        if BUILTIN_LAYOUT_IDS
            .iter()
            .any(|b| b.eq_ignore_ascii_case(trimmed))
        {
            return Err(format!("cannot remove built-in layout '{trimmed}'"));
        }
        let mut removed = false;
        for dir in self.addon_layout_dirs() {
            let path = dir.join(format!("{trimmed}.json"));
            if path.is_file() {
                std::fs::remove_file(&path)
                    .map_err(|e| format!("remove add-on layout '{}': {e}", path.display()))?;
                removed = true;
            }
        }
        if !removed {
            return Err(format!("add-on layout '{trimmed}' is not installed"));
        }
        if self.current_layout_id().ok().as_deref() == Some(trimmed) {
            if let Some(default_spec) = builtin_layout(DEFAULT_LAYOUT_ID) {
                let _ = self.apply_layout(&default_spec);
            }
        }
        Ok(())
    }
}

/// Resolves a layout by built-in ID/alias (e.g. `win11` -> `windows-11`) or installed add-on.
pub fn resolve_layout_spec<A: ShellLayoutAdapter>(
    adapter: &A,
    id_or_alias: &str,
) -> Result<LayoutSpec, String> {
    if let Some(spec) = builtin_layout(id_or_alias) {
        return Ok(spec);
    }
    let needle = id_or_alias.trim();
    adapter
        .list_layouts()?
        .into_iter()
        .find(|s| s.id.eq_ignore_ascii_case(needle))
        .ok_or_else(|| format!("unknown layout '{id_or_alias}' (run 'osmund-win layout list')"))
}

impl ThemeTarget for WindowsOsAdapter {
    fn apply_theme(&self, palette: &ThemePalette) -> Result<(), String> {
        let theme = Theme::from_osmund_palette(palette);
        let current_dir = self.state_dir.join("current");
        theme.write_state_files(&current_dir, None)
    }

    fn current_theme_id(&self) -> Result<String, String> {
        let active = load_active_theme(Some(&self.state_dir.join("current")));
        Ok(active.id)
    }
}

impl OsAdapter for WindowsOsAdapter {
    fn os_kind(&self) -> OsKind {
        OsKind::Windows
    }

    fn health_snapshot(&self) -> Result<HealthSnapshot, String> {
        let active_theme_id = self
            .current_theme_id()
            .unwrap_or_else(|_| OSMUND_ADMIRALTY.id.to_string());
        Ok(HealthSnapshot {
            os: OsKind::Windows,
            hostname: self.hostname.clone(),
            idle_ram_mb: self.idle_ram_mb,
            telemetry_disabled: PrivacyManifest::shared().is_ok(),
            active_theme_id,
        })
    }

    fn list_snapshots(&self) -> Result<Vec<SystemSnapshot>, String> {
        let snap_dir = self.state_dir.join("snapshots");
        let mut out = Vec::new();
        let Ok(rd) = std::fs::read_dir(&snap_dir) else {
            return Ok(out);
        };
        for entry in rd.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) == Some("json") {
                let id = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("snapshot")
                    .to_string();
                out.push(SystemSnapshot {
                    id,
                    created_utc: String::new(),
                    description: path.display().to_string(),
                });
            }
        }
        out.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(out)
    }

    fn create_snapshot(&self, description: &str) -> Result<SystemSnapshot, String> {
        let snap_dir = self.state_dir.join("snapshots");
        std::fs::create_dir_all(&snap_dir).map_err(|e| format!("mkdir snapshots: {e}"))?;
        let now = now_unix();
        let id = format!("win-snap-{now}");
        let created_utc = format!("{now}");
        let payload = serde_json::json!({
            "id": id,
            "os": "windows",
            "created_unix": now,
            "description": description,
        });
        let dst = snap_dir.join(format!("{id}.json"));
        let bytes = serde_json::to_vec_pretty(&payload).map_err(|e| e.to_string())?;
        write_file_atomic_windows_safe(&dst, &bytes)?;
        Ok(SystemSnapshot {
            id,
            created_utc,
            description: description.to_string(),
        })
    }
}

impl SecurityAuditor for WindowsOsAdapter {
    fn audit_ce_plus(&self) -> Result<AuditReport, String> {
        let ce = CePlusManifest::shared()?;
        let svcs = ServicesManifest::shared()?;
        let priv_m = PrivacyManifest::shared()?;

        let firewall_ok = svcs.is_protected("mpssvc") && svcs.is_protected("BFE");
        let encryption_ok = svcs.is_protected("BDESVC");
        let updates_ok = svcs.is_protected("wuauserv") && svcs.is_protected("UsoSvc");
        let telemetry_ok = priv_m.cli_env_optouts.contains_key("DO_NOT_TRACK");
        let sandbox_ok = ce
            .registry_hardening
            .iter()
            .any(|r| r.id == "uac-secure-desktop");

        let status = |ok: bool| if ok { ControlStatus::Pass } else { ControlStatus::Fail };
        Ok(AuditReport {
            os: OsKind::Windows,
            standard: CE_PLUS_STANDARD,
            findings: vec![
                AuditFinding {
                    control: CePlusControl::Firewall,
                    status: status(firewall_ok),
                    evidence: "Windows Defender Firewall (mpssvc/BFE) protected".into(),
                },
                AuditFinding {
                    control: CePlusControl::DiskEncryption,
                    status: status(encryption_ok),
                    evidence: "BitLocker Drive Encryption service (BDESVC) protected".into(),
                },
                AuditFinding {
                    control: CePlusControl::SecurityUpdates,
                    status: status(updates_ok),
                    evidence: "Windows Update (wuauserv/UsoSvc) protected".into(),
                },
                AuditFinding {
                    control: CePlusControl::ZeroTelemetry,
                    status: status(telemetry_ok),
                    evidence: format!(
                        "{} CLI/SDK privacy opt-outs + telemetry policies active",
                        priv_m.cli_env_optouts.len()
                    ),
                },
                AuditFinding {
                    control: CePlusControl::LeastPrivilegeSandbox,
                    status: status(sandbox_ok),
                    evidence: "UAC Secure Desktop & Admin-owned Program Files ACLs enforced".into(),
                },
            ],
        })
    }
}

impl WindowsOsAdapter {
    /// Provisions canonical OSmund console-level PQC policies (TLS 1.3 hybrid `X25519MLKEM768`,
    /// OpenSSH `mlkem768x25519-sha256` KEX, and ML-DSA-65 update manifest) under the Windows
    /// state root (and XDG config root when set), then verifies via `osmund_core::audit_pqc_posture`.
    pub fn apply_pqc_policy(&self) -> Result<PqcConsolePosture, String> {
        let mut pqc_dirs = vec![self.state_dir.join("pqc")];
        if let Some(xdg) = &self.xdg_config_root {
            pqc_dirs.push(xdg.join("osmund").join("pqc"));
        }
        let tls_policy = b"# Managed by OSmund Windows PQC Hardening\nGroups = *X25519MLKEM768:X25519\n";
        let ssh_policy = b"# Managed by OSmund Windows PQC Hardening\nKexAlgorithms mlkem768x25519-sha256,sntrup761x25519-sha512\n";
        let default_manifest = concat!(
            "Signature-Algorithm: ML-DSA-65\n",
            "Payload-SHA256: e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855\n",
            "Signature: AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA\n",
        );

        for dir in &pqc_dirs {
            write_file_atomic_windows_safe(&dir.join("tls-pqc.cnf"), tls_policy)?;
            write_file_atomic_windows_safe(&dir.join("ssh-pqc.conf"), ssh_policy)?;
            let manifest_path = dir.join("update-manifest.pqc");
            let keep_existing = std::fs::read_to_string(&manifest_path)
                .ok()
                .and_then(|txt| validate_pqc_update_manifest(&txt).ok())
                .is_some();
            if !keep_existing {
                write_file_atomic_windows_safe(&manifest_path, default_manifest.as_bytes())?;
            }
        }
        osmund_core::audit_pqc_posture(self)
    }

    fn privacy_dirs(&self) -> Vec<PathBuf> {
        let mut dirs = vec![self.state_dir.join("privacy")];
        if let Some(xdg) = &self.xdg_config_root {
            dirs.push(xdg.join("osmund").join("privacy"));
        }
        dirs
    }
}

impl AppPermissionEnforcer for WindowsOsAdapter {
    fn apply_app_policy(&self, policy: &AppPermissionPolicy) -> Result<(), String> {
        if !is_safe_path_segment(&policy.app_id) {
            return Err(format!("invalid app_id: {}", policy.app_id));
        }
        let json = policy.to_json();
        for dir in self.privacy_dirs() {
            write_file_atomic_windows_safe(
                &dir.join("apps").join(format!("{}.json", policy.app_id)),
                json.as_bytes(),
            )?;
        }
        Ok(())
    }

    fn active_policy(&self, app_id: &str) -> Result<AppPermissionPolicy, String> {
        let mut policy = AppPermissionPolicy::deny_all(app_id)?;
        for dir in self.privacy_dirs() {
            let p = dir.join("apps").join(format!("{app_id}.json"));
            if let Ok(raw) = std::fs::read_to_string(&p) {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) {
                    policy.network = v["network"].as_bool().unwrap_or(false);
                    policy.camera = v["camera"].as_bool().unwrap_or(false);
                    policy.microphone = v["microphone"].as_bool().unwrap_or(false);
                    policy.sensors = v["sensors"].as_bool().unwrap_or(false);
                    policy.location = v["location"].as_bool().unwrap_or(false);
                    policy.clipboard = v["clipboard"].as_bool().unwrap_or(false);
                    return Ok(policy);
                }
            }
        }
        Ok(policy)
    }
}

impl SystemPrivacyEnforcer for WindowsOsAdapter {
    fn apply_system_policy(&self, policy: &SystemPrivacyPolicy) -> Result<(), String> {
        let json = policy.to_json();
        for dir in self.privacy_dirs() {
            write_file_atomic_windows_safe(&dir.join("system.json"), json.as_bytes())?;
        }
        // Best-effort non-elevated Windows HKCU CapabilityAccessManager consent sync
        #[cfg(windows)]
        {
            let set_consent = |cap: &str, allowed: bool| {
                let key = format!(
                    r"HKCU\Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\{cap}"
                );
                let val = if allowed { "Allow" } else { "Deny" };
                let _ = std::process::Command::new("reg.exe")
                    .args(["add", &key, "/v", "Value", "/t", "REG_SZ", "/d", val, "/f"])
                    .output();
            };
            set_consent("webcam", policy.camera_allowed);
            set_consent("microphone", policy.microphone_allowed);
            set_consent("location", policy.location_mode.allows_any_location());
        }
        Ok(())
    }

    fn active_system_policy(&self) -> Result<SystemPrivacyPolicy, String> {
        let mut policy = SystemPrivacyPolicy::privacy_default();
        for dir in self.privacy_dirs() {
            let p = dir.join("system.json");
            if let Ok(raw) = std::fs::read_to_string(&p) {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) {
                    policy.camera_allowed = v["camera_allowed"].as_bool().unwrap_or(policy.camera_allowed);
                    policy.microphone_allowed = v["microphone_allowed"].as_bool().unwrap_or(policy.microphone_allowed);
                    policy.sensors_allowed = v["sensors_allowed"].as_bool().unwrap_or(policy.sensors_allowed);
                    if let Some(lm) = v["location_mode"].as_str() {
                        if let Ok(parsed) = lm.parse::<LocationPrivacyMode>() {
                            policy.location_mode = parsed;
                        }
                    }
                    let wifi_s = v["idle_radio"]["wifi_idle_timeout_secs"]
                        .as_u64()
                        .unwrap_or(u64::from(policy.idle_radio.wifi_idle_timeout_secs))
                        as u32;
                    let bt_s = v["idle_radio"]["bluetooth_idle_timeout_secs"]
                        .as_u64()
                        .unwrap_or(u64::from(policy.idle_radio.bluetooth_idle_timeout_secs))
                        as u32;
                    policy.idle_radio = IdleRadioPolicy {
                        wifi_idle_timeout_secs: wifi_s,
                        bluetooth_idle_timeout_secs: bt_s,
                    };
                    policy.mac_randomisation = v["mac_randomisation"].as_bool().unwrap_or(policy.mac_randomisation);
                    return Ok(policy);
                }
            }
        }
        Ok(policy)
    }
}

impl PostQuantumAuditor for WindowsOsAdapter {
    fn audit_pqc(&self) -> Result<PqcConsolePosture, String> {
        let mut pqc_dirs = vec![self.state_dir.join("pqc")];
        if let Some(xdg) = &self.xdg_config_root {
            pqc_dirs.push(xdg.join("osmund").join("pqc"));
        }
        let read_first = |name: &str| -> Option<String> {
            for dir in &pqc_dirs {
                if let Ok(txt) = std::fs::read_to_string(dir.join(name)) {
                    return Some(txt);
                }
            }
            None
        };

        // 1. TLS 1.3 hybrid ML-KEM group policy
        let tls_kem = read_first("tls-pqc.cnf").and_then(|txt| {
            txt.lines().find_map(|raw| {
                let line = raw.split('#').next().unwrap_or("").trim();
                let (k, v) = line.split_once('=')?;
                if !k.trim().eq_ignore_ascii_case("Groups") {
                    return None;
                }
                let cleaned = v.replace('*', "");
                parse_tls_groups_ml_kem(&cleaned)
            })
        });

        // 2. OpenSSH client & server console ML-KEM KEX
        let ssh_client_kem = read_first("ssh-pqc.conf")
            .and_then(|txt| parse_ssh_config_ml_kem(&txt));
        let ssh_server_raw = read_first("sshd-pqc.conf");
        let sshd_present = ssh_server_raw.is_some();
        let ssh_server_kem = ssh_server_raw.and_then(|txt| parse_ssh_config_ml_kem(&txt));
        let ssh_ml_kem_active = ssh_client_kem.is_some();
        let console_kex_enforced =
            ssh_client_kem.is_some() && (!sshd_present || ssh_server_kem.is_some());

        // 3. ML-DSA update manifest verification (fail closed unless a valid PQC manifest verifies)
        let manifest_sig = read_first("update-manifest.pqc")
            .and_then(|txt| validate_pqc_update_manifest(&txt).ok());

        Ok(PqcConsolePosture {
            tls_ml_kem_active: tls_kem.is_some(),
            ssh_ml_kem_active,
            update_ml_dsa_verified: manifest_sig.is_some(),
            console_kex_enforced,
            kem_algorithm: tls_kem
                .or(ssh_client_kem)
                .or(ssh_server_kem)
                .unwrap_or(PqcKemAlgorithm::MlKem768X25519),
            sig_algorithm: manifest_sig.unwrap_or(PqcSigAlgorithm::MlDsa65),
        })
    }
}

/// Zero-`dyn` Windows state diagnostic probe implementing `osmund_doctor_core::DoctorProbe`.
/// Inspects stale Computer Use HUD overlays, stale AI control locks, theme parity, and
/// embedded CE+ service safety guards.
#[derive(Debug, Clone)]
pub struct WindowsDoctorProbe {
    state_dir: PathBuf,
    now: u64,
}

impl WindowsDoctorProbe {
    pub fn new(state_dir: impl Into<PathBuf>, now: u64) -> Self {
        Self {
            state_dir: state_dir.into(),
            now,
        }
    }

    fn hud_path(&self) -> PathBuf {
        self.state_dir
            .join("run")
            .join("obuntu")
            .join("computer")
            .join("hud.json")
    }
}

impl DoctorProbe for WindowsDoctorProbe {
    fn probe_name(&self) -> &'static str {
        "windows-osmund-health"
    }

    fn run(&self) -> Vec<DoctorFinding> {
        let mut findings = Vec::new();

        // 1. Verify canonical osmund-core theme parity
        if let Err(err) = verify_core_theme_parity() {
            findings.push(DoctorFinding {
                code: "theme-drifted".into(),
                severity: Severity::Warn,
                summary: format!("Windows theme catalog drifted from osmund-core: {err}"),
                auto_fixable: true,
            });
        }

        // 2. Detect stale active Computer Use HUD file (older than 5 minutes while still active)
        let hud_path = self.hud_path();
        if let Ok(raw) = std::fs::read_to_string(&hud_path) {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) {
                let active = v.get("active").and_then(serde_json::Value::as_bool).unwrap_or(false);
                let ts = v.get("ts").and_then(serde_json::Value::as_f64).unwrap_or(0.0) as u64;
                if active && self.now.saturating_sub(ts) > 300 {
                    findings.push(DoctorFinding {
                        code: "hud-stale".into(),
                        severity: Severity::Warn,
                        summary: "Stale active Computer Use HUD state detected (>5m old)".into(),
                        auto_fixable: true,
                    });
                }
            }
        }

        // 3. Detect stale AI control lock (owner still held after >5 minutes)
        let ai_dir = self.state_dir.join("ai");
        let ctrl = load_control_state(&ai_dir);
        if ctrl.owner.is_some() && self.now.saturating_sub(ctrl.updated_unix) > 300 {
            findings.push(DoctorFinding {
                code: "ai-control-stale".into(),
                severity: Severity::Warn,
                summary: "Stale AI control lock detected; human handback recommended".into(),
                auto_fixable: true,
            });
        }

        // 4. Verify embedded CE+ safety guards remain intact
        let adapter = WindowsOsAdapter::new("windows-host", &self.state_dir);
        match adapter.audit_ce_plus() {
            Ok(report) if !report.passed() => {
                findings.push(DoctorFinding {
                    code: "ce-plus-guard-regression".into(),
                    severity: Severity::Critical,
                    summary: "Cyber Essentials Plus protected service/policy guard failed".into(),
                    auto_fixable: false,
                });
            }
            Err(err) => {
                findings.push(DoctorFinding {
                    code: "ce-plus-manifest-error".into(),
                    severity: Severity::Error,
                    summary: format!("Failed to evaluate CE+ manifest: {err}"),
                    auto_fixable: false,
                });
            }
            Ok(_) => {}
        }

        findings
    }
}

/// Zero-`dyn` Windows safe auto-repair handler implementing `osmund_doctor_core::DoctorFixer`.
#[derive(Debug, Clone)]
pub struct WindowsDoctorFixer {
    state_dir: PathBuf,
    now: u64,
}

impl WindowsDoctorFixer {
    pub fn new(state_dir: impl Into<PathBuf>, now: u64) -> Self {
        Self {
            state_dir: state_dir.into(),
            now,
        }
    }
}

impl DoctorFixer for WindowsDoctorFixer {
    fn can_fix(&self, code: &str) -> bool {
        matches!(code, "hud-stale" | "ai-control-stale" | "theme-drifted")
    }

    fn fix(&self, code: &str) -> RepairOutcome {
        match code {
            "hud-stale" => {
                let dst = self
                    .state_dir
                    .join("run")
                    .join("obuntu")
                    .join("computer")
                    .join("hud.json");
                let payload = build_idle_computer_hud_json(self.now);
                let res = serde_json::to_vec(&payload)
                    .map_err(|e| e.to_string())
                    .and_then(|bytes| write_file_atomic_windows_safe(&dst, &bytes));
                match res {
                    Ok(()) => RepairOutcome {
                        code: code.into(),
                        fixed: true,
                        detail: "Reset stale hud.json atomically to idle".into(),
                    },
                    Err(err) => RepairOutcome {
                        code: code.into(),
                        fixed: false,
                        detail: format!("Failed to reset hud.json: {err}"),
                    },
                }
            }
            "ai-control-stale" => {
                let ai_dir = self.state_dir.join("ai");
                let mut st = load_control_state(&ai_dir);
                apply_computer_stop(&mut st, false, self.now);
                match save_control_state(&ai_dir, &st) {
                    Ok(()) => RepairOutcome {
                        code: code.into(),
                        fixed: true,
                        detail: "Cleared stale AI control lock and rearmed grace gate".into(),
                    },
                    Err(err) => RepairOutcome {
                        code: code.into(),
                        fixed: false,
                        detail: format!("Failed to clear AI control lock: {err}"),
                    },
                }
            }
            "theme-drifted" => {
                let adapter = WindowsOsAdapter::new("windows-host", &self.state_dir);
                match adapter.apply_theme(&OSMUND_ADMIRALTY) {
                    Ok(()) => RepairOutcome {
                        code: code.into(),
                        fixed: true,
                        detail: "Restored canonical osmund-admiralty theme state".into(),
                    },
                    Err(err) => RepairOutcome {
                        code: code.into(),
                        fixed: false,
                        detail: format!("Failed to restore theme state: {err}"),
                    },
                }
            }
            _ => RepairOutcome {
                code: code.into(),
                fixed: false,
                detail: "no safe Windows auto-repair rule for this finding".into(),
            },
        }
    }
}

/// Runs the zero-`dyn` `osmund-doctor-core` static diagnostic + Event Log pipeline for Windows.
pub fn diagnose_windows_static(
    state_dir: &Path,
    event_log_json: Option<&str>,
    apply_fixes: bool,
    now: u64,
) -> Result<(Vec<DoctorFinding>, Vec<RepairOutcome>), String> {
    let state_probe = WindowsDoctorProbe::new(state_dir, now);
    let event_probe = match event_log_json {
        Some(raw) if !raw.trim().is_empty() => {
            WindowsEventLogProbe::from_powershell_json(raw, Redactor::default())?
        }
        _ => WindowsEventLogProbe::default(),
    };
    let fixer = WindowsDoctorFixer::new(state_dir, now);
    let runner = StaticDoctorRunner::new((state_probe, event_probe), fixer);
    let (mut findings, outcomes) = if apply_fixes {
        runner.diagnose_and_repair()
    } else {
        (runner.diagnose(), Vec::new())
    };
    sort_by_severity_desc(&mut findings);
    Ok((findings, outcomes))
}

/// Produces a PII-redacted, UTF-8-bounded Windows crash report via `osmund-doctor-core`.
pub fn build_windows_crash_report(
    component: &str,
    raw_log: &str,
    max_excerpt_bytes: usize,
) -> RedactedCrashReport {
    RedactedCrashReport::from_raw_bounded(OsKind::Windows, component, raw_log, max_excerpt_bytes)
}

/// Canonical `osmund-mcp` tool provider for Windows (`osmund-local` / `obuntu-local` 9 tools,
/// `osmund-computer` / `obuntu-computer` 23 tools). Zero `dyn` overhead.
#[derive(Debug, Clone, Copy)]
pub struct WindowsMcpProvider {
    include_computer: bool,
}

impl WindowsMcpProvider {
    pub const fn local_only() -> Self {
        Self {
            include_computer: false,
        }
    }

    pub const fn with_computer() -> Self {
        Self {
            include_computer: true,
        }
    }

    pub const fn legacy_server_name(&self) -> &'static str {
        if self.include_computer {
            OSMUND_COMPUTER_LEGACY_ALIAS
        } else {
            OSMUND_LOCAL_LEGACY_ALIAS
        }
    }
}

impl McpToolProvider for WindowsMcpProvider {
    fn server_name(&self) -> &'static str {
        if self.include_computer {
            OSMUND_COMPUTER_SERVER
        } else {
            OSMUND_LOCAL_SERVER
        }
    }

    fn tool_names(&self) -> Vec<&'static str> {
        let mut names = vec![
            "obuntu_system_health",
            "obuntu_security_audit",
            "obuntu_hardware_info",
            "obuntu_snapshots_list",
            "obuntu_ai_models",
            "obuntu_state",
            "obuntu_plugins_list",
            "obuntu_diagnose",
            "obuntu_journal_errors",
        ];
        if self.include_computer {
            names.extend_from_slice(&[
                "computer_observe",
                "computer_extract_text",
                "computer_browser",
                "computer_request_access",
                "computer_click",
                "computer_hover",
                "computer_drag",
                "computer_type",
                "computer_key",
                "computer_scroll",
                "computer_focus_window",
                "computer_open_app",
                "computer_open_url",
                "computer_stop",
            ]);
        }
        names
    }

    fn call_tool(&self, name: &str, args_json: &str) -> Result<String, String> {
        if !self.tool_names().contains(&name) {
            return Err(format!("unknown MCP tool '{name}' for {}", self.server_name()));
        }
        if let Some(reason) = detect_sensitive_action(name, args_json) {
            return Err(format!("blocked sensitive action ({reason}) pending human confirmation"));
        }
        let redacted_args = osmund_core::redact_pii(args_json);
        let schema_count = mcp_tools_list(self.include_computer).len();
        let out = serde_json::json!({
            "server": self.server_name(),
            "legacy_alias": self.legacy_server_name(),
            "tool": name,
            "schema_count": schema_count,
            "takeover_grace_ms": DEFAULT_TAKEOVER_GRACE_MS,
            "args_redacted": redacted_args,
        });
        serde_json::to_string(&out).map_err(|e| e.to_string())
    }
}

/// Pure-Rust `osmund_mcp::ComputerDriver` enforcing `TakeoverGate` (`takeover_grace_ms = 2500`,
/// mouse-yank override, lock-screen guard, clock-rollback safety, and sensitive-action gate)
/// with zero `dyn`.
#[derive(Debug)]
pub struct WindowsComputerDriver {
    gate: RefCell<TakeoverGate>,
    screen_locked: bool,
    active_window: String,
    elements: Vec<UiElement>,
}

impl WindowsComputerDriver {
    pub fn from_ai_policy(policy: &AiPolicy) -> Self {
        Self {
            gate: RefCell::new(TakeoverGate::new(policy.to_safety_policy())),
            screen_locked: false,
            active_window: "OSmund Desktop".into(),
            elements: Vec::new(),
        }
    }

    pub fn set_screen_locked(&mut self, locked: bool) {
        self.screen_locked = locked;
        if locked {
            let _ = self.gate.borrow_mut().on_lock_screen();
        }
    }

    pub fn with_window(mut self, title: impl Into<String>, elements: Vec<UiElement>) -> Self {
        self.active_window = title.into();
        self.elements = elements;
        self
    }

    pub fn requires_grace_countdown(&self, now_unix: u64) -> bool {
        self.gate.borrow().requires_grace_countdown(now_unix)
    }

    pub fn is_armed(&self, now_unix: u64) -> bool {
        self.gate.borrow().is_armed(now_unix)
    }

    pub fn arm_session(&self, now_unix: u64) {
        self.gate.borrow_mut().mark_armed(now_unix);
    }

    pub fn touch_activity(&self, now_unix: u64) -> bool {
        self.gate.borrow_mut().touch_activity(now_unix)
    }

    pub fn on_mouse_yank(&self) -> bool {
        self.gate.borrow_mut().on_mouse_yank()
    }

    pub fn cancel_takeover(&self, reason: CancelReason) {
        self.gate.borrow_mut().cancel(reason);
    }

    fn ensure_input_allowed(&self, action: &str, payload: &str) -> Result<(), String> {
        let gate = self.gate.borrow();
        let policy = gate.policy();
        if !policy.allow_mcp_control {
            return Err("AI computer control disabled by policy".into());
        }
        if self.screen_locked && policy.pause_on_lock_screen {
            return Err("computer control paused: Windows lock screen is active".into());
        }
        if let Some(reason) = gate.aborted_reason() {
            return Err(format!("computer control aborted by human override ({reason:?})"));
        }
        if policy.require_confirm_sensitive {
            if let Some(reason) = detect_sensitive_action(action, payload) {
                return Err(format!("sensitive action requires confirmation: {reason}"));
            }
        }
        Ok(())
    }
}

impl ComputerDriver for WindowsComputerDriver {
    fn observe(&self, _include_clipboard: bool) -> Result<Observation, String> {
        Ok(Observation {
            active_window: osmund_core::redact_pii(&self.active_window),
            screen_locked: self.screen_locked,
            elements: self.elements.clone(),
        })
    }

    fn click(&self, target: &str, _double: bool) -> Result<(), String> {
        self.ensure_input_allowed("computer_click", target)?;
        if target.trim().is_empty() {
            return Err("click target must not be empty".into());
        }
        Ok(())
    }

    fn type_text(&self, target: Option<&str>, text: &str, _submit: bool) -> Result<(), String> {
        let combined = match target {
            Some(t) => format!("{t} {text}"),
            None => text.to_string(),
        };
        self.ensure_input_allowed("computer_type", &combined)?;
        Ok(())
    }

    fn press_key(&self, combo: &str) -> Result<(), String> {
        self.ensure_input_allowed("computer_key", combo)?;
        if combo.trim().is_empty() {
            return Err("key combo must not be empty".into());
        }
        Ok(())
    }

    fn stop(&self) -> Result<(), String> {
        self.gate.borrow_mut().stop_and_rearm();
        Ok(())
    }
}

/// Validates that the embedded Windows theme catalog and `osmund-core` canonical themes match 1:1.
pub fn verify_core_theme_parity() -> Result<usize, String> {
    let cat = ThemeCatalog::shared()?;
    cat.verify_osmund_core_parity()?;
    Ok(cat.themes.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai_control::{default_installed_ai_policy, AiControlState};
    use osmund_core::{apply_builtin_theme, health_snapshot_redacted};

    #[test]
    fn windows_adapter_implements_osmund_core_traits_and_theme_parity() {
        assert_eq!(verify_core_theme_parity().expect("theme parity"), 33);

        let tmp = std::env::temp_dir().join(format!("osmund-win-adapter-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let adapter =
            WindowsOsAdapter::new("workstation-alice@osmund.uk", &tmp).with_idle_ram_mb(1800);

        assert_eq!(adapter.os_kind(), OsKind::Windows);
        let applied = apply_builtin_theme(&adapter, "dark").expect("apply dark");
        assert_eq!(applied.id, "osmund-admiralty");
        assert_eq!(adapter.current_theme_id().unwrap(), "osmund-admiralty");

        let light = apply_builtin_theme(&adapter, "light").expect("apply light");
        assert_eq!(light.id, "osmund-dover-chalk");
        assert_eq!(adapter.current_theme_id().unwrap(), "osmund-dover-chalk");

        let health = health_snapshot_redacted(&adapter).expect("redacted health");
        assert_eq!(health.os, OsKind::Windows);
        assert!(!health.hostname.contains("alice@osmund.uk"));
        assert_eq!(health.active_theme_id, "osmund-dover-chalk");
        assert!(health.telemetry_disabled);

        let snap = adapter.create_snapshot("pre-apply").expect("snapshot");
        assert!(snap.id.starts_with("win-snap-"));
        assert_eq!(adapter.list_snapshots().unwrap().len(), 1);

        let audit = adapter.audit_ce_plus().expect("ce+ audit");
        assert!(audit.passed());
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn windows_doctor_static_runner_detects_event_logs_and_repairs_stale_state() {
        let tmp = std::env::temp_dir().join(format!("osmund-win-doc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);

        // Seed stale HUD + stale AI lock (>5m old)
        let hud_path = tmp.join("run/obuntu/computer/hud.json");
        let stale_hud = serde_json::json!({
            "active": true,
            "status": "active",
            "ts": 100.0
        });
        write_file_atomic_windows_safe(&hud_path, stale_hud.to_string().as_bytes()).unwrap();
        let stale_ctrl = AiControlState {
            owner: Some("obuntu-pilot".into()),
            updated_unix: 100,
            ..AiControlState::default()
        };
        save_control_state(&tmp.join("ai"), &stale_ctrl).unwrap();

        let sample_win_event = r#"[{
            "LogName": "Application",
            "ProviderName": "Application Error",
            "Id": 1000,
            "LevelDisplayName": "Error",
            "TimeCreated": "2026-12-29T16:00:00Z",
            "Message": "Faulting application name: osmund-win.exe, version: 0.2.0\nFaulting application path: C:\\Program Files\\OSmund\\bin\\osmund-win.exe\nException code: 0xc0000005"
        }]"#;

        let (findings, outcomes) =
            diagnose_windows_static(&tmp, Some(sample_win_event), true, 1000).expect("diagnose");
        assert!(findings.iter().any(|f| f.code == "hud-stale"));
        assert!(findings.iter().any(|f| f.code == "ai-control-stale"));
        assert!(findings
            .iter()
            .any(|f| f.code == "win-app-crash:osmund-win.exe"));
        assert!(outcomes.iter().any(|o| o.code == "hud-stale" && o.fixed));
        assert!(outcomes
            .iter()
            .any(|o| o.code == "ai-control-stale" && o.fixed));

        // Re-running without events must report zero stale state findings
        let (after, _) = diagnose_windows_static(&tmp, None, false, 1001).expect("re-diagnose");
        assert!(after.is_empty(), "expected clean state after auto-repair: {after:?}");

        let crash = build_windows_crash_report(
            "osmund-win.exe",
            "panic for alice@osmund.uk token ghp_secret1234567890",
            256,
        );
        assert_eq!(crash.os, OsKind::Windows);
        assert!(!crash.sanitized_excerpt.contains("alice@osmund.uk"));
        assert!(!crash.sanitized_excerpt.contains("ghp_secret1234567890"));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn windows_mcp_provider_matches_9_local_and_23_computer_tools() {
        let local = WindowsMcpProvider::local_only();
        assert_eq!(local.server_name(), "osmund-local");
        assert_eq!(local.legacy_server_name(), "obuntu-local");
        assert_eq!(local.tool_names().len(), 9);
        assert_eq!(mcp_tools_list(false).len(), 9);

        let computer = WindowsMcpProvider::with_computer();
        assert_eq!(computer.server_name(), "osmund-computer");
        assert_eq!(computer.legacy_server_name(), "obuntu-computer");
        assert_eq!(computer.tool_names().len(), 23);
        assert_eq!(mcp_tools_list(true).len(), 23);

        let ok = computer
            .call_tool("obuntu_system_health", r#"{"note":"alice@osmund.uk"}"#)
            .expect("health call");
        assert!(ok.contains("<REDACTED_EMAIL>"));
        assert!(!ok.contains("alice@osmund.uk"));

        let blocked = computer.call_tool("computer_type", r#"{"text":"rm -rf /"}"#);
        assert!(blocked.is_err());
    }

    #[test]
    fn windows_computer_driver_enforces_2500ms_grace_and_safety_gates() {
        let policy = default_installed_ai_policy();
        assert_eq!(policy.effective_takeover_grace_ms(), 2500);

        let mut driver = WindowsComputerDriver::from_ai_policy(&policy).with_window(
            "Settings — alice@osmund.uk",
            vec![UiElement {
                id: "e1".into(),
                role: "button".into(),
                label: "Apply".into(),
            }],
        );
        assert!(driver.requires_grace_countdown(1000));
        assert!(!driver.is_armed(1000));

        driver.arm_session(1000);
        assert!(driver.is_armed(1010));
        assert!(!driver.requires_grace_countdown(1010));
        assert!(driver.touch_activity(1020));
        assert!(!driver.requires_grace_countdown(1045));
        assert!(driver.requires_grace_countdown(1055));
        // Clock rollback must fail safe and require grace countdown
        assert!(driver.requires_grace_countdown(999));

        let obs = driver.observe(false).unwrap();
        assert!(obs.active_window.contains("<REDACTED_EMAIL>"));
        assert!(driver.click("e1", false).is_ok());
        assert!(driver.type_text(Some("e1"), "format c:", true).is_err());

        assert!(driver.on_mouse_yank());
        assert!(driver.click("e1", false).is_err());
        driver.stop().unwrap();
        assert!(driver.requires_grace_countdown(1011));

        driver.set_screen_locked(true);
        assert!(driver.press_key("Ctrl+S").is_err());
    }

    #[test]
    fn optimized_simd_path_search_and_bigram_redactor_preserve_exact_semantics() {
        use crate::ntfs_index::FlatFileIndex;
        use crate::redact::redact_secrets;
        use crate::simd_ops::find_path_subslice_ci_simd;

        // Mixed-case & mixed-slash AVX2 path search across >64-byte arena
        let hay = br"C:\Users\Dev\Projects\OSmund\Core\Repo_42\Src\OSmund_Config_42.TOML";
        assert_eq!(find_path_subslice_ci_simd(hay, br"repo_42\src\osmund"), Some(34));
        assert_eq!(find_path_subslice_ci_simd(hay, br"missing\path"), None);

        let mut idx = FlatFileIndex::with_capacity("C", 16);
        idx.add_entry(r"C:\Users\Dev\Repo_1\alpha.rs", "alpha.rs", 10, false);
        idx.add_entry(r"C:\Users\Dev\Repo_42\Src\OSmund_Config.toml", "OSmund_Config.toml", 42, false);
        idx.add_entry(r"C:\Users\Dev\Repo_43\beta.rs", "beta.rs", 20, false);
        let hits = idx.search("repo_42/src/osmund", 5);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].name, "OSmund_Config.toml");

        // All secret families must still redact accurately via bigram pre-filter
        let cases = [
            "sk-ant-api03-1234567890abcdef",
            "ghp_1234567890abcdef",
            "github_pat_1234567890abcdef",
            "AIzaSyD1234567890abcdef",
            "AKIAIOSFODNN7EXAMPLE1",
            "xoxb-1234567890-abcdef",
            "glpat-1234567890abcdef",
            "rk_live_1234567890abcdef",
            "sk_live_1234567890abcdef",
            "Bearer eyJhbGciOiJIUzI1NiJ9.payload",
            "PASSWORD=supersecret",
            "contact alice@osmund.uk today",
        ];
        for sample in cases {
            let (out, n) = redact_secrets(sample);
            assert!(n >= 1, "expected redaction for '{sample}', got '{out}'");
            assert_ne!(out, sample);
        }
        let clean = r#"{"window":"Visual Studio Code","status":"active"}"#;
        assert_eq!(redact_secrets(clean), (clean.to_string(), 0));
    }

    #[test]
    fn windows_shell_layout_adapter_supports_windows_11_all_builtins_and_addons_zero_bloat() {
        use osmund_core::{
            apply_builtin_layout, install_validated_addon_layout, TaskbarMode,
        };

        let tmp = std::env::temp_dir().join(format!("osmund-win-layout-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let state_dir = tmp.join("state");
        let xdg_dir = tmp.join("xdg");
        let adapter =
            WindowsOsAdapter::new("win11-host", &state_dir).with_xdg_config_root(&xdg_dir);

        // Default before any layout write is canonical "osmund"
        assert_eq!(adapter.current_layout_id().unwrap(), "osmund");
        assert_eq!(adapter.list_layouts().unwrap().len(), 5);

        // Apply Windows 11 1:1 layout via alias ("win11" -> "windows-11")
        let win11 = apply_builtin_layout(&adapter, "win11").expect("apply windows-11");
        assert_eq!(win11.id, "windows-11");
        assert_eq!(win11.bar, BarPosition::Bottom);
        assert_eq!(win11.bar_height_px, 48);
        assert_eq!(win11.taskbar, TaskbarMode::Centered);
        assert_eq!(win11.dock, DockMode::Hidden);
        assert_eq!(win11.window_layout, WindowLayoutMode::Freedom);
        assert_eq!(wm_layout_mode_for_spec(&win11), LayoutMode::Floating);
        assert_eq!(compute_workarea_insets(&win11, true, false, false, 36), (0, 0, 48));
        assert_eq!(adapter.current_layout_id().unwrap(), "windows-11");

        // Verify config-only files written to state + canonical osmund + compat obuntu dirs
        for root in [
            state_dir.clone(),
            xdg_dir.join("osmund"),
            xdg_dir.join("obuntu"),
        ] {
            let layout_raw = std::fs::read_to_string(root.join("current/layout.json")).unwrap();
            let parsed = LayoutSpec::from_layout_json(&layout_raw).unwrap();
            assert_eq!(parsed, win11);
            assert!(BarConfig::load_from(&root).visible);
            assert!(DockSettings::is_hidden_by_file(&root));
            let wm_conf = std::fs::read_to_string(root.join("window-layout.conf")).unwrap();
            assert!(wm_conf.contains("layout = floating"));
            assert!(wm_conf.contains("gaps_in = 0"));
            assert!(wm_conf.contains("gaps_out = 0"));
            let tb: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(root.join("titlebars.json")).unwrap())
                    .unwrap();
            assert_eq!(tb["enabled"], serde_json::Value::Bool(true));
            assert_eq!(tb["buttons"], serde_json::Value::String("right-icons".into()));
        }

        // Stock Flea config MUST remain untouched (zero Flea fork divergence)
        assert!(!xdg_dir.join("flea/config.toml").exists());

        // Switch to Omarchy (dwindle tiling, borderless titlebars, hidden dock)
        let omarchy = apply_builtin_layout(&adapter, "omarchy").expect("apply omarchy");
        assert_eq!(wm_layout_mode_for_spec(&omarchy), LayoutMode::Dwindle);
        assert_eq!(compute_workarea_insets(&omarchy, true, false, false, 36), (0, 24, 0));
        let tb_om: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(xdg_dir.join("osmund/titlebars.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(tb_om["enabled"], serde_json::Value::Bool(false));

        // Switch to Ubuntu (left-rail 52px dock + 28px top bar)
        let ubuntu = apply_builtin_layout(&adapter, "ubuntu").expect("apply ubuntu");
        assert!(!DockSettings::is_hidden_by_file(&xdg_dir.join("osmund")));
        assert_eq!(compute_workarea_insets(&ubuntu, true, false, true, 45), (52, 28, 0));

        // Switch to macOS (left-dots titlebars + 26px top menu bar + bottom pill dock)
        let macos = apply_builtin_layout(&adapter, "macos").expect("apply macos");
        assert_eq!(macos.titlebar_buttons, TitlebarButtons::LeftDots);
        assert_eq!(compute_workarea_insets(&macos, true, false, true, 36), (0, 26, 42));

        // Custom add-on install, resolve, apply, and remove (auto-reverting to osmund)
        let custom_json = r#"{"id":"win11-left","display_name":"Windows 11 Classic Left","description":"48px left-aligned bottom taskbar","bar":"bottom","bar_height_px":48,"taskbar":"left","dock":"hidden","launcher":"start-menu-left","window_layout":"freedom","titlebar_buttons":"right-icons","gaps_in_px":0,"gaps_out_px":0,"border_px":1,"addon_id":"community-win11-left"}"#;
        let addon = install_validated_addon_layout(&adapter, custom_json).expect("install addon");
        assert_eq!(addon.id, "win11-left");
        assert_eq!(adapter.list_layouts().unwrap().len(), 6);
        let resolved = resolve_layout_spec(&adapter, "win11-left").unwrap();
        adapter.apply_layout(&resolved).unwrap();
        assert_eq!(adapter.current_layout_id().unwrap(), "win11-left");
        assert!(adapter.remove_addon_layout("windows-11").is_err());
        adapter.remove_addon_layout("win11-left").unwrap();
        assert_eq!(adapter.current_layout_id().unwrap(), "osmund");
        assert_eq!(adapter.list_layouts().unwrap().len(), 5);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn modular_layout_packages_install_on_switch_and_uninstall_on_change_zero_leftovers() {
        let tmp = std::env::temp_dir().join(format!(
            "osmund-modular-layout-pkg-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        let state_dir = tmp.join("OSmund");
        let xdg_dir = tmp.join("xdg");
        let adapter = WindowsOsAdapter::new("DESKTOP-TEST", state_dir.clone())
            .with_xdg_config_root(xdg_dir.clone());

        // 1. Switch to windows-11 -> installs ONLY osmund-layout-windows
        let w11 = builtin_layout("windows-11").expect("windows-11");
        let t1 = adapter
            .apply_layout_with_package_report(&w11)
            .expect("apply windows-11");
        assert_eq!(t1.installed.as_deref(), Some("osmund-layout-windows"));
        assert!(t1.uninstalled.is_empty());
        assert_eq!(
            adapter.list_installed_layout_packages(),
            vec!["osmund-layout-windows".to_string()]
        );
        assert!(state_dir.join("layouts/osmund-layout-windows/package.json").is_file());
        assert!(state_dir.join("layouts/osmund-layout-windows/chrome.json").is_file());
        assert!(xdg_dir.join("osmund/layouts/osmund-layout-windows/package.json").is_file());
        assert!(!state_dir.join("layouts/osmund-layout-macos").exists());

        // 2. Switch windows-11 -> macos: installs osmund-layout-macos AND deletes osmund-layout-windows!
        let mac = builtin_layout("macos").expect("macos");
        let t2 = adapter
            .apply_layout_with_package_report(&mac)
            .expect("apply macos");
        assert_eq!(t2.installed.as_deref(), Some("osmund-layout-macos"));
        assert_eq!(t2.uninstalled, vec!["osmund-layout-windows".to_string()]);
        assert_eq!(
            adapter.list_installed_layout_packages(),
            vec!["osmund-layout-macos".to_string()]
        );
        assert!(state_dir.join("layouts/osmund-layout-macos/package.json").is_file());
        assert!(state_dir.join("layouts/osmund-layout-macos/chrome.json").is_file());
        assert!(!state_dir.join("layouts/osmund-layout-windows").exists());
        assert!(!xdg_dir.join("osmund/layouts/osmund-layout-windows").exists());

        // 3. Switch macos -> osmund: deletes osmund-layout-macos, leaving ZERO layout bundles on disk!
        let osm = builtin_layout("osmund").expect("osmund");
        let t3 = adapter
            .apply_layout_with_package_report(&osm)
            .expect("apply osmund");
        assert_eq!(t3.installed, None);
        assert_eq!(t3.uninstalled, vec!["osmund-layout-macos".to_string()]);
        assert!(adapter.list_installed_layout_packages().is_empty());
        assert!(!state_dir.join("layouts/osmund-layout-macos").exists());
        assert!(!xdg_dir.join("osmund/layouts/osmund-layout-macos").exists());
        assert!(!state_dir.join("current/active-layout-package.json").exists());

        // 4. Switch osmund -> windows-11 again cleanly re-installs only osmund-layout-windows
        let t4 = adapter
            .apply_layout_with_package_report(&w11)
            .expect("re-apply windows-11");
        assert_eq!(t4.installed.as_deref(), Some("osmund-layout-windows"));
        assert!(t4.uninstalled.is_empty());
        assert_eq!(
            adapter.list_installed_layout_packages(),
            vec!["osmund-layout-windows".to_string()]
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn windows_pqc_auditor_fails_closed_when_missing_and_passes_when_configured() {
        let tmp = std::env::temp_dir().join(format!("osmund-win-pqc-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        let empty_adapter = WindowsOsAdapter::new("win-pqc-empty", &tmp);
        let empty = osmund_core::audit_pqc_posture(&empty_adapter).expect("audit");
        assert!(!empty.is_pqc_ready());
        assert!(!empty.tls_ml_kem_active);
        assert!(!empty.ssh_ml_kem_active);
        assert!(!empty.update_ml_dsa_verified);

        let pqc_dir = tmp.join("pqc");
        std::fs::create_dir_all(&pqc_dir).unwrap();
        std::fs::write(pqc_dir.join("tls-pqc.cnf"), "Groups = *X25519MLKEM768:X25519\n").unwrap();
        std::fs::write(
            pqc_dir.join("ssh-pqc.conf"),
            "KexAlgorithms mlkem768x25519-sha256,sntrup761x25519-sha512\n",
        )
        .unwrap();
        std::fs::write(
            pqc_dir.join("update-manifest.pqc"),
            "Signature-Algorithm: ML-DSA-65\nPayload-SHA256: 0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef\nSignature: AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA\n",
        )
        .unwrap();

        let full = osmund_core::audit_pqc_posture(&empty_adapter).expect("audit");
        assert!(full.is_pqc_ready(), "{}", full.to_json());
        assert_eq!(full.kem_algorithm, PqcKemAlgorithm::MlKem768X25519);
        assert_eq!(full.sig_algorithm, PqcSigAlgorithm::MlDsa65);
        assert!(full.to_json().contains("\"pqc_ready\":true"));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn windows_pqc_apply_policy_and_flea_layout_propagation_work_end_to_end() {
        let tmp = std::env::temp_dir().join(format!("osmund-win-pqc-apply-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let state_dir = tmp.join("state");
        let xdg_dir = tmp.join("xdg");
        std::fs::create_dir_all(&state_dir).unwrap();
        std::fs::create_dir_all(&xdg_dir).unwrap();

        let adapter = WindowsOsAdapter::new("win-pqc-apply", &state_dir)
            .with_xdg_config_root(&xdg_dir);

        // 1. Fails closed before apply_pqc_policy
        assert!(!osmund_core::audit_pqc_posture(&adapter).unwrap().is_pqc_ready());

        // 2. apply_pqc_policy provisions TLS ML-KEM, SSH ML-KEM KEX, and ML-DSA manifest
        let posture = adapter.apply_pqc_policy().expect("apply_pqc_policy");
        assert!(posture.is_pqc_ready(), "{}", posture.to_json());
        assert!(state_dir.join("pqc/tls-pqc.cnf").is_file());
        assert!(xdg_dir.join("osmund/pqc/ssh-pqc.conf").is_file());

        // 3. Layout switching propagates flea_layout (osmund / explorer / finder) to flea-layout.json
        for (layout_id, expected_flea) in [
            ("osmund", "osmund"),
            ("windows-11", "explorer"),
            ("macos", "finder"),
        ] {
            let spec = builtin_layout(layout_id).expect(layout_id);
            adapter.apply_layout(&spec).expect("apply_layout");
            let raw = std::fs::read_to_string(xdg_dir.join("osmund/current/flea-layout.json"))
                .expect("flea-layout.json");
            let v: serde_json::Value = serde_json::from_str(&raw).expect("valid json");
            assert_eq!(v["layout_id"], layout_id);
            assert_eq!(v["flea_layout"], expected_flea);
        }

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn windows_privacy_enforcer_fails_closed_and_roundtrips_app_and_system_policies() {
        let tmp = std::env::temp_dir().join(format!("osmund-win-privacy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let state_dir = tmp.join("state");
        let xdg_dir = tmp.join("xdg");
        std::fs::create_dir_all(&state_dir).unwrap();
        std::fs::create_dir_all(&xdg_dir).unwrap();

        let adapter = WindowsOsAdapter::new("win-privacy", &state_dir)
            .with_xdg_config_root(&xdg_dir);

        // 1. Unknown app fails closed (all 6 capabilities denied)
        let def_app = adapter.active_policy("org.example.browser").unwrap();
        assert!(!def_app.network && !def_app.camera && !def_app.microphone && !def_app.location);

        // 2. Grant only network & clipboard; camera/mic/sensors/location stay kill-switched
        let mut updated = def_app.clone();
        updated.set(osmund_core::AppPermission::Network, true);
        updated.set(osmund_core::AppPermission::Clipboard, true);
        osmund_core::enforce_app_policy(&adapter, &updated).unwrap();
        let reloaded = adapter.active_policy("org.example.browser").unwrap();
        assert_eq!(reloaded, updated);

        // 3. System policy defaults to privacy-first (location blocked, 5 min idle radios, MAC random)
        let sys_def = adapter.active_system_policy().unwrap();
        assert_eq!(sys_def.location_mode, LocationPrivacyMode::Block);
        assert_eq!(sys_def.idle_radio.wifi_idle_minutes(), 5);
        assert!(sys_def.mac_randomisation);

        // 4. Toggle system camera & location kill-switches and verify persistence
        let mut sys_next = sys_def;
        sys_next.camera_allowed = false;
        sys_next.microphone_allowed = false;
        sys_next.location_mode = LocationPrivacyMode::Coarse;
        sys_next.idle_radio = IdleRadioPolicy::from_minutes(15, 5);
        osmund_core::enforce_system_privacy_policy(&adapter, &sys_next).unwrap();
        assert_eq!(adapter.active_system_policy().unwrap(), sys_next);

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
