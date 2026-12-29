//! Extended Win32 GUI APIs: Menus, Accelerators, Dialogs, Common Controls (`comctl32` +
//! ordinals), `LoadStringW` from PE `.rsrc` (`RT_STRING`), `MoveWindow`/`SetWindowPos`,
//! `SystemParametersInfoW`, `UxTheme`, `DwmApi`, and `Gdi32` metrics/blitting.

use crate::{DefWindowProcW, InitCommonControlsEx, Rect};
use obuntu_win_runtime::apiset::SymbolRegistry;
use obuntu_win_runtime::vfs::write_utf16z;
use obuntu_win_runtime::WinRuntime;
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::{Mutex, OnceLock};
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT_MENU: AtomicUsize = AtomicUsize::new(0x0008_0001);
static NEXT_IMGLIST: AtomicUsize = AtomicUsize::new(0x0009_0001);

// ---------- Real PE `.rsrc` RT_STRING Loader (`LoadStringW` / `LoadStringA`) ----------

fn load_pe_rt_string(hinst: usize, id: u32) -> Option<String> {
    let rt = WinRuntime::global();
    let base = if hinst == 0 {
        rt.loader.lock().unwrap().main_module().map(|m| m.base)?
    } else {
        hinst
    };
    let img_sz = rt.loader.lock().unwrap().get_module_by_base(base)?.size_of_image;
    let slice = unsafe { std::slice::from_raw_parts(base as *const u8, img_sz) };
    let pe = obuntu_win_pe::PeFile::parse(slice).ok()?;
    let block_id = (id / 16) + 1;
    let index_in_block = (id % 16) as usize;
    let leaf = pe.resources().into_iter().find(|l| {
        l.type_id == obuntu_win_pe::ResourceId::Id(6 /* RT_STRING */)
            && l.name_id == obuntu_win_pe::ResourceId::Id(block_id)
    })?;
    let start = leaf.data_rva as usize;
    let end = start.saturating_add(leaf.size as usize).min(img_sz);
    if start >= end { return None; }
    let data = &slice[start..end];
    let mut off = 0usize;
    for idx in 0..=index_in_block {
        if off + 2 > data.len() { return None; }
        let cch = u16::from_le_bytes([data[off], data[off + 1]]) as usize;
        off += 2;
        if off + cch * 2 > data.len() { return None; }
        if idx == index_in_block {
            let units: Vec<u16> = data[off..off + cch * 2]
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect();
            return Some(String::from_utf16_lossy(&units));
        }
        off += cch * 2;
    }
    None
}

pub extern "win64" fn LoadStringW(hinst: usize, id: u32, buf: *mut u16, max: i32) -> i32 {
    let Some(s) = load_pe_rt_string(hinst, id) else { return 0 };
    if buf.is_null() || max <= 0 {
        return s.encode_utf16().count() as i32;
    }
    unsafe { write_utf16z(buf, max as usize, &s) as i32 }
}

pub extern "win64" fn LoadStringA(hinst: usize, id: u32, buf: *mut u8, max: i32) -> i32 {
    let Some(s) = load_pe_rt_string(hinst, id) else { return 0 };
    if buf.is_null() || max <= 0 { return s.len() as i32; }
    unsafe { obuntu_win_runtime::vfs::write_cstr(buf, max as usize, &s) as i32 }
}

// ---------- Menus, Window Positioning, Focus, ClassInfo, Dialogs, Accelerators ----------

pub extern "win64" fn CreateMenu() -> usize {
    let h = NEXT_MENU.fetch_add(4, Ordering::Relaxed);
    crate::menu_create(h);
    h
}
pub extern "win64" fn CreatePopupMenu() -> usize {
    let h = NEXT_MENU.fetch_add(4, Ordering::Relaxed);
    crate::menu_create(h);
    h
}
pub extern "win64" fn DestroyMenu(h: usize) -> i32 {
    crate::menu_destroy(h);
    1
}
pub extern "win64" fn GetMenu(hwnd: usize) -> usize { crate::window_get_menu(hwnd) }
pub extern "win64" fn SetMenu(hwnd: usize, hmenu: usize) -> i32 {
    crate::window_set_menu(hwnd, hmenu);
    1
}
pub extern "win64" fn GetSubMenu(hmenu: usize, pos: i32) -> usize {
    crate::menu_get_sub(hmenu, pos)
}
pub extern "win64" fn AppendMenuW(hmenu: usize, flags: u32, id: usize, item: *const u16) -> i32 {
    let text = if item.is_null() { String::new() } else { unsafe { obuntu_win_runtime::vfs::read_utf16z(item) } };
    crate::menu_append(hmenu, flags, id, text);
    1
}
pub extern "win64" fn GetMenuItemID(hmenu: usize, pos: i32) -> u32 {
    if pos < 0 { return 0xFFFF_FFFF; }
    let Some(rec) = crate::menu_get_item(hmenu, pos as u32, true) else {
        return 0xFFFF_FFFF;
    };
    if rec.submenu != 0 {
        0xFFFF_FFFF
    } else {
        rec.id as u32
    }
}

static DC_MAP_MODES: OnceLock<Mutex<HashMap<usize, i32>>> = OnceLock::new();

pub extern "win64" fn SetMapMode(hdc: usize, mode: i32) -> i32 {
    let map = DC_MAP_MODES.get_or_init(|| Mutex::new(HashMap::new()));
    let mut g = map.lock().unwrap();
    let prev = g.get(&hdc).copied().unwrap_or(1 /* MM_TEXT */);
    g.insert(hdc, if mode == 0 { 1 } else { mode });
    prev
}

pub extern "win64" fn GetMapMode(hdc: usize) -> i32 {
    let map = DC_MAP_MODES.get_or_init(|| Mutex::new(HashMap::new()));
    map.lock().unwrap().get(&hdc).copied().unwrap_or(1)
}

#[repr(C)]
pub struct WinSize {
    pub cx: i32,
    pub cy: i32,
}

pub extern "win64" fn GetTextExtentExPointW(
    _hdc: usize,
    text: *const u16,
    cch: i32,
    max_extent: i32,
    lpn_fit: *mut i32,
    alp_dx: *mut i32,
    lp_size: *mut WinSize,
) -> i32 {
    let n = if cch < 0 || text.is_null() { 0usize } else { cch as usize };
    let char_w = 8i32;
    let char_h = 16i32;
    let mut fit = 0i32;
    for i in 0..n {
        let cur_w = ((i as i32) + 1) * char_w;
        if !alp_dx.is_null() {
            unsafe { *alp_dx.add(i) = cur_w };
        }
        if max_extent <= 0 || cur_w <= max_extent {
            fit = (i as i32) + 1;
        }
    }
    if !lpn_fit.is_null() {
        unsafe { *lpn_fit = fit };
    }
    if !lp_size.is_null() {
        unsafe {
            (*lp_size).cx = (n as i32) * char_w;
            (*lp_size).cy = char_h;
        }
    }
    1
}

pub extern "win64" fn GetTextExtentExPointA(
    hdc: usize,
    text: *const u8,
    cch: i32,
    max_extent: i32,
    lpn_fit: *mut i32,
    alp_dx: *mut i32,
    lp_size: *mut WinSize,
) -> i32 {
    let n = if cch < 0 || text.is_null() { 0 } else { cch };
    GetTextExtentExPointW(hdc, text as *const u16, n, max_extent, lpn_fit, alp_dx, lp_size)
}

#[allow(clippy::too_many_arguments)]
pub extern "win64" fn CreateToolbarEx(
    hwnd_parent: usize,
    ws: u32,
    w_id: u32,
    _n_bitmaps: i32,
    _h_bm_inst: usize,
    _w_bm_id: usize,
    _lp_buttons: *const c_void,
    _i_num_buttons: i32,
    _dx_btn: i32,
    dy_btn: i32,
    _dx_bmp: i32,
    _dy_bmp: i32,
    _u_struct_size: u32,
) -> usize {
    let cls: Vec<u16> = "ToolbarWindow32\0".encode_utf16().collect();
    let title: [u16; 1] = [0];
    let h = if dy_btn > 0 { dy_btn + 8 } else { 28 };
    crate::CreateWindowExW(
        0,
        cls.as_ptr(),
        title.as_ptr(),
        ws | 0x4000_0000, // WS_CHILD
        0,
        0,
        800,
        h,
        hwnd_parent,
        w_id as usize,
        0,
        0,
    )
}

pub extern "win64" fn CreateStatusWindowW(
    style: i32,
    text: *const u16,
    hwnd_parent: usize,
    w_id: u32,
) -> usize {
    let cls: Vec<u16> = "msctls_statusbar32\0".encode_utf16().collect();
    let empty: [u16; 1] = [0];
    let tptr = if text.is_null() { empty.as_ptr() } else { text };
    crate::CreateWindowExW(
        0,
        cls.as_ptr(),
        tptr,
        (style as u32) | 0x4000_0000,
        0,
        576,
        800,
        24,
        hwnd_parent,
        w_id as usize,
        0,
        0,
    )
}

pub extern "win64" fn CreateStatusWindowA(
    style: i32,
    text: *const u8,
    hwnd_parent: usize,
    w_id: u32,
) -> usize {
    let s = if text.is_null() { String::new() } else { unsafe { obuntu_win_runtime::vfs::read_cstr(text) } };
    let wide: Vec<u16> = s.encode_utf16().chain(std::iter::once(0)).collect();
    CreateStatusWindowW(style, wide.as_ptr(), hwnd_parent, w_id)
}

pub extern "win64" fn InsertMenuItemW(_hmenu: usize, _item: u32, _by_pos: i32, _mii: *const c_void) -> i32 { 1 }
pub extern "win64" fn GetMenuItemInfoW(hmenu: usize, item: u32, by_pos: i32, mii: *mut c_void) -> i32 {
    if mii.is_null() { return 0; }
    let Some(rec) = crate::menu_get_item(hmenu, item, by_pos != 0) else { return 0 };
    unsafe {
        // MENUITEMINFOW (x64): cbSize@0, fMask@4, fType@8, fState@12, wID@16, hSubMenu@24, ..., dwTypeData@56, cch@64
        let base = mii as *mut u8;
        let cb = (base as *const u32).read_unaligned();
        if cb >= 48 {
            (base.add(8) as *mut u32).write_unaligned(rec.flags);
            (base.add(16) as *mut u32).write_unaligned(rec.id as u32);
            (base.add(24) as *mut usize).write_unaligned(rec.submenu);
        }
        if cb >= 68 {
            let buf = (base.add(56) as *const *mut u16).read_unaligned();
            let cch = (base.add(64) as *const u32).read_unaligned() as usize;
            if !buf.is_null() && cch > 0 {
                let written = write_utf16z(buf, cch, &rec.text);
                (base.add(64) as *mut u32).write_unaligned(written as u32);
            } else {
                (base.add(64) as *mut u32).write_unaligned(rec.text.encode_utf16().count() as u32);
            }
        }
    }
    1
}
pub extern "win64" fn EnableMenuItem(_hmenu: usize, _id: u32, _en: u32) -> i32 { 0 }
pub extern "win64" fn CheckMenuItem(_hmenu: usize, _id: u32, _chk: u32) -> u32 { 0 }

pub extern "win64" fn MoveWindow(hwnd: usize, x: i32, y: i32, w: i32, h: i32, _repaint: i32) -> i32 {
    crate::update_window_rect(hwnd, x, y, w, h, true, true);
    1
}
pub extern "win64" fn SetWindowPos(hwnd: usize, _after: usize, x: i32, y: i32, cx: i32, cy: i32, flags: u32) -> i32 {
    let move_xy = (flags & 0x0002) == 0; // SWP_NOMOVE
    let resize_wh = (flags & 0x0001) == 0; // SWP_NOSIZE
    crate::update_window_rect(hwnd, x, y, cx, cy, move_xy, resize_wh);
    1
}
pub extern "win64" fn SetFocus(hwnd: usize) -> usize { crate::set_focus_hwnd(hwnd) }
pub extern "win64" fn GetFocus() -> usize { crate::get_focus_hwnd() }
pub extern "win64" fn GetDesktopWindow() -> usize { 0x0001_0000 }
pub extern "win64" fn MapDialogRect(_hdlg: usize, rc: *mut Rect) -> i32 {
    if !rc.is_null() {
        unsafe {
            (*rc).left = ((*rc).left * 8) / 4;
            (*rc).right = ((*rc).right * 8) / 4;
            (*rc).top = ((*rc).top * 16) / 8;
            (*rc).bottom = ((*rc).bottom * 16) / 8;
        }
    }
    1
}
pub extern "win64" fn AppendMenuA(hmenu: usize, flags: u32, id: usize, item: *const u8) -> i32 {
    let text = if item.is_null() { String::new() } else { unsafe { obuntu_win_runtime::vfs::read_cstr(item) } };
    crate::menu_append(hmenu, flags, id, text);
    1
}
pub extern "win64" fn GetTextMetricsA(_hdc: usize, tm: *mut u8) -> i32 {
    if !tm.is_null() {
        unsafe {
            std::ptr::write_bytes(tm, 0, 56);
            (tm as *mut i32).write_unaligned(16);        // tmHeight
            (tm.add(4) as *mut i32).write_unaligned(13); // tmAscent
            (tm.add(8) as *mut i32).write_unaligned(3);  // tmDescent
            (tm.add(20) as *mut i32).write_unaligned(8); // tmAveCharWidth
            (tm.add(24) as *mut i32).write_unaligned(14);// tmMaxCharWidth
        }
    }
    1
}

pub extern "win64" fn SetActiveWindow(hwnd: usize) -> usize { crate::set_active_hwnd(hwnd) }
pub extern "win64" fn IsDialogMessageA(_hdlg: usize, _msg: *const c_void) -> i32 { 0 }
pub extern "win64" fn IsDialogMessageW(_hdlg: usize, _msg: *const c_void) -> i32 { 0 }

pub extern "win64" fn CreateDialogParamW(
    _hinst: usize,
    _template: usize,
    _parent: usize,
    dlg_proc: usize,
    init_param: isize,
) -> usize {
    let title: Vec<u16> = "OSmund Windows Dialog\0".encode_utf16().collect();
    let cls: Vec<u16> = "OSmundDialog\0".encode_utf16().collect();
    let hwnd = crate::CreateWindowExW(0, cls.as_ptr(), title.as_ptr(), 0, 0, 0, 560, 440, 0, 0, 0, 0);
    if dlg_proc != 0 {
        let f: extern "win64" fn(usize, u32, usize, isize) -> isize = unsafe { std::mem::transmute(dlg_proc) };
        let _ = f(hwnd, 0x0110 /* WM_INITDIALOG */, 0, init_param);
    }
    crate::ShowWindow(hwnd, 5);
    hwnd
}

pub extern "win64" fn CreateDialogParamA(
    hinst: usize,
    template: usize,
    parent: usize,
    dlg_proc: usize,
    init_param: isize,
) -> usize {
    CreateDialogParamW(hinst, template, parent, dlg_proc, init_param)
}

pub extern "win64" fn DialogBoxParamW(
    hinst: usize,
    template: usize,
    parent: usize,
    dlg_proc: usize,
    init_param: isize,
) -> isize {
    let hwnd = CreateDialogParamW(hinst, template, parent, dlg_proc, init_param);
    let mut msg = crate::Msg::default();
    while crate::GetMessageW(&mut msg, 0, 0, 0) > 0 {
        crate::TranslateMessage(&msg);
        crate::DispatchMessageW(&msg);
    }
    crate::DestroyWindow(hwnd);
    0
}

pub extern "win64" fn EndDialog(hdlg: usize, result: isize) -> i32 {
    crate::PostQuitMessage(result as i32);
    crate::DestroyWindow(hdlg);
    1
}

pub extern "win64" fn GetDlgItem(hdlg: usize, id: i32) -> usize {
    if let Some(child) = crate::find_child_by_ctrl_id(hdlg, id as usize) {
        return child;
    }
    hdlg.wrapping_add((id as usize).wrapping_mul(16) + 1)
}
pub extern "win64" fn SetDlgItemTextW(hdlg: usize, id: i32, s: *const u16) -> i32 {
    if let Some(child) = crate::find_child_by_ctrl_id(hdlg, id as usize) {
        return crate::SetWindowTextW(child, s);
    }
    1
}
pub extern "win64" fn SetDlgItemTextA(hdlg: usize, id: i32, s: *const u8) -> i32 {
    if let Some(child) = crate::find_child_by_ctrl_id(hdlg, id as usize) {
        return crate::SetWindowTextA(child, s);
    }
    1
}
pub extern "win64" fn SendDlgItemMessageW(hdlg: usize, id: i32, m: u32, wp: usize, lp: isize) -> isize {
    if let Some(child) = crate::find_child_by_ctrl_id(hdlg, id as usize) {
        return crate::SendMessageW(child, m, wp, lp);
    }
    0
}
pub extern "win64" fn SendDlgItemMessageA(hdlg: usize, id: i32, m: u32, wp: usize, lp: isize) -> isize {
    SendDlgItemMessageW(hdlg, id, m, wp, lp)
}
pub extern "win64" fn CheckDlgButton(hdlg: usize, id: i32, chk: u32) -> i32 {
    if let Some(child) = crate::find_child_by_ctrl_id(hdlg, id as usize) {
        crate::SendMessageW(child, 0x00F1 /* BM_SETCHECK */, chk as usize, 0);
    }
    1
}
pub extern "win64" fn CheckRadioButton(hdlg: usize, first: i32, last: i32, chk: i32) -> i32 {
    for id in first..=last {
        CheckDlgButton(hdlg, id, if id == chk { 1 } else { 0 });
    }
    1
}
pub extern "win64" fn IsDlgButtonChecked(hdlg: usize, id: i32) -> u32 {
    if let Some(child) = crate::find_child_by_ctrl_id(hdlg, id as usize) {
        return crate::SendMessageW(child, 0x00F0 /* BM_GETCHECK */, 0, 0) as u32;
    }
    0
}
pub extern "win64" fn ImageList_AddMasked(_himl: usize, _hbm: usize, _mask: u32) -> i32 { 0 }

pub extern "win64" fn GetActiveWindow() -> usize { crate::get_active_hwnd() }
pub extern "win64" fn GetForegroundWindow() -> usize { crate::get_active_hwnd() }
pub extern "win64" fn EnableWindow(_hwnd: usize, _en: i32) -> i32 { 0 }
pub extern "win64" fn GetDialogBaseUnits() -> i32 { (16 << 16) | 8 }
pub extern "win64" fn RegisterClipboardFormatW(_name: *const u16) -> u32 { 0xC200 }
pub extern "win64" fn LoadBitmapW(_hinst: usize, _name: usize) -> usize { 1 }
pub extern "win64" fn LoadAcceleratorsW(_hinst: usize, _name: usize) -> usize { 0 }
pub extern "win64" fn TranslateAcceleratorW(hwnd: usize, hacc: usize, msg: *const c_void) -> i32 {
    if hacc == 0 || msg.is_null() {
        return 0;
    }
    let m = unsafe { &*(msg as *const crate::Msg) };
    if crate::accel_translate(hwnd, hacc, m) { 1 } else { 0 }
}
pub extern "win64" fn GetClassInfoW(_hinst: usize, _cls: *const u16, _wc: *mut c_void) -> i32 { 0 }
pub extern "win64" fn GetWindowPlacement(_hwnd: usize, wp: *mut u8) -> i32 {
    if !wp.is_null() {
        unsafe {
            std::ptr::write_bytes(wp, 0, 44);
            (wp as *mut u32).write_unaligned(44);
        }
    }
    1
}
pub extern "win64" fn SetWindowPlacement(_hwnd: usize, _wp: *const u8) -> i32 { 1 }
pub extern "win64" fn SystemParametersInfoW(action: u32, _p1: u32, p2: *mut u8, _winini: u32) -> i32 {
    if !p2.is_null() && action == 0x0030 {
        // SPI_GETWORKAREA -> RECT {0, 0, 1920, 1040}
        unsafe {
            *(p2 as *mut Rect) = Rect { left: 0, top: 0, right: 1920, bottom: 1040 };
        }
    }
    1
}

// DPI & Gesture APIs
pub extern "win64" fn GetSystemMetricsForDpi(idx: i32, _dpi: u32) -> i32 {
    crate::GetSystemMetrics(idx)
}
pub extern "win64" fn SystemParametersInfoForDpi(action: u32, p1: u32, p2: *mut u8, winini: u32, _dpi: u32) -> i32 {
    SystemParametersInfoW(action, p1, p2, winini)
}
pub extern "win64" fn AdjustWindowRectExForDpi(rc: *mut Rect, style: u32, menu: i32, ex: u32, _dpi: u32) -> i32 {
    crate::AdjustWindowRectEx(rc, style, menu, ex)
}
pub extern "win64" fn SetWindowCompositionAttribute(_hwnd: usize, _data: *const c_void) -> i32 { 1 }

pub extern "win64" fn GetThreadDpiAwarenessContext() -> usize { (-3isize) as usize } // PER_MONITOR_AWARE
pub extern "win64" fn SetThreadDpiAwarenessContext(ctx: usize) -> usize { ctx }
pub extern "win64" fn GetAwarenessFromDpiAwarenessContext(_ctx: usize) -> u32 { 2 }
pub extern "win64" fn SetGestureConfig(_h: usize, _r: u32, _c: u32, _g: *const c_void, _cb: u32) -> i32 { 1 }
pub extern "win64" fn GetGestureInfo(_h: usize, _gi: *mut c_void) -> i32 { 0 }
pub extern "win64" fn CloseGestureInfoHandle(_h: usize) -> i32 { 1 }

// Common Controls (`comctl32.dll`) + Drag/Drop + UxTheme + DwmApi
pub extern "win64" fn InitCommonControls() {}
pub extern "win64" fn ImageList_Create(_cx: i32, _cy: i32, _flags: u32, _init: i32, _grow: i32) -> usize {
    NEXT_IMGLIST.fetch_add(4, Ordering::Relaxed)
}
pub extern "win64" fn ImageList_Destroy(_himl: usize) -> i32 { 1 }
pub extern "win64" fn ImageList_GetImageCount(_himl: usize) -> i32 { 0 }
pub extern "win64" fn ImageList_Add(_himl: usize, _hbm: usize, _mask: usize) -> i32 { 0 }
pub extern "win64" fn MakeDragList(_h: usize) -> i32 { 1 }
pub extern "win64" fn LBItemFromPt(_h: usize, _pt: u64, _scroll: i32) -> i32 { -1 }
pub extern "win64" fn DrawInsert(_p: usize, _lb: usize, _item: i32) {}

pub extern "win64" fn RegisterDragDrop(_hwnd: usize, _target: *mut c_void) -> i32 { 0 }
pub extern "win64" fn RevokeDragDrop(_hwnd: usize) -> i32 { 0 }
pub extern "win64" fn SHGetSpecialFolderLocation(_hwnd: usize, _csidl: i32, ppidl: *mut *mut c_void) -> i32 {
    if !ppidl.is_null() { unsafe { *ppidl = std::ptr::null_mut() }; }
    0x8000_4005u32 as i32
}

pub extern "win64" fn IsAppThemed() -> i32 { 1 }
pub extern "win64" fn IsThemeActive() -> i32 { 1 }
pub extern "win64" fn OpenThemeData(_hwnd: usize, _cls: *const u16) -> usize { 0 }
pub extern "win64" fn CloseThemeData(_ht: usize) -> i32 { 0 }
pub extern "win64" fn DrawThemeBackground(_ht: usize, _hdc: usize, _part: i32, _state: i32, _rc: *const Rect, _clip: *const Rect) -> i32 { 0 }
pub extern "win64" fn IsThemeBackgroundPartiallyTransparent(_ht: usize, _p: i32, _s: i32) -> i32 { 0 }
pub extern "win64" fn GetThemeColor(_ht: usize, _p: i32, _s: i32, _prop: i32, out: *mut u32) -> i32 {
    if !out.is_null() { unsafe { *out = 0x0020_2020 }; }
    0
}
pub extern "win64" fn DwmDefWindowProc(hwnd: usize, msg: u32, wp: usize, lp: isize, res: *mut isize) -> i32 {
    if !res.is_null() { unsafe { *res = DefWindowProcW(hwnd, msg, wp, lp) }; }
    0
}
pub extern "win64" fn DwmGetWindowAttribute(_hwnd: usize, _attr: u32, _pv: *mut c_void, _cb: u32) -> i32 { 0 }

// ---------- SumatraPDF & Notepad++ Extended Win32 GUI / GDI / GDI+ / ComCtl32 / Shlwapi ----------

pub extern "win64" fn GdipAlloc(size: usize) -> *mut u8 {
    obuntu_win_ntdll::RtlAllocateHeap(0x10000, 0x08, size.max(1))
}
pub extern "win64" fn GdipFree(ptr: *mut u8) {
    let _ = obuntu_win_ntdll::RtlFreeHeap(0x10000, 0, ptr);
}
static NEXT_GDIP: AtomicUsize = AtomicUsize::new(0x6D20_0001);
pub extern "win64" fn GdipCreateBitmapFromScan0(
    _w: i32,
    _h: i32,
    _stride: i32,
    _fmt: i32,
    _scan0: *mut u8,
    bitmap: *mut usize,
) -> i32 {
    if !bitmap.is_null() { unsafe { *bitmap = NEXT_GDIP.fetch_add(4, Ordering::Relaxed) }; }
    0
}
pub extern "win64" fn GdipGetImageGraphicsContext(_img: usize, gfx: *mut usize) -> i32 {
    if !gfx.is_null() { unsafe { *gfx = NEXT_GDIP.fetch_add(4, Ordering::Relaxed) }; }
    0
}
pub extern "win64" fn GdipOk2(_a: usize, _b: i32) -> i32 { 0 }
pub extern "win64" fn GdipOk1(_a: usize) -> i32 { 0 }
pub extern "win64" fn GdipGraphicsClear(_g: usize, _argb: u32) -> i32 { 0 }
pub extern "win64" fn GdipCreateSolidFill(_argb: u32, brush: *mut usize) -> i32 {
    if !brush.is_null() { unsafe { *brush = NEXT_GDIP.fetch_add(4, Ordering::Relaxed) }; }
    0
}
pub extern "win64" fn GdipCreatePen1(_argb: u32, _w: f32, _u: i32, pen: *mut usize) -> i32 {
    if !pen.is_null() { unsafe { *pen = NEXT_GDIP.fetch_add(4, Ordering::Relaxed) }; }
    0
}
pub extern "win64" fn GdipCreateFromHDC(_hdc: usize, gfx: *mut usize) -> i32 {
    if !gfx.is_null() { unsafe { *gfx = NEXT_GDIP.fetch_add(4, Ordering::Relaxed) }; }
    0
}
pub extern "win64" fn GdipTranslateWorldTransform(_g: usize, _dx: f32, _dy: f32, _order: i32) -> i32 { 0 }
pub extern "win64" fn GdipDrawLineI(_g: usize, _pen: usize, _x1: i32, _y1: i32, _x2: i32, _y2: i32) -> i32 { 0 }
pub extern "win64" fn GdipDrawRectangleI(_g: usize, _pen: usize, _x: i32, _y: i32, _w: i32, _h: i32) -> i32 { 0 }
pub extern "win64" fn GdipFillRectangleI(_g: usize, _brush: usize, _x: i32, _y: i32, _w: i32, _h: i32) -> i32 { 0 }
pub extern "win64" fn GdipDrawImageRectI(_g: usize, _img: usize, _x: i32, _y: i32, _w: i32, _h: i32) -> i32 { 0 }

static NEXT_ACCEL: AtomicUsize = AtomicUsize::new(0xAC00_0001);
static NEXT_FONT: AtomicUsize = AtomicUsize::new(0xF000_0001);
static NEXT_DIB: AtomicUsize = AtomicUsize::new(0xD1B0_0001);

pub extern "win64" fn CreateAcceleratorTableW(paccel: *const c_void, c: i32) -> usize {
    let h = NEXT_ACCEL.fetch_add(4, Ordering::Relaxed);
    if !paccel.is_null() && c > 0 {
        let slice = unsafe { std::slice::from_raw_parts(paccel as *const crate::AccelEntry, (c as usize).min(2048)) };
        crate::accel_create(h, slice.to_vec());
    }
    h
}
pub extern "win64" fn DestroyAcceleratorTable(h: usize) -> i32 {
    if crate::accel_destroy(h) { 1 } else { 0 }
}
pub extern "win64" fn ShowScrollBar(_hwnd: usize, _bar: i32, _show: i32) -> i32 { 1 }
pub extern "win64" fn GetMenuItemCount(hmenu: usize) -> i32 { crate::menu_count(hmenu) }
pub extern "win64" fn RemoveMenu(hmenu: usize, pos: u32, flags: u32) -> i32 {
    if crate::menu_remove(hmenu, pos, flags) { 1 } else { 0 }
}
pub extern "win64" fn GetParent(hwnd: usize) -> usize { crate::window_parent(hwnd) }
pub extern "win64" fn SetRectEmpty(rc: *mut Rect) -> i32 {
    if rc.is_null() { return 0; }
    unsafe { *rc = Rect { left: 0, top: 0, right: 0, bottom: 0 }; }
    1
}
pub extern "win64" fn OffsetRect(rc: *mut Rect, dx: i32, dy: i32) -> i32 {
    if rc.is_null() { return 0; }
    unsafe {
        (*rc).left += dx;
        (*rc).right += dx;
        (*rc).top += dy;
        (*rc).bottom += dy;
    }
    1
}
pub extern "win64" fn CallWindowProcW(proc: usize, hwnd: usize, msg: u32, wp: usize, lp: isize) -> isize {
    if proc == 0 {
        return DefWindowProcW(hwnd, msg, wp, lp);
    }
    let f: extern "win64" fn(usize, u32, usize, isize) -> isize = unsafe { std::mem::transmute(proc) };
    f(hwnd, msg, wp, lp)
}
pub extern "win64" fn GetWindowThreadProcessId(_hwnd: usize, pid: *mut u32) -> u32 {
    if !pid.is_null() { unsafe { *pid = std::process::id() }; }
    1
}
pub extern "win64" fn ClientToScreen(hwnd: usize, pt: *mut i32) -> i32 {
    if pt.is_null() { return 0; }
    unsafe {
        let (sx, sy) = crate::client_to_screen_pt(hwnd, *pt, *pt.add(1));
        *pt = sx;
        *pt.add(1) = sy;
    }
    1
}
pub extern "win64" fn ScreenToClient(hwnd: usize, pt: *mut i32) -> i32 {
    if pt.is_null() { return 0; }
    unsafe {
        let (cx, cy) = crate::screen_to_client_pt(hwnd, *pt, *pt.add(1));
        *pt = cx;
        *pt.add(1) = cy;
    }
    1
}
pub extern "win64" fn MapWindowPoints(from: usize, to: usize, pts: *mut i32, c: u32) -> i32 {
    if pts.is_null() || c == 0 { return 0; }
    let (fx, fy) = if from != 0 { crate::client_to_screen_pt(from, 0, 0) } else { (0, 0) };
    let (tx, ty) = if to != 0 { crate::client_to_screen_pt(to, 0, 0) } else { (0, 0) };
    let dx = fx - tx;
    let dy = fy - ty;
    for i in 0..(c as usize) {
        unsafe {
            *pts.add(i * 2) += dx;
            *pts.add(i * 2 + 1) += dy;
        }
    }
    ((dy & 0xFFFF) << 16) | (dx & 0xFFFF)
}
pub extern "win64" fn GetCursorPos(pt: *mut i32) -> i32 {
    if !pt.is_null() {
        let (x, y) = crate::get_cursor_pos_xy();
        unsafe { *pt = x; *pt.add(1) = y; }
    }
    1
}
pub extern "win64" fn GetKeyState(vk: i32) -> i16 { crate::get_key_state_vk(vk) }
pub extern "win64" fn SetTimer(hwnd: usize, id: usize, ms: u32, proc: usize) -> usize {
    crate::timer_set(hwnd, id, ms, proc)
}
pub extern "win64" fn KillTimer(hwnd: usize, id: usize) -> i32 {
    if crate::timer_kill(hwnd, id) { 1 } else { 0 }
}
pub extern "win64" fn MonitorFromWindow(_hwnd: usize, _flags: u32) -> usize { 0x4D00_0001 }
pub extern "win64" fn MonitorFromRect(_rc: *const Rect, _flags: u32) -> usize { 0x4D00_0001 }
pub extern "win64" fn GetMonitorInfoW(_hmon: usize, mi: *mut u8) -> i32 {
    if mi.is_null() { return 0; }
    unsafe {
        let cb = (mi as *const u32).read_unaligned();
        if cb >= 40 {
            let r = Rect { left: 0, top: 0, right: 1920, bottom: 1080 };
            (mi.add(4) as *mut Rect).write_unaligned(r);
            (mi.add(20) as *mut Rect).write_unaligned(r);
            (mi.add(36) as *mut u32).write_unaligned(1); // MONITORINFOF_PRIMARY
        }
    }
    1
}
pub extern "win64" fn EnumDisplayMonitors(
    _hdc: usize,
    _clip: *const Rect,
    cb: usize,
    data: isize,
) -> i32 {
    if cb != 0 {
        let mut r = Rect { left: 0, top: 0, right: 1920, bottom: 1080 };
        let f: extern "win64" fn(usize, usize, *mut Rect, isize) -> i32 = unsafe { std::mem::transmute(cb) };
        let _ = f(0x4D00_0001, 0, &mut r, data);
    }
    1
}
pub extern "win64" fn IsWindowUnicode(_hwnd: usize) -> i32 { 1 }
pub extern "win64" fn IsWindowEnabled(_hwnd: usize) -> i32 { 1 }
pub extern "win64" fn IsZoomed(_hwnd: usize) -> i32 { 0 }
pub extern "win64" fn SetForegroundWindow(_hwnd: usize) -> i32 { 1 }
pub extern "win64" fn BringWindowToTop(_hwnd: usize) -> i32 { 1 }
pub extern "win64" fn RedrawWindow(_hwnd: usize, _rc: *const Rect, _rgn: usize, _flags: u32) -> i32 { 1 }

static WINDOW_PROPS: OnceLock<Mutex<HashMap<(usize, String), usize>>> = OnceLock::new();
fn prop_key(name: usize) -> String {
    if name < 0x10000 { format!("#{name}") } else { unsafe { obuntu_win_runtime::vfs::read_utf16z(name as *const u16) } }
}
pub extern "win64" fn SetPropW(hwnd: usize, name: usize, val: usize) -> i32 {
    WINDOW_PROPS.get_or_init(|| Mutex::new(HashMap::new())).lock().unwrap().insert((hwnd, prop_key(name)), val);
    1
}
pub extern "win64" fn GetPropW(hwnd: usize, name: usize) -> usize {
    WINDOW_PROPS.get_or_init(|| Mutex::new(HashMap::new())).lock().unwrap().get(&(hwnd, prop_key(name))).copied().unwrap_or(0)
}
pub extern "win64" fn RemovePropW(hwnd: usize, name: usize) -> usize {
    WINDOW_PROPS.get_or_init(|| Mutex::new(HashMap::new())).lock().unwrap().remove(&(hwnd, prop_key(name))).unwrap_or(0)
}

pub extern "win64" fn CreateFontIndirectW(_lf: *const c_void) -> usize {
    NEXT_FONT.fetch_add(4, Ordering::Relaxed)
}

pub extern "win64" fn GetTextExtentPoint32W(
    _hdc: usize,
    text: *const u16,
    c: i32,
    size_out: *mut i32,
) -> i32 {
    if size_out.is_null() { return 0; }
    let len = if c >= 0 {
        c as i32
    } else if !text.is_null() {
        unsafe { obuntu_win_runtime::vfs::read_utf16z(text).chars().count() as i32 }
    } else {
        0
    };
    unsafe {
        *size_out = len.saturating_mul(8);
        *size_out.add(1) = 16;
    }
    1
}

pub extern "win64" fn CreateDIBSection(
    _hdc: usize,
    pbmi: *const u8,
    _usage: u32,
    ppv_bits: *mut *mut u8,
    _hsection: usize,
    _offset: u32,
) -> usize {
    let (w, h, bpp, top_down) = if !pbmi.is_null() {
        unsafe {
            let bi_w = (pbmi.add(4) as *const i32).read_unaligned().unsigned_abs().max(1);
            let bi_h_raw = (pbmi.add(8) as *const i32).read_unaligned();
            let bi_h = bi_h_raw.unsigned_abs().max(1);
            let bi_bpp = (pbmi.add(14) as *const u16).read_unaligned().max(32) as u32;
            (bi_w.min(4096) as usize, bi_h.min(4096) as usize, bi_bpp as usize, bi_h_raw < 0)
        }
    } else {
        (64, 64, 32, true)
    };
    let stride = ((w * bpp + 31) / 32) * 4;
    let total = stride.saturating_mul(h).max(64);
    let bits = obuntu_win_ntdll::RtlAllocateHeap(0x10000, 0x08, total);
    if !ppv_bits.is_null() {
        unsafe { *ppv_bits = bits };
    }
    let _ = &NEXT_DIB;
    crate::register_dib_bitmap(w as u32, h as u32, bits as usize, top_down)
}

pub extern "win64" fn CreateBitmap(w: i32, h: i32, _planes: u32, _bpp: u32, _bits: *const u8) -> usize {
    crate::register_plain_bitmap(w.max(1) as u32, h.max(1) as u32)
}
pub extern "win64" fn CreatePatternBrush(_hbm: usize) -> usize { crate::GetStockObject(4) }
pub extern "win64" fn BitBlt(
    dst: usize,
    dx: i32,
    dy: i32,
    w: i32,
    h: i32,
    src: usize,
    sx: i32,
    sy: i32,
    _rop: u32,
) -> i32 {
    crate::blit_dc(dst, dx, dy, w, h, src, sx, sy)
}
pub extern "win64" fn StretchBlt(
    dst: usize,
    dx: i32,
    dy: i32,
    dw: i32,
    dh: i32,
    src: usize,
    sx: i32,
    sy: i32,
    _sw: i32,
    _sh: i32,
    _rop: u32,
) -> i32 {
    crate::blit_dc(dst, dx, dy, dw, dh, src, sx, sy)
}

pub extern "win64" fn GetClassInfoExW(_inst: usize, _cls: *const u16, _wc: *mut c_void) -> i32 { 0 }
pub extern "win64" fn SetClassLongPtrW(_hwnd: usize, _idx: i32, _val: isize) -> isize { 0 }
pub extern "win64" fn GetClassLongPtrW(_hwnd: usize, _idx: i32) -> isize { 0 }
pub extern "win64" fn HideCaret(_hwnd: usize) -> i32 { 1 }
pub extern "win64" fn ShowCaret(_hwnd: usize) -> i32 { 1 }
pub extern "win64" fn GetCaretBlinkTime() -> u32 { 530 }
pub extern "win64" fn GetDlgCtrlID(hwnd: usize) -> i32 { crate::get_dlg_ctrl_id(hwnd) }
pub extern "win64" fn DragAcceptFiles(_hwnd: usize, _accept: i32) {}
pub extern "win64" fn SetParent(hwnd: usize, parent: usize) -> usize { crate::set_window_parent(hwnd, parent) }
pub extern "win64" fn IsChild(parent: usize, hwnd: usize) -> i32 { if crate::is_child_of(parent, hwnd) { 1 } else { 0 } }
pub extern "win64" fn BeginDeferWindowPos(_n: i32) -> usize { 0xDF00_0001 }
pub extern "win64" fn DeferWindowPos(
    hdwp: usize,
    hwnd: usize,
    after: usize,
    x: i32,
    y: i32,
    cx: i32,
    cy: i32,
    flags: u32,
) -> usize {
    let _ = SetWindowPos(hwnd, after, x, y, cx, cy, flags);
    hdwp
}
pub extern "win64" fn EndDeferWindowPos(_hdwp: usize) -> i32 { 1 }
pub extern "win64" fn GetUpdateRect(_hwnd: usize, rc: *mut Rect, _erase: i32) -> i32 {
    if !rc.is_null() { unsafe { *rc = Rect { left: 0, top: 0, right: 800, bottom: 600 }; } }
    0
}
pub extern "win64" fn WindowFromDC(hdc: usize) -> usize { crate::window_from_dc(hdc) }
pub extern "win64" fn GetAncestor(hwnd: usize, flags: u32) -> usize { crate::get_ancestor(hwnd, flags) }
pub extern "win64" fn SetTextAlign(_hdc: usize, _align: u32) -> u32 { 0 }
pub extern "win64" fn ImageList_GetIconSize(_himl: usize, cx: *mut i32, cy: *mut i32) -> i32 {
    if !cx.is_null() { unsafe { *cx = 16 }; }
    if !cy.is_null() { unsafe { *cy = 16 }; }
    1
}
pub extern "win64" fn ImageList_Draw(_himl: usize, _i: i32, _hdc: usize, _x: i32, _y: i32, _style: u32) -> i32 { 1 }
pub extern "win64" fn ImageList_ReplaceIcon(_himl: usize, idx: i32, _hicon: usize) -> i32 {
    if idx < 0 { 0 } else { idx }
}
static NEXT_ICON: AtomicUsize = AtomicUsize::new(0x1C00_0001);
static NEXT_HOOK: AtomicUsize = AtomicUsize::new(0x4000_0001);
pub extern "win64" fn LoadIconWithScaleDown(
    _hinst: usize,
    _name: usize,
    _cx: i32,
    _cy: i32,
    out_icon: *mut usize,
) -> i32 {
    if !out_icon.is_null() {
        unsafe { *out_icon = NEXT_ICON.fetch_add(4, Ordering::Relaxed) };
    }
    0 // S_OK
}
pub extern "win64" fn LoadIconMetric(
    hinst: usize,
    name: usize,
    _lims: i32,
    out_icon: *mut usize,
) -> i32 {
    LoadIconWithScaleDown(hinst, name, 16, 16, out_icon)
}
pub extern "win64" fn DestroyIcon(_hicon: usize) -> i32 { 1 }
pub extern "win64" fn GetSysColorBrush(_idx: i32) -> usize { crate::GetStockObject(4) }
pub extern "win64" fn SetWindowsHookExW(_id: i32, _proc: usize, _hmod: usize, _tid: u32) -> usize {
    NEXT_HOOK.fetch_add(4, Ordering::Relaxed)
}
pub extern "win64" fn UnhookWindowsHookEx(_hhk: usize) -> i32 { 1 }
pub extern "win64" fn CallNextHookEx(_hhk: usize, _code: i32, _wp: usize, _lp: isize) -> isize { 0 }
pub extern "win64" fn EnumFontFamiliesExW(_hdc: usize, _lf: *const c_void, _cb: usize, _lp: isize, _fl: u32) -> i32 { 1 }
pub extern "win64" fn PathIsNetworkPathW(_path: *const u16) -> i32 { 0 }
pub extern "win64" fn PathIsRelativeW(path: *const u16) -> i32 {
    if path.is_null() { return 1; }
    let s = unsafe { obuntu_win_runtime::vfs::read_utf16z(path) };
    if s.starts_with('\\') || s.starts_with('/') || (s.len() >= 2 && s.as_bytes()[1] == b':') { 0 } else { 1 }
}
pub extern "win64" fn PathFindFileNameW(path: *const u16) -> *const u16 {
    if path.is_null() { return std::ptr::null(); }
    let mut last = path;
    let mut cur = path;
    loop {
        let ch = unsafe { *cur };
        if ch == 0 { break; }
        if (ch == b'\\' as u16 || ch == b'/' as u16) && unsafe { *cur.add(1) } != 0 {
            last = unsafe { cur.add(1) };
        }
        cur = unsafe { cur.add(1) };
    }
    last
}
pub extern "win64" fn PathFindExtensionW(path: *const u16) -> *const u16 {
    if path.is_null() { return std::ptr::null(); }
    let mut cur = path;
    let mut dot = std::ptr::null();
    loop {
        let ch = unsafe { *cur };
        if ch == 0 { break; }
        if ch == b'.' as u16 {
            dot = cur;
        } else if ch == b'\\' as u16 || ch == b'/' as u16 || ch == b' ' as u16 {
            dot = std::ptr::null();
        }
        cur = unsafe { cur.add(1) };
    }
    if dot.is_null() { cur } else { dot }
}
pub extern "win64" fn wsprintfW(out: *mut u16, fmt: *const u16, a1: u64, a2: u64) -> i32 {
    if out.is_null() || fmt.is_null() { return 0; }
    let f = unsafe { obuntu_win_runtime::vfs::read_utf16z(fmt) };
    let args = [a1, a2];
    let mut res = String::with_capacity(f.len() + 16);
    let chars: Vec<char> = f.chars().collect();
    let mut i = 0;
    let mut ai = 0;
    while i < chars.len() {
        if chars[i] != '%' {
            res.push(chars[i]);
            i += 1;
            continue;
        }
        i += 1;
        if i >= chars.len() { break; }
        if chars[i] == '%' { res.push('%'); i += 1; continue; }
        while i < chars.len() && "-+ #0123456789.*lhI".contains(chars[i]) { i += 1; }
        if i >= chars.len() { break; }
        let spec = chars[i];
        i += 1;
        let v = args.get(ai).copied().unwrap_or(0);
        ai += 1;
        match spec {
            'd' | 'i' => res.push_str(&(v as i64).to_string()),
            'u' => res.push_str(&v.to_string()),
            'x' => res.push_str(&format!("{v:x}")),
            'X' => res.push_str(&format!("{v:X}")),
            's' | 'S' => {
                if v != 0 {
                    res.push_str(&unsafe { obuntu_win_runtime::vfs::read_utf16z(v as *const u16) });
                }
            }
            'c' => { if let Some(c) = char::from_u32(v as u32) { res.push(c); } }
            _ => res.push(spec),
        }
    }
    unsafe { write_utf16z(out, 1024, &res) as i32 }
}

pub extern "win64" fn SHGetFileInfoW(
    _path: *const u16,
    _attrs: u32,
    psfi: *mut u8,
    cb: u32,
    _flags: u32,
) -> usize {
    if !psfi.is_null() && cb > 0 {
        unsafe { std::ptr::write_bytes(psfi, 0, cb as usize) };
    }
    0
}

pub extern "win64" fn SHGetValueW(
    _hkey: usize,
    _sub: *const u16,
    _val: *const u16,
    _ty: *mut u32,
    _data: *mut u8,
    _cb: *mut u32,
) -> i32 {
    2 // ERROR_FILE_NOT_FOUND
}
pub extern "win64" fn SHSetValueW(_h: usize, _s: *const u16, _v: *const u16, _t: u32, _d: *const u8, _c: u32) -> i32 { 0 }
pub extern "win64" fn SHDeleteValueW(_h: usize, _s: *const u16, _v: *const u16) -> i32 { 0 }
pub extern "win64" fn SHDeleteKeyW(_h: usize, _s: *const u16) -> i32 { 0 }

// ComCtl32 Window Subclassing (also exported by ordinals #410, #411, #412, #413!)
pub extern "win64" fn SetWindowSubclass(hwnd: usize, proc: usize, uid: usize, ref_data: usize) -> i32 {
    if crate::set_window_subclass_entry(hwnd, proc, uid, ref_data) { 1 } else { 0 }
}
pub extern "win64" fn GetWindowSubclass(hwnd: usize, proc: usize, uid: usize, ref_out: *mut usize) -> i32 {
    if let Some(val) = crate::get_window_subclass_entry(hwnd, proc, uid) {
        if !ref_out.is_null() { unsafe { *ref_out = val }; }
        1
    } else {
        0
    }
}
pub extern "win64" fn RemoveWindowSubclass(hwnd: usize, proc: usize, uid: usize) -> i32 {
    if crate::remove_window_subclass_entry(hwnd, proc, uid) { 1 } else { 0 }
}
pub extern "win64" fn DefSubclassProc(hwnd: usize, msg: u32, wp: usize, lp: isize) -> isize {
    crate::dispatch_subclass_next(hwnd, msg, wp, lp)
}

pub fn register_symbols(reg: &SymbolRegistry) {
    reg.register_many(
        "user32.dll",
        &[
            ("LoadStringW", LoadStringW as *const () as usize),
            ("LoadStringA", LoadStringA as *const () as usize),
            ("CreateMenu", CreateMenu as *const () as usize),
            ("CreatePopupMenu", CreatePopupMenu as *const () as usize),
            ("DestroyMenu", DestroyMenu as *const () as usize),
            ("GetMenu", GetMenu as *const () as usize),
            ("SetMenu", SetMenu as *const () as usize),
            ("GetSubMenu", GetSubMenu as *const () as usize),
            ("AppendMenuW", AppendMenuW as *const () as usize),
            ("AppendMenuA", AppendMenuA as *const () as usize),
            ("GetDesktopWindow", GetDesktopWindow as *const () as usize),
            ("MapDialogRect", MapDialogRect as *const () as usize),
            ("InsertMenuItemW", InsertMenuItemW as *const () as usize),
            ("GetMenuItemInfoW", GetMenuItemInfoW as *const () as usize),
            ("EnableMenuItem", EnableMenuItem as *const () as usize),
            ("CheckMenuItem", CheckMenuItem as *const () as usize),
            ("GetMenuItemCount", GetMenuItemCount as *const () as usize),
            ("RemoveMenu", RemoveMenu as *const () as usize),
            ("MoveWindow", MoveWindow as *const () as usize),
            ("SetWindowPos", SetWindowPos as *const () as usize),
            ("SetFocus", SetFocus as *const () as usize),
            ("GetFocus", GetFocus as *const () as usize),
            ("SetActiveWindow", SetActiveWindow as *const () as usize),
            ("IsDialogMessageA", IsDialogMessageA as *const () as usize),
            ("IsDialogMessageW", IsDialogMessageW as *const () as usize),
            ("CreateDialogParamW", CreateDialogParamW as *const () as usize),
            ("CreateDialogParamA", CreateDialogParamA as *const () as usize),
            ("DialogBoxParamW", DialogBoxParamW as *const () as usize),
            ("DialogBoxParamA", DialogBoxParamW as *const () as usize),
            ("EndDialog", EndDialog as *const () as usize),
            ("GetDlgItem", GetDlgItem as *const () as usize),
            ("SetDlgItemTextW", SetDlgItemTextW as *const () as usize),
            ("SetDlgItemTextA", SetDlgItemTextA as *const () as usize),
            ("SendDlgItemMessageW", SendDlgItemMessageW as *const () as usize),
            ("SendDlgItemMessageA", SendDlgItemMessageA as *const () as usize),
            ("CheckDlgButton", CheckDlgButton as *const () as usize),
            ("CheckRadioButton", CheckRadioButton as *const () as usize),
            ("IsDlgButtonChecked", IsDlgButtonChecked as *const () as usize),
            ("GetActiveWindow", GetActiveWindow as *const () as usize),
            ("GetForegroundWindow", GetForegroundWindow as *const () as usize),
            ("EnableWindow", EnableWindow as *const () as usize),
            ("GetDialogBaseUnits", GetDialogBaseUnits as *const () as usize),
            ("RegisterClipboardFormatW", RegisterClipboardFormatW as *const () as usize),
            ("LoadBitmapW", LoadBitmapW as *const () as usize),
            ("LoadAcceleratorsW", LoadAcceleratorsW as *const () as usize),
            ("CreateAcceleratorTableW", CreateAcceleratorTableW as *const () as usize),
            ("DestroyAcceleratorTable", DestroyAcceleratorTable as *const () as usize),
            ("TranslateAcceleratorW", TranslateAcceleratorW as *const () as usize),
            ("GetClassInfoW", GetClassInfoW as *const () as usize),
            ("GetWindowPlacement", GetWindowPlacement as *const () as usize),
            ("SetWindowPlacement", SetWindowPlacement as *const () as usize),
            ("SystemParametersInfoW", SystemParametersInfoW as *const () as usize),
            ("GetThreadDpiAwarenessContext", GetThreadDpiAwarenessContext as *const () as usize),
            ("GetSystemMetricsForDpi", GetSystemMetricsForDpi as *const () as usize),
            ("SystemParametersInfoForDpi", SystemParametersInfoForDpi as *const () as usize),
            ("AdjustWindowRectExForDpi", AdjustWindowRectExForDpi as *const () as usize),
            ("SetWindowCompositionAttribute", SetWindowCompositionAttribute as *const () as usize),
            ("SetThreadDpiAwarenessContext", SetThreadDpiAwarenessContext as *const () as usize),
            ("GetAwarenessFromDpiAwarenessContext", GetAwarenessFromDpiAwarenessContext as *const () as usize),
            ("SetGestureConfig", SetGestureConfig as *const () as usize),
            ("GetGestureInfo", GetGestureInfo as *const () as usize),
            ("CloseGestureInfoHandle", CloseGestureInfoHandle as *const () as usize),
            ("ShowScrollBar", ShowScrollBar as *const () as usize),
            ("GetParent", GetParent as *const () as usize),
            ("SetRectEmpty", SetRectEmpty as *const () as usize),
            ("OffsetRect", OffsetRect as *const () as usize),
            ("CallWindowProcW", CallWindowProcW as *const () as usize),
            ("GetWindowThreadProcessId", GetWindowThreadProcessId as *const () as usize),
            ("ClientToScreen", ClientToScreen as *const () as usize),
            ("ScreenToClient", ScreenToClient as *const () as usize),
            ("MapWindowPoints", MapWindowPoints as *const () as usize),
            ("GetCursorPos", GetCursorPos as *const () as usize),
            ("GetKeyState", GetKeyState as *const () as usize),
            ("SetTimer", SetTimer as *const () as usize),
            ("KillTimer", KillTimer as *const () as usize),
            ("MonitorFromWindow", MonitorFromWindow as *const () as usize),
            ("MonitorFromRect", MonitorFromRect as *const () as usize),
            ("GetMonitorInfoW", GetMonitorInfoW as *const () as usize),
            ("EnumDisplayMonitors", EnumDisplayMonitors as *const () as usize),
            ("IsWindowUnicode", IsWindowUnicode as *const () as usize),
            ("IsWindowEnabled", IsWindowEnabled as *const () as usize),
            ("IsZoomed", IsZoomed as *const () as usize),
            ("SetForegroundWindow", SetForegroundWindow as *const () as usize),
            ("BringWindowToTop", BringWindowToTop as *const () as usize),
            ("RedrawWindow", RedrawWindow as *const () as usize),
            ("SetPropW", SetPropW as *const () as usize),
            ("GetPropW", GetPropW as *const () as usize),
            ("RemovePropW", RemovePropW as *const () as usize),
            ("GetClassInfoExW", GetClassInfoExW as *const () as usize),
            ("SetClassLongPtrW", SetClassLongPtrW as *const () as usize),
            ("GetClassLongPtrW", GetClassLongPtrW as *const () as usize),
            ("HideCaret", HideCaret as *const () as usize),
            ("ShowCaret", ShowCaret as *const () as usize),
            ("GetCaretBlinkTime", GetCaretBlinkTime as *const () as usize),
            ("GetDlgCtrlID", GetDlgCtrlID as *const () as usize),
            ("SetParent", SetParent as *const () as usize),
            ("IsChild", IsChild as *const () as usize),
            ("BeginDeferWindowPos", BeginDeferWindowPos as *const () as usize),
            ("DeferWindowPos", DeferWindowPos as *const () as usize),
            ("EndDeferWindowPos", EndDeferWindowPos as *const () as usize),
            ("GetUpdateRect", GetUpdateRect as *const () as usize),
            ("WindowFromDC", WindowFromDC as *const () as usize),
            ("GetAncestor", GetAncestor as *const () as usize),
            ("wsprintfW", wsprintfW as *const () as usize),
            ("DestroyIcon", DestroyIcon as *const () as usize),
            ("GetSysColorBrush", GetSysColorBrush as *const () as usize),
            ("SetWindowsHookExW", SetWindowsHookExW as *const () as usize),
            ("UnhookWindowsHookEx", UnhookWindowsHookEx as *const () as usize),
            ("CallNextHookEx", CallNextHookEx as *const () as usize),
            ("GetMenuItemID", GetMenuItemID as *const () as usize),
        ],
    );
    reg.register_many(
        "comctl32.dll",
        &[
            ("InitCommonControls", InitCommonControls as *const () as usize),
            ("CreateToolbarEx", CreateToolbarEx as *const () as usize),
            ("CreateStatusWindowW", CreateStatusWindowW as *const () as usize),
            ("CreateStatusWindowA", CreateStatusWindowA as *const () as usize),
            ("ImageList_Create", ImageList_Create as *const () as usize),
            ("ImageList_Destroy", ImageList_Destroy as *const () as usize),
            ("ImageList_GetImageCount", ImageList_GetImageCount as *const () as usize),
            ("ImageList_Add", ImageList_Add as *const () as usize),
            ("ImageList_AddMasked", ImageList_AddMasked as *const () as usize),
            ("ImageList_GetIconSize", ImageList_GetIconSize as *const () as usize),
            ("ImageList_Draw", ImageList_Draw as *const () as usize),
            ("ImageList_ReplaceIcon", ImageList_ReplaceIcon as *const () as usize),
            ("LoadIconMetric", LoadIconMetric as *const () as usize),
            ("LoadIconWithScaleDown", LoadIconWithScaleDown as *const () as usize),
            ("MakeDragList", MakeDragList as *const () as usize),
            ("LBItemFromPt", LBItemFromPt as *const () as usize),
            ("DrawInsert", DrawInsert as *const () as usize),
            ("SetWindowSubclass", SetWindowSubclass as *const () as usize),
            ("GetWindowSubclass", GetWindowSubclass as *const () as usize),
            ("RemoveWindowSubclass", RemoveWindowSubclass as *const () as usize),
            ("DefSubclassProc", DefSubclassProc as *const () as usize),
        ],
    );
    // Standard comctl32.dll ordinals (#17=InitCommonControlsEx, #380=LoadIconMetric, #381=LoadIconWithScaleDown, #410..413=Subclass)
    reg.register_ordinals(
        "comctl32.dll",
        &[
            (17, InitCommonControlsEx as *const () as usize),
            (380, LoadIconMetric as *const () as usize),
            (381, LoadIconWithScaleDown as *const () as usize),
            (410, SetWindowSubclass as *const () as usize),
            (411, GetWindowSubclass as *const () as usize),
            (412, RemoveWindowSubclass as *const () as usize),
            (413, DefSubclassProc as *const () as usize),
        ],
    );
    reg.register_many(
        "ole32.dll",
        &[
            ("RegisterDragDrop", RegisterDragDrop as *const () as usize),
            ("RevokeDragDrop", RevokeDragDrop as *const () as usize),
        ],
    );
    reg.register_many(
        "shell32.dll",
        &[
            ("SHGetSpecialFolderLocation", SHGetSpecialFolderLocation as *const () as usize),
            ("SHGetFileInfoW", SHGetFileInfoW as *const () as usize),
            ("DragAcceptFiles", DragAcceptFiles as *const () as usize),
        ],
    );
    reg.register_many(
        "shlwapi.dll",
        &[
            ("SHGetValueW", SHGetValueW as *const () as usize),
            ("SHSetValueW", SHSetValueW as *const () as usize),
            ("SHDeleteValueW", SHDeleteValueW as *const () as usize),
            ("SHDeleteKeyW", SHDeleteKeyW as *const () as usize),
            ("PathIsNetworkPathW", PathIsNetworkPathW as *const () as usize),
            ("PathIsRelativeW", PathIsRelativeW as *const () as usize),
            ("PathFindFileNameW", PathFindFileNameW as *const () as usize),
            ("PathFindExtensionW", PathFindExtensionW as *const () as usize),
        ],
    );
    reg.register_many(
        "gdiplus.dll",
        &[
            ("GdipAlloc", GdipAlloc as *const () as usize),
            ("GdipFree", GdipFree as *const () as usize),
            ("GdipCreateBitmapFromScan0", GdipCreateBitmapFromScan0 as *const () as usize),
            ("GdipGetImageGraphicsContext", GdipGetImageGraphicsContext as *const () as usize),
            ("GdipCreateFromHDC", GdipCreateFromHDC as *const () as usize),
            ("GdipTranslateWorldTransform", GdipTranslateWorldTransform as *const () as usize),
            ("GdipDrawLineI", GdipDrawLineI as *const () as usize),
            ("GdipDrawRectangleI", GdipDrawRectangleI as *const () as usize),
            ("GdipFillRectangleI", GdipFillRectangleI as *const () as usize),
            ("GdipDrawImageRectI", GdipDrawImageRectI as *const () as usize),
            ("GdipSetCompositingQuality", GdipOk2 as *const () as usize),
            ("GdipSetSmoothingMode", GdipOk2 as *const () as usize),
            ("GdipSetTextRenderingHint", GdipOk2 as *const () as usize),
            ("GdipSetPageUnit", GdipOk2 as *const () as usize),
            ("GdipSetInterpolationMode", GdipOk2 as *const () as usize),
            ("GdipSetPixelOffsetMode", GdipOk2 as *const () as usize),
            ("GdipDeleteGraphics", GdipOk1 as *const () as usize),
            ("GdipDisposeImage", GdipOk1 as *const () as usize),
            ("GdipDeleteBrush", GdipOk1 as *const () as usize),
            ("GdipDeletePen", GdipOk1 as *const () as usize),
            ("GdipGraphicsClear", GdipGraphicsClear as *const () as usize),
            ("GdipCreateSolidFill", GdipCreateSolidFill as *const () as usize),
            ("GdipCreatePen1", GdipCreatePen1 as *const () as usize),
        ],
    );
    reg.register_many(
        "uxtheme.dll",
        &[
            ("IsAppThemed", IsAppThemed as *const () as usize),
            ("IsThemeActive", IsThemeActive as *const () as usize),
            ("OpenThemeData", OpenThemeData as *const () as usize),
            ("CloseThemeData", CloseThemeData as *const () as usize),
            ("DrawThemeBackground", DrawThemeBackground as *const () as usize),
            ("IsThemeBackgroundPartiallyTransparent", IsThemeBackgroundPartiallyTransparent as *const () as usize),
            ("GetThemeColor", GetThemeColor as *const () as usize),
        ],
    );
    reg.register_many(
        "gdi32.dll",
        &[
            ("GetTextMetricsA", GetTextMetricsA as *const () as usize),
            ("GetTextMetricsW", GetTextMetricsA as *const () as usize),
            ("CreateFontIndirectW", CreateFontIndirectW as *const () as usize),
            ("CreateFontIndirectA", CreateFontIndirectW as *const () as usize),
            ("GetTextExtentPoint32W", GetTextExtentPoint32W as *const () as usize),
            ("GetTextExtentPoint32A", GetTextExtentPoint32W as *const () as usize),
            ("GetTextExtentExPointW", GetTextExtentExPointW as *const () as usize),
            ("GetTextExtentExPointA", GetTextExtentExPointA as *const () as usize),
            ("SetMapMode", SetMapMode as *const () as usize),
            ("GetMapMode", GetMapMode as *const () as usize),
            ("CreateDIBSection", CreateDIBSection as *const () as usize),
            ("CreateBitmap", CreateBitmap as *const () as usize),
            ("CreatePatternBrush", CreatePatternBrush as *const () as usize),
            ("BitBlt", BitBlt as *const () as usize),
            ("StretchBlt", StretchBlt as *const () as usize),
            ("SetTextAlign", SetTextAlign as *const () as usize),
            ("EnumFontFamiliesExW", EnumFontFamiliesExW as *const () as usize),
        ],
    );
    reg.register_many(
        "dwmapi.dll",
        &[
            ("DwmDefWindowProc", DwmDefWindowProc as *const () as usize),
            ("DwmGetWindowAttribute", DwmGetWindowAttribute as *const () as usize),
        ],
    );
}
