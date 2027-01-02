//! Extended Win32 GUI APIs: Menus, Accelerators, Dialogs, Common Controls (`comctl32` +
//! ordinals), `LoadStringW` from PE `.rsrc` (`RT_STRING`), `MoveWindow`/`SetWindowPos`,
//! `SystemParametersInfoW`, `UxTheme`, `DwmApi`, and `Gdi32` metrics/blitting.

#[obuntu_win_abi_macro::win_abi_mod]
mod __win_abi_impl {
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

static MODULE_FILE_CACHE: OnceLock<Mutex<HashMap<usize, Vec<u8>>>> = OnceLock::new();

fn cached_pe_file_bytes(hinst: usize) -> Option<Vec<u8>> {
    let rt = WinRuntime::global();
    let (base, host_path) = {
        let l = rt.loader.lock().unwrap();
        let m = if hinst == 0 {
            l.main_module()?
        } else {
            l.get_module_by_base(hinst).or_else(|| l.main_module())?
        };
        (m.base, m.host_path.clone())
    };
    let cache = MODULE_FILE_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let mut g = cache.lock().unwrap();
    if let Some(b) = g.get(&base) {
        return Some(b.clone());
    }
    let bytes = std::fs::read(&host_path).ok()?;
    g.insert(base, bytes.clone());
    Some(bytes)
}

fn load_pe_rt_string(hinst: usize, id: u32) -> Option<String> {
    let bytes = cached_pe_file_bytes(hinst)?;
    let pe = obuntu_win_pe::PeFile::parse(&bytes).ok()?;
    let block_id = (id / 16) + 1;
    let index_in_block = (id % 16) as usize;
    let leaf = pe.resources().into_iter().find(|l| {
        l.type_id == obuntu_win_pe::ResourceId::Id(6 /* RT_STRING */)
            && l.name_id == obuntu_win_pe::ResourceId::Id(block_id)
    })?;
    let start = pe.rva_to_offset(leaf.data_rva)?;
    let end = start.saturating_add(leaf.size as usize).min(bytes.len());
    if start >= end { return None; }
    let data = &bytes[start..end];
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
    hdc: usize,
    text: *const u16,
    cch: i32,
    max_extent: i32,
    lpn_fit: *mut i32,
    alp_dx: *mut i32,
    lp_size: *mut WinSize,
) -> i32 {
    let n = if cch < 0 || text.is_null() { 0usize } else { cch as usize };
    let char_h = crate::dc_font_height(hdc) as i32;
    let char_w = (char_h / 2).max(5);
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
    if (flags & 0x0040) != 0 {
        crate::show_window_from_swp(hwnd, true); // SWP_SHOWWINDOW
    } else if (flags & 0x0080) != 0 {
        crate::show_window_from_swp(hwnd, false); // SWP_HIDEWINDOW
    }
    1
}
pub extern "win64" fn SetFocus(hwnd: usize) -> usize { crate::set_focus_hwnd(hwnd) }
pub extern "win64" fn GetFocus() -> usize { crate::get_focus_hwnd() }
pub extern "win64" fn GetDesktopWindow() -> usize { 0x0001_0000 }
pub extern "win64" fn MapDialogRect(_hdlg: usize, rc: *mut Rect) -> i32 {
    if !rc.is_null() {
        let bx = crate::osmund_theme::spx(8);
        let by = crate::osmund_theme::spx(16);
        unsafe {
            (*rc).left = ((*rc).left * bx) / 4;
            (*rc).right = ((*rc).right * bx) / 4;
            (*rc).top = ((*rc).top * by) / 8;
            (*rc).bottom = ((*rc).bottom * by) / 8;
        }
    }
    1
}
pub extern "win64" fn AppendMenuA(hmenu: usize, flags: u32, id: usize, item: *const u8) -> i32 {
    let text = if item.is_null() { String::new() } else { unsafe { obuntu_win_runtime::vfs::read_cstr(item) } };
    crate::menu_append(hmenu, flags, id, text);
    1
}
pub extern "win64" fn GetTextMetricsA(hdc: usize, tm: *mut u8) -> i32 {
    if !tm.is_null() {
        let h = crate::dc_font_height(hdc) as i32;
        let ascent = (h * 4) / 5;
        let descent = (h - ascent).max(1);
        let avg_w = (h / 2).max(5);
        let max_w = ((h * 7) / 8).max(avg_w);
        unsafe {
            std::ptr::write_bytes(tm, 0, 56);
            (tm as *mut i32).write_unaligned(h);          // tmHeight
            (tm.add(4) as *mut i32).write_unaligned(ascent);  // tmAscent
            (tm.add(8) as *mut i32).write_unaligned(descent); // tmDescent
            (tm.add(20) as *mut i32).write_unaligned(avg_w);  // tmAveCharWidth
            (tm.add(24) as *mut i32).write_unaligned(max_w);  // tmMaxCharWidth
        }
    }
    1
}

pub extern "win64" fn SetActiveWindow(hwnd: usize) -> usize { crate::set_active_hwnd(hwnd) }
pub extern "win64" fn IsDialogMessageA(_hdlg: usize, _msg: *const c_void) -> i32 { 0 }
pub extern "win64" fn IsDialogMessageW(_hdlg: usize, _msg: *const c_void) -> i32 { 0 }

fn load_pe_dialog_title(hinst: usize, template: usize) -> Option<String> {
    if template == 0 || template >= 0x10000 {
        return None;
    }
    let bytes = cached_pe_file_bytes(hinst)?;
    let pe = obuntu_win_pe::PeFile::parse(&bytes).ok()?;
    let leaf = pe.resources().into_iter().find(|l| {
        l.type_id == obuntu_win_pe::ResourceId::Id(5 /* RT_DIALOG */)
            && l.name_id == obuntu_win_pe::ResourceId::Id(template as u32)
    })?;
    let start = pe.rva_to_offset(leaf.data_rva)?;
    let end = start.saturating_add(leaf.size as usize).min(bytes.len());
    if start + 26 >= end {
        return None;
    }
    let data = &bytes[start..end];
    let is_ex = u16::from_le_bytes([data[0], data[1]]) == 1 && u16::from_le_bytes([data[2], data[3]]) == 0xFFFF;
    let mut off = if is_ex { 26usize } else { 18usize };
    let skip_sz_or_ord = |d: &[u8], o: &mut usize| -> Option<()> {
        if *o + 2 > d.len() { return None; }
        let w = u16::from_le_bytes([d[*o], d[*o + 1]]);
        if w == 0 {
            *o += 2;
        } else if w == 0xFFFF {
            *o += 4;
        } else {
            while *o + 2 <= d.len() {
                let c = u16::from_le_bytes([d[*o], d[*o + 1]]);
                *o += 2;
                if c == 0 { break; }
            }
        }
        Some(())
    };
    skip_sz_or_ord(data, &mut off)?; // menu
    skip_sz_or_ord(data, &mut off)?; // class
    let mut units = Vec::new();
    while off + 2 <= data.len() {
        let c = u16::from_le_bytes([data[off], data[off + 1]]);
        off += 2;
        if c == 0 { break; }
        units.push(c);
    }
    let title = String::from_utf16_lossy(&units);
    if title.is_empty() { None } else { Some(title) }
}

fn create_dialog_internal(
    hinst: usize,
    template: usize,
    parent: usize,
    dlg_proc: usize,
    init_param: isize,
    modal_auto_show: bool,
) -> usize {
    let title_str = load_pe_dialog_title(hinst, template)
        .unwrap_or_else(|| if parent == 0 { "OSmund Windows App".to_string() } else { String::new() });
    let title: Vec<u16> = title_str.encode_utf16().chain(std::iter::once(0)).collect();
    let cls: Vec<u16> = "OSmundDialog\0".encode_utf16().collect();
    let style = if parent != 0 { 0x4000_0000 /* WS_CHILD */ } else { 0x00CF_0000 /* WS_OVERLAPPEDWINDOW */ };
    let hwnd = crate::CreateWindowExW(0, cls.as_ptr(), title.as_ptr(), style, 0, 0, 620, 520, parent, 0, hinst, 0);
    crate::set_window_wnd_proc(hwnd, dlg_proc);
    if dlg_proc != 0 {
        let f: extern "win64" fn(usize, u32, usize, isize) -> isize = unsafe { std::mem::transmute(dlg_proc) };
        let _ = f(hwnd, 0x0110 /* WM_INITDIALOG */, 0, init_param);
    }
    if modal_auto_show {
        crate::auto_fit_dialog_size(hwnd);
        crate::ShowWindow(hwnd, 5);
    }
    hwnd
}

pub extern "win64" fn CreateDialogParamW(
    hinst: usize,
    template: usize,
    parent: usize,
    dlg_proc: usize,
    init_param: isize,
) -> usize {
    create_dialog_internal(hinst, template, parent, dlg_proc, init_param, false)
}

pub extern "win64" fn CreateDialogParamA(
    hinst: usize,
    template: usize,
    parent: usize,
    dlg_proc: usize,
    init_param: isize,
) -> usize {
    create_dialog_internal(hinst, template, parent, dlg_proc, init_param, false)
}

pub extern "win64" fn DialogBoxParamW(
    hinst: usize,
    template: usize,
    parent: usize,
    dlg_proc: usize,
    init_param: isize,
) -> isize {
    let hwnd = create_dialog_internal(hinst, template, parent, dlg_proc, init_param, true);
    let mut msg = crate::Msg::default();
    while crate::GetMessageW(&mut msg, 0, 0, 0) > 0 {
        crate::TranslateMessage(&msg);
        crate::DispatchMessageW(&msg);
    }
    crate::DestroyWindow(hwnd);
    0
}

pub extern "win64" fn SetDlgItemInt(hdlg: usize, id: i32, value: u32, signed: i32) -> i32 {
    let s = if signed != 0 { (value as i32).to_string() } else { value.to_string() };
    let wide: Vec<u16> = s.encode_utf16().chain(std::iter::once(0)).collect();
    SetDlgItemTextW(hdlg, id, wide.as_ptr())
}

pub extern "win64" fn GetDlgItemInt(hdlg: usize, id: i32, translated: *mut i32, signed: i32) -> u32 {
    let mut buf = [0u16; 64];
    if let Some(child) = crate::find_child_by_ctrl_id(hdlg, id as usize) {
        crate::GetWindowTextW(child, buf.as_mut_ptr(), 64);
    }
    let s = unsafe { obuntu_win_runtime::vfs::read_utf16z(buf.as_ptr()) };
    let parsed = if signed != 0 {
        s.trim().parse::<i32>().map(|v| v as u32)
    } else {
        s.trim().parse::<u32>()
    };
    match parsed {
        Ok(v) => {
            if !translated.is_null() { unsafe { *translated = 1 }; }
            v
        }
        Err(_) => {
            if !translated.is_null() { unsafe { *translated = 0 }; }
            0
        }
    }
}

pub extern "win64" fn CheckMenuRadioItem(_hmenu: usize, _first: u32, _last: u32, _check: u32, _flags: u32) -> i32 {
    1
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
    if let Some(child) = crate::find_child_by_ctrl_id(hdlg, id as usize) {
        return crate::SendMessageA(child, m, wp, lp);
    }
    0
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
pub extern "win64" fn GetDialogBaseUnits() -> i32 {
    let bx = crate::osmund_theme::spx(8) & 0xFFFF;
    let by = crate::osmund_theme::spx(16) & 0xFFFF;
    (by << 16) | bx
}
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
pub extern "win64" fn GetWindowPlacement(hwnd: usize, wp: *mut u8) -> i32 {
    if !wp.is_null() {
        let mut rc = Rect { left: 0, top: 0, right: 800, bottom: 600 };
        let _ = crate::GetWindowRect(hwnd, &mut rc);
        let show_cmd: u32 = if crate::IsWindowVisible(hwnd) != 0 { 1 } else { 0 };
        unsafe {
            std::ptr::write_bytes(wp, 0, 44);
            (wp as *mut u32).write_unaligned(44);
            (wp.add(8) as *mut u32).write_unaligned(show_cmd);
            (wp.add(28) as *mut Rect).write_unaligned(rc);
        }
    }
    1
}
pub extern "win64" fn SetWindowPlacement(hwnd: usize, wp: *const u8) -> i32 {
    if wp.is_null() || hwnd == 0 {
        return 0;
    }
    let (show_cmd, rc) = unsafe {
        let sc = (wp.add(8) as *const u32).read_unaligned();
        let r = (wp.add(28) as *const Rect).read_unaligned();
        (sc, r)
    };
    let m = obuntu_win_platform::host_window::host_display_metrics();
    if show_cmd == 3 {
        // SW_SHOWMAXIMIZED -> fit cleanly inside host work area
        let w = (m.work_right - m.work_left).max(640);
        let h = (m.work_bottom - m.work_top).max(480);
        let _ = MoveWindow(hwnd, m.work_left, m.work_top, w, h, 0);
    } else if rc.right > rc.left && rc.bottom > rc.top {
        let w = (rc.right - rc.left).clamp(120, m.physical_w as i32);
        let h = (rc.bottom - rc.top).clamp(80, m.physical_h as i32);
        let _ = MoveWindow(hwnd, rc.left.max(0), rc.top.max(0), w, h, 0);
    }
    if std::env::var_os("OSMUND_WIN_TRACE_GUI").is_some() {
        eprintln!(
            "[win32gui] SetWindowPlacement hwnd=0x{hwnd:x} showCmd={show_cmd} rc=({},{},{},{})",
            rc.left, rc.top, rc.right, rc.bottom
        );
    }
    crate::ShowWindow(hwnd, show_cmd as i32);
    1
}
pub extern "win64" fn SystemParametersInfoW(action: u32, _p1: u32, p2: *mut u8, _winini: u32) -> i32 {
    if !p2.is_null() && action == 0x0030 {
        let m = obuntu_win_platform::host_window::host_display_metrics();
        unsafe {
            *(p2 as *mut Rect) = Rect {
                left: m.work_left,
                top: m.work_top,
                right: m.work_right,
                bottom: m.work_bottom,
            };
        }
    }
    1
}

// DPI & Gesture APIs
pub extern "win64" fn GetSystemMetricsForDpi(idx: i32, dpi: u32) -> i32 {
    crate::system_metrics_for_dpi(idx, dpi)
}
pub extern "win64" fn SystemParametersInfoForDpi(action: u32, p1: u32, p2: *mut u8, winini: u32, _dpi: u32) -> i32 {
    SystemParametersInfoW(action, p1, p2, winini)
}
pub extern "win64" fn AdjustWindowRectExForDpi(rc: *mut Rect, style: u32, menu: i32, ex: u32, dpi: u32) -> i32 {
    crate::adjust_window_rect_for_dpi(rc, style, menu, ex, dpi)
}
pub extern "win64" fn SetWindowCompositionAttribute(_hwnd: usize, _data: *const c_void) -> i32 { 1 }

pub extern "win64" fn GetThreadDpiAwarenessContext() -> usize { (-4isize) as usize } // PER_MONITOR_AWARE_V2
pub extern "win64" fn SetThreadDpiAwarenessContext(ctx: usize) -> usize { ctx }
pub extern "win64" fn GetWindowDpiAwarenessContext(_hwnd: usize) -> usize { (-4isize) as usize }
pub extern "win64" fn AreDpiAwarenessContextsEqual(a: usize, b: usize) -> i32 { if a == b { 1 } else { 0 } }
pub extern "win64" fn GetAwarenessFromDpiAwarenessContext(_ctx: usize) -> u32 { 2 }
pub extern "win64" fn SetCoalescableTimer(hwnd: usize, id: usize, ms: u32, proc: usize, _tol: u32) -> usize {
    SetTimer(hwnd, id, ms, proc)
}
pub extern "win64" fn GetDpiForMonitor(_hmon: usize, _dpi_type: i32, dpi_x: *mut u32, dpi_y: *mut u32) -> i32 {
    let dpi = obuntu_win_platform::host_window::host_display_metrics().dpi;
    if !dpi_x.is_null() { unsafe { *dpi_x = dpi }; }
    if !dpi_y.is_null() { unsafe { *dpi_y = dpi }; }
    0 // S_OK
}
pub extern "win64" fn GetScaleFactorForMonitor(_hmon: usize, scale: *mut i32) -> i32 {
    let m = obuntu_win_platform::host_window::host_display_metrics();
    if !scale.is_null() {
        unsafe { *scale = ((m.scale_milli + 5) / 10) as i32 }; // e.g. 125 for 1.25x
    }
    0 // S_OK
}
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

#[derive(Clone)]
enum GdipTarget {
    Hdc(usize),
    Image(usize),
}

#[derive(Clone)]
struct GdipGraphics {
    target: GdipTarget,
    tx: i32,
    ty: i32,
}

#[derive(Clone)]
struct GdipImage {
    w: u32,
    h: u32,
    rgba: Vec<u8>,
}

#[derive(Default)]
struct GdipState {
    graphics: HashMap<usize, GdipGraphics>,
    brushes: HashMap<usize, [u8; 4]>,
    pens: HashMap<usize, [u8; 4]>,
    images: HashMap<usize, GdipImage>,
    fonts: HashMap<usize, u32>,
}

static GDIP: OnceLock<Mutex<GdipState>> = OnceLock::new();

fn gdip() -> &'static Mutex<GdipState> {
    GDIP.get_or_init(|| Mutex::new(GdipState::default()))
}

#[inline]
fn argb_to_rgba(argb: u32) -> [u8; 4] {
    [
        ((argb >> 16) & 0xFF) as u8,
        ((argb >> 8) & 0xFF) as u8,
        (argb & 0xFF) as u8,
        ((argb >> 24) & 0xFF) as u8,
    ]
}

pub extern "win64" fn GdipCreateBitmapFromScan0(
    w: i32,
    h: i32,
    stride: i32,
    _fmt: i32,
    scan0: *mut u8,
    bitmap: *mut usize,
) -> i32 {
    let bw = w.clamp(1, 4096) as u32;
    let bh = h.clamp(1, 4096) as u32;
    let mut rgba = vec![0u8; (bw as usize) * (bh as usize) * 4];
    if !scan0.is_null() {
        let row_bytes = (bw as usize) * 4;
        let st = if stride != 0 { stride.unsigned_abs() as usize } else { row_bytes };
        for y in 0..(bh as usize) {
            for x in 0..(bw as usize) {
                let soff = y * st + x * 4;
                let doff = (y * (bw as usize) + x) * 4;
                // GDI+ 32bppARGB is BGRA in little-endian memory
                unsafe {
                    let b = *scan0.add(soff);
                    let g = *scan0.add(soff + 1);
                    let r = *scan0.add(soff + 2);
                    let a = *scan0.add(soff + 3);
                    rgba[doff] = r;
                    rgba[doff + 1] = g;
                    rgba[doff + 2] = b;
                    rgba[doff + 3] = a;
                }
            }
        }
    }
    let handle = NEXT_GDIP.fetch_add(4, Ordering::Relaxed);
    gdip().lock().unwrap().images.insert(handle, GdipImage { w: bw, h: bh, rgba });
    if !bitmap.is_null() {
        unsafe { *bitmap = handle };
    }
    0
}

pub extern "win64" fn GdipGetImageGraphicsContext(img: usize, gfx: *mut usize) -> i32 {
    let handle = NEXT_GDIP.fetch_add(4, Ordering::Relaxed);
    gdip().lock().unwrap().graphics.insert(handle, GdipGraphics { target: GdipTarget::Image(img), tx: 0, ty: 0 });
    if !gfx.is_null() { unsafe { *gfx = handle }; }
    0
}

pub extern "win64" fn GdipOk2(_a: usize, _b: i32) -> i32 { 0 }

pub extern "win64" fn GdipOk1(handle: usize) -> i32 {
    let mut g = gdip().lock().unwrap();
    g.graphics.remove(&handle);
    g.brushes.remove(&handle);
    g.pens.remove(&handle);
    g.images.remove(&handle);
    0
}

pub extern "win64" fn GdipGraphicsClear(gfx: usize, argb: u32) -> i32 {
    let col = argb_to_rgba(argb);
    let target = gdip().lock().unwrap().graphics.get(&gfx).map(|gr| gr.target.clone());
    match target {
        Some(GdipTarget::Hdc(hdc)) => crate::dc_clear_rgba(hdc, col),
        Some(GdipTarget::Image(id)) => {
            if let Some(img) = gdip().lock().unwrap().images.get_mut(&id) {
                let px = u32::from_ne_bytes(col);
                let words = unsafe { std::slice::from_raw_parts_mut(img.rgba.as_mut_ptr() as *mut u32, img.rgba.len() / 4) };
                words.fill(px);
            }
        }
        None => {}
    }
    0
}

pub extern "win64" fn GdipCreateSolidFill(argb: u32, brush: *mut usize) -> i32 {
    let handle = NEXT_GDIP.fetch_add(4, Ordering::Relaxed);
    gdip().lock().unwrap().brushes.insert(handle, argb_to_rgba(argb));
    if !brush.is_null() { unsafe { *brush = handle }; }
    0
}

pub extern "win64" fn GdipCreatePen1(argb: u32, _w: f32, _u: i32, pen: *mut usize) -> i32 {
    let handle = NEXT_GDIP.fetch_add(4, Ordering::Relaxed);
    gdip().lock().unwrap().pens.insert(handle, argb_to_rgba(argb));
    if !pen.is_null() { unsafe { *pen = handle }; }
    0
}

pub extern "win64" fn GdipCreateFromHDC(hdc: usize, gfx: *mut usize) -> i32 {
    let handle = NEXT_GDIP.fetch_add(4, Ordering::Relaxed);
    gdip().lock().unwrap().graphics.insert(handle, GdipGraphics { target: GdipTarget::Hdc(hdc), tx: 0, ty: 0 });
    if !gfx.is_null() { unsafe { *gfx = handle }; }
    0
}

pub extern "win64" fn GdipTranslateWorldTransform(gfx: usize, dx: f32, dy: f32, _order: i32) -> i32 {
    if let Some(gr) = gdip().lock().unwrap().graphics.get_mut(&gfx) {
        gr.tx += dx.round() as i32;
        gr.ty += dy.round() as i32;
    }
    0
}

pub extern "win64" fn GdipDrawLineI(gfx: usize, pen: usize, x1: i32, y1: i32, x2: i32, y2: i32) -> i32 {
    let (gr_opt, col) = {
        let s = gdip().lock().unwrap();
        (s.graphics.get(&gfx).cloned(), s.pens.get(&pen).copied().unwrap_or([255, 255, 255, 255]))
    };
    if let Some(gr) = gr_opt {
        if let GdipTarget::Hdc(hdc) = gr.target {
            crate::dc_draw_line_rgba(hdc, x1 + gr.tx, y1 + gr.ty, x2 + gr.tx, y2 + gr.ty, col);
        }
    }
    0
}

pub extern "win64" fn GdipDrawRectangleI(gfx: usize, pen: usize, x: i32, y: i32, w: i32, h: i32) -> i32 {
    let (gr_opt, col) = {
        let s = gdip().lock().unwrap();
        (s.graphics.get(&gfx).cloned(), s.pens.get(&pen).copied().unwrap_or([255, 255, 255, 255]))
    };
    if let Some(gr) = gr_opt {
        if let GdipTarget::Hdc(hdc) = gr.target {
            crate::dc_stroke_rect_rgba(hdc, x + gr.tx, y + gr.ty, w, h, col);
        }
    }
    0
}

pub extern "win64" fn GdipFillRectangleI(gfx: usize, brush: usize, x: i32, y: i32, w: i32, h: i32) -> i32 {
    let (gr_opt, col) = {
        let s = gdip().lock().unwrap();
        (s.graphics.get(&gfx).cloned(), s.brushes.get(&brush).copied().unwrap_or([255, 255, 255, 255]))
    };
    if let Some(gr) = gr_opt {
        match gr.target {
            GdipTarget::Hdc(hdc) => crate::dc_fill_rect_rgba(hdc, x + gr.tx, y + gr.ty, w, h, col),
            GdipTarget::Image(id) => {
                if let Some(img) = gdip().lock().unwrap().images.get_mut(&id) {
                    let x0 = (x + gr.tx).clamp(0, img.w as i32);
                    let x1 = (x + gr.tx + w).clamp(0, img.w as i32);
                    let y0 = (y + gr.ty).clamp(0, img.h as i32);
                    let y1 = (y + gr.ty + h).clamp(0, img.h as i32);
                    let stride = img.w as usize;
                    for yy in y0..y1 {
                        for xx in x0..x1 {
                            let idx = ((yy as usize) * stride + xx as usize) * 4;
                            crate::osmund_theme::blend_pixel(&mut img.rgba, idx, col);
                        }
                    }
                }
            }
        }
    }
    0
}

pub extern "win64" fn GdipDrawImageRectI(gfx: usize, img: usize, x: i32, y: i32, w: i32, h: i32) -> i32 {
    let (gr_opt, img_opt) = {
        let s = gdip().lock().unwrap();
        (s.graphics.get(&gfx).cloned(), s.images.get(&img).cloned())
    };
    if let (Some(gr), Some(im)) = (gr_opt, img_opt) {
        if let GdipTarget::Hdc(hdc) = gr.target {
            crate::dc_blit_rgba(hdc, x + gr.tx, y + gr.ty, w, h, &im.rgba, im.w, im.h);
        }
    }
    0
}

pub extern "win64" fn GdipDrawImageI(gfx: usize, img: usize, x: i32, y: i32) -> i32 {
    let (gr_opt, img_opt) = {
        let s = gdip().lock().unwrap();
        (s.graphics.get(&gfx).cloned(), s.images.get(&img).cloned())
    };
    if let (Some(gr), Some(im)) = (gr_opt, img_opt) {
        if let GdipTarget::Hdc(hdc) = gr.target {
            crate::dc_blit_rgba(hdc, x + gr.tx, y + gr.ty, im.w as i32, im.h as i32, &im.rgba, im.w, im.h);
        }
    }
    0
}

#[allow(clippy::too_many_arguments)]
pub extern "win64" fn GdipDrawImageRectRectI(
    gfx: usize,
    img: usize,
    dst_x: i32,
    dst_y: i32,
    dst_w: i32,
    dst_h: i32,
    _src_x: i32,
    _src_y: i32,
    _src_w: i32,
    _src_h: i32,
    _unit: i32,
    _attrs: usize,
    _cb: usize,
    _cb_data: usize,
) -> i32 {
    GdipDrawImageRectI(gfx, img, dst_x, dst_y, dst_w, dst_h)
}

#[allow(clippy::too_many_arguments)]
pub extern "win64" fn GdipDrawImageRectRect(
    gfx: usize,
    img: usize,
    dst_x: f32,
    dst_y: f32,
    dst_w: f32,
    dst_h: f32,
    _src_x: f32,
    _src_y: f32,
    _src_w: f32,
    _src_h: f32,
    _unit: i32,
    _attrs: usize,
    _cb: usize,
    _cb_data: usize,
) -> i32 {
    GdipDrawImageRectI(gfx, img, dst_x.round() as i32, dst_y.round() as i32, dst_w.round() as i32, dst_h.round() as i32)
}

pub extern "win64" fn GdipGetImageWidth(img: usize, width: *mut u32) -> i32 {
    if let Some(im) = gdip().lock().unwrap().images.get(&img) {
        if !width.is_null() { unsafe { *width = im.w }; }
        0
    } else {
        2
    }
}

pub extern "win64" fn GdipGetImageHeight(img: usize, height: *mut u32) -> i32 {
    if let Some(im) = gdip().lock().unwrap().images.get(&img) {
        if !height.is_null() { unsafe { *height = im.h }; }
        0
    } else {
        2
    }
}

pub extern "win64" fn GdipCreateHBITMAPFromBitmap(img: usize, hbm_out: *mut usize, _bg: u32) -> i32 {
    let img_opt = gdip().lock().unwrap().images.get(&img).cloned();
    if let Some(im) = img_opt {
        let h = crate::register_rgba_bitmap(im.w, im.h, im.rgba);
        if !hbm_out.is_null() { unsafe { *hbm_out = h }; }
        0
    } else {
        2
    }
}

pub extern "win64" fn GdipCreateBitmapFromGdiDib(pbmi: *const u8, bits: *const u8, bitmap: *mut usize) -> i32 {
    if pbmi.is_null() || bits.is_null() {
        return 2;
    }
    let (w, h, bpp, top_down) = unsafe {
        let bw = (pbmi.add(4) as *const i32).read_unaligned().unsigned_abs().clamp(1, 4096);
        let bh_raw = (pbmi.add(8) as *const i32).read_unaligned();
        let bh = bh_raw.unsigned_abs().clamp(1, 4096);
        let bpp = (pbmi.add(14) as *const u16).read_unaligned();
        (bw, bh, bpp, bh_raw < 0)
    };
    let mut rgba = vec![255u8; (w as usize) * (h as usize) * 4];
    let bpp_u = if bpp == 24 { 24usize } else { 32usize };
    let stride = ((w as usize) * bpp_u + 31) / 32 * 4;
    for y in 0..(h as usize) {
        let sy = if top_down { y } else { (h as usize) - 1 - y };
        for x in 0..(w as usize) {
            let doff = (y * (w as usize) + x) * 4;
            if bpp == 24 {
                let soff = sy * stride + x * 3;
                unsafe {
                    rgba[doff] = *bits.add(soff + 2);
                    rgba[doff + 1] = *bits.add(soff + 1);
                    rgba[doff + 2] = *bits.add(soff);
                    rgba[doff + 3] = 255;
                }
            } else {
                let soff = sy * stride + x * 4;
                unsafe {
                    rgba[doff] = *bits.add(soff + 2);
                    rgba[doff + 1] = *bits.add(soff + 1);
                    rgba[doff + 2] = *bits.add(soff);
                    rgba[doff + 3] = 255;
                }
            }
        }
    }
    let handle = NEXT_GDIP.fetch_add(4, Ordering::Relaxed);
    gdip().lock().unwrap().images.insert(handle, GdipImage { w, h, rgba });
    if !bitmap.is_null() { unsafe { *bitmap = handle }; }
    0
}

pub extern "win64" fn GdipCreateBitmapFromHBITMAP(hbm: usize, _hpal: usize, bitmap: *mut usize) -> i32 {
    let Some((w, h, rgba)) = crate::snapshot_hbitmap_rgba(hbm) else {
        return 2; // InvalidParameter
    };
    let handle = NEXT_GDIP.fetch_add(4, Ordering::Relaxed);
    gdip().lock().unwrap().images.insert(handle, GdipImage { w, h, rgba });
    if !bitmap.is_null() {
        unsafe { *bitmap = handle };
    }
    0
}

pub extern "win64" fn GdipSetSolidFillColor(brush: usize, argb: u32) -> i32 {
    gdip().lock().unwrap().brushes.insert(brush, argb_to_rgba(argb));
    0
}

pub extern "win64" fn GdipCreatePen2(brush: usize, _w: f32, _u: i32, pen: *mut usize) -> i32 {
    let col = gdip().lock().unwrap().brushes.get(&brush).copied().unwrap_or([255, 255, 255, 255]);
    let handle = NEXT_GDIP.fetch_add(4, Ordering::Relaxed);
    gdip().lock().unwrap().pens.insert(handle, col);
    if !pen.is_null() { unsafe { *pen = handle }; }
    0
}

pub extern "win64" fn GdipCreateFontFromDC(hdc: usize, font: *mut usize) -> i32 {
    let fh = crate::dc_font_height(hdc);
    let handle = NEXT_GDIP.fetch_add(4, Ordering::Relaxed);
    gdip().lock().unwrap().fonts.insert(handle, fh);
    if !font.is_null() { unsafe { *font = handle }; }
    0
}

pub extern "win64" fn GdipStringFormatGetGenericDefault(fmt: *mut usize) -> i32 {
    if !fmt.is_null() { unsafe { *fmt = NEXT_GDIP.fetch_add(4, Ordering::Relaxed) }; }
    0
}

pub extern "win64" fn GdipCloneStringFormat(_fmt: usize, out: *mut usize) -> i32 {
    if !out.is_null() { unsafe { *out = NEXT_GDIP.fetch_add(4, Ordering::Relaxed) }; }
    0
}

#[allow(clippy::too_many_arguments)]
pub extern "win64" fn GdipDrawString(
    gfx: usize,
    text: *const u16,
    len: i32,
    font: usize,
    layout_rect: *const f32,
    _fmt: usize,
    brush: usize,
) -> i32 {
    if text.is_null() || layout_rect.is_null() {
        return 0;
    }
    let s = if len > 0 {
        let sl = unsafe { std::slice::from_raw_parts(text, (len as usize).min(4096)) };
        String::from_utf16_lossy(sl)
    } else {
        unsafe { obuntu_win_runtime::vfs::read_utf16z(text) }
    };
    let (rx, ry, rw) = unsafe { (*layout_rect, *layout_rect.add(1), *layout_rect.add(2)) };
    let (gr_opt, col, fh) = {
        let st = gdip().lock().unwrap();
        (
            st.graphics.get(&gfx).cloned(),
            st.brushes.get(&brush).copied().unwrap_or([255, 255, 255, 255]),
            st.fonts.get(&font).copied().unwrap_or_else(|| crate::osmund_theme::spx_u(13)),
        )
    };
    if let Some(gr) = gr_opt {
        if let GdipTarget::Hdc(hdc) = gr.target {
            crate::dc_draw_text_rgba(
                hdc,
                rx.round() as i32 + gr.tx,
                ry.round() as i32 + gr.ty,
                rw.round() as i32,
                &s,
                fh,
                col,
            );
        }
    }
    0
}

pub extern "win64" fn GdipGetImageEncodersSize(num: *mut u32, size: *mut u32) -> i32 {
    if !num.is_null() { unsafe { *num = 0 }; }
    if !size.is_null() { unsafe { *size = 0 }; }
    0
}
pub extern "win64" fn GdipGetImageEncoders(_num: u32, _size: u32, _buf: *mut u8) -> i32 { 0 }
pub extern "win64" fn GdipSaveImageToFile(_img: usize, _path: *const u16, _clsid: *const c_void, _params: *const c_void) -> i32 { 0 }

pub extern "win64" fn SetViewportOrgEx(_hdc: usize, _x: i32, _y: i32, prev: *mut i32) -> i32 {
    if !prev.is_null() {
        unsafe { *prev = 0; *prev.add(1) = 0; }
    }
    1
}
pub extern "win64" fn GetClipBox(hdc: usize, rc: *mut Rect) -> i32 {
    if rc.is_null() { return 0; }
    let (w, h) = crate::dc_surface_size(hdc);
    unsafe { *rc = Rect { left: 0, top: 0, right: w, bottom: h }; }
    2 // SIMPLEREGION
}
pub extern "win64" fn CreateRectRgn(_l: i32, _t: i32, _r: i32, _b: i32) -> usize {
    NEXT_GDIP.fetch_add(4, Ordering::Relaxed)
}
pub extern "win64" fn ExtSelectClipRgn(_hdc: usize, _hrgn: usize, _mode: i32) -> i32 { 2 }
pub extern "win64" fn GetObjectA(_obj: usize, cb: i32, buf: *mut u8) -> i32 {
    if !buf.is_null() && cb > 0 {
        unsafe { std::ptr::write_bytes(buf, 0, cb as usize) };
        if cb >= 60 {
            let fh = crate::osmund_theme::spx(15);
            unsafe { *(buf as *mut i32) = -fh }; // LOGFONTA.lfHeight
        }
        return cb;
    }
    60
}
pub extern "win64" fn SHAddToRecentDocs(_flags: u32, _pv: *const c_void) {}

static NEXT_ACCEL: AtomicUsize = AtomicUsize::new(0xAC00_0001);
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
    let m = obuntu_win_platform::host_window::host_display_metrics();
    unsafe {
        let cb = (mi as *const u32).read_unaligned();
        if cb >= 40 {
            let mon = Rect { left: 0, top: 0, right: m.physical_w as i32, bottom: m.physical_h as i32 };
            let work = Rect { left: m.work_left, top: m.work_top, right: m.work_right, bottom: m.work_bottom };
            (mi.add(4) as *mut Rect).write_unaligned(mon);
            (mi.add(20) as *mut Rect).write_unaligned(work);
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
        let m = obuntu_win_platform::host_window::host_display_metrics();
        let mut r = Rect { left: 0, top: 0, right: m.physical_w as i32, bottom: m.physical_h as i32 };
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
pub extern "win64" fn MsgWaitForMultipleObjects(
    count: u32,
    handles: *const usize,
    wait_all: i32,
    ms: u32,
    _wake_mask: u32,
) -> u32 {
    if count > 0 && !handles.is_null() {
        let slice = unsafe { std::slice::from_raw_parts(handles, count as usize) };
        let rc = obuntu_win_runtime::WinRuntime::global().handles.wait_multiple(
            slice,
            wait_all != 0,
            obuntu_win_runtime::peb_teb::current_tid(),
            ms.min(20),
        );
        if rc != 0x0000_0102 {
            return rc;
        }
    }
    count // WAIT_OBJECT_0 + nCount => message available
}

pub extern "win64" fn MsgWaitForMultipleObjectsEx(
    count: u32,
    handles: *const usize,
    ms: u32,
    wake_mask: u32,
    flags: u32,
) -> u32 {
    MsgWaitForMultipleObjects(count, handles, (flags & 1) as i32, ms, wake_mask)
}

pub extern "win64" fn RedrawWindow(hwnd: usize, rc: *const Rect, _rgn: usize, flags: u32) -> i32 {
    if hwnd == 0 {
        return 0;
    }
    // RDW_INVALIDATE (0x0001) | RDW_UPDATENOW (0x0100) | RDW_ALLCHILDREN (0x0080)
    if flags == 0 || (flags & 0x0001) != 0 || (flags & 0x0100) != 0 {
        let _ = crate::InvalidateRect(hwnd, rc, 1);
    }
    if (flags & 0x0100) != 0 {
        let _ = crate::UpdateWindow(hwnd);
    }
    1
}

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

pub extern "win64" fn CreateFontIndirectW(lf: *const c_void) -> usize {
    let h = if !lf.is_null() {
        let raw = unsafe { *(lf as *const i32) };
        if raw != 0 {
            raw.unsigned_abs().clamp(8, 128)
        } else {
            crate::osmund_theme::spx_u(14)
        }
    } else {
        crate::osmund_theme::spx_u(14)
    };
    crate::register_font_height(h)
}

pub extern "win64" fn GetTextExtentPoint32W(
    hdc: usize,
    text: *const u16,
    c: i32,
    size_out: *mut i32,
) -> i32 {
    if size_out.is_null() { return 0; }
    let fh = crate::dc_font_height(hdc);
    let s = if !text.is_null() && c > 0 {
        let slice = unsafe { std::slice::from_raw_parts(text, (c as usize).min(4096)) };
        String::from_utf16_lossy(slice)
    } else if !text.is_null() && c < 0 {
        unsafe { obuntu_win_runtime::vfs::read_utf16z(text) }
    } else {
        String::new()
    };
    let w = if s.is_empty() {
        0
    } else {
        crate::osmund_theme::measure_text_width(&s, fh)
    };
    unsafe {
        *size_out = w;
        *size_out.add(1) = fh as i32;
    }
    1
}

pub extern "win64" fn GetTextExtentPoint32A(
    hdc: usize,
    text: *const u8,
    c: i32,
    size_out: *mut i32,
) -> i32 {
    if size_out.is_null() { return 0; }
    let fh = crate::dc_font_height(hdc);
    let s = if !text.is_null() && c > 0 {
        let slice = unsafe { std::slice::from_raw_parts(text, (c as usize).min(4096)) };
        String::from_utf8_lossy(slice).into_owned()
    } else if !text.is_null() && c < 0 {
        unsafe { obuntu_win_runtime::vfs::read_cstr(text) }
    } else {
        String::new()
    };
    let w = if s.is_empty() {
        0
    } else {
        crate::osmund_theme::measure_text_width(&s, fh)
    };
    unsafe {
        *size_out = w;
        *size_out.add(1) = fh as i32;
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
    let (w, h, bpp, top_down, palette) = if !pbmi.is_null() {
        unsafe {
            let bi_size = (pbmi as *const u32).read_unaligned().clamp(40, 256) as usize;
            let bi_w = (pbmi.add(4) as *const i32).read_unaligned().unsigned_abs().max(1);
            let bi_h_raw = (pbmi.add(8) as *const i32).read_unaligned();
            let bi_h = bi_h_raw.unsigned_abs().max(1);
            let bi_bpp = (pbmi.add(14) as *const u16).read_unaligned();
            let bpp = match bi_bpp {
                8 => 8usize,
                24 => 24usize,
                _ => 32usize,
            };
            let mut pal = Vec::new();
            if bpp == 8 {
                let clr_used = (pbmi.add(32) as *const u32).read_unaligned();
                let n = if clr_used == 0 || clr_used > 256 { 256usize } else { clr_used as usize };
                pal.reserve(n);
                for i in 0..n {
                    let q = pbmi.add(bi_size + i * 4);
                    // RGBQUAD: B, G, R, reserved
                    pal.push([*q.add(2), *q.add(1), *q, 255]);
                }
            }
            (bi_w.min(4096) as usize, bi_h.min(4096) as usize, bpp, bi_h_raw < 0, pal)
        }
    } else {
        (64, 64, 32, true, Vec::new())
    };
    let stride = ((w * bpp + 31) / 32) * 4;
    let total = stride.saturating_mul(h).max(64);
    let bits = obuntu_win_ntdll::RtlAllocateHeap(0x10000, 0x08, total);
    if !ppv_bits.is_null() {
        unsafe { *ppv_bits = bits };
    }
    let _ = &NEXT_DIB;
    crate::register_dib_bitmap(w as u32, h as u32, bpp as u16, palette, bits as usize, top_down)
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
    sw: i32,
    sh: i32,
    _rop: u32,
) -> i32 {
    crate::blit_dc_scaled(dst, dx, dy, dw, dh, src, sx, sy, sw, sh)
}

#[allow(clippy::too_many_arguments)]
pub extern "win64" fn SetDIBits(
    _hdc: usize,
    hbm: usize,
    start_scan: u32,
    c_lines: u32,
    bits: *const u8,
    pbmi: *const u8,
    _usage: u32,
) -> i32 {
    if hbm == 0 || bits.is_null() || pbmi.is_null() || c_lines == 0 {
        return 0;
    }
    let (bi_w, bi_h, bpp, top_down) = unsafe {
        let w = (pbmi.add(4) as *const i32).read_unaligned().unsigned_abs().max(1);
        let h_raw = (pbmi.add(8) as *const i32).read_unaligned();
        let h = h_raw.unsigned_abs().max(1);
        let bpp = (pbmi.add(14) as *const u16).read_unaligned();
        (w.min(4096), h.min(4096), bpp, h_raw < 0)
    };
    crate::set_bitmap_dib_bits(hbm, bi_w, bi_h, bpp, top_down, start_scan, c_lines, bits)
}

pub extern "win64" fn RoundRect(
    hdc: usize,
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    _w: i32,
    _h: i32,
) -> i32 {
    crate::Rectangle(hdc, left, top, right, bottom)
}

pub extern "win64" fn InsertMenuW(hmenu: usize, _pos: u32, flags: u32, id: usize, item: *const u16) -> i32 {
    let text = if !item.is_null() && (flags & 0x0800) == 0 && (item as usize) > 0x10000 {
        unsafe { obuntu_win_runtime::vfs::read_utf16z(item) }
    } else {
        String::new()
    };
    crate::menu_append(hmenu, flags, id, text);
    1
}
pub extern "win64" fn InsertMenuA(hmenu: usize, _pos: u32, flags: u32, id: usize, item: *const u8) -> i32 {
    let text = if !item.is_null() && (flags & 0x0800) == 0 && (item as usize) > 0x10000 {
        unsafe { obuntu_win_runtime::vfs::read_cstr(item) }
    } else {
        String::new()
    };
    crate::menu_append(hmenu, flags, id, text);
    1
}
pub extern "win64" fn SetScrollInfo(_hwnd: usize, _bar: i32, _si: *const c_void, _redraw: i32) -> i32 { 0 }
pub extern "win64" fn GetScrollInfo(_hwnd: usize, _bar: i32, si: *mut u8) -> i32 {
    if !si.is_null() {
        unsafe {
            let cb = (si as *const u32).read_unaligned();
            if cb >= 28 {
                (si.add(8) as *mut i32).write_unaligned(0);   // nMin
                (si.add(12) as *mut i32).write_unaligned(100);// nMax
                (si.add(16) as *mut u32).write_unaligned(10); // nPage
                (si.add(20) as *mut i32).write_unaligned(0);  // nPos
                (si.add(24) as *mut i32).write_unaligned(0);  // nTrackPos
            }
        }
    }
    1
}
pub extern "win64" fn SetScrollPos(_hwnd: usize, _bar: i32, pos: i32, _redraw: i32) -> i32 { pos }
pub extern "win64" fn GetScrollPos(_hwnd: usize, _bar: i32) -> i32 { 0 }
pub extern "win64" fn SetScrollRange(_hwnd: usize, _bar: i32, _min: i32, _max: i32, _redraw: i32) -> i32 { 1 }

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
pub extern "win64" fn GetUpdateRect(hwnd: usize, rc: *mut Rect, _erase: i32) -> i32 {
    if !rc.is_null() {
        let mut r = Rect::default();
        crate::GetClientRect(hwnd, &mut r);
        unsafe { *rc = r };
    }
    if crate::window_needs_paint(hwnd) { 1 } else { 0 }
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
pub extern "win64" fn PathGetDriveNumberW(path: *const u16) -> i32 {
    if path.is_null() { return -1; }
    let s = unsafe { obuntu_win_runtime::vfs::read_utf16z(path) };
    let b = s.as_bytes();
    if b.len() >= 2 && b[1] == b':' {
        let ch = b[0].to_ascii_uppercase();
        if ch.is_ascii_uppercase() {
            return (ch - b'A') as i32;
        }
    }
    -1
}
pub extern "win64" fn PathGetDriveNumberA(path: *const u8) -> i32 {
    if path.is_null() { return -1; }
    let s = unsafe { obuntu_win_runtime::vfs::read_cstr(path) };
    let b = s.as_bytes();
    if b.len() >= 2 && b[1] == b':' {
        let ch = b[0].to_ascii_uppercase();
        if ch.is_ascii_uppercase() {
            return (ch - b'A') as i32;
        }
    }
    -1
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
            ("InsertMenuW", InsertMenuW as *const () as usize),
            ("InsertMenuA", InsertMenuA as *const () as usize),
            ("SetScrollInfo", SetScrollInfo as *const () as usize),
            ("GetScrollInfo", GetScrollInfo as *const () as usize),
            ("SetScrollPos", SetScrollPos as *const () as usize),
            ("GetScrollPos", GetScrollPos as *const () as usize),
            ("SetScrollRange", SetScrollRange as *const () as usize),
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
            ("GetWindowDpiAwarenessContext", GetWindowDpiAwarenessContext as *const () as usize),
            ("AreDpiAwarenessContextsEqual", AreDpiAwarenessContextsEqual as *const () as usize),
            ("SetCoalescableTimer", SetCoalescableTimer as *const () as usize),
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
            ("MsgWaitForMultipleObjects", MsgWaitForMultipleObjects as *const () as usize),
            ("MsgWaitForMultipleObjectsEx", MsgWaitForMultipleObjectsEx as *const () as usize),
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
            ("CheckMenuRadioItem", CheckMenuRadioItem as *const () as usize),
            ("SetDlgItemInt", SetDlgItemInt as *const () as usize),
            ("GetDlgItemInt", GetDlgItemInt as *const () as usize),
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
            ("SHAddToRecentDocs", SHAddToRecentDocs as *const () as usize),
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
            ("PathGetDriveNumberW", PathGetDriveNumberW as *const () as usize),
            ("PathGetDriveNumberA", PathGetDriveNumberA as *const () as usize),
        ],
    );
    reg.register_many(
        "shcore.dll",
        &[
            ("GetDpiForMonitor", GetDpiForMonitor as *const () as usize),
            ("GetScaleFactorForMonitor", GetScaleFactorForMonitor as *const () as usize),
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
            ("GdipDrawImageI", GdipDrawImageI as *const () as usize),
            ("GdipDrawImageRectRectI", GdipDrawImageRectRectI as *const () as usize),
            ("GdipDrawImageRectRect", GdipDrawImageRectRect as *const () as usize),
            ("GdipGetImageWidth", GdipGetImageWidth as *const () as usize),
            ("GdipGetImageHeight", GdipGetImageHeight as *const () as usize),
            ("GdipCreateHBITMAPFromBitmap", GdipCreateHBITMAPFromBitmap as *const () as usize),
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
            ("GdipSetSolidFillColor", GdipSetSolidFillColor as *const () as usize),
            ("GdipCreatePen1", GdipCreatePen1 as *const () as usize),
            ("GdipCreatePen2", GdipCreatePen2 as *const () as usize),
            ("GdipCreateBitmapFromHBITMAP", GdipCreateBitmapFromHBITMAP as *const () as usize),
            ("GdipCreateBitmapFromGdiDib", GdipCreateBitmapFromGdiDib as *const () as usize),
            ("GdipSetCompositingMode", GdipOk2 as *const () as usize),
            ("GdipCreateFontFromDC", GdipCreateFontFromDC as *const () as usize),
            ("GdipDeleteFont", GdipOk1 as *const () as usize),
            ("GdipStringFormatGetGenericDefault", GdipStringFormatGetGenericDefault as *const () as usize),
            ("GdipCloneStringFormat", GdipCloneStringFormat as *const () as usize),
            ("GdipSetStringFormatFlags", GdipOk2 as *const () as usize),
            ("GdipSetStringFormatLineAlign", GdipOk2 as *const () as usize),
            ("GdipSetStringFormatTrimming", GdipOk2 as *const () as usize),
            ("GdipDeleteStringFormat", GdipOk1 as *const () as usize),
            ("GdipDrawString", GdipDrawString as *const () as usize),
            ("GdipGetImageEncodersSize", GdipGetImageEncodersSize as *const () as usize),
            ("GdipGetImageEncoders", GdipGetImageEncoders as *const () as usize),
            ("GdipSaveImageToFile", GdipSaveImageToFile as *const () as usize),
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
            ("GetTextExtentPoint32A", GetTextExtentPoint32A as *const () as usize),
            ("GetTextExtentExPointW", GetTextExtentExPointW as *const () as usize),
            ("GetTextExtentExPointA", GetTextExtentExPointA as *const () as usize),
            ("SetMapMode", SetMapMode as *const () as usize),
            ("GetMapMode", GetMapMode as *const () as usize),
            ("CreateDIBSection", CreateDIBSection as *const () as usize),
            ("CreateBitmap", CreateBitmap as *const () as usize),
            ("CreatePatternBrush", CreatePatternBrush as *const () as usize),
            ("BitBlt", BitBlt as *const () as usize),
            ("StretchBlt", StretchBlt as *const () as usize),
            ("SetDIBits", SetDIBits as *const () as usize),
            ("RoundRect", RoundRect as *const () as usize),
            ("SetViewportOrgEx", SetViewportOrgEx as *const () as usize),
            ("GetClipBox", GetClipBox as *const () as usize),
            ("CreateRectRgn", CreateRectRgn as *const () as usize),
            ("ExtSelectClipRgn", ExtSelectClipRgn as *const () as usize),
            ("GetObjectA", GetObjectA as *const () as usize),
            ("GetObjectW", GetObjectA as *const () as usize),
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
    reg.register_many(
        "comdlg32.dll",
        &[
            ("GetOpenFileNameW", GetOpenFileNameW as *const () as usize),
            ("GetOpenFileNameA", GetOpenFileNameA as *const () as usize),
            ("GetSaveFileNameW", GetSaveFileNameW as *const () as usize),
            ("GetSaveFileNameA", GetSaveFileNameA as *const () as usize),
            ("CommDlgExtendedError", CommDlgExtendedError as *const () as usize),
            ("ChooseColorW", ChooseColorW as *const () as usize),
            ("ChooseColorA", ChooseColorA as *const () as usize),
        ],
    );
}

// ---------- comdlg32.dll: Native OSmund Flea File Chooser & Colour Dialog ----------

#[repr(C)]
pub struct OpenFileNameW {
    pub l_struct_size: u32,
    pub _pad0: u32,
    pub hwnd_owner: usize,
    pub h_instance: usize,
    pub lpstr_filter: *const u16,
    pub lpstr_custom_filter: *mut u16,
    pub n_max_cust_filter: u32,
    pub n_filter_index: u32,
    pub lpstr_file: *mut u16,
    pub n_max_file: u32,
    pub _pad1: u32,
    pub lpstr_file_title: *mut u16,
    pub n_max_file_title: u32,
    pub _pad2: u32,
    pub lpstr_initial_dir: *const u16,
    pub lpstr_title: *const u16,
    pub flags: u32,
    pub n_file_offset: u16,
    pub n_file_extension: u16,
    pub lpstr_def_ext: *const u16,
    pub l_cust_data: isize,
    pub lpfn_hook: usize,
    pub lp_template_name: *const u16,
    pub pv_reserved: usize,
    pub dw_reserved: u32,
    pub flags_ex: u32,
}

impl Default for OpenFileNameW {
    fn default() -> Self {
        Self {
            l_struct_size: std::mem::size_of::<Self>() as u32,
            _pad0: 0,
            hwnd_owner: 0,
            h_instance: 0,
            lpstr_filter: std::ptr::null(),
            lpstr_custom_filter: std::ptr::null_mut(),
            n_max_cust_filter: 0,
            n_filter_index: 0,
            lpstr_file: std::ptr::null_mut(),
            n_max_file: 0,
            _pad1: 0,
            lpstr_file_title: std::ptr::null_mut(),
            n_max_file_title: 0,
            _pad2: 0,
            lpstr_initial_dir: std::ptr::null(),
            lpstr_title: std::ptr::null(),
            flags: 0,
            n_file_offset: 0,
            n_file_extension: 0,
            lpstr_def_ext: std::ptr::null(),
            l_cust_data: 0,
            lpfn_hook: 0,
            lp_template_name: std::ptr::null(),
            pv_reserved: 0,
            dw_reserved: 0,
            flags_ex: 0,
        }
    }
}

#[repr(C)]
pub struct OpenFileNameA {
    pub l_struct_size: u32,
    pub _pad0: u32,
    pub hwnd_owner: usize,
    pub h_instance: usize,
    pub lpstr_filter: *const u8,
    pub lpstr_custom_filter: *mut u8,
    pub n_max_cust_filter: u32,
    pub n_filter_index: u32,
    pub lpstr_file: *mut u8,
    pub n_max_file: u32,
    pub _pad1: u32,
    pub lpstr_file_title: *mut u8,
    pub n_max_file_title: u32,
    pub _pad2: u32,
    pub lpstr_initial_dir: *const u8,
    pub lpstr_title: *const u8,
    pub flags: u32,
    pub n_file_offset: u16,
    pub n_file_extension: u16,
    pub lpstr_def_ext: *const u8,
    pub l_cust_data: isize,
    pub lpfn_hook: usize,
    pub lp_template_name: *const u8,
    pub pv_reserved: usize,
    pub dw_reserved: u32,
    pub flags_ex: u32,
}

static LAST_COMMDLG_ERR: AtomicUsize = AtomicUsize::new(0);

fn host_path_to_windows_z(host_path: &str) -> String {
    let trimmed = host_path.trim();
    if trimmed.len() >= 2 && trimmed.as_bytes()[1] == b':' {
        return trimmed.replace('/', "\\");
    }
    if let Some(rest) = trimmed.strip_prefix('/') {
        format!("Z:\\{}", rest.replace('/', "\\"))
    } else {
        trimmed.replace('/', "\\")
    }
}

fn invoke_flea_file_dialog(save: bool, title: Option<&str>, initial_dir: Option<&str>) -> Option<String> {
    if let Ok(fixed) = std::env::var("OSMUND_WIN_DIALOG_FILE") {
        let t = fixed.trim();
        if !t.is_empty() {
            return Some(t.to_string());
        }
    }
    let flea_bin = std::env::var("OSMUND_FLEA_BIN").unwrap_or_else(|_| "flea".to_string());
    let mode_flag = if save { "--save" } else { "--open" };
    let mut cmd = std::process::Command::new(&flea_bin);
    cmd.arg("--chooser").arg(mode_flag);
    if let Some(t) = title.filter(|s| !s.is_empty()) {
        cmd.arg("--title").arg(t);
    }
    if let Some(dir) = initial_dir.filter(|s| !s.is_empty()) {
        let host_dir = WinRuntime::global().vfs.resolve_to_host(dir);
        if host_dir.exists() {
            cmd.arg("--dir").arg(host_dir);
        }
    }
    if let Ok(out) = cmd.output() {
        if out.status.success() {
            let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !s.is_empty() {
                return Some(s);
            }
            return None;
        }
    }
    // Fallback to zenity / kdialog if flea binary is not installed in PATH yet.
    let mut z = std::process::Command::new("zenity");
    z.arg("--file-selection");
    if save {
        z.arg("--save");
    }
    if let Some(t) = title.filter(|s| !s.is_empty()) {
        z.arg("--title").arg(t);
    }
    if let Ok(out) = z.output() {
        if out.status.success() {
            let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !s.is_empty() {
                return Some(s);
            }
        }
    }
    None
}

fn compute_win_path_offsets(win_path: &str) -> (u16, u16) {
    let file_off = win_path
        .rfind(['\\', '/'])
        .map(|i| i + 1)
        .unwrap_or(0);
    let ext_off = win_path[file_off..]
        .rfind('.')
        .map(|i| file_off + i + 1)
        .unwrap_or(0);
    (file_off as u16, ext_off as u16)
}

fn run_open_save_w(ofn: *mut OpenFileNameW, save: bool) -> i32 {
    LAST_COMMDLG_ERR.store(0, Ordering::Relaxed);
    if ofn.is_null() {
        LAST_COMMDLG_ERR.store(0x0001 /* CDERR_STRUCTSIZE */, Ordering::Relaxed);
        return 0;
    }
    let ofn_ref = unsafe { &mut *ofn };
    let title = if !ofn_ref.lpstr_title.is_null() {
        Some(unsafe { obuntu_win_runtime::vfs::read_utf16z(ofn_ref.lpstr_title) })
    } else {
        None
    };
    let init_dir = if !ofn_ref.lpstr_initial_dir.is_null() {
        Some(unsafe { obuntu_win_runtime::vfs::read_utf16z(ofn_ref.lpstr_initial_dir) })
    } else {
        None
    };
    let Some(picked_host) = invoke_flea_file_dialog(save, title.as_deref(), init_dir.as_deref()) else {
        return 0;
    };
    let win_path = host_path_to_windows_z(&picked_host);
    if !ofn_ref.lpstr_file.is_null() && ofn_ref.n_max_file > 0 {
        let cap = ofn_ref.n_max_file as usize;
        if win_path.encode_utf16().count() + 1 > cap {
            LAST_COMMDLG_ERR.store(0x3003 /* FNERR_BUFFERTOOSMALL */, Ordering::Relaxed);
            return 0;
        }
        unsafe { write_utf16z(ofn_ref.lpstr_file, cap, &win_path) };
    }
    let (file_off, ext_off) = compute_win_path_offsets(&win_path);
    ofn_ref.n_file_offset = file_off;
    ofn_ref.n_file_extension = ext_off;
    if !ofn_ref.lpstr_file_title.is_null() && ofn_ref.n_max_file_title > 0 {
        let fname = &win_path[file_off as usize..];
        unsafe { write_utf16z(ofn_ref.lpstr_file_title, ofn_ref.n_max_file_title as usize, fname) };
    }
    1
}

fn run_open_save_a(ofn: *mut OpenFileNameA, save: bool) -> i32 {
    LAST_COMMDLG_ERR.store(0, Ordering::Relaxed);
    if ofn.is_null() {
        LAST_COMMDLG_ERR.store(0x0001, Ordering::Relaxed);
        return 0;
    }
    let ofn_ref = unsafe { &mut *ofn };
    let title = if !ofn_ref.lpstr_title.is_null() {
        Some(unsafe { obuntu_win_runtime::vfs::read_cstr(ofn_ref.lpstr_title) })
    } else {
        None
    };
    let init_dir = if !ofn_ref.lpstr_initial_dir.is_null() {
        Some(unsafe { obuntu_win_runtime::vfs::read_cstr(ofn_ref.lpstr_initial_dir) })
    } else {
        None
    };
    let Some(picked_host) = invoke_flea_file_dialog(save, title.as_deref(), init_dir.as_deref()) else {
        return 0;
    };
    let win_path = host_path_to_windows_z(&picked_host);
    if !ofn_ref.lpstr_file.is_null() && ofn_ref.n_max_file > 0 {
        let cap = ofn_ref.n_max_file as usize;
        if win_path.len() + 1 > cap {
            LAST_COMMDLG_ERR.store(0x3003, Ordering::Relaxed);
            return 0;
        }
        unsafe { obuntu_win_runtime::vfs::write_cstr(ofn_ref.lpstr_file, cap, &win_path) };
    }
    let (file_off, ext_off) = compute_win_path_offsets(&win_path);
    ofn_ref.n_file_offset = file_off;
    ofn_ref.n_file_extension = ext_off;
    if !ofn_ref.lpstr_file_title.is_null() && ofn_ref.n_max_file_title > 0 {
        let fname = &win_path[file_off as usize..];
        unsafe { obuntu_win_runtime::vfs::write_cstr(ofn_ref.lpstr_file_title, ofn_ref.n_max_file_title as usize, fname) };
    }
    1
}

pub extern "win64" fn GetOpenFileNameW(ofn: *mut OpenFileNameW) -> i32 {
    run_open_save_w(ofn, false)
}

pub extern "win64" fn GetOpenFileNameA(ofn: *mut OpenFileNameA) -> i32 {
    run_open_save_a(ofn, false)
}

pub extern "win64" fn GetSaveFileNameW(ofn: *mut OpenFileNameW) -> i32 {
    run_open_save_w(ofn, true)
}

pub extern "win64" fn GetSaveFileNameA(ofn: *mut OpenFileNameA) -> i32 {
    run_open_save_a(ofn, true)
}

pub extern "win64" fn CommDlgExtendedError() -> u32 {
    LAST_COMMDLG_ERR.load(Ordering::Relaxed) as u32
}

pub extern "win64" fn ChooseColorW(_cc: *mut c_void) -> i32 {
    LAST_COMMDLG_ERR.store(0, Ordering::Relaxed);
    0
}

pub extern "win64" fn ChooseColorA(_cc: *mut c_void) -> i32 {
    LAST_COMMDLG_ERR.store(0, Ordering::Relaxed);
    0
}

}
pub use __win_abi_impl::*;
