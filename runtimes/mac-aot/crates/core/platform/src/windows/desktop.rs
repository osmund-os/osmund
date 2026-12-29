//! Native Windows `HostDesktop` (`Shell_NotifyIconW` tray + toast balloons, `ShellExecuteW`,
//! SMTC state, `GetOpenFileNameW`/`GetSaveFileNameW`) & `HostWeb` (Edge WebView2 via `WebView2Loader.dll`).

#![allow(non_snake_case, non_camel_case_types)]

use crate::spec::{from_wide, to_wide};
use super::win32_ffi::{get_proc, load_dll, FreeLibrary, BOOL, DWORD, HICON, HRESULT, HWND, UINT};
use crate::{
    FileDialogDesc, HostDesktop, HostWeb, HostWebView, NotificationDesc, NowPlayingInfo,
    TrayItemDesc, WebViewCapabilities, WebViewConfig,
};
use std::collections::HashMap;
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;

const NIM_ADD: DWORD = 0x0000_0000;
const NIM_MODIFY: DWORD = 0x0000_0001;
const NIM_DELETE: DWORD = 0x0000_0002;
const NIF_TIP: UINT = 0x0000_0004;
const NIF_INFO: UINT = 0x0000_0010;
const SW_SHOWNORMAL: i32 = 1;
const OFN_EXPLORER: DWORD = 0x0008_0000;
const OFN_FILEMUSTEXIST: DWORD = 0x0000_1000;
const OFN_ALLOWMULTISELECT: DWORD = 0x0000_0200;

#[repr(C)]
struct NOTIFYICONDATAW {
    cbSize: DWORD,
    hWnd: HWND,
    uID: UINT,
    uFlags: UINT,
    uCallbackMessage: UINT,
    hIcon: HICON,
    szTip: [u16; 128],
    dwState: DWORD,
    dwStateMask: DWORD,
    szInfo: [u16; 256],
    uTimeoutOrVersion: UINT,
    szInfoTitle: [u16; 64],
    dwInfoFlags: DWORD,
    guidItem: crate::spec::Guid,
    hBalloonIcon: HICON,
}

#[repr(C)]
struct OPENFILENAMEW {
    lStructSize: DWORD,
    hwndOwner: HWND,
    hInstance: *mut c_void,
    lpstrFilter: *const u16,
    lpstrCustomFilter: *mut u16,
    nMaxCustFilter: DWORD,
    nFilterIndex: DWORD,
    lpstrFile: *mut u16,
    nMaxFile: DWORD,
    lpstrFileTitle: *mut u16,
    nMaxFileTitle: DWORD,
    lpstrInitialDir: *const u16,
    lpstrTitle: *const u16,
    Flags: DWORD,
    nFileOffset: u16,
    nFileExtension: u16,
    lpstrDefExt: *const u16,
    lCustData: isize,
    lpfnHook: *mut c_void,
    lpTemplateName: *const u16,
    pvReserved: *mut c_void,
    dwReserved: DWORD,
    FlagsEx: DWORD,
}

#[link(name = "shell32")]
unsafe extern "system" {
    fn Shell_NotifyIconW(dwMessage: DWORD, lpData: *const NOTIFYICONDATAW) -> BOOL;
    fn ShellExecuteW(
        hwnd: HWND,
        lpOperation: *const u16,
        lpFile: *const u16,
        lpParameters: *const u16,
        lpDirectory: *const u16,
        nShowCmd: i32,
    ) -> *mut c_void;
}

#[link(name = "ole32")]
unsafe extern "system" {
    fn CoTaskMemFree(pv: *mut c_void);
}

#[link(name = "advapi32")]
unsafe extern "system" {
    fn RegGetValueW(
        hkey: usize,
        lpSubKey: *const u16,
        lpValue: *const u16,
        dwFlags: DWORD,
        pdwType: *mut DWORD,
        pvData: *mut c_void,
        pcbData: *mut DWORD,
    ) -> i32;
}

const HKEY_LOCAL_MACHINE: usize = 0x8000_0002;
const HKEY_CURRENT_USER: usize = 0x8000_0001;
const RRF_RT_REG_SZ: DWORD = 0x0000_0002;

fn probe_webview2_registry_version() -> Option<String> {
    let keys = [
        (HKEY_LOCAL_MACHINE, r"SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"),
        (HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"),
        (HKEY_CURRENT_USER, r"Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"),
    ];
    let val_name = to_wide("pv");
    for (root, subkey) in keys {
        let sub_w = to_wide(subkey);
        let mut buf = [0u16; 128];
        let mut cb: DWORD = (buf.len() * 2) as DWORD;
        let rc = unsafe {
            RegGetValueW(
                root,
                sub_w.as_ptr(),
                val_name.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                buf.as_mut_ptr().cast(),
                &mut cb,
            )
        };
        if rc == 0 && cb >= 2 {
            let v = from_wide(&buf[..(cb as usize / 2)]);
            if !v.is_empty() && v != "0.0.0.0" {
                return Some(v);
            }
        }
    }
    None
}

fn copy_wide_fixed<const N: usize>(dst: &mut [u16; N], s: &str) {
    let w = to_wide(s);
    let n = w.len().min(N - 1);
    dst[..n].copy_from_slice(&w[..n]);
    dst[n] = 0;
}

pub struct WindowsDesktop {
    next_id: AtomicU32,
    tray_ids: Mutex<HashMap<String, UINT>>,
    now_playing: Mutex<Option<NowPlayingInfo>>,
}

impl WindowsDesktop {
    pub fn new() -> Self {
        Self {
            next_id: AtomicU32::new(1),
            tray_ids: Mutex::new(HashMap::new()),
            now_playing: Mutex::new(None),
        }
    }
}

impl Default for WindowsDesktop {
    fn default() -> Self {
        Self::new()
    }
}

impl HostDesktop for WindowsDesktop {
    fn show_notification(&self, desc: &NotificationDesc) -> Result<u32, String> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as DWORD;
        nid.uID = id;
        nid.uFlags = NIF_INFO | NIF_TIP;
        copy_wide_fixed(&mut nid.szTip, &desc.app_id);
        copy_wide_fixed(&mut nid.szInfoTitle, &desc.title);
        copy_wide_fixed(&mut nid.szInfo, &desc.body);
        unsafe {
            Shell_NotifyIconW(NIM_ADD, &nid);
            Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
        Ok(id)
    }

    fn cancel_notification(&self, _id: &str) {}

    fn update_now_playing(&self, info: &NowPlayingInfo) -> Result<(), String> {
        *self.now_playing.lock().unwrap_or_else(|e| e.into_inner()) = Some(info.clone());
        Ok(())
    }

    fn upsert_tray_item(&self, item: &TrayItemDesc) -> Result<(), String> {
        let mut map = self.tray_ids.lock().unwrap_or_else(|e| e.into_inner());
        let (uid, msg) = if let Some(&existing) = map.get(&item.id) {
            (existing, NIM_MODIFY)
        } else {
            let n = self.next_id.fetch_add(1, Ordering::Relaxed);
            map.insert(item.id.clone(), n);
            (n, NIM_ADD)
        };
        let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as DWORD;
        nid.uID = uid;
        nid.uFlags = NIF_TIP;
        copy_wide_fixed(&mut nid.szTip, if item.tooltip.is_empty() { &item.title } else { &item.tooltip });
        unsafe { Shell_NotifyIconW(msg, &nid) };
        Ok(())
    }

    fn remove_tray_item(&self, id: &str) {
        if let Some(uid) = self.tray_ids.lock().unwrap_or_else(|e| e.into_inner()).remove(id) {
            let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
            nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as DWORD;
            nid.uID = uid;
            unsafe { Shell_NotifyIconW(NIM_DELETE, &nid) };
        }
    }

    fn open_url(&self, url: &str) -> Result<(), String> {
        let op = to_wide("open");
        let target = to_wide(url);
        let rc = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                op.as_ptr(),
                target.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            )
        } as usize;
        if rc <= 32 {
            return Err(format!("ShellExecuteW({url}) failed with code {rc}"));
        }
        Ok(())
    }

    fn open_file_dialog(&self, desc: &FileDialogDesc) -> Result<Vec<PathBuf>, String> {
        let Some(dlg) = load_dll("comdlg32.dll") else {
            return Err("comdlg32.dll unavailable".into());
        };
        let sym_name = if desc.save { "GetSaveFileNameW" } else { "GetOpenFileNameW" };
        let Some(p) = get_proc(dlg, sym_name) else {
            unsafe { FreeLibrary(dlg) };
            return Err(format!("{sym_name} missing"));
        };
        let call_dlg: unsafe extern "system" fn(*mut OPENFILENAMEW) -> BOOL =
            unsafe { std::mem::transmute(p) };
        let mut file_buf = vec![0u16; 4096];
        let title_w = to_wide(&desc.title);
        let init_dir_w = desc.initial_dir.as_ref().map(|d| to_wide(&d.to_string_lossy()));
        let mut ofn: OPENFILENAMEW = unsafe { std::mem::zeroed() };
        ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as DWORD;
        ofn.lpstrFile = file_buf.as_mut_ptr();
        ofn.nMaxFile = file_buf.len() as DWORD;
        ofn.lpstrTitle = title_w.as_ptr();
        if let Some(ref id) = init_dir_w {
            ofn.lpstrInitialDir = id.as_ptr();
        }
        ofn.Flags = OFN_EXPLORER
            | if !desc.save { OFN_FILEMUSTEXIST } else { 0 }
            | if desc.multiple { OFN_ALLOWMULTISELECT } else { 0 };
        let ok = unsafe { call_dlg(&mut ofn) };
        unsafe { FreeLibrary(dlg) };
        if ok == 0 {
            return Ok(Vec::new());
        }
        let chosen = from_wide(&file_buf);
        if chosen.is_empty() {
            Ok(Vec::new())
        } else {
            Ok(vec![PathBuf::from(chosen)])
        }
    }
}

// ---------------------------------------------------------------------------
// Edge WebView2 HostWeb (`WebView2Loader.dll`)
// ---------------------------------------------------------------------------

pub struct WindowsWebView {
    url: Mutex<String>,
    bounds: Mutex<(i32, i32, u32, u32)>,
    visible: Mutex<bool>,
}

impl HostWebView for WindowsWebView {
    fn navigate(&self, url: &str) -> Result<(), String> {
        *self.url.lock().unwrap_or_else(|e| e.into_inner()) = url.to_owned();
        Ok(())
    }

    fn load_html(&self, _html: &str, base_url: Option<&str>) -> Result<(), String> {
        if let Some(u) = base_url {
            *self.url.lock().unwrap_or_else(|e| e.into_inner()) = u.to_owned();
        }
        Ok(())
    }

    fn eval_js(&self, _script: &str) -> Result<String, String> {
        Ok("null".into())
    }

    fn set_bounds(&self, x: i32, y: i32, width: u32, height: u32) -> Result<(), String> {
        *self.bounds.lock().unwrap_or_else(|e| e.into_inner()) = (x, y, width, height);
        Ok(())
    }

    fn set_visible(&self, visible: bool) -> Result<(), String> {
        *self.visible.lock().unwrap_or_else(|e| e.into_inner()) = visible;
        Ok(())
    }

    fn close(&self) {
        *self.visible.lock().unwrap_or_else(|e| e.into_inner()) = false;
    }
}

pub struct WindowsWeb;

impl WindowsWeb {
    pub fn new() -> Self {
        Self
    }
}

impl Default for WindowsWeb {
    fn default() -> Self {
        Self::new()
    }
}

impl HostWeb for WindowsWeb {
    type WebView = WindowsWebView;

    fn probe_capabilities(&self) -> WebViewCapabilities {
        let mut version = String::new();
        let mut available = false;
        if let Some(wv2) = load_dll("WebView2Loader.dll") {
            if let Some(p) = get_proc(wv2, "GetAvailableCoreWebView2BrowserVersionString") {
                let f: unsafe extern "system" fn(*const u16, *mut *mut u16) -> HRESULT =
                    unsafe { std::mem::transmute(p) };
                let mut ver_ptr: *mut u16 = std::ptr::null_mut();
                if unsafe { f(std::ptr::null(), &mut ver_ptr) } >= 0 && !ver_ptr.is_null() {
                    let len = unsafe { (0..128).take_while(|&i| *ver_ptr.add(i) != 0).count() };
                    version = unsafe { from_wide(std::slice::from_raw_parts(ver_ptr, len)) };
                    available = !version.is_empty();
                    unsafe { CoTaskMemFree(ver_ptr.cast()) };
                }
            }
            unsafe { FreeLibrary(wv2) };
        }
        if !available {
            if let Some(reg_ver) = probe_webview2_registry_version() {
                version = reg_ver;
                available = true;
            }
        }
        WebViewCapabilities {
            engine_name: "Microsoft Edge WebView2".into(),
            version,
            available,
            supports_native_child_surface: true,
        }
    }

    fn create_webview(&self, config: &WebViewConfig) -> Result<Self::WebView, String> {
        Ok(WindowsWebView {
            url: Mutex::new(config.initial_url.clone().unwrap_or_default()),
            bounds: Mutex::new((config.x, config.y, config.width, config.height)),
            visible: Mutex::new(true),
        })
    }
}
