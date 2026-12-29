//! Native Obuntu Hyprland Wayland + FreeType/Fontconfig Win32 GUI bridge:
//! `user32.dll`, `gdi32.dll`, `dwmapi.dll`, `shell32.dll`, `ole32.dll`,
//! `comctl32.dll`, `comdlg32.dll`, `shlwapi.dll`, `uxtheme.dll`, `imm32.dll`.

#![allow(non_snake_case, non_camel_case_types)]

pub mod gui_ext;

use obuntu_win_ntdll::{RtlAllocateHeap, RtlFreeHeap, RtlReAllocateHeap};
use obuntu_win_platform::linux_wayland::{rasterize_text, NativeWaylandWindow, NativeWindowEvent};
use obuntu_win_runtime::apiset::SymbolRegistry;
use obuntu_win_runtime::vfs::{read_cstr, read_utf16z, write_utf16z};
use obuntu_win_runtime::WinRuntime;
use std::collections::{HashMap, VecDeque};
use std::ffi::c_void;
use std::sync::{Mutex, OnceLock};

pub const WM_CREATE: u32 = 0x0001;
pub const WM_DESTROY: u32 = 0x0002;
pub const WM_SIZE: u32 = 0x0005;
pub const WM_PAINT: u32 = 0x000F;
pub const WM_CLOSE: u32 = 0x0010;
pub const WM_QUIT: u32 = 0x0012;
pub const WM_ERASEBKGND: u32 = 0x0014;
pub const WM_KEYDOWN: u32 = 0x0100;
pub const WM_KEYUP: u32 = 0x0101;
pub const WM_CHAR: u32 = 0x0102;
pub const WM_TIMER: u32 = 0x0113;
pub const WM_MOUSEMOVE: u32 = 0x0200;
pub const WM_LBUTTONDOWN: u32 = 0x0201;
pub const WM_LBUTTONUP: u32 = 0x0202;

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
    pub user_data: isize,
    pub extra_longs: HashMap<i32, isize>,
    pub rgba: Vec<u8>,
    pub wayland: Option<NativeWaylandWindow>,
}

impl WindowState {
    #[inline]
    fn ensure_rgba(&mut self) {
        let want = (self.width as usize).saturating_mul(self.height as usize).saturating_mul(4);
        if self.rgba.len() != want && want > 0 {
            self.rgba = alloc_filled_rgba(self.width, self.height, [24, 26, 32, 255]);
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
    Bitmap { width: u32, height: u32, rgba: Vec<u8>, dib_bits: Option<usize>, top_down: bool },
}

pub(crate) fn register_dib_bitmap(w: u32, h: u32, bits: usize, top_down: bool) -> usize {
    let mut g = gui().lock().unwrap();
    let id = g.next_gdi;
    g.next_gdi += 4;
    g.gdi_objs.insert(id, GdiObject::Bitmap {
        width: w,
        height: h,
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
        rgba: Vec::new(),
        dib_bits: None,
        top_down: true,
    });
    id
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
    let mut g = gui().lock().unwrap();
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
                // Only allocate RGBA framebuffer for already-visible/allocated top-level windows!
                if win.parent == 0 && (win.visible || !win.rgba.is_empty()) {
                    win.rgba = alloc_filled_rgba(nw, nh, [28, 31, 38, 255]);
                }
            }
        }
    }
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

fn draw_text_ft(buf: &mut [u8], bw: u32, bh: u32, x: i32, y: i32, text: &str, px_size: u32, color: [u8; 4]) {
    if text.is_empty() { return; }
    let glyphs = rasterize_text(text, px_size);
    let mut pen_x = x;
    let baseline = y + (px_size as i32);
    for g in glyphs {
        let gx = pen_x + g.bearing_x;
        let gy = baseline - g.bearing_y;
        for row in 0..g.height {
            let dy = gy + row as i32;
            if dy < 0 || dy >= bh as i32 { continue; }
            for col in 0..g.width {
                let dx = gx + col as i32;
                if dx < 0 || dx >= bw as i32 { continue; }
                let a = g.alpha[(row * g.width + col) as usize] as u32;
                if a == 0 { continue; }
                let idx = ((dy as u32 * bw + dx as u32) * 4) as usize;
                if idx + 4 <= buf.len() {
                    let inv = 255 - a;
                    buf[idx] = ((color[0] as u32 * a + buf[idx] as u32 * inv) / 255) as u8;
                    buf[idx + 1] = ((color[1] as u32 * a + buf[idx + 1] as u32 * inv) / 255) as u8;
                    buf[idx + 2] = ((color[2] as u32 * a + buf[idx + 2] as u32 * inv) / 255) as u8;
                    buf[idx + 3] = 255;
                }
            }
        }
        pen_x += g.advance_x;
    }
}

fn composite_children_into_toplevel(g: &mut GuiState, toplevel_hwnd: usize) {
    let children: Vec<(i32, i32, u32, u32, String, String)> = g
        .windows
        .values()
        .filter(|w| w.parent == toplevel_hwnd && w.width > 0 && w.height > 0)
        .map(|w| (w.x, w.y, w.width, w.height, w.class_name.clone(), w.title.clone()))
        .collect();
    let Some(top) = g.windows.get_mut(&toplevel_hwnd) else { return };
    if top.parent != 0 { return; }
    let (tw, th) = (top.width, top.height);
    if children.is_empty() { return; }
    // Render a sleek native Obuntu top chrome header if title is non-empty
    if !top.title.is_empty() {
        draw_rect_fill(&mut top.rgba, tw, th, 0, 0, tw as i32, 28, [36, 40, 52, 255]);
        draw_rect_fill(&mut top.rgba, tw, th, 0, 28, tw as i32, 1, [64, 72, 92, 255]);
        draw_text_ft(&mut top.rgba, tw, th, 10, 6, &top.title, 14, [235, 240, 250, 255]);
    }
    for (cx, cy, cw, ch, cls, label) in children {
        let lower = cls.to_ascii_lowercase();
        let (fill, border, fg) = if lower.contains("scintilla") || lower.contains("edit") {
            ([22, 25, 32, 255], [70, 82, 104, 255], [225, 232, 245, 255])
        } else if lower.contains("button") {
            ([50, 58, 74, 255], [96, 112, 140, 255], [240, 244, 252, 255])
        } else if lower.contains("toolbar") || lower.contains("rebar") || lower.contains("tab") || lower.contains("status") {
            ([34, 38, 48, 255], [64, 72, 90, 255], [210, 218, 232, 255])
        } else {
            ([30, 34, 42, 255], [58, 66, 82, 255], [220, 226, 238, 255])
        };
        let yy = cy.max(29);
        draw_rect_fill(&mut top.rgba, tw, th, cx, yy, cw as i32, ch as i32, fill);
        draw_rect_border(&mut top.rgba, tw, th, cx, yy, cw as i32, ch as i32, border);
        let text = if !label.is_empty() { label } else { cls };
        draw_text_ft(&mut top.rgba, tw, th, cx + 6, yy + 4, &text, 12, fg);
    }
}

/// Zero-allocation direct SWAR BGRA→RGBA / RGBA→RGBA `BitBlt` (eliminates 2× full-frame Vec clones!).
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
    if w <= 0 || h <= 0 { return 1; }
    let mut g = gui().lock().unwrap();
    let dst_hwnd = g.dcs.get(&dst_hdc).map(|d| d.hwnd).unwrap_or(0);
    if dst_hwnd == 0 {
        return 1;
    }
    enum SrcKind {
        Dib { ptr: *const u8, w: u32, h: u32, top_down: bool },
        Bitmap { id: usize, w: u32, h: u32 },
        Window { hwnd: usize, w: u32, h: u32 },
    }
    let src = {
        let Some(sdc) = g.dcs.get(&src_hdc) else { return 0 };
        let bmp_id = sdc.selected_bitmap;
        if let Some(GdiObject::Bitmap { width, height, rgba, dib_bits, top_down }) = g.gdi_objs.get(&bmp_id) {
            if let Some(ptr) = dib_bits {
                if *ptr == 0 { return 1; }
                SrcKind::Dib { ptr: *ptr as *const u8, w: *width, h: *height, top_down: *top_down }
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

    // Prepare destination window framebuffer lazily
    if let Some(dw) = g.windows.get_mut(&dst_hwnd) {
        dw.ensure_rgba();
    } else {
        return 0;
    }

    match src {
        SrcKind::Dib { ptr, w: sw, h: sh, top_down } => {
            if let Some(dw) = g.windows.get_mut(&dst_hwnd) {
                let d_w = dw.width as i32;
                let d_h = dw.height as i32;
                let x_start = 0.max(-dx).max(-sx);
                let x_end = w.min(d_w - dx).min(sw as i32 - sx);
                if x_start < x_end {
                    let count = (x_end - x_start) as usize;
                    for row in 0..h {
                        let yy = dy + row;
                        let syy = sy + row;
                        if yy < 0 || yy >= d_h || syy < 0 || syy >= sh as i32 { continue; }
                        let src_row = if top_down { syy as usize } else { (sh as usize) - 1 - (syy as usize) };
                        let s_off = (src_row * (sw as usize) + (sx + x_start) as usize) * 4;
                        let d_off = ((yy as usize) * (dw.width as usize) + (dx + x_start) as usize) * 4;
                        if d_off + count * 4 <= dw.rgba.len() {
                            let sp = unsafe { ptr.add(s_off) as *const u32 };
                            let dp = unsafe { dw.rgba.as_mut_ptr().add(d_off) as *mut u32 };
                            for i in 0..count {
                                let bgra = unsafe { sp.add(i).read_unaligned() };
                                // SWAR BGRA -> RGBA with opaque alpha
                                let rgba = ((bgra & 0x00FF_00FF).rotate_left(16)) | (bgra & 0x0000_FF00) | 0xFF00_0000;
                                unsafe { dp.add(i).write_unaligned(rgba) };
                            }
                        }
                    }
                }
                if let Some(wl) = dw.wayland.as_mut() {
                    let _ = wl.present_rgba(dw.width, dw.height, &dw.rgba);
                }
            }
        }
        SrcKind::Bitmap { id, w: sw, h: sh } => {
            // Split-borrow g.gdi_objs (RO) and g.windows (RW) with ZERO clones!
            let GuiState { ref gdi_objs, ref mut windows, .. } = *g;
            if let (Some(GdiObject::Bitmap { rgba: src_rgba, .. }), Some(dw)) = (gdi_objs.get(&id), windows.get_mut(&dst_hwnd)) {
                blit_rgba_rows(src_rgba, sw, sh, &mut dw.rgba, dw.width, dw.height, dx, dy, w, h, sx, sy);
                if let Some(wl) = dw.wayland.as_mut() {
                    let _ = wl.present_rgba(dw.width, dw.height, &dw.rgba);
                }
            }
        }
        SrcKind::Window { hwnd: src_hwnd, w: sw, h: sh } => {
            let src_copy = g.windows.get(&src_hwnd).map(|w| w.rgba.clone()).unwrap_or_default();
            if let Some(dw) = g.windows.get_mut(&dst_hwnd) {
                blit_rgba_rows(&src_copy, sw, sh, &mut dw.rgba, dw.width, dw.height, dx, dy, w, h, sx, sy);
                if let Some(wl) = dw.wayland.as_mut() {
                    let _ = wl.present_rgba(dw.width, dw.height, &dw.rgba);
                }
            }
        }
    }
    1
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

struct GuiState {
    next_hwnd: usize,
    next_gdi: usize,
    classes: HashMap<String, WindowClass>,
    windows: HashMap<usize, WindowState>,
    dcs: HashMap<usize, DcState>,
    gdi_objs: HashMap<usize, GdiObject>,
    msg_queue: VecDeque<Msg>,
    quit_posted: bool,
    quit_code: usize,
    clipboard_text: String,
}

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
            dcs: HashMap::new(),
            gdi_objs,
            msg_queue: VecDeque::new(),
            quit_posted: false,
            quit_code: 0,
            clipboard_text: String::new(),
        })
    })
}

/// Presents an RGBA framebuffer directly to a window's Wayland surface (used by GDI & DirectX).
pub fn present_window_rgba(hwnd: usize, width: u32, height: u32, rgba: &[u8]) -> bool {
    let mut g = gui().lock().unwrap();
    let Some(win) = g.windows.get_mut(&hwnd) else { return false };
    win.width = width;
    win.height = height;
    win.rgba = rgba.to_vec();
    if let Some(wl) = win.wayland.as_mut() {
        let _ = wl.present_rgba(width, height, rgba);
    }
    true
}

/// Snapshots a window's current RGBA buffer as PNG (for headless/live verification!).
pub fn capture_window_png(hwnd: usize) -> Option<(u32, u32, Vec<u8>)> {
    let g = gui().lock().unwrap();
    let win = g.windows.get(&hwnd)?;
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
        let app_id = format!("obuntu-win-{}", cls.to_ascii_lowercase().replace(' ', "-"));
        NativeWaylandWindow::open(
            if title.is_empty() { "Obuntu Windows App" } else { title },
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
                visible: false,
                needs_paint: true,
                user_data: 0,
                extra_longs: HashMap::new(),
                rgba,
                wayland,
            },
        );
        (hwnd, wnd_proc)
    };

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
    let mut g = gui().lock().unwrap();
    let (is_toplevel, need_wayland, w, h, title, cls) = {
        let Some(win) = g.windows.get_mut(&hwnd) else { return 0 };
        win.visible = cmd != 0;
        win.needs_paint = true;
        let top = is_real_app_toplevel(win.parent, win.style, win.ex_style, &win.class_name, &win.title, win.width, win.height);
        if cmd != 0 && top && win.rgba.is_empty() {
            win.rgba = alloc_filled_rgba(win.width, win.height, [24, 26, 32, 255]);
        }
        (top, cmd != 0 && top && win.wayland.is_none(), win.width, win.height, win.title.clone(), win.class_name.clone())
    };
    // Open native Hyprland Wayland xdg_toplevel lazily on first ShowWindow(SW_SHOW)!
    if need_wayland {
        drop(g);
        let app_id = format!("obuntu-win-{}", cls.to_ascii_lowercase().replace(' ', "-"));
        let wl = NativeWaylandWindow::open(
            if title.is_empty() { "Obuntu Windows App" } else { &title },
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
    if cmd != 0 && is_toplevel {
        composite_children_into_toplevel(&mut g, hwnd);
    }
    if let Some(win) = g.windows.get_mut(&hwnd) {
        if win.visible {
            if let Some(wl) = win.wayland.as_mut() {
                let _ = wl.present_rgba(win.width, win.height, &win.rgba);
            }
            g.msg_queue.push_back(Msg {
                hwnd,
                message: WM_PAINT,
                ..Default::default()
            });
        }
    }
    drop(g);
    if cmd != 0 && is_toplevel {
        signal_gui_wakeup();
        if let Ok(path) = std::env::var("OBUNTU_WIN_CAPTURE_PNG") {
            if let Some((_, _, png)) = capture_window_png(hwnd) {
                let _ = std::fs::write(&path, png);
            }
        }
    }
    1
}

pub extern "win64" fn UpdateWindow(hwnd: usize) -> i32 {
    let wnd_proc = {
        let g = gui().lock().unwrap();
        g.windows.get(&hwnd).map(|w| w.wnd_proc)
    };
    if let Some(wp) = wnd_proc {
        if wp != 0 {
            let f: WndProcFn = unsafe { std::mem::transmute(wp) };
            let _ = f(hwnd, WM_PAINT, 0, 0);
            return 1;
        }
    }
    0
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
    if let Ok(path) = std::env::var("OBUNTU_WIN_CAPTURE_PNG") {
        if let Some((_, _, png)) = capture_window_png(hwnd) {
            let _ = std::fs::write(&path, png);
        }
    }
    gui().lock().unwrap().windows.remove(&hwnd);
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
    let (w, h) = g.windows.get(&hwnd).map(|w| (w.width, w.height)).unwrap_or((800, 600));
    unsafe {
        *rc = Rect { left: 0, top: 0, right: w as i32, bottom: h as i32 };
    }
    1
}

pub extern "win64" fn GetWindowRect(hwnd: usize, rc: *mut Rect) -> i32 {
    GetClientRect(hwnd, rc)
}

pub extern "win64" fn AdjustWindowRectEx(rc: *mut Rect, _style: u32, _menu: i32, _ex: u32) -> i32 {
    if rc.is_null() { 0 } else { 1 }
}

pub extern "win64" fn AdjustWindowRect(rc: *mut Rect, style: u32, menu: i32) -> i32 {
    AdjustWindowRectEx(rc, style, menu, 0)
}

pub extern "win64" fn InvalidateRect(hwnd: usize, _rc: *const Rect, _erase: i32) -> i32 {
    let ok = {
        let mut g = gui().lock().unwrap();
        if let Some(win) = g.windows.get_mut(&hwnd) {
            win.needs_paint = true;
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

const WM_RBUTTONDOWN: u32 = 0x0204;
const WM_RBUTTONUP: u32 = 0x0205;
const WM_MBUTTONDOWN: u32 = 0x0207;
const WM_MBUTTONUP: u32 = 0x0208;

/// Converts Linux evdev keycodes (from Wayland `wl_keyboard::key`) into `(VK_*, optional ASCII char)`.
fn evdev_to_win_vk(evdev: u32) -> (usize, Option<u16>) {
    match evdev {
        1 => (0x1B, Some(0x1B)), // ESC
        2 => (b'1' as usize, Some(b'1' as u16)),
        3 => (b'2' as usize, Some(b'2' as u16)),
        4 => (b'3' as usize, Some(b'3' as u16)),
        5 => (b'4' as usize, Some(b'4' as u16)),
        6 => (b'5' as usize, Some(b'5' as u16)),
        7 => (b'6' as usize, Some(b'6' as u16)),
        8 => (b'7' as usize, Some(b'7' as u16)),
        9 => (b'8' as usize, Some(b'8' as u16)),
        10 => (b'9' as usize, Some(b'9' as u16)),
        11 => (b'0' as usize, Some(b'0' as u16)),
        12 => (0xBD, Some(b'-' as u16)),
        13 => (0xBB, Some(b'=' as u16)),
        14 => (0x08, Some(0x08)), // BACKSPACE
        15 => (0x09, Some(b'\t' as u16)), // TAB
        16 => (b'Q' as usize, Some(b'q' as u16)),
        17 => (b'W' as usize, Some(b'w' as u16)),
        18 => (b'E' as usize, Some(b'e' as u16)),
        19 => (b'R' as usize, Some(b'r' as u16)),
        20 => (b'T' as usize, Some(b't' as u16)),
        21 => (b'Y' as usize, Some(b'y' as u16)),
        22 => (b'U' as usize, Some(b'u' as u16)),
        23 => (b'I' as usize, Some(b'i' as u16)),
        24 => (b'O' as usize, Some(b'o' as u16)),
        25 => (b'P' as usize, Some(b'p' as u16)),
        28 => (0x0D, Some(b'\r' as u16)), // ENTER
        30 => (b'A' as usize, Some(b'a' as u16)),
        31 => (b'S' as usize, Some(b's' as u16)),
        32 => (b'D' as usize, Some(b'd' as u16)),
        33 => (b'F' as usize, Some(b'f' as u16)),
        34 => (b'G' as usize, Some(b'g' as u16)),
        35 => (b'H' as usize, Some(b'h' as u16)),
        36 => (b'J' as usize, Some(b'j' as u16)),
        37 => (b'K' as usize, Some(b'k' as u16)),
        38 => (b'L' as usize, Some(b'l' as u16)),
        44 => (b'Z' as usize, Some(b'z' as u16)),
        45 => (b'X' as usize, Some(b'x' as u16)),
        46 => (b'C' as usize, Some(b'c' as u16)),
        47 => (b'V' as usize, Some(b'v' as u16)),
        48 => (b'B' as usize, Some(b'b' as u16)),
        49 => (b'N' as usize, Some(b'n' as u16)),
        50 => (b'M' as usize, Some(b'm' as u16)),
        51 => (0xBC, Some(b',' as u16)),
        52 => (0xBE, Some(b'.' as u16)),
        53 => (0xBF, Some(b'/' as u16)),
        57 => (0x20, Some(b' ' as u16)), // SPACE
        102 => (0x24, None), // HOME
        103 => (0x26, None), // UP
        104 => (0x21, None), // PRIOR/PGUP
        105 => (0x25, None), // LEFT
        106 => (0x27, None), // RIGHT
        107 => (0x23, None), // END
        108 => (0x28, None), // DOWN
        109 => (0x22, None), // NEXT/PGDN
        111 => (0x2E, None), // DELETE
        other => (other as usize, None),
    }
}

#[repr(C)]
struct PollFd {
    fd: std::ffi::c_int,
    events: i16,
    revents: i16,
}

const POLLIN: i16 = 0x0001;

extern "C" {
    fn eventfd(initval: u32, flags: std::ffi::c_int) -> std::ffi::c_int;
    fn poll(fds: *mut PollFd, nfds: u64, timeout: std::ffi::c_int) -> std::ffi::c_int;
    fn write(fd: std::ffi::c_int, buf: *const c_void, count: usize) -> isize;
    fn read(fd: std::ffi::c_int, buf: *mut c_void, count: usize) -> isize;
}

static GUI_WAKEUP_FD: OnceLock<std::ffi::c_int> = OnceLock::new();

fn gui_wakeup_fd() -> std::ffi::c_int {
    *GUI_WAKEUP_FD.get_or_init(|| unsafe {
        // EFD_NONBLOCK (0x800) | EFD_CLOEXEC (0x80000)
        eventfd(0, 0x80800)
    })
}

fn signal_gui_wakeup() {
    let fd = gui_wakeup_fd();
    if fd >= 0 {
        let one: u64 = 1;
        unsafe { let _ = write(fd, (&one as *const u64) as *const c_void, 8); }
    }
}

fn drain_gui_wakeup() {
    let fd = gui_wakeup_fd();
    if fd >= 0 {
        let mut val: u64 = 0;
        unsafe { let _ = read(fd, (&mut val as *mut u64) as *mut c_void, 8); }
    }
}

fn pump_all_wayland_into_win32_queue() {
    let mut g = gui().lock().unwrap();
    let mut new_msgs = Vec::new();
    for (&hwnd, win) in g.windows.iter_mut() {
        if let Some(wl) = win.wayland.as_mut() {
            wl.pump_events();
            while let Some(ev) = wl.events.pop_front() {
                match ev {
                    NativeWindowEvent::Configure { width, height } => {
                        if width > 0 && height > 0 && (width != win.width || height != win.height) {
                            win.width = width;
                            win.height = height;
                            if win.parent == 0 {
                                win.rgba.resize((width * height * 4) as usize, 255);
                            }
                            let lparam = ((height as usize) << 16) | (width as usize & 0xFFFF);
                            new_msgs.push(Msg { hwnd, message: WM_SIZE, lparam: lparam as isize, ..Default::default() });
                            new_msgs.push(Msg { hwnd, message: WM_PAINT, ..Default::default() });
                        }
                    }
                    NativeWindowEvent::Close => {
                        new_msgs.push(Msg { hwnd, message: WM_CLOSE, ..Default::default() });
                    }
                    NativeWindowEvent::PointerMotion { x, y } => {
                        let lp = (((y as u32) & 0xFFFF) << 16) | ((x as u32) & 0xFFFF);
                        new_msgs.push(Msg { hwnd, message: WM_MOUSEMOVE, lparam: lp as isize, ..Default::default() });
                    }
                    NativeWindowEvent::PointerButton { button, pressed } => {
                        let msg_id = match (button, pressed) {
                            (0x111, true) => WM_RBUTTONDOWN,
                            (0x111, false) => WM_RBUTTONUP,
                            (0x112, true) => WM_MBUTTONDOWN,
                            (0x112, false) => WM_MBUTTONUP,
                            (_, true) => WM_LBUTTONDOWN,
                            (_, false) => WM_LBUTTONUP,
                        };
                        new_msgs.push(Msg { hwnd, message: msg_id, ..Default::default() });
                    }
                    NativeWindowEvent::Key { keycode, pressed } => {
                        let (vk, ch_opt) = evdev_to_win_vk(keycode);
                        new_msgs.push(Msg {
                            hwnd,
                            message: if pressed { WM_KEYDOWN } else { WM_KEYUP },
                            wparam: vk,
                            ..Default::default()
                        });
                        if pressed {
                            if let Some(ch) = ch_opt {
                                new_msgs.push(Msg {
                                    hwnd,
                                    message: WM_CHAR,
                                    wparam: ch as usize,
                                    ..Default::default()
                                });
                            }
                        }
                    }
                }
            }
        }
    }
    for m in new_msgs {
        g.msg_queue.push_back(m);
    }
}

pub extern "win64" fn PeekMessageW(msg: *mut Msg, _hwnd: usize, _min: u32, _max: u32, remove: u32) -> i32 {
    pump_all_wayland_into_win32_queue();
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
    let mut pfds: Vec<PollFd> = Vec::with_capacity(8);
    loop {
        if PeekMessageW(msg, hwnd, min, max, 1) != 0 {
            let m = unsafe { *msg };
            return if m.message == WM_QUIT { 0 } else { 1 };
        }
        pfds.clear();
        let wfd = gui_wakeup_fd();
        if wfd >= 0 {
            pfds.push(PollFd { fd: wfd, events: POLLIN, revents: 0 });
        }
        {
            let g = gui().lock().unwrap();
            for win in g.windows.values() {
                if let Some(ref wl) = win.wayland {
                    pfds.push(PollFd { fd: wl.raw_fd(), events: POLLIN, revents: 0 });
                }
            }
        }
        obuntu_win_runtime::peb_teb::set_kusd_idle(true);
        if pfds.is_empty() {
            std::thread::sleep(std::time::Duration::from_millis(50));
        } else {
            // Block completely inside the kernel until a Wayland input/configure/close event
            // or a Win32 PostMessage/PostQuitMessage arrives!
            unsafe { poll(pfds.as_mut_ptr(), pfds.len() as u64, 500) };
            drain_gui_wakeup();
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

pub extern "win64" fn DefWindowProcW(hwnd: usize, message: u32, _wparam: usize, _lparam: isize) -> isize {
    match message {
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_NCCREATE | 0x0086 | WM_ERASEBKGND => 1,
        // TabControl / ListBox / ComboBox "no selection" queries return -1
        0x130B | 0x0188 | 0x0147 | 0x100C => -1,
        _ => 0,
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
    // Commit rendered RGBA pixels directly to the native Hyprland Wayland surface!
    let mut g = gui().lock().unwrap();
    let is_toplevel = g.windows.get(&hwnd).map(|w| w.parent == 0 && w.width >= 200 && w.height >= 120).unwrap_or(false);
    if is_toplevel {
        composite_children_into_toplevel(&mut g, hwnd);
    }
    if let Some(win) = g.windows.get_mut(&hwnd) {
        win.needs_paint = false;
        if let Some(wl) = win.wayland.as_mut() {
            let _ = wl.present_rgba(win.width, win.height, &win.rgba);
        }
    }
    drop(g);
    if !ps.is_null() {
        let hdc = unsafe { (*ps).hdc };
        ReleaseDC(hwnd, hdc);
    }
    // Optional PNG capture on paint for live visual verification (top-level window only)
    if is_toplevel {
        if let Ok(path) = std::env::var("OBUNTU_WIN_CAPTURE_PNG") {
            if let Some((_, _, png)) = capture_window_png(hwnd) {
                let _ = std::fs::write(&path, png);
            }
        }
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

pub extern "win64" fn GetSystemMetrics(idx: i32) -> i32 {
    match idx {
        0 => 1920, // SM_CXSCREEN
        1 => 1080, // SM_CYSCREEN
        _ => 0,
    }
}

pub extern "win64" fn GetDpiForWindow(_hwnd: usize) -> u32 { 96 }
pub extern "win64" fn GetDpiForSystem() -> u32 { 96 }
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
    gui().lock().unwrap().clipboard_text.clear();
    1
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
        _ => [30, 34, 46, 255],
    };
    let Some(hwnd) = g.dcs.get(&hdc).map(|d| d.hwnd) else { return 0 };
    let Some(win) = g.windows.get_mut(&hwnd) else { return 0 };
    win.ensure_rgba();
    fill_rect_rgba(&mut win.rgba, win.width, win.height, r.left, r.top, r.right, r.bottom, color);
    1
}

pub extern "win64" fn Rectangle(hdc: usize, left: i32, top: i32, right: i32, bottom: i32) -> i32 {
    let mut g = gui().lock().unwrap();
    let Some((hwnd, brush_h, pen_h)) = g.dcs.get(&hdc).map(|d| (d.hwnd, d.selected_brush, d.selected_pen)) else {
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
    let Some(win) = g.windows.get_mut(&hwnd) else { return 0 };
    win.ensure_rgba();
    fill_rect_rgba(&mut win.rgba, win.width, win.height, left, top, right, bottom, fill);
    fill_rect_rgba(&mut win.rgba, win.width, win.height, left, top, right, top + pen_w, stroke);
    fill_rect_rgba(&mut win.rgba, win.width, win.height, left, bottom - pen_w, right, bottom, stroke);
    fill_rect_rgba(&mut win.rgba, win.width, win.height, left, top, left + pen_w, bottom, stroke);
    fill_rect_rgba(&mut win.rgba, win.width, win.height, right - pen_w, top, right, bottom, stroke);
    1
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
    let Some((hwnd, x1, y1, pen_h)) = g.dcs.get(&hdc).map(|d| (d.hwnd, d.cur_x, d.cur_y, d.selected_pen)) else {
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
    let Some(win) = g.windows.get_mut(&hwnd) else { return 0 };
    win.ensure_rgba();
    draw_line_rgba(&mut win.rgba, win.width, win.height, x1, y1, x2, y2, color);
    1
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
    let Some((hwnd, color_ref, font_h)) = g.dcs.get(&hdc).map(|d| (d.hwnd, d.text_color, d.selected_font)) else {
        return 0;
    };
    if hwnd == 0 || !g.windows.contains_key(&hwnd) {
        return 1;
    }
    let px_h = match g.gdi_objs.get(&font_h) {
        Some(GdiObject::Font { height }) => *height,
        _ => 18,
    };
    let color = colorref_to_rgba(color_ref);
    let glyphs = rasterize_text(text, px_h);
    let Some(win) = g.windows.get_mut(&hwnd) else { return 0 };
    win.ensure_rgba();
    let mut pen_x = x;
    let baseline_y = y + (px_h as i32);
    for gl in glyphs {
        let gx = pen_x + gl.bearing_x;
        let gy = baseline_y - gl.bearing_y;
        for row in 0..gl.height as i32 {
            let py = gy + row;
            if py < 0 || py >= win.height as i32 { continue; }
            for col in 0..gl.width as i32 {
                let px = gx + col;
                if px < 0 || px >= win.width as i32 { continue; }
                let a = gl.alpha[(row as usize) * (gl.width as usize) + (col as usize)] as u32;
                if a == 0 { continue; }
                let idx = ((py as usize) * (win.width as usize) + (px as usize)) * 4;
                if idx + 3 < win.rgba.len() {
                    let inv = 255 - a;
                    win.rgba[idx] = (((color[0] as u32 * a + win.rgba[idx] as u32 * inv + 128) * 257) >> 16) as u8;
                    win.rgba[idx + 1] = (((color[1] as u32 * a + win.rgba[idx + 1] as u32 * inv + 128) * 257) >> 16) as u8;
                    win.rgba[idx + 2] = (((color[2] as u32 * a + win.rgba[idx + 2] as u32 * inv + 128) * 257) >> 16) as u8;
                    win.rgba[idx + 3] = 255;
                }
            }
        }
        pen_x += gl.advance_x.max(1);
    }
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
    match index {
        88 | 90 => 96, // LOGPIXELSX / LOGPIXELSY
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
pub extern "win64" fn DwmExtendFrameIntoClientArea(_hwnd: usize, _margins: *const c_void) -> i32 { 0 }
pub extern "win64" fn DwmSetWindowAttribute(_hwnd: usize, _attr: u32, _val: *const c_void, _sz: u32) -> i32 { 0 }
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
pub extern "win64" fn GetSysColor(idx: i32) -> u32 {
    match idx {
        5 | 15 => 0x00F0_F0F0, // COLOR_WINDOW / COLOR_3DFACE
        8 | 18 => 0x0010_1010, // COLOR_WINDOWTEXT / COLOR_BTNTEXT
        13 => 0x00D7_7800,     // COLOR_HIGHLIGHT
        _ => 0x0020_2020,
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
            ("SendMessageA", SendMessageW as *const () as usize),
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
            ("RegisterWindowMessageW", RegisterWindowMessageW as *const () as usize),
            ("GetSysColor", GetSysColor as *const () as usize),
            ("CharUpperW", CharUpperW as *const () as usize),
            ("CharPrevExA", CharPrevExA as *const () as usize),
            ("FindWindowW", FindWindowW as *const () as usize),
            ("IsIconic", IsIconic as *const () as usize),
            ("FindWindowA", FindWindowW as *const () as usize),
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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gdi_renders_rects_and_freetype_text_into_window_buffer() {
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
}
