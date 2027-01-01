use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const EMBEDDED_THEMES_JSON: &str = include_str!("../../../../windows/themes/themes.json");
static CACHED_THEME_CATALOG: OnceLock<Result<ThemeCatalog, String>> = OnceLock::new();

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ThemeColors {
    pub bg: String,
    pub surface: String,
    pub fg: String,
    pub muted: String,
    pub accent: String,
    pub accent2: String,
    pub border: String,
    pub red: String,
    pub green: String,
    pub yellow: String,
    pub cyan: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Theme {
    pub id: String,
    pub name: String,
    pub mode: String,
    pub colors: ThemeColors,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ThemeCatalog {
    pub default_theme: String,
    pub count: usize,
    pub themes: BTreeMap<String, Theme>,
}

impl ThemeCatalog {
    /// Returns a zero-allocation `OnceLock`-cached reference to the embedded 29-theme catalog.
    pub fn shared() -> Result<&'static Self, String> {
        CACHED_THEME_CATALOG
            .get_or_init(|| {
                serde_json::from_str(EMBEDDED_THEMES_JSON)
                    .map_err(|e| format!("invalid embedded themes.json: {e}"))
            })
            .as_ref()
            .map_err(Clone::clone)
    }

    pub fn embedded() -> Result<Self, String> {
        Self::shared().cloned()
    }

    pub fn get(&self, id: &str) -> Option<&Theme> {
        self.themes.get(id)
    }

    pub fn default_or_first(&self) -> Option<&Theme> {
        self.themes
            .get(&self.default_theme)
            .or_else(|| self.themes.values().next())
    }

    pub fn list_ids(&self) -> Vec<String> {
        self.themes.keys().cloned().collect()
    }

    /// Verifies that every built-in `osmund-core` canonical theme (`osmund-admiralty` and
    /// `osmund-dover-chalk`) is present in the Windows catalog with identical hex tokens.
    pub fn verify_osmund_core_parity(&self) -> Result<(), String> {
        for palette in osmund_core::builtin_osmund_themes() {
            let expected = Theme::from_osmund_palette(palette);
            let actual = self
                .get(palette.id)
                .ok_or_else(|| format!("missing canonical osmund-core theme '{}'", palette.id))?;
            if actual.colors != expected.colors || actual.mode != expected.mode {
                return Err(format!(
                    "theme '{}' drifted from osmund-core canonical palette",
                    palette.id
                ));
            }
        }
        Ok(())
    }
}

/// Parse `#rrggbb` into `(r, g, b)`.
pub fn parse_hex_rgb(hex: &str) -> Option<(u8, u8, u8)> {
    let h = hex.trim().trim_start_matches('#');
    if h.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&h[0..2], 16).ok()?;
    let g = u8::from_str_radix(&h[2..4], 16).ok()?;
    let b = u8::from_str_radix(&h[4..6], 16).ok()?;
    Some((r, g, b))
}

/// Win32 GDI `COLORREF` (`0x00BBGGRR`) used by `CreateSolidBrush`, `SetTextColor`, and `DWMWA_BORDER_COLOR`.
pub fn hex_to_colorref(hex: &str) -> u32 {
    let (r, g, b) = parse_hex_rgb(hex).unwrap_or((11, 14, 20));
    ((b as u32) << 16) | ((g as u32) << 8) | (r as u32)
}

/// Win32 DWM AccentColor DWORD (`0xAABBGGRR`).
pub fn hex_to_dwm_abgr(hex: &str) -> u32 {
    0xFF00_0000 | hex_to_colorref(hex)
}

/// Relative luminance (0.0..1.0) per WCAG 2.1.
pub fn relative_luminance(hex: &str) -> f64 {
    let (r, g, b) = parse_hex_rgb(hex).unwrap_or((0, 0, 0));
    let lin = |c: u8| {
        let s = c as f64 / 255.0;
        if s <= 0.03928 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b)
}

/// Returns high-contrast foreground `#ffffff` or `#0b0e14` for text placed on top of `fill_hex`.
pub fn on_color(fill_hex: &str) -> &'static str {
    if relative_luminance(fill_hex) > 0.36 {
        "#0b0e14"
    } else {
        "#ffffff"
    }
}

impl Theme {
    /// Converts a canonical `osmund_core::ThemePalette` into a Windows `Theme`.
    pub fn from_osmund_palette(p: &osmund_core::ThemePalette) -> Self {
        Self {
            id: p.id.to_string(),
            name: p.display_name.to_string(),
            mode: match p.appearance {
                osmund_core::ThemeAppearance::Dark => "dark".into(),
                osmund_core::ThemeAppearance::Light => "light".into(),
            },
            colors: ThemeColors {
                bg: p.bg.to_string(),
                surface: p.surface.to_string(),
                fg: p.fg.to_string(),
                muted: p.muted.to_string(),
                accent: p.accent.to_string(),
                accent2: p.accent2.to_string(),
                border: p.border.to_string(),
                red: p.red.to_string(),
                green: p.green.to_string(),
                yellow: p.yellow.to_string(),
                cyan: p.cyan.to_string(),
            },
        }
    }

    pub fn is_light(&self) -> bool {
        self.mode.eq_ignore_ascii_case("light")
    }

    /// Generates Obuntu's exact Flea 0.6.0 `colors.toml` (flat key format matching
    /// Linux `obuntu-theme-set` so `~/.config/flea/colors.toml` is identical on both OSes).
    pub fn to_flea_colors_toml(&self) -> String {
        let c = &self.colors;
        format!(
            "# Auto-generated by obuntu-theme-set ({id}); Flea reloads this live\n\
             background = \"{bg}\"\n\
             dark_background = \"{surface}\"\n\
             selection = \"{surface}\"\n\
             foreground = \"{fg}\"\n\
             bright_foreground = \"{fg}\"\n\
             dark_foreground = \"{muted}\"\n\
             muted = \"{muted}\"\n\
             accent = \"{accent}\"\n\
             accent2 = \"{accent2}\"\n\
             border = \"{border}\"\n\
             red = \"{red}\"\n\
             orange = \"{yellow}\"\n\
             yellow = \"{yellow}\"\n\
             green = \"{green}\"\n\
             cyan = \"{cyan}\"\n\
             blue = \"{accent}\"\n\
             magenta = \"{cyan}\"\n",
            id = self.id,
            bg = c.bg,
            surface = c.surface,
            fg = c.fg,
            muted = c.muted,
            accent = c.accent,
            accent2 = c.accent2,
            border = c.border,
            red = c.red,
            green = c.green,
            yellow = c.yellow,
            cyan = c.cyan,
        )
    }

    /// Generates Obuntu's exact `~/.config/obuntu/current/hyprland.conf` palette variables.
    pub fn to_hyprland_conf(&self) -> String {
        let c = &self.colors;
        fn strip(h: &str) -> &str {
            h.trim().trim_start_matches('#')
        }
        format!(
            "# Auto-generated by obuntu-theme-set ({id})\n\
             $ubu_bg = rgb({bg})\n\
             $ubu_surface = rgb({surface})\n\
             $ubu_fg = rgb({fg})\n\
             $ubu_muted = rgb({muted})\n\
             $ubu_accent = rgb({accent})\n\
             $ubu_accent2 = rgb({accent2})\n\
             $ubu_border_inactive = rgb({border})\n\
             $ubu_red = rgb({red})\n\
             $ubu_green = rgb({green})\n\
             $ubu_yellow = rgb({yellow})\n\
             $ubu_cyan = rgb({cyan})\n",
            id = self.id,
            bg = strip(&c.bg),
            surface = strip(&c.surface),
            fg = strip(&c.fg),
            muted = strip(&c.muted),
            accent = strip(&c.accent),
            accent2 = strip(&c.accent2),
            border = strip(&c.border),
            red = strip(&c.red),
            green = strip(&c.green),
            yellow = strip(&c.yellow),
            cyan = strip(&c.cyan),
        )
    }

    /// Generates Obuntu's Ghostty / Noctty / GhostWin theme config (`obuntu-theme.conf`).
    pub fn to_ghostty_theme_conf(&self) -> String {
        let c = &self.colors;
        let sel_fg = on_color(&c.accent);
        format!(
            "# Auto-generated by obuntu-win ({id}); Ghostty / Noctty / GhostWin theme\n\
             background = {bg}\n\
             foreground = {fg}\n\
             cursor-color = {accent}\n\
             cursor-text = {bg}\n\
             selection-background = {accent}\n\
             selection-foreground = {sel_fg}\n\
             font-family = JetBrainsMono Nerd Font\n\
             palette = 0={bg}\n\
             palette = 1={red}\n\
             palette = 2={green}\n\
             palette = 3={yellow}\n\
             palette = 4={accent}\n\
             palette = 5={accent2}\n\
             palette = 6={cyan}\n\
             palette = 7={fg}\n\
             palette = 8={muted}\n\
             palette = 9={red}\n\
             palette = 10={green}\n\
             palette = 11={yellow}\n\
             palette = 12={accent}\n\
             palette = 13={accent2}\n\
             palette = 14={cyan}\n\
             palette = 15={fg}\n",
            id = self.id,
            bg = c.bg,
            fg = c.fg,
            muted = c.muted,
            accent = c.accent,
            accent2 = c.accent2,
            red = c.red,
            green = c.green,
            yellow = c.yellow,
            cyan = c.cyan,
            sel_fg = sel_fg,
        )
    }

    /// Writes `obuntu-theme.conf` into a Ghostty config directory and ensures `config` includes it
    /// without overwriting custom user settings.
    pub fn sync_ghostty_dir(&self, ghostty_dir: &Path) -> Result<(), String> {
        std::fs::create_dir_all(ghostty_dir)
            .map_err(|e| format!("create {}: {e}", ghostty_dir.display()))?;
        std::fs::write(
            ghostty_dir.join("obuntu-theme.conf"),
            self.to_ghostty_theme_conf(),
        )
        .map_err(|e| format!("write obuntu-theme.conf: {e}"))?;
        let cfg_path = ghostty_dir.join("config");
        let include_line = "config-file = ?obuntu-theme.conf";
        let existing = std::fs::read_to_string(&cfg_path).unwrap_or_default();
        if !existing.lines().any(|l| l.trim() == include_line) {
            let mut next = existing;
            if !next.is_empty() && !next.ends_with('\n') {
                next.push('\n');
            }
            next.push_str("# Obuntu live theme include (managed by obuntu-win)\n");
            next.push_str(include_line);
            next.push('\n');
            std::fs::write(&cfg_path, next).map_err(|e| format!("write ghostty config: {e}"))?;
        }
        Ok(())
    }

    pub fn write_state_files(&self, state_dir: &Path, flea_dir: Option<&Path>) -> Result<(), String> {
        let shell_json = serde_json::to_string_pretty(self)
            .map_err(|e| format!("serialize theme: {e}"))?;
        let hypr_conf = self.to_hyprland_conf();
        let flea_toml = self.to_flea_colors_toml();
        let ghostty_conf = self.to_ghostty_theme_conf();

        let write_dir = |dir: &Path| -> Result<(), String> {
            std::fs::create_dir_all(dir)
                .map_err(|e| format!("failed to create {}: {e}", dir.display()))?;
            std::fs::write(dir.join("shell.json"), &shell_json)
                .map_err(|e| format!("write shell.json: {e}"))?;
            std::fs::write(dir.join("hyprland.conf"), &hypr_conf)
                .map_err(|e| format!("write hyprland.conf: {e}"))?;
            std::fs::write(dir.join("colors.toml"), &flea_toml)
                .map_err(|e| format!("write colors.toml: {e}"))?;
            std::fs::write(dir.join("ghostty.conf"), &ghostty_conf)
                .map_err(|e| format!("write ghostty.conf: {e}"))?;
            std::fs::write(dir.join("theme-id"), format!("{}\n", self.id))
                .map_err(|e| format!("write theme-id: {e}"))?;
            Ok(())
        };

        write_dir(state_dir)?;
        // Mirror into canonical `~/.config/osmund/current/` + legacy compat `~/.config/obuntu/current/`
        // and `~/.config/flea/colors.toml`
        for xdg_cur in [
            crate::obuntu_config::osmund_current_dir(),
            crate::obuntu_config::obuntu_current_dir(),
        ] {
            if xdg_cur != state_dir {
                let _ = write_dir(&xdg_cur);
            }
        }
        let xdg_flea = crate::obuntu_config::flea_config_dir();
        let _ = std::fs::create_dir_all(&xdg_flea);
        let _ = std::fs::write(xdg_flea.join("colors.toml"), &flea_toml);

        if let Some(fd) = flea_dir {
            std::fs::create_dir_all(fd)
                .map_err(|e| format!("failed to create {}: {e}", fd.display()))?;
            std::fs::write(fd.join("colors.toml"), &flea_toml)
                .map_err(|e| format!("write colors.toml: {e}"))?;
        }
        Ok(())
    }
}

/// Loads the currently active theme from `%LOCALAPPDATA%\OSmund\current\shell.json`,
/// `~/.config/osmund/current/shell.json`, or legacy `%LOCALAPPDATA%\Obuntu` / `~/.config/obuntu`
/// (newest file wins, falling back to the embedded `osmund-admiralty` default).
pub fn load_active_theme(state_dir: Option<&Path>) -> Theme {
    let mut candidates: Vec<PathBuf> = Vec::new();
    let mut push_unique = |p: PathBuf| {
        if !candidates.contains(&p) {
            candidates.push(p);
        }
    };
    if let Some(dir) = state_dir {
        push_unique(dir.join("shell.json"));
    }
    push_unique(canonical_state_root().join("current").join("shell.json"));
    push_unique(legacy_state_root().join("current").join("shell.json"));
    push_unique(crate::obuntu_config::osmund_current_dir().join("shell.json"));
    push_unique(crate::obuntu_config::obuntu_current_dir().join("shell.json"));

    // Prefer whichever existing shell.json was modified most recently
    let mut best: Option<(std::time::SystemTime, Theme)> = None;
    for p in candidates {
        if let Ok(raw) = std::fs::read_to_string(&p) {
            if let Ok(t) = serde_json::from_str::<Theme>(&raw) {
                let mtime = std::fs::metadata(&p)
                    .and_then(|m| m.modified())
                    .unwrap_or(std::time::UNIX_EPOCH);
                if best.as_ref().is_none_or(|(bt, _)| mtime >= *bt) {
                    best = Some((mtime, t));
                }
            }
        }
    }
    if let Some((_, t)) = best {
        return t;
    }
    ThemeCatalog::shared()
        .ok()
        .and_then(|c| c.default_or_first().cloned())
        .expect("embedded osmund-admiralty theme must exist")
}

/// Canonical OSmund Windows state directory (`%LOCALAPPDATA%\OSmund`).
pub fn canonical_state_root() -> PathBuf {
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        PathBuf::from(local).join("OSmund")
    } else if let Ok(home) = std::env::var("HOME") {
        PathBuf::from(home).join(".local/state/osmund-win")
    } else {
        PathBuf::from(".osmund-win")
    }
}

/// Legacy Obuntu Windows state directory (`%LOCALAPPDATA%\Obuntu`), kept strictly for
/// seamless migration and backward-compatible fallback on pre-existing installs.
pub fn legacy_state_root() -> PathBuf {
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        PathBuf::from(local).join("Obuntu")
    } else if let Ok(home) = std::env::var("HOME") {
        PathBuf::from(home).join(".local/state/obuntu-win")
    } else {
        PathBuf::from(".obuntu-win")
    }
}

/// Canonical system-wide OSmund ProgramData directory (`C:\ProgramData\OSmund`).
pub fn default_program_data_root() -> PathBuf {
    if let Ok(pd) = std::env::var("ProgramData") {
        PathBuf::from(pd).join("OSmund")
    } else {
        PathBuf::from(r"C:\ProgramData\OSmund")
    }
}

/// Legacy system-wide Obuntu ProgramData directory (`C:\ProgramData\Obuntu`), kept strictly as
/// compat fallback for pre-existing installs.
pub fn legacy_program_data_root() -> PathBuf {
    if let Ok(pd) = std::env::var("ProgramData") {
        PathBuf::from(pd).join("Obuntu")
    } else {
        PathBuf::from(r"C:\ProgramData\Obuntu")
    }
}

/// Resolves the active OSmund Windows state root:
/// prefers canonical `%LOCALAPPDATA%\OSmund` on all fresh or migrated installs, and falls back
/// seamlessly to `%LOCALAPPDATA%\Obuntu` ONLY when an unmigrated legacy install exists and
/// `%LOCALAPPDATA%\OSmund` has not been created yet.
pub fn default_state_root() -> PathBuf {
    let canonical = canonical_state_root();
    if canonical.is_dir() {
        return canonical;
    }
    let legacy = legacy_state_root();
    if legacy.is_dir() {
        return legacy;
    }
    canonical
}

/// Resolves the canonical OSmund / Obuntu Windows binary directory:
/// prefers Admin-owned `C:\Program Files\OSmund\bin` (or legacy `C:\Program Files\Obuntu\bin`)
/// when installed system-wide via Inno Setup / `winget` (read-only for non-admin users),
/// falling back to portable `%LOCALAPPDATA%\Obuntu\bin`.
pub fn default_bin_dir() -> PathBuf {
    if let Ok(pf) = std::env::var("ProgramFiles") {
        let osmund_bin = PathBuf::from(&pf).join("OSmund").join("bin");
        if osmund_bin.join("osmund-win.exe").is_file()
            || osmund_bin.join("obuntu-win.exe").is_file()
        {
            return osmund_bin;
        }
        // A per-user OSmund install is newer than anything left under the previous name.
        let user_bin = canonical_state_root().join("bin");
        if user_bin.join("osmund-win.exe").is_file() {
            return user_bin;
        }
        let legacy_bin = PathBuf::from(&pf).join("Obuntu").join("bin");
        if legacy_bin.join("osmund-win.exe").is_file()
            || legacy_bin.join("obuntu-win.exe").is_file()
        {
            return legacy_bin;
        }
    }
    default_state_root().join("bin")
}

/// Resolves a sibling executable next to the running binary, preferring `primary`
/// (e.g. `osmund-win.exe`) and falling back to `legacy` (e.g. `obuntu-win.exe`) for
/// seamless backward compatibility with existing installs.
pub fn resolve_sibling_exe(primary: &str, legacy: &str) -> PathBuf {
    if let Ok(cur) = std::env::current_exe() {
        if let Some(dir) = cur.parent() {
            let p = dir.join(primary);
            if p.is_file() {
                return p;
            }
            let l = dir.join(legacy);
            if l.is_file() {
                return l;
            }
        }
    }
    let bin = default_bin_dir();
    let p = bin.join(primary);
    if p.is_file() {
        return p;
    }
    let l = bin.join(legacy);
    if l.is_file() {
        return l;
    }
    PathBuf::from(primary)
}

/// Pure helper for [`find_flea_gui_exe`] so search precedence is deterministically unit-testable.
pub fn find_flea_gui_exe_in(candidates: &[PathBuf], path_env: Option<&str>) -> Option<PathBuf> {
    if let Some(hit) = candidates.iter().find(|p| p.is_file()) {
        return Some(hit.clone());
    }
    if let Some(raw_path) = path_env {
        for dir in std::env::split_paths(raw_path) {
            let cand = dir.join("flea-gui.exe");
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    None
}

/// Discovers the real GPUI Flea file manager (`flea-gui.exe`) across canonical
/// OSmund / Flea install locations, always preferring user-updated
/// `%LOCALAPPDATA%\OSmund\bin\flea-gui.exe` and standalone `%LOCALAPPDATA%\Flea\flea-gui.exe`
/// over older system-wide installs or the lightweight fallback stub.
///
/// Resolution order:
/// 1. `%LOCALAPPDATA%\OSmund\bin\flea-gui.exe`
/// 2. `%LOCALAPPDATA%\Flea\flea-gui.exe`
/// 3. Sibling `flea-gui.exe` next to the running executable
/// 4. `%LOCALAPPDATA%\Obuntu\bin\flea-gui.exe` (legacy compat)
/// 5. `C:\Program Files\OSmund\bin\flea-gui.exe`
/// 6. `C:\Program Files\Obuntu\bin\flea-gui.exe`
/// 7. `flea-gui.exe` on `PATH`
pub fn find_flea_gui_exe() -> Option<PathBuf> {
    let mut candidates = Vec::with_capacity(6);
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        let local_root = PathBuf::from(&local);
        candidates.push(local_root.join("OSmund").join("bin").join("flea-gui.exe"));
        candidates.push(local_root.join("Flea").join("flea-gui.exe"));
    }
    if let Ok(cur) = std::env::current_exe() {
        if let Some(dir) = cur.parent() {
            candidates.push(dir.join("flea-gui.exe"));
        }
    }
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        candidates.push(PathBuf::from(local).join("Obuntu").join("bin").join("flea-gui.exe"));
    }
    if let Ok(pf) = std::env::var("ProgramFiles") {
        let pf_root = PathBuf::from(pf);
        candidates.push(pf_root.join("OSmund").join("bin").join("flea-gui.exe"));
        candidates.push(pf_root.join("Obuntu").join("bin").join("flea-gui.exe"));
    }
    let path_env = std::env::var("PATH").ok();
    find_flea_gui_exe_in(&candidates, path_env.as_deref())
}

/// Resolves the best available file manager executable for interactive GUI launches:
/// always prefers the real GPUI `flea-gui.exe` via [`find_flea_gui_exe()`], falling back
/// to `osmund-win-files.exe` ONLY if `flea-gui.exe` does not exist anywhere.
pub fn resolve_files_gui_exe() -> PathBuf {
    if let Some(flea) = find_flea_gui_exe() {
        return flea;
    }
    let local_stub = canonical_state_root().join("bin").join("osmund-win-files.exe");
    if local_stub.is_file() {
        return local_stub;
    }
    resolve_sibling_exe("osmund-win-files.exe", "obuntu-win-files.exe")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn find_flea_gui_prefers_osmund_local_over_system_and_falls_back_to_path() {
        let root = std::env::temp_dir().join(format!("osmund-flea-find-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let osmund_bin = root.join("OSmund").join("bin");
        let flea_dir = root.join("Flea");
        let prog_files = root.join("ProgramFiles").join("Obuntu").join("bin");
        let path_dir = root.join("PathBin");
        for d in [&osmund_bin, &flea_dir, &prog_files, &path_dir] {
            std::fs::create_dir_all(d).unwrap();
        }
        let sys_flea = prog_files.join("flea-gui.exe");
        let standalone_flea = flea_dir.join("flea-gui.exe");
        let local_flea = osmund_bin.join("flea-gui.exe");
        let path_flea = path_dir.join("flea-gui.exe");

        // 1. Only on PATH
        std::fs::write(&path_flea, b"path").unwrap();
        let path_str = path_dir.display().to_string();
        assert_eq!(
            find_flea_gui_exe_in(&[local_flea.clone(), standalone_flea.clone(), sys_flea.clone()], Some(&path_str)),
            Some(path_flea.clone())
        );

        // 2. Program Files beats PATH
        std::fs::write(&sys_flea, b"sys").unwrap();
        assert_eq!(
            find_flea_gui_exe_in(&[local_flea.clone(), standalone_flea.clone(), sys_flea.clone()], Some(&path_str)),
            Some(sys_flea.clone())
        );

        // 3. Standalone %LOCALAPPDATA%\Flea beats Program Files
        std::fs::write(&standalone_flea, b"standalone").unwrap();
        assert_eq!(
            find_flea_gui_exe_in(&[local_flea.clone(), standalone_flea.clone(), sys_flea.clone()], Some(&path_str)),
            Some(standalone_flea.clone())
        );

        // 4. Canonical %LOCALAPPDATA%\OSmund\bin beats all others
        std::fs::write(&local_flea, b"osmund").unwrap();
        assert_eq!(
            find_flea_gui_exe_in(&[local_flea.clone(), standalone_flea.clone(), sys_flea.clone()], Some(&path_str)),
            Some(local_flea)
        );

        let _ = std::fs::remove_dir_all(&root);
    }
}
