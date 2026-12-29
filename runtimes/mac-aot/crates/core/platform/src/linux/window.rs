//! Native Linux `HostWindow` delegate (Wayland / Hyprland session + clipboard + display state).

use crate::window::{
    CursorShape, HostDisplay, HostWindow, ImeRect, NativeWindowHandle, WindowDesc, WindowEvent,
    WindowHandle,
};
use std::collections::HashMap;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

struct LinuxWindowRecord {
    title: String,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    visible: bool,
    cursor: CursorShape,
    ime: ImeRect,
    native: NativeWindowHandle,
    last_rgba: Vec<u8>,
}

pub struct LinuxWindow {
    next_id: AtomicU64,
    windows: Mutex<HashMap<u64, LinuxWindowRecord>>,
    clipboard_fallback: Mutex<HashMap<String, Vec<u8>>>,
}

impl LinuxWindow {
    pub fn new() -> Self {
        Self {
            next_id: AtomicU64::new(1),
            windows: Mutex::new(HashMap::new()),
            clipboard_fallback: Mutex::new(HashMap::new()),
        }
    }

    /// Attach an existing Wayland `(wl_display, wl_surface)` handle created by `obuntu-bridge-wayland`.
    pub fn attach_wayland_surface(&self, window: WindowHandle, display: usize, surface: usize) {
        if let Some(w) = self.windows.lock().unwrap_or_else(|e| e.into_inner()).get_mut(&window.0) {
            w.native = NativeWindowHandle::Wayland { display, surface };
        }
    }
}

impl Default for LinuxWindow {
    fn default() -> Self {
        Self::new()
    }
}

impl HostWindow for LinuxWindow {
    fn enumerate_displays(&self) -> Vec<HostDisplay> {
        vec![HostDisplay {
            id: 1,
            name: std::env::var("WAYLAND_DISPLAY").unwrap_or_else(|_| "wayland-0".into()),
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
            work_x: 0,
            work_y: 0,
            work_width: 1920,
            work_height: 1040,
            scale_factor: 1.0,
            refresh_hz: 60.0,
            is_primary: true,
        }]
    }

    fn create_window(&self, desc: &WindowDesc) -> Result<WindowHandle, String> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        self.windows.lock().unwrap_or_else(|e| e.into_inner()).insert(
            id,
            LinuxWindowRecord {
                title: desc.title.clone(),
                x: desc.x.unwrap_or(0),
                y: desc.y.unwrap_or(0),
                width: desc.width,
                height: desc.height,
                visible: true,
                cursor: CursorShape::Default,
                ime: ImeRect::default(),
                native: NativeWindowHandle::Headless,
                last_rgba: Vec::new(),
            },
        );
        Ok(WindowHandle(id))
    }

    fn destroy_window(&self, window: WindowHandle) {
        self.windows.lock().unwrap_or_else(|e| e.into_inner()).remove(&window.0);
    }

    fn native_handle(&self, window: WindowHandle) -> Option<NativeWindowHandle> {
        self.windows.lock().unwrap_or_else(|e| e.into_inner()).get(&window.0).map(|w| w.native)
    }

    fn set_title(&self, window: WindowHandle, title: &str) {
        if let Some(w) = self.windows.lock().unwrap_or_else(|e| e.into_inner()).get_mut(&window.0) {
            w.title = title.to_owned();
        }
    }

    fn set_frame(&self, window: WindowHandle, x: i32, y: i32, width: u32, height: u32) {
        if let Some(w) = self.windows.lock().unwrap_or_else(|e| e.into_inner()).get_mut(&window.0) {
            w.x = x;
            w.y = y;
            w.width = width;
            w.height = height;
        }
    }

    fn set_visible(&self, window: WindowHandle, visible: bool) {
        if let Some(w) = self.windows.lock().unwrap_or_else(|e| e.into_inner()).get_mut(&window.0) {
            w.visible = visible;
        }
    }

    fn focus(&self, window: WindowHandle) {
        if let Some(w) = self.windows.lock().unwrap_or_else(|e| e.into_inner()).get_mut(&window.0) {
            w.visible = true;
        }
    }

    fn set_cursor(&self, window: WindowHandle, cursor: CursorShape) {
        if let Some(w) = self.windows.lock().unwrap_or_else(|e| e.into_inner()).get_mut(&window.0) {
            w.cursor = cursor;
        }
    }

    fn set_ime_rect(&self, window: WindowHandle, rect: ImeRect) {
        if let Some(w) = self.windows.lock().unwrap_or_else(|e| e.into_inner()).get_mut(&window.0) {
            w.ime = rect;
        }
    }

    fn present_rgba(&self, window: WindowHandle, width: u32, height: u32, rgba: &[u8]) -> Result<(), String> {
        let expected = (width as usize).saturating_mul(height as usize).saturating_mul(4);
        if rgba.len() < expected {
            return Err("rgba buffer smaller than width*height*4".into());
        }
        let mut wins = self.windows.lock().unwrap_or_else(|e| e.into_inner());
        let w = wins.get_mut(&window.0).ok_or_else(|| "unknown window handle".to_string())?;
        w.width = width;
        w.height = height;
        w.last_rgba.clear();
        w.last_rgba.extend_from_slice(&rgba[..expected]);
        Ok(())
    }

    fn poll_events(&self, _timeout_ms: u32) -> Vec<WindowEvent> {
        Vec::new()
    }

    fn clipboard_get_text(&self) -> Option<String> {
        if let Some(data) = self.clipboard_fallback.lock().unwrap_or_else(|e| e.into_inner()).get("text/plain") {
            return String::from_utf8(data.clone()).ok();
        }
        let out = Command::new("wl-paste").arg("--no-newline").output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    }

    fn clipboard_set_text(&self, text: &str) -> Result<(), String> {
        self.clipboard_fallback
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert("text/plain".into(), text.as_bytes().to_vec());
        Ok(())
    }

    fn clipboard_get_data(&self, mime: &str) -> Option<Vec<u8>> {
        self.clipboard_fallback.lock().unwrap_or_else(|e| e.into_inner()).get(mime).cloned()
    }

    fn clipboard_set_data(&self, mime: &str, data: &[u8]) -> Result<(), String> {
        self.clipboard_fallback
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(mime.to_owned(), data.to_vec());
        Ok(())
    }
}
