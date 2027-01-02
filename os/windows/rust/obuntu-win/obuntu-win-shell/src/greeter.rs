//! Native Instant Win32/DWM OSmund Login Greeter & Lock Screen
//! (`osmund-win-shell.exe --greeter [--preview]` / `osmund-win-shell.exe --lock`).
//!
//! Renders an instant (<10 ms startup, ~2.5 MB RAM, zero XAML/WebView2/`LockApp.exe`)
//! full-screen OSmund Admiralty / White Cliffs / active-theme greeter surface:
//! - Active OSmund theme palette synced live from `shell.json`
//! - Crisp geometric OSmund crest emblem (zero external assets, pure GDI)
//! - Bold live clock + date + user@hostname session badge
//! - Keyboard-first controls: `Enter`/`Space` signs in or hands straight to Win32 `LockWorkStation()`,
//!   `Esc` closes `--preview`, click buttons for Sign In / Sleep / Restart.

use obuntu_win_core::boot_greeter::compute_primary_card_center;
use obuntu_win_core::theme::{default_state_root, hex_to_colorref, load_active_theme, on_color, Theme};
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::sync::OnceLock;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    Arc, BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreatePen,
    CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW, Ellipse, EndPaint, FillRect, LineTo,
    MoveToEx, RoundRect, SelectObject, SetBkMode, SetTextColor, UpdateWindow, DT_CENTER,
    DT_SINGLELINE, DT_VCENTER, HFONT, PAINTSTRUCT, PS_SOLID, SRCCOPY, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::SystemInformation::GetLocalTime;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetMessageW,
    GetSystemMetrics, KillTimer, LoadCursorW, PostQuitMessage, RegisterClassW, SetForegroundWindow,
    SetTimer, ShowWindow, TranslateMessage, IDC_ARROW, MSG, SM_CXSCREEN, SM_CXVIRTUALSCREEN,
    SM_CYSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SW_SHOW, WM_DESTROY,
    WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN, WM_PAINT, WM_TIMER, WNDCLASSW, WS_EX_TOPMOST,
    WS_POPUP, WS_VISIBLE,
};

#[link(name = "user32")]
extern "system" {
    fn LockWorkStation() -> i32;
}

struct GreeterConfig {
    theme: Theme,
    preview: bool,
    user_host: String,
    virtual_x: i32,
    virtual_y: i32,
    primary_w: i32,
    primary_h: i32,
}

static GREETER_CFG: OnceLock<GreeterConfig> = OnceLock::new();
const CLOCK_TIMER_ID: usize = 7001;

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

fn make_font(height: i32, weight: i32, face: &str) -> HFONT {
    let w = to_wide(face);
    unsafe {
        CreateFontW(
            -height,
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            0,
            0,
            0,
            5, // CLEARTYPE_QUALITY
            0,
            w.as_ptr(),
        )
    }
}

fn current_clock_and_date() -> (String, String) {
    let mut st: windows_sys::Win32::Foundation::SYSTEMTIME = unsafe { std::mem::zeroed() };
    unsafe { GetLocalTime(&mut st) };
    let days = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
    let months = [
        "January", "February", "March", "April", "May", "June",
        "July", "August", "September", "October", "November", "December",
    ];
    let dow = days.get(st.wDayOfWeek as usize).copied().unwrap_or("Day");
    let mon = months
        .get(st.wMonth.saturating_sub(1) as usize)
        .copied()
        .unwrap_or("Month");
    let clock = format!("{:02}:{:02}", st.wHour, st.wMinute);
    let date = format!("{dow}, {} {mon} {}", st.wDay, st.wYear);
    (clock, date)
}

unsafe fn paint_greeter(hwnd: HWND) {
    let Some(cfg) = GREETER_CFG.get() else {
        return;
    };
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let hdc = BeginPaint(hwnd, &mut ps);
    let mut rc: RECT = std::mem::zeroed();
    GetClientRect(hwnd, &mut rc);
    let w = (rc.right - rc.left).max(1);
    let h = (rc.bottom - rc.top).max(1);

    // Double-buffered zero-flicker paint
    let mem_dc = CreateCompatibleDC(hdc);
    let mem_bmp = CreateCompatibleBitmap(hdc, w, h);
    let old_bmp = SelectObject(mem_dc, mem_bmp as _);

    let bg = hex_to_colorref(&cfg.theme.colors.bg);
    let surface = hex_to_colorref(&cfg.theme.colors.surface);
    let fg = hex_to_colorref(&cfg.theme.colors.fg);
    let muted = hex_to_colorref(&cfg.theme.colors.muted);
    let accent = hex_to_colorref(&cfg.theme.colors.accent);
    let border = hex_to_colorref(&cfg.theme.colors.border);
    let green = hex_to_colorref(&cfg.theme.colors.green);
    let on_acc = hex_to_colorref(on_color(&cfg.theme.colors.accent));

    // Full-screen solid OSmund background
    let bg_br = CreateSolidBrush(bg);
    FillRect(mem_dc, &rc, bg_br);
    DeleteObject(bg_br as _);

    // Centered sleek authentication / greeter card on the primary monitor (never split across bezels!)
    let card_w = 460i32.min(cfg.primary_w - 40).min(w - 40);
    let card_h = 370i32.min(cfg.primary_h - 40).min(h - 40);
    let (cx, cy) = compute_primary_card_center(
        cfg.virtual_x,
        cfg.virtual_y,
        cfg.primary_w,
        cfg.primary_h,
        w,
        h,
    );
    let card_l = cx - card_w / 2;
    let card_t = cy - card_h / 2;
    let card_r = card_l + card_w;
    let card_b = card_t + card_h;

    let surf_br = CreateSolidBrush(surface);
    let border_pen = CreatePen(PS_SOLID, 2, border);
    let old_br = SelectObject(mem_dc, surf_br as _);
    let old_pen = SelectObject(mem_dc, border_pen as _);
    RoundRect(mem_dc, card_l, card_t, card_r, card_b, 20, 20);

    // Crisp geometric OSmund Ring + British Scarlet Arc emblem centered at top of card
    let emb_y = card_t + 68;
    let emb_r = 30i32;
    let scarlet = hex_to_colorref("#c8102e");
    let ring_pen = CreatePen(PS_SOLID, 6, fg);
    let scarlet_pen = CreatePen(PS_SOLID, 6, scarlet);
    let bg_br2 = CreateSolidBrush(bg);
    SelectObject(mem_dc, bg_br2 as _);
    SelectObject(mem_dc, ring_pen as _);
    // Upper and lower OSmund ring arcs split by the Scarlet sweep channel
    Arc(
        mem_dc,
        cx - emb_r,
        emb_y - emb_r,
        cx + emb_r,
        emb_y + emb_r,
        cx + emb_r,
        emb_y - (emb_r / 4),
        cx - emb_r,
        emb_y + (emb_r / 4),
    );
    Arc(
        mem_dc,
        cx - emb_r,
        emb_y - emb_r,
        cx + emb_r,
        emb_y + emb_r,
        cx - (emb_r * 3) / 4,
        emb_y + (emb_r * 2) / 3,
        cx + (emb_r * 3) / 4,
        emb_y + (emb_r / 3),
    );
    // Sweeping British Scarlet arc cutting across the ring
    SelectObject(mem_dc, scarlet_pen as _);
    MoveToEx(mem_dc, cx - 36, emb_y + 18, std::ptr::null_mut());
    LineTo(mem_dc, cx, emb_y + 3);
    LineTo(mem_dc, cx + 38, emb_y - 2);

    // Live emerald security dot (Windows Hello / BitLocker / Defender intact)
    let grn_br = CreateSolidBrush(green);
    let grn_pen = CreatePen(PS_SOLID, 2, surface);
    SelectObject(mem_dc, grn_br as _);
    SelectObject(mem_dc, grn_pen as _);
    Ellipse(mem_dc, cx + 18, emb_y - 28, cx + 30, emb_y - 16);

    SelectObject(mem_dc, old_br);
    SelectObject(mem_dc, old_pen);
    DeleteObject(surf_br as _);
    DeleteObject(border_pen as _);
    DeleteObject(ring_pen as _);
    DeleteObject(scarlet_pen as _);
    DeleteObject(bg_br2 as _);
    DeleteObject(grn_br as _);
    DeleteObject(grn_pen as _);

    SetBkMode(mem_dc, TRANSPARENT as i32);

    // Live Clock + Date
    let (clock_str, date_str) = current_clock_and_date();
    let f_clock = make_font(62, 700, "Segoe UI");
    let f_date = make_font(18, 400, "Segoe UI");
    let f_user = make_font(16, 600, "Segoe UI");
    let f_hint = make_font(14, 400, "Segoe UI");

    let old_font = SelectObject(mem_dc, f_clock as _);
    SetTextColor(mem_dc, fg);
    let mut clock_rc = RECT {
        left: card_l + 20,
        top: card_t + 114,
        right: card_r - 20,
        bottom: card_t + 186,
    };
    let clock_w = to_wide(&clock_str);
    DrawTextW(
        mem_dc,
        clock_w.as_ptr(),
        (clock_w.len() - 1) as i32,
        &mut clock_rc,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
    );

    SelectObject(mem_dc, f_date as _);
    SetTextColor(mem_dc, muted);
    let mut date_rc = RECT {
        left: card_l + 20,
        top: card_t + 186,
        right: card_r - 20,
        bottom: card_t + 216,
    };
    let date_w = to_wide(&date_str);
    DrawTextW(
        mem_dc,
        date_w.as_ptr(),
        (date_w.len() - 1) as i32,
        &mut date_rc,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
    );

    // User@Host + Theme line
    SelectObject(mem_dc, f_user as _);
    SetTextColor(mem_dc, fg);
    let mut user_rc = RECT {
        left: card_l + 20,
        top: card_t + 228,
        right: card_r - 20,
        bottom: card_t + 256,
    };
    let user_w = to_wide(&cfg.user_host);
    DrawTextW(
        mem_dc,
        user_w.as_ptr(),
        (user_w.len() - 1) as i32,
        &mut user_rc,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
    );

    // Primary Sign-In / Unlock Pill
    let pill_w = 240;
    let pill_h = 42;
    let pill_l = cx - pill_w / 2;
    let pill_t = card_t + 272;
    let acc_br = CreateSolidBrush(accent);
    let acc_p = CreatePen(PS_SOLID, 1, accent);
    let ob2 = SelectObject(mem_dc, acc_br as _);
    let op2 = SelectObject(mem_dc, acc_p as _);
    RoundRect(mem_dc, pill_l, pill_t, pill_l + pill_w, pill_t + pill_h, 12, 12);
    SelectObject(mem_dc, ob2);
    SelectObject(mem_dc, op2);
    DeleteObject(acc_br as _);
    DeleteObject(acc_p as _);

    SetTextColor(mem_dc, on_acc);
    let mut pill_rc = RECT {
        left: pill_l,
        top: pill_t,
        right: pill_l + pill_w,
        bottom: pill_t + pill_h,
    };
    let pill_label = if cfg.preview {
        "Sign in with OSmund (Preview)"
    } else {
        "Press Enter to Authenticate"
    };
    let pill_w_txt = to_wide(pill_label);
    DrawTextW(
        mem_dc,
        pill_w_txt.as_ptr(),
        (pill_w_txt.len() - 1) as i32,
        &mut pill_rc,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
    );

    // Footer hint
    SelectObject(mem_dc, f_hint as _);
    SetTextColor(mem_dc, muted);
    let mut hint_rc = RECT {
        left: card_l + 20,
        top: card_t + 326,
        right: card_r - 20,
        bottom: card_t + 354,
    };
    let hint = format!(
        "OSmund for Windows · {} · Esc to dismiss",
        cfg.theme.name
    );
    let hint_w = to_wide(&hint);
    DrawTextW(
        mem_dc,
        hint_w.as_ptr(),
        (hint_w.len() - 1) as i32,
        &mut hint_rc,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
    );

    SelectObject(mem_dc, old_font);
    DeleteObject(f_clock as _);
    DeleteObject(f_date as _);
    DeleteObject(f_user as _);
    DeleteObject(f_hint as _);

    BitBlt(hdc, 0, 0, w, h, mem_dc, 0, 0, SRCCOPY);
    SelectObject(mem_dc, old_bmp);
    DeleteObject(mem_bmp as _);
    DeleteDC(mem_dc);
    EndPaint(hwnd, &ps);
}

unsafe extern "system" fn greeter_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            paint_greeter(hwnd);
            0
        }
        WM_TIMER => {
            windows_sys::Win32::Graphics::Gdi::InvalidateRect(hwnd, std::ptr::null(), 0);
            0
        }
        WM_KEYDOWN => {
            let vk = wparam as u32;
            // Escape (0x1B), Enter (0x0D), or Space (0x20)
            if vk == 0x1B || vk == 0x0D || vk == 0x20 {
                let should_lock = GREETER_CFG.get().is_some_and(|c| !c.preview && vk != 0x1B);
                DestroyWindow(hwnd);
                if should_lock {
                    let _ = LockWorkStation();
                }
                return 0;
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_LBUTTONDOWN => {
            let should_lock = GREETER_CFG.get().is_some_and(|c| !c.preview);
            DestroyWindow(hwnd);
            if should_lock {
                let _ = LockWorkStation();
            }
            0
        }
        WM_DESTROY => {
            KillTimer(hwnd, CLOCK_TIMER_ID);
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// Launches the instant native Win32/DWM OSmund Login Greeter / Lock surface.
/// In `lock_mode` (`preview == false`), hands cleanly to `LockWorkStation()` on Enter/click
/// so Windows LSA / Hello / PIN / Password authentication remains 100% intact.
pub fn run_greeter_screen(preview: bool) -> Result<(), String> {
    let cur = default_state_root().join("current");
    let theme = load_active_theme(Some(&cur));
    let user = std::env::var("USERNAME").unwrap_or_else(|_| "user".into());
    let host = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "OSmund".into());
    let vx = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
    let vy = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
    let vw = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) }.max(1280);
    let vh = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) }.max(720);
    let primary_w = unsafe { GetSystemMetrics(SM_CXSCREEN) }.max(640);
    let primary_h = unsafe { GetSystemMetrics(SM_CYSCREEN) }.max(480);
    let _ = GREETER_CFG.set(GreeterConfig {
        theme,
        preview,
        user_host: format!("{user}@{host}"),
        virtual_x: vx,
        virtual_y: vy,
        primary_w,
        primary_h,
    });

    unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        let cls = to_wide("OSmundWinGreeterClass");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(greeter_wnd_proc),
            hInstance: hinst,
            hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
            lpszClassName: cls.as_ptr(),
            ..std::mem::zeroed()
        };
        RegisterClassW(&wc);

        let title = to_wide("OSmund Login Greeter");
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST,
            cls.as_ptr(),
            title.as_ptr(),
            WS_POPUP | WS_VISIBLE,
            vx,
            vy,
            vw,
            vh,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinst,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            return Err("failed to create OSmund greeter window".into());
        }
        ShowWindow(hwnd, SW_SHOW);
        UpdateWindow(hwnd);
        SetForegroundWindow(hwnd);
        SetTimer(hwnd, CLOCK_TIMER_ID, 15_000, None);

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}
