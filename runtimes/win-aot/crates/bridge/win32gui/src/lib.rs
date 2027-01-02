//! Native Obuntu Hyprland Wayland + FreeType/Fontconfig Win32 GUI bridge:
//! `user32.dll`, `gdi32.dll`, `dwmapi.dll`, `shell32.dll`, `ole32.dll`,
//! `comctl32.dll`, `comdlg32.dll`, `shlwapi.dll`, `uxtheme.dll`, `imm32.dll`.

#![allow(non_snake_case, non_camel_case_types)]

pub mod gui_ext;
pub mod osmund_theme;
pub mod winrt;

#[obuntu_win_abi_macro::win_abi_mod]
mod __win_abi_impl {
use crate::{gui_ext, osmund_theme, winrt};
use obuntu_win_ntdll::{RtlAllocateHeap, RtlFreeHeap, RtlReAllocateHeap};
use obuntu_win_platform::host_window::{
    rasterize_text, NativeWaylandWindow, NativeWindowEvent, TouchPhase,
};
use obuntu_win_runtime::apiset::SymbolRegistry;
use obuntu_win_runtime::vfs::{read_cstr, read_utf16z, write_utf16z};
use obuntu_win_runtime::WinRuntime;
use std::collections::{HashMap, VecDeque};
use std::ffi::c_void;
use std::sync::{Mutex, OnceLock};

pub const WM_CREATE: u32 = 0x0001;
pub const WM_DESTROY: u32 = 0x0002;
pub const WM_SIZE: u32 = 0x0005;
pub const WM_SETFOCUS: u32 = 0x0007;
pub const WM_KILLFOCUS: u32 = 0x0008;
pub const WM_PAINT: u32 = 0x000F;
pub const WM_CLOSE: u32 = 0x0010;
pub const WM_QUIT: u32 = 0x0012;
pub const WM_ERASEBKGND: u32 = 0x0014;
pub const WM_KEYDOWN: u32 = 0x0100;
pub const WM_KEYUP: u32 = 0x0101;
pub const WM_CHAR: u32 = 0x0102;
pub const WM_COMMAND: u32 = 0x0111;
pub const WM_TIMER: u32 = 0x0113;
pub const WM_MOUSEMOVE: u32 = 0x0200;
pub const WM_LBUTTONDOWN: u32 = 0x0201;
pub const WM_LBUTTONUP: u32 = 0x0202;
pub const WM_RBUTTONDOWN: u32 = 0x0204;
pub const WM_RBUTTONUP: u32 = 0x0205;
pub const WM_MBUTTONDOWN: u32 = 0x0207;
pub const WM_MBUTTONUP: u32 = 0x0208;
pub const WM_MOUSEWHEEL: u32 = 0x020A;
pub const WM_MOUSEHWHEEL: u32 = 0x020E;

const MK_LBUTTON: usize = 0x0001;
const MK_RBUTTON: usize = 0x0002;
const MK_SHIFT: usize = 0x0004;
const MK_CONTROL: usize = 0x0008;
const MK_MBUTTON: usize = 0x0010;
const BN_CLICKED: usize = 0;

const VK_LBUTTON: usize = 0x01;
const VK_RBUTTON: usize = 0x02;
const VK_MBUTTON: usize = 0x04;
const VK_SHIFT: usize = 0x10;
const VK_CONTROL: usize = 0x11;
const VK_MENU: usize = 0x12;
const VK_CAPITAL: usize = 0x14;

pub type WndProcFn = extern "win64" fn(usize, u32, usize, isize) -> isize;

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct Size {
    pub cx: i32,
    pub cy: i32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct Msg {
    pub hwnd: usize,
    pub message: u32,
    pub _pad: u32,
    pub wparam: usize,
    pub lparam: isize,
    pub time: u32,
    pub pt: Point,
    pub _pad2: u32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct PaintStruct {
    pub hdc: usize,
    pub f_erase: i32,
    pub rc_paint: Rect,
    pub f_restore: i32,
    pub f_inc_update: i32,
    pub rgb_reserved: [u8; 32],
}

#[repr(C)]
pub struct WndClassExW {
    pub cb_size: u32,
    pub style: u32,
    pub lpfn_wnd_proc: usize,
    pub cb_cls_extra: i32,
    pub cb_wnd_extra: i32,
    pub h_instance: usize,
    pub h_icon: usize,
    pub h_cursor: usize,
    pub hbr_background: usize,
    pub lpsz_menu_name: *const u16,
    pub lpsz_class_name: *const u16,
    pub h_icon_sm: usize,
}

#[repr(C)]
pub struct WndClassW {
    pub style: u32,
    pub _pad: u32,
    pub lpfn_wnd_proc: usize,
    pub cb_cls_extra: i32,
    pub cb_wnd_extra: i32,
    pub h_instance: usize,
    pub h_icon: usize,
    pub h_cursor: usize,
    pub hbr_background: usize,
    pub lpsz_menu_name: *const u16,
    pub lpsz_class_name: *const u16,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Guid {
    pub data1: u32,
    pub data2: u16,
    pub data3: u16,
    pub data4: [u8; 8],
}

#[derive(Clone)]
struct WindowClass {
    wnd_proc: usize,
    bg_brush: usize,
}

pub struct WindowState {
    pub hwnd: usize,
    pub parent: usize,
    pub style: u32,
    pub ex_style: u32,
    pub ctrl_id: usize,
    pub class_name: String,
    pub title: String,
    pub wnd_proc: usize,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub visible: bool,
    pub needs_paint: bool,
    pub app_painted: bool,
    pub user_data: isize,
    pub extra_longs: HashMap<i32, isize>,
    pub rgba: Vec<u8>,
    pub damage: obuntu_win_platform::osmund_abi_core::damage::DamageRegion,
    pub wayland: Option<NativeWaylandWindow>,
}

impl WindowState {
    #[inline]
    fn ensure_rgba(&mut self) {
        let want = (self.width as usize).saturating_mul(self.height as usize).saturating_mul(4);
        if self.rgba.len() != want && want > 0 {
            let pal = osmund_theme::active_palette();
            self.rgba = alloc_filled_rgba(self.width, self.height, pal.window_bg_bot);
        }
    }
}

#[inline]
fn alloc_filled_rgba(w: u32, h: u32, color: [u8; 4]) -> Vec<u8> {
    let pixels = (w as usize).saturating_mul(h as usize);
    let mut buf = vec![0u8; pixels.saturating_mul(4)];
    let px_u32 = u32::from_ne_bytes(color);
    let words = unsafe { std::slice::from_raw_parts_mut(buf.as_mut_ptr() as *mut u32, pixels) };
    words.fill(px_u32);
    buf
}

#[inline]
fn is_real_app_toplevel(parent: usize, style: u32, ex_style: u32, cls: &str, title: &str, w: u32, h: u32) -> bool {
    const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
    const WS_POPUP: u32 = 0x8000_0000;
    const WS_CAPTION: u32 = 0x00C0_0000;
    if parent != 0 || (style & WS_CHILD) != 0 {
        return false;
    }
    if (ex_style & WS_EX_TOOLWINDOW) != 0 {
        return false;
    }
    let lc = cls.to_ascii_lowercase();
    if lc.contains("tooltip") || lc.contains("ime") || lc.contains("msctfime") || lc == "static" {
        return false;
    }
    // Skip untitled borderless popup/docking helper overlays (e.g. Notepad++ splitter/panel helpers)
    if (style & WS_POPUP) != 0 && (style & WS_CAPTION) == 0 && title.is_empty() {
        return false;
    }
    if (style & WS_POPUP) != 0 && (w < 240 || h < 140) {
        return false;
    }
    w >= 200 && h >= 120
}

#[repr(C)]
struct CreateStructW {
    lp_create_params: usize,
    h_instance: usize,
    h_menu: usize,
    hwnd_parent: usize,
    cy: i32,
    cx: i32,
    y: i32,
    x: i32,
    style: i32,
    _pad0: u32,
    lpsz_name: *const u16,
    lpsz_class: *const u16,
    dw_ex_style: u32,
    _pad1: u32,
}

const WM_NCCREATE: u32 = 0x0081;
const WS_CHILD: u32 = 0x4000_0000;

pub(crate) fn window_parent(hwnd: usize) -> usize {
    gui().lock().unwrap().windows.get(&hwnd).map(|w| w.parent).unwrap_or(0)
}

#[derive(Clone)]
enum GdiObject {
    Brush { color_rgb: u32 },
    Pen { color_rgb: u32, width: i32 },
    Font { height: u32 },
    Bitmap { width: u32, height: u32, bpp: u16, palette: Vec<[u8; 4]>, rgba: Vec<u8>, dib_bits: Option<usize>, top_down: bool },
}

pub(crate) fn register_dib_bitmap(
    w: u32,
    h: u32,
    bpp: u16,
    palette: Vec<[u8; 4]>,
    bits: usize,
    top_down: bool,
) -> usize {
    let mut g = gui().lock().unwrap();
    let id = g.next_gdi;
    g.next_gdi += 4;
    let norm_bpp = match bpp {
        8 | 16 | 24 | 32 => bpp,
        _ => 32,
    };
    g.gdi_objs.insert(id, GdiObject::Bitmap {
        width: w,
        height: h,
        bpp: norm_bpp,
        palette,
        rgba: Vec::new(),
        dib_bits: Some(bits),
        top_down,
    });
    id
}

pub(crate) fn register_plain_bitmap(w: u32, h: u32) -> usize {
    let mut g = gui().lock().unwrap();
    let id = g.next_gdi;
    g.next_gdi += 4;
    // Lazy zero-byte bitmap backing: avoids multi-MB allocations for offscreen scratch bitmaps!
    g.gdi_objs.insert(id, GdiObject::Bitmap {
        width: w,
        height: h,
        bpp: 32,
        palette: Vec::new(),
        rgba: Vec::new(),
        dib_bits: None,
        top_down: true,
    });
    id
}

pub(crate) fn register_rgba_bitmap(w: u32, h: u32, rgba: Vec<u8>) -> usize {
    let mut g = gui().lock().unwrap();
    let id = g.next_gdi;
    g.next_gdi += 4;
    g.gdi_objs.insert(id, GdiObject::Bitmap {
        width: w,
        height: h,
        bpp: 32,
        palette: Vec::new(),
        rgba,
        dib_bits: None,
        top_down: true,
    });
    id
}

pub(crate) fn snapshot_hbitmap_rgba(hbm: usize) -> Option<(u32, u32, Vec<u8>)> {
    let g = gui().lock().unwrap();
    let Some(GdiObject::Bitmap { width, height, bpp, palette, rgba, dib_bits, top_down }) = g.gdi_objs.get(&hbm) else {
        return None;
    };
    let (w, h, bpp) = (*width, *height, *bpp);
    if w == 0 || h == 0 {
        return None;
    }
    if let Some(ptr) = dib_bits {
        if *ptr != 0 {
            let p = *ptr as *const u8;
            let mut out = vec![0u8; (w as usize) * (h as usize) * 4];
            if bpp == 8 {
                let stride = ((w as usize) + 3) & !3;
                for y in 0..(h as usize) {
                    let sy = if *top_down { y } else { (h as usize) - 1 - y };
                    let s_row = sy * stride;
                    let d_row = y * (w as usize) * 4;
                    for x in 0..(w as usize) {
                        let idx = unsafe { *p.add(s_row + x) } as usize;
                        let px = palette.get(idx).copied().unwrap_or([idx as u8, idx as u8, idx as u8, 255]);
                        let doff = d_row + x * 4;
                        out[doff..doff + 4].copy_from_slice(&px);
                    }
                }
            } else if bpp == 24 {
                let stride = ((w as usize) * 3 + 3) & !3;
                for y in 0..(h as usize) {
                    let sy = if *top_down { y } else { (h as usize) - 1 - y };
                    let s_row = sy * stride;
                    let d_row = y * (w as usize) * 4;
                    for x in 0..(w as usize) {
                        let so = s_row + x * 3;
                        let doff = d_row + x * 4;
                        unsafe {
                            out[doff] = *p.add(so + 2);
                            out[doff + 1] = *p.add(so + 1);
                            out[doff + 2] = *p.add(so);
                            out[doff + 3] = 255;
                        }
                    }
                }
            } else {
                for y in 0..(h as usize) {
                    let sy = if *top_down { y } else { (h as usize) - 1 - y };
                    let s_off = sy * (w as usize) * 4;
                    let d_off = y * (w as usize) * 4;
                    let sp = unsafe { p.add(s_off) as *const u32 };
                    let dp = unsafe { out.as_mut_ptr().add(d_off) as *mut u32 };
                    for x in 0..(w as usize) {
                        let bgra = unsafe { sp.add(x).read_unaligned() };
                        let px = ((bgra & 0x00FF_00FF).rotate_left(16)) | (bgra & 0x0000_FF00) | 0xFF00_0000;
                        unsafe { dp.add(x).write_unaligned(px) };
                    }
                }
            }
            return Some((w, h, out));
        }
    }
    if !rgba.is_empty() {
        return Some((w, h, rgba.clone()));
    }
    None
}

pub(crate) fn dc_draw_text_rgba(hdc: usize, x: i32, y: i32, max_w: i32, text: &str, px_size: u32, color: [u8; 4]) {
    if text.is_empty() {
        return;
    }
    let mut g = gui().lock().unwrap();
    let _ = with_dc_surface_mut(&mut g, hdc, |buf, bw, bh| {
        let clip_w = if max_w > 0 { max_w } else { (bw as i32 - x).max(0) };
        osmund_theme::draw_text_clipped(buf, bw, bh, x, y, clip_w, text, px_size.clamp(8, 96), color);
    });
}

pub(crate) fn dc_surface_size(hdc: usize) -> (i32, i32) {
    let g = gui().lock().unwrap();
    let Some(dc) = g.dcs.get(&hdc) else { return (800, 600) };
    if dc.hwnd != 0 {
        if let Some(w) = g.windows.get(&dc.hwnd) {
            return (w.width as i32, w.height as i32);
        }
    }
    if let Some(GdiObject::Bitmap { width, height, .. }) = g.gdi_objs.get(&dc.selected_bitmap) {
        return (*width as i32, *height as i32);
    }
    (dc.width as i32, dc.height as i32)
}

pub(crate) fn set_bitmap_dib_bits(
    hbm: usize,
    bi_w: u32,
    bi_h: u32,
    bpp: u16,
    top_down: bool,
    start_scan: u32,
    c_lines: u32,
    bits: *const u8,
) -> i32 {
    let mut g = gui().lock().unwrap();
    let Some(GdiObject::Bitmap { width, height, rgba, .. }) = g.gdi_objs.get_mut(&hbm) else {
        return 0;
    };
    let (dw, dh) = (*width, *height);
    if dw == 0 || dh == 0 {
        return 0;
    }
    let want = (dw as usize).saturating_mul(dh as usize).saturating_mul(4);
    if rgba.len() != want {
        rgba.resize(want, 255);
    }
    let bpp_usize = (bpp as usize).max(24);
    let src_stride = ((bi_w as usize) * bpp_usize + 31) / 32 * 4;
    let copy_w = (dw.min(bi_w)) as usize;
    let lines = c_lines.min(bi_h.saturating_sub(start_scan)).min(dh) as usize;
    for i in 0..lines {
        let src_row = i;
        let dst_y = if top_down {
            (start_scan as usize) + i
        } else {
            (dh as usize).saturating_sub(1 + (start_scan as usize) + i)
        };
        if dst_y >= dh as usize { continue; }
        for x in 0..copy_w {
            let doff = (dst_y * (dw as usize) + x) * 4;
            if bpp == 24 {
                let soff = src_row * src_stride + x * 3;
                unsafe {
                    rgba[doff] = *bits.add(soff + 2);
                    rgba[doff + 1] = *bits.add(soff + 1);
                    rgba[doff + 2] = *bits.add(soff);
                    rgba[doff + 3] = 255;
                }
            } else {
                let soff = src_row * src_stride + x * 4;
                unsafe {
                    rgba[doff] = *bits.add(soff + 2);
                    rgba[doff + 1] = *bits.add(soff + 1);
                    rgba[doff + 2] = *bits.add(soff);
                    rgba[doff + 3] = 255;
                }
            }
        }
    }
    lines as i32
}

pub(crate) fn register_font_height(height: u32) -> usize {
    let mut g = gui().lock().unwrap();
    let id = g.next_gdi;
    g.next_gdi += 4;
    g.gdi_objs.insert(id, GdiObject::Font { height: height.clamp(8, 128) });
    id
}

pub(crate) fn dc_font_height(hdc: usize) -> u32 {
    let g = gui().lock().unwrap();
    let default_h = osmund_theme::spx_u(15);
    let Some(dc) = g.dcs.get(&hdc) else { return default_h };
    match g.gdi_objs.get(&dc.selected_font) {
        Some(GdiObject::Font { height }) if *height > 0 => *height,
        _ => default_h,
    }
}

/// Computes DPI-scaled `(titlebar_h, menubar_h)` for a top-level window so client layout,
/// `GetClientRect`, `AdjustWindowRectEx`, pointer hit-testing, and compositor align 1:1.
fn toplevel_chrome_heights(g: &GuiState, hwnd: usize) -> (i32, i32) {
    let Some(top) = g.windows.get(&hwnd) else { return (0, 0) };
    if top.parent != 0 || (top.style & WS_CHILD) != 0 {
        return (0, 0);
    }
    let has_caption = !top.title.is_empty() || (top.style & 0x00C0_0000) != 0;
    let has_menu = g
        .window_menus
        .get(&hwnd)
        .and_then(|mh| g.menus.get(mh))
        .map(|m| m.items.iter().any(|it| !it.text.is_empty()))
        .unwrap_or(false);
    let titlebar_h = if has_caption { osmund_theme::spx(34) } else { 0 };
    let menubar_h = if has_menu { osmund_theme::spx(26) } else { 0 };
    (titlebar_h, menubar_h)
}

pub(crate) fn window_from_dc(hdc: usize) -> usize {
    gui().lock().unwrap().dcs.get(&hdc).map(|d| d.hwnd).unwrap_or(0)
}

pub(crate) fn set_window_parent(hwnd: usize, parent: usize) -> usize {
    let mut g = gui().lock().unwrap();
    if let Some(w) = g.windows.get_mut(&hwnd) {
        let old = w.parent;
        w.parent = parent;
        old
    } else {
        0
    }
}

pub(crate) fn is_child_of(parent: usize, hwnd: usize) -> bool {
    let g = gui().lock().unwrap();
    let mut cur = hwnd;
    for _ in 0..32 {
        let Some(w) = g.windows.get(&cur) else { return false };
        if w.parent == 0 { return false; }
        if w.parent == parent { return true; }
        cur = w.parent;
    }
    false
}

pub(crate) fn get_dlg_ctrl_id(hwnd: usize) -> i32 {
    gui().lock().unwrap().windows.get(&hwnd).map(|w| w.ctrl_id as i32).unwrap_or(0)
}

pub(crate) fn get_ancestor(hwnd: usize, flags: u32) -> usize {
    let g = gui().lock().unwrap();
    let mut cur = hwnd;
    if flags == 1 {
        return g.windows.get(&hwnd).map(|w| w.parent).unwrap_or(0);
    }
    for _ in 0..32 {
        let Some(w) = g.windows.get(&cur) else { break };
        if w.parent == 0 { return cur; }
        cur = w.parent;
    }
    cur
}

pub(crate) fn update_window_rect(hwnd: usize, x: i32, y: i32, w: i32, h: i32, move_xy: bool, resize_wh: bool) {
    let mut size_event: Option<(usize, u32, u32)> = None;
    {
        let mut g = gui().lock().unwrap();
        let (th_c, mh_c) = toplevel_chrome_heights(&g, hwnd);
        let mut queue_paint = false;
        if let Some(win) = g.windows.get_mut(&hwnd) {
            if move_xy {
                win.x = x;
                win.y = y;
            }
            if resize_wh && w > 0 && h > 0 {
                let nw = (w as u32).min(3840);
                let nh = (h as u32).min(2160);
                if nw != win.width || nh != win.height {
                    win.width = nw;
                    win.height = nh;
                    win.needs_paint = true;
                    if win.parent == 0 && (win.visible || !win.rgba.is_empty()) {
                        let pal = osmund_theme::active_palette();
                        win.rgba = alloc_filled_rgba(nw, nh, pal.window_bg_bot);
                    } else if !win.rgba.is_empty() {
                        win.rgba.clear();
                        win.app_painted = false;
                    }
                    if win.visible && win.wnd_proc != 0 && win.wnd_proc != (DefWindowProcW as *const () as usize) {
                        queue_paint = true;
                    }
                    if win.wnd_proc != 0 {
                        let ch = (nh as i32 - th_c - mh_c).max(1) as u32;
                        size_event = Some((win.wnd_proc, nw, ch));
                    }
                }
            }
        }
        if queue_paint {
            g.msg_queue.push_back(Msg { hwnd, message: WM_PAINT, ..Default::default() });
        }
    }
    if let Some((wp, nw, nh)) = size_event {
        thread_local! {
            static IN_WM_SIZE: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
        }
        let depth = IN_WM_SIZE.with(|c| c.get());
        if depth < 4 {
            IN_WM_SIZE.with(|c| c.set(depth + 1));
            let f: WndProcFn = unsafe { std::mem::transmute(wp) };
            let lp = (((nh & 0xFFFF) << 16) | (nw & 0xFFFF)) as isize;
            let _ = f(hwnd, WM_SIZE, 0, lp);
            IN_WM_SIZE.with(|c| c.set(depth));
        }
    }
}

pub(crate) fn window_needs_paint(hwnd: usize) -> bool {
    gui().lock().unwrap().windows.get(&hwnd).map(|w| w.needs_paint).unwrap_or(false)
}

pub(crate) fn show_window_from_swp(hwnd: usize, show: bool) {
    let _ = ShowWindow(hwnd, if show { 5 } else { 0 });
}

fn find_toplevel_ancestor(g: &GuiState, mut hwnd: usize) -> usize {
    for _ in 0..32 {
        let Some(w) = g.windows.get(&hwnd) else { return hwnd };
        if w.parent == 0 {
            return hwnd;
        }
        hwnd = w.parent;
    }
    hwnd
}

/// Unified GDI / GDI+ drawing target supporting BOTH Window DCs AND Double-Buffered Memory DCs!
fn with_dc_surface_mut<F>(g: &mut GuiState, hdc: usize, f: F) -> bool
where
    F: FnOnce(&mut [u8], u32, u32),
{
    let Some((hwnd, sel_bmp)) = g.dcs.get(&hdc).map(|d| (d.hwnd, d.selected_bitmap)) else {
        return false;
    };
    if hwnd != 0 {
        let Some(win) = g.windows.get_mut(&hwnd) else { return false };
        win.ensure_rgba();
        win.app_painted = true;
        let (w, h) = (win.width, win.height);
        f(&mut win.rgba, w, h);
        return true;
    }
    if sel_bmp != 0 {
        if let Some(GdiObject::Bitmap { width, height, rgba, dib_bits, .. }) = g.gdi_objs.get_mut(&sel_bmp) {
            let (w, h) = (*width, *height);
            let want = (w as usize).saturating_mul(h as usize).saturating_mul(4);
            if want == 0 {
                return false;
            }
            if let Some(ptr) = dib_bits {
                if *ptr != 0 {
                    let slice = unsafe { std::slice::from_raw_parts_mut(*ptr as *mut u8, want) };
                    f(slice, w, h);
                    return true;
                }
            }
            if rgba.len() != want {
                rgba.resize(want, 0);
            }
            f(rgba, w, h);
            return true;
        }
    }
    false
}

pub(crate) fn dc_clear_rgba(hdc: usize, color: [u8; 4]) {
    let mut g = gui().lock().unwrap();
    let _ = with_dc_surface_mut(&mut g, hdc, |buf, w, h| {
        fill_rect_rgba(buf, w, h, 0, 0, w as i32, h as i32, color);
    });
}

pub(crate) fn dc_fill_rect_rgba(hdc: usize, x: i32, y: i32, w: i32, h: i32, color: [u8; 4]) {
    let mut g = gui().lock().unwrap();
    let _ = with_dc_surface_mut(&mut g, hdc, |buf, bw, bh| {
        if color[3] == 255 {
            fill_rect_rgba(buf, bw, bh, x, y, x + w, y + h, color);
        } else {
            let x0 = x.clamp(0, bw as i32);
            let x1 = (x + w).clamp(0, bw as i32);
            let y0 = y.clamp(0, bh as i32);
            let y1 = (y + h).clamp(0, bh as i32);
            let stride = bw as usize;
            for yy in y0..y1 {
                for xx in x0..x1 {
                    let idx = ((yy as usize) * stride + xx as usize) * 4;
                    osmund_theme::blend_pixel(buf, idx, color);
                }
            }
        }
    });
}

pub(crate) fn dc_stroke_rect_rgba(hdc: usize, x: i32, y: i32, w: i32, h: i32, color: [u8; 4]) {
    let mut g = gui().lock().unwrap();
    let _ = with_dc_surface_mut(&mut g, hdc, |buf, bw, bh| {
        draw_rect_border(buf, bw, bh, x, y, w, h, color);
    });
}

pub(crate) fn dc_draw_line_rgba(hdc: usize, x1: i32, y1: i32, x2: i32, y2: i32, color: [u8; 4]) {
    let mut g = gui().lock().unwrap();
    let _ = with_dc_surface_mut(&mut g, hdc, |buf, bw, bh| {
        draw_line_rgba(buf, bw, bh, x1, y1, x2, y2, color);
    });
}

pub(crate) fn dc_blit_rgba(hdc: usize, dx: i32, dy: i32, dw: i32, dh: i32, src: &[u8], sw: u32, sh: u32) {
    if src.is_empty() || sw == 0 || sh == 0 || dw <= 0 || dh <= 0 {
        return;
    }
    let mut g = gui().lock().unwrap();
    let _ = with_dc_surface_mut(&mut g, hdc, |buf, bw, bh| {
        if dw as u32 == sw && dh as u32 == sh {
            blit_rgba_rows(src, sw, sh, buf, bw, bh, dx, dy, dw, dh, 0, 0);
        } else {
            let x0 = dx.clamp(0, bw as i32);
            let x1 = (dx + dw).clamp(0, bw as i32);
            let y0 = dy.clamp(0, bh as i32);
            let y1 = (dy + dh).clamp(0, bh as i32);
            let stride = bw as usize;
            for yy in y0..y1 {
                let sy = ((((yy - dy) as u64) * (sh as u64)) / (dh as u64)).min(sh as u64 - 1) as usize;
                for xx in x0..x1 {
                    let sx = ((((xx - dx) as u64) * (sw as u64)) / (dw as u64)).min(sw as u64 - 1) as usize;
                    let soff = (sy * (sw as usize) + sx) * 4;
                    let doff = ((yy as usize) * stride + xx as usize) * 4;
                    if soff + 4 <= src.len() && doff + 4 <= buf.len() {
                        osmund_theme::blend_pixel(
                            buf,
                            doff,
                            [src[soff], src[soff + 1], src[soff + 2], src[soff + 3]],
                        );
                    }
                }
            }
        }
    });
}

fn draw_rect_fill(buf: &mut [u8], bw: u32, bh: u32, x: i32, y: i32, w: i32, h: i32, rgba: [u8; 4]) {
    let x0 = x.clamp(0, bw as i32) as usize;
    let y0 = y.clamp(0, bh as i32) as usize;
    let x1 = (x + w).clamp(0, bw as i32) as usize;
    let y1 = (y + h).clamp(0, bh as i32) as usize;
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let px = u32::from_ne_bytes(rgba);
    let stride = bw as usize;
    let max_px = buf.len() / 4;
    let words = unsafe { std::slice::from_raw_parts_mut(buf.as_mut_ptr() as *mut u32, max_px) };
    for yy in y0..y1 {
        let start = yy * stride + x0;
        let end = (yy * stride + x1).min(max_px);
        if start < end {
            words[start..end].fill(px);
        }
    }
}

fn draw_rect_border(buf: &mut [u8], bw: u32, bh: u32, x: i32, y: i32, w: i32, h: i32, rgba: [u8; 4]) {
    draw_rect_fill(buf, bw, bh, x, y, w, 1, rgba);
    draw_rect_fill(buf, bw, bh, x, y + h - 1, w, 1, rgba);
    draw_rect_fill(buf, bw, bh, x, y, 1, h, rgba);
    draw_rect_fill(buf, bw, bh, x + w - 1, y, 1, h, rgba);
}

struct ChildDrawItem {
    abs_x: i32,
    abs_y: i32,
    w: u32,
    h: u32,
    style: u32,
    class_name: String,
    title: String,
    focused: bool,
    app_painted: bool,
    rgba: Vec<u8>,
    ctrl_text: String,
    checked: u32,
    items: Vec<String>,
    selected_idx: i32,
    tree_items: Vec<(usize, String)>,
    tree_selected: usize,
    lv_columns: Vec<(String, i32)>,
    lv_rows: Vec<Vec<String>>,
    tabs: Vec<String>,
    tab_sel: i32,
}

fn collect_visible_children(
    g: &GuiState,
    parent: usize,
    ox: i32,
    oy: i32,
    depth: u32,
    out: &mut Vec<ChildDrawItem>,
) {
    if depth > 12 {
        return;
    }
    let order = g.window_order.clone();
    for h in order {
        let Some(w) = g.windows.get(&h) else { continue };
        if w.parent != parent || !w.visible || w.width == 0 || w.height == 0 {
            continue;
        }
        let ax = ox + w.x;
        let ay = oy + w.y;
        let cs = g.controls.get(&h);
        out.push(ChildDrawItem {
            abs_x: ax,
            abs_y: ay,
            w: w.width,
            h: w.height,
            style: w.style,
            class_name: w.class_name.clone(),
            title: w.title.clone(),
            focused: g.focused_hwnd == h,
            app_painted: w.app_painted,
            rgba: if w.app_painted { w.rgba.clone() } else { Vec::new() },
            ctrl_text: w.title.clone(),
            checked: cs.map(|c| c.checked).unwrap_or(0),
            items: cs.map(|c| c.items.clone()).unwrap_or_default(),
            selected_idx: cs.map(|c| c.cur_sel as i32).unwrap_or(-1),
            tree_items: cs.map(|c| c.tree_items.clone()).unwrap_or_default(),
            tree_selected: cs.map(|c| c.tree_selected).unwrap_or(0),
            lv_columns: cs.map(|c| c.lv_columns.clone()).unwrap_or_default(),
            lv_rows: cs.map(|c| c.lv_rows.clone()).unwrap_or_default(),
            tabs: cs.map(|c| c.tabs.clone()).unwrap_or_default(),
            tab_sel: cs.map(|c| c.tab_sel as i32).unwrap_or(0),
        });
        collect_visible_children(g, h, ax, ay, depth + 1, out);
    }
}

fn composite_children_into_toplevel(g: &mut GuiState, toplevel_hwnd: usize) {
    let pal = osmund_theme::active_palette();
    let (tw, th, top_title, top_app_painted) = {
        let Some(top) = g.windows.get(&toplevel_hwnd) else { return };
        if top.parent != 0 { return; }
        (top.width, top.height, top.title.clone(), top.app_painted)
    };
    if tw == 0 || th == 0 {
        return;
    }

    let menu_items: Vec<String> = g
        .window_menus
        .get(&toplevel_hwnd)
        .and_then(|mh| g.menus.get(mh))
        .map(|menu| {
            menu.items
                .iter()
                .filter(|it| !it.text.is_empty())
                .map(|it| osmund_theme::strip_mnemonic(&it.text))
                .collect()
        })
        .unwrap_or_default();

    let (titlebar_h, menubar_h) = toplevel_chrome_heights(g, toplevel_hwnd);
    let client_y0 = titlebar_h + menubar_h;
    let font_title = osmund_theme::spx_u(14);
    let font_ui = osmund_theme::spx_u(12);
    let font_h = font_ui as i32;

    let mut children = Vec::new();
    collect_visible_children(g, toplevel_hwnd, 0, client_y0, 0, &mut children);

    let Some(top) = g.windows.get_mut(&toplevel_hwnd) else { return };
    top.ensure_rgba();

    // Base OSmund Liquid Glass backdrop gradient (preserve direct app GDI/GDI+ canvas when app painted!)
    if !top_app_painted {
        osmund_theme::fill_vertical_gradient(
            &mut top.rgba,
            tw,
            th,
            0,
            0,
            tw as i32,
            th as i32,
            pal.window_bg_top,
            pal.window_bg_bot,
        );
    }

    // 1. Sleek DPI-Scaled OSmund Liquid Glass Titlebar Chrome
    if titlebar_h > 0 {
        osmund_theme::fill_vertical_gradient(
            &mut top.rgba,
            tw,
            th,
            0,
            0,
            tw as i32,
            titlebar_h,
            pal.titlebar_top,
            pal.titlebar_bot,
        );
        // 1px specular top rim + crisp bottom divider
        for xx in 0..(tw as usize) {
            osmund_theme::blend_pixel(&mut top.rgba, xx * 4, pal.specular_rim);
        }
        draw_rect_fill(&mut top.rgba, tw, th, 0, titlebar_h - 1, tw as i32, 1, pal.border);

        // Mini OSmund Ring + Scarlet Arc emblem on left
        let cy = titlebar_h as f32 * 0.5;
        osmund_theme::draw_osmund_title_emblem(
            &mut top.rgba,
            tw,
            th,
            osmund_theme::spx_f(18.0),
            cy,
            osmund_theme::spx_f(7.5),
            pal.is_dark,
        );
        let clean_title = osmund_theme::strip_mnemonic(&top_title);
        let title_str = if clean_title.is_empty() { "OSmund Windows App" } else { &clean_title };
        osmund_theme::draw_text_clipped(
            &mut top.rgba,
            tw,
            th,
            osmund_theme::spx(34),
            ((titlebar_h - font_title as i32) / 2).max(2),
            (tw as i32 - osmund_theme::spx(124)).max(40),
            title_str,
            font_title,
            pal.fg,
        );

        // Right-side OSmund glass window pills (minimize, maximize, Scarlet close)
        let rx = tw as i32;
        if rx > osmund_theme::spx(140) {
            let pr = osmund_theme::spx_f(5.5);
            osmund_theme::draw_circle(&mut top.rgba, tw, th, (rx - osmund_theme::spx(66)) as f32, cy, pr, pal.button_top, pal.border);
            osmund_theme::draw_circle(&mut top.rgba, tw, th, (rx - osmund_theme::spx(44)) as f32, cy, pr, pal.button_top, pal.border);
            osmund_theme::draw_circle(&mut top.rgba, tw, th, (rx - osmund_theme::spx(22)) as f32, cy, pr, pal.accent_top, pal.accent_bot);
        }
    }

    // 2. Real Win32 MenuBar (File, Edit, Search, View, ...)
    if menubar_h > 0 {
        draw_rect_fill(&mut top.rgba, tw, th, 0, titlebar_h, tw as i32, menubar_h, pal.menubar_bg);
        draw_rect_fill(&mut top.rgba, tw, th, 0, titlebar_h + menubar_h - 1, tw as i32, 1, pal.border_subtle);
        let mut mx = osmund_theme::spx(12);
        let m_ty = titlebar_h + ((menubar_h - font_h) / 2).max(2);
        for label in &menu_items {
            let w_txt = osmund_theme::measure_text_width(label, font_ui).max(osmund_theme::spx(24));
            if mx + w_txt > tw as i32 - osmund_theme::spx(8) {
                break;
            }
            osmund_theme::draw_text_clipped(&mut top.rgba, tw, th, mx, m_ty, w_txt + osmund_theme::spx(6), label, font_ui, pal.muted);
            mx += w_txt + osmund_theme::spx(16);
        }
    }

    if children.is_empty() {
        draw_rect_border(&mut top.rgba, tw, th, 0, 0, tw as i32, th as i32, pal.border_subtle);
        return;
    }

    let is_groupbox = |c: &ChildDrawItem| -> bool {
        let low = c.class_name.to_ascii_lowercase();
        low.contains("button") && (c.style & 0x0F) == 7
    };

    // Pass 0: GroupBoxes as frosted Liquid Glass cards
    for c in &children {
        if !is_groupbox(c) {
            continue;
        }
        osmund_theme::draw_glass_box(
            &mut top.rgba,
            tw,
            th,
            c.abs_x,
            c.abs_y,
            c.w as i32,
            c.h as i32,
            osmund_theme::spx(10),
            pal.card_bg,
            pal.card_bg,
            pal.border_subtle,
            Some(pal.specular_rim),
        );
        let label = osmund_theme::strip_mnemonic(&c.title);
        if !label.is_empty() {
            osmund_theme::draw_text_clipped(
                &mut top.rgba,
                tw,
                th,
                c.abs_x + osmund_theme::spx(12),
                c.abs_y + osmund_theme::spx(5),
                (c.w as i32 - osmund_theme::spx(20)).max(0),
                &label,
                font_ui,
                pal.muted,
            );
        }
    }

    // Pass 1: App-painted child canvases (Scintilla editor, SumatraPDF canvas, custom GDI/GDI+ views)
    for c in &children {
        if c.app_painted && !c.rgba.is_empty() {
            let mut draw_y = c.abs_y;
            let low = c.class_name.to_ascii_lowercase();
            if low.contains("tab") && draw_y < client_y0 + osmund_theme::spx(30) && children.iter().any(|o| {
                let ol = o.class_name.to_ascii_lowercase();
                (ol.contains("toolbar") || ol.contains("rebar")) && o.abs_y <= client_y0 + 4
            }) {
                draw_y = client_y0 + osmund_theme::spx(34);
            }
            blit_rgba_rows(
                &c.rgba,
                c.w,
                c.h,
                &mut top.rgba,
                tw,
                th,
                c.abs_x,
                draw_y,
                c.w as i32,
                c.h as i32,
                0,
                0,
            );
        }
    }

    // Pass 2: Crisp DPI-Scaled OSmund Liquid Glass Win32 Controls
    for c in &children {
        if is_groupbox(c) || c.app_painted {
            continue;
        }
        let low = c.class_name.to_ascii_lowercase();
        let clean_title = osmund_theme::strip_mnemonic(&c.title);
        let (x, y, w, h) = (c.abs_x, c.abs_y, c.w as i32, c.h as i32);

        if low.contains("treeview") {
            osmund_theme::draw_glass_box(
                &mut top.rgba,
                tw,
                th,
                x,
                y,
                w,
                h,
                osmund_theme::spx(8),
                pal.sidebar_bg,
                pal.sidebar_bg,
                pal.border_subtle,
                Some(pal.specular_rim),
            );
            let row_h = osmund_theme::spx(24);
            for (idx, (hitem, raw_txt)) in c.tree_items.iter().enumerate() {
                let ry = y + osmund_theme::spx(6) + (idx as i32) * row_h;
                if ry + row_h > y + h - osmund_theme::spx(4) {
                    break;
                }
                let selected = (*hitem == c.tree_selected) || (c.tree_selected == 0 && idx == 0);
                if selected {
                    osmund_theme::draw_glass_box(
                        &mut top.rgba,
                        tw,
                        th,
                        x + osmund_theme::spx(6),
                        ry,
                        (w - osmund_theme::spx(12)).max(4),
                        row_h - 2,
                        osmund_theme::spx(6),
                        pal.selection_bg,
                        pal.selection_bg,
                        pal.border,
                        None,
                    );
                    draw_rect_fill(&mut top.rgba, tw, th, x + osmund_theme::spx(7), ry + osmund_theme::spx(4), 3, row_h - osmund_theme::spx(10), pal.accent_top);
                }
                let txt = osmund_theme::strip_mnemonic(raw_txt);
                osmund_theme::draw_text_clipped(
                    &mut top.rgba,
                    tw,
                    th,
                    x + osmund_theme::spx(16),
                    ry + ((row_h - font_h) / 2).max(1),
                    (w - osmund_theme::spx(26)).max(0),
                    &txt,
                    font_ui,
                    if selected { pal.fg } else { pal.muted },
                );
            }
        } else if low.contains("combobox") {
            let ch = h.clamp(osmund_theme::spx(22), osmund_theme::spx(28));
            let border = if c.focused { pal.accent_blue } else { pal.border };
            osmund_theme::draw_glass_box(
                &mut top.rgba,
                tw,
                th,
                x,
                y,
                w,
                ch,
                osmund_theme::spx(6),
                pal.input_bg,
                pal.input_bg,
                border,
                None,
            );
            let sel_txt = if c.selected_idx >= 0 {
                c.items.get(c.selected_idx as usize).cloned().unwrap_or_default()
            } else if !c.items.is_empty() {
                c.items[0].clone()
            } else {
                clean_title.clone()
            };
            if !sel_txt.is_empty() {
                osmund_theme::draw_text_clipped(
                    &mut top.rgba,
                    tw,
                    th,
                    x + osmund_theme::spx(8),
                    y + ((ch - font_h) / 2).max(1),
                    (w - osmund_theme::spx(28)).max(0),
                    &osmund_theme::strip_mnemonic(&sel_txt),
                    font_ui,
                    pal.fg,
                );
            }
            osmund_theme::draw_chevron_down(&mut top.rgba, tw, th, x + w - osmund_theme::spx(13), y + ch / 2 - 2, pal.muted);
        } else if low.contains("edit") || low.contains("richedit") || low.contains("scintilla") {
            let border = if c.focused { pal.accent_blue } else { pal.border };
            osmund_theme::draw_glass_box(
                &mut top.rgba,
                tw,
                th,
                x,
                y,
                w,
                h,
                osmund_theme::spx(6),
                pal.input_bg,
                pal.input_bg,
                border,
                None,
            );
            let display = if !c.ctrl_text.is_empty() { &c.ctrl_text } else { &clean_title };
            if !display.is_empty() {
                osmund_theme::draw_text_clipped(
                    &mut top.rgba,
                    tw,
                    th,
                    x + osmund_theme::spx(8),
                    y + ((h - font_h) / 2).clamp(osmund_theme::spx(4), osmund_theme::spx(10)),
                    (w - osmund_theme::spx(16)).max(0),
                    display,
                    font_ui,
                    pal.fg,
                );
            }
        } else if low.contains("button") {
            let bs = c.style & 0x0F;
            let font_ctrl = osmund_theme::spx_u(11);
            let font_ctrl_h = font_ctrl as i32;
            if bs == 4 || bs == 9 {
                let cy = (y + h / 2) as f32;
                let cx = (x + osmund_theme::spx(8)) as f32;
                let active = c.checked != 0;
                osmund_theme::draw_circle(
                    &mut top.rgba,
                    tw,
                    th,
                    cx,
                    cy,
                    osmund_theme::spx_f(6.0),
                    pal.input_bg,
                    if active { pal.accent_blue } else { pal.border },
                );
                if active {
                    osmund_theme::draw_circle(&mut top.rgba, tw, th, cx, cy, osmund_theme::spx_f(3.0), pal.accent_top, pal.accent_top);
                }
                if !clean_title.is_empty() {
                    osmund_theme::draw_text_clipped(
                        &mut top.rgba,
                        tw,
                        th,
                        x + osmund_theme::spx(18),
                        y + ((h - font_ctrl_h) / 2).max(0),
                        (w - osmund_theme::spx(4)).max(0),
                        &clean_title,
                        font_ctrl,
                        pal.fg,
                    );
                }
            } else if bs == 2 || bs == 3 || bs == 5 || bs == 6 {
                let cb_sz = osmund_theme::spx(13);
                let cy = y + (h - cb_sz) / 2;
                let active = c.checked != 0;
                osmund_theme::draw_glass_box(
                    &mut top.rgba,
                    tw,
                    th,
                    x + 2,
                    cy,
                    cb_sz,
                    cb_sz,
                    osmund_theme::spx(4),
                    if active { pal.accent_top } else { pal.input_bg },
                    if active { pal.accent_bot } else { pal.input_bg },
                    if active { pal.accent_top } else { pal.border },
                    None,
                );
                if !clean_title.is_empty() {
                    osmund_theme::draw_text_clipped(
                        &mut top.rgba,
                        tw,
                        th,
                        x + osmund_theme::spx(19),
                        y + ((h - font_ctrl_h) / 2).max(0),
                        (w - osmund_theme::spx(16)).max(0),
                        &clean_title,
                        font_ctrl,
                        pal.fg,
                    );
                }
            } else if !clean_title.is_empty() || (w >= osmund_theme::spx(24) && h >= osmund_theme::spx(18)) {
                let is_primary = bs == 1
                    || clean_title.eq_ignore_ascii_case("Open")
                    || clean_title.eq_ignore_ascii_case("OK")
                    || clean_title.eq_ignore_ascii_case("Apply");
                let (bt, bb, bd) = if is_primary {
                    (pal.accent_top, pal.accent_bot, pal.accent_top)
                } else {
                    (pal.button_top, pal.button_bot, pal.border)
                };
                osmund_theme::draw_glass_box(
                    &mut top.rgba,
                    tw,
                    th,
                    x,
                    y,
                    w,
                    h,
                    osmund_theme::spx(6),
                    bt,
                    bb,
                    bd,
                    Some(pal.specular_rim),
                );
                if !clean_title.is_empty() {
                    let tw_txt = osmund_theme::measure_text_width(&clean_title, font_ctrl);
                    let tx = x + ((w - tw_txt) / 2).max(osmund_theme::spx(5));
                    let ty = y + ((h - font_ctrl_h) / 2).max(2);
                    osmund_theme::draw_text_clipped(
                        &mut top.rgba,
                        tw,
                        th,
                        tx,
                        ty,
                        (w - osmund_theme::spx(8)).max(0),
                        &clean_title,
                        font_ctrl,
                        pal.fg,
                    );
                }
            }
        } else if low.contains("listview") {
            osmund_theme::draw_glass_box(
                &mut top.rgba,
                tw,
                th,
                x,
                y,
                w,
                h,
                osmund_theme::spx(8),
                pal.input_bg,
                pal.input_bg,
                pal.border_subtle,
                None,
            );
            let hdr_h = if c.lv_columns.is_empty() { 0 } else { osmund_theme::spx(26) };
            if hdr_h > 0 {
                draw_rect_fill(&mut top.rgba, tw, th, x + 1, y + 1, w - 2, hdr_h, pal.menubar_bg);
                draw_rect_fill(&mut top.rgba, tw, th, x + 1, y + hdr_h, w - 2, 1, pal.border_subtle);
                let mut cx = x + osmund_theme::spx(8);
                for (col_name, col_w) in &c.lv_columns {
                    let cw = (*col_w).max(osmund_theme::spx(70));
                    if cx >= x + w - osmund_theme::spx(8) { break; }
                    osmund_theme::draw_text_clipped(
                        &mut top.rgba,
                        tw,
                        th,
                        cx,
                        y + ((hdr_h - font_h) / 2).max(2),
                        (cw - osmund_theme::spx(8)).min(x + w - cx - osmund_theme::spx(4)).max(0),
                        &osmund_theme::strip_mnemonic(col_name),
                        font_ui,
                        pal.muted,
                    );
                    cx += cw;
                }
            }
            let row_h = osmund_theme::spx(24);
            let row_y0 = y + hdr_h + osmund_theme::spx(4);
            for (r_idx, row_cells) in c.lv_rows.iter().enumerate() {
                let ry = row_y0 + (r_idx as i32) * row_h;
                if ry + row_h > y + h - 2 { break; }
                let selected = r_idx as i32 == c.selected_idx;
                if selected {
                    osmund_theme::draw_glass_box(
                        &mut top.rgba,
                        tw,
                        th,
                        x + 4,
                        ry,
                        (w - 8).max(4),
                        row_h - 2,
                        osmund_theme::spx(5),
                        pal.selection_bg,
                        pal.selection_bg,
                        pal.border,
                        None,
                    );
                }
                let mut cx = x + osmund_theme::spx(8);
                for (ci, cell) in row_cells.iter().enumerate() {
                    let cw = c.lv_columns.get(ci).map(|(_, w)| (*w).max(osmund_theme::spx(70))).unwrap_or(w - osmund_theme::spx(16));
                    if cx >= x + w - osmund_theme::spx(8) { break; }
                    osmund_theme::draw_text_clipped(
                        &mut top.rgba,
                        tw,
                        th,
                        cx,
                        ry + ((row_h - font_h) / 2).max(1),
                        (cw - osmund_theme::spx(8)).min(x + w - cx - osmund_theme::spx(4)).max(0),
                        &osmund_theme::strip_mnemonic(cell),
                        font_ui,
                        if selected { pal.fg } else { pal.muted },
                    );
                    cx += cw;
                }
            }
        } else if low.contains("listbox") {
            osmund_theme::draw_glass_box(
                &mut top.rgba,
                tw,
                th,
                x,
                y,
                w,
                h,
                osmund_theme::spx(8),
                pal.input_bg,
                pal.input_bg,
                pal.border_subtle,
                None,
            );
            let row_h = osmund_theme::spx(22);
            for (idx, raw_txt) in c.items.iter().enumerate() {
                let ry = y + osmund_theme::spx(4) + (idx as i32) * row_h;
                if ry + row_h > y + h - 2 {
                    break;
                }
                let selected = idx as i32 == c.selected_idx;
                if selected {
                    osmund_theme::draw_glass_box(
                        &mut top.rgba,
                        tw,
                        th,
                        x + 4,
                        ry,
                        (w - 8).max(4),
                        row_h - 2,
                        osmund_theme::spx(5),
                        pal.selection_bg,
                        pal.selection_bg,
                        pal.border,
                        None,
                    );
                }
                osmund_theme::draw_text_clipped(
                    &mut top.rgba,
                    tw,
                    th,
                    x + osmund_theme::spx(10),
                    ry + ((row_h - font_h) / 2).max(1),
                    (w - osmund_theme::spx(18)).max(0),
                    &osmund_theme::strip_mnemonic(raw_txt),
                    font_ui,
                    if selected { pal.fg } else { pal.muted },
                );
            }
        } else if low.contains("tab") {
            if c.tabs.is_empty() {
                continue;
            }
            let tab_h = h.min(osmund_theme::spx(30));
            // Keep tab strip cleanly below any top ReBar/Toolbar strip so toolbar controls never clip!
            let ty_bar = if y < client_y0 + osmund_theme::spx(30) && children.iter().any(|o| {
                let ol = o.class_name.to_ascii_lowercase();
                (ol.contains("toolbar") || ol.contains("rebar")) && o.abs_y <= client_y0 + 4
            }) {
                client_y0 + osmund_theme::spx(34)
            } else {
                y
            };
            draw_rect_fill(&mut top.rgba, tw, th, x, ty_bar, w, tab_h, pal.menubar_bg);
            draw_rect_fill(&mut top.rgba, tw, th, x, ty_bar + tab_h - 1, w, 1, pal.border_subtle);
            let mut tx = x + osmund_theme::spx(6);
            for (ti, tab_name) in c.tabs.iter().enumerate() {
                let lbl = osmund_theme::strip_mnemonic(tab_name);
                let tw_tab = (osmund_theme::measure_text_width(&lbl, font_ui) + osmund_theme::spx(24)).clamp(osmund_theme::spx(64), osmund_theme::spx(220));
                if tx + tw_tab > x + w { break; }
                let active = ti as i32 == c.tab_sel;
                if active {
                    osmund_theme::draw_glass_box(
                        &mut top.rgba,
                        tw,
                        th,
                        tx,
                        ty_bar + 2,
                        tw_tab,
                        tab_h - 3,
                        osmund_theme::spx(6),
                        pal.card_bg,
                        pal.card_bg,
                        pal.border,
                        Some(pal.specular_rim),
                    );
                    draw_rect_fill(&mut top.rgba, tw, th, tx + osmund_theme::spx(6), ty_bar + tab_h - 3, tw_tab - osmund_theme::spx(12), 2, pal.accent_top);
                }
                osmund_theme::draw_text_clipped(
                    &mut top.rgba,
                    tw,
                    th,
                    tx + osmund_theme::spx(10),
                    ty_bar + ((tab_h - font_h) / 2).max(2),
                    (tw_tab - osmund_theme::spx(16)).max(0),
                    &lbl,
                    font_ui,
                    if active { pal.fg } else { pal.muted },
                );
                tx += tw_tab + osmund_theme::spx(4);
            }
        } else if low.contains("static") {
            if !clean_title.is_empty() {
                osmund_theme::draw_text_clipped(
                    &mut top.rgba,
                    tw,
                    th,
                    x + 2,
                    y + ((h - font_h) / 2).clamp(0, osmund_theme::spx(6)),
                    w.max(0),
                    &clean_title,
                    font_ui,
                    pal.muted,
                );
            } else if h <= 4 {
                draw_rect_fill(&mut top.rgba, tw, th, x, y, w, 1, pal.border_subtle);
            }
        } else if low.contains("toolbar") || low.contains("rebar") || low.contains("status") {
            osmund_theme::draw_glass_box(
                &mut top.rgba,
                tw,
                th,
                x,
                y,
                w,
                h,
                osmund_theme::spx(4),
                pal.menubar_bg,
                pal.menubar_bg,
                pal.border_subtle,
                None,
            );
            if !clean_title.is_empty() {
                osmund_theme::draw_text_clipped(
                    &mut top.rgba,
                    tw,
                    th,
                    x + osmund_theme::spx(8),
                    y + ((h - font_h) / 2).max(2),
                    (w - osmund_theme::spx(14)).max(0),
                    &clean_title,
                    font_ui,
                    pal.muted,
                );
            }
        } else if !clean_title.is_empty() {
            osmund_theme::draw_glass_box(
                &mut top.rgba,
                tw,
                th,
                x,
                y,
                w,
                h,
                osmund_theme::spx(6),
                pal.card_bg,
                pal.card_bg,
                pal.border_subtle,
                None,
            );
            osmund_theme::draw_text_clipped(
                &mut top.rgba,
                tw,
                th,
                x + osmund_theme::spx(8),
                y + osmund_theme::spx(4),
                (w - osmund_theme::spx(14)).max(0),
                &clean_title,
                font_ui,
                pal.fg,
            );
        }
    }

    draw_rect_border(&mut top.rgba, tw, th, 0, 0, tw as i32, th as i32, pal.border_subtle);
}

/// Zero-allocation direct SWAR BGRA→RGBA / RGBA→RGBA `BitBlt` / `StretchBlt`
/// supporting Window DCs AND double-buffered Memory DCs (`CreateCompatibleDC` / `CreateDIBSection`)!
#[allow(clippy::too_many_arguments)]
pub(crate) fn blit_dc_scaled(
    dst_hdc: usize,
    dx: i32,
    dy: i32,
    dw_req: i32,
    dh_req: i32,
    src_hdc: usize,
    sx: i32,
    sy: i32,
    sw_req: i32,
    sh_req: i32,
) -> i32 {
    if dw_req <= 0 || dh_req <= 0 || sw_req <= 0 || sh_req <= 0 {
        return 1;
    }
    let mut g = gui().lock().unwrap();
    let (dst_hwnd, dst_bmp_id) = match g.dcs.get(&dst_hdc) {
        Some(d) => (d.hwnd, d.selected_bitmap),
        None => return 0,
    };
    if dst_hwnd == 0 && dst_bmp_id == 0 {
        return 1;
    }
    enum SrcKind {
        Dib { ptr: *const u8, w: u32, h: u32, bpp: u16, palette: Vec<[u8; 4]>, top_down: bool },
        Bitmap { id: usize, w: u32, h: u32 },
        Window { hwnd: usize, w: u32, h: u32 },
    }
    let src = {
        let Some(sdc) = g.dcs.get(&src_hdc) else { return 0 };
        let bmp_id = sdc.selected_bitmap;
        if let Some(GdiObject::Bitmap { width, height, bpp, palette, rgba, dib_bits, top_down }) = g.gdi_objs.get(&bmp_id) {
            if let Some(ptr) = dib_bits {
                if *ptr == 0 { return 1; }
                SrcKind::Dib {
                    ptr: *ptr as *const u8,
                    w: *width,
                    h: *height,
                    bpp: *bpp,
                    palette: if *bpp == 8 { palette.clone() } else { Vec::new() },
                    top_down: *top_down,
                }
            } else if !rgba.is_empty() {
                SrcKind::Bitmap { id: bmp_id, w: *width, h: *height }
            } else {
                return 1;
            }
        } else if sdc.hwnd != 0 && sdc.hwnd != dst_hwnd {
            if let Some(sw) = g.windows.get(&sdc.hwnd) {
                if sw.rgba.is_empty() { return 1; }
                SrcKind::Window { hwnd: sdc.hwnd, w: sw.width, h: sw.height }
            } else {
                return 0;
            }
        } else {
            return 1;
        }
    };

    // Helper: blit source 8bpp/24bpp/32bpp DIB pixels into a destination RGBA buffer (1:1 SWAR fast-path or scaled)
    let blit_dib_into = |dst_buf: &mut [u8], d_w: u32, d_h: u32, ptr: *const u8, sw: u32, sh: u32, bpp: u16, pal: &[[u8; 4]], top_down: bool| {
        if bpp == 8 {
            let stride8 = ((sw as usize) + 3) & !3;
            let x0 = dx.clamp(0, d_w as i32);
            let x1 = (dx + dw_req).clamp(0, d_w as i32);
            let y0 = dy.clamp(0, d_h as i32);
            let y1 = (dy + dh_req).clamp(0, d_h as i32);
            for yy in y0..y1 {
                let syy = sy + ((((yy - dy) as i64) * (sh_req as i64)) / (dh_req as i64)) as i32;
                if syy < 0 || syy >= sh as i32 { continue; }
                let src_row = if top_down { syy as usize } else { (sh as usize) - 1 - (syy as usize) };
                let s_row_off = src_row * stride8;
                for xx in x0..x1 {
                    let sxx = sx + ((((xx - dx) as i64) * (sw_req as i64)) / (dw_req as i64)) as i32;
                    if sxx < 0 || sxx >= sw as i32 { continue; }
                    let idx = unsafe { *ptr.add(s_row_off + sxx as usize) } as usize;
                    let px = pal.get(idx).copied().unwrap_or([idx as u8, idx as u8, idx as u8, 255]);
                    let d_off = ((yy as usize) * (d_w as usize) + xx as usize) * 4;
                    if d_off + 4 <= dst_buf.len() {
                        dst_buf[d_off..d_off + 4].copy_from_slice(&px);
                    }
                }
            }
            return;
        }
        if bpp == 24 {
            let stride24 = ((sw as usize) * 3 + 3) & !3;
            let x0 = dx.clamp(0, d_w as i32);
            let x1 = (dx + dw_req).clamp(0, d_w as i32);
            let y0 = dy.clamp(0, d_h as i32);
            let y1 = (dy + dh_req).clamp(0, d_h as i32);
            for yy in y0..y1 {
                let syy = sy + ((((yy - dy) as i64) * (sh_req as i64)) / (dh_req as i64)) as i32;
                if syy < 0 || syy >= sh as i32 { continue; }
                let src_row = if top_down { syy as usize } else { (sh as usize) - 1 - (syy as usize) };
                let s_row_off = src_row * stride24;
                for xx in x0..x1 {
                    let sxx = sx + ((((xx - dx) as i64) * (sw_req as i64)) / (dw_req as i64)) as i32;
                    if sxx < 0 || sxx >= sw as i32 { continue; }
                    let s_off = s_row_off + (sxx as usize) * 3;
                    let d_off = ((yy as usize) * (d_w as usize) + xx as usize) * 4;
                    if d_off + 4 <= dst_buf.len() {
                        unsafe {
                            dst_buf[d_off] = *ptr.add(s_off + 2);
                            dst_buf[d_off + 1] = *ptr.add(s_off + 1);
                            dst_buf[d_off + 2] = *ptr.add(s_off);
                            dst_buf[d_off + 3] = 255;
                        }
                    }
                }
            }
            return;
        }
        if dw_req == sw_req && dh_req == sh_req {
            let x_start = 0.max(-dx).max(-sx);
            let x_end = dw_req.min(d_w as i32 - dx).min(sw as i32 - sx);
            if x_start < x_end {
                let count = (x_end - x_start) as usize;
                for row in 0..dh_req {
                    let yy = dy + row;
                    let syy = sy + row;
                    if yy < 0 || yy >= d_h as i32 || syy < 0 || syy >= sh as i32 { continue; }
                    let src_row = if top_down { syy as usize } else { (sh as usize) - 1 - (syy as usize) };
                    let s_off = (src_row * (sw as usize) + (sx + x_start) as usize) * 4;
                    let d_off = ((yy as usize) * (d_w as usize) + (dx + x_start) as usize) * 4;
                    if d_off + count * 4 <= dst_buf.len() {
                        let sp = unsafe { ptr.add(s_off) as *const u32 };
                        let dp = unsafe { dst_buf.as_mut_ptr().add(d_off) as *mut u32 };
                        for i in 0..count {
                            let bgra = unsafe { sp.add(i).read_unaligned() };
                            let rgba = ((bgra & 0x00FF_00FF).rotate_left(16)) | (bgra & 0x0000_FF00) | 0xFF00_0000;
                            unsafe { dp.add(i).write_unaligned(rgba) };
                        }
                    }
                }
            }
        } else {
            let x0 = dx.clamp(0, d_w as i32);
            let x1 = (dx + dw_req).clamp(0, d_w as i32);
            let y0 = dy.clamp(0, d_h as i32);
            let y1 = (dy + dh_req).clamp(0, d_h as i32);
            for yy in y0..y1 {
                let syy = sy + ((((yy - dy) as i64) * (sh_req as i64)) / (dh_req as i64)) as i32;
                if syy < 0 || syy >= sh as i32 { continue; }
                let src_row = if top_down { syy as usize } else { (sh as usize) - 1 - (syy as usize) };
                for xx in x0..x1 {
                    let sxx = sx + ((((xx - dx) as i64) * (sw_req as i64)) / (dw_req as i64)) as i32;
                    if sxx < 0 || sxx >= sw as i32 { continue; }
                    let s_off = (src_row * (sw as usize) + sxx as usize) * 4;
                    let d_off = ((yy as usize) * (d_w as usize) + xx as usize) * 4;
                    if d_off + 4 <= dst_buf.len() {
                        let bgra = unsafe { (ptr.add(s_off) as *const u32).read_unaligned() };
                        let rgba = ((bgra & 0x00FF_00FF).rotate_left(16)) | (bgra & 0x0000_FF00) | 0xFF00_0000;
                        unsafe { (dst_buf.as_mut_ptr().add(d_off) as *mut u32).write_unaligned(rgba) };
                    }
                }
            }
        }
    };

    let blit_rgba_scaled = |src_rgba: &[u8], sw: u32, sh: u32, dst_buf: &mut [u8], d_w: u32, d_h: u32| {
        if dw_req == sw_req && dh_req == sh_req {
            blit_rgba_rows(src_rgba, sw, sh, dst_buf, d_w, d_h, dx, dy, dw_req, dh_req, sx, sy);
        } else {
            let x0 = dx.clamp(0, d_w as i32);
            let x1 = (dx + dw_req).clamp(0, d_w as i32);
            let y0 = dy.clamp(0, d_h as i32);
            let y1 = (dy + dh_req).clamp(0, d_h as i32);
            for yy in y0..y1 {
                let syy = sy + ((((yy - dy) as i64) * (sh_req as i64)) / (dh_req as i64)) as i32;
                if syy < 0 || syy >= sh as i32 { continue; }
                for xx in x0..x1 {
                    let sxx = sx + ((((xx - dx) as i64) * (sw_req as i64)) / (dw_req as i64)) as i32;
                    if sxx < 0 || sxx >= sw as i32 { continue; }
                    let soff = ((syy as usize) * (sw as usize) + sxx as usize) * 4;
                    let doff = ((yy as usize) * (d_w as usize) + xx as usize) * 4;
                    if soff + 4 <= src_rgba.len() && doff + 4 <= dst_buf.len() {
                        dst_buf[doff..doff + 4].copy_from_slice(&src_rgba[soff..soff + 4]);
                    }
                }
            }
        }
    };

    // Case 1: Destination is a Memory DC (offscreen double-buffer Bitmap / DIBSection!)
    if dst_hwnd == 0 {
        let src_snapshot: Option<(Vec<u8>, u32, u32)> = match src {
            SrcKind::Dib { .. } => None,
            SrcKind::Bitmap { id, w, h } => {
                if id == dst_bmp_id { return 1; }
                if let Some(GdiObject::Bitmap { rgba, .. }) = g.gdi_objs.get(&id) {
                    Some((rgba.clone(), w, h))
                } else {
                    return 1;
                }
            }
            SrcKind::Window { hwnd, w, h } => {
                g.windows.get(&hwnd).map(|win| (win.rgba.clone(), w, h))
            }
        };
        if let Some(GdiObject::Bitmap { width, height, rgba, dib_bits, .. }) = g.gdi_objs.get_mut(&dst_bmp_id) {
            let (dw, dh) = (*width, *height);
            let want = (dw as usize).saturating_mul(dh as usize).saturating_mul(4);
            if want == 0 { return 1; }
            if let Some(ptr) = *dib_bits {
                if ptr != 0 {
                    // Materialize into RGBA slice, then sync back to DIB bits? For DIB dest, write RGBA cache too!
                    if rgba.len() != want {
                        rgba.resize(want, 0);
                    }
                }
            } else if rgba.len() != want {
                rgba.resize(want, 0);
            }
            match src {
                SrcKind::Dib { ptr, w: sw, h: sh, bpp, ref palette, top_down } => {
                    blit_dib_into(rgba, dw, dh, ptr, sw, sh, bpp, palette, top_down);
                }
                _ => {
                    if let Some((sbuf, sw, sh)) = src_snapshot {
                        blit_rgba_scaled(&sbuf, sw, sh, rgba, dw, dh);
                    }
                }
            }
            // If destination is also a DIBSection, keep its backing BGRA buffer updated too!
            if let Some(ptr) = *dib_bits {
                if ptr != 0 {
                    let pixels = want / 4;
                    let sp = rgba.as_ptr() as *const u32;
                    let dp = ptr as *mut u32;
                    for i in 0..pixels {
                        let px = unsafe { sp.add(i).read_unaligned() };
                        let bgra = ((px & 0x00FF_00FF).rotate_left(16)) | (px & 0xFF00_FF00);
                        unsafe { dp.add(i).write_unaligned(bgra) };
                    }
                }
            }
        }
        return 1;
    }

    // Case 2: Destination is a Window DC
    if let Some(dw) = g.windows.get_mut(&dst_hwnd) {
        dw.ensure_rgba();
        dw.app_painted = true;
    } else {
        return 0;
    }

    match src {
        SrcKind::Dib { ptr, w: sw, h: sh, bpp, ref palette, top_down } => {
            if let Some(dw) = g.windows.get_mut(&dst_hwnd) {
                let (d_w, d_h) = (dw.width, dw.height);
                blit_dib_into(&mut dw.rgba, d_w, d_h, ptr, sw, sh, bpp, palette, top_down);
                if let Some(wl) = dw.wayland.as_mut() {
                    let _ = wl.present_rgba(dw.width, dw.height, &dw.rgba);
                }
            }
        }
        SrcKind::Bitmap { id, w: sw, h: sh } => {
            let GuiState { ref gdi_objs, ref mut windows, .. } = *g;
            if let (Some(GdiObject::Bitmap { rgba: src_rgba, .. }), Some(dw)) = (gdi_objs.get(&id), windows.get_mut(&dst_hwnd)) {
                let (d_w, d_h) = (dw.width, dw.height);
                blit_rgba_scaled(src_rgba, sw, sh, &mut dw.rgba, d_w, d_h);
                if let Some(wl) = dw.wayland.as_mut() {
                    let _ = wl.present_rgba(dw.width, dw.height, &dw.rgba);
                }
            }
        }
        SrcKind::Window { hwnd: src_hwnd, w: sw, h: sh } => {
            let src_copy = g.windows.get(&src_hwnd).map(|w| w.rgba.clone()).unwrap_or_default();
            if let Some(dw) = g.windows.get_mut(&dst_hwnd) {
                let (d_w, d_h) = (dw.width, dw.height);
                blit_rgba_scaled(&src_copy, sw, sh, &mut dw.rgba, d_w, d_h);
                if let Some(wl) = dw.wayland.as_mut() {
                    let _ = wl.present_rgba(dw.width, dw.height, &dw.rgba);
                }
            }
        }
    }
    1
}

pub(crate) fn blit_dc(
    dst_hdc: usize,
    dx: i32,
    dy: i32,
    w: i32,
    h: i32,
    src_hdc: usize,
    sx: i32,
    sy: i32,
) -> i32 {
    blit_dc_scaled(dst_hdc, dx, dy, w, h, src_hdc, sx, sy, w, h)
}

fn blit_rgba_rows(
    src: &[u8], sw: u32, sh: u32,
    dst: &mut [u8], dw: u32, dh: u32,
    dx: i32, dy: i32, w: i32, h: i32, sx: i32, sy: i32,
) {
    let x_start = 0.max(-dx).max(-sx);
    let x_end = w.min(dw as i32 - dx).min(sw as i32 - sx);
    if x_start >= x_end { return; }
    let bytes = ((x_end - x_start) as usize) * 4;
    for row in 0..h {
        let yy = dy + row;
        let syy = sy + row;
        if yy < 0 || yy >= dh as i32 || syy < 0 || syy >= sh as i32 { continue; }
        let s_off = ((syy as usize) * (sw as usize) + (sx + x_start) as usize) * 4;
        let d_off = ((yy as usize) * (dw as usize) + (dx + x_start) as usize) * 4;
        if s_off + bytes <= src.len() && d_off + bytes <= dst.len() {
            dst[d_off..d_off + bytes].copy_from_slice(&src[s_off..s_off + bytes]);
        }
    }
}

#[derive(Clone)]
struct DcState {
    hwnd: usize,
    width: u32,
    height: u32,
    cur_x: i32,
    cur_y: i32,
    text_color: u32,
    bk_color: u32,
    bk_mode: i32,
    selected_brush: usize,
    selected_pen: usize,
    selected_font: usize,
    selected_bitmap: usize,
}

#[derive(Clone, Copy)]
pub(crate) struct SubclassEntry {
    pub proc: usize,
    pub uid: usize,
    pub ref_data: usize,
}

#[derive(Clone, Default)]
pub(crate) struct MenuItemRecord {
    pub id: usize,
    pub flags: u32,
    pub text: String,
    pub submenu: usize,
}

#[derive(Clone, Default)]
pub(crate) struct MenuRecord {
    pub items: Vec<MenuItemRecord>,
}

#[derive(Clone)]
pub(crate) struct ControlData {
    pub checked: u32,
    pub items: Vec<String>,
    pub cur_sel: isize,
    pub sel_start: usize,
    pub sel_end: usize,
    pub tree_items: Vec<(usize, String)>,
    pub tree_selected: usize,
    pub lv_columns: Vec<(String, i32)>,
    pub lv_rows: Vec<Vec<String>>,
    pub lv_lparams: Vec<isize>,
    pub lv_callback: bool,
    pub tabs: Vec<String>,
    pub tab_sel: isize,
    /// Toolbar buttons: `(id_cmd, width_px, is_sep)` for `ToolbarWindow32` (`TB_ADDBUTTONS` / `TB_GETITEMRECT` / `TB_GETRECT`).
    pub tb_buttons: Vec<(i32, i32, bool)>,
    pub tb_btn_w: i32,
    pub tb_btn_h: i32,
}

impl Default for ControlData {
    fn default() -> Self {
        Self {
            checked: 0,
            items: Vec::new(),
            cur_sel: -1,
            sel_start: 0,
            sel_end: 0,
            tree_items: Vec::new(),
            tree_selected: 0,
            lv_columns: Vec::new(),
            lv_rows: Vec::new(),
            lv_lparams: Vec::new(),
            lv_callback: false,
            tabs: Vec::new(),
            tab_sel: 0,
            tb_buttons: Vec::new(),
            tb_btn_w: 28,
            tb_btn_h: 26,
        }
    }
}

#[inline]
fn is_valid_win_ptr(p: usize) -> bool {
    p > 0x10000 && p < 0x0000_7FFF_FFFF_0000
}

#[derive(Clone, Copy)]
pub(crate) struct TimerRecord {
    pub interval_ms: u32,
    pub next_fire: std::time::Instant,
    pub timer_proc: usize,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct AccelEntry {
    pub f_virt: u8,
    pub _pad: u8,
    pub key: u16,
    pub cmd: u16,
}

struct GuiState {
    next_hwnd: usize,
    next_gdi: usize,
    classes: HashMap<String, WindowClass>,
    windows: HashMap<usize, WindowState>,
    window_order: Vec<usize>,
    dcs: HashMap<usize, DcState>,
    gdi_objs: HashMap<usize, GdiObject>,
    msg_queue: VecDeque<Msg>,
    quit_posted: bool,
    quit_code: usize,
    clipboard_text: String,
    clipboard_allocs: Vec<*mut u8>,
    focused_hwnd: usize,
    active_hwnd: usize,
    capture_hwnd: usize,
    cursor_pos: (i32, i32),
    key_states: [u8; 256],
    modifiers: u32,
    subclasses: HashMap<usize, Vec<SubclassEntry>>,
    menus: HashMap<usize, MenuRecord>,
    window_menus: HashMap<usize, usize>,
    controls: HashMap<usize, ControlData>,
    timers: HashMap<(usize, usize), TimerRecord>,
    accelerators: HashMap<usize, Vec<AccelEntry>>,
    next_tree_item: usize,
}

unsafe impl Send for GuiState {}

static GUI: OnceLock<Mutex<GuiState>> = OnceLock::new();

pub type ComFactoryFn = fn(&Guid, *mut *mut c_void) -> i32;
static COM_FACTORIES: OnceLock<Mutex<HashMap<Guid, ComFactoryFn>>> = OnceLock::new();

pub fn register_com_factory(clsid: Guid, factory: ComFactoryFn) {
    COM_FACTORIES
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap()
        .insert(clsid, factory);
}

fn gui() -> &'static Mutex<GuiState> {
    GUI.get_or_init(|| {
        let mut gdi_objs = HashMap::new();
        // Stock objects (WHITE_BRUSH=0, LTGRAY=1, GRAY=2, DKGRAY=3, BLACK=4, NULL=5, WHITE_PEN=6, BLACK_PEN=7)
        gdi_objs.insert(0, GdiObject::Brush { color_rgb: 0x00FF_FFFF });
        gdi_objs.insert(1, GdiObject::Brush { color_rgb: 0x00C0_C0C0 });
        gdi_objs.insert(2, GdiObject::Brush { color_rgb: 0x0080_8080 });
        gdi_objs.insert(3, GdiObject::Brush { color_rgb: 0x0040_4040 });
        gdi_objs.insert(4, GdiObject::Brush { color_rgb: 0x0000_0000 });
        gdi_objs.insert(5, GdiObject::Brush { color_rgb: 0x0000_0000 });
        gdi_objs.insert(6, GdiObject::Pen { color_rgb: 0x00FF_FFFF, width: 1 });
        gdi_objs.insert(7, GdiObject::Pen { color_rgb: 0x0000_0000, width: 1 });
        gdi_objs.insert(17, GdiObject::Font { height: 16 }); // DEFAULT_GUI_FONT
        Mutex::new(GuiState {
            next_hwnd: 0x0002_0000,
            next_gdi: 0x0005_0000,
            classes: HashMap::new(),
            windows: HashMap::new(),
            window_order: Vec::new(),
            dcs: HashMap::new(),
            gdi_objs,
            msg_queue: VecDeque::new(),
            quit_posted: false,
            quit_code: 0,
            clipboard_text: String::new(),
            clipboard_allocs: Vec::new(),
            focused_hwnd: 0,
            active_hwnd: 0,
            capture_hwnd: 0,
            cursor_pos: (0, 0),
            key_states: [0u8; 256],
            modifiers: 0,
            subclasses: HashMap::new(),
            menus: HashMap::new(),
            window_menus: HashMap::new(),
            controls: HashMap::new(),
            timers: HashMap::new(),
            accelerators: HashMap::new(),
            next_tree_item: 0x0007_0001,
        })
    })
}

/// Presents an RGBA framebuffer directly to a window's Wayland surface (zero per-frame heap alloc).
pub fn present_window_rgba(hwnd: usize, width: u32, height: u32, rgba: &[u8]) -> bool {
    static CAPTURE_ENABLED: OnceLock<bool> = OnceLock::new();
    let capture = *CAPTURE_ENABLED.get_or_init(|| {
        std::env::var_os("OSMUND_WIN_CAPTURE_PNG").is_some()
            || std::env::var_os("OBUNTU_WIN_CAPTURE_PNG").is_some()
    });
    let mut g = gui().lock().unwrap();
    let Some(win) = g.windows.get_mut(&hwnd) else { return false };
    win.width = width;
    win.height = height;
    // Skip redundant 1.2+ MB CPU shadow copy when presenting live to Wayland without PNG capture!
    if capture || win.wayland.is_none() {
        if win.rgba.len() == rgba.len() {
            win.rgba.copy_from_slice(rgba);
        } else {
            win.rgba.clear();
            win.rgba.extend_from_slice(rgba);
        }
    }
    if let Some(wl) = win.wayland.as_mut() {
        let _ = wl.present_rgba(width, height, rgba);
    }
    true
}

fn write_capture_png_atomic(hwnd: usize) {
    if let Ok(path) = std::env::var("OSMUND_WIN_CAPTURE_PNG").or_else(|_| std::env::var("OBUNTU_WIN_CAPTURE_PNG")) {
        if let Some((_, _, png)) = capture_window_png(hwnd) {
            let tmp = format!("{path}.tmp");
            if std::fs::write(&tmp, png).is_ok() {
                let _ = std::fs::rename(&tmp, &path);
            }
        }
    }
}

/// Snapshots a window's current RGBA buffer as PNG (for headless/live verification!).
pub fn capture_window_png(hwnd: usize) -> Option<(u32, u32, Vec<u8>)> {
    let g = gui().lock().unwrap();
    let win = g.windows.get(&hwnd)?;
    if win.rgba.len() < (win.width as usize).saturating_mul(win.height as usize).saturating_mul(4) {
        return None;
    }
    let png = obuntu_win_pe::encode_png_rgba(win.width, win.height, &win.rgba);
    Some((win.width, win.height, png))
}

pub fn window_dimensions(hwnd: usize) -> Option<(u32, u32)> {
    let g = gui().lock().unwrap();
    g.windows.get(&hwnd).map(|w| (w.width, w.height))
}

fn colorref_to_rgba(c: u32) -> [u8; 4] {
    [(c & 0xFF) as u8, ((c >> 8) & 0xFF) as u8, ((c >> 16) & 0xFF) as u8, 255]
}

// ---------- User32 ----------

pub extern "win64" fn RegisterClassExW(wc: *const WndClassExW) -> u16 {
    if wc.is_null() { return 0; }
    let w = unsafe { &*wc };
    let name = unsafe { read_utf16z(w.lpsz_class_name) }.to_ascii_lowercase();
    gui().lock().unwrap().classes.insert(
        name,
        WindowClass {
            wnd_proc: w.lpfn_wnd_proc,
            bg_brush: w.hbr_background,
        },
    );
    0xC001
}

pub extern "win64" fn RegisterClassW(wc: *const WndClassW) -> u16 {
    if wc.is_null() { return 0; }
    let w = unsafe { &*wc };
    let name = unsafe { read_utf16z(w.lpsz_class_name) }.to_ascii_lowercase();
    gui().lock().unwrap().classes.insert(
        name,
        WindowClass {
            wnd_proc: w.lpfn_wnd_proc,
            bg_brush: w.hbr_background,
        },
    );
    0xC001
}

pub extern "win64" fn RegisterClassExA(wc: *const WndClassExW) -> u16 {
    if wc.is_null() { return 0; }
    let w = unsafe { &*wc };
    let name = unsafe { read_cstr(w.lpsz_class_name as *const u8) }.to_ascii_lowercase();
    gui().lock().unwrap().classes.insert(
        name,
        WindowClass {
            wnd_proc: w.lpfn_wnd_proc,
            bg_brush: w.hbr_background,
        },
    );
    0xC001
}

pub extern "win64" fn RegisterClassA(wc: *const WndClassW) -> u16 {
    if wc.is_null() { return 0; }
    let w = unsafe { &*wc };
    let name = unsafe { read_cstr(w.lpsz_class_name as *const u8) }.to_ascii_lowercase();
    gui().lock().unwrap().classes.insert(
        name,
        WindowClass {
            wnd_proc: w.lpfn_wnd_proc,
            bg_brush: w.hbr_background,
        },
    );
    0xC001
}

pub extern "win64" fn CreateWindowExW(
    ex_style: u32,
    class_name: *const u16,
    window_name: *const u16,
    style: u32,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    parent: usize,
    menu: usize,
    inst: usize,
    param: usize,
) -> usize {
    let cls = if (class_name as usize) < 0x10000 {
        format!("#{:#x}", class_name as usize)
    } else {
        unsafe { read_utf16z(class_name) }
    };
    let title = unsafe { read_utf16z(window_name) };
    create_window_internal(
        ex_style, &cls, &title, style, x, y, width, height, parent, menu, inst, param,
        window_name, class_name,
    )
}

pub extern "win64" fn CreateWindowExA(
    ex_style: u32,
    class_name: *const u8,
    window_name: *const u8,
    style: u32,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    parent: usize,
    menu: usize,
    inst: usize,
    param: usize,
) -> usize {
    let cls = if (class_name as usize) < 0x10000 {
        format!("#{:#x}", class_name as usize)
    } else {
        unsafe { read_cstr(class_name) }
    };
    let title = unsafe { read_cstr(window_name) };
    create_window_internal(
        ex_style, &cls, &title, style, x, y, width, height, parent, menu, inst, param,
        window_name as *const u16, class_name as *const u16,
    )
}

#[allow(clippy::too_many_arguments)]
fn create_window_internal(
    ex_style: u32,
    cls: &str,
    title: &str,
    style: u32,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    parent: usize,
    menu: usize,
    inst: usize,
    param: usize,
    raw_name: *const u16,
    raw_class: *const u16,
) -> usize {
    let is_child = parent != 0 || (style & WS_CHILD) != 0;
    let is_initially_visible = (style & 0x1000_0000) != 0; // WS_VISIBLE
    let w = if width <= 0 || width == i32::MIN { if is_child { 200 } else { 800 } } else { (width as u32).min(3840) };
    let h = if height <= 0 || height == i32::MIN { if is_child { 32 } else { 600 } } else { (height as u32).min(2160) };
    let real_toplevel = is_real_app_toplevel(parent, style, ex_style, cls, title, w, h);

    // Lazy native Wayland xdg_toplevel: open immediately ONLY for visible real top-level app windows!
    // Hidden/tool/tooltip/helper windows defer opening a Wayland socket & RGBA buffer until ShowWindow!
    let wayland = if real_toplevel && is_initially_visible {
        let app_id = format!("osmund-win-{}", cls.to_ascii_lowercase().replace(' ', "-"));
        NativeWaylandWindow::open(
            if title.is_empty() { "OSmund Windows App" } else { title },
            &app_id,
            w,
            h,
        )
        .ok()
    } else {
        None
    };

    let (hwnd, wnd_proc) = {
        let mut g = gui().lock().unwrap();
        let hwnd = g.next_hwnd;
        g.next_hwnd += 4;
        let (wnd_proc, bg_brush) = g
            .classes
            .get(&cls.to_ascii_lowercase())
            .map(|c| (c.wnd_proc, c.bg_brush))
            .unwrap_or((DefWindowProcW as *const () as usize, 4));
        let bg_rgba = match g.gdi_objs.get(&bg_brush) {
            Some(GdiObject::Brush { color_rgb }) => colorref_to_rgba(*color_rgb),
            _ => [24, 26, 32, 255],
        };
        // Lazy zero-byte RGBA for child, tool, & hidden windows; allocate only when visible or painted!
        let rgba = if real_toplevel && is_initially_visible {
            alloc_filled_rgba(w, h, bg_rgba)
        } else {
            Vec::new()
        };
        g.windows.insert(
            hwnd,
            WindowState {
                hwnd,
                parent,
                style,
                ex_style,
                ctrl_id: menu,
                class_name: cls.to_string(),
                title: title.to_string(),
                wnd_proc,
                x: if x == i32::MIN { 0 } else { x },
                y: if y == i32::MIN { 0 } else { y },
                width: w,
                height: h,
                visible: is_initially_visible,
                needs_paint: true,
                app_painted: false,
                user_data: 0,
                extra_longs: HashMap::new(),
                rgba,
                damage: obuntu_win_platform::osmund_abi_core::damage::DamageRegion::full(w, h),
                wayland,
            },
        );
        g.window_order.push(hwnd);
        if !is_child && menu != 0 {
            g.window_menus.insert(hwnd, menu);
        }
        if real_toplevel && g.active_hwnd == 0 {
            g.active_hwnd = hwnd;
            g.focused_hwnd = hwnd;
        }
        (hwnd, wnd_proc)
    };

    if std::env::var_os("OSMUND_WIN_TRACE_GUI").is_some() {
        eprintln!(
            "[win32gui] CreateWindow hwnd=0x{hwnd:x} parent=0x{parent:x} cls={cls:?} title={title:?} style=0x{style:08x} rect=({x},{y},{w}x{h}) toplevel={real_toplevel}"
        );
    }
    if wnd_proc != 0 {
        let mut cs = CreateStructW {
            lp_create_params: param,
            h_instance: inst,
            h_menu: menu,
            hwnd_parent: parent,
            cy: h as i32,
            cx: w as i32,
            y,
            x,
            style: style as i32,
            _pad0: 0,
            lpsz_name: raw_name,
            lpsz_class: raw_class,
            dw_ex_style: ex_style,
            _pad1: 0,
        };
        let proc_fn: WndProcFn = unsafe { std::mem::transmute(wnd_proc) };
        let cs_ptr = (&mut cs as *mut CreateStructW) as isize;
        let nc_ok = proc_fn(hwnd, WM_NCCREATE, 0, cs_ptr);
        if nc_ok != 0 {
            let _ = proc_fn(hwnd, WM_CREATE, 0, cs_ptr);
        }
    }
    hwnd
}

pub extern "win64" fn ShowWindow(hwnd: usize, cmd: i32) -> i32 {
    if std::env::var_os("OSMUND_WIN_TRACE_GUI").is_some() {
        let cls = gui().lock().unwrap().windows.get(&hwnd).map(|w| w.class_name.clone()).unwrap_or_default();
        eprintln!("[win32gui] ShowWindow hwnd=0x{hwnd:x} cls={cls:?} cmd={cmd}");
    }
    if cmd != 0 {
        let is_dlg = gui()
            .lock()
            .unwrap()
            .windows
            .get(&hwnd)
            .map(|w| w.parent == 0 && w.class_name == "OSmundDialog")
            .unwrap_or(false);
        if is_dlg {
            auto_fit_dialog_size(hwnd);
        }
    }
    let mut g = gui().lock().unwrap();
    let (is_toplevel, need_wayland, w, h, client_h, title, cls, wnd_proc) = {
        let (th_c, mh_c) = toplevel_chrome_heights(&g, hwnd);
        let Some(win) = g.windows.get_mut(&hwnd) else { return 0 };
        win.visible = cmd != 0;
        win.needs_paint = true;
        let top = is_real_app_toplevel(win.parent, win.style, win.ex_style, &win.class_name, &win.title, win.width, win.height);
        if cmd != 0 && top && win.rgba.is_empty() {
            let pal = osmund_theme::active_palette();
            win.rgba = alloc_filled_rgba(win.width, win.height, pal.window_bg_bot);
        }
        let ch = (win.height as i32 - th_c - mh_c).max(1) as u32;
        (top, cmd != 0 && top && win.wayland.is_none(), win.width, win.height, ch, win.title.clone(), win.class_name.clone(), win.wnd_proc)
    };
    // Open native Hyprland Wayland xdg_toplevel lazily on first ShowWindow(SW_SHOW)!
    if need_wayland {
        drop(g);
        let app_id = format!("osmund-win-{}", cls.to_ascii_lowercase().replace(' ', "-"));
        let wl = NativeWaylandWindow::open(
            if title.is_empty() { "OSmund Windows App" } else { &title },
            &app_id,
            w,
            h,
        )
        .ok();
        g = gui().lock().unwrap();
        if let Some(win) = g.windows.get_mut(&hwnd) {
            win.wayland = wl;
        }
    }
    drop(g);

    // Deliver WM_SIZE with exact client area dimensions so apps lay out Scintilla/Toolbars/Panels/StatusBars cleanly!
    if cmd != 0 && is_toplevel && wnd_proc != 0 {
        let f: WndProcFn = unsafe { std::mem::transmute(wnd_proc) };
        let lp = (((client_h & 0xFFFF) << 16) | (w & 0xFFFF)) as isize;
        let _ = f(hwnd, WM_SIZE, 0, lp);
    }

    let mut g = gui().lock().unwrap();
    let top_target = if is_toplevel { hwnd } else { find_toplevel_ancestor(&g, hwnd) };
    let top_ok = g
        .windows
        .get(&top_target)
        .map(|tw| is_real_app_toplevel(tw.parent, tw.style, tw.ex_style, &tw.class_name, &tw.title, tw.width, tw.height) && tw.visible)
        .unwrap_or(false);
    if cmd != 0 && top_ok {
        composite_children_into_toplevel(&mut g, top_target);
        if let Some(win) = g.windows.get_mut(&top_target) {
            if let Some(wl) = win.wayland.as_mut() {
                let _ = wl.present_rgba(win.width, win.height, &win.rgba);
            }
        }
        g.msg_queue.push_back(Msg {
            hwnd,
            message: WM_PAINT,
            ..Default::default()
        });
        // Also queue WM_PAINT for visible descendant child canvases (Scintilla, SumatraPDF canvas, 7zFM panel)
        if is_toplevel {
            let mut paint_kids = Vec::new();
            for &ch in &g.window_order {
                if ch != top_target && belongs_to_root(&g, top_target, ch) {
                    if let Some(cw) = g.windows.get(&ch) {
                        if cw.visible && cw.width > 0 && cw.height > 0 && cw.wnd_proc != 0 && cw.wnd_proc != (DefWindowProcW as *const () as usize) {
                            paint_kids.push(ch);
                        }
                    }
                }
            }
            for ch in paint_kids {
                g.msg_queue.push_back(Msg { hwnd: ch, message: WM_PAINT, ..Default::default() });
            }
        }
    }
    drop(g);
    if cmd != 0 && top_ok {
        signal_gui_wakeup();
        write_capture_png_atomic(top_target);
    }
    1
}

pub extern "win64" fn UpdateWindow(hwnd: usize) -> i32 {
    let targets: Vec<(usize, usize)> = {
        let g = gui().lock().unwrap();
        let mut list = Vec::new();
        if let Some(w) = g.windows.get(&hwnd) {
            if w.wnd_proc != 0 {
                list.push((hwnd, w.wnd_proc));
            }
        }
        for &ch in &g.window_order {
            if ch != hwnd && belongs_to_root(&g, hwnd, ch) {
                if let Some(cw) = g.windows.get(&ch) {
                    if cw.visible && cw.needs_paint && cw.wnd_proc != 0 && cw.wnd_proc != (DefWindowProcW as *const () as usize) {
                        list.push((ch, cw.wnd_proc));
                    }
                }
            }
        }
        list
    };
    if targets.is_empty() {
        return 0;
    }
    for (h, wp) in targets {
        let f: WndProcFn = unsafe { std::mem::transmute(wp) };
        let _ = f(h, WM_PAINT, 0, 0);
    }
    1
}

pub extern "win64" fn DestroyWindow(hwnd: usize) -> i32 {
    let wnd_proc = {
        let g = gui().lock().unwrap();
        g.windows.get(&hwnd).map(|w| w.wnd_proc)
    };
    if let Some(wp) = wnd_proc {
        if wp != 0 {
            let f: WndProcFn = unsafe { std::mem::transmute(wp) };
            let _ = f(hwnd, WM_DESTROY, 0, 0);
        }
    }
    // Optional screenshot export via env var for automated visual verification
    write_capture_png_atomic(hwnd);
    {
        let mut g = gui().lock().unwrap();
        g.windows.remove(&hwnd);
        g.window_order.retain(|&h| h != hwnd);
        g.subclasses.remove(&hwnd);
        g.window_menus.remove(&hwnd);
        g.controls.remove(&hwnd);
        g.timers.retain(|&(h, _), _| h != hwnd);
        if g.focused_hwnd == hwnd { g.focused_hwnd = 0; }
        if g.active_hwnd == hwnd { g.active_hwnd = 0; }
        if g.capture_hwnd == hwnd { g.capture_hwnd = 0; }
    }
    1
}

pub extern "win64" fn SetWindowTextW(hwnd: usize, text: *const u16) -> i32 {
    let t = unsafe { read_utf16z(text) };
    let mut g = gui().lock().unwrap();
    if let Some(win) = g.windows.get_mut(&hwnd) {
        win.title = t.clone();
        if let Some(wl) = win.wayland.as_mut() {
            wl.set_title(&t);
        }
        1
    } else {
        0
    }
}

pub extern "win64" fn SetWindowTextA(hwnd: usize, text: *const u8) -> i32 {
    let t = unsafe { read_cstr(text) };
    let mut g = gui().lock().unwrap();
    if let Some(win) = g.windows.get_mut(&hwnd) {
        win.title = t.clone();
        if let Some(wl) = win.wayland.as_mut() {
            wl.set_title(&t);
        }
        1
    } else {
        0
    }
}

pub extern "win64" fn GetWindowTextW(hwnd: usize, buf: *mut u16, max: i32) -> i32 {
    let g = gui().lock().unwrap();
    let Some(win) = g.windows.get(&hwnd) else { return 0 };
    unsafe { write_utf16z(buf, max.max(0) as usize, &win.title) as i32 }
}

pub extern "win64" fn GetClientRect(hwnd: usize, rc: *mut Rect) -> i32 {
    if rc.is_null() { return 0; }
    let g = gui().lock().unwrap();
    let (w, mut h, is_combo) = g
        .windows
        .get(&hwnd)
        .map(|w| (w.width as i32, w.height as i32, w.class_name.to_ascii_lowercase().contains("combobox")))
        .unwrap_or((800, 600, false));
    if is_combo {
        h = h.clamp(osmund_theme::spx(22), osmund_theme::spx(28));
    }
    let (th_c, mh_c) = toplevel_chrome_heights(&g, hwnd);
    let ch = (h - th_c - mh_c).max(1);
    unsafe {
        *rc = Rect { left: 0, top: 0, right: w, bottom: ch };
    }
    1
}

pub(crate) fn set_window_wnd_proc(hwnd: usize, wp: usize) {
    if wp == 0 { return; }
    if let Some(w) = gui().lock().unwrap().windows.get_mut(&hwnd) {
        w.wnd_proc = wp;
    }
}

/// Auto-expands a modal dialog window to comfortably fit all its visible child controls + DPI chrome!
pub(crate) fn auto_fit_dialog_size(hwnd: usize) {
    let mut g = gui().lock().unwrap();
    let (th_c, mh_c) = toplevel_chrome_heights(&g, hwnd);
    let chrome_y: i32 = th_c + mh_c;
    let mut max_r = 0i32;
    let mut max_b = 0i32;
    for w in g.windows.values() {
        if w.parent == hwnd && w.visible && w.width > 0 && w.height > 0 {
            let eff_h = if w.class_name.eq_ignore_ascii_case("combobox") {
                (w.height as i32).clamp(osmund_theme::spx(22), osmund_theme::spx(28))
            } else {
                w.height as i32
            };
            max_r = max_r.max(w.x + w.width as i32);
            max_b = max_b.max(w.y + eff_h);
        }
    }
    let pad = osmund_theme::spx(18);
    if let Some(top) = g.windows.get_mut(&hwnd) {
        let min_w = top.width.max(osmund_theme::spx_u(560));
        let min_h = top.height.max(osmund_theme::spx_u(460));
        let want_w = ((max_r + pad) as u32).clamp(min_w, 1800);
        let want_h = ((max_b + chrome_y + pad) as u32).clamp(min_h, 1150);
        if want_w != top.width || want_h != top.height {
            top.width = want_w;
            top.height = want_h;
            let pal = osmund_theme::active_palette();
            top.rgba = alloc_filled_rgba(want_w, want_h, pal.window_bg_bot);
        }
    }
}

pub extern "win64" fn GetWindowRect(hwnd: usize, rc: *mut Rect) -> i32 {
    if rc.is_null() { return 0; }
    let g = gui().lock().unwrap();
    let Some(win) = g.windows.get(&hwnd) else {
        unsafe { *rc = Rect { left: 0, top: 0, right: 800, bottom: 600 }; }
        return 0;
    };
    let w = win.width as i32;
    let h = if win.class_name.to_ascii_lowercase().contains("combobox") {
        // Windows reports collapsed ComboBox height in GetWindowRect, never the dropdown list height!
        (win.height as i32).clamp(osmund_theme::spx(22), osmund_theme::spx(28))
    } else {
        win.height as i32
    };
    let (ax, ay) = window_origin_in_screen(&g, hwnd);
    unsafe {
        *rc = Rect {
            left: ax,
            top: ay,
            right: ax + w,
            bottom: ay + h,
        };
    }
    1
}

pub(crate) fn adjust_window_rect_for_dpi(rc: *mut Rect, style: u32, menu: i32, _ex: u32, dpi: u32) -> i32 {
    if rc.is_null() { return 0; }
    let d = if dpi == 0 { osmund_theme::active_dpi() } else { dpi };
    let cap_h = if (style & 0x00C0_0000) != 0 { osmund_theme::spx_dpi(34, d) } else { 0 };
    let menu_h = if menu != 0 { osmund_theme::spx_dpi(26, d) } else { 0 };
    unsafe {
        (*rc).top -= cap_h + menu_h;
    }
    1
}

pub extern "win64" fn AdjustWindowRectEx(rc: *mut Rect, style: u32, menu: i32, ex: u32) -> i32 {
    adjust_window_rect_for_dpi(rc, style, menu, ex, osmund_theme::active_dpi())
}

pub extern "win64" fn AdjustWindowRect(rc: *mut Rect, style: u32, menu: i32) -> i32 {
    AdjustWindowRectEx(rc, style, menu, 0)
}

pub extern "win64" fn InvalidateRect(hwnd: usize, rc: *const Rect, _erase: i32) -> i32 {
    use obuntu_win_platform::osmund_abi_core::damage::{DamageRect, DamageRegion};
    let ok = {
        let mut g = gui().lock().unwrap();
        if let Some((w, h)) = g.windows.get(&hwnd).map(|win| (win.width, win.height)) {
            let mut off_x = 0i32;
            let mut off_y = 0i32;
            let mut cur = hwnd;
            let mut top_hwnd = hwnd;
            for _ in 0..32 {
                let Some(cw) = g.windows.get(&cur) else { break };
                if cw.parent == 0 {
                    top_hwnd = cur;
                    break;
                }
                off_x = off_x.saturating_add(cw.x);
                off_y = off_y.saturating_add(cw.y);
                cur = cw.parent;
            }
            if let Some(win) = g.windows.get_mut(&hwnd) {
                win.needs_paint = true;
            }
            if let Some(top) = g.windows.get_mut(&top_hwnd) {
                if rc.is_null() {
                    if top_hwnd == hwnd {
                        top.damage = DamageRegion::full(top.width, top.height);
                    } else {
                        let x = off_x.max(0);
                        let y = off_y.max(0);
                        top.damage.push(DamageRect::new(x, y, w, h));
                    }
                } else {
                    let r = unsafe { *rc };
                    let x0 = off_x.saturating_add(r.left).max(0);
                    let y0 = off_y.saturating_add(r.top).max(0);
                    let rw = (r.right.saturating_sub(r.left)).max(0) as u32;
                    let rh = (r.bottom.saturating_sub(r.top)).max(0) as u32;
                    if rw > 0 && rh > 0 {
                        top.damage.push(DamageRect::new(x0, y0, rw, rh));
                    }
                }
            }
            g.msg_queue.push_back(Msg { hwnd, message: WM_PAINT, ..Default::default() });
            true
        } else {
            false
        }
    };
    if ok {
        signal_gui_wakeup();
        1
    } else {
        0
    }
}

/// Converts Linux evdev keycodes (from Wayland `wl_keyboard::key`) into `(VK_*, optional UTF-16 char)`
/// respecting active Shift and CapsLock modifier state.
fn evdev_to_win_vk(evdev: u32, shift: bool, caps: bool) -> (usize, Option<u16>) {
    let alpha = |lo: u8, vk: u8| -> (usize, Option<u16>) {
        let upper = shift ^ caps;
        (vk as usize, Some((if upper { lo.to_ascii_uppercase() } else { lo }) as u16))
    };
    let pair = |vk: usize, normal: u8, shifted: u8| -> (usize, Option<u16>) {
        (vk, Some((if shift { shifted } else { normal }) as u16))
    };
    match evdev {
        1 => (0x1B, Some(0x1B)), // ESC
        2 => pair(b'1' as usize, b'1', b'!'),
        3 => pair(b'2' as usize, b'2', b'@'),
        4 => pair(b'3' as usize, b'3', b'#'),
        5 => pair(b'4' as usize, b'4', b'$'),
        6 => pair(b'5' as usize, b'5', b'%'),
        7 => pair(b'6' as usize, b'6', b'^'),
        8 => pair(b'7' as usize, b'7', b'&'),
        9 => pair(b'8' as usize, b'8', b'*'),
        10 => pair(b'9' as usize, b'9', b'('),
        11 => pair(b'0' as usize, b'0', b')'),
        12 => pair(0xBD, b'-', b'_'),
        13 => pair(0xBB, b'=', b'+'),
        14 => (0x08, Some(0x08)), // BACKSPACE
        15 => (0x09, Some(b'\t' as u16)), // TAB
        16 => alpha(b'q', b'Q'),
        17 => alpha(b'w', b'W'),
        18 => alpha(b'e', b'E'),
        19 => alpha(b'r', b'R'),
        20 => alpha(b't', b'T'),
        21 => alpha(b'y', b'Y'),
        22 => alpha(b'u', b'U'),
        23 => alpha(b'i', b'I'),
        24 => alpha(b'o', b'O'),
        25 => alpha(b'p', b'P'),
        26 => pair(0xDB, b'[', b'{'),
        27 => pair(0xDD, b']', b'}'),
        28 => (0x0D, Some(b'\r' as u16)), // ENTER
        29 | 97 => (VK_CONTROL, None),
        30 => alpha(b'a', b'A'),
        31 => alpha(b's', b'S'),
        32 => alpha(b'd', b'D'),
        33 => alpha(b'f', b'F'),
        34 => alpha(b'g', b'G'),
        35 => alpha(b'h', b'H'),
        36 => alpha(b'j', b'J'),
        37 => alpha(b'k', b'K'),
        38 => alpha(b'l', b'L'),
        39 => pair(0xBA, b';', b':'),
        40 => pair(0xDE, b'\'', b'"'),
        41 => pair(0xC0, b'`', b'~'),
        42 | 54 => (VK_SHIFT, None),
        43 => pair(0xDC, b'\\', b'|'),
        44 => alpha(b'z', b'Z'),
        45 => alpha(b'x', b'X'),
        46 => alpha(b'c', b'C'),
        47 => alpha(b'v', b'V'),
        48 => alpha(b'b', b'B'),
        49 => alpha(b'n', b'N'),
        50 => alpha(b'm', b'M'),
        51 => pair(0xBC, b',', b'<'),
        52 => pair(0xBE, b'.', b'>'),
        53 => pair(0xBF, b'/', b'?'),
        56 | 100 => (VK_MENU, None),
        57 => (0x20, Some(b' ' as u16)), // SPACE
        58 => (VK_CAPITAL, None),
        59..=68 => (0x70 + (evdev - 59) as usize, None), // F1..F10
        87 => (0x7A, None), // F11
        88 => (0x7B, None), // F12
        102 => (0x24, None), // HOME
        103 => (0x26, None), // UP
        104 => (0x21, None), // PRIOR/PGUP
        105 => (0x25, None), // LEFT
        106 => (0x27, None), // RIGHT
        107 => (0x23, None), // END
        108 => (0x28, None), // DOWN
        109 => (0x22, None), // NEXT/PGDN
        110 => (0x2D, None), // INSERT
        111 => (0x2E, None), // DELETE
        other => (other as usize, None),
    }
}

/// Computes cumulative screen-space `(x, y)` of `hwnd`'s window outer origin (consistent across
/// `GetWindowRect`, `ClientToScreen`, `ScreenToClient`, and `MapWindowPoints`!).
fn window_origin_in_screen(g: &GuiState, hwnd: usize) -> (i32, i32) {
    let mut ox = 0i32;
    let mut oy = 0i32;
    let mut cur = hwnd;
    let mut is_child_chain = false;
    for _ in 0..32 {
        let Some(w) = g.windows.get(&cur) else { break };
        ox += w.x;
        oy += w.y;
        if w.parent == 0 {
            if is_child_chain {
                let (th_c, mh_c) = toplevel_chrome_heights(g, cur);
                oy += th_c + mh_c;
            }
            break;
        }
        is_child_chain = true;
        cur = w.parent;
    }
    (ox, oy)
}

/// Computes cumulative `(origin_x, origin_y)` of `hwnd`'s client area in screen space.
fn window_origin_in_root(g: &GuiState, hwnd: usize) -> (i32, i32) {
    let (ox, mut oy) = window_origin_in_screen(g, hwnd);
    let (th_c, mh_c) = toplevel_chrome_heights(g, hwnd);
    oy += th_c + mh_c;
    (ox, oy)
}

/// Checks whether `hwnd` equals `root` or descends from `root`.
fn belongs_to_root(g: &GuiState, root: usize, hwnd: usize) -> bool {
    if hwnd == 0 {
        return false;
    }
    if hwnd == root {
        return true;
    }
    let mut cur = hwnd;
    for _ in 0..32 {
        let Some(w) = g.windows.get(&cur) else { return false };
        if w.parent == 0 {
            return false;
        }
        if w.parent == root {
            return true;
        }
        cur = w.parent;
    }
    false
}

/// Recursively hit-tests visible child windows inside `parent_hwnd` in reverse creation (topmost-first)
/// order, returning `(target_hwnd, local_x, local_y)`.
fn hit_test_descendant(g: &GuiState, parent_hwnd: usize, local_x: i32, local_y: i32) -> (usize, i32, i32) {
    for &child_hwnd in g.window_order.iter().rev() {
        let Some(cw) = g.windows.get(&child_hwnd) else { continue };
        if cw.parent != parent_hwnd || !cw.visible {
            continue;
        }
        if local_x >= cw.x
            && local_y >= cw.y
            && local_x < cw.x + cw.width as i32
            && local_y < cw.y + cw.height as i32
        {
            let cx = local_x - cw.x;
            let cy = local_y - cw.y;
            return hit_test_descendant(g, child_hwnd, cx, cy);
        }
    }
    (parent_hwnd, local_x, local_y)
}

fn mouse_wparam_flags(g: &GuiState) -> usize {
    let mut flags = 0usize;
    if (g.key_states[VK_LBUTTON] & 0x80) != 0 { flags |= MK_LBUTTON; }
    if (g.key_states[VK_RBUTTON] & 0x80) != 0 { flags |= MK_RBUTTON; }
    if (g.key_states[VK_MBUTTON] & 0x80) != 0 { flags |= MK_MBUTTON; }
    if (g.key_states[VK_SHIFT] & 0x80) != 0 { flags |= MK_SHIFT; }
    if (g.key_states[VK_CONTROL] & 0x80) != 0 { flags |= MK_CONTROL; }
    flags
}

#[inline]
fn pack_xy_lparam(x: i32, y: i32) -> isize {
    ((((y as i16) as u16 as u32) << 16) | ((x as i16) as u16 as u32)) as isize
}

fn resolve_pointer_target(g: &GuiState, toplevel_hwnd: usize, x: i32, y: i32) -> (usize, i32, i32) {
    let (th_c, mh_c) = toplevel_chrome_heights(g, toplevel_hwnd);
    let cy = y - th_c - mh_c;
    if g.capture_hwnd != 0 && belongs_to_root(g, toplevel_hwnd, g.capture_hwnd) {
        let (rx, ry) = window_origin_in_root(g, toplevel_hwnd);
        let (ox, oy) = window_origin_in_root(g, g.capture_hwnd);
        return (g.capture_hwnd, x - (ox - rx), cy - (oy - ry));
    }
    hit_test_descendant(g, toplevel_hwnd, x, cy)
}

/// Translates a single Wayland/native window event into Win32 messages (with nested child hit-testing,
/// focus transitions, mouse capture, modifier state, scroll wheel, and `BUTTON` `WM_COMMAND` synthesis).
fn translate_native_event(g: &mut GuiState, hwnd: usize, ev: NativeWindowEvent, out: &mut Vec<Msg>) {
    match ev {
        NativeWindowEvent::Configure { width, height } => {
            let (th_c, mh_c) = toplevel_chrome_heights(g, hwnd);
            if let Some(win) = g.windows.get_mut(&hwnd) {
                if width > 0 && height > 0 && (width != win.width || height != win.height) {
                    win.width = width;
                    win.height = height;
                    if win.parent == 0 {
                        let pal = osmund_theme::active_palette();
                        win.rgba = alloc_filled_rgba(width, height, pal.window_bg_bot);
                    }
                    let ch = (height as i32 - th_c - mh_c).max(1) as usize;
                    let lparam = (ch << 16) | (width as usize & 0xFFFF);
                    out.push(Msg { hwnd, message: WM_SIZE, lparam: lparam as isize, ..Default::default() });
                    out.push(Msg { hwnd, message: WM_PAINT, ..Default::default() });
                }
            }
        }
        NativeWindowEvent::Close => {
            out.push(Msg { hwnd, message: WM_CLOSE, ..Default::default() });
        }
        NativeWindowEvent::PointerMotion { x, y } => {
            g.cursor_pos = (x, y);
            let (target, lx, ly) = resolve_pointer_target(g, hwnd, x, y);
            let wp = mouse_wparam_flags(g);
            out.push(Msg {
                hwnd: target,
                message: WM_MOUSEMOVE,
                wparam: wp,
                lparam: pack_xy_lparam(lx, ly),
                pt: Point { x, y },
                ..Default::default()
            });
        }
        NativeWindowEvent::PointerButton { button, pressed } => {
            let (vk, msg_id) = match (button, pressed) {
                (0x111, true) => (VK_RBUTTON, WM_RBUTTONDOWN),
                (0x111, false) => (VK_RBUTTON, WM_RBUTTONUP),
                (0x112, true) => (VK_MBUTTON, WM_MBUTTONDOWN),
                (0x112, false) => (VK_MBUTTON, WM_MBUTTONUP),
                (_, true) => (VK_LBUTTON, WM_LBUTTONDOWN),
                (_, false) => (VK_LBUTTON, WM_LBUTTONUP),
            };
            if pressed {
                g.key_states[vk] |= 0x80;
            } else {
                g.key_states[vk] &= !0x80;
            }
            let (px, py) = g.cursor_pos;
            let (target, lx, ly) = resolve_pointer_target(g, hwnd, px, py);
            g.active_hwnd = hwnd;
            if msg_id == WM_LBUTTONDOWN && g.focused_hwnd != target {
                let prev = g.focused_hwnd;
                g.focused_hwnd = target;
                if prev != 0 {
                    out.push(Msg { hwnd: prev, message: WM_KILLFOCUS, wparam: target, pt: Point { x: px, y: py }, ..Default::default() });
                }
                out.push(Msg { hwnd: target, message: WM_SETFOCUS, wparam: prev, pt: Point { x: px, y: py }, ..Default::default() });
            }
            let wp = mouse_wparam_flags(g);
            out.push(Msg {
                hwnd: target,
                message: msg_id,
                wparam: wp,
                lparam: pack_xy_lparam(lx, ly),
                pt: Point { x: px, y: py },
                ..Default::default()
            });
            // Synthesize parent WM_COMMAND (BN_CLICKED) when releasing left button over a Win32 BUTTON control.
            if msg_id == WM_LBUTTONUP {
                if let Some(tw) = g.windows.get(&target) {
                    if tw.parent != 0 && tw.class_name.eq_ignore_ascii_case("button") {
                        let cmd_wp = (BN_CLICKED << 16) | (tw.ctrl_id & 0xFFFF);
                        out.push(Msg {
                            hwnd: tw.parent,
                            message: WM_COMMAND,
                            wparam: cmd_wp,
                            lparam: target as isize,
                            pt: Point { x: px, y: py },
                            ..Default::default()
                        });
                    }
                }
            }
        }
        NativeWindowEvent::PointerAxis { axis, value_120 } => {
            let (px, py) = g.cursor_pos;
            let (target, _, _) = resolve_pointer_target(g, hwnd, px, py);
            let wp = (((value_120 as i16) as u16 as usize) << 16) | (mouse_wparam_flags(g) & 0xFFFF);
            out.push(Msg {
                hwnd: target,
                message: if axis == 0 { WM_MOUSEWHEEL } else { WM_MOUSEHWHEEL },
                wparam: wp,
                lparam: pack_xy_lparam(px, py),
                pt: Point { x: px, y: py },
                ..Default::default()
            });
        }
        NativeWindowEvent::KeyModifiers { depressed, latched: _, locked } => {
            g.modifiers = depressed;
            let set_key = |ks: &mut [u8; 256], vk: usize, down: bool| {
                if down { ks[vk] |= 0x80; } else { ks[vk] &= !0x80; }
            };
            set_key(&mut g.key_states, VK_SHIFT, (depressed & 0x01) != 0);
            set_key(&mut g.key_states, VK_CONTROL, (depressed & 0x04) != 0);
            set_key(&mut g.key_states, VK_MENU, (depressed & 0x08) != 0);
            if (locked & 0x02) != 0 {
                g.key_states[VK_CAPITAL] |= 0x01;
            } else {
                g.key_states[VK_CAPITAL] &= !0x01;
            }
        }
        NativeWindowEvent::Key { keycode, pressed } => {
            let shift = (g.key_states[VK_SHIFT] & 0x80) != 0;
            let caps = (g.key_states[VK_CAPITAL] & 0x01) != 0;
            let (vk, ch_opt) = evdev_to_win_vk(keycode, shift, caps);
            if vk < 256 {
                if pressed {
                    g.key_states[vk] |= 0x80;
                    if vk == VK_CAPITAL {
                        g.key_states[vk] ^= 0x01;
                    }
                } else {
                    g.key_states[vk] &= !0x80;
                }
            }
            let target = if g.focused_hwnd != 0 && belongs_to_root(g, hwnd, g.focused_hwnd) {
                g.focused_hwnd
            } else {
                hwnd
            };
            let (px, py) = g.cursor_pos;
            let lp_key = if pressed { 1isize } else { 0xC000_0001u32 as isize };
            out.push(Msg {
                hwnd: target,
                message: if pressed { WM_KEYDOWN } else { WM_KEYUP },
                wparam: vk,
                lparam: lp_key,
                pt: Point { x: px, y: py },
                ..Default::default()
            });
            if pressed {
                if let Some(ch) = ch_opt {
                    // Only synthesize WM_CHAR when Ctrl/Alt are not held (standard Win32 TranslateMessage rule)
                    let ctrl = (g.key_states[VK_CONTROL] & 0x80) != 0;
                    let alt = (g.key_states[VK_MENU] & 0x80) != 0;
                    if !ctrl && !alt {
                        out.push(Msg {
                            hwnd: target,
                            message: WM_CHAR,
                            wparam: ch as usize,
                            lparam: 1,
                            pt: Point { x: px, y: py },
                            ..Default::default()
                        });
                    }
                }
            }
        }
        NativeWindowEvent::Touch { id, x, y, phase } => {
            const WM_POINTERUPDATE: u32 = 0x0245;
            const WM_POINTERDOWN: u32 = 0x0246;
            const WM_POINTERUP: u32 = 0x0247;
            let (px, py) = if matches!(phase, TouchPhase::Up | TouchPhase::Cancel) {
                g.cursor_pos
            } else {
                g.cursor_pos = (x, y);
                (x, y)
            };
            let (target, lx, ly) = hit_test_descendant(g, hwnd, px, py);
            let lp_screen = (((py as u16) as usize) << 16 | ((px as u16) as usize)) as isize;
            let lp_local = (((ly as u16) as usize) << 16 | ((lx as u16) as usize)) as isize;
            let pointer_id = ((id.max(0) as u16).wrapping_add(1)) as usize;
            let ptr_msg = match phase {
                TouchPhase::Down => WM_POINTERDOWN,
                TouchPhase::Move => WM_POINTERUPDATE,
                TouchPhase::Up | TouchPhase::Cancel => WM_POINTERUP,
            };
            out.push(Msg {
                hwnd: target,
                message: ptr_msg,
                wparam: pointer_id,
                lparam: lp_screen,
                pt: Point { x: px, y: py },
                ..Default::default()
            });
            // Synthesize legacy mouse events for primary finger (id == 0) so all Win32 apps work on Mobile touch!
            if id <= 0 {
                match phase {
                    TouchPhase::Down => {
                        g.active_hwnd = hwnd;
                        g.focused_hwnd = target;
                        out.push(Msg {
                            hwnd: target,
                            message: WM_LBUTTONDOWN,
                            wparam: 0x0001, // MK_LBUTTON
                            lparam: lp_local,
                            pt: Point { x: px, y: py },
                            ..Default::default()
                        });
                    }
                    TouchPhase::Move => {
                        out.push(Msg {
                            hwnd: target,
                            message: WM_MOUSEMOVE,
                            wparam: 0x0001,
                            lparam: lp_local,
                            pt: Point { x: px, y: py },
                            ..Default::default()
                        });
                    }
                    TouchPhase::Up | TouchPhase::Cancel => {
                        out.push(Msg {
                            hwnd: target,
                            message: WM_LBUTTONUP,
                            wparam: 0,
                            lparam: lp_local,
                            pt: Point { x: px, y: py },
                            ..Default::default()
                        });
                    }
                }
            }
        }
    }
}

/// Injects a native Wayland/input event directly into the Win32 message queue (for tests & automation).
pub fn inject_native_event(toplevel_hwnd: usize, ev: NativeWindowEvent) {
    let mut g = gui().lock().unwrap();
    let mut msgs = Vec::new();
    translate_native_event(&mut g, toplevel_hwnd, ev, &mut msgs);
    for m in msgs {
        g.msg_queue.push_back(m);
    }
    drop(g);
    signal_gui_wakeup();
}

pub(crate) fn set_focus_hwnd(hwnd: usize) -> usize {
    let prev = {
        let mut g = gui().lock().unwrap();
        let prev = g.focused_hwnd;
        if hwnd == 0 || g.windows.contains_key(&hwnd) {
            g.focused_hwnd = hwnd;
        }
        prev
    };
    if prev != hwnd {
        if prev != 0 {
            SendMessageW(prev, WM_KILLFOCUS, hwnd, 0);
        }
        if hwnd != 0 {
            SendMessageW(hwnd, WM_SETFOCUS, prev, 0);
        }
    }
    prev
}

pub(crate) fn get_focus_hwnd() -> usize {
    gui().lock().unwrap().focused_hwnd
}

pub(crate) fn set_active_hwnd(hwnd: usize) -> usize {
    let mut g = gui().lock().unwrap();
    let prev = g.active_hwnd;
    if hwnd == 0 || g.windows.contains_key(&hwnd) {
        g.active_hwnd = hwnd;
    }
    prev
}

pub(crate) fn get_active_hwnd() -> usize {
    gui().lock().unwrap().active_hwnd
}

pub(crate) fn get_cursor_pos_xy() -> (i32, i32) {
    gui().lock().unwrap().cursor_pos
}

pub(crate) fn get_key_state_vk(vk: i32) -> i16 {
    if !(0..256).contains(&vk) {
        return 0;
    }
    let st = gui().lock().unwrap().key_states[vk as usize];
    let mut res = (st & 0x01) as i16;
    if (st & 0x80) != 0 {
        res |= -32768i16; // high bit (0x8000) = key currently down
    }
    res
}

pub(crate) fn client_to_screen_pt(hwnd: usize, x: i32, y: i32) -> (i32, i32) {
    let g = gui().lock().unwrap();
    let (ox, oy) = window_origin_in_root(&g, hwnd);
    (x + ox, y + oy)
}

pub(crate) fn screen_to_client_pt(hwnd: usize, x: i32, y: i32) -> (i32, i32) {
    let g = gui().lock().unwrap();
    let (ox, oy) = window_origin_in_root(&g, hwnd);
    (x - ox, y - oy)
}

pub(crate) fn find_child_by_ctrl_id(parent: usize, ctrl_id: usize) -> Option<usize> {
    let g = gui().lock().unwrap();
    g.windows
        .values()
        .find(|w| w.parent == parent && w.ctrl_id == ctrl_id)
        .map(|w| w.hwnd)
}

pub(crate) fn set_window_subclass_entry(hwnd: usize, proc: usize, uid: usize, ref_data: usize) -> bool {
    if hwnd == 0 || proc == 0 {
        return false;
    }
    let mut g = gui().lock().unwrap();
    let stack = g.subclasses.entry(hwnd).or_default();
    if let Some(existing) = stack.iter_mut().find(|e| e.proc == proc && e.uid == uid) {
        existing.ref_data = ref_data;
    } else {
        stack.push(SubclassEntry { proc, uid, ref_data });
    }
    true
}

pub(crate) fn get_window_subclass_entry(hwnd: usize, proc: usize, uid: usize) -> Option<usize> {
    let g = gui().lock().unwrap();
    g.subclasses
        .get(&hwnd)?
        .iter()
        .find(|e| e.proc == proc && e.uid == uid)
        .map(|e| e.ref_data)
}

pub(crate) fn remove_window_subclass_entry(hwnd: usize, proc: usize, uid: usize) -> bool {
    let mut g = gui().lock().unwrap();
    let Some(stack) = g.subclasses.get_mut(&hwnd) else { return false };
    let before = stack.len();
    stack.retain(|e| !(e.proc == proc && e.uid == uid));
    stack.len() < before
}

pub(crate) fn dispatch_subclass_next(hwnd: usize, msg: u32, wp: usize, lp: isize) -> isize {
    let next_entry = SUBCLASS_DEPTH.with(|cell| {
        let idx = cell.get();
        let g = gui().lock().unwrap();
        let stack = g.subclasses.get(&hwnd)?;
        if idx < stack.len() {
            Some(stack[stack.len() - 1 - idx])
        } else {
            None
        }
    });
    if let Some(entry) = next_entry {
        SUBCLASS_DEPTH.with(|cell| cell.set(cell.get() + 1));
        type SubclassProcFn = extern "win64" fn(usize, u32, usize, isize, usize, usize) -> isize;
        let f: SubclassProcFn = unsafe { std::mem::transmute(entry.proc) };
        let res = f(hwnd, msg, wp, lp, entry.uid, entry.ref_data);
        SUBCLASS_DEPTH.with(|cell| cell.set(cell.get().saturating_sub(1)));
        res
    } else {
        send_to_base_wndproc(hwnd, msg, wp, lp)
    }
}

thread_local! {
    static SUBCLASS_DEPTH: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn send_to_base_wndproc(hwnd: usize, message: u32, wparam: usize, lparam: isize) -> isize {
    let wp = {
        let g = gui().lock().unwrap();
        g.windows.get(&hwnd).map(|w| w.wnd_proc).unwrap_or(0)
    };
    if wp != 0 {
        let f: WndProcFn = unsafe { std::mem::transmute(wp) };
        f(hwnd, message, wparam, lparam)
    } else {
        DefWindowProcW(hwnd, message, wparam, lparam)
    }
}

pub(crate) fn menu_create(id: usize) {
    gui().lock().unwrap().menus.insert(id, MenuRecord::default());
}
pub(crate) fn menu_destroy(id: usize) {
    gui().lock().unwrap().menus.remove(&id);
}
pub(crate) fn menu_append(hmenu: usize, flags: u32, id: usize, text: String) {
    let mut g = gui().lock().unwrap();
    let submenu = if (flags & 0x0010) != 0 { id } else { 0 }; // MF_POPUP = 0x10
    g.menus.entry(hmenu).or_default().items.push(MenuItemRecord { id, flags, text, submenu });
}
pub(crate) fn menu_count(hmenu: usize) -> i32 {
    gui().lock().unwrap().menus.get(&hmenu).map(|m| m.items.len() as i32).unwrap_or(0)
}
pub(crate) fn menu_get_sub(hmenu: usize, pos: i32) -> usize {
    if pos < 0 { return 0; }
    gui().lock().unwrap().menus.get(&hmenu)
        .and_then(|m| m.items.get(pos as usize))
        .map(|it| it.submenu)
        .unwrap_or(0)
}
pub(crate) fn menu_remove(hmenu: usize, pos: u32, flags: u32) -> bool {
    let mut g = gui().lock().unwrap();
    let Some(m) = g.menus.get_mut(&hmenu) else { return false };
    if (flags & 0x0400) != 0 {
        // MF_BYPOSITION
        if (pos as usize) < m.items.len() {
            m.items.remove(pos as usize);
            return true;
        }
    } else {
        let before = m.items.len();
        m.items.retain(|it| it.id != pos as usize);
        return m.items.len() < before;
    }
    false
}
pub(crate) fn menu_get_item(hmenu: usize, item: u32, by_pos: bool) -> Option<MenuItemRecord> {
    let g = gui().lock().unwrap();
    let m = g.menus.get(&hmenu)?;
    if by_pos {
        m.items.get(item as usize).cloned()
    } else {
        m.items.iter().find(|it| it.id == item as usize).cloned()
    }
}
pub(crate) fn window_set_menu(hwnd: usize, hmenu: usize) {
    let mut g = gui().lock().unwrap();
    if hmenu == 0 {
        g.window_menus.remove(&hwnd);
    } else {
        g.window_menus.insert(hwnd, hmenu);
    }
}
pub(crate) fn window_get_menu(hwnd: usize) -> usize {
    gui().lock().unwrap().window_menus.get(&hwnd).copied().unwrap_or(0)
}

pub extern "win64" fn SetCapture(hwnd: usize) -> usize {
    let mut g = gui().lock().unwrap();
    let prev = g.capture_hwnd;
    if hwnd == 0 || g.windows.contains_key(&hwnd) {
        g.capture_hwnd = hwnd;
    }
    prev
}
pub extern "win64" fn ReleaseCapture() -> i32 {
    gui().lock().unwrap().capture_hwnd = 0;
    1
}
pub extern "win64" fn GetCapture() -> usize {
    gui().lock().unwrap().capture_hwnd
}
pub extern "win64" fn GetAsyncKeyState(vk: i32) -> i16 {
    get_key_state_vk(vk)
}
pub extern "win64" fn ChildWindowFromPoint(parent: usize, pt_packed: u64) -> usize {
    let x = (pt_packed & 0xFFFF_FFFF) as i32;
    let y = (pt_packed >> 32) as i32;
    let g = gui().lock().unwrap();
    hit_test_descendant(&g, parent, x, y).0
}
pub extern "win64" fn WindowFromPoint(pt_packed: u64) -> usize {
    let x = (pt_packed & 0xFFFF_FFFF) as i32;
    let y = (pt_packed >> 32) as i32;
    let g = gui().lock().unwrap();
    let root = g.active_hwnd;
    if root == 0 { return 0; }
    hit_test_descendant(&g, root, x, y).0
}

#[cfg(unix)]
#[repr(C)]
struct PollFd {
    fd: std::ffi::c_int,
    events: i16,
    revents: i16,
}

#[cfg(unix)]
const POLLIN: i16 = 0x0001;

#[cfg(unix)]
extern "C" {
    fn eventfd(initval: u32, flags: std::ffi::c_int) -> std::ffi::c_int;
    fn poll(fds: *mut PollFd, nfds: u64, timeout: std::ffi::c_int) -> std::ffi::c_int;
    fn write(fd: std::ffi::c_int, buf: *const c_void, count: usize) -> isize;
    fn read(fd: std::ffi::c_int, buf: *mut c_void, count: usize) -> isize;
}

#[cfg(unix)]
static GUI_WAKEUP_FD: OnceLock<std::ffi::c_int> = OnceLock::new();

#[cfg(unix)]
fn gui_wakeup_fd() -> std::ffi::c_int {
    *GUI_WAKEUP_FD.get_or_init(|| unsafe {
        // EFD_NONBLOCK (0x800) | EFD_CLOEXEC (0x80000)
        eventfd(0, 0x80800)
    })
}

fn signal_gui_wakeup() {
    #[cfg(unix)]
    {
        let fd = gui_wakeup_fd();
        if fd >= 0 {
            let one: u64 = 1;
            unsafe { let _ = write(fd, (&one as *const u64) as *const c_void, 8); }
        }
    }
}

#[cfg(unix)]
fn drain_gui_wakeup() {
    let fd = gui_wakeup_fd();
    if fd >= 0 {
        let mut val: u64 = 0;
        unsafe { let _ = read(fd, (&mut val as *mut u64) as *mut c_void, 8); }
    }
}

fn pump_all_wayland_into_win32_queue() {
    let mut g = gui().lock().unwrap();
    let mut drained: Vec<(usize, NativeWindowEvent)> = Vec::new();
    for (&hwnd, win) in g.windows.iter_mut() {
        if let Some(wl) = win.wayland.as_mut() {
            wl.pump_events();
            while let Some(ev) = wl.events.pop_front() {
                drained.push((hwnd, ev));
            }
        }
    }
    let mut new_msgs = Vec::new();
    for (hwnd, ev) in drained {
        translate_native_event(&mut g, hwnd, ev, &mut new_msgs);
    }
    for m in new_msgs {
        g.msg_queue.push_back(m);
    }
}

pub(crate) fn timer_set(hwnd: usize, id: usize, ms: u32, timer_proc: usize) -> usize {
    let tid = id.max(1);
    let interval = ms.max(1);
    let next_fire = std::time::Instant::now() + std::time::Duration::from_millis(interval as u64);
    gui().lock().unwrap().timers.insert((hwnd, tid), TimerRecord {
        interval_ms: interval,
        next_fire,
        timer_proc,
    });
    signal_gui_wakeup();
    tid
}

pub(crate) fn timer_kill(hwnd: usize, id: usize) -> bool {
    gui().lock().unwrap().timers.remove(&(hwnd, id)).is_some()
}

pub(crate) fn accel_create(handle: usize, entries: Vec<AccelEntry>) {
    gui().lock().unwrap().accelerators.insert(handle, entries);
}

pub(crate) fn accel_destroy(handle: usize) -> bool {
    gui().lock().unwrap().accelerators.remove(&handle).is_some()
}

pub(crate) fn accel_translate(hwnd: usize, hacc: usize, msg: &Msg) -> bool {
    if msg.message != WM_KEYDOWN && msg.message != 0x0104 /* WM_SYSKEYDOWN */ {
        return false;
    }
    let matched_cmd = {
        let g = gui().lock().unwrap();
        let Some(table) = g.accelerators.get(&hacc) else { return false };
        let ctrl_down = (g.key_states[VK_CONTROL] & 0x80) != 0;
        let shift_down = (g.key_states[VK_SHIFT] & 0x80) != 0;
        let alt_down = (g.key_states[VK_MENU] & 0x80) != 0;
        let vk = msg.wparam as u16;
        table.iter().find_map(|e| {
            let need_ctrl = (e.f_virt & 0x08) != 0;
            let need_shift = (e.f_virt & 0x04) != 0;
            let need_alt = (e.f_virt & 0x10) != 0;
            if e.key == vk && need_ctrl == ctrl_down && need_shift == shift_down && need_alt == alt_down {
                Some(e.cmd as usize)
            } else {
                None
            }
        })
    };
    if let Some(cmd) = matched_cmd {
        // High word = 1 indicates accelerator source in Win32 WM_COMMAND
        let _ = SendMessageW(hwnd, WM_COMMAND, (1usize << 16) | cmd, 0);
        true
    } else {
        false
    }
}

fn fire_due_timers(g: &mut GuiState) -> Vec<(usize, usize, usize)> {
    let now = std::time::Instant::now();
    let mut callbacks = Vec::new();
    let mut msgs = Vec::new();
    for (&(hwnd, tid), rec) in g.timers.iter_mut() {
        if now >= rec.next_fire {
            rec.next_fire = now + std::time::Duration::from_millis(rec.interval_ms as u64);
            if rec.timer_proc != 0 {
                callbacks.push((hwnd, tid, rec.timer_proc));
            } else {
                msgs.push(Msg { hwnd, message: WM_TIMER, wparam: tid, ..Default::default() });
            }
        }
    }
    for m in msgs {
        g.msg_queue.push_back(m);
    }
    callbacks
}

pub extern "win64" fn PeekMessageW(msg: *mut Msg, _hwnd: usize, _min: u32, _max: u32, remove: u32) -> i32 {
    pump_all_wayland_into_win32_queue();
    let timer_cbs = {
        let mut g = gui().lock().unwrap();
        fire_due_timers(&mut g)
    };
    for (thwnd, tid, proc_addr) in timer_cbs {
        type TimerProcFn = extern "win64" fn(usize, u32, usize, u32);
        let f: TimerProcFn = unsafe { std::mem::transmute(proc_addr) };
        f(thwnd, WM_TIMER, tid, 0);
    }
    let mut g = gui().lock().unwrap();
    if let Some(m) = if (remove & 1) != 0 { g.msg_queue.pop_front() } else { g.msg_queue.front().copied() } {
        if !msg.is_null() { unsafe { *msg = m }; }
        return 1;
    }
    if g.quit_posted {
        if (remove & 1) != 0 { g.quit_posted = false; }
        if !msg.is_null() {
            unsafe {
                *msg = Msg { message: WM_QUIT, wparam: g.quit_code, ..Default::default() };
            }
        }
        return 1;
    }
    0
}

/// Zero-idle-CPU event-driven Win32 message loop backed directly by Linux `poll(2)` on
/// Wayland compositor sockets + an `eventfd` wakeup descriptor (0.0% idle CPU, sub-ms input wakeup).
pub extern "win64" fn GetMessageW(msg: *mut Msg, hwnd: usize, min: u32, max: u32) -> i32 {
    #[cfg(unix)]
    let mut pfds: Vec<PollFd> = Vec::with_capacity(8);
    loop {
        if PeekMessageW(msg, hwnd, min, max, 1) != 0 {
            let m = unsafe { *msg };
            return if m.message == WM_QUIT { 0 } else { 1 };
        }
        let mut timeout_ms: i32 = 500;
        #[cfg(unix)]
        {
            pfds.clear();
            let wfd = gui_wakeup_fd();
            if wfd >= 0 {
                pfds.push(PollFd { fd: wfd, events: POLLIN, revents: 0 });
            }
            let g = gui().lock().unwrap();
            for win in g.windows.values() {
                if let Some(ref wl) = win.wayland {
                    let fd = wl.raw_fd();
                    if fd >= 0 {
                        pfds.push(PollFd { fd, events: POLLIN, revents: 0 });
                    }
                }
            }
            let now = std::time::Instant::now();
            for rec in g.timers.values() {
                let rem = rec.next_fire.saturating_duration_since(now).as_millis() as i32;
                timeout_ms = timeout_ms.min(rem.max(1));
            }
        }
        #[cfg(not(unix))]
        {
            let g = gui().lock().unwrap();
            let now = std::time::Instant::now();
            for rec in g.timers.values() {
                let rem = rec.next_fire.saturating_duration_since(now).as_millis() as i32;
                timeout_ms = timeout_ms.min(rem.max(1));
            }
        }
        obuntu_win_runtime::peb_teb::set_kusd_idle(true);
        #[cfg(unix)]
        {
            if pfds.is_empty() {
                std::thread::sleep(std::time::Duration::from_millis(timeout_ms.min(50) as u64));
            } else {
                unsafe { poll(pfds.as_mut_ptr(), pfds.len() as u64, timeout_ms) };
                drain_gui_wakeup();
            }
        }
        #[cfg(not(unix))]
        {
            std::thread::sleep(std::time::Duration::from_millis(timeout_ms.min(16) as u64));
        }
        obuntu_win_runtime::peb_teb::set_kusd_idle(false);
    }
}

pub extern "win64" fn TranslateMessage(_msg: *const Msg) -> i32 { 1 }

pub extern "win64" fn DispatchMessageW(msg: *const Msg) -> isize {
    if msg.is_null() { return 0; }
    let m = unsafe { *msg };
    SendMessageW(m.hwnd, m.message, m.wparam, m.lparam)
}

pub extern "win64" fn SendMessageW(hwnd: usize, message: u32, wparam: usize, lparam: isize) -> isize {
    let has_subclass = {
        let g = gui().lock().unwrap();
        g.subclasses.get(&hwnd).map(|s| !s.is_empty()).unwrap_or(false)
    };
    if has_subclass {
        let saved = SUBCLASS_DEPTH.with(|c| c.replace(0));
        let res = dispatch_subclass_next(hwnd, message, wparam, lparam);
        SUBCLASS_DEPTH.with(|c| c.set(saved));
        res
    } else {
        send_to_base_wndproc(hwnd, message, wparam, lparam)
    }
}

pub extern "win64" fn SendMessageA(hwnd: usize, message: u32, wparam: usize, lparam: isize) -> isize {
    match message {
        // ANSI string input messages -> convert to UTF-16 cleanly before forwarding to SendMessageW
        0x000C | 0x00C2 | 0x0143 | 0x014A | 0x0180 | 0x0181 => {
            if lparam == 0 {
                return SendMessageW(hwnd, message, wparam, 0);
            }
            let s = unsafe { read_cstr(lparam as *const u8) };
            let wide: Vec<u16> = s.encode_utf16().chain(std::iter::once(0)).collect();
            SendMessageW(hwnd, message, wparam, wide.as_ptr() as isize)
        }
        // WM_GETTEXT (ANSI)
        0x000D => {
            if lparam == 0 || wparam == 0 { return 0; }
            let g = gui().lock().unwrap();
            let s = g.windows.get(&hwnd).map(|w| w.title.clone()).unwrap_or_default();
            unsafe { obuntu_win_runtime::vfs::write_cstr(lparam as *mut u8, wparam, &s) as isize }
        }
        // LB_GETTEXT (0x0189) / CB_GETLBTEXT (0x0148) (ANSI)
        0x0189 | 0x0148 => {
            let g = gui().lock().unwrap();
            let Some(item) = g.controls.get(&hwnd).and_then(|c| c.items.get(wparam)).cloned() else {
                return -1;
            };
            if lparam != 0 {
                unsafe { obuntu_win_runtime::vfs::write_cstr(lparam as *mut u8, item.len() + 1, &item) as isize }
            } else {
                item.len() as isize
            }
        }
        _ => SendMessageW(hwnd, message, wparam, lparam),
    }
}

pub extern "win64" fn PostMessageW(hwnd: usize, message: u32, wparam: usize, lparam: isize) -> i32 {
    gui().lock().unwrap().msg_queue.push_back(Msg {
        hwnd,
        message,
        wparam,
        lparam,
        ..Default::default()
    });
    signal_gui_wakeup();
    1
}

pub extern "win64" fn PostQuitMessage(code: i32) {
    let mut g = gui().lock().unwrap();
    g.quit_posted = true;
    g.quit_code = code as usize;
    drop(g);
    signal_gui_wakeup();
}

pub extern "win64" fn DefWindowProcW(hwnd: usize, message: u32, wparam: usize, lparam: isize) -> isize {
    match message {
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_NCCREATE | 0x0086 | WM_ERASEBKGND => 1,
        // WM_SETTEXT (0x000C)
        0x000C => {
            SetWindowTextW(hwnd, lparam as *const u16) as isize
        }
        // WM_GETTEXT (0x000D)
        0x000D => {
            GetWindowTextW(hwnd, lparam as *mut u16, wparam as i32) as isize
        }
        // WM_GETTEXTLENGTH (0x000E)
        0x000E => {
            let g = gui().lock().unwrap();
            g.windows.get(&hwnd).map(|w| w.title.encode_utf16().count() as isize).unwrap_or(0)
        }
        // Built-in EDIT control text editing on WM_CHAR
        WM_CHAR => {
            let mut g = gui().lock().unwrap();
            let is_edit = g
                .windows
                .get(&hwnd)
                .map(|w| w.class_name.eq_ignore_ascii_case("edit"))
                .unwrap_or(false);
            if is_edit {
                if let Some(ch) = char::from_u32(wparam as u32) {
                    if let Some(win) = g.windows.get_mut(&hwnd) {
                        if ch == '\x08' {
                            win.title.pop();
                        } else if ch == '\r' {
                            win.title.push('\n');
                        } else if !ch.is_control() {
                            win.title.push(ch);
                        }
                        win.needs_paint = true;
                    }
                }
            }
            0
        }
        // EDIT EM_GETSEL (0x00B0) / EM_SETSEL (0x00B1) / EM_GETLINECOUNT (0x00BA) / EM_REPLACESEL (0x00C2)
        0x00B0 => {
            let g = gui().lock().unwrap();
            let c = g.controls.get(&hwnd);
            let s = c.map(|x| x.sel_start).unwrap_or(0);
            let e = c.map(|x| x.sel_end).unwrap_or(0);
            if wparam != 0 { unsafe { *(wparam as *mut u32) = s as u32 }; }
            if lparam != 0 { unsafe { *(lparam as *mut u32) = e as u32 }; }
            (((e & 0xFFFF) << 16) | (s & 0xFFFF)) as isize
        }
        0x00B1 => {
            let mut g = gui().lock().unwrap();
            let len = g.windows.get(&hwnd).map(|w| w.title.chars().count()).unwrap_or(0);
            let start = if (wparam as isize) < 0 { len } else { wparam.min(len) };
            let end = if lparam < 0 { len } else { (lparam as usize).min(len) };
            let ctrl = g.controls.entry(hwnd).or_default();
            ctrl.sel_start = start;
            ctrl.sel_end = end;
            0
        }
        0x00BA => {
            let g = gui().lock().unwrap();
            g.windows.get(&hwnd).map(|w| (w.title.matches('\n').count() + 1) as isize).unwrap_or(1)
        }
        0x00C2 => {
            if lparam != 0 {
                let rep = unsafe { read_utf16z(lparam as *const u16) };
                let mut g = gui().lock().unwrap();
                let (s, e) = g.controls.get(&hwnd).map(|c| (c.sel_start, c.sel_end)).unwrap_or((0, 0));
                if let Some(win) = g.windows.get_mut(&hwnd) {
                    let chars: Vec<char> = win.title.chars().collect();
                    let lo = s.min(e).min(chars.len());
                    let hi = s.max(e).min(chars.len());
                    let mut next = String::new();
                    for &c in &chars[..lo] { next.push(c); }
                    next.push_str(&rep);
                    for &c in &chars[hi..] { next.push(c); }
                    win.title = next;
                }
            }
            0
        }
        // BUTTON: BM_GETCHECK (0x00F0), BM_SETCHECK (0x00F1), BM_CLICK (0x00F5)
        0x00F0 => gui().lock().unwrap().controls.get(&hwnd).map(|c| c.checked as isize).unwrap_or(0),
        0x00F1 => {
            gui().lock().unwrap().controls.entry(hwnd).or_default().checked = wparam as u32;
            0
        }
        0x00F5 => {
            let (parent, ctrl_id) = {
                let g = gui().lock().unwrap();
                g.windows.get(&hwnd).map(|w| (w.parent, w.ctrl_id)).unwrap_or((0, 0))
            };
            if parent != 0 {
                SendMessageW(parent, WM_COMMAND, (BN_CLICKED << 16) | (ctrl_id & 0xFFFF), hwnd as isize);
            }
            0
        }
        // LISTBOX (LB_ADDSTRING=0x0180, LB_INSERTSTRING=0x0181, LB_DELETESTRING=0x0182, LB_RESETCONTENT=0x0184,
        //          LB_SETCURSEL=0x0186, LB_GETCURSEL=0x0188, LB_GETTEXT=0x0189, LB_GETTEXTLEN=0x018A, LB_GETCOUNT=0x018B)
        // COMBOBOX (CB_ADDSTRING=0x0143, CB_GETCOUNT=0x0146, CB_GETCURSEL=0x0147, CB_GETLBTEXT=0x0148,
        //           CB_GETLBTEXTLEN=0x0149, CB_RESETCONTENT=0x014B, CB_SETCURSEL=0x014E)
        0x0180 | 0x0143 => {
            let s = if lparam != 0 { unsafe { read_utf16z(lparam as *const u16) } } else { String::new() };
            let mut g = gui().lock().unwrap();
            let c = g.controls.entry(hwnd).or_default();
            let idx = c.items.len() as isize;
            c.items.push(s);
            idx
        }
        0x0181 => {
            let s = if lparam != 0 { unsafe { read_utf16z(lparam as *const u16) } } else { String::new() };
            let mut g = gui().lock().unwrap();
            let c = g.controls.entry(hwnd).or_default();
            let idx = if (wparam as isize) < 0 || wparam >= c.items.len() {
                c.items.push(s);
                c.items.len() - 1
            } else {
                c.items.insert(wparam, s);
                wparam
            };
            idx as isize
        }
        0x0182 => {
            let mut g = gui().lock().unwrap();
            let c = g.controls.entry(hwnd).or_default();
            if wparam < c.items.len() {
                c.items.remove(wparam);
                c.items.len() as isize
            } else {
                -1
            }
        }
        0x0184 | 0x014B => {
            let mut g = gui().lock().unwrap();
            let c = g.controls.entry(hwnd).or_default();
            c.items.clear();
            c.cur_sel = -1;
            0
        }
        0x0186 | 0x014E => {
            let mut g = gui().lock().unwrap();
            let c = g.controls.entry(hwnd).or_default();
            let sel = wparam as isize;
            if sel < 0 || (sel as usize) >= c.items.len() {
                c.cur_sel = -1;
                -1
            } else {
                c.cur_sel = sel;
                sel
            }
        }
        0x0188 | 0x0147 => gui().lock().unwrap().controls.get(&hwnd).map(|c| c.cur_sel).unwrap_or(-1),
        0x0189 | 0x0148 => {
            let g = gui().lock().unwrap();
            if let Some(item) = g.controls.get(&hwnd).and_then(|c| c.items.get(wparam)) {
                if lparam != 0 {
                    unsafe { write_utf16z(lparam as *mut u16, item.encode_utf16().count() + 1, item) as isize }
                } else {
                    item.encode_utf16().count() as isize
                }
            } else {
                -1
            }
        }
        0x018A | 0x0149 => {
            let g = gui().lock().unwrap();
            g.controls
                .get(&hwnd)
                .and_then(|c| c.items.get(wparam))
                .map(|s| s.encode_utf16().count() as isize)
                .unwrap_or(-1)
        }
        0x018B | 0x0146 => gui().lock().unwrap().controls.get(&hwnd).map(|c| c.items.len() as isize).unwrap_or(0),
        // SysTreeView32: TVM_INSERTITEMW (0x1132) / TVM_INSERTITEMA (0x1100), TVM_GETCOUNT (0x1105),
        // TVM_GETNEXTITEM (0x110A), TVM_SELECTITEM (0x110B)
        0x1132 | 0x1100 => {
            let mut g = gui().lock().unwrap();
            let hitem = g.next_tree_item;
            g.next_tree_item += 4;
            let text = if is_valid_win_ptr(lparam as usize) {
                // TVINSERTSTRUCT: hParent@0, hInsertAfter@8, TVITEM.mask@16, hItem@24, state@32, stateMask@36, pszText@40
                let psz = unsafe { *((lparam as usize + 40) as *const usize) };
                if is_valid_win_ptr(psz) {
                    if message == 0x1132 { unsafe { read_utf16z(psz as *const u16) } } else { unsafe { read_cstr(psz as *const u8) } }
                } else {
                    String::new()
                }
            } else {
                String::new()
            };
            let c = g.controls.entry(hwnd).or_default();
            c.tree_items.push((hitem, text));
            hitem as isize
        }
        0x1105 => gui().lock().unwrap().controls.get(&hwnd).map(|c| c.tree_items.len() as isize).unwrap_or(0),
        0x110A => {
            let g = gui().lock().unwrap();
            let Some(c) = g.controls.get(&hwnd) else { return 0 };
            match wparam {
                0 => c.tree_items.first().map(|t| t.0 as isize).unwrap_or(0), // TVGN_ROOT
                9 => c.tree_selected as isize, // TVGN_CARET
                _ => 0,
            }
        }
        0x110B => {
            gui().lock().unwrap().controls.entry(hwnd).or_default().tree_selected = lparam as usize;
            1
        }
        // StatusBar: SB_SETTEXTA (0x0401) / SB_SETTEXTW (0x040B)
        0x040B | 0x0401 => {
            if is_valid_win_ptr(lparam as usize) {
                let s = if message == 0x040B {
                    unsafe { read_utf16z(lparam as *const u16) }
                } else {
                    unsafe { read_cstr(lparam as *const u8) }
                };
                if let Some(w) = gui().lock().unwrap().windows.get_mut(&hwnd) {
                    if !s.is_empty() {
                        w.title = s;
                    }
                }
            }
            1
        }
        // ToolbarWindow32: TB_ADDBUTTONSA (0x0414), TB_ADDBUTTONSW (0x0444), TB_INSERTBUTTONA (0x0415), TB_INSERTBUTTONW (0x0443)
        0x0414 | 0x0444 | 0x0415 | 0x0443 => {
            if is_valid_win_ptr(lparam as usize) {
                let is_insert = message == 0x0415 || message == 0x0443;
                let count = if is_insert { 1usize } else { wparam.min(128) };
                let mut g = gui().lock().unwrap();
                let c = g.controls.entry(hwnd).or_default();
                let def_w = osmund_theme::spx(c.tb_btn_w.max(24));
                // TBBUTTON (Win64, 32 bytes): iBitmap@0 (i32), idCommand@4 (i32), fsState@8 (u8), fsStyle@9 (u8)
                for i in 0..count {
                    let base = lparam as usize + i * 32;
                    let i_bitmap = unsafe { *(base as *const i32) };
                    let id_cmd = unsafe { *((base + 4) as *const i32) };
                    let fs_style = unsafe { *((base + 9) as *const u8) };
                    let is_sep = (fs_style & 0x01) != 0; // BTNS_SEP
                    let bw = if is_sep { i_bitmap.clamp(6, 320) } else { def_w };
                    if is_insert {
                        let idx = wparam.min(c.tb_buttons.len());
                        c.tb_buttons.insert(idx, (id_cmd, bw, is_sep));
                    } else {
                        c.tb_buttons.push((id_cmd, bw, is_sep));
                    }
                }
            }
            1
        }
        // TB_BUTTONCOUNT (0x0418)
        0x0418 => gui().lock().unwrap().controls.get(&hwnd).map(|c| c.tb_buttons.len() as isize).unwrap_or(0),
        // RB_GETBARHEIGHT (0x041B)
        0x041B => osmund_theme::spx(34) as isize,
        // TB_GETITEMRECT (0x041D) — lookup by button index
        0x041D => {
            if !is_valid_win_ptr(lparam as usize) { return 0; }
            let g = gui().lock().unwrap();
            let Some(c) = g.controls.get(&hwnd) else { return 0 };
            if wparam >= c.tb_buttons.len() { return 0; }
            let mut x = 2i32;
            for &(_, bw, _) in &c.tb_buttons[..wparam] {
                x += bw;
            }
            let (_, bw, _) = c.tb_buttons[wparam];
            let bh = osmund_theme::spx(c.tb_btn_h.max(24));
            unsafe {
                *(lparam as *mut Rect) = Rect { left: x, top: 2, right: x + bw, bottom: 2 + bh };
            }
            1
        }
        // TB_GETRECT (0x0433) — lookup by idCommand! (Used by SumatraPDF Toolbar.cpp for Page:/Find: placement)
        0x0433 => {
            if !is_valid_win_ptr(lparam as usize) { return 0; }
            let g = gui().lock().unwrap();
            let Some(c) = g.controls.get(&hwnd) else { return 0 };
            let target_id = wparam as i32;
            let mut x = 2i32;
            for &(id_cmd, bw, _) in &c.tb_buttons {
                if id_cmd == target_id {
                    let bh = osmund_theme::spx(c.tb_btn_h.max(24));
                    unsafe {
                        *(lparam as *mut Rect) = Rect { left: x, top: 2, right: x + bw, bottom: 2 + bh };
                    }
                    return 1;
                }
                x += bw;
            }
            0
        }
        // TB_SETBUTTONSIZE (0x041F)
        0x041F => {
            let bw = (lparam & 0xFFFF) as i32;
            let bh = ((lparam >> 16) & 0xFFFF) as i32;
            let mut g = gui().lock().unwrap();
            let c = g.controls.entry(hwnd).or_default();
            if bw > 0 { c.tb_btn_w = bw.clamp(16, 120); }
            if bh > 0 { c.tb_btn_h = bh.clamp(16, 80); }
            1
        }
        // TB_GETBUTTONSIZE (0x043A)
        0x043A => {
            let g = gui().lock().unwrap();
            let (bw, bh) = g.controls.get(&hwnd).map(|c| (c.tb_btn_w, c.tb_btn_h)).unwrap_or((28, 26));
            (((bh as usize) << 16) | (bw as usize & 0xFFFF)) as isize
        }
        // SysListView32: LVM_INSERTCOLUMNW (0x1061) / LVM_INSERTCOLUMNA (0x101B)
        0x1061 | 0x101B => {
            if !is_valid_win_ptr(lparam as usize) { return -1; }
            // LVCOLUMN (Win64): mask@0, fmt@4, cx@8, pad@12, pszText@16
            let cx = unsafe { *((lparam as usize + 8) as *const i32) };
            let psz = unsafe { *((lparam as usize + 16) as *const usize) };
            let name = if is_valid_win_ptr(psz) {
                if message == 0x1061 { unsafe { read_utf16z(psz as *const u16) } } else { unsafe { read_cstr(psz as *const u8) } }
            } else {
                String::new()
            };
            let mut g = gui().lock().unwrap();
            let c = g.controls.entry(hwnd).or_default();
            let idx = wparam.min(c.lv_columns.len());
            c.lv_columns.insert(idx, (name, cx.max(60)));
            idx as isize
        }
        // SysListView32: LVM_INSERTITEMW (0x104D) / LVM_INSERTITEMA (0x1007)
        0x104D | 0x1007 => {
            if !is_valid_win_ptr(lparam as usize) { return -1; }
            // LVITEM (Win64): mask@0, iItem@4, iSubItem@8, state@12, stateMask@16, pad@20, pszText@24, cchTextMax@32, iImage@36, lParam@40
            let i_item = unsafe { *((lparam as usize + 4) as *const i32) };
            let psz = unsafe { *((lparam as usize + 24) as *const usize) };
            let item_lparam = unsafe { *((lparam as usize + 40) as *const isize) };
            let is_callback = psz == usize::MAX;
            let txt = if is_valid_win_ptr(psz) {
                if message == 0x104D { unsafe { read_utf16z(psz as *const u16) } } else { unsafe { read_cstr(psz as *const u8) } }
            } else {
                String::new()
            };
            let (idx, parent, ctrl_id, col_count) = {
                let mut g = gui().lock().unwrap();
                let (parent, ctrl_id) = g.windows.get(&hwnd).map(|w| (w.parent, w.ctrl_id)).unwrap_or((0, 0));
                let c = g.controls.entry(hwnd).or_default();
                if is_callback {
                    c.lv_callback = true;
                }
                let idx = if i_item < 0 || (i_item as usize) >= c.lv_rows.len() {
                    c.lv_rows.push(vec![txt]);
                    c.lv_lparams.push(item_lparam);
                    c.lv_rows.len() - 1
                } else {
                    c.lv_rows.insert(i_item as usize, vec![txt]);
                    c.lv_lparams.insert(i_item as usize, item_lparam);
                    i_item as usize
                };
                (idx, parent, ctrl_id, c.lv_columns.len().max(1).min(8))
            };
            // Resolve LPSTR_TEXTCALLBACK items via WM_NOTIFY(LVN_GETDISPINFOW = -177)
            if is_callback && parent != 0 && idx < 128 {
                let mut row_vals = Vec::with_capacity(col_count);
                for sub in 0..col_count {
                    let mut text_buf = [0u16; 260];
                    let mut nmlv = [0u8; 128];
                    unsafe {
                        let p = nmlv.as_mut_ptr();
                        *(p as *mut usize) = hwnd;
                        *(p.add(8) as *mut usize) = ctrl_id;
                        *(p.add(16) as *mut u32) = (-177i32) as u32;
                        *(p.add(24) as *mut u32) = 0x0001;
                        *(p.add(28) as *mut i32) = idx as i32;
                        *(p.add(32) as *mut i32) = sub as i32;
                        *(p.add(48) as *mut usize) = text_buf.as_mut_ptr() as usize;
                        *(p.add(56) as *mut i32) = 260;
                        *(p.add(64) as *mut isize) = item_lparam;
                    }
                    let _ = SendMessageW(parent, 0x004E /* WM_NOTIFY */, ctrl_id, nmlv.as_mut_ptr() as isize);
                    let out_ptr = unsafe { *(nmlv.as_ptr().add(48) as *const usize) };
                    let s = if is_valid_win_ptr(out_ptr) {
                        unsafe { read_utf16z(out_ptr as *const u16) }
                    } else {
                        String::new()
                    };
                    row_vals.push(s);
                }
                let mut g = gui().lock().unwrap();
                if let Some(c) = g.controls.get_mut(&hwnd) {
                    if idx < c.lv_rows.len() {
                        c.lv_rows[idx] = row_vals;
                    }
                }
            }
            idx as isize
        }
        // LVM_SORTITEMS (0x1030) — refresh callback item text after apps like 7zFM finish populating & sorting!
        0x1030 => {
            refresh_listview_callbacks(hwnd);
            1
        }
        // LVM_SETITEMCOUNT (0x102F) — virtual ListView (LVS_OWNERDATA)
        0x102F => {
            let count = wparam.min(256);
            let (parent, ctrl_id, col_count) = {
                let mut g = gui().lock().unwrap();
                let (parent, ctrl_id) = g.windows.get(&hwnd).map(|w| (w.parent, w.ctrl_id)).unwrap_or((0, 0));
                let c = g.controls.entry(hwnd).or_default();
                c.lv_rows.clear();
                (parent, ctrl_id, c.lv_columns.len().max(1).min(8))
            };
            if parent != 0 && count > 0 {
                let mut rows = Vec::with_capacity(count.min(64));
                for idx in 0..count.min(64) {
                    let mut row_vals = Vec::with_capacity(col_count);
                    for sub in 0..col_count {
                        let mut text_buf = [0u16; 260];
                        let mut nmlv = [0u8; 128];
                        unsafe {
                            let p = nmlv.as_mut_ptr();
                            *(p as *mut usize) = hwnd;
                            *(p.add(8) as *mut usize) = ctrl_id;
                            *(p.add(16) as *mut u32) = (-177i32) as u32;
                            *(p.add(24) as *mut u32) = 0x0001;
                            *(p.add(28) as *mut i32) = idx as i32;
                            *(p.add(32) as *mut i32) = sub as i32;
                            *(p.add(48) as *mut usize) = text_buf.as_mut_ptr() as usize;
                            *(p.add(56) as *mut i32) = 260;
                        }
                        let _ = SendMessageW(parent, 0x004E, ctrl_id, nmlv.as_mut_ptr() as isize);
                        let out_ptr = unsafe { *(nmlv.as_ptr().add(48) as *const usize) };
                        let s = if is_valid_win_ptr(out_ptr) {
                            unsafe { read_utf16z(out_ptr as *const u16) }
                        } else {
                            String::new()
                        };
                        row_vals.push(s);
                    }
                    rows.push(row_vals);
                }
                gui().lock().unwrap().controls.entry(hwnd).or_default().lv_rows = rows;
            }
            1
        }
        // SysListView32: LVM_SETITEMW (0x104C) / LVM_SETITEMTEXTW (0x1074) / LVM_SETITEMA (0x1006) / LVM_SETITEMTEXTA (0x102E)
        0x104C | 0x1074 | 0x1006 | 0x102E => {
            if !is_valid_win_ptr(lparam as usize) { return 0; }
            let i_item = if message == 0x1074 || message == 0x102E {
                wparam as i32
            } else {
                unsafe { *((lparam as usize + 4) as *const i32) }
            };
            let i_sub = unsafe { *((lparam as usize + 8) as *const i32) }.max(0) as usize;
            let psz = unsafe { *((lparam as usize + 24) as *const usize) };
            if is_valid_win_ptr(psz) && i_item >= 0 {
                let txt = if message == 0x104C || message == 0x1074 {
                    unsafe { read_utf16z(psz as *const u16) }
                } else {
                    unsafe { read_cstr(psz as *const u8) }
                };
                let mut g = gui().lock().unwrap();
                let c = g.controls.entry(hwnd).or_default();
                let r = i_item as usize;
                if r >= c.lv_rows.len() {
                    c.lv_rows.resize(r + 1, Vec::new());
                }
                if i_sub >= c.lv_rows[r].len() {
                    c.lv_rows[r].resize(i_sub + 1, String::new());
                }
                c.lv_rows[r][i_sub] = txt;
            }
            1
        }
        // LVM_GETITEMCOUNT (0x1004) / LVM_DELETEALLITEMS (0x1009)
        0x1004 => gui().lock().unwrap().controls.get(&hwnd).map(|c| c.lv_rows.len() as isize).unwrap_or(0),
        0x1009 => {
            let mut g = gui().lock().unwrap();
            let c = g.controls.entry(hwnd).or_default();
            c.lv_rows.clear();
            c.lv_lparams.clear();
            c.cur_sel = -1;
            1
        }
        // SysTabControl32: TCM_INSERTITEMW (0x133E) / TCM_INSERTITEMA (0x1307)
        0x133E | 0x1307 => {
            if !is_valid_win_ptr(lparam as usize) { return -1; }
            // TCITEM (Win64): mask@0, dwState@4, dwStateMask@8, pad@12, pszText@16
            let psz = unsafe { *((lparam as usize + 16) as *const usize) };
            let txt = if is_valid_win_ptr(psz) {
                if message == 0x133E { unsafe { read_utf16z(psz as *const u16) } } else { unsafe { read_cstr(psz as *const u8) } }
            } else {
                String::new()
            };
            let mut g = gui().lock().unwrap();
            let c = g.controls.entry(hwnd).or_default();
            let idx = wparam.min(c.tabs.len());
            c.tabs.insert(idx, txt);
            idx as isize
        }
        0x1304 => gui().lock().unwrap().controls.get(&hwnd).map(|c| c.tabs.len() as isize).unwrap_or(0), // TCM_GETITEMCOUNT
        0x130B => gui().lock().unwrap().controls.get(&hwnd).map(|c| if c.tabs.is_empty() { -1 } else { c.tab_sel }).unwrap_or(-1), // TCM_GETCURSEL
        0x130C => {
            let mut g = gui().lock().unwrap();
            let c = g.controls.entry(hwnd).or_default();
            let prev = c.tab_sel;
            c.tab_sel = wparam as isize;
            prev
        }
        // ListView "no selection" query
        0x100C => -1,
        _ => 0,
    }
}

fn refresh_listview_callbacks(hwnd: usize) {
    let (parent, ctrl_id, col_count, lparams) = {
        let g = gui().lock().unwrap();
        let Some(w) = g.windows.get(&hwnd) else { return };
        let Some(c) = g.controls.get(&hwnd) else { return };
        if !c.lv_callback || c.lv_rows.is_empty() || w.parent == 0 {
            return;
        }
        (w.parent, w.ctrl_id, c.lv_columns.len().max(1).min(8), c.lv_lparams.clone())
    };
    let n = lparams.len().min(64);
    let mut updated = Vec::with_capacity(n);
    for (idx, &lp) in lparams.iter().take(n).enumerate() {
        let mut row_vals = Vec::with_capacity(col_count);
        for sub in 0..col_count {
            let mut text_buf = [0u16; 260];
            let mut nmlv = [0u8; 128];
            unsafe {
                let p = nmlv.as_mut_ptr();
                *(p as *mut usize) = hwnd;
                *(p.add(8) as *mut usize) = ctrl_id;
                *(p.add(16) as *mut u32) = (-177i32) as u32; // LVN_GETDISPINFOW
                *(p.add(24) as *mut u32) = 0x0001;           // LVIF_TEXT
                *(p.add(28) as *mut i32) = idx as i32;
                *(p.add(32) as *mut i32) = sub as i32;
                *(p.add(48) as *mut usize) = text_buf.as_mut_ptr() as usize;
                *(p.add(56) as *mut i32) = 260;
                *(p.add(64) as *mut isize) = lp;
            }
            let _ = SendMessageW(parent, 0x004E /* WM_NOTIFY */, ctrl_id, nmlv.as_mut_ptr() as isize);
            let out_ptr = unsafe { *(nmlv.as_ptr().add(48) as *const usize) };
            let s = if is_valid_win_ptr(out_ptr) {
                unsafe { read_utf16z(out_ptr as *const u16) }
            } else {
                String::new()
            };
            row_vals.push(s);
        }
        updated.push(row_vals);
    }
    let mut g = gui().lock().unwrap();
    if let Some(c) = g.controls.get_mut(&hwnd) {
        for (idx, row) in updated.into_iter().enumerate() {
            if idx < c.lv_rows.len() {
                c.lv_rows[idx] = row;
            }
        }
    }
}

pub extern "win64" fn BeginPaint(hwnd: usize, ps: *mut PaintStruct) -> usize {
    let hdc = GetDC(hwnd);
    let mut rc = Rect::default();
    GetClientRect(hwnd, &mut rc);
    if !ps.is_null() {
        unsafe {
            std::ptr::write_bytes(ps as *mut u8, 0, std::mem::size_of::<PaintStruct>());
            (*ps).hdc = hdc;
            (*ps).f_erase = 1;
            (*ps).rc_paint = rc;
        }
    }
    hdc
}

pub extern "win64" fn EndPaint(hwnd: usize, ps: *const PaintStruct) -> i32 {
    // Commit rendered RGBA pixels (including nested child paints!) directly to native Wayland!
    let (top_hwnd, should_capture) = {
        let mut g = gui().lock().unwrap();
        let is_big_paint = g
            .windows
            .get_mut(&hwnd)
            .map(|win| {
                win.needs_paint = false;
                win.parent == 0 || (win.width >= 240 && win.height >= 160)
            })
            .unwrap_or(false);
        let top_hwnd = find_toplevel_ancestor(&g, hwnd);
        let top_ok = g
            .windows
            .get(&top_hwnd)
            .map(|w| w.parent == 0 && w.width >= 200 && w.height >= 120 && w.visible)
            .unwrap_or(false);
        if top_ok {
            composite_children_into_toplevel(&mut g, top_hwnd);
            if let Some(win) = g.windows.get_mut(&top_hwnd) {
                let damage = if win.damage.is_empty() {
                    obuntu_win_platform::osmund_abi_core::damage::DamageRegion::full(
                        win.width,
                        win.height,
                    )
                } else {
                    win.damage
                };
                if let Some(wl) = win.wayland.as_mut() {
                    let _ = wl.present_rgba_damaged(win.width, win.height, &win.rgba, &damage);
                }
                win.damage = obuntu_win_platform::osmund_abi_core::damage::DamageRegion::empty();
            }
        }
        (top_hwnd, top_ok && is_big_paint)
    };
    if !ps.is_null() {
        let hdc = unsafe { (*ps).hdc };
        ReleaseDC(hwnd, hdc);
    }
    if should_capture {
        write_capture_png_atomic(top_hwnd);
    }
    1
}

pub extern "win64" fn GetDC(hwnd: usize) -> usize {
    let mut g = gui().lock().unwrap();
    let (w, h) = g.windows.get(&hwnd).map(|win| (win.width, win.height)).unwrap_or((800, 600));
    let hdc = g.next_gdi;
    g.next_gdi += 4;
    g.dcs.insert(
        hdc,
        DcState {
            hwnd,
            width: w,
            height: h,
            cur_x: 0,
            cur_y: 0,
            text_color: 0x00FF_FFFF,
            bk_color: 0x0018_1A20,
            bk_mode: 1, // TRANSPARENT
            selected_brush: 0,
            selected_pen: 7,
            selected_font: 17,
            selected_bitmap: 0,
        },
    );
    hdc
}

pub extern "win64" fn ReleaseDC(_hwnd: usize, hdc: usize) -> i32 {
    gui().lock().unwrap().dcs.remove(&hdc);
    1
}

pub(crate) fn system_metrics_for_dpi(idx: i32, dpi: u32) -> i32 {
    let m = obuntu_win_platform::host_window::host_display_metrics();
    let d = if dpi == 0 { m.dpi } else { dpi };
    let sc = |v: i32| osmund_theme::spx_dpi(v, d);
    match idx {
        0 => m.physical_w as i32,                   // SM_CXSCREEN
        1 => m.physical_h as i32,                   // SM_CYSCREEN
        2 => sc(17),                                // SM_CXVSCROLL
        3 => sc(17),                                // SM_CYHSCROLL
        4 => sc(34),                                // SM_CYCAPTION (matches OSmund Liquid Glass titlebar)
        5 | 6 => 1,                                 // SM_CXBORDER / SM_CYBORDER
        7 | 8 => sc(3),                             // SM_CXFIXEDFRAME / SM_CYFIXEDFRAME
        11 | 12 => sc(32),                          // SM_CXICON / SM_CYICON
        15 => sc(26),                               // SM_CYMENU (matches OSmund MenuBar)
        16 => (m.work_right - m.work_left).max(640),// SM_CXFULLSCREEN
        17 => (m.work_bottom - m.work_top).max(480),// SM_CYFULLSCREEN
        32 | 33 => sc(4),                           // SM_CXSIZEFRAME / SM_CYSIZEFRAME
        45 | 46 => sc(2),                           // SM_CXEDGE / SM_CYEDGE
        49 | 50 => sc(16),                          // SM_CXSMICON / SM_CYSMICON
        51 => sc(24),                               // SM_CYSMCAPTION
        76 | 77 => 0,                               // SM_XVIRTUALSCREEN / SM_YVIRTUALSCREEN
        78 => m.physical_w as i32,                  // SM_CXVIRTUALSCREEN
        79 => m.physical_h as i32,                  // SM_CYVIRTUALSCREEN
        80 => 1,                                    // SM_CMONITORS
        92 => sc(4),                                // SM_CXPADDEDBORDER
        _ => 0,
    }
}

pub extern "win64" fn GetSystemMetrics(idx: i32) -> i32 {
    system_metrics_for_dpi(idx, osmund_theme::active_dpi())
}

pub extern "win64" fn GetDpiForWindow(_hwnd: usize) -> u32 {
    obuntu_win_platform::host_window::host_display_metrics().dpi
}
pub extern "win64" fn GetDpiForSystem() -> u32 {
    obuntu_win_platform::host_window::host_display_metrics().dpi
}
pub extern "win64" fn SetProcessDpiAwarenessContext(_ctx: usize) -> i32 { 1 }
pub extern "win64" fn LoadCursorW(_inst: usize, _name: usize) -> usize { 1 }
pub extern "win64" fn LoadIconW(_inst: usize, _name: usize) -> usize { 1 }
pub extern "win64" fn SetCursor(h: usize) -> usize { h }
pub extern "win64" fn IsWindow(hwnd: usize) -> i32 {
    if gui().lock().unwrap().windows.contains_key(&hwnd) { 1 } else { 0 }
}
pub extern "win64" fn IsWindowVisible(hwnd: usize) -> i32 {
    if gui().lock().unwrap().windows.get(&hwnd).map(|w| w.visible).unwrap_or(false) { 1 } else { 0 }
}
pub extern "win64" fn GetWindowLongPtrW(hwnd: usize, idx: i32) -> isize {
    let g = gui().lock().unwrap();
    let Some(w) = g.windows.get(&hwnd) else { return 0 };
    match idx {
        -21 => w.user_data,
        -20 => w.ex_style as isize,
        -16 => w.style as isize,
        -12 => w.ctrl_id as isize,
        -8 => w.parent as isize,
        -4 => w.wnd_proc as isize,
        other => w.extra_longs.get(&other).copied().unwrap_or(0),
    }
}
pub extern "win64" fn SetWindowLongPtrW(hwnd: usize, idx: i32, val: isize) -> isize {
    let mut g = gui().lock().unwrap();
    let Some(w) = g.windows.get_mut(&hwnd) else { return 0 };
    match idx {
        -21 => std::mem::replace(&mut w.user_data, val),
        -20 => std::mem::replace(&mut w.ex_style, val as u32) as isize,
        -16 => std::mem::replace(&mut w.style, val as u32) as isize,
        -12 => std::mem::replace(&mut w.ctrl_id, val as usize) as isize,
        -8 => std::mem::replace(&mut w.parent, val as usize) as isize,
        -4 => std::mem::replace(&mut w.wnd_proc, val as usize) as isize,
        other => w.extra_longs.insert(other, val).unwrap_or(0),
    }
}
pub extern "win64" fn MessageBoxW(_hwnd: usize, text: *const u16, caption: *const u16, _ty: u32) -> i32 {
    let t = unsafe { read_utf16z(text) };
    let c = unsafe { read_utf16z(caption) };
    println!("[MessageBox] {c}: {t}");
    1 // IDOK
}
pub extern "win64" fn MessageBoxA(_hwnd: usize, text: *const u8, caption: *const u8, _ty: u32) -> i32 {
    let t = unsafe { read_cstr(text) };
    let c = unsafe { read_cstr(caption) };
    println!("[MessageBox] {c}: {t}");
    1
}
pub extern "win64" fn OpenClipboard(_hwnd: usize) -> i32 { 1 }
pub extern "win64" fn CloseClipboard() -> i32 { 1 }
pub extern "win64" fn EmptyClipboard() -> i32 {
    let mut g = gui().lock().unwrap();
    g.clipboard_text.clear();
    for ptr in g.clipboard_allocs.drain(..) {
        let _ = RtlFreeHeap(0x10000, 0, ptr);
    }
    1
}
pub extern "win64" fn SetClipboardData(fmt: u32, hmem: usize) -> usize {
    if hmem == 0 {
        return 0;
    }
    let text = match fmt {
        13 => unsafe { read_utf16z(hmem as *const u16) }, // CF_UNICODETEXT
        1 => unsafe { read_cstr(hmem as *const u8) },     // CF_TEXT
        _ => return hmem,
    };
    gui().lock().unwrap().clipboard_text = text;
    hmem
}
pub extern "win64" fn GetClipboardData(fmt: u32) -> usize {
    let mut g = gui().lock().unwrap();
    if g.clipboard_text.is_empty() {
        return 0;
    }
    match fmt {
        13 => {
            // CF_UNICODETEXT
            let units: Vec<u16> = g.clipboard_text.encode_utf16().chain(std::iter::once(0)).collect();
            let ptr = RtlAllocateHeap(0x10000, 0x08, units.len() * 2);
            if ptr.is_null() { return 0; }
            unsafe { std::ptr::copy_nonoverlapping(units.as_ptr() as *const u8, ptr, units.len() * 2) };
            g.clipboard_allocs.push(ptr);
            ptr as usize
        }
        1 => {
            // CF_TEXT
            let bytes = g.clipboard_text.as_bytes();
            let ptr = RtlAllocateHeap(0x10000, 0x08, bytes.len() + 1);
            if ptr.is_null() { return 0; }
            unsafe {
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len());
                *ptr.add(bytes.len()) = 0;
            }
            g.clipboard_allocs.push(ptr);
            ptr as usize
        }
        _ => 0,
    }
}
pub extern "win64" fn IsClipboardFormatAvailable(fmt: u32) -> i32 {
    let has = !gui().lock().unwrap().clipboard_text.is_empty();
    if has && (fmt == 13 || fmt == 1) { 1 } else { 0 }
}

// ---------- GDI32 (Real RGBA Rasterization + FreeType Text) ----------

pub extern "win64" fn GetStockObject(idx: i32) -> usize { idx.max(0) as usize }

pub extern "win64" fn CreateSolidBrush(color: u32) -> usize {
    let mut g = gui().lock().unwrap();
    let h = g.next_gdi;
    g.next_gdi += 4;
    g.gdi_objs.insert(h, GdiObject::Brush { color_rgb: color });
    h
}

pub extern "win64" fn CreateCompatibleBitmap(_hdc: usize, width: i32, height: i32) -> usize {
    let w = width.max(1) as u32;
    let h = height.max(1) as u32;
    let mut g = gui().lock().unwrap();
    let handle = g.next_gdi;
    g.next_gdi += 4;
    // Lazy zero-byte RGBA backing until painted!
    g.gdi_objs.insert(
        handle,
        GdiObject::Bitmap {
            width: w,
            height: h,
            bpp: 32,
            palette: Vec::new(),
            rgba: Vec::new(),
            dib_bits: None,
            top_down: true,
        },
    );
    handle
}

pub extern "win64" fn CreateCompatibleDC(_hdc: usize) -> usize {
    // Authentic Windows memory DC (hwnd = 0, zero framebuffer allocation!)
    let mut g = gui().lock().unwrap();
    let hdc = g.next_gdi;
    g.next_gdi += 4;
    g.dcs.insert(
        hdc,
        DcState {
            hwnd: 0,
            width: 1,
            height: 1,
            cur_x: 0,
            cur_y: 0,
            text_color: 0x00FF_FFFF,
            bk_color: 0x0018_1A20,
            bk_mode: 1,
            selected_brush: 0,
            selected_pen: 7,
            selected_font: 17,
            selected_bitmap: 0,
        },
    );
    hdc
}

pub extern "win64" fn CreatePen(_style: i32, width: i32, color: u32) -> usize {
    let mut g = gui().lock().unwrap();
    let h = g.next_gdi;
    g.next_gdi += 4;
    g.gdi_objs.insert(h, GdiObject::Pen { color_rgb: color, width: width.max(1) });
    h
}

pub extern "win64" fn CreateFontW(
    height: i32,
    _w: i32,
    _esc: i32,
    _ori: i32,
    _weight: i32,
    _italic: u32,
    _underline: u32,
    _strike: u32,
    _charset: u32,
    _outp: u32,
    _clip: u32,
    _qual: u32,
    _pitch: u32,
    _face: *const u16,
) -> usize {
    let mut g = gui().lock().unwrap();
    let h = g.next_gdi;
    g.next_gdi += 4;
    g.gdi_objs.insert(h, GdiObject::Font { height: height.unsigned_abs().clamp(10, 96) });
    h
}

pub extern "win64" fn SelectObject(hdc: usize, obj: usize) -> usize {
    let mut g = gui().lock().unwrap();
    // Inspect object metadata by reference (NEVER clone multi-MB Bitmap rgba buffers!)
    let tag = match g.gdi_objs.get(&obj) {
        Some(GdiObject::Brush { .. }) => 1u8,
        Some(GdiObject::Pen { .. }) => 2,
        Some(GdiObject::Font { .. }) => 3,
        Some(GdiObject::Bitmap { width, height, .. }) => {
            let (bw, bh) = (*width, *height);
            let Some(dc) = g.dcs.get_mut(&hdc) else { return 0 };
            dc.width = bw;
            dc.height = bh;
            return std::mem::replace(&mut dc.selected_bitmap, obj);
        }
        None => return 0,
    };
    let Some(dc) = g.dcs.get_mut(&hdc) else { return 0 };
    match tag {
        1 => std::mem::replace(&mut dc.selected_brush, obj),
        2 => std::mem::replace(&mut dc.selected_pen, obj),
        _ => std::mem::replace(&mut dc.selected_font, obj),
    }
}

pub extern "win64" fn DeleteObject(obj: usize) -> i32 {
    if obj >= 0x0005_0000 {
        let removed = gui().lock().unwrap().gdi_objs.remove(&obj);
        // Free CreateDIBSection backing memory immediately (prevents multi-MB heap leaks!)
        if let Some(GdiObject::Bitmap { dib_bits: Some(ptr), .. }) = removed {
            if ptr != 0 {
                obuntu_win_ntdll::RtlFreeHeap(0x10000, 0, ptr as *mut u8);
            }
        }
    }
    1
}

pub extern "win64" fn DeleteDC(hdc: usize) -> i32 {
    gui().lock().unwrap().dcs.remove(&hdc);
    1
}

pub extern "win64" fn SetBkMode(hdc: usize, mode: i32) -> i32 {
    let mut g = gui().lock().unwrap();
    if let Some(dc) = g.dcs.get_mut(&hdc) {
        let prev = dc.bk_mode;
        dc.bk_mode = mode;
        prev
    } else {
        0
    }
}

pub extern "win64" fn SetTextColor(hdc: usize, color: u32) -> u32 {
    let mut g = gui().lock().unwrap();
    if let Some(dc) = g.dcs.get_mut(&hdc) {
        let prev = dc.text_color;
        dc.text_color = color;
        prev
    } else {
        0
    }
}

pub extern "win64" fn SetBkColor(hdc: usize, color: u32) -> u32 {
    let mut g = gui().lock().unwrap();
    if let Some(dc) = g.dcs.get_mut(&hdc) {
        let prev = dc.bk_color;
        dc.bk_color = color;
        prev
    } else {
        0
    }
}

pub extern "win64" fn FillRect(hdc: usize, rc: *const Rect, hbr: usize) -> i32 {
    if rc.is_null() { return 0; }
    let r = unsafe { *rc };
    let mut g = gui().lock().unwrap();
    let color = match g.gdi_objs.get(&hbr) {
        Some(GdiObject::Brush { color_rgb }) => colorref_to_rgba(*color_rgb),
        _ => osmund_theme::active_palette().card_bg,
    };
    if with_dc_surface_mut(&mut g, hdc, |buf, bw, bh| {
        fill_rect_rgba(buf, bw, bh, r.left, r.top, r.right, r.bottom, color);
    }) { 1 } else { 0 }
}

pub extern "win64" fn Rectangle(hdc: usize, left: i32, top: i32, right: i32, bottom: i32) -> i32 {
    let mut g = gui().lock().unwrap();
    let Some((brush_h, pen_h)) = g.dcs.get(&hdc).map(|d| (d.selected_brush, d.selected_pen)) else {
        return 0;
    };
    let fill = match g.gdi_objs.get(&brush_h) {
        Some(GdiObject::Brush { color_rgb }) => colorref_to_rgba(*color_rgb),
        _ => [255, 255, 255, 255],
    };
    let (stroke, pen_w) = match g.gdi_objs.get(&pen_h) {
        Some(GdiObject::Pen { color_rgb, width }) => (colorref_to_rgba(*color_rgb), (*width).max(1)),
        _ => ([0, 0, 0, 255], 1),
    };
    if with_dc_surface_mut(&mut g, hdc, |buf, bw, bh| {
        fill_rect_rgba(buf, bw, bh, left, top, right, bottom, fill);
        fill_rect_rgba(buf, bw, bh, left, top, right, top + pen_w, stroke);
        fill_rect_rgba(buf, bw, bh, left, bottom - pen_w, right, bottom, stroke);
        fill_rect_rgba(buf, bw, bh, left, top, left + pen_w, bottom, stroke);
        fill_rect_rgba(buf, bw, bh, right - pen_w, top, right, bottom, stroke);
    }) { 1 } else { 0 }
}

pub extern "win64" fn MoveToEx(hdc: usize, x: i32, y: i32, prev: *mut Point) -> i32 {
    let mut g = gui().lock().unwrap();
    let Some(dc) = g.dcs.get_mut(&hdc) else { return 0 };
    if !prev.is_null() { unsafe { *prev = Point { x: dc.cur_x, y: dc.cur_y } }; }
    dc.cur_x = x;
    dc.cur_y = y;
    1
}

pub extern "win64" fn LineTo(hdc: usize, x2: i32, y2: i32) -> i32 {
    let mut g = gui().lock().unwrap();
    let Some((x1, y1, pen_h)) = g.dcs.get(&hdc).map(|d| (d.cur_x, d.cur_y, d.selected_pen)) else {
        return 0;
    };
    if let Some(dc) = g.dcs.get_mut(&hdc) {
        dc.cur_x = x2;
        dc.cur_y = y2;
    }
    let color = match g.gdi_objs.get(&pen_h) {
        Some(GdiObject::Pen { color_rgb, .. }) => colorref_to_rgba(*color_rgb),
        _ => [255, 255, 255, 255],
    };
    if with_dc_surface_mut(&mut g, hdc, |buf, bw, bh| {
        draw_line_rgba(buf, bw, bh, x1, y1, x2, y2, color);
    }) { 1 } else { 0 }
}

pub extern "win64" fn TextOutW(hdc: usize, x: i32, y: i32, text: *const u16, len: i32) -> i32 {
    if text.is_null() || len <= 0 { return 0; }
    let slice = unsafe { std::slice::from_raw_parts(text, len as usize) };
    let s = String::from_utf16_lossy(slice);
    draw_text_on_dc(hdc, x, y, &s)
}

pub extern "win64" fn TextOutA(hdc: usize, x: i32, y: i32, text: *const u8, len: i32) -> i32 {
    if text.is_null() || len <= 0 { return 0; }
    let slice = unsafe { std::slice::from_raw_parts(text, len as usize) };
    let s = String::from_utf8_lossy(slice).into_owned();
    draw_text_on_dc(hdc, x, y, &s)
}

pub extern "win64" fn DrawTextW(hdc: usize, text: *const u16, count: i32, rc: *mut Rect, fmt: u32) -> i32 {
    if text.is_null() || rc.is_null() { return 0; }
    let s = if count < 0 {
        unsafe { read_utf16z(text) }
    } else {
        let slice = unsafe { std::slice::from_raw_parts(text, count as usize) };
        String::from_utf16_lossy(slice)
    };
    if (fmt & 0x0400) != 0 {
        // DT_CALCRECT: compute bounds without rasterizing or allocating window RGBA!
        unsafe {
            (*rc).right = (*rc).left + (s.chars().count() as i32) * 8;
            (*rc).bottom = (*rc).top + 18;
        }
        return 18;
    }
    let r = unsafe { *rc };
    draw_text_on_dc(hdc, r.left, r.top, &s);
    20
}

pub extern "win64" fn DrawTextA(hdc: usize, text: *const u8, count: i32, rc: *mut Rect, fmt: u32) -> i32 {
    if text.is_null() || rc.is_null() { return 0; }
    let s = if count < 0 {
        unsafe { read_cstr(text) }
    } else {
        let slice = unsafe { std::slice::from_raw_parts(text, count as usize) };
        String::from_utf8_lossy(slice).into_owned()
    };
    if (fmt & 0x0400) != 0 {
        unsafe {
            (*rc).right = (*rc).left + (s.len() as i32) * 8;
            (*rc).bottom = (*rc).top + 18;
        }
        return 18;
    }
    let r = unsafe { *rc };
    draw_text_on_dc(hdc, r.left, r.top, &s);
    20
}

fn draw_text_on_dc(hdc: usize, x: i32, y: i32, text: &str) -> i32 {
    let mut g = gui().lock().unwrap();
    let Some((color_ref, font_h)) = g.dcs.get(&hdc).map(|d| (d.text_color, d.selected_font)) else {
        return 0;
    };
    let px_h = match g.gdi_objs.get(&font_h) {
        Some(GdiObject::Font { height }) => *height,
        _ => 16,
    };
    let color = colorref_to_rgba(color_ref);
    let glyphs = rasterize_text(text, px_h);
    let _ = with_dc_surface_mut(&mut g, hdc, |buf, bw, bh| {
        let mut pen_x = x;
        let baseline_y = y + (px_h as i32);
        for gl in &glyphs {
            let gx = pen_x + gl.bearing_x;
            let gy = baseline_y - gl.bearing_y;
            for row in 0..gl.height as i32 {
                let py = gy + row;
                if py < 0 || py >= bh as i32 { continue; }
                for col in 0..gl.width as i32 {
                    let px = gx + col;
                    if px < 0 || px >= bw as i32 { continue; }
                    let a = gl.alpha[(row as usize) * (gl.width as usize) + (col as usize)] as u32;
                    if a == 0 { continue; }
                    let idx = ((py as usize) * (bw as usize) + (px as usize)) * 4;
                    if idx + 3 < buf.len() {
                        let inv = 255 - a;
                        buf[idx] = (((color[0] as u32 * a + buf[idx] as u32 * inv + 128) * 257) >> 16) as u8;
                        buf[idx + 1] = (((color[1] as u32 * a + buf[idx + 1] as u32 * inv + 128) * 257) >> 16) as u8;
                        buf[idx + 2] = (((color[2] as u32 * a + buf[idx + 2] as u32 * inv + 128) * 257) >> 16) as u8;
                        buf[idx + 3] = 255;
                    }
                }
            }
            pen_x += gl.advance_x.max(1);
        }
    });
    1
}

fn fill_rect_rgba(buf: &mut [u8], w: u32, h: u32, l: i32, t: i32, r: i32, b: i32, color: [u8; 4]) {
    let x0 = l.clamp(0, w as i32) as usize;
    let x1 = r.clamp(0, w as i32) as usize;
    let y0 = t.clamp(0, h as i32) as usize;
    let y1 = b.clamp(0, h as i32) as usize;
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let px = u32::from_ne_bytes(color);
    let stride = w as usize;
    let max_px = buf.len() / 4;
    let words = unsafe { std::slice::from_raw_parts_mut(buf.as_mut_ptr() as *mut u32, max_px) };
    for y in y0..y1 {
        let start = y * stride + x0;
        let end = (y * stride + x1).min(max_px);
        if start < end {
            words[start..end].fill(px);
        }
    }
}

fn draw_line_rgba(buf: &mut [u8], w: u32, h: u32, mut x0: i32, mut y0: i32, x1: i32, y1: i32, color: [u8; 4]) {
    let dx = (x1 - x0).abs();
    let sx = if x0 < x1 { 1 } else { -1 };
    let dy = -(y1 - y0).abs();
    let sy = if y0 < y1 { 1 } else { -1 };
    let mut err = dx + dy;
    for _ in 0..4096 {
        if x0 >= 0 && x0 < w as i32 && y0 >= 0 && y0 < h as i32 {
            let i = ((y0 as usize) * (w as usize) + (x0 as usize)) * 4;
            if i + 3 < buf.len() { buf[i..i + 4].copy_from_slice(&color); }
        }
        if x0 == x1 && y0 == y1 { break; }
        let e2 = 2 * err;
        if e2 >= dy { err += dy; x0 += sx; }
        if e2 <= dx { err += dx; y0 += sy; }
    }
}

pub extern "win64" fn GetDeviceCaps(_hdc: usize, index: i32) -> i32 {
    let m = obuntu_win_platform::host_window::host_display_metrics();
    match index {
        8 => m.physical_w as i32,   // HORZRES
        10 => m.physical_h as i32,  // VERTRES
        12 => 32,                   // BITSPIXEL
        14 => 1,                    // PLANES
        88 | 90 => m.dpi as i32,    // LOGPIXELSX / LOGPIXELSY
        116 => m.refresh_hz as i32, // VREFRESH
        117 => m.physical_h as i32, // DESKTOPVERTRES
        118 => m.physical_w as i32, // DESKTOPHORZRES
        _ => 32,
    }
}

pub extern "win64" fn SwapBuffers(hdc: usize) -> i32 {
    let mut g = gui().lock().unwrap();
    let Some(hwnd) = g.dcs.get(&hdc).map(|d| d.hwnd) else { return 0 };
    if let Some(win) = g.windows.get_mut(&hwnd) {
        if let Some(wl) = win.wayland.as_mut() {
            let _ = wl.present_rgba(win.width, win.height, &win.rgba);
        }
    }
    1
}

// ---------- DWM, Shell32, Ole32, ComCtl32, UxTheme, Imm32 ----------

pub extern "win64" fn DwmIsCompositionEnabled(out: *mut i32) -> i32 {
    if !out.is_null() { unsafe { *out = 1 }; }
    0
}
static WINDOW_MATERIALS: OnceLock<Mutex<HashMap<usize, obuntu_win_platform::osmund_abi_core::SurfaceMaterial>>> =
    OnceLock::new();

pub fn window_surface_material(hwnd: usize) -> obuntu_win_platform::osmund_abi_core::SurfaceMaterial {
    let m = WINDOW_MATERIALS.get_or_init(|| Mutex::new(HashMap::new()));
    m.lock()
        .unwrap()
        .get(&hwnd)
        .copied()
        .unwrap_or(obuntu_win_platform::osmund_abi_core::SurfaceMaterial::Solid)
}

pub extern "win64" fn DwmExtendFrameIntoClientArea(hwnd: usize, margins: *const c_void) -> i32 {
    if hwnd != 0 && !margins.is_null() {
        let m = unsafe { std::slice::from_raw_parts(margins as *const i32, 4) };
        if m.iter().any(|&v| v < 0 || v > 0) {
            let map = WINDOW_MATERIALS.get_or_init(|| Mutex::new(HashMap::new()));
            let dark = matches!(
                map.lock().unwrap().get(&hwnd),
                Some(obuntu_win_platform::osmund_abi_core::SurfaceMaterial::LiquidGlass { dark: true, .. })
            );
            map.lock().unwrap().insert(
                hwnd,
                obuntu_win_platform::osmund_abi_core::SurfaceMaterial::LiquidGlass {
                    radius_px: 20,
                    dark,
                },
            );
        }
    }
    0
}

pub extern "win64" fn DwmSetWindowAttribute(hwnd: usize, attr: u32, val: *const c_void, sz: u32) -> i32 {
    if hwnd != 0 && !val.is_null() && sz >= 4 {
        let v = unsafe { *(val as *const u32) };
        let map = WINDOW_MATERIALS.get_or_init(|| Mutex::new(HashMap::new()));
        let mut g = map.lock().unwrap();
        match attr {
            // DWMWA_USE_IMMERSIVE_DARK_MODE (19 / 20)
            19 | 20 => {
                let dark = v != 0;
                let next = match g.get(&hwnd).copied() {
                    Some(obuntu_win_platform::osmund_abi_core::SurfaceMaterial::LiquidGlass { radius_px, .. }) => {
                        obuntu_win_platform::osmund_abi_core::SurfaceMaterial::LiquidGlass { radius_px, dark }
                    }
                    _ => obuntu_win_platform::osmund_abi_core::SurfaceMaterial::LiquidGlass {
                        radius_px: 16,
                        dark,
                    },
                };
                g.insert(hwnd, next);
            }
            // DWMWA_SYSTEMBACKDROP_TYPE (38): 1=None, 2=Mica, 3=Acrylic, 4=Tabbed
            38 => {
                let dark = matches!(
                    g.get(&hwnd),
                    Some(obuntu_win_platform::osmund_abi_core::SurfaceMaterial::LiquidGlass { dark: true, .. })
                );
                let next = match v {
                    2 | 4 => obuntu_win_platform::osmund_abi_core::SurfaceMaterial::LiquidGlass {
                        radius_px: 24,
                        dark,
                    },
                    3 => obuntu_win_platform::osmund_abi_core::SurfaceMaterial::LiquidGlass {
                        radius_px: 18,
                        dark,
                    },
                    _ => obuntu_win_platform::osmund_abi_core::SurfaceMaterial::Solid,
                };
                g.insert(hwnd, next);
            }
            _ => {}
        }
    }
    0
}
pub extern "win64" fn DwmFlush() -> i32 { 0 }

pub extern "win64" fn OleInitialize(_res: *mut c_void) -> i32 { 0 }
pub extern "win64" fn OleUninitialize() {}
pub extern "win64" fn FindWindowW(_cls: *const u16, _title: *const u16) -> usize { 0 }
extern "win64" fn gdiplus_notification_hook(token: *mut usize) -> i32 {
    if !token.is_null() { unsafe { *token = 0x6D10_0002 }; }
    0
}
extern "win64" fn gdiplus_notification_unhook(_token: usize) {}

pub extern "win64" fn GdiplusStartup(token: *mut usize, _in: *const c_void, out: *mut usize) -> i32 {
    if !token.is_null() { unsafe { *token = 0x6D10_0001 }; }
    if !out.is_null() {
        unsafe {
            *out.add(0) = gdiplus_notification_hook as *const () as usize;
            *out.add(1) = gdiplus_notification_unhook as *const () as usize;
        }
    }
    0
}
pub extern "win64" fn GdiplusShutdown(_token: usize) {}
pub extern "win64" fn IsIconic(_hwnd: usize) -> i32 { 0 }

pub extern "win64" fn CoInitialize(_res: *mut c_void) -> i32 { 0 }
pub extern "win64" fn CoInitializeEx(_res: *mut c_void, _coinit: u32) -> i32 { 0 }
pub extern "win64" fn CoUninitialize() {}
pub extern "win64" fn CoTaskMemAlloc(cb: usize) -> *mut u8 { RtlAllocateHeap(0x10000, 0x08, cb) }
pub extern "win64" fn CoTaskMemRealloc(p: *mut u8, cb: usize) -> *mut u8 { RtlReAllocateHeap(0x10000, 0, p, cb) }
pub extern "win64" fn CoTaskMemFree(p: *mut u8) { let _ = RtlFreeHeap(0x10000, 0, p); }

pub extern "win64" fn CoCreateInstance(
    rclsid: *const Guid,
    _outer: *mut c_void,
    _cls_ctx: u32,
    riid: *const Guid,
    ppv: *mut *mut c_void,
) -> i32 {
    if rclsid.is_null() || riid.is_null() || ppv.is_null() {
        return 0x8007_0057u32 as i32; // E_INVALIDARG
    }
    let clsid = unsafe { *rclsid };
    let iid = unsafe { *riid };
    let factory = COM_FACTORIES
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap()
        .get(&clsid)
        .copied();
    if let Some(f) = factory {
        f(&iid, ppv)
    } else {
        0x8004_0154u32 as i32 // REGDB_E_CLASSNOTREG
    }
}

pub extern "win64" fn SHGetFolderPathW(_hwnd: usize, _csidl: i32, _tok: usize, _flags: u32, out: *mut u16) -> i32 {
    unsafe { write_utf16z(out, 260, "C:\\Users\\obuntu\\AppData\\Roaming") };
    0
}

pub extern "win64" fn CommandLineToArgvW(cmd: *const u16, p_argc: *mut i32) -> *mut *mut u16 {
    let s = unsafe { read_utf16z(cmd) };
    let parts: Vec<String> = if s.is_empty() {
        WinRuntime::global().argv_utf8.lock().unwrap().clone()
    } else {
        let mut out = Vec::new();
        let mut cur = String::new();
        let mut in_quotes = false;
        let mut has_token = false;
        for ch in s.chars() {
            match ch {
                '"' => { in_quotes = !in_quotes; has_token = true; }
                c if c.is_whitespace() && !in_quotes => {
                    if has_token {
                        out.push(std::mem::take(&mut cur));
                        has_token = false;
                    }
                }
                c => { cur.push(c); has_token = true; }
            }
        }
        if has_token { out.push(cur); }
        out
    };
    if !p_argc.is_null() { unsafe { *p_argc = parts.len() as i32 }; }
    let mut ptrs: Vec<*mut u16> = parts
        .into_iter()
        .map(|p| {
            let mut u: Vec<u16> = p.encode_utf16().collect();
            u.push(0);
            let b = u.into_boxed_slice();
            Box::into_raw(b) as *mut u16
        })
        .collect();
    ptrs.push(std::ptr::null_mut());
    Box::into_raw(ptrs.into_boxed_slice()) as *mut *mut u16
}

pub extern "win64" fn InitCommonControlsEx(_icc: *const c_void) -> i32 { 1 }
pub extern "win64" fn SetWindowTheme(_hwnd: usize, _sub: *const u16, _id: *const u16) -> i32 { 0 }
pub extern "win64" fn ImmGetContext(_hwnd: usize) -> usize { 0 }
pub extern "win64" fn ImmReleaseContext(_hwnd: usize, _himc: usize) -> i32 { 1 }
pub extern "win64" fn PathFileExistsW(path: *const u16) -> i32 {
    let p = WinRuntime::global().vfs.resolve_to_host(&unsafe { read_utf16z(path) });
    if p.exists() { 1 } else { 0 }
}
pub extern "win64" fn PathRemoveFileSpecW(path: *mut u16) -> i32 {
    if path.is_null() { return 0; }
    let s = unsafe { read_utf16z(path) };
    if let Some(pos) = s.rfind(['\\', '/']) {
        unsafe { *path.add(pos) = 0 };
        return 1;
    }
    0
}
pub extern "win64" fn PathAppendW(path: *mut u16, more: *const u16) -> i32 {
    if path.is_null() || more.is_null() { return 0; }
    let mut base = unsafe { read_utf16z(path) };
    let add = unsafe { read_utf16z(more) };
    if !base.ends_with('\\') && !base.ends_with('/') {
        base.push('\\');
    }
    base.push_str(add.trim_start_matches(['\\', '/']));
    unsafe { write_utf16z(path, 260, &base) };
    1
}
pub extern "win64" fn PathIsRelativeA(path: *const u8) -> i32 {
    let s = unsafe { read_cstr(path) };
    let is_abs = s.starts_with('\\') || s.starts_with('/') || (s.len() >= 2 && s.as_bytes()[1] == b':');
    if is_abs { 0 } else { 1 }
}
pub extern "win64" fn RegisterWindowMessageW(_name: *const u16) -> u32 { 0xC100 }
fn rgba_to_colorref(c: [u8; 4]) -> u32 {
    (c[0] as u32) | ((c[1] as u32) << 8) | ((c[2] as u32) << 16)
}

pub extern "win64" fn GetSysColor(idx: i32) -> u32 {
    let pal = osmund_theme::active_palette();
    match idx {
        5 => rgba_to_colorref(pal.window_bg_bot),  // COLOR_WINDOW
        15 => rgba_to_colorref(pal.card_bg),       // COLOR_3DFACE / COLOR_BTNFACE
        8 | 18 | 14 => rgba_to_colorref(pal.fg),   // COLOR_WINDOWTEXT / BTNTEXT / HIGHLIGHTTEXT
        13 => rgba_to_colorref(pal.selection_bg),  // COLOR_HIGHLIGHT
        2 => rgba_to_colorref(pal.titlebar_top),   // COLOR_ACTIVECAPTION
        16 | 17 => rgba_to_colorref(pal.border),   // COLOR_BTNSHADOW / GRAYTEXT
        _ => rgba_to_colorref(pal.sidebar_bg),
    }
}
pub extern "win64" fn CharUpperW(ptr: *mut u16) -> *mut u16 {
    let addr = ptr as usize;
    if addr < 0x10000 {
        let ch = char::from_u32(addr as u32).unwrap_or('\0').to_ascii_uppercase();
        return ch as usize as *mut u16;
    }
    let s = unsafe { read_utf16z(ptr) }.to_uppercase();
    unsafe { write_utf16z(ptr, s.encode_utf16().count() + 1, &s) };
    ptr
}
pub extern "win64" fn CharPrevExA(_cp: u16, start: *const u8, cur: *const u8, _flags: u32) -> *const u8 {
    if cur > start { unsafe { cur.sub(1) } } else { start }
}

pub fn register_symbols(reg: &SymbolRegistry) {
    reg.register_many(
        "user32.dll",
        &[
            ("RegisterClassW", RegisterClassW as *const () as usize),
            ("RegisterClassA", RegisterClassA as *const () as usize),
            ("RegisterClassExW", RegisterClassExW as *const () as usize),
            ("RegisterClassExA", RegisterClassExA as *const () as usize),
            ("CreateWindowExW", CreateWindowExW as *const () as usize),
            ("CreateWindowExA", CreateWindowExA as *const () as usize),
            ("ShowWindow", ShowWindow as *const () as usize),
            ("UpdateWindow", UpdateWindow as *const () as usize),
            ("DestroyWindow", DestroyWindow as *const () as usize),
            ("SetWindowTextW", SetWindowTextW as *const () as usize),
            ("SetWindowTextA", SetWindowTextA as *const () as usize),
            ("GetWindowTextW", GetWindowTextW as *const () as usize),
            ("GetClientRect", GetClientRect as *const () as usize),
            ("GetWindowRect", GetWindowRect as *const () as usize),
            ("AdjustWindowRect", AdjustWindowRect as *const () as usize),
            ("AdjustWindowRectEx", AdjustWindowRectEx as *const () as usize),
            ("InvalidateRect", InvalidateRect as *const () as usize),
            ("PeekMessageW", PeekMessageW as *const () as usize),
            ("PeekMessageA", PeekMessageW as *const () as usize),
            ("GetMessageW", GetMessageW as *const () as usize),
            ("GetMessageA", GetMessageW as *const () as usize),
            ("TranslateMessage", TranslateMessage as *const () as usize),
            ("DispatchMessageW", DispatchMessageW as *const () as usize),
            ("DispatchMessageA", DispatchMessageW as *const () as usize),
            ("SendMessageW", SendMessageW as *const () as usize),
            ("SendMessageA", SendMessageA as *const () as usize),
            ("PostMessageW", PostMessageW as *const () as usize),
            ("PostMessageA", PostMessageW as *const () as usize),
            ("PostQuitMessage", PostQuitMessage as *const () as usize),
            ("DefWindowProcW", DefWindowProcW as *const () as usize),
            ("DefWindowProcA", DefWindowProcW as *const () as usize),
            ("BeginPaint", BeginPaint as *const () as usize),
            ("EndPaint", EndPaint as *const () as usize),
            ("GetDC", GetDC as *const () as usize),
            ("GetWindowDC", GetDC as *const () as usize),
            ("ReleaseDC", ReleaseDC as *const () as usize),
            ("FillRect", FillRect as *const () as usize),
            ("DrawTextW", DrawTextW as *const () as usize),
            ("DrawTextA", DrawTextA as *const () as usize),
            ("GetSystemMetrics", GetSystemMetrics as *const () as usize),
            ("GetDpiForWindow", GetDpiForWindow as *const () as usize),
            ("GetDpiForSystem", GetDpiForSystem as *const () as usize),
            ("SetProcessDpiAwarenessContext", SetProcessDpiAwarenessContext as *const () as usize),
            ("LoadCursorW", LoadCursorW as *const () as usize),
            ("LoadCursorA", LoadCursorW as *const () as usize),
            ("LoadIconW", LoadIconW as *const () as usize),
            ("LoadIconA", LoadIconW as *const () as usize),
            ("SetCursor", SetCursor as *const () as usize),
            ("IsWindow", IsWindow as *const () as usize),
            ("IsWindowVisible", IsWindowVisible as *const () as usize),
            ("GetWindowLongPtrW", GetWindowLongPtrW as *const () as usize),
            ("GetWindowLongPtrA", GetWindowLongPtrW as *const () as usize),
            ("GetWindowLongW", GetWindowLongPtrW as *const () as usize),
            ("GetWindowLongA", GetWindowLongPtrW as *const () as usize),
            ("SetWindowLongPtrW", SetWindowLongPtrW as *const () as usize),
            ("SetWindowLongPtrA", SetWindowLongPtrW as *const () as usize),
            ("SetWindowLongW", SetWindowLongPtrW as *const () as usize),
            ("SetWindowLongA", SetWindowLongPtrW as *const () as usize),
            ("MessageBoxW", MessageBoxW as *const () as usize),
            ("MessageBoxA", MessageBoxA as *const () as usize),
            ("OpenClipboard", OpenClipboard as *const () as usize),
            ("CloseClipboard", CloseClipboard as *const () as usize),
            ("EmptyClipboard", EmptyClipboard as *const () as usize),
            ("SetClipboardData", SetClipboardData as *const () as usize),
            ("GetClipboardData", GetClipboardData as *const () as usize),
            ("IsClipboardFormatAvailable", IsClipboardFormatAvailable as *const () as usize),
            ("RegisterWindowMessageW", RegisterWindowMessageW as *const () as usize),
            ("GetSysColor", GetSysColor as *const () as usize),
            ("CharUpperW", CharUpperW as *const () as usize),
            ("CharPrevExA", CharPrevExA as *const () as usize),
            ("FindWindowW", FindWindowW as *const () as usize),
            ("IsIconic", IsIconic as *const () as usize),
            ("FindWindowA", FindWindowW as *const () as usize),
            ("SetCapture", SetCapture as *const () as usize),
            ("ReleaseCapture", ReleaseCapture as *const () as usize),
            ("GetCapture", GetCapture as *const () as usize),
            ("GetAsyncKeyState", GetAsyncKeyState as *const () as usize),
            ("ChildWindowFromPoint", ChildWindowFromPoint as *const () as usize),
            ("WindowFromPoint", WindowFromPoint as *const () as usize),
        ],
    );
    reg.register_many(
        "gdi32.dll",
        &[
            ("GetStockObject", GetStockObject as *const () as usize),
            ("CreateSolidBrush", CreateSolidBrush as *const () as usize),
            ("CreateCompatibleBitmap", CreateCompatibleBitmap as *const () as usize),
            ("CreateCompatibleDC", CreateCompatibleDC as *const () as usize),
            ("CreatePen", CreatePen as *const () as usize),
            ("CreateFontW", CreateFontW as *const () as usize),
            ("CreateFontA", CreateFontW as *const () as usize),
            ("SelectObject", SelectObject as *const () as usize),
            ("DeleteObject", DeleteObject as *const () as usize),
            ("DeleteDC", DeleteDC as *const () as usize),
            ("SetBkMode", SetBkMode as *const () as usize),
            ("SetTextColor", SetTextColor as *const () as usize),
            ("SetBkColor", SetBkColor as *const () as usize),
            ("Rectangle", Rectangle as *const () as usize),
            ("MoveToEx", MoveToEx as *const () as usize),
            ("LineTo", LineTo as *const () as usize),
            ("TextOutW", TextOutW as *const () as usize),
            ("TextOutA", TextOutA as *const () as usize),
            ("GetDeviceCaps", GetDeviceCaps as *const () as usize),
            ("SwapBuffers", SwapBuffers as *const () as usize),
        ],
    );
    reg.register_many(
        "dwmapi.dll",
        &[
            ("DwmIsCompositionEnabled", DwmIsCompositionEnabled as *const () as usize),
            ("DwmExtendFrameIntoClientArea", DwmExtendFrameIntoClientArea as *const () as usize),
            ("DwmSetWindowAttribute", DwmSetWindowAttribute as *const () as usize),
            ("DwmFlush", DwmFlush as *const () as usize),
        ],
    );
    reg.register_many(
        "ole32.dll",
        &[
            ("CoInitialize", CoInitialize as *const () as usize),
            ("CoInitializeEx", CoInitializeEx as *const () as usize),
            ("CoUninitialize", CoUninitialize as *const () as usize),
            ("OleInitialize", OleInitialize as *const () as usize),
            ("OleUninitialize", OleUninitialize as *const () as usize),
            ("CoCreateInstance", CoCreateInstance as *const () as usize),
            ("CoTaskMemAlloc", CoTaskMemAlloc as *const () as usize),
            ("CoTaskMemRealloc", CoTaskMemRealloc as *const () as usize),
            ("CoTaskMemFree", CoTaskMemFree as *const () as usize),
        ],
    );
    reg.register_many(
        "shell32.dll",
        &[
            ("SHGetFolderPathW", SHGetFolderPathW as *const () as usize),
            ("CommandLineToArgvW", CommandLineToArgvW as *const () as usize),
        ],
    );
    reg.register_many(
        "gdiplus.dll",
        &[
            ("GdiplusStartup", GdiplusStartup as *const () as usize),
            ("GdiplusShutdown", GdiplusShutdown as *const () as usize),
        ],
    );
    reg.register_many("comctl32.dll", &[("InitCommonControlsEx", InitCommonControlsEx as *const () as usize)]);
    reg.register_many("uxtheme.dll", &[("SetWindowTheme", SetWindowTheme as *const () as usize)]);
    reg.register_many(
        "imm32.dll",
        &[
            ("ImmGetContext", ImmGetContext as *const () as usize),
            ("ImmReleaseContext", ImmReleaseContext as *const () as usize),
        ],
    );
    reg.register_many(
        "shlwapi.dll",
        &[
            ("PathFileExistsW", PathFileExistsW as *const () as usize),
            ("PathRemoveFileSpecW", PathRemoveFileSpecW as *const () as usize),
            ("PathAppendW", PathAppendW as *const () as usize),
            ("PathIsRelativeA", PathIsRelativeA as *const () as usize),
        ],
    );
    gui_ext::register_symbols(reg);
    winrt::register_symbols(reg);
}

#[cfg(test)]
mod tests {
    use super::*;

    static GUI_TEST_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn gdi_renders_rects_and_freetype_text_into_window_buffer() {
        let _guard = GUI_TEST_LOCK.lock().unwrap();
        let title: Vec<u16> = "Obuntu GDI Test\0".encode_utf16().collect();
        let cls: Vec<u16> = "TestWin\0".encode_utf16().collect();
        let hwnd = CreateWindowExW(0, cls.as_ptr(), title.as_ptr(), 0, 0, 0, 320, 120, 0, 0, 0, 0);
        assert_ne!(hwnd, 0);
        let hdc = GetDC(hwnd);
        let brush = CreateSolidBrush(0x0022_4488);
        let rc = Rect { left: 10, top: 10, right: 310, bottom: 110 };
        assert_eq!(FillRect(hdc, &rc, brush), 1);
        SetTextColor(hdc, 0x00FF_FFFF);
        let msg: Vec<u16> = "Hello Obuntu".encode_utf16().collect();
        assert_eq!(TextOutW(hdc, 24, 32, msg.as_ptr(), msg.len() as i32), 1);
        ReleaseDC(hwnd, hdc);

        let (w, h, png) = capture_window_png(hwnd).expect("window capture");
        assert_eq!((w, h), (320, 120));
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
        DestroyWindow(hwnd);
    }

    #[test]
    fn interactive_nested_child_input_focus_button_command_and_subclass() {
        let _guard = GUI_TEST_LOCK.lock().unwrap();
        use std::sync::atomic::{AtomicI32, AtomicUsize, Ordering};
        static LAST_CMD_ID: AtomicUsize = AtomicUsize::new(0);
        static LAST_EDIT_CHAR: AtomicUsize = AtomicUsize::new(0);
        static LAST_EDIT_WHEEL: AtomicI32 = AtomicI32::new(0);
        static LAST_SUBCLASS_MSG: AtomicUsize = AtomicUsize::new(0);
        static LAST_LOCAL_X: AtomicI32 = AtomicI32::new(-1);

        extern "win64" fn parent_proc(hwnd: usize, msg: u32, wp: usize, lp: isize) -> isize {
            if msg == WM_COMMAND {
                LAST_CMD_ID.store(wp & 0xFFFF, Ordering::SeqCst);
                return 0;
            }
            DefWindowProcW(hwnd, msg, wp, lp)
        }

        extern "win64" fn edit_proc(hwnd: usize, msg: u32, wp: usize, lp: isize) -> isize {
            match msg {
                WM_CHAR => { LAST_EDIT_CHAR.store(wp, Ordering::SeqCst); 0 }
                WM_MOUSEWHEEL => { LAST_EDIT_WHEEL.store(((wp >> 16) as u16) as i16 as i32, Ordering::SeqCst); 0 }
                WM_MOUSEMOVE => { LAST_LOCAL_X.store((lp as u32 & 0xFFFF) as i16 as i32, Ordering::SeqCst); 0 }
                _ => DefWindowProcW(hwnd, msg, wp, lp),
            }
        }

        extern "win64" fn edit_subclass(
            hwnd: usize,
            msg: u32,
            wp: usize,
            lp: isize,
            _uid: usize,
            ref_data: usize,
        ) -> isize {
            if msg == WM_CHAR {
                LAST_SUBCLASS_MSG.store(ref_data, Ordering::SeqCst);
            }
            gui_ext::DefSubclassProc(hwnd, msg, wp, lp)
        }

        let p_cls: Vec<u16> = "InputTestTop\0".encode_utf16().collect();
        let e_cls: Vec<u16> = "InputTestEdit\0".encode_utf16().collect();
        let b_cls: Vec<u16> = "BUTTON\0".encode_utf16().collect();
        let title: Vec<u16> = "Interactive\0".encode_utf16().collect();

        let wc_p = WndClassW {
            style: 0, _pad: 0, lpfn_wnd_proc: parent_proc as *const () as usize,
            cb_cls_extra: 0, cb_wnd_extra: 0, h_instance: 0, h_icon: 0, h_cursor: 0,
            hbr_background: 0, lpsz_menu_name: std::ptr::null(), lpsz_class_name: p_cls.as_ptr(),
        };
        let wc_e = WndClassW {
            style: 0, _pad: 0, lpfn_wnd_proc: edit_proc as *const () as usize,
            cb_cls_extra: 0, cb_wnd_extra: 0, h_instance: 0, h_icon: 0, h_cursor: 0,
            hbr_background: 0, lpsz_menu_name: std::ptr::null(), lpsz_class_name: e_cls.as_ptr(),
        };
        RegisterClassW(&wc_p);
        RegisterClassW(&wc_e);

        const WS_VISIBLE: u32 = 0x1000_0000;
        let top = CreateWindowExW(0, p_cls.as_ptr(), title.as_ptr(), WS_VISIBLE, 0, 0, 640, 480, 0, 0, 0, 0);
        // Nested container -> Edit control at (100+20, 50+10) = (120, 60)
        let panel = CreateWindowExW(0, p_cls.as_ptr(), title.as_ptr(), WS_CHILD | WS_VISIBLE, 100, 50, 300, 200, top, 10, 0, 0);
        let edit = CreateWindowExW(0, e_cls.as_ptr(), title.as_ptr(), WS_CHILD | WS_VISIBLE, 20, 10, 200, 80, panel, 201, 0, 0);
        let btn = CreateWindowExW(0, b_cls.as_ptr(), title.as_ptr(), WS_CHILD | WS_VISIBLE, 10, 300, 100, 32, top, 42, 0, 0);

        assert_eq!(gui_ext::GetDlgItem(top, 42), btn);
        assert_eq!(gui_ext::SetWindowSubclass(edit, edit_subclass as *const () as usize, 7, 0xCAFE), 1);

        // 1. Move + click inside nested edit control (Wayland surface coords include DPI-scaled titlebar chrome!)
        let chrome_y = {
            let g = gui().lock().unwrap();
            let (th, mh) = toplevel_chrome_heights(&g, top);
            th + mh
        };
        inject_native_event(top, NativeWindowEvent::PointerMotion { x: 135, y: 75 + chrome_y });
        inject_native_event(top, NativeWindowEvent::PointerButton { button: 0x110, pressed: true });
        inject_native_event(top, NativeWindowEvent::PointerButton { button: 0x110, pressed: false });
        // 2. Shift + 'a' -> should route uppercase 'A' (65) to focused edit AND trigger subclass!
        inject_native_event(top, NativeWindowEvent::KeyModifiers { depressed: 0x01, latched: 0, locked: 0 });
        assert!(gui_ext::GetKeyState(VK_SHIFT as i32) < 0);
        inject_native_event(top, NativeWindowEvent::Key { keycode: 30 /* A */, pressed: true });
        inject_native_event(top, NativeWindowEvent::Key { keycode: 30, pressed: false });
        // 3. Scroll wheel over edit
        inject_native_event(top, NativeWindowEvent::PointerAxis { axis: 0, value_120: -120 });
        // 4. Click BUTTON (id 42) at (50, 315 + chrome_y) -> synthesizes WM_COMMAND(42) to top!
        inject_native_event(top, NativeWindowEvent::PointerMotion { x: 50, y: 315 + chrome_y });
        inject_native_event(top, NativeWindowEvent::PointerButton { button: 0x110, pressed: true });
        inject_native_event(top, NativeWindowEvent::PointerButton { button: 0x110, pressed: false });

        let mut msg = Msg::default();
        while PeekMessageW(&mut msg, 0, 0, 0, 1) != 0 {
            DispatchMessageW(&msg);
        }

        assert_eq!(LAST_LOCAL_X.load(Ordering::SeqCst), 15);
        assert_eq!(LAST_EDIT_CHAR.load(Ordering::SeqCst), b'A' as usize);
        assert_eq!(LAST_SUBCLASS_MSG.load(Ordering::SeqCst), 0xCAFE);
        assert_eq!(LAST_EDIT_WHEEL.load(Ordering::SeqCst), -120);
        assert_eq!(LAST_CMD_ID.load(Ordering::SeqCst), 42);
        assert_eq!(gui_ext::GetFocus(), btn);

        // 5. Capture routes out-of-bounds motion directly to captured edit control
        SetCapture(edit);
        inject_native_event(top, NativeWindowEvent::PointerMotion { x: 500, y: 400 });
        while PeekMessageW(&mut msg, 0, 0, 0, 1) != 0 {
            DispatchMessageW(&msg);
        }
        assert_eq!(LAST_LOCAL_X.load(Ordering::SeqCst), 500 - 120);
        ReleaseCapture();

        DestroyWindow(btn);
        DestroyWindow(edit);
        DestroyWindow(panel);
        DestroyWindow(top);
    }

    #[test]
    fn hidpi_metrics_liquid_glass_controls_and_window_placement_work() {
        let _guard = GUI_TEST_LOCK.lock().unwrap();
        let dpi = GetDpiForSystem();
        assert!((72..=384).contains(&dpi));
        assert_eq!(GetDeviceCaps(0, 88), dpi as i32);
        assert!(GetSystemMetrics(0) >= 640);
        assert!(GetSystemMetrics(4) >= 24); // SM_CYCAPTION
        assert!(GetSystemMetrics(15) >= 18); // SM_CYMENU
        assert_eq!(osmund_theme::strip_mnemonic("Cate&gory: && &Open"), "Category: & Open");

        // SetWindowPlacement + GetWindowPlacement + ComboBox collapsed GetWindowRect + Toolbar TB_GETRECT
        let cls: Vec<u16> = "OsmundHiDpiTest\0".encode_utf16().collect();
        let ttl: Vec<u16> = "HiDPI Window\0".encode_utf16().collect();
        let hwnd = CreateWindowExW(0, cls.as_ptr(), ttl.as_ptr(), 0x00CF_0000, 0, 0, 400, 300, 0, 0, 0, 0);
        let mut wp = [0u8; 44];
        unsafe {
            (wp.as_mut_ptr() as *mut u32).write_unaligned(44);
            (wp.as_mut_ptr().add(8) as *mut u32).write_unaligned(1); // SW_SHOWNORMAL
            (wp.as_mut_ptr().add(28) as *mut Rect).write_unaligned(Rect { left: 10, top: 20, right: 650, bottom: 500 });
        }
        assert_eq!(gui_ext::SetWindowPlacement(hwnd, wp.as_ptr()), 1);
        assert_eq!(IsWindowVisible(hwnd), 1);
        let mut wr = Rect::default();
        assert_eq!(GetWindowRect(hwnd, &mut wr), 1);
        assert_eq!(wr.right - wr.left, 640);
        assert_eq!(wr.bottom - wr.top, 480);

        // ComboBox GetWindowRect reports collapsed height (not 180px dropdown list height)
        let cb_cls: Vec<u16> = "COMBOBOX\0".encode_utf16().collect();
        let cb = CreateWindowExW(0, cb_cls.as_ptr(), ttl.as_ptr(), WS_CHILD | 0x1000_0000, 10, 10, 140, 180, hwnd, 11, 0, 0);
        let mut cb_r = Rect::default();
        assert_eq!(GetWindowRect(cb, &mut cb_r), 1);
        assert!((cb_r.bottom - cb_r.top) <= osmund_theme::spx(28));

        // ToolbarWindow32 TB_ADDBUTTONSW + TB_GETRECT lookup by command ID
        let tb_cls: Vec<u16> = "ToolbarWindow32\0".encode_utf16().collect();
        let tb = CreateWindowExW(0, tb_cls.as_ptr(), ttl.as_ptr(), WS_CHILD | 0x1000_0000, 0, 0, 400, 32, hwnd, 12, 0, 0);
        let mut btns = [0u8; 64]; // 2 x TBBUTTON (32 bytes each on Win64)
        unsafe {
            *(btns.as_mut_ptr().add(4) as *mut i32) = 101;
            *(btns.as_mut_ptr().add(36) as *mut i32) = 102;
        }
        assert_eq!(SendMessageW(tb, 0x0444, 2, btns.as_ptr() as isize), 1);
        let mut r1 = Rect::default();
        let mut r2 = Rect::default();
        assert_eq!(SendMessageW(tb, 0x0433, 101, &mut r1 as *mut Rect as isize), 1);
        assert_eq!(SendMessageW(tb, 0x0433, 102, &mut r2 as *mut Rect as isize), 1);
        assert!(r2.left > r1.left);

        DestroyWindow(tb);
        DestroyWindow(cb);
        DestroyWindow(hwnd);
    }

    #[test]
    fn dib8_palettized_double_buffer_bitblt_and_listview_callback_work() {
        let _guard = GUI_TEST_LOCK.lock().unwrap();
        // 1. 8bpp palettized CreateDIBSection (MuPDF monochrome PDF path) -> Memory DC -> Window DC
        let cls: Vec<u16> = "OsmundDib8Test\0".encode_utf16().collect();
        let ttl: Vec<u16> = "Dib8\0".encode_utf16().collect();
        let hwnd = CreateWindowExW(0, cls.as_ptr(), ttl.as_ptr(), 0x00CF_0000, 0, 0, 64, 64, 0, 0, 0, 0);
        // BITMAPINFOHEADER (40B) + 256 * RGBQUAD (1024B)
        let mut bmi = vec![0u8; 40 + 256 * 4];
        unsafe {
            (bmi.as_mut_ptr() as *mut u32).write_unaligned(40);
            (bmi.as_mut_ptr().add(4) as *mut i32).write_unaligned(4);   // width = 4
            (bmi.as_mut_ptr().add(8) as *mut i32).write_unaligned(-4);  // top-down height = 4
            (bmi.as_mut_ptr().add(12) as *mut u16).write_unaligned(1);  // planes
            (bmi.as_mut_ptr().add(14) as *mut u16).write_unaligned(8);  // 8bpp!
            (bmi.as_mut_ptr().add(32) as *mut u32).write_unaligned(256);
            // Palette[1] = OSmund Scarlet (#C8102E => B=0x2E, G=0x10, R=0xC8)
            bmi[40 + 4] = 0x2E;
            bmi[40 + 5] = 0x10;
            bmi[40 + 6] = 0xC8;
        }
        let mut bits: *mut u8 = std::ptr::null_mut();
        let hbm_dib = gui_ext::CreateDIBSection(0, bmi.as_ptr(), 0, &mut bits, 0, 0);
        assert!(hbm_dib != 0 && !bits.is_null());
        unsafe { std::ptr::write_bytes(bits, 1, 16); } // All 4x4 pixels = palette index 1 (Scarlet)

        let dc_dib = CreateCompatibleDC(0);
        SelectObject(dc_dib, hbm_dib);
        let dc_mem = CreateCompatibleDC(0);
        let hbm_mem = CreateCompatibleBitmap(0, 16, 16);
        SelectObject(dc_mem, hbm_mem);
        // Blit 8bpp DIB -> offscreen Memory DC -> Window DC
        assert_eq!(gui_ext::BitBlt(dc_mem, 2, 2, 4, 4, dc_dib, 0, 0, 0x00CC_0020), 1);
        let dc_win = GetDC(hwnd);
        assert_eq!(gui_ext::BitBlt(dc_win, 0, 0, 16, 16, dc_mem, 0, 0, 0x00CC_0020), 1);
        ReleaseDC(hwnd, dc_win);
        {
            let g = gui().lock().unwrap();
            let w = g.windows.get(&hwnd).unwrap();
            let off = (2 * (w.width as usize) + 2) * 4;
            assert_eq!(&w.rgba[off..off + 4], &[0xC8, 0x10, 0x2E, 0xFF]);
        }
        DeleteDC(dc_mem);
        DeleteDC(dc_dib);
        DeleteObject(hbm_mem);
        DeleteObject(hbm_dib);

        // 2. Virtual SysListView32 (LPSTR_TEXTCALLBACK + LVM_SORTITEMS -> LVN_GETDISPINFOW)
        extern "win64" fn lv_parent_proc(hwnd: usize, msg: u32, _wp: usize, lp: isize) -> isize {
            if msg == 0x004E /* WM_NOTIFY */ && lp != 0 {
                let code = unsafe { *((lp as usize + 16) as *const u32) };
                if code == (-177i32) as u32 {
                    let out = unsafe { *((lp as usize + 48) as *const *mut u16) };
                    let lp_val = unsafe { *((lp as usize + 64) as *const isize) };
                    let label = format!("Item-{lp_val}");
                    unsafe { write_utf16z(out, 260, &label); }
                    return 0;
                }
            }
            DefWindowProcW(hwnd, msg, _wp, lp)
        }
        set_window_wnd_proc(hwnd, lv_parent_proc as *const () as usize);
        let lv_cls: Vec<u16> = "SysListView32\0".encode_utf16().collect();
        let lv = CreateWindowExW(0, lv_cls.as_ptr(), ttl.as_ptr(), WS_CHILD | 0x1000_0000, 0, 0, 200, 200, hwnd, 77, 0, 0);
        let mut lvi = [0u8; 88];
        unsafe {
            *(lvi.as_mut_ptr().add(4) as *mut i32) = 0;
            *(lvi.as_mut_ptr().add(24) as *mut usize) = usize::MAX; // LPSTR_TEXTCALLBACK
            *(lvi.as_mut_ptr().add(40) as *mut isize) = 42;
        }
        assert_eq!(SendMessageW(lv, 0x104D, 0, lvi.as_ptr() as isize), 0);
        assert_eq!(SendMessageW(lv, 0x1030, 0, 0), 1); // LVM_SORTITEMS triggers callback refresh
        {
            let g = gui().lock().unwrap();
            let c = g.controls.get(&lv).unwrap();
            assert_eq!(c.lv_rows[0][0], "Item-42");
        }
        DestroyWindow(lv);
        DestroyWindow(hwnd);
    }

    #[test]
    fn builtin_controls_clipboard_accelerators_and_timers_work() {
        let _guard = GUI_TEST_LOCK.lock().unwrap();
        use std::sync::atomic::{AtomicUsize, Ordering};
        static ACCEL_CMD: AtomicUsize = AtomicUsize::new(0);

        extern "win64" fn host_proc(hwnd: usize, msg: u32, wp: usize, lp: isize) -> isize {
            if msg == WM_COMMAND && (wp >> 16) == 1 {
                ACCEL_CMD.store(wp & 0xFFFF, Ordering::SeqCst);
                return 0;
            }
            DefWindowProcW(hwnd, msg, wp, lp)
        }

        let top_cls: Vec<u16> = "CtrlHost\0".encode_utf16().collect();
        let wc = WndClassW {
            style: 0, _pad: 0, lpfn_wnd_proc: host_proc as *const () as usize,
            cb_cls_extra: 0, cb_wnd_extra: 0, h_instance: 0, h_icon: 0, h_cursor: 0,
            hbr_background: 0, lpsz_menu_name: std::ptr::null(), lpsz_class_name: top_cls.as_ptr(),
        };
        RegisterClassW(&wc);
        let title: Vec<u16> = "\0".encode_utf16().collect();
        let top = CreateWindowExW(0, top_cls.as_ptr(), title.as_ptr(), 0x1000_0000, 0, 0, 400, 300, 0, 0, 0, 0);

        // 1. EDIT control live WM_CHAR typing + Backspace + WM_GETTEXT
        let edit_cls: Vec<u16> = "EDIT\0".encode_utf16().collect();
        let edit = CreateWindowExW(0, edit_cls.as_ptr(), title.as_ptr(), WS_CHILD | 0x1000_0000, 10, 10, 200, 28, top, 100, 0, 0);
        SendMessageW(edit, WM_CHAR, b'H' as usize, 0);
        SendMessageW(edit, WM_CHAR, b'i' as usize, 0);
        SendMessageW(edit, WM_CHAR, b'x' as usize, 0);
        SendMessageW(edit, WM_CHAR, 0x08, 0); // Backspace removes 'x'
        SendMessageW(edit, WM_CHAR, b'!' as usize, 0);
        let mut out_buf = [0u16; 32];
        let n = SendMessageW(edit, 0x000D /* WM_GETTEXT */, 32, out_buf.as_mut_ptr() as isize);
        assert_eq!(n, 3);
        assert_eq!(unsafe { read_utf16z(out_buf.as_ptr()) }, "Hi!");

        // 2. BUTTON CheckDlgButton / IsDlgButtonChecked
        let btn_cls: Vec<u16> = "BUTTON\0".encode_utf16().collect();
        let chk = CreateWindowExW(0, btn_cls.as_ptr(), title.as_ptr(), WS_CHILD, 10, 50, 100, 24, top, 101, 0, 0);
        assert_eq!(gui_ext::IsDlgButtonChecked(top, 101), 0);
        gui_ext::CheckDlgButton(top, 101, 1);
        assert_eq!(gui_ext::IsDlgButtonChecked(top, 101), 1);

        // 3. LISTBOX add/select/get-text
        let lb_cls: Vec<u16> = "LISTBOX\0".encode_utf16().collect();
        let lb = CreateWindowExW(0, lb_cls.as_ptr(), title.as_ptr(), WS_CHILD, 10, 80, 180, 100, top, 102, 0, 0);
        let item0: Vec<u16> = "OSmund Alpha\0".encode_utf16().collect();
        let item1: Vec<u16> = "OSmund Beta\0".encode_utf16().collect();
        assert_eq!(SendMessageW(lb, 0x0180, 0, item0.as_ptr() as isize), 0);
        assert_eq!(SendMessageW(lb, 0x0180, 0, item1.as_ptr() as isize), 1);
        assert_eq!(SendMessageW(lb, 0x018B, 0, 0), 2);
        assert_eq!(SendMessageW(lb, 0x0186, 1, 0), 1);
        assert_eq!(SendMessageW(lb, 0x0188, 0, 0), 1);
        let mut lb_out = [0u16; 32];
        SendMessageW(lb, 0x0189, 1, lb_out.as_mut_ptr() as isize);
        assert_eq!(unsafe { read_utf16z(lb_out.as_ptr()) }, "OSmund Beta");

        // 4. Accelerator Table: Ctrl+S -> WM_COMMAND(cmd=9001)
        let accel = [AccelEntry { f_virt: 0x08 | 0x01 /* FCONTROL | FVIRTKEY */, _pad: 0, key: b'S' as u16, cmd: 9001 }];
        let hacc = gui_ext::CreateAcceleratorTableW(accel.as_ptr() as *const c_void, 1);
        inject_native_event(top, NativeWindowEvent::KeyModifiers { depressed: 0x04 /* Ctrl */, latched: 0, locked: 0 });
        let key_msg = Msg { hwnd: top, message: WM_KEYDOWN, wparam: b'S' as usize, ..Default::default() };
        assert_eq!(gui_ext::TranslateAcceleratorW(top, hacc, (&key_msg as *const Msg) as *const c_void), 1);
        assert_eq!(ACCEL_CMD.load(Ordering::SeqCst), 9001);
        inject_native_event(top, NativeWindowEvent::KeyModifiers { depressed: 0, latched: 0, locked: 0 });
        gui_ext::DestroyAcceleratorTable(hacc);

        // 5. Clipboard CF_UNICODETEXT roundtrip
        OpenClipboard(top);
        EmptyClipboard();
        let clip_in: Vec<u16> = "OSmund Clipboard OK\0".encode_utf16().collect();
        SetClipboardData(13, clip_in.as_ptr() as usize);
        assert_eq!(IsClipboardFormatAvailable(13), 1);
        let got = GetClipboardData(13);
        assert_ne!(got, 0);
        assert_eq!(unsafe { read_utf16z(got as *const u16) }, "OSmund Clipboard OK");
        EmptyClipboard();
        CloseClipboard();

        // 6. Real SetTimer -> WM_TIMER fires through PeekMessageW
        let tid = gui_ext::SetTimer(top, 77, 1, 0);
        assert_eq!(tid, 77);
        std::thread::sleep(std::time::Duration::from_millis(5));
        let mut tmsg = Msg::default();
        let mut saw_timer = false;
        while PeekMessageW(&mut tmsg, 0, 0, 0, 1) != 0 {
            if tmsg.message == WM_TIMER && tmsg.wparam == 77 {
                saw_timer = true;
            }
        }
        assert!(saw_timer, "expected WM_TIMER(77) to fire");
        assert_eq!(gui_ext::KillTimer(top, 77), 1);

        DestroyWindow(lb);
        DestroyWindow(chk);
        DestroyWindow(edit);
        DestroyWindow(top);
    }

    #[test]
    fn damage_region_coalesces_partial_invalidate_rect_and_flea_comdlg_returns_win_path() {
        let _guard = GUI_TEST_LOCK.lock().unwrap();
        let cls: Vec<u16> = "OsmundDamageTest\0".encode_utf16().collect();
        let wc = WndClassW {
            style: 0,
            _pad: 0,
            lpfn_wnd_proc: DefWindowProcW as *const () as usize,
            cb_cls_extra: 0,
            cb_wnd_extra: 0,
            h_instance: 0,
            h_icon: 0,
            h_cursor: 0,
            hbr_background: 0,
            lpsz_menu_name: std::ptr::null(),
            lpsz_class_name: cls.as_ptr(),
        };
        RegisterClassW(&wc);
        let title: Vec<u16> = "DamageTest\0".encode_utf16().collect();
        let top = CreateWindowExW(0, cls.as_ptr(), title.as_ptr(), 0x1000_0000, 0, 0, 640, 480, 0, 0, 0, 0);

        // Reset initial full-surface damage and push two partial invalidations.
        {
            let mut g = gui().lock().unwrap();
            g.windows.get_mut(&top).unwrap().damage =
                obuntu_win_platform::osmund_abi_core::damage::DamageRegion::empty();
        }
        let r1 = Rect { left: 10, top: 20, right: 110, bottom: 70 };
        let r2 = Rect { left: 200, top: 100, right: 260, bottom: 140 };
        assert_eq!(InvalidateRect(top, &r1, 0), 1);
        assert_eq!(InvalidateRect(top, &r2, 0), 1);
        {
            let g = gui().lock().unwrap();
            let d = g.windows.get(&top).unwrap().damage;
            assert!(!d.is_empty());
            assert_eq!(d.as_slice().len(), 2);
            assert_eq!(d.as_slice()[0].x, 10);
            assert_eq!(d.as_slice()[0].width, 100);
            assert_eq!(d.as_slice()[1].x, 200);
            assert_eq!(d.as_slice()[1].height, 40);
        }
        // Null rect upgrades to full-surface damage.
        assert_eq!(InvalidateRect(top, std::ptr::null(), 1), 1);
        {
            let g = gui().lock().unwrap();
            let d = g.windows.get(&top).unwrap().damage;
            assert_eq!(d.as_slice().len(), 1);
            assert_eq!(d.as_slice()[0].width, 640);
            assert_eq!(d.as_slice()[0].height, 480);
        }

        // Verify comdlg32.dll!GetOpenFileNameW via deterministic OSMUND_WIN_DIALOG_FILE override.
        std::env::set_var("OSMUND_WIN_DIALOG_FILE", "/tmp/osmund-demo/report.pdf");
        let mut file_buf = [0u16; 260];
        let mut ofn = gui_ext::OpenFileNameW {
            l_struct_size: std::mem::size_of::<gui_ext::OpenFileNameW>() as u32,
            hwnd_owner: top,
            lpstr_file: file_buf.as_mut_ptr(),
            n_max_file: file_buf.len() as u32,
            ..Default::default()
        };
        assert_eq!(gui_ext::GetOpenFileNameW(&mut ofn), 1);
        let picked = unsafe { read_utf16z(file_buf.as_ptr()) };
        assert_eq!(picked, r"Z:\tmp\osmund-demo\report.pdf");
        assert_eq!(ofn.n_file_offset, 19); // points to "report.pdf"
        assert_eq!(ofn.n_file_extension, 26); // points to "pdf"
        std::env::remove_var("OSMUND_WIN_DIALOG_FILE");

        // Verify Mobile wl_touch -> WM_POINTERDOWN/WM_LBUTTONDOWN + WM_POINTERUP/WM_LBUTTONUP dispatch.
        inject_native_event(top, NativeWindowEvent::Touch { id: 0, x: 42, y: 84, phase: TouchPhase::Down });
        inject_native_event(top, NativeWindowEvent::Touch { id: 0, x: 50, y: 90, phase: TouchPhase::Move });
        inject_native_event(top, NativeWindowEvent::Touch { id: 0, x: 0, y: 0, phase: TouchPhase::Up });
        let mut saw_pdown = false;
        let mut saw_ldown = false;
        let mut saw_pup = false;
        let mut m = Msg::default();
        while PeekMessageW(&mut m, 0, 0, 0, 1) != 0 {
            if m.message == 0x0246 { saw_pdown = true; }
            if m.message == WM_LBUTTONDOWN { saw_ldown = true; }
            if m.message == 0x0247 { saw_pup = true; }
        }
        assert!(saw_pdown && saw_ldown && saw_pup, "expected Mobile touch to emit WM_POINTER* and legacy WM_LBUTTON*");

        DestroyWindow(top);
    }
}

}
pub use __win_abi_impl::*;
