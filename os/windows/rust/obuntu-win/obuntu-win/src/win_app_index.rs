//! Fast native Windows Installed App Indexer & Zero-Flash Launcher.
//!
//! Indexes ALL installed Windows applications without spawning PowerShell:
//! 1. Start Menu `.lnk` & `.url` (`%ProgramData%` + `%APPDATA%`)
//! 2. UWP / MSIX / Store Apps (`shell:AppsFolder` AUMIDs via `AppModel\Repository\Packages` + `AppxManifest.xml`)
//! 3. Registry `App Paths` (`HKLM` + `HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths`)
//! 4. `%LOCALAPPDATA%\Programs` (VS Code, Cursor, T3 Code, Zen, Discord, Obsidian, etc.)
//! 5. Desktop & Taskbar Pinned shortcuts (`%USERPROFILE%\Desktop`, `%PUBLIC%\Desktop`, TaskBar pinned)
//! 6. Well-known GUI / developer executables on `PATH`
//!
//! Writes atomically to `%LOCALAPPDATA%\OSmund\current\installed-apps.json` and mirrors
//! to `%USERPROFILE%\.config\osmund\installed-apps.json` so both `osmund-win-shell.exe`
//! and shared Quickshell `MenuOverlay.qml` load all installed apps in <1 ms.

#![cfg(windows)]

use obuntu_win_core::launcher::{
    canonical_app_index_paths, deduplicate_and_filter_apps, is_noise_app_name, load_app_index,
    load_frecency, normalize_app_key, parse_appx_manifest_apps, save_app_index, save_frecency,
    AppIndexSource, AppLaunchKind, IndexedApp, InstalledAppIndex, INSTALLED_APPS_SCHEMA,
};
use obuntu_win_core::theme::default_state_root;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER,
    HKEY_LOCAL_MACHINE, KEY_READ, REG_EXPAND_SZ, REG_SZ,
};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOW;

const STALE_CACHE_SECS: u64 = 300;

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn read_reg_sz(hkey: HKEY, value_name: Option<&str>) -> Option<String> {
    let name_w = value_name.map(to_wide);
    let name_ptr = name_w
        .as_ref()
        .map(|v| v.as_ptr())
        .unwrap_or(std::ptr::null());
    let mut ty: u32 = 0;
    let mut size: u32 = 0;
    let rc = unsafe {
        RegQueryValueExW(
            hkey,
            name_ptr,
            std::ptr::null_mut(),
            &mut ty,
            std::ptr::null_mut(),
            &mut size,
        )
    };
    if rc != 0 || size == 0 || (ty != REG_SZ && ty != REG_EXPAND_SZ) {
        return None;
    }
    let mut buf = vec![0u16; (size as usize / 2) + 1];
    let rc2 = unsafe {
        RegQueryValueExW(
            hkey,
            name_ptr,
            std::ptr::null_mut(),
            &mut ty,
            buf.as_mut_ptr() as *mut u8,
            &mut size,
        )
    };
    if rc2 != 0 {
        return None;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let s = String::from_utf16_lossy(&buf[..len]).trim().to_string();
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

fn enum_subkeys(root: HKEY, subkey: &str) -> Vec<String> {
    let mut out = Vec::new();
    let sub_w = to_wide(subkey);
    let mut hkey: HKEY = std::ptr::null_mut();
    if unsafe { RegOpenKeyExW(root, sub_w.as_ptr(), 0, KEY_READ, &mut hkey) } != 0 {
        return out;
    }
    let mut idx = 0u32;
    let mut buf = [0u16; 512];
    loop {
        let mut len = buf.len() as u32;
        let rc = unsafe {
            RegEnumKeyExW(
                hkey,
                idx,
                buf.as_mut_ptr(),
                &mut len,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        if rc != 0 {
            break;
        }
        let name = String::from_utf16_lossy(&buf[..len as usize]);
        if !name.is_empty() {
            out.push(name);
        }
        idx += 1;
    }
    unsafe { RegCloseKey(hkey) };
    out
}

fn collect_shortcuts_recursive(
    dir: &Path,
    source: AppIndexSource,
    max_depth: usize,
    depth: usize,
    out: &mut Vec<IndexedApp>,
) {
    if depth > max_depth {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_shortcuts_recursive(&path, source, max_depth, depth + 1, out);
            continue;
        }
        let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
            continue;
        };
        if !ext.eq_ignore_ascii_case("lnk") && !ext.eq_ignore_ascii_case("url") {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let exec = path.display().to_string();
        if is_noise_app_name(stem, &exec) {
            continue;
        }
        let folder_hint = path
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_string();
        let mut keywords = Vec::new();
        if !folder_hint.is_empty() && !folder_hint.eq_ignore_ascii_case("Programs") {
            keywords.push(folder_hint);
        }
        out.push(IndexedApp {
            id: format!("win.shortcut.{}", normalize_app_key(stem)),
            name: stem.to_string(),
            exec,
            launch_kind: AppLaunchKind::File,
            source,
            subtitle: source.label().into(),
            icon: String::new(),
            keywords,
            category: "App".into(),
        });
    }
}

/// 1. Start Menu `.lnk` & `.url` (All Users + Current User).
fn scan_start_menu(out: &mut Vec<IndexedApp>) {
    if let Ok(pd) = std::env::var("ProgramData") {
        collect_shortcuts_recursive(
            &PathBuf::from(pd).join(r"Microsoft\Windows\Start Menu\Programs"),
            AppIndexSource::StartMenu,
            4,
            0,
            out,
        );
    }
    if let Ok(ad) = std::env::var("APPDATA") {
        collect_shortcuts_recursive(
            &PathBuf::from(ad).join(r"Microsoft\Windows\Start Menu\Programs"),
            AppIndexSource::StartMenu,
            4,
            0,
            out,
        );
    }
}

/// 2. UWP / MSIX / Store apps via `AppModel\Repository\Packages` + `AppxManifest.xml`.
fn scan_uwp_apps(out: &mut Vec<IndexedApp>) {
    let base = r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages";
    for pkg_full in enum_subkeys(HKEY_CURRENT_USER, base) {
        let key_path = format!(r"{base}\{pkg_full}");
        let key_w = to_wide(&key_path);
        let mut hkey: HKEY = std::ptr::null_mut();
        if unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, key_w.as_ptr(), 0, KEY_READ, &mut hkey) } != 0
        {
            continue;
        }
        let root_folder = read_reg_sz(hkey, Some("PackageRootFolder"));
        let family_name = read_reg_sz(hkey, Some("PackageFamilyName")).or_else(|| {
            // PackageFullName format: Name_Version_Arch_ResourceId_PublisherId -> Family = Name_PublisherId
            let parts: Vec<&str> = pkg_full.split('_').collect();
            if parts.len() >= 5 {
                Some(format!("{}_{}", parts[0], parts[parts.len() - 1]))
            } else {
                None
            }
        });
        unsafe { RegCloseKey(hkey) };

        let (Some(root_dir), Some(family)) = (root_folder, family_name) else {
            continue;
        };
        let manifest_path = Path::new(&root_dir).join("AppxManifest.xml");
        let Ok(xml) = std::fs::read_to_string(&manifest_path) else {
            continue;
        };
        for (display_name, aumid) in parse_appx_manifest_apps(&xml, &family) {
            if is_noise_app_name(&display_name, &aumid) {
                continue;
            }
            out.push(IndexedApp {
                id: format!("win.aumid.{}", aumid.to_ascii_lowercase()),
                name: display_name,
                exec: format!("aumid:{aumid}"),
                launch_kind: AppLaunchKind::Aumid,
                source: AppIndexSource::AppsFolder,
                subtitle: "Microsoft Store / MSIX App".into(),
                icon: String::new(),
                keywords: vec![family.clone()],
                category: "App".into(),
            });
        }
    }
}

/// 3. Registry `App Paths` (`HKLM` & `HKCU`).
fn scan_app_paths(out: &mut Vec<IndexedApp>) {
    let subkey = r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths";
    for hive in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        for exe_key in enum_subkeys(hive, subkey) {
            let full = format!(r"{subkey}\{exe_key}");
            let full_w = to_wide(&full);
            let mut hkey: HKEY = std::ptr::null_mut();
            if unsafe { RegOpenKeyExW(hive, full_w.as_ptr(), 0, KEY_READ, &mut hkey) } != 0 {
                continue;
            }
            let raw_path = read_reg_sz(hkey, None);
            unsafe { RegCloseKey(hkey) };

            let Some(raw) = raw_path else {
                continue;
            };
            let cleaned = raw.trim().trim_matches('"').to_string();
            let p = Path::new(&cleaned);
            if !p.is_file() {
                continue;
            }
            let stem = Path::new(&exe_key)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or(&exe_key);
            if is_noise_app_name(stem, &cleaned) {
                continue;
            }
            let friendly = prettify_exe_stem(stem);
            out.push(IndexedApp {
                id: format!("win.apppath.{}", normalize_app_key(&friendly)),
                name: friendly,
                exec: cleaned,
                launch_kind: AppLaunchKind::File,
                source: AppIndexSource::AppPaths,
                subtitle: "Installed App".into(),
                icon: String::new(),
                keywords: vec![stem.to_ascii_lowercase()],
                category: "App".into(),
            });
        }
    }
}

/// 4. `%LOCALAPPDATA%\Programs` (VS Code, Cursor, T3 Code, Zen, Discord, Obsidian, etc.).
fn scan_local_programs(out: &mut Vec<IndexedApp>) {
    let Ok(local) = std::env::var("LOCALAPPDATA") else {
        return;
    };
    let root = PathBuf::from(&local).join("Programs");
    scan_programs_dir(&root, 0, out);

    // Also check Squirrel/Electron user apps directly in %LOCALAPPDATA% (e.g. Discord, Slack, Postman)
    for app_folder in ["Discord", "slack", "Postman", "Obsidian", "T3Code", "Cursor", "Zen"] {
        let dir = PathBuf::from(&local).join(app_folder);
        if dir.is_dir() {
            scan_programs_dir(&dir, 1, out);
        }
    }
}

fn scan_programs_dir(dir: &Path, depth: usize, out: &mut Vec<IndexedApp>) {
    if depth > 2 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            let name_l = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if matches!(
                name_l.as_str(),
                "resources" | "locales" | "swiftshader" | "node_modules" | "bin" | "lib" | "cache"
            ) {
                continue;
            }
            scan_programs_dir(&path, depth + 1, out);
            continue;
        }
        let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
            continue;
        };
        if !ext.eq_ignore_ascii_case("exe") && !ext.eq_ignore_ascii_case("lnk") {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let exec = path.display().to_string();
        if is_noise_app_name(stem, &exec) {
            continue;
        }
        let friendly = prettify_exe_stem(stem);
        let parent_hint = path
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_string();
        let mut keywords = vec![stem.to_ascii_lowercase()];
        if !parent_hint.is_empty() && !parent_hint.eq_ignore_ascii_case("Programs") {
            keywords.push(parent_hint);
        }
        out.push(IndexedApp {
            id: format!("win.local.{}", normalize_app_key(&friendly)),
            name: friendly,
            exec,
            launch_kind: AppLaunchKind::File,
            source: AppIndexSource::LocalPrograms,
            subtitle: "User Program".into(),
            icon: String::new(),
            keywords,
            category: "App".into(),
        });
    }
}

/// 5. Desktop & Taskbar Pinned shortcuts.
fn scan_desktop_and_pinned(out: &mut Vec<IndexedApp>) {
    if let Ok(up) = std::env::var("USERPROFILE") {
        collect_shortcuts_recursive(
            &PathBuf::from(up).join("Desktop"),
            AppIndexSource::Desktop,
            1,
            0,
            out,
        );
    }
    if let Ok(pub_dir) = std::env::var("PUBLIC") {
        collect_shortcuts_recursive(
            &PathBuf::from(pub_dir).join("Desktop"),
            AppIndexSource::Desktop,
            1,
            0,
            out,
        );
    }
    if let Ok(ad) = std::env::var("APPDATA") {
        collect_shortcuts_recursive(
            &PathBuf::from(ad).join(r"Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar"),
            AppIndexSource::Desktop,
            1,
            0,
            out,
        );
    }
}

/// 6. Well-known GUI/developer executables on `PATH`.
fn scan_path_gui_tools(out: &mut Vec<IndexedApp>) {
    const KNOWN_PATH_APPS: &[(&str, &str)] = &[
        ("code.exe", "Visual Studio Code"),
        ("cursor.exe", "Cursor"),
        ("wt.exe", "Windows Terminal"),
        ("flea-gui.exe", "Flea Files"),
        ("zen.exe", "Zen Browser"),
        ("firefox.exe", "Firefox"),
        ("brave.exe", "Brave Browser"),
        ("chrome.exe", "Google Chrome"),
        ("wezterm-gui.exe", "WezTerm"),
        ("alacritty.exe", "Alacritty"),
        ("zed.exe", "Zed"),
        ("nvim-qt.exe", "Neovim Qt"),
    ];
    let wanted: HashSet<&str> = KNOWN_PATH_APPS.iter().map(|(e, _)| *e).collect();
    let Ok(path_var) = std::env::var("PATH") else {
        return;
    };
    for dir in std::env::split_paths(&path_var) {
        if !dir.is_dir() {
            continue;
        }
        for &(exe, label) in KNOWN_PATH_APPS {
            if !wanted.contains(exe) {
                continue;
            }
            let full = dir.join(exe);
            if full.is_file() {
                out.push(IndexedApp {
                    id: format!("win.path.{}", normalize_app_key(label)),
                    name: label.to_string(),
                    exec: full.display().to_string(),
                    launch_kind: AppLaunchKind::File,
                    source: AppIndexSource::PathBin,
                    subtitle: "Installed App".into(),
                    icon: String::new(),
                    keywords: vec![exe.trim_end_matches(".exe").to_string()],
                    category: "App".into(),
                });
            }
        }
    }
}

fn prettify_exe_stem(stem: &str) -> String {
    match stem.to_ascii_lowercase().as_str() {
        "code" => "Visual Studio Code".into(),
        "wt" => "Windows Terminal".into(),
        "zen" => "Zen Browser".into(),
        "firefox" => "Firefox".into(),
        "brave" => "Brave Browser".into(),
        "chrome" => "Google Chrome".into(),
        "msedge" => "Microsoft Edge".into(),
        "winword" => "Microsoft Word".into(),
        "excel" => "Microsoft Excel".into(),
        "powerpnt" => "Microsoft PowerPoint".into(),
        "mspaint" => "Paint".into(),
        "notepad++" => "Notepad++".into(),
        "t3" | "t3-code" | "t3code" => "T3 Code".into(),
        "flea-gui" => "Flea Files".into(),
        _ => {
            let mut chars = stem.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
                None => String::new(),
            }
        }
    }
}

/// Scans all 6 Windows app sources, filters noise, deduplicates by priority,
/// and atomically writes `installed-apps.json` to both OSmund state root & `~/.config/osmund/`.
pub fn build_and_save_app_index() -> InstalledAppIndex {
    let mut raw = Vec::with_capacity(256);
    scan_start_menu(&mut raw);
    scan_uwp_apps(&mut raw);
    scan_app_paths(&mut raw);
    scan_local_programs(&mut raw);
    scan_desktop_and_pinned(&mut raw);
    scan_path_gui_tools(&mut raw);

    let apps = deduplicate_and_filter_apps(raw);
    let index = InstalledAppIndex {
        schema: INSTALLED_APPS_SCHEMA.into(),
        updated_unix: now_unix(),
        apps,
    };

    let state_root = default_state_root();
    for path in canonical_app_index_paths(&state_root) {
        let _ = save_app_index(&path, &index);
    }
    index
}

/// Returns the cached `InstalledAppIndex` immediately (<1 ms) if fresh; otherwise refreshes synchronously
/// when `force_refresh` is true or cache is missing.
pub fn load_or_build_app_index(force_refresh: bool) -> InstalledAppIndex {
    let state_root = default_state_root();
    let paths = canonical_app_index_paths(&state_root);
    if !force_refresh {
        if let Some(first) = paths.first() {
            if let Some(cached) = load_app_index(first) {
                if !cached.apps.is_empty() {
                    // Ensure QML mirror exists too
                    if let Some(qml_mirror) = paths.get(1) {
                        if !qml_mirror.is_file() {
                            let _ = save_app_index(qml_mirror, &cached);
                        }
                    }
                    // Refresh asynchronously in background if stale
                    if now_unix().saturating_sub(cached.updated_unix) > STALE_CACHE_SECS {
                        spawn_async_app_index_refresh();
                    }
                    return cached;
                }
            }
        }
    }
    build_and_save_app_index()
}

/// Spawns a detached background thread to refresh `installed-apps.json` without blocking UI.
pub fn spawn_async_app_index_refresh() {
    let _ = std::thread::Builder::new()
        .name("osmund-app-index".into())
        .spawn(|| {
            let _ = build_and_save_app_index();
        });
}

/// Launches an indexed Windows app (`.lnk`, `.exe`, `.url`, or `aumid:<AUMID>` / `shell:AppsFolder\<AUMID>`)
/// with zero console flash via `ShellExecuteW` and records launch frecency.
pub fn launch_app_target(target: &str) -> Result<(), String> {
    let trimmed = target.trim();
    if trimmed.is_empty() {
        return Err("empty app target".into());
    }
    let (shell_target, frecency_key) = if let Some(aumid) = trimmed.strip_prefix("aumid:") {
        (
            format!(r"shell:AppsFolder\{aumid}"),
            format!("aumid:{}", aumid.to_ascii_lowercase()),
        )
    } else if trimmed
        .to_ascii_lowercase()
        .starts_with(r"shell:appsfolder\")
    {
        let aumid = &trimmed[r"shell:AppsFolder\".len()..];
        (
            trimmed.to_string(),
            format!("aumid:{}", aumid.to_ascii_lowercase()),
        )
    } else {
        (
            trimmed.to_string(),
            format!("file:{}", trimmed.to_ascii_lowercase()),
        )
    };

    let op_w = to_wide("open");
    let target_w = to_wide(&shell_target);
    let rc = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            op_w.as_ptr(),
            target_w.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOW,
        )
    } as isize;
    if rc <= 32 {
        return Err(format!("ShellExecuteW failed for '{shell_target}' (code {rc})"));
    }

    // Record frecency atomically (best-effort)
    let freq_path = default_state_root()
        .join("current")
        .join("launcher-frecency.json");
    let mut freq = load_frecency(&freq_path);
    freq.record_launch(&frecency_key, now_unix());
    let _ = save_frecency(&freq_path, &freq);
    Ok(())
}
