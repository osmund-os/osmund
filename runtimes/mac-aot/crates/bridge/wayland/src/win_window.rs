//! Native non-Unix (Windows Win32/DWM/DirectComposition) implementation of `NativeWaylandWindow`
//! backed directly by `obuntu_platform::platform().window` (`HostWindow`).

use crate::clipboard::Contents;
use crate::drag::Icon;
use crate::keyboard::Modifiers;
use crate::popup::Place;
use crate::shm;
use crate::window::{app_id, KeyInput, SizeLimits, WaylandEvent};
use obuntu_platform::{
    try_platform, MouseButton, WindowDesc, WindowEvent, WindowHandle,
};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Native host top-level window backed directly by `obuntu-platform`'s `HostWindow`
/// (Win32/DWM/DirectComposition `HWND` on Windows).
pub struct NativeWaylandWindow {
    handle: Option<WindowHandle>,
    rgba_cache: Vec<u8>,
    pub title: String,
    pub width: u32,
    pub height: u32,
    pub resizing: bool,
    pub maximized: bool,
    pub fullscreen: bool,
    pub configured: bool,
    pub closed: bool,
    limits: SizeLimits,
    clipboard_owned: bool,
    clipboard_change_count: u64,
    clipboard_local: Vec<(String, Vec<u8>)>,
    popups: HashMap<u32, WindowHandle>,
    next_popup_id: u32,
}

impl NativeWaylandWindow {
    pub fn socket_path() -> Result<PathBuf, String> {
        Err("Wayland Unix socket is Linux-only; using native HostWindow".into())
    }

    pub fn create(title: &str, width: u32, height: u32, limits: SizeLimits) -> Result<Self, String> {
        let (w, h) = (width.max(1), height.max(1));
        let handle = if let Some(p) = try_platform() {
            Some(p.window.create_window(&WindowDesc {
                title: title.to_string(),
                app_id: app_id(),
                width: w,
                height: h,
                resizable: true,
                decorated: true,
                dark_mode: true,
                ..Default::default()
            })?)
        } else {
            None
        };
        Ok(Self {
            handle,
            rgba_cache: vec![0u8; (w as usize) * (h as usize) * 4],
            title: title.to_string(),
            width: w,
            height: h,
            resizing: false,
            maximized: false,
            fullscreen: false,
            configured: true,
            closed: false,
            limits,
            clipboard_owned: false,
            clipboard_change_count: 0,
            clipboard_local: Vec::new(),
            popups: HashMap::new(),
            next_popup_id: 1,
        })
    }

    pub fn open_and_present(
        title: &str,
        width: u32,
        height: u32,
        scale: u32,
        limits: SizeLimits,
        rgba: &[u8],
    ) -> Result<Self, String> {
        let mut win = Self::create(title, width, height, limits)?;
        win.present_rgba(rgba, width, height, scale)?;
        Ok(win)
    }

    pub fn set_pointer_passes(&mut self, _passes: bool) -> Result<(), String> {
        Ok(())
    }

    pub fn set_title(&mut self, title: &str) -> Result<(), String> {
        self.title = title.to_string();
        if let (Some(h), Some(p)) = (self.handle, try_platform()) {
            p.window.set_title(h, title);
        }
        Ok(())
    }

    pub fn activate(&mut self, _token: &str) -> Result<(), String> {
        if let (Some(h), Some(p)) = (self.handle, try_platform()) {
            p.window.focus(h);
        }
        Ok(())
    }

    pub fn set_size_limits(&mut self, limits: SizeLimits) -> Result<(), String> {
        self.limits = limits;
        Ok(())
    }

    pub fn start_move(&mut self) -> Result<(), String> {
        Ok(())
    }

    pub fn set_maximized(&mut self, on: bool) -> Result<(), String> {
        self.maximized = on;
        Ok(())
    }

    pub fn set_fullscreen(&mut self, on: bool) -> Result<(), String> {
        self.fullscreen = on;
        Ok(())
    }

    pub fn set_minimized(&mut self) -> Result<(), String> {
        if let (Some(h), Some(p)) = (self.handle, try_platform()) {
            p.window.set_visible(h, false);
        }
        Ok(())
    }

    pub fn present_rgba(&mut self, rgba: &[u8], width: u32, height: u32, _scale: u32) -> Result<(), String> {
        let w = width.max(1);
        let h = height.max(1);
        self.width = w;
        self.height = h;
        let expected = (w as usize) * (h as usize) * 4;
        if self.rgba_cache.len() != expected {
            self.rgba_cache.resize(expected, 0);
        }
        let n = expected.min(rgba.len());
        self.rgba_cache[..n].copy_from_slice(&rgba[..n]);
        if let (Some(handle), Some(p)) = (self.handle, try_platform()) {
            p.window.present_rgba(handle, w, h, &self.rgba_cache)?;
        }
        Ok(())
    }

    pub fn descriptor(&self) -> i32 {
        -1
    }

    pub fn pump_events(&mut self, timeout_ms: i32) -> Result<Vec<WaylandEvent>, String> {
        let mut out = Vec::new();
        let (Some(my_handle), Some(p)) = (self.handle, try_platform()) else {
            return Ok(out);
        };
        let events = p.window.poll_events(timeout_ms.max(0) as u32);
        for ev in events {
            match ev {
                WindowEvent::CloseRequested(h) if h == my_handle => {
                    self.closed = true;
                    out.push(WaylandEvent::Close);
                }
                WindowEvent::Resized { window, width, height, .. } if window == my_handle => {
                    self.width = width.max(1);
                    self.height = height.max(1);
                    out.push(WaylandEvent::Configure { width: self.width, height: self.height, serial: 0 });
                }
                WindowEvent::Focused { window, focused } if window == my_handle => {
                    out.push(if focused { WaylandEvent::KeyboardEnter } else { WaylandEvent::KeyboardLeave });
                }
                WindowEvent::MouseMove { window, x, y, .. } if window == my_handle => {
                    out.push(WaylandEvent::PointerMotion { x, y });
                }
                WindowEvent::MouseButton { window, button, pressed, .. } if window == my_handle => {
                    let code = match button {
                        MouseButton::Left => 0x110,
                        MouseButton::Right => 0x111,
                        MouseButton::Middle => 0x112,
                        MouseButton::Other(b) => 0x113 + b as u32,
                    };
                    out.push(WaylandEvent::PointerButton { button: code, pressed });
                }
                WindowEvent::MouseWheel { window, dx, dy, precise, .. } if window == my_handle => {
                    out.push(WaylandEvent::Scroll { dx, dy, discrete: !precise });
                }
                WindowEvent::Key { window, keycode, pressed, repeat, modifiers } if window == my_handle => {
                    out.push(WaylandEvent::Modifiers(Modifiers {
                        shift: modifiers.shift,
                        control: modifiers.ctrl,
                        alt: modifiers.alt,
                        logo: modifiers.meta,
                        caps_lock: false,
                    }));
                    out.push(WaylandEvent::Key(KeyInput {
                        keycode,
                        pressed,
                        text: String::new(),
                        text_unmodified: String::new(),
                        keysym: keycode,
                        repeats: repeat,
                    }));
                }
                WindowEvent::TextInput { window, text } if window == my_handle => {
                    out.push(WaylandEvent::Key(KeyInput {
                        keycode: 0,
                        pressed: true,
                        text_unmodified: text.clone(),
                        text,
                        keysym: 0,
                        repeats: false,
                    }));
                }
                _ => {}
            }
        }
        Ok(out)
    }

    pub fn answer_while_busy(&mut self) {
        let _ = self.pump_events(0);
    }

    pub fn write_ppm_screenshot(&self, path: &Path) -> std::io::Result<()> {
        shm::write_ppm(path, self.width, self.height, &self.rgba_cache)
    }

    pub fn write_png_or_ppm(&self, path: &Path) -> std::io::Result<()> {
        if path.extension().and_then(|e| e.to_str()) == Some("png") {
            shm::write_png(path, self.width, self.height, &self.rgba_cache)
        } else {
            self.write_ppm_screenshot(path)
        }
    }

    // --- Clipboard backed by HostWindow (Win32 clipboard) ---

    pub fn owns_clipboard(&self) -> bool {
        self.clipboard_owned
    }

    pub fn clipboard_change(&self) -> u64 {
        self.clipboard_change_count
    }

    pub fn clipboard_types(&self) -> Vec<String> {
        let mut types: Vec<String> = self.clipboard_local.iter().map(|(k, _)| k.clone()).collect();
        if let Some(p) = try_platform() {
            if p.window.clipboard_get_text().is_some() && !types.iter().any(|t| t == "text/plain;charset=utf-8") {
                types.push("text/plain;charset=utf-8".into());
                types.push("text/plain".into());
            }
        }
        types
    }

    pub fn set_clipboard(&mut self, contents: Contents) -> Result<bool, String> {
        self.clipboard_local = (*contents).clone();
        self.clipboard_owned = true;
        self.clipboard_change_count = self.clipboard_change_count.wrapping_add(1);
        if let Some(p) = try_platform() {
            for (mime, bytes) in contents.iter() {
                if mime.starts_with("text/plain") {
                    let s = String::from_utf8_lossy(bytes);
                    let _ = p.window.clipboard_set_text(&s);
                } else {
                    let _ = p.window.clipboard_set_data(mime, bytes);
                }
            }
        }
        Ok(true)
    }

    pub fn refresh_clipboard(&mut self) {}

    pub fn read_clipboard(&mut self, kind: &str) -> Option<Vec<u8>> {
        if let Some(p) = try_platform() {
            if kind.starts_with("text/plain") {
                if let Some(s) = p.window.clipboard_get_text() {
                    return Some(s.into_bytes());
                }
            } else if let Some(b) = p.window.clipboard_get_data(kind) {
                return Some(b);
            }
        }
        self.clipboard_local.iter().find(|(k, _)| k == kind).map(|(_, v)| v.clone())
    }

    // --- Drag-and-drop ---

    pub fn drag_types(&self) -> Vec<String> {
        Vec::new()
    }

    pub fn drag_allows(&self) -> u32 {
        crate::drag::COPY
    }

    pub fn is_dragging(&self) -> bool {
        false
    }

    pub fn read_drag(&mut self, _kind: &str) -> Option<Vec<u8>> {
        None
    }

    pub fn answer_drag(&mut self, _kind: Option<&str>, _action: u32) -> Result<(), String> {
        Ok(())
    }

    pub fn end_drop(&mut self, _taken: bool) -> Result<(), String> {
        Ok(())
    }

    pub fn start_drag(&mut self, _contents: Contents, _actions: u32, _icon: Option<Icon<'_>>) -> Result<bool, String> {
        Ok(false)
    }

    // --- Native borderless popups (menus/tooltips) ---

    pub fn open_popup(&mut self, _parent: Option<u32>, place: Place) -> Result<(u32, (i32, i32)), String> {
        let id = self.next_popup_id;
        self.next_popup_id = self.next_popup_id.wrapping_add(1).max(1);
        let at = (place.beside.0 + place.offset.0, place.beside.1 + place.offset.1);
        if let Some(p) = try_platform() {
            let h = p.window.create_window(&WindowDesc {
                title: String::new(),
                app_id: app_id(),
                x: Some(at.0),
                y: Some(at.1),
                width: place.size.0.max(1),
                height: place.size.1.max(1),
                resizable: false,
                decorated: false,
                transparent: true,
                dark_mode: true,
            })?;
            self.popups.insert(id, h);
        }
        Ok((id, at))
    }

    pub fn present_popup(&mut self, popup: u32, rgba: &[u8], width: u32, height: u32, _scale: u32) -> Result<(), String> {
        if let (Some(&h), Some(p)) = (self.popups.get(&popup), try_platform()) {
            p.window.present_rgba(h, width.max(1), height.max(1), rgba)?;
        }
        Ok(())
    }

    pub fn close_popup(&mut self, popup: u32) {
        if let Some(h) = self.popups.remove(&popup) {
            if let Some(p) = try_platform() {
                p.window.destroy_window(h);
            }
        }
    }
}

impl Drop for NativeWaylandWindow {
    fn drop(&mut self) {
        if let Some(p) = try_platform() {
            for (_, h) in self.popups.drain() {
                p.window.destroy_window(h);
            }
            if let Some(h) = self.handle.take() {
                p.window.destroy_window(h);
            }
        }
    }
}
