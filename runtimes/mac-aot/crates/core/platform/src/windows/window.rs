//! Native Windows `HostWindow`: Win32 `CreateWindowExW`, DWM dark mode & backdrop
//! (`dwmapi.dll`), DirectComposition probe (`dcomp.dll`), per-monitor DPI (`EnumDisplayMonitors`),
//! native Win32 clipboard, OLE/Shell file drop (`WM_DROPFILES`), IMM32 IME composition rect,
//! native cursors, and GDI `StretchDIBits` software fallback alongside zero-copy `HWND` Vulkan handles.

#![allow(non_snake_case, non_camel_case_types)]

use crate::spec::{from_wide, to_wide, IID_IDCOMPOSITION_DEVICE};
use super::win32_ffi::{
    get_proc, load_dll, GetModuleHandleW, ATOM, BOOL, DWORD, HBRUSH, HCURSOR, HDC, HGLOBAL, HICON,
    HINSTANCE, HMENU, HMONITOR, HRESULT, HWND, LONG, LPARAM, LRESULT, UINT, WPARAM,
};
use crate::{
    CursorShape, HostDisplay, HostWindow, ImeRect, KeyModifiers, MouseButton, NativeWindowHandle,
    WindowDesc, WindowEvent, WindowHandle,
};
use std::collections::HashMap;
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, Once, OnceLock};

const WS_OVERLAPPEDWINDOW: DWORD = 0x00CF_0000;
const WS_POPUP: DWORD = 0x8000_0000;
const WS_VISIBLE: DWORD = 0x1000_0000;
const WS_THICKFRAME: DWORD = 0x0004_0000;
const WS_MAXIMIZEBOX: DWORD = 0x0001_0000;
const WS_EX_APPWINDOW: DWORD = 0x0004_0000;
const WS_EX_ACCEPTFILES: DWORD = 0x0000_0010;
const CW_USEDEFAULT: i32 = i32::MIN;
const SW_HIDE: i32 = 0;
const SW_SHOW: i32 = 5;
const SWP_NOZORDER: UINT = 0x0004;
const PM_REMOVE: UINT = 0x0001;
const CF_UNICODETEXT: UINT = 13;
const GMEM_MOVEABLE: UINT = 0x0002;
const DIB_RGB_COLORS: UINT = 0;
const SRCCOPY: DWORD = 0x00CC_0020;
const CFS_POINT: DWORD = 0x0002;
const DWMWA_USE_IMMERSIVE_DARK_MODE: DWORD = 20;

const WM_CLOSE: UINT = 0x0010;
const WM_SIZE: UINT = 0x0005;
const WM_MOVE: UINT = 0x0003;
const WM_SETFOCUS: UINT = 0x0007;
const WM_KILLFOCUS: UINT = 0x0008;
const WM_PAINT: UINT = 0x000F;
const WM_KEYDOWN: UINT = 0x0100;
const WM_KEYUP: UINT = 0x0101;
const WM_CHAR: UINT = 0x0102;
const WM_MOUSEMOVE: UINT = 0x0200;
const WM_LBUTTONDOWN: UINT = 0x0201;
const WM_LBUTTONUP: UINT = 0x0202;
const WM_RBUTTONDOWN: UINT = 0x0204;
const WM_RBUTTONUP: UINT = 0x0205;
const WM_MBUTTONDOWN: UINT = 0x0207;
const WM_MBUTTONUP: UINT = 0x0208;
const WM_MOUSEWHEEL: UINT = 0x020A;
const WM_DROPFILES: UINT = 0x0233;
const VK_SHIFT: i32 = 0x10;
const VK_CONTROL: i32 = 0x11;
const VK_MENU: i32 = 0x12;
const VK_LWIN: i32 = 0x5B;

const IDC_ARROW: usize = 32512;
const IDC_IBEAM: usize = 32513;
const IDC_CROSS: usize = 32515;
const IDC_SIZENWSE: usize = 32642;
const IDC_SIZENESW: usize = 32643;
const IDC_SIZEWE: usize = 32644;
const IDC_SIZENS: usize = 32645;
const IDC_SIZEALL: usize = 32646;
const IDC_NO: usize = 32648;
const IDC_HAND: usize = 32649;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct POINT {
    x: LONG,
    y: LONG,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct RECT {
    left: LONG,
    top: LONG,
    right: LONG,
    bottom: LONG,
}

#[repr(C)]
struct MONITORINFOEXW {
    cbSize: DWORD,
    rcMonitor: RECT,
    rcWork: RECT,
    dwFlags: DWORD,
    szDevice: [u16; 32],
}

#[repr(C)]
struct WNDCLASSEXW {
    cbSize: UINT,
    style: UINT,
    lpfnWndProc: unsafe extern "system" fn(HWND, UINT, WPARAM, LPARAM) -> LRESULT,
    cbClsExtra: i32,
    cbWndExtra: i32,
    hInstance: HINSTANCE,
    hIcon: HICON,
    hCursor: HCURSOR,
    hbrBackground: HBRUSH,
    lpszMenuName: *const u16,
    lpszClassName: *const u16,
    hIconSm: HICON,
}

#[repr(C)]
#[derive(Default)]
struct MSG {
    hwnd: usize,
    message: UINT,
    wParam: WPARAM,
    lParam: LPARAM,
    time: DWORD,
    pt: POINT,
}

#[repr(C)]
struct COMPOSITIONFORM {
    dwStyle: DWORD,
    ptCurrentPos: POINT,
    rcArea: RECT,
}

#[repr(C)]
struct BITMAPINFOHEADER {
    biSize: DWORD,
    biWidth: LONG,
    biHeight: LONG,
    biPlanes: u16,
    biBitCount: u16,
    biCompression: DWORD,
    biSizeImage: DWORD,
    biXPelsPerMeter: LONG,
    biYPelsPerMeter: LONG,
    biClrUsed: DWORD,
    biClrImportant: DWORD,
}

#[repr(C)]
struct BITMAPINFO {
    bmiHeader: BITMAPINFOHEADER,
    bmiColors: [DWORD; 1],
}

#[link(name = "user32")]
unsafe extern "system" {
    fn RegisterClassExW(lpwcx: *const WNDCLASSEXW) -> ATOM;
    fn CreateWindowExW(
        dwExStyle: DWORD,
        lpClassName: *const u16,
        lpWindowName: *const u16,
        dwStyle: DWORD,
        X: i32,
        Y: i32,
        nWidth: i32,
        nHeight: i32,
        hWndParent: HWND,
        hMenu: HMENU,
        hInstance: HINSTANCE,
        lpParam: *mut c_void,
    ) -> HWND;
    fn DestroyWindow(hWnd: HWND) -> BOOL;
    fn DefWindowProcW(hWnd: HWND, Msg: UINT, wParam: WPARAM, lParam: LPARAM) -> LRESULT;
    fn SetWindowTextW(hWnd: HWND, lpString: *const u16) -> BOOL;
    fn SetWindowPos(hWnd: HWND, hWndInsertAfter: HWND, X: i32, Y: i32, cx: i32, cy: i32, uFlags: UINT) -> BOOL;
    fn ShowWindow(hWnd: HWND, nCmdShow: i32) -> BOOL;
    fn SetForegroundWindow(hWnd: HWND) -> BOOL;
    fn LoadCursorW(hInstance: HINSTANCE, lpCursorName: *const u16) -> HCURSOR;
    fn SetCursor(hCursor: HCURSOR) -> HCURSOR;
    fn PeekMessageW(lpMsg: *mut MSG, hWnd: HWND, wMsgFilterMin: UINT, wMsgFilterMax: UINT, wRemoveMsg: UINT) -> BOOL;
    fn TranslateMessage(lpMsg: *const MSG) -> BOOL;
    fn DispatchMessageW(lpMsg: *const MSG) -> LRESULT;
    fn GetKeyState(nVirtKey: i32) -> i16;
    fn EnumDisplayMonitors(
        hdc: HDC,
        lprcClip: *const RECT,
        lpfnEnum: unsafe extern "system" fn(HMONITOR, HDC, *mut RECT, LPARAM) -> BOOL,
        dwData: LPARAM,
    ) -> BOOL;
    fn GetMonitorInfoW(hMonitor: HMONITOR, lpmi: *mut MONITORINFOEXW) -> BOOL;
    fn GetDC(hWnd: HWND) -> HDC;
    fn ReleaseDC(hWnd: HWND, hDC: HDC) -> i32;
    fn OpenClipboard(hWndNewOwner: HWND) -> BOOL;
    fn CloseClipboard() -> BOOL;
    fn EmptyClipboard() -> BOOL;
    fn GetClipboardData(uFormat: UINT) -> *mut c_void;
    fn SetClipboardData(uFormat: UINT, hMem: *mut c_void) -> *mut c_void;
    fn RegisterClipboardFormatW(lpszFormat: *const u16) -> UINT;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GlobalAlloc(uFlags: UINT, dwBytes: usize) -> HGLOBAL;
    fn GlobalLock(hMem: HGLOBAL) -> *mut c_void;
    fn GlobalUnlock(hMem: HGLOBAL) -> BOOL;
    fn GlobalSize(hMem: HGLOBAL) -> usize;
}

#[link(name = "gdi32")]
unsafe extern "system" {
    fn StretchDIBits(
        hdc: HDC,
        xDest: i32,
        yDest: i32,
        DestWidth: i32,
        DestHeight: i32,
        xSrc: i32,
        ySrc: i32,
        SrcWidth: i32,
        SrcHeight: i32,
        lpBits: *const c_void,
        lpbmi: *const BITMAPINFO,
        iUsage: UINT,
        rop: DWORD,
    ) -> i32;
}

static EVENT_QUEUE: OnceLock<Mutex<Vec<WindowEvent>>> = OnceLock::new();
static HWND_TO_HANDLE: OnceLock<Mutex<HashMap<usize, WindowHandle>>> = OnceLock::new();
static CLASS_REGISTERED: Once = Once::new();

fn event_queue() -> &'static Mutex<Vec<WindowEvent>> {
    EVENT_QUEUE.get_or_init(|| Mutex::new(Vec::new()))
}

fn hwnd_map() -> &'static Mutex<HashMap<usize, WindowHandle>> {
    HWND_TO_HANDLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn current_modifiers() -> KeyModifiers {
    unsafe {
        KeyModifiers {
            shift: (GetKeyState(VK_SHIFT) as u16 & 0x8000) != 0,
            ctrl: (GetKeyState(VK_CONTROL) as u16 & 0x8000) != 0,
            alt: (GetKeyState(VK_MENU) as u16 & 0x8000) != 0,
            meta: (GetKeyState(VK_LWIN) as u16 & 0x8000) != 0,
        }
    }
}

fn dpi_scale_for_hwnd(hwnd: HWND) -> f64 {
    if let Some(u32_dll) = load_dll("user32.dll") {
        if let Some(p) = get_proc(u32_dll, "GetDpiForWindow") {
            let f: unsafe extern "system" fn(HWND) -> UINT = unsafe { std::mem::transmute(p) };
            let dpi = unsafe { f(hwnd) };
            if dpi >= 96 {
                return dpi as f64 / 96.0;
            }
        }
    }
    1.0
}

unsafe extern "system" fn obuntu_wnd_proc(hwnd: HWND, msg: UINT, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let win = hwnd_map().lock().unwrap_or_else(|e| e.into_inner()).get(&(hwnd as usize)).copied();
    if let Some(window) = win {
        let lo_i16 = (lparam as u32 & 0xFFFF) as i16;
        let hi_i16 = ((lparam as u32 >> 16) & 0xFFFF) as i16;
        let push = |ev: WindowEvent| {
            event_queue().lock().unwrap_or_else(|e| e.into_inner()).push(ev);
        };
        match msg {
            WM_CLOSE => {
                push(WindowEvent::CloseRequested(window));
                return 0;
            }
            WM_SIZE => {
                let w = (lparam as u32) & 0xFFFF;
                let h = ((lparam as u32) >> 16) & 0xFFFF;
                push(WindowEvent::Resized { window, width: w, height: h, scale_factor: dpi_scale_for_hwnd(hwnd) });
            }
            WM_MOVE => {
                push(WindowEvent::Moved { window, x: lo_i16 as i32, y: hi_i16 as i32 });
            }
            WM_SETFOCUS => push(WindowEvent::Focused { window, focused: true }),
            WM_KILLFOCUS => push(WindowEvent::Focused { window, focused: false }),
            WM_PAINT => push(WindowEvent::RedrawRequested(window)),
            WM_KEYDOWN | WM_KEYUP => {
                let pressed = msg == WM_KEYDOWN;
                let repeat = pressed && ((lparam >> 30) & 1) != 0;
                push(WindowEvent::Key {
                    window,
                    keycode: wparam as u32,
                    pressed,
                    repeat,
                    modifiers: current_modifiers(),
                });
            }
            WM_CHAR => {
                if let Some(ch) = char::from_u32(wparam as u32) {
                    if !ch.is_control() {
                        push(WindowEvent::TextInput { window, text: ch.to_string() });
                    }
                }
            }
            WM_MOUSEMOVE => {
                push(WindowEvent::MouseMove {
                    window,
                    x: lo_i16 as f64,
                    y: hi_i16 as f64,
                    modifiers: current_modifiers(),
                });
            }
            WM_LBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONUP | WM_MBUTTONDOWN | WM_MBUTTONUP => {
                let (button, pressed) = match msg {
                    WM_LBUTTONDOWN => (MouseButton::Left, true),
                    WM_LBUTTONUP => (MouseButton::Left, false),
                    WM_RBUTTONDOWN => (MouseButton::Right, true),
                    WM_RBUTTONUP => (MouseButton::Right, false),
                    WM_MBUTTONDOWN => (MouseButton::Middle, true),
                    _ => (MouseButton::Middle, false),
                };
                push(WindowEvent::MouseButton {
                    window,
                    button,
                    pressed,
                    x: lo_i16 as f64,
                    y: hi_i16 as f64,
                    modifiers: current_modifiers(),
                });
            }
            WM_MOUSEWHEEL => {
                let delta = ((wparam >> 16) as u16 as i16) as f64 / 120.0;
                push(WindowEvent::MouseWheel {
                    window,
                    dx: 0.0,
                    dy: delta,
                    precise: false,
                    modifiers: current_modifiers(),
                });
            }
            WM_DROPFILES => {
                if let Some(shell) = load_dll("shell32.dll") {
                    if let (Some(q_fn), Some(fin_fn)) =
                        (get_proc(shell, "DragQueryFileW"), get_proc(shell, "DragFinish"))
                    {
                        let query: unsafe extern "system" fn(*mut c_void, UINT, *mut u16, UINT) -> UINT =
                            unsafe { std::mem::transmute(q_fn) };
                        let finish: unsafe extern "system" fn(*mut c_void) =
                            unsafe { std::mem::transmute(fin_fn) };
                        let hdrop = wparam as *mut c_void;
                        let count = unsafe { query(hdrop, u32::MAX, std::ptr::null_mut(), 0) };
                        let mut paths = Vec::with_capacity(count as usize);
                        for i in 0..count {
                            let len = unsafe { query(hdrop, i, std::ptr::null_mut(), 0) };
                            let mut buf = vec![0u16; (len + 1) as usize];
                            unsafe { query(hdrop, i, buf.as_mut_ptr(), len + 1) };
                            paths.push(PathBuf::from(from_wide(&buf)));
                        }
                        unsafe { finish(hdrop) };
                        if !paths.is_empty() {
                            push(WindowEvent::FilesDropped { window, paths });
                        }
                    }
                }
                return 0;
            }
            _ => {}
        }
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

unsafe extern "system" fn enum_monitor_cb(
    hmon: HMONITOR,
    _hdc: HDC,
    _rc: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    let out = unsafe { &mut *(lparam as *mut Vec<HostDisplay>) };
    let mut mi: MONITORINFOEXW = unsafe { std::mem::zeroed() };
    mi.cbSize = std::mem::size_of::<MONITORINFOEXW>() as DWORD;
    if unsafe { GetMonitorInfoW(hmon, &mut mi) } != 0 {
        let mut scale = 1.0;
        if let Some(shcore) = load_dll("shcore.dll") {
            if let Some(p) = get_proc(shcore, "GetDpiForMonitor") {
                let f: unsafe extern "system" fn(HMONITOR, i32, *mut UINT, *mut UINT) -> HRESULT =
                    unsafe { std::mem::transmute(p) };
                let (mut dx, mut dy) = (96u32, 96u32);
                if unsafe { f(hmon, 0, &mut dx, &mut dy) } == 0 && dx >= 96 {
                    scale = dx as f64 / 96.0;
                }
            }
        }
        let id = (out.len() + 1) as u32;
        out.push(HostDisplay {
            id,
            name: from_wide(&mi.szDevice),
            x: mi.rcMonitor.left,
            y: mi.rcMonitor.top,
            width: (mi.rcMonitor.right - mi.rcMonitor.left).max(1) as u32,
            height: (mi.rcMonitor.bottom - mi.rcMonitor.top).max(1) as u32,
            work_x: mi.rcWork.left,
            work_y: mi.rcWork.top,
            work_width: (mi.rcWork.right - mi.rcWork.left).max(1) as u32,
            work_height: (mi.rcWork.bottom - mi.rcWork.top).max(1) as u32,
            scale_factor: scale,
            refresh_hz: 60.0,
            is_primary: (mi.dwFlags & 1) != 0,
        });
    }
    1
}

pub struct WindowsWindow {
    hinstance: usize,
    next_id: AtomicU64,
    windows: Mutex<HashMap<u64, usize>>, // WindowHandle.0 -> HWND
    has_direct_composition: bool,
}

impl WindowsWindow {
    pub fn new() -> Self {
        let hinstance = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        // Probe DirectComposition availability (`dcomp.dll` `DCompositionCreateDevice`).
        let has_dcomp = load_dll("dcomp.dll")
            .and_then(|d| get_proc(d, "DCompositionCreateDevice"))
            .is_some();
        let _ = IID_IDCOMPOSITION_DEVICE;
        Self {
            hinstance,
            next_id: AtomicU64::new(1),
            windows: Mutex::new(HashMap::new()),
            has_direct_composition: has_dcomp,
        }
    }

    pub fn supports_direct_composition(&self) -> bool {
        self.has_direct_composition
    }

    fn ensure_class(&self) -> Vec<u16> {
        let class_name = to_wide("ObuntuMacNativeWindow");
        CLASS_REGISTERED.call_once(|| {
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as UINT,
                style: 0x0023, // CS_HREDRAW | CS_VREDRAW | CS_OWNDC
                lpfnWndProc: obuntu_wnd_proc,
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: self.hinstance as HINSTANCE,
                hIcon: std::ptr::null_mut(),
                hCursor: unsafe { LoadCursorW(std::ptr::null_mut(), IDC_ARROW as *const u16) },
                hbrBackground: std::ptr::null_mut(),
                lpszMenuName: std::ptr::null(),
                lpszClassName: class_name.as_ptr(),
                hIconSm: std::ptr::null_mut(),
            };
            unsafe { RegisterClassExW(&wc) };
        });
        class_name
    }

    fn hwnd_of(&self, window: WindowHandle) -> Option<HWND> {
        self.windows
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&window.0)
            .map(|&h| h as HWND)
    }
}

impl Default for WindowsWindow {
    fn default() -> Self {
        Self::new()
    }
}

impl HostWindow for WindowsWindow {
    fn enumerate_displays(&self) -> Vec<HostDisplay> {
        let mut displays = Vec::new();
        unsafe {
            EnumDisplayMonitors(
                std::ptr::null_mut(),
                std::ptr::null(),
                enum_monitor_cb,
                (&raw mut displays) as LPARAM,
            );
        }
        displays
    }

    fn create_window(&self, desc: &WindowDesc) -> Result<WindowHandle, String> {
        let class_name = self.ensure_class();
        let title = to_wide(&desc.title);
        let mut style = if desc.decorated { WS_OVERLAPPEDWINDOW } else { WS_POPUP } | WS_VISIBLE;
        if !desc.resizable {
            style &= !(WS_THICKFRAME | WS_MAXIMIZEBOX);
        }
        let ex_style = WS_EX_APPWINDOW | WS_EX_ACCEPTFILES;
        let hwnd = unsafe {
            CreateWindowExW(
                ex_style,
                class_name.as_ptr(),
                title.as_ptr(),
                style,
                desc.x.unwrap_or(CW_USEDEFAULT),
                desc.y.unwrap_or(CW_USEDEFAULT),
                desc.width.max(1) as i32,
                desc.height.max(1) as i32,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                self.hinstance as HINSTANCE,
                std::ptr::null_mut(),
            )
        };
        if hwnd.is_null() {
            return Err("CreateWindowExW returned null HWND".into());
        }
        // Enable native Windows 11/10 dark titlebar via DWM when requested.
        if desc.dark_mode {
            if let Some(dwm) = load_dll("dwmapi.dll") {
                if let Some(p) = get_proc(dwm, "DwmSetWindowAttribute") {
                    let f: unsafe extern "system" fn(HWND, DWORD, *const c_void, DWORD) -> HRESULT =
                        unsafe { std::mem::transmute(p) };
                    let dark: BOOL = 1;
                    unsafe { f(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, (&raw const dark).cast(), 4) };
                }
            }
        }
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let handle = WindowHandle(id);
        self.windows.lock().unwrap_or_else(|e| e.into_inner()).insert(id, hwnd as usize);
        hwnd_map().lock().unwrap_or_else(|e| e.into_inner()).insert(hwnd as usize, handle);
        Ok(handle)
    }

    fn destroy_window(&self, window: WindowHandle) {
        if let Some(h) = self.windows.lock().unwrap_or_else(|e| e.into_inner()).remove(&window.0) {
            hwnd_map().lock().unwrap_or_else(|e| e.into_inner()).remove(&h);
            unsafe { DestroyWindow(h as HWND) };
        }
    }

    fn native_handle(&self, window: WindowHandle) -> Option<NativeWindowHandle> {
        self.hwnd_of(window).map(|hwnd| NativeWindowHandle::Win32 {
            hinstance: self.hinstance,
            hwnd: hwnd as usize,
        })
    }

    fn set_title(&self, window: WindowHandle, title: &str) {
        if let Some(hwnd) = self.hwnd_of(window) {
            let w = to_wide(title);
            unsafe { SetWindowTextW(hwnd, w.as_ptr()) };
        }
    }

    fn set_frame(&self, window: WindowHandle, x: i32, y: i32, width: u32, height: u32) {
        if let Some(hwnd) = self.hwnd_of(window) {
            unsafe {
                SetWindowPos(hwnd, std::ptr::null_mut(), x, y, width as i32, height as i32, SWP_NOZORDER);
            }
        }
    }

    fn set_visible(&self, window: WindowHandle, visible: bool) {
        if let Some(hwnd) = self.hwnd_of(window) {
            unsafe { ShowWindow(hwnd, if visible { SW_SHOW } else { SW_HIDE }) };
        }
    }

    fn focus(&self, window: WindowHandle) {
        if let Some(hwnd) = self.hwnd_of(window) {
            unsafe { SetForegroundWindow(hwnd) };
        }
    }

    fn set_cursor(&self, _window: WindowHandle, cursor: CursorShape) {
        let id = match cursor {
            CursorShape::Default => IDC_ARROW,
            CursorShape::Pointer => IDC_HAND,
            CursorShape::Text => IDC_IBEAM,
            CursorShape::Crosshair => IDC_CROSS,
            CursorShape::Move => IDC_SIZEALL,
            CursorShape::ResizeNS => IDC_SIZENS,
            CursorShape::ResizeEW => IDC_SIZEWE,
            CursorShape::ResizeNESW => IDC_SIZENESW,
            CursorShape::ResizeNWSE => IDC_SIZENWSE,
            CursorShape::NotAllowed => IDC_NO,
            CursorShape::Hidden => {
                unsafe { SetCursor(std::ptr::null_mut()) };
                return;
            }
        };
        unsafe {
            let hc = LoadCursorW(std::ptr::null_mut(), id as *const u16);
            SetCursor(hc);
        }
    }

    fn set_ime_rect(&self, window: WindowHandle, rect: ImeRect) {
        let Some(hwnd) = self.hwnd_of(window) else { return };
        let Some(imm) = load_dll("imm32.dll") else { return };
        let (Some(get_ctx), Some(set_comp), Some(rel_ctx)) = (
            get_proc(imm, "ImmGetContext"),
            get_proc(imm, "ImmSetCompositionWindow"),
            get_proc(imm, "ImmReleaseContext"),
        ) else {
            return;
        };
        unsafe {
            let get_ctx: unsafe extern "system" fn(HWND) -> *mut c_void = std::mem::transmute(get_ctx);
            let set_comp: unsafe extern "system" fn(*mut c_void, *const COMPOSITIONFORM) -> BOOL =
                std::mem::transmute(set_comp);
            let rel_ctx: unsafe extern "system" fn(HWND, *mut c_void) -> BOOL = std::mem::transmute(rel_ctx);
            let himc = get_ctx(hwnd);
            if !himc.is_null() {
                let form = COMPOSITIONFORM {
                    dwStyle: CFS_POINT,
                    ptCurrentPos: POINT { x: rect.x, y: rect.y + rect.height },
                    rcArea: RECT {
                        left: rect.x,
                        top: rect.y,
                        right: rect.x + rect.width,
                        bottom: rect.y + rect.height,
                    },
                };
                set_comp(himc, &form);
                rel_ctx(hwnd, himc);
            }
        }
    }

    fn present_rgba(&self, window: WindowHandle, width: u32, height: u32, rgba: &[u8]) -> Result<(), String> {
        let Some(hwnd) = self.hwnd_of(window) else {
            return Err("unknown Win32 window handle".into());
        };
        let expected = (width as usize).saturating_mul(height as usize).saturating_mul(4);
        if rgba.len() < expected {
            return Err("rgba slice too small".into());
        }
        // Convert RGBA8 -> BGRA8 for GDI top-down DIB presentation fallback.
        let mut bgra = vec![0u8; expected];
        for (dst, src) in bgra.chunks_exact_mut(4).zip(rgba[..expected].chunks_exact(4)) {
            dst[0] = src[2];
            dst[1] = src[1];
            dst[2] = src[0];
            dst[3] = src[3];
        }
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as DWORD,
                biWidth: width as LONG,
                biHeight: -(height as LONG), // top-down DIB
                biPlanes: 1,
                biBitCount: 32,
                biCompression: 0, // BI_RGB
                biSizeImage: expected as DWORD,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            },
            bmiColors: [0],
        };
        unsafe {
            let hdc = GetDC(hwnd);
            if hdc.is_null() {
                return Err("GetDC failed".into());
            }
            StretchDIBits(
                hdc,
                0,
                0,
                width as i32,
                height as i32,
                0,
                0,
                width as i32,
                height as i32,
                bgra.as_ptr() as *const c_void,
                &bmi,
                DIB_RGB_COLORS,
                SRCCOPY,
            );
            ReleaseDC(hwnd, hdc);
        }
        Ok(())
    }

    fn poll_events(&self, _timeout_ms: u32) -> Vec<WindowEvent> {
        let mut msg = MSG::default();
        while unsafe { PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) } != 0 {
            unsafe {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        std::mem::take(&mut *event_queue().lock().unwrap_or_else(|e| e.into_inner()))
    }

    fn clipboard_get_text(&self) -> Option<String> {
        unsafe {
            if OpenClipboard(std::ptr::null_mut()) == 0 {
                return None;
            }
            let h = GetClipboardData(CF_UNICODETEXT);
            let res = if !h.is_null() {
                let p = GlobalLock(h) as *const u16;
                let sz = GlobalSize(h) / 2;
                let s = if !p.is_null() && sz > 0 {
                    Some(from_wide(std::slice::from_raw_parts(p, sz)))
                } else {
                    None
                };
                GlobalUnlock(h);
                s
            } else {
                None
            };
            CloseClipboard();
            res
        }
    }

    fn clipboard_set_text(&self, text: &str) -> Result<(), String> {
        let wide = to_wide(text);
        let bytes = wide.len() * 2;
        unsafe {
            if OpenClipboard(std::ptr::null_mut()) == 0 {
                return Err("OpenClipboard failed".into());
            }
            EmptyClipboard();
            let h = GlobalAlloc(GMEM_MOVEABLE, bytes);
            if h.is_null() {
                CloseClipboard();
                return Err("GlobalAlloc failed".into());
            }
            let p = GlobalLock(h) as *mut u16;
            if !p.is_null() {
                std::ptr::copy_nonoverlapping(wide.as_ptr(), p, wide.len());
                GlobalUnlock(h);
            }
            SetClipboardData(CF_UNICODETEXT, h);
            CloseClipboard();
        }
        Ok(())
    }

    fn clipboard_get_data(&self, mime: &str) -> Option<Vec<u8>> {
        let fmt_name = to_wide(mime);
        let fmt = unsafe { RegisterClipboardFormatW(fmt_name.as_ptr()) };
        if fmt == 0 {
            return None;
        }
        unsafe {
            if OpenClipboard(std::ptr::null_mut()) == 0 {
                return None;
            }
            let h = GetClipboardData(fmt);
            let out = if !h.is_null() {
                let sz = GlobalSize(h);
                let p = GlobalLock(h) as *const u8;
                let v = (!p.is_null() && sz > 0).then(|| std::slice::from_raw_parts(p, sz).to_vec());
                GlobalUnlock(h);
                v
            } else {
                None
            };
            CloseClipboard();
            out
        }
    }

    fn clipboard_set_data(&self, mime: &str, data: &[u8]) -> Result<(), String> {
        let fmt_name = to_wide(mime);
        let fmt = unsafe { RegisterClipboardFormatW(fmt_name.as_ptr()) };
        if fmt == 0 {
            return Err("RegisterClipboardFormatW failed".into());
        }
        unsafe {
            if OpenClipboard(std::ptr::null_mut()) == 0 {
                return Err("OpenClipboard failed".into());
            }
            EmptyClipboard();
            let h = GlobalAlloc(GMEM_MOVEABLE, data.len().max(1));
            if h.is_null() {
                CloseClipboard();
                return Err("GlobalAlloc failed".into());
            }
            let p = GlobalLock(h) as *mut u8;
            if !p.is_null() && !data.is_empty() {
                std::ptr::copy_nonoverlapping(data.as_ptr(), p, data.len());
                GlobalUnlock(h);
            }
            SetClipboardData(fmt, h);
            CloseClipboard();
        }
        Ok(())
    }
}
