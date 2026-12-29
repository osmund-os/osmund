//! `HostWindow`: native top-level windows, input events, clipboard, drag-and-drop,
//! IME composition rect, cursors, and display/DPI enumeration.

use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct WindowHandle(pub u64);

/// OS-native window & display pointers used for zero-copy Vulkan / D3D12 / WebView2 attachment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativeWindowHandle {
    Wayland { display: usize, surface: usize },
    Win32 { hinstance: usize, hwnd: usize },
    Headless,
}

#[derive(Debug, Clone)]
pub struct HostDisplay {
    pub id: u32,
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub work_x: i32,
    pub work_y: i32,
    pub work_width: u32,
    pub work_height: u32,
    pub scale_factor: f64,
    pub refresh_hz: f64,
    pub is_primary: bool,
}

#[derive(Debug, Clone)]
pub struct WindowDesc {
    pub title: String,
    pub app_id: String,
    pub x: Option<i32>,
    pub y: Option<i32>,
    pub width: u32,
    pub height: u32,
    pub resizable: bool,
    pub decorated: bool,
    pub transparent: bool,
    pub dark_mode: bool,
}

impl Default for WindowDesc {
    fn default() -> Self {
        Self {
            title: String::new(),
            app_id: "org.obuntu.mac".into(),
            x: None,
            y: None,
            width: 800,
            height: 600,
            resizable: true,
            decorated: true,
            transparent: false,
            dark_mode: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct KeyModifiers {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub meta: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
    Other(u16),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CursorShape {
    Default,
    Pointer,
    Text,
    Crosshair,
    Move,
    ResizeNS,
    ResizeEW,
    ResizeNESW,
    ResizeNWSE,
    NotAllowed,
    Hidden,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct ImeRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone)]
pub enum WindowEvent {
    CloseRequested(WindowHandle),
    Resized { window: WindowHandle, width: u32, height: u32, scale_factor: f64 },
    Moved { window: WindowHandle, x: i32, y: i32 },
    Focused { window: WindowHandle, focused: bool },
    Key { window: WindowHandle, keycode: u32, pressed: bool, repeat: bool, modifiers: KeyModifiers },
    TextInput { window: WindowHandle, text: String },
    MouseMove { window: WindowHandle, x: f64, y: f64, modifiers: KeyModifiers },
    MouseButton { window: WindowHandle, button: MouseButton, pressed: bool, x: f64, y: f64, modifiers: KeyModifiers },
    MouseWheel { window: WindowHandle, dx: f64, dy: f64, precise: bool, modifiers: KeyModifiers },
    FilesDropped { window: WindowHandle, paths: Vec<PathBuf> },
    RedrawRequested(WindowHandle),
}

/// Narrow Host Windowing delegate (Wayland/Hyprland vs Win32/DWM/DirectComposition).
pub trait HostWindow: Send + Sync + 'static {
    fn enumerate_displays(&self) -> Vec<HostDisplay>;
    fn create_window(&self, desc: &WindowDesc) -> Result<WindowHandle, String>;
    fn destroy_window(&self, window: WindowHandle);
    fn native_handle(&self, window: WindowHandle) -> Option<NativeWindowHandle>;
    fn set_title(&self, window: WindowHandle, title: &str);
    fn set_frame(&self, window: WindowHandle, x: i32, y: i32, width: u32, height: u32);
    fn set_visible(&self, window: WindowHandle, visible: bool);
    fn focus(&self, window: WindowHandle);
    fn set_cursor(&self, window: WindowHandle, cursor: CursorShape);
    fn set_ime_rect(&self, window: WindowHandle, rect: ImeRect);
    /// Software RGBA8 presentation fallback when a window is not backed by a Vulkan swapchain.
    fn present_rgba(&self, window: WindowHandle, width: u32, height: u32, rgba: &[u8]) -> Result<(), String>;
    fn poll_events(&self, timeout_ms: u32) -> Vec<WindowEvent>;
    fn clipboard_get_text(&self) -> Option<String>;
    fn clipboard_set_text(&self, text: &str) -> Result<(), String>;
    fn clipboard_get_data(&self, mime: &str) -> Option<Vec<u8>>;
    fn clipboard_set_data(&self, mime: &str, data: &[u8]) -> Result<(), String>;
}
