//! Zero-injection `#32770` File Open/Save Dialog -> Flea Picker redirector for the
//! OSmund Windows supervisor.
//!
//! Runs on a dedicated low-overhead Win32 message-loop thread using
//! `SetWinEventHook(EVENT_OBJECT_SHOW)` (0% idle CPU) when `osmund-wm-win.exe` is active,
//! so Flea file-dialog redirection works seamlessly with the Bloodlang window manager
//! and survives the retirement of legacy `obuntu-win-wm.exe`.

use std::collections::HashSet;
use std::os::windows::process::CommandExt;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use windows_sys::Win32::Foundation::{CloseHandle, BOOL, HWND, LPARAM, RECT};
use windows_sys::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::Accessibility::{SetWinEventHook, HWINEVENTHOOK};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, GetClassNameW, GetDlgCtrlID, GetMessageW, GetWindowRect,
    GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsWindow, PostMessageW,
    SendMessageW, SetForegroundWindow, SetWindowPos, EVENT_OBJECT_SHOW, HWND_TOP, MSG,
    OBJID_WINDOW, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW,
    WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WM_COMMAND, WM_SETTEXT,
};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

static STARTED: AtomicBool = AtomicBool::new(false);
static INTERCEPTED_DIALOGS: OnceLock<Mutex<HashSet<isize>>> = OnceLock::new();

/// Starts the `#32770` Flea dialog watcher thread once per supervisor process.
pub fn ensure_started() {
    if STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("osmund-flea-dialog-watcher".into())
        .spawn(|| unsafe {
            let _hook = SetWinEventHook(
                EVENT_OBJECT_SHOW,
                EVENT_OBJECT_SHOW,
                std::ptr::null_mut(),
                Some(dialog_event_cb),
                0,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            );
            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {}
        });
}

unsafe extern "system" fn dialog_event_cb(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    _id_child: i32,
    _thread: u32,
    _time: u32,
) {
    if event == EVENT_OBJECT_SHOW && id_object == OBJID_WINDOW && !hwnd.is_null() {
        maybe_intercept_file_dialog(hwnd);
    }
}

struct FileDialogProbe {
    edit_hwnd: HWND,
    ok_btn_hwnd: HWND,
    has_shell_view: bool,
}

unsafe extern "system" fn probe_dialog_child_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let probe = &mut *(lparam as *mut FileDialogProbe);
    let mut cls_buf = [0u16; 64];
    let n = GetClassNameW(hwnd, cls_buf.as_mut_ptr(), cls_buf.len() as i32);
    if n <= 0 {
        return 1;
    }
    let cls = String::from_utf16_lossy(&cls_buf[..n as usize]);
    let ctrl_id = GetDlgCtrlID(hwnd);
    if matches!(
        cls.as_str(),
        "DUIViewWndClassName" | "SHELLDLL_DefView" | "DirectUIHWND"
    ) {
        probe.has_shell_view = true;
    } else if cls == "Button" && ctrl_id == 1 && probe.ok_btn_hwnd.is_null() {
        probe.ok_btn_hwnd = hwnd;
    } else if cls == "Edit" && (ctrl_id == 1148 || ctrl_id == 1152 || probe.edit_hwnd.is_null()) {
        probe.edit_hwnd = hwnd;
    }
    1
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn get_window_title(hwnd: HWND) -> String {
    unsafe {
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; (len as usize) + 1];
        let got = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        if got <= 0 {
            return String::new();
        }
        String::from_utf16_lossy(&buf[..got as usize])
    }
}

fn get_window_process_name(hwnd: HWND) -> String {
    unsafe {
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == 0 {
            return String::new();
        }
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return String::new();
        }
        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(h);
        if ok == 0 || len == 0 {
            return String::new();
        }
        let full = String::from_utf16_lossy(&buf[..len as usize]);
        std::path::Path::new(&full)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_string()
    }
}

unsafe fn maybe_intercept_file_dialog(hwnd: HWND) {
    let mut cls_buf = [0u16; 32];
    let n = GetClassNameW(hwnd, cls_buf.as_mut_ptr(), cls_buf.len() as i32);
    if n != 6 {
        return;
    }
    const DIALOG_CLS: [u16; 6] = [
        b'#' as u16,
        b'3' as u16,
        b'2' as u16,
        b'7' as u16,
        b'7' as u16,
        b'0' as u16,
    ];
    if cls_buf[..6] != DIALOG_CLS {
        return;
    }
    let key = hwnd as isize;
    let set = INTERCEPTED_DIALOGS.get_or_init(|| Mutex::new(HashSet::new()));
    if let Ok(mut guard) = set.lock() {
        if !guard.insert(key) {
            return;
        }
    } else {
        return;
    }

    std::thread::spawn(move || {
        let dlg_hwnd = key as HWND;
        let _cleanup = DialogGuard(key);

        let cfg = obuntu_win_core::flea_picker::load_flea_picker_config(
            &obuntu_win_core::theme::default_state_root(),
        );
        if !cfg.enabled {
            return;
        }
        let owner_proc = get_window_process_name(dlg_hwnd);
        if cfg.is_process_excluded(&owner_proc) {
            return;
        }

        let mut probe = FileDialogProbe {
            edit_hwnd: std::ptr::null_mut(),
            ok_btn_hwnd: std::ptr::null_mut(),
            has_shell_view: false,
        };
        for _ in 0..4 {
            std::thread::sleep(std::time::Duration::from_millis(40));
            if unsafe { IsWindow(dlg_hwnd) } == 0 {
                return;
            }
            probe.edit_hwnd = std::ptr::null_mut();
            probe.ok_btn_hwnd = std::ptr::null_mut();
            probe.has_shell_view = false;
            unsafe {
                EnumChildWindows(
                    dlg_hwnd,
                    Some(probe_dialog_child_cb),
                    (&mut probe as *mut FileDialogProbe) as LPARAM,
                );
            }
            if !probe.edit_hwnd.is_null() && !probe.ok_btn_hwnd.is_null() && probe.has_shell_view {
                break;
            }
        }

        let title = get_window_title(dlg_hwnd);
        let action = obuntu_win_core::flea_picker::classify_windows_dialog(
            "#32770",
            &title,
            !probe.edit_hwnd.is_null(),
            !probe.ok_btn_hwnd.is_null(),
            probe.has_shell_view,
            &cfg,
        );
        if action == obuntu_win_core::flea_picker::DialogAction::Ignore {
            return;
        }

        let files_exe = obuntu_win_core::theme::resolve_sibling_exe(
            "osmund-win-files.exe",
            "obuntu-win-files.exe",
        );
        if !files_exe.is_file() {
            return;
        }

        let mut orig_rc: RECT = unsafe { std::mem::zeroed() };
        unsafe {
            GetWindowRect(dlg_hwnd, &mut orig_rc);
            SetWindowPos(
                dlg_hwnd,
                std::ptr::null_mut(),
                -32000,
                -32000,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }

        let result_path = std::env::temp_dir().join(format!(
            "osmund-flea-pick-{}-{}.json",
            std::process::id(),
            key
        ));
        let _ = std::fs::remove_file(&result_path);

        let picker_title = if title.trim().is_empty() {
            "Select File"
        } else {
            title.trim()
        };
        let _ = Command::new(&files_exe)
            .args([
                "--pick",
                "--title",
                picker_title,
                "--result-file",
                &result_path.display().to_string(),
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .status();

        let result = obuntu_win_core::flea_picker::read_picker_result(&result_path)
            .unwrap_or(obuntu_win_core::flea_picker::FleaPickerResult::Cancelled);
        let _ = std::fs::remove_file(&result_path);

        if unsafe { IsWindow(dlg_hwnd) } == 0 {
            return;
        }

        match result {
            obuntu_win_core::flea_picker::FleaPickerResult::Picked { paths }
                if !paths.is_empty() =>
            {
                let text = obuntu_win_core::flea_picker::format_win32_file_dialog_edit_text(&paths);
                let text_w = to_wide(&text);
                unsafe {
                    SendMessageW(probe.edit_hwnd, WM_SETTEXT, 0, text_w.as_ptr() as LPARAM);
                    if !probe.ok_btn_hwnd.is_null() {
                        PostMessageW(probe.ok_btn_hwnd, 0x00F5, 0, 0);
                    } else {
                        PostMessageW(dlg_hwnd, WM_COMMAND, 1, 0);
                    }
                }
            }
            obuntu_win_core::flea_picker::FleaPickerResult::FallbackToWindows => unsafe {
                SetWindowPos(
                    dlg_hwnd,
                    HWND_TOP,
                    orig_rc.left.max(40),
                    orig_rc.top.max(40),
                    0,
                    0,
                    SWP_NOSIZE | SWP_SHOWWINDOW,
                );
                SetForegroundWindow(dlg_hwnd);
            },
            _ => unsafe {
                PostMessageW(dlg_hwnd, WM_COMMAND, 2, 0);
            },
        }
    });
}

struct DialogGuard(isize);

impl Drop for DialogGuard {
    fn drop(&mut self) {
        if let Some(set) = INTERCEPTED_DIALOGS.get() {
            if let Ok(mut guard) = set.lock() {
                guard.remove(&self.0);
            }
        }
    }
}
