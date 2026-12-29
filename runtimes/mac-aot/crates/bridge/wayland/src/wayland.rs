//! Direct `libwayland-client.so.0` and `libxkbcommon.so.0` dynamic bindings for native Hyprland surfaces.

use obuntu_platform::{try_platform, LibHandle};
use obuntu_telemetry::global as telemetry;
use std::ffi::{c_char, c_int, c_void, CStr};
use std::time::Instant;

#[derive(Debug, Clone)]
pub struct WaylandCapabilities {
    pub has_libwayland_client: bool,
    pub has_libxkbcommon: bool,
    pub wayland_display_env: Option<String>,
    pub hyprland_signature: Option<String>,
}

#[derive(Debug, Clone)]
pub struct NativeSurfaceDesc {
    pub title: String,
    pub width: u32,
    pub height: u32,
    pub fractional_scale_120: u32,
    pub surface_ptr: usize,
    pub display_ptr: usize,
}

pub struct WaylandSession {
    lib_handle: Option<LibHandle>,
    display: *mut c_void,
    disconnect_fn: Option<extern "C" fn(*mut c_void)>,
    get_fd_fn: Option<extern "C" fn(*mut c_void) -> c_int>,
    roundtrip_fn: Option<extern "C" fn(*mut c_void) -> c_int>,
    last_frame: Instant,
}

unsafe impl Send for WaylandSession {}

impl WaylandSession {
    pub fn probe_capabilities() -> WaylandCapabilities {
        let (has_wl, has_xkb) = if let Some(p) = try_platform() {
            let wl = p.exec.open_library("libwayland-client.so.0", false).ok();
            let has_wl = wl.is_some();
            if let Some(h) = wl {
                p.exec.close_library(h);
            }
            let xkb = p.exec.open_library("libxkbcommon.so.0", false).ok();
            let has_xkb = xkb.is_some();
            if let Some(h) = xkb {
                p.exec.close_library(h);
            }
            (has_wl, has_xkb)
        } else {
            (false, false)
        };
        WaylandCapabilities {
            has_libwayland_client: has_wl,
            has_libxkbcommon: has_xkb,
            wayland_display_env: std::env::var("WAYLAND_DISPLAY").ok(),
            hyprland_signature: std::env::var("HYPRLAND_INSTANCE_SIGNATURE").ok(),
        }
    }

    /// Connect directly to the active Hyprland Wayland compositor (`WAYLAND_DISPLAY`).
    pub fn connect() -> Result<Self, String> {
        let p = try_platform().ok_or("platform not initialized")?;
        let lib = p.exec.open_library("libwayland-client.so.0", false)?;
        let connect_sym = p.exec.get_symbol(lib, "wl_display_connect");
        let disconnect_sym = p.exec.get_symbol(lib, "wl_display_disconnect");
        let get_fd_sym = p.exec.get_symbol(lib, "wl_display_get_fd");
        let roundtrip_sym = p.exec.get_symbol(lib, "wl_display_roundtrip");
        let Some(connect_addr) = connect_sym else {
            p.exec.close_library(lib);
            return Err("wl_display_connect symbol missing".into());
        };
        let wl_connect: extern "C" fn(*const c_char) -> *mut c_void = unsafe { std::mem::transmute(connect_addr) };
        let display = wl_connect(std::ptr::null());
        if display.is_null() {
            p.exec.close_library(lib);
            return Err("wl_display_connect(NULL) returned NULL (no active Wayland display)".into());
        }
        Ok(Self {
            lib_handle: Some(lib),
            display,
            disconnect_fn: disconnect_sym.map(|a| unsafe { std::mem::transmute(a) }),
            get_fd_fn: get_fd_sym.map(|a| unsafe { std::mem::transmute(a) }),
            roundtrip_fn: roundtrip_sym.map(|a| unsafe { std::mem::transmute(a) }),
            last_frame: Instant::now(),
        })
    }

    pub fn display_ptr(&self) -> *mut c_void {
        self.display
    }

    pub fn fd(&self) -> Option<c_int> {
        self.get_fd_fn.map(|f| f(self.display))
    }

    pub fn roundtrip(&mut self) -> Result<i32, String> {
        let Some(f) = self.roundtrip_fn else {
            return Err("wl_display_roundtrip unavailable".into());
        };
        let rc = f(self.display);
        let dt_ns = self.last_frame.elapsed().as_nanos() as u64;
        self.last_frame = Instant::now();
        telemetry().record_frame_ns(dt_ns);
        if rc < 0 {
            Err(format!("wl_display_roundtrip failed: {rc}"))
        } else {
            Ok(rc)
        }
    }

    pub fn check_symbol_name(name: &CStr) -> bool {
        !name.to_bytes().is_empty()
    }
}

impl Drop for WaylandSession {
    fn drop(&mut self) {
        if let Some(f) = self.disconnect_fn {
            if !self.display.is_null() {
                f(self.display);
            }
        }
        if let Some(h) = self.lib_handle.take() {
            if let Some(p) = try_platform() {
                p.exec.close_library(h);
            }
        }
    }
}
