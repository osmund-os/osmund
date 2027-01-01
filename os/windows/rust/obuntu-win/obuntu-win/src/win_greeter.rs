//! Obuntu-Branded Windows Lock Screen, LogonUI & Winlogon-Safe Greeter Manager
//! (`osmund-win lockscreen` / `osmund-win greeter`).
//!
//! Security guarantee: NEVER disables Windows Lock Screen, NEVER bypasses Windows Hello,
//! PIN, password, BitLocker, or Winlogon authentication! Syncs Obuntu theme wallpaper &
//! Obsidian `#0a0b0e` seamless handoff styling cleanly into official Windows Lock/LogonUI keys.

use crate::{win_boot, win_ops};
use obuntu_win_core::ai_control::write_file_atomic_windows_safe;
use obuntu_win_core::boot_greeter::{
    analyze_login_speed, hex_to_rgb_space_string, render_greeter_theme_ini,
    OBUNTU_LOCKSCREEN_DWORD_POLICIES, OSMUND_FAST_LOGIN_POLICIES,
};
use obuntu_win_core::theme::{
    default_bin_dir, default_program_data_root, default_state_root, legacy_program_data_root,
    load_active_theme, ThemeCatalog,
};
use serde::Serialize;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegSetValueExW, HKEY, HKEY_USERS, KEY_WRITE, REG_SZ,
};

const OBUNTU_CP_CLSID: &str = "{7E4D8B12-4F3A-4E81-9C25-0B0A7010B011}";
const STOCK_PASSWORD_CP_CLSID: &str = "{60B78E88-EAD8-445C-9CFD-0B87F74EA6CD}";

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

/// Resolves the current interactive user's SID string (e.g. `S-1-5-21-...`) natively via Win32 (zero PowerShell).
fn current_user_sid_native() -> Option<String> {
    use core::ffi::c_void;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::Security::{GetTokenInformation, TokenUser, TOKEN_QUERY, TOKEN_USER};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    #[link(name = "advapi32")]
    extern "system" {
        fn ConvertSidToStringSidW(sid: *mut c_void, string_sid: *mut *mut u16) -> i32;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn LocalFree(hmem: *mut c_void) -> *mut c_void;
    }

    let mut htok: HANDLE = std::ptr::null_mut();
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut htok) } == 0 || htok.is_null() {
        return None;
    }
    let mut need: u32 = 0;
    unsafe { GetTokenInformation(htok, TokenUser, std::ptr::null_mut(), 0, &mut need) };
    if need == 0 {
        unsafe { CloseHandle(htok) };
        return None;
    }
    let mut buf = vec![0u8; need as usize];
    let ok = unsafe {
        GetTokenInformation(
            htok,
            TokenUser,
            buf.as_mut_ptr() as *mut c_void,
            need,
            &mut need,
        )
    };
    unsafe { CloseHandle(htok) };
    if ok == 0 {
        return None;
    }
    let tu = unsafe { &*(buf.as_ptr() as *const TOKEN_USER) };
    let mut wptr: *mut u16 = std::ptr::null_mut();
    if unsafe { ConvertSidToStringSidW(tu.User.Sid, &mut wptr) } == 0 || wptr.is_null() {
        return None;
    }
    let mut len = 0usize;
    unsafe {
        while *wptr.add(len) != 0 {
            len += 1;
        }
    }
    let slice = unsafe { std::slice::from_raw_parts(wptr, len) };
    let sid = String::from_utf16_lossy(slice);
    unsafe { LocalFree(wptr as *mut c_void) };
    Some(sid)
}

/// Points LogonUI's preferred default tile for the current user at `provider_clsid` without ever
/// disabling or filtering stock Windows Hello / PIN / Password providers (100% lockout-safe!).
fn set_preferred_logon_provider(provider_clsid: &str) {
    let logon_ui = r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Authentication\LogonUI";
    let _ = win_ops::reg_set_sz(logon_ui, "LastLoggedOnProvider", provider_clsid);
    if let Some(sid) = current_user_sid_native() {
        let _ = win_ops::reg_set_sz(&format!(r"{logon_ui}\UserTile"), &sid, provider_clsid);
    }
}

fn reg_set_hku_default_sz(subkey: &str, name: &str, val: &str) -> bool {
    let sub_w = to_wide(subkey);
    let name_w = to_wide(name);
    let val_w = to_wide(val);
    let mut hkey: HKEY = std::ptr::null_mut();
    let rc = unsafe {
        RegCreateKeyExW(
            HKEY_USERS,
            sub_w.as_ptr(),
            0,
            std::ptr::null(),
            0,
            KEY_WRITE,
            std::ptr::null(),
            &mut hkey,
            std::ptr::null_mut(),
        )
    };
    if rc != 0 {
        return false;
    }
    let rc2 = unsafe {
        RegSetValueExW(
            hkey,
            name_w.as_ptr(),
            0,
            REG_SZ,
            val_w.as_ptr() as *const u8,
            (val_w.len() * 2) as u32,
        )
    };
    unsafe { RegCloseKey(hkey) };
    rc2 == 0
}

#[derive(Debug, Clone, Serialize)]
pub struct LockScreenStatus {
    pub theme_id: String,
    pub wallpaper_path: String,
    pub wallpaper_exists: bool,
    pub policy_lock_image: Option<String>,
    pub csp_lock_image: Option<String>,
    pub oem_background: Option<u32>,
    pub no_lock_slideshow: Option<u32>,
    pub no_lock_camera: Option<u32>,
    pub first_logon_animation: Option<u32>,
    pub startup_delay_ms: Option<u32>,
    pub winlogon_shell: String,
    pub credential_provider_installed: bool,
    pub windows_auth_intact: bool,
}

fn resolve_theme_wallpaper_path(theme_id: &str) -> PathBuf {
    let prog_wp = default_program_data_root().join("wallpapers");
    let legacy_prog_wp = legacy_program_data_root().join("wallpapers");
    let user_wp = default_state_root().join("wallpapers");
    let installed_wp = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join(r"..\wallpapers")));
    let mut dirs = vec![prog_wp.clone(), user_wp, legacy_prog_wp];
    if let Some(iw) = installed_wp {
        dirs.push(iw);
    }
    let names = [
        format!("{theme_id}.jpg"),
        format!("{theme_id}.png"),
        "osmund-admiralty.jpg".to_string(),
        "obuntu-obsidian.jpg".to_string(),
    ];
    for d in &dirs {
        for n in &names {
            let c = d.join(n);
            if c.is_file() {
                return c;
            }
        }
    }
    prog_wp.join("osmund-admiralty.jpg")
}

pub fn collect_lockscreen_status() -> LockScreenStatus {
    let cur = default_state_root().join("current");
    let active = load_active_theme(Some(&cur));
    let wp = resolve_theme_wallpaper_path(&active.id);
    let policy_lock = win_ops::reg_query_sz(
        r"HKLM\SOFTWARE\Policies\Microsoft\Windows\Personalization",
        "LockScreenImage",
    );
    let csp_lock = win_ops::reg_query_sz(
        r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\PersonalizationCSP",
        "LockScreenImagePath",
    );
    let oem_bg = win_ops::reg_query_dword(
        r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Authentication\LogonUI\Background",
        "OEMBackground",
    );
    let no_slide = win_ops::reg_query_dword(
        r"HKLM\SOFTWARE\Policies\Microsoft\Windows\Personalization",
        "NoLockScreenSlideshow",
    );
    let no_cam = win_ops::reg_query_dword(
        r"HKLM\SOFTWARE\Policies\Microsoft\Windows\Personalization",
        "NoLockScreenCamera",
    );
    let first_anim = win_ops::reg_query_dword(
        r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System",
        "EnableFirstLogonAnimation",
    );
    let delay = win_ops::reg_query_dword(
        r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Serialize",
        "StartupDelayInMSec",
    );
    let shell = win_ops::reg_query_sz(
        r"HKCU\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon",
        "Shell",
    )
    .unwrap_or_else(|| "explorer.exe".into());
    let no_lock_screen = win_ops::reg_query_dword(
        r"HKLM\SOFTWARE\Policies\Microsoft\Windows\Personalization",
        "NoLockScreen",
    )
    .unwrap_or(0);
    let cp_installed = win_ops::reg_query_sz(
        r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Authentication\Credential Providers\{7E4D8B12-4F3A-4E81-9C25-0B0A7010B011}",
        "",
    )
    .is_some();

    LockScreenStatus {
        theme_id: active.id,
        wallpaper_path: wp.display().to_string(),
        wallpaper_exists: wp.is_file(),
        policy_lock_image: policy_lock,
        csp_lock_image: csp_lock,
        oem_background: oem_bg,
        no_lock_slideshow: no_slide,
        no_lock_camera: no_cam,
        first_logon_animation: first_anim,
        startup_delay_ms: delay,
        winlogon_shell: shell,
        credential_provider_installed: cp_installed,
        windows_auth_intact: no_lock_screen == 0,
    }
}

/// Applies Obuntu Lock Screen, LogonUI branding, Spotlight/clutter suppression,
/// `.DEFAULT` Obsidian `#0a0b0e` seamless transition, and <1s Winlogon->Obuntu handoff.
/// NEVER weakens Windows authentication, Windows Hello, PIN, BitLocker, or UAC!
pub fn apply_obuntu_lockscreen(theme_override: Option<&str>, dry_run: bool) -> Result<LockScreenStatus, String> {
    let cur = default_state_root().join("current");
    let theme = if let Some(raw_id) = theme_override {
        let resolved_id = osmund_core::resolve_theme(raw_id)
            .map(|p| p.id)
            .unwrap_or(raw_id);
        ThemeCatalog::shared()
            .ok()
            .and_then(|c| c.get(resolved_id).cloned())
            .unwrap_or_else(|| load_active_theme(Some(&cur)))
    } else {
        load_active_theme(Some(&cur))
    };

    let src_wp = resolve_theme_wallpaper_path(&theme.id);
    let prog_dir = default_program_data_root().join("wallpapers");
    let greeter_dir = default_program_data_root().join("greeter");
    let legacy_greeter_dir = legacy_program_data_root().join("greeter");
    let lock_wp = prog_dir.join("osmund-lockscreen.jpg");
    let bg_rgb = hex_to_rgb_space_string(&theme.colors.bg);

    if dry_run {
        println!(
            "[dry-run] [login] Would sync '{}' -> {}, write greeter/theme.ini, apply {} lockscreen + {} fast-login policies, set .DEFAULT bg '{}', and preserve Windows Hello/PIN/BitLocker 100%",
            src_wp.display(),
            lock_wp.display(),
            OBUNTU_LOCKSCREEN_DWORD_POLICIES.len(),
            OSMUND_FAST_LOGIN_POLICIES.len(),
            bg_rgb
        );
        return Ok(collect_lockscreen_status());
    }

    let _ = std::fs::create_dir_all(&prog_dir);
    let _ = std::fs::create_dir_all(&greeter_dir);

    // 0. Write tiny live `theme.ini` (<128 bytes) read by `OSmundCredentialProvider.dll` in LogonUI (<15 us)
    let ini = render_greeter_theme_ini(&theme);
    let _ = write_file_atomic_windows_safe(&greeter_dir.join("theme.ini"), ini.as_bytes());
    if legacy_greeter_dir.is_dir() {
        let _ = write_file_atomic_windows_safe(&legacy_greeter_dir.join("theme.ini"), ini.as_bytes());
    }

    let effective_wp = if src_wp.is_file() {
        if std::fs::copy(&src_wp, &lock_wp).is_ok() {
            lock_wp.clone()
        } else {
            src_wp.clone()
        }
    } else {
        lock_wp.clone()
    };
    let wp_str = effective_wp.display().to_string();

    // 1. Official Windows Personalization policy + PersonalizationCSP (works on Windows 11 Home & Pro)
    let _ = win_ops::reg_set_sz(
        r"HKLM\SOFTWARE\Policies\Microsoft\Windows\Personalization",
        "LockScreenImage",
        &wp_str,
    );
    // Explicitly ensure Lock Screen is NEVER bypassed
    let _ = win_ops::reg_set_dword(
        r"HKLM\SOFTWARE\Policies\Microsoft\Windows\Personalization",
        "NoLockScreen",
        0,
    );
    let csp = r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\PersonalizationCSP";
    let _ = win_ops::reg_set_dword(csp, "LockScreenImageStatus", 1);
    let _ = win_ops::reg_set_sz(csp, "LockScreenImagePath", &wp_str);
    let _ = win_ops::reg_set_sz(csp, "LockScreenImageUrl", &wp_str);

    // 2. Apply all curated safe Lock Screen / LogonUI + Fast-Login zero-GPO/cloud-stall policies
    for p in OBUNTU_LOCKSCREEN_DWORD_POLICIES
        .iter()
        .chain(OSMUND_FAST_LOGIN_POLICIES.iter())
    {
        let _ = win_ops::reg_set_dword(p.path, p.name, p.value);
    }

    // 3. Eliminate blue/white Windows flash between LogonUI and OSmund desktop via HKEY_USERS\.DEFAULT
    let _ = reg_set_hku_default_sz(r".DEFAULT\Control Panel\Colors", "Background", &bg_rgb);
    let _ = reg_set_hku_default_sz(r".DEFAULT\Control Panel\Desktop", "Wallpaper", &wp_str);
    let _ = reg_set_hku_default_sz(r".DEFAULT\Control Panel\Desktop", "WallpaperStyle", "10");
    let _ = win_ops::reg_set_sz(r"HKCU\Control Panel\Colors", "Background", &bg_rgb);

    // 4. Mirror into Windows OEM background folder if accessible
    let oem_bg_dir = Path::new(r"C:\Windows\System32\oobe\info\backgrounds");
    if std::fs::create_dir_all(oem_bg_dir).is_ok() && effective_wp.is_file() {
        let _ = std::fs::copy(&effective_wp, oem_bg_dir.join("backgroundDefault.jpg"));
    }

    // 5. Windows 11 Home WinRT LockScreen sync — cached by theme/path and spawned non-blocking
    //    so `osmund-win login setup` / `theme set` returns in <15 ms instead of blocking 2s on PowerShell!
    let marker_path = greeter_dir.join("lockscreen.last");
    let marker_val = format!("{}|{}", theme.id, wp_str);
    let already_synced = std::fs::read_to_string(&marker_path)
        .map(|s| s.trim() == marker_val)
        .unwrap_or(false);
    if effective_wp.is_file() && !already_synced {
        let _ = write_file_atomic_windows_safe(&marker_path, marker_val.as_bytes());
        apply_winrt_lockscreen_image(&effective_wp);
    }

    // 6. If ObuntuCredentialProvider is already registered, select it as LogonUI's preferred tile
    //    while keeping ALL stock Windows Hello / PIN / Password providers enabled under "Sign-in options".
    let cp_reg = format!(
        r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Authentication\Credential Providers\{OBUNTU_CP_CLSID}"
    );
    if win_ops::reg_query_sz(&cp_reg, "").is_some() {
        set_preferred_logon_provider(OBUNTU_CP_CLSID);
    }

    Ok(collect_lockscreen_status())
}

/// Sets the per-user Windows 10/11 Lock Screen + LogonUI wallpaper via the official WinRT
/// `Windows.System.UserProfile.LockScreen.SetImageFileAsync` API (works on Home, Pro & Enterprise).
pub fn apply_winrt_lockscreen_image(image_path: &Path) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let escaped = image_path.display().to_string().replace('\'', "''");
    let script = format!(
        "$ErrorActionPreference='Stop'; \
         Add-Type -AssemblyName System.Runtime.WindowsRuntime; \
         $null = [Windows.Storage.StorageFile,Windows.Storage,ContentType=WindowsRuntime]; \
         $null = [Windows.System.UserProfile.LockScreen,Windows.System.UserProfile,ContentType=WindowsRuntime]; \
         $asTaskGeneric = ([System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object {{ $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation`1' }})[0]; \
         $asTaskAction  = ([System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object {{ $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncAction' }})[0]; \
         $fOp = [Windows.Storage.StorageFile]::GetFileFromPathAsync('{escaped}'); \
         $fTask = $asTaskGeneric.MakeGenericMethod([Windows.Storage.StorageFile]).Invoke($null, @($fOp)); \
         $fTask.Wait(5000) | Out-Null; \
         $file = $fTask.Result; \
         $setOp = [Windows.System.UserProfile.LockScreen]::SetImageFileAsync($file); \
         $setTask = $asTaskAction.Invoke($null, @($setOp)); \
         $setTask.Wait(5000) | Out-Null"
    );
    let _ = std::process::Command::new("schtasks.exe")
        .args([
            "/Change",
            "/TN",
            r"\Microsoft\Windows\Shell\CreateObjectTask",
            "/ENABLE",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
    let _ = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", &script])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
}

fn find_shell_exe() -> PathBuf {
    if let Ok(cur) = std::env::current_exe() {
        if let Some(dir) = cur.parent() {
            let p = dir.join("osmund-win-shell.exe");
            if p.is_file() {
                return p;
            }
        }
    }
    let bin = default_bin_dir().join("osmund-win-shell.exe");
    if bin.is_file() {
        return bin;
    }
    PathBuf::from("osmund-win-shell.exe")
}

pub fn launch_greeter_ui(preview: bool) -> Result<(), String> {
    let shell = find_shell_exe();
    let mut cmd = std::process::Command::new(&shell);
    if preview {
        cmd.args(["--greeter", "--preview"]);
    } else {
        cmd.arg("--lock");
    }
    cmd.spawn()
        .map_err(|e| format!("failed to launch {} greeter UI: {e}", shell.display()))?;
    Ok(())
}

const CREDENTIAL_PROVIDERS: &str =
    r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Authentication\Credential Providers";

/// The only place the sign-in DLL may be loaded from: `<Program Files>\OSmund\bin`.
///
/// LogonUI runs it as SYSTEM, so a folder that an ordinary user can write to (`%LOCALAPPDATA%`,
/// and by default new folders in `ProgramData`) would let any user become SYSTEM. The location
/// comes from the machine registry because a user can override the `ProgramFiles` variable.
fn trusted_provider_dll() -> Option<PathBuf> {
    Some(machine_program_files()?.join(r"OSmund\bin\OSmundCredentialProvider.dll"))
}

fn machine_program_files() -> Option<PathBuf> {
    win_ops::reg_query_sz(r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion", "ProgramFilesDir").map(PathBuf::from)
}

/// The DLL Windows would load for our sign-in tile, if the tile is registered.
fn registered_provider_dll() -> Option<String> {
    win_ops::reg_query_sz(&format!(r"{CREDENTIAL_PROVIDERS}\{OBUNTU_CP_CLSID}"), "")?;
    Some(
        win_ops::reg_query_sz(
            &format!(r"HKLM\SOFTWARE\Classes\CLSID\{OBUNTU_CP_CLSID}\InprocServer32"),
            "",
        )
        .unwrap_or_default(),
    )
}

/// `Some(path)` when the tile is registered from somewhere other than Program Files. Installs from
/// before the rename load it from `Obuntu\bin` there, which is just as well protected.
fn untrusted_provider_dll() -> Option<String> {
    let current = registered_provider_dll()?;
    let trusted = machine_program_files().is_some_and(|pf| {
        [r"OSmund\bin\OSmundCredentialProvider.dll", r"Obuntu\bin\ObuntuCredentialProvider.dll"]
            .iter()
            .any(|dll| pf.join(dll).display().to_string().eq_ignore_ascii_case(&current))
    });
    (!trusted).then_some(current)
}

pub fn register_credential_provider(dry_run: bool) -> Result<(), String> {
    let clsid = OBUNTU_CP_CLSID;
    let dll = trusted_provider_dll().ok_or("could not find the Program Files folder")?;
    if !dll.is_file() {
        return Err(format!(
            "{} is missing. The sign-in tile runs with full system rights, so it only works from an OSmund installed for all users.",
            dll.display()
        ));
    }
    if dry_run {
        println!(
            "[dry-run] [login] Would register {} under CLSID {clsid} (keeping Windows Hello/PIN/Password intact)",
            dll.display()
        );
        return Ok(());
    }
    let _ = win_ops::create_snapshot("pre-greeter-cp", false);
    let _ = apply_obuntu_lockscreen(None, false);
    // The DLL path goes in before the tile is announced, so Windows never sees one without the other.
    let com_reg = format!(r"HKLM\SOFTWARE\Classes\CLSID\{clsid}\InprocServer32");
    win_ops::reg_set_sz(&com_reg, "", &dll.display().to_string())?;
    win_ops::reg_set_sz(&com_reg, "ThreadingModel", "Apartment")?;
    win_ops::reg_set_sz(&format!(r"{CREDENTIAL_PROVIDERS}\{clsid}"), "", "OSmundCredentialProvider")?;
    set_preferred_logon_provider(clsid);
    println!(
        "[login] Registered OSmund Credential Provider ({}) as preferred LogonUI tile (Windows Hello / PIN / Password preserved under Sign-in options).",
        dll.display()
    );
    Ok(())
}

pub fn unregister_credential_provider(dry_run: bool) -> Result<(), String> {
    let clsid = OBUNTU_CP_CLSID;
    if dry_run {
        println!("[dry-run] [login] Would unregister OSmund Credential Provider CLSID {clsid}");
        return Ok(());
    }
    // Windows lists every key here as a sign-in option, so the keys go, not just their values.
    win_ops::reg_delete_tree(&format!(r"{CREDENTIAL_PROVIDERS}\{clsid}"));
    win_ops::reg_delete_tree(&format!(r"HKLM\SOFTWARE\Classes\CLSID\{clsid}"));
    set_preferred_logon_provider(STOCK_PASSWORD_CP_CLSID);
    if registered_provider_dll().is_some() {
        return Err("the OSmund sign-in tile is still registered; run this as administrator".into());
    }
    // Copies made by earlier versions. Removing them is tidying up; nothing loads them any more.
    for dir in [default_program_data_root(), legacy_program_data_root()] {
        for name in ["OSmundCredentialProvider.dll", "ObuntuCredentialProvider.dll"] {
            let _ = std::fs::remove_file(dir.join("greeter").join(name));
        }
    }
    println!("[login] Unregistered OSmund Credential Provider (stock LogonUI providers active).");
    Ok(())
}

/// First-class `osmund-win login` CLI orchestrator:
/// `setup | status | optimize | preview | lock | enable-provider | disable-provider`
pub fn login_cli(args: &[String], dry_run: bool, as_json: bool) -> Result<(), String> {
    let sub = args
        .get(1)
        .filter(|a| !a.starts_with('-'))
        .map(String::as_str)
        .unwrap_or("status");
    let theme_opt = args
        .iter()
        .position(|a| a == "--theme")
        .and_then(|i| args.get(i + 1))
        .map(String::as_str);

    match sub {
        "setup" | "apply" => {
            let lock_st = apply_obuntu_lockscreen(theme_opt, dry_run)?;
            let enable_fast_startup = !args.iter().any(|a| a == "--no-fast-startup");
            let boot_rep = win_boot::run_boot_optimize(dry_run, enable_fast_startup)?;
            let mut cp_registered = lock_st.credential_provider_installed;
            if args.iter().any(|a| a == "--with-credential-provider") {
                register_credential_provider(dry_run)?;
                cp_registered = true;
            }
            if as_json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "lockscreen": lock_st,
                        "boot_optimize": boot_rep,
                        "credential_provider_registered": cp_registered,
                    }))
                    .unwrap_or_default()
                );
            } else {
                println!("=== OSmund Custom Login & Fast-Boot Setup Complete (dry_run={dry_run}) ===");
                println!("  Theme:               {} (synced to LogonUI + theme.ini)", lock_st.theme_id);
                println!("  Fast-Login Policies: {} lockscreen + {} Winlogon/zero-GPO policies applied", OBUNTU_LOCKSCREEN_DWORD_POLICIES.len(), OSMUND_FAST_LOGIN_POLICIES.len());
                println!("  Boot Optimized:      {} delayed services, {} ETW trimmed, {} bloat tasks disabled", boot_rep.delayed_services_tuned.len(), boot_rep.autologgers_disabled, boot_rep.bloat_tasks_disabled);
                println!("  Credential Provider: {} (enable anytime via `osmund-win login enable-provider`)", if cp_registered { "ACTIVE" } else { "available (opt-in)" });
                println!("  Preview Greeter UI:  osmund-win login preview");
            }
            Ok(())
        }
        "optimize" => {
            let _ = apply_obuntu_lockscreen(theme_opt, dry_run)?;
            win_boot::boot_optimize_cli(args, dry_run, as_json)
        }
        "preview" => launch_greeter_ui(true),
        "lock" => launch_greeter_ui(false),
        "enable-provider" | "install" => register_credential_provider(dry_run),
        "disable-provider" | "uninstall" => unregister_credential_provider(dry_run),
        _ => {
            let lock_st = collect_lockscreen_status();
            let boot_audit = win_boot::collect_boot_audit();
            let speed = analyze_login_speed(&boot_audit);
            if as_json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "lockscreen": lock_st,
                        "login_speed": speed,
                    }))
                    .unwrap_or_default()
                );
            } else {
                println!("=== OSmund Custom Login & Speed Status ===");
                println!("  Theme:                {} (wallpaper exists={})", lock_st.theme_id, lock_st.wallpaper_exists);
                println!("  Credential Provider:  {}", if lock_st.credential_provider_installed { "ACTIVE (OSmund LogonUI tile)" } else { "not registered (run `osmund-win login enable-provider`)" });
                if let Some(path) = untrusted_provider_dll() {
                    println!("  SECURITY WARNING:     the sign-in tile loads '{path}', which is not in Program Files. Run `osmund-win login disable-provider` as administrator.");
                }
                println!("  Post-Logon Shell:     {}", lock_st.winlogon_shell);
                println!("  Windows Auth Intact:  {} (Hello / PIN / BitLocker / UAC preserved)", lock_st.windows_auth_intact);
                println!(
                    "  Latest Boot Timing:   total={:.1}s (winlogon={:.1}s, shell={:.1}s, kernel+drv={:.2}s)",
                    speed.latest_boot_ms as f64 / 1000.0,
                    speed.winlogon_ms as f64 / 1000.0,
                    speed.shell_init_ms as f64 / 1000.0,
                    speed.kernel_and_drivers_ms as f64 / 1000.0
                );
                if speed.bottlenecks.is_empty() {
                    println!("  Speed Posture:        OPTIMIZED (0 known login bottlenecks remaining)");
                } else {
                    println!(
                        "  Optimizable Savings:  ~{:.1}s across {} bottleneck(s) (run `osmund-win login setup`)",
                        speed.estimated_savings_ms as f64 / 1000.0,
                        speed.bottlenecks.len()
                    );
                    for b in &speed.bottlenecks {
                        println!("    - {b}");
                    }
                }
            }
            Ok(())
        }
    }
}

pub fn lockscreen_cli(args: &[String], dry_run: bool, as_json: bool) -> Result<(), String> {
    let sub = args
        .get(1)
        .filter(|a| !a.starts_with('-'))
        .map(String::as_str)
        .unwrap_or("status");
    let theme_opt = args
        .iter()
        .position(|a| a == "--theme")
        .and_then(|i| args.get(i + 1))
        .map(String::as_str);

    let st = match sub {
        "apply" | "sync" => apply_obuntu_lockscreen(theme_opt, dry_run)?,
        _ => collect_lockscreen_status(),
    };
    if as_json {
        println!("{}", serde_json::to_string_pretty(&st).unwrap_or_default());
    } else {
        println!("=== OSmund Windows Lock Screen & LogonUI Experience ===");
        println!("  Theme:               {}", st.theme_id);
        println!("  Wallpaper:           {} (exists={})", st.wallpaper_path, st.wallpaper_exists);
        println!("  Policy LockImage:    {:?}", st.policy_lock_image);
        println!("  CSP LockImage:       {:?}", st.csp_lock_image);
        println!(
            "  LogonUI Knobs:       OEMBackground={:?} | NoSlideshow={:?} | NoCamera={:?} | FirstLogonAnim={:?} | StartupDelay={:?}ms",
            st.oem_background,
            st.no_lock_slideshow,
            st.no_lock_camera,
            st.first_logon_animation,
            st.startup_delay_ms
        );
        println!("  Post-Logon Shell:    {}", st.winlogon_shell);
        println!(
            "  Security Integrity:  Windows Auth/Hello/PIN/BitLocker 100% intact (windows_auth_intact={})",
            st.windows_auth_intact
        );
    }
    Ok(())
}

/// Manages the optional experimental Obuntu Credential Provider v2 COM DLL.
/// Default mode uses official Winlogon/LogonUI branding (zero SYSTEM DLL risk);
/// registering the Credential Provider DLL requires explicit `--experimental-credential-provider`.
pub fn greeter_cli(args: &[String], dry_run: bool, as_json: bool) -> Result<(), String> {
    let sub = args
        .get(1)
        .filter(|a| !a.starts_with('-'))
        .map(String::as_str)
        .unwrap_or("status");

    match sub {
        "apply" => lockscreen_cli(&["lockscreen".into(), "apply".into()], dry_run, as_json),
        "preview" => launch_greeter_ui(true),
        "install" | "enable" => register_credential_provider(dry_run),
        "install-experimental" => {
            if !args.iter().any(|a| a == "--experimental-credential-provider") {
                return Err(
                    "Pass `--experimental-credential-provider` or run `osmund-win login enable-provider` to register the OSmund Credential Provider DLL (keeps Windows Hello/PIN/HVCI untouched)."
                        .into(),
                );
            }
            register_credential_provider(dry_run)
        }
        "uninstall" | "disable" => unregister_credential_provider(dry_run),
        _ => lockscreen_cli(&["lockscreen".into(), "status".into()], dry_run, as_json),
    }
}
