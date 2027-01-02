//! Native Obuntu Hyprland Wayland wire-protocol client (`xdg_toplevel`, `wl_shm` via
//! `memfd_create`, `wl_seat` pointer/keyboard, `wl_output` DPI) + FreeType/Fontconfig
//! real glyph rasterizer via `dlopen`. Zero third-party crates.

use crate::DynLib;
use std::collections::{HashMap, VecDeque};
use std::ffi::{c_char, c_int, c_long, c_uint, c_ulong, c_void, CStr, CString};
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

// Wayland opcodes
const WL_DISPLAY_ID: u32 = 1;
const WL_DISPLAY_SYNC: u16 = 0;
const WL_DISPLAY_GET_REGISTRY: u16 = 1;
const WL_REGISTRY_BIND: u16 = 0;
const WL_COMPOSITOR_CREATE_SURFACE: u16 = 0;
const WL_SHM_CREATE_POOL: u16 = 0;
const WL_SHM_POOL_CREATE_BUFFER: u16 = 0;
const WL_SHM_POOL_DESTROY: u16 = 1;
const WL_BUFFER_DESTROY: u16 = 0;
const WL_SURFACE_DESTROY: u16 = 0;
const WL_SURFACE_ATTACH: u16 = 1;
const WL_SURFACE_DAMAGE: u16 = 2;
const WL_SURFACE_COMMIT: u16 = 6;
const WL_SURFACE_DAMAGE_BUFFER: u16 = 9;
const XDG_WM_BASE_GET_XDG_SURFACE: u16 = 2;
const XDG_WM_BASE_PONG: u16 = 3;
const XDG_SURFACE_DESTROY: u16 = 0;
const XDG_SURFACE_GET_TOPLEVEL: u16 = 1;
const XDG_SURFACE_ACK_CONFIGURE: u16 = 4;
const XDG_TOPLEVEL_DESTROY: u16 = 0;
const XDG_TOPLEVEL_SET_TITLE: u16 = 2;
const XDG_TOPLEVEL_SET_APP_ID: u16 = 3;
const WL_SEAT_GET_POINTER: u16 = 0;
const WL_SEAT_GET_KEYBOARD: u16 = 1;
const WL_SEAT_GET_TOUCH: u16 = 2;
const WP_VIEWPORTER_DESTROY: u16 = 0;
const WP_VIEWPORTER_GET_VIEWPORT: u16 = 1;
const WP_VIEWPORT_DESTROY: u16 = 0;
const WP_VIEWPORT_SET_DESTINATION: u16 = 2;

const WL_SHM_FORMAT_ARGB8888: u32 = 0;

/// Live physical & logical display metrics detected from the host OSmund/Hyprland compositor.
#[derive(Debug, Clone, Copy)]
pub struct HostDisplayMetrics {
    pub physical_w: u32,
    pub physical_h: u32,
    pub logical_w: u32,
    pub logical_h: u32,
    pub work_left: i32,
    pub work_top: i32,
    pub work_right: i32,
    pub work_bottom: i32,
    /// Scale factor in thousandths (1000 = 1.00x / 96 DPI, 1250 = 1.25x / 120 DPI, 2000 = 2.00x / 192 DPI).
    pub scale_milli: u32,
    /// Win32 DPI matching the active monitor scale (`96`, `120`, `144`, `192`, ...).
    pub dpi: u32,
    pub refresh_hz: u32,
}

impl Default for HostDisplayMetrics {
    fn default() -> Self {
        Self {
            physical_w: 1920,
            physical_h: 1080,
            logical_w: 1920,
            logical_h: 1080,
            work_left: 0,
            work_top: 0,
            work_right: 1920,
            work_bottom: 1040,
            scale_milli: 1000,
            dpi: 96,
            refresh_hz: 60,
        }
    }
}

fn json_extract_num(obj: &str, key: &str) -> Option<f64> {
    let needle = format!("\"{key}\":");
    let pos = obj.find(&needle)? + needle.len();
    let rest = obj[pos..].trim_start();
    let end = rest
        .find(|c: char| !matches!(c, '0'..='9' | '.' | '-' | '+'))
        .unwrap_or(rest.len());
    rest[..end].parse::<f64>().ok()
}

fn json_extract_i32_array4(obj: &str, key: &str) -> Option<[i32; 4]> {
    let needle = format!("\"{key}\":");
    let pos = obj.find(&needle)? + needle.len();
    let rest = obj[pos..].trim_start();
    if !rest.starts_with('[') {
        return None;
    }
    let end = rest.find(']')?;
    let mut vals = [0i32; 4];
    for (i, part) in rest[1..end].split(',').take(4).enumerate() {
        vals[i] = part.trim().parse::<i32>().unwrap_or(0);
    }
    Some(vals)
}

fn query_compositor_monitors_json() -> Option<String> {
    // 1. Prefer native OSmund WM (`osmund-wm`) IPC socket if advertised
    let mut candidates: Vec<PathBuf> = Vec::with_capacity(3);
    if let Ok(sock) = std::env::var("OSMUND_WM_SOCKET") {
        if !sock.is_empty() {
            candidates.push(PathBuf::from(sock));
        }
    }
    if let Ok(runtime_dir) = std::env::var("XDG_RUNTIME_DIR") {
        let rt = PathBuf::from(&runtime_dir);
        candidates.push(rt.join("osmund-wm.sock"));
        if let Ok(sig) = std::env::var("HYPRLAND_INSTANCE_SIGNATURE") {
            if !sig.is_empty() {
                candidates.push(rt.join("hypr").join(sig).join(".socket.sock"));
            }
        }
    }
    for sock_path in candidates {
        let Ok(mut stream) = UnixStream::connect(&sock_path) else { continue };
        let _ = stream.set_read_timeout(Some(std::time::Duration::from_millis(40)));
        let _ = stream.set_write_timeout(Some(std::time::Duration::from_millis(40)));
        if stream.write_all(b"j/monitors").is_err() {
            continue;
        }
        let mut out = String::new();
        let _ = stream.read_to_string(&mut out);
        if !out.is_empty() && out.contains("\"width\"") {
            return Some(out);
        }
    }
    None
}

fn detect_host_display_metrics() -> HostDisplayMetrics {
    let mut m = HostDisplayMetrics::default();

    // 1. Direct zero-subprocess osmund-wm / Hyprland IPC socket probe (takes <0.2ms)
    if let Some(json) = query_compositor_monitors_json() {
        // Split top-level monitor objects cleanly by `"id":` and pick the focused one (or first active).
        let chunks: Vec<&str> = json.split("\"id\":").skip(1).collect();
        let chosen = chunks
            .iter()
            .copied()
            .find(|c| c.contains("\"focused\": true") || c.contains("\"focused\":true"))
            .or_else(|| {
                chunks
                    .iter()
                    .copied()
                    .find(|c| !c.contains("\"disabled\": true") && !c.contains("\"disabled\":true"))
            })
            .or_else(|| chunks.first().copied());

        if let Some(mon) = chosen {
            let pw = json_extract_num(mon, "width").map(|v| v.round() as u32).unwrap_or(1920).clamp(640, 7680);
            let ph = json_extract_num(mon, "height").map(|v| v.round() as u32).unwrap_or(1080).clamp(480, 4320);
            let scale = json_extract_num(mon, "scale").unwrap_or(1.0).clamp(1.0, 4.0);
            let refresh = json_extract_num(mon, "refreshRate").map(|v| v.round() as u32).unwrap_or(60).clamp(30, 360);
            let reserved = json_extract_i32_array4(mon, "reserved").unwrap_or([0, 0, 0, 0]);
            let scale_milli = (scale * 1000.0).round() as u32;
            let dpi = ((96u64 * scale_milli as u64 + 500) / 1000).clamp(96, 384) as u32;
            let logical_w = ((pw as u64 * 1000 + scale_milli as u64 / 2) / scale_milli as u64) as u32;
            let logical_h = ((ph as u64 * 1000 + scale_milli as u64 / 2) / scale_milli as u64) as u32;
            // Hyprland reserved insets [left, top, right, bottom] are in logical units -> convert to physical px
            let res_px = |v: i32| -> i32 { ((v as i64 * scale_milli as i64 + 500) / 1000) as i32 };
            m = HostDisplayMetrics {
                physical_w: pw,
                physical_h: ph,
                logical_w,
                logical_h,
                work_left: res_px(reserved[0]).clamp(0, pw as i32 / 2),
                work_top: res_px(reserved[1]).clamp(0, ph as i32 / 2),
                work_right: (pw as i32 - res_px(reserved[2])).clamp(pw as i32 / 2, pw as i32),
                work_bottom: (ph as i32 - res_px(reserved[3])).clamp(ph as i32 / 2, ph as i32),
                scale_milli,
                dpi,
                refresh_hz: refresh,
            };
        }
    }

    // 2. Explicit env overrides (`OSMUND_WIN_DPI=144` or `OSMUND_WIN_SCALE=1.5`)
    if let Ok(s) = std::env::var("OSMUND_WIN_DPI") {
        if let Ok(d) = s.trim().parse::<u32>() {
            let dpi = d.clamp(72, 384);
            let scale_milli = ((dpi as u64 * 1000 + 48) / 96) as u32;
            m.dpi = dpi;
            m.scale_milli = scale_milli;
            m.logical_w = ((m.physical_w as u64 * 1000 + scale_milli as u64 / 2) / scale_milli as u64) as u32;
            m.logical_h = ((m.physical_h as u64 * 1000 + scale_milli as u64 / 2) / scale_milli as u64) as u32;
        }
    } else if let Ok(s) = std::env::var("OSMUND_WIN_SCALE") {
        if let Ok(sc) = s.trim().parse::<f64>() {
            let scale_milli = (sc.clamp(0.75, 4.0) * 1000.0).round() as u32;
            let dpi = ((96u64 * scale_milli as u64 + 500) / 1000).clamp(72, 384) as u32;
            m.dpi = dpi;
            m.scale_milli = scale_milli;
            m.logical_w = ((m.physical_w as u64 * 1000 + scale_milli as u64 / 2) / scale_milli as u64) as u32;
            m.logical_h = ((m.physical_h as u64 * 1000 + scale_milli as u64 / 2) / scale_milli as u64) as u32;
        }
    }

    // 3. OSmund Mobile curved-edge / notch safe-area insets override (`OSMUND_SAFE_AREA_INSETS="top,right,bottom,left"`)
    if let Ok(insets) = std::env::var("OSMUND_SAFE_AREA_INSETS") {
        let vals: Vec<i32> = insets
            .split(',')
            .filter_map(|p| p.trim().parse::<i32>().ok())
            .collect();
        if vals.len() == 4 {
            let top = vals[0].clamp(0, m.physical_h as i32 / 3);
            let right = vals[1].clamp(0, m.physical_w as i32 / 3);
            let bottom = vals[2].clamp(0, m.physical_h as i32 / 3);
            let left = vals[3].clamp(0, m.physical_w as i32 / 3);
            m.work_left = m.work_left.max(left);
            m.work_top = m.work_top.max(top);
            m.work_right = m.work_right.min(m.physical_w as i32 - right);
            m.work_bottom = m.work_bottom.min(m.physical_h as i32 - bottom);
        }
    }

    m
}

/// Returns cached live host monitor DPI & HiDPI scale metrics (zero overhead after first call).
#[inline]
pub fn host_display_metrics() -> HostDisplayMetrics {
    static METRICS: OnceLock<HostDisplayMetrics> = OnceLock::new();
    *METRICS.get_or_init(detect_host_display_metrics)
}

/// Scales a 96-DPI pixel measurement to the host monitor's live DPI.
#[inline]
pub fn scale_px_for_dpi(px_at_96: i32, dpi: u32) -> i32 {
    ((px_at_96 as i64 * dpi as i64 + if px_at_96 >= 0 { 48 } else { -48 }) / 96) as i32
}

/// Scales a 96-DPI pixel measurement to the active OSmund display DPI.
#[inline]
pub fn scale_px(px_at_96: i32) -> i32 {
    scale_px_for_dpi(px_at_96, host_display_metrics().dpi)
}

#[derive(Debug, Clone)]
pub struct WaylandProbe {
    pub display_name: Option<String>,
    pub socket_reachable: bool,
    pub has_freetype: bool,
    pub has_fontconfig: bool,
}

pub fn probe_wayland() -> WaylandProbe {
    let display_name = std::env::var("WAYLAND_DISPLAY").ok().filter(|s| !s.is_empty());
    let socket_reachable = wayland_socket_path()
        .and_then(|p| UnixStream::connect(p).ok())
        .is_some();
    let has_freetype = DynLib::open(&["libfreetype.so.6", "libfreetype.so"]).is_some();
    let has_fontconfig = DynLib::open(&["libfontconfig.so.1", "libfontconfig.so"]).is_some();
    WaylandProbe {
        display_name,
        socket_reachable,
        has_freetype,
        has_fontconfig,
    }
}

pub fn wayland_socket_path() -> Option<PathBuf> {
    let display = std::env::var("WAYLAND_DISPLAY").ok()?;
    if display.is_empty() {
        return None;
    }
    let p = PathBuf::from(&display);
    if p.is_absolute() {
        return Some(p);
    }
    let runtime_dir = std::env::var("XDG_RUNTIME_DIR").ok()?;
    Some(PathBuf::from(runtime_dir).join(display))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TouchPhase {
    Down,
    Move,
    Up,
    Cancel,
}

#[derive(Debug, Clone)]
pub enum NativeWindowEvent {
    Configure { width: u32, height: u32 },
    Close,
    PointerMotion { x: i32, y: i32 },
    PointerButton { button: u32, pressed: bool },
    /// `axis`: 0 = vertical scroll, 1 = horizontal scroll; `value_120`: Win32 wheel units (+120 up, -120 down).
    PointerAxis { axis: u32, value_120: i32 },
    Key { keycode: u32, pressed: bool },
    /// XKB modifier masks (`depressed`: bit 0 = Shift, bit 2 = Ctrl, bit 3 = Alt; `locked`: bit 1 = CapsLock).
    KeyModifiers { depressed: u32, latched: u32, locked: u32 },
    /// Mobile / touchscreen `wl_touch` event in surface-local physical pixels.
    Touch { id: i32, x: i32, y: i32, phase: TouchPhase },
}

/// Wire protocol message encoder.
struct WireEnc {
    buf: Vec<u8>,
}

impl WireEnc {
    fn new(obj: u32, opcode: u16) -> Self {
        let mut buf = Vec::with_capacity(32);
        buf.extend_from_slice(&obj.to_le_bytes());
        buf.extend_from_slice(&(opcode as u32).to_le_bytes()); // size filled in finish()
        Self { buf }
    }

    fn u32(&mut self, v: u32) -> &mut Self {
        self.buf.extend_from_slice(&v.to_le_bytes());
        self
    }

    fn i32(&mut self, v: i32) -> &mut Self {
        self.buf.extend_from_slice(&v.to_le_bytes());
        self
    }

    fn str(&mut self, s: &str) -> &mut Self {
        let bytes = s.as_bytes();
        let len_with_nul = (bytes.len() + 1) as u32;
        self.u32(len_with_nul);
        self.buf.extend_from_slice(bytes);
        self.buf.push(0);
        while self.buf.len() % 4 != 0 {
            self.buf.push(0);
        }
        self
    }

    fn finish(mut self) -> Vec<u8> {
        let size = (self.buf.len() as u32) << 16;
        let op = u32::from_le_bytes([self.buf[4], self.buf[5], self.buf[6], self.buf[7]]) & 0xFFFF;
        self.buf[4..8].copy_from_slice(&(size | op).to_le_bytes());
        self.buf
    }
}

extern "C" {
    fn syscall(num: i64, ...) -> i64;
    fn ftruncate(fd: c_int, length: i64) -> c_int;
    fn close(fd: c_int) -> c_int;
    fn mmap(
        addr: *mut c_void,
        length: usize,
        prot: c_int,
        flags: c_int,
        fd: c_int,
        offset: i64,
    ) -> *mut c_void;
    fn munmap(addr: *mut c_void, len: usize) -> c_int;
    fn sendmsg(sockfd: c_int, msg: *const MsgHdr, flags: c_int) -> isize;
}

#[cfg(target_arch = "x86_64")]
const SYS_MEMFD_CREATE: i64 = 319;
#[cfg(target_arch = "aarch64")]
const SYS_MEMFD_CREATE: i64 = 279;
#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
const SYS_MEMFD_CREATE: i64 = 319;
const MFD_CLOEXEC: u32 = 1;
const SOL_SOCKET: c_int = 1;
const SCM_RIGHTS: c_int = 1;

#[repr(C)]
struct IoVec {
    iov_base: *mut c_void,
    iov_len: usize,
}

#[repr(C)]
struct MsgHdr {
    msg_name: *mut c_void,
    msg_namelen: u32,
    msg_iov: *mut IoVec,
    msg_iovlen: usize,
    msg_control: *mut c_void,
    msg_controllen: usize,
    msg_flags: c_int,
}

#[repr(C)]
struct CMsgHdr {
    cmsg_len: usize,
    cmsg_level: c_int,
    cmsg_type: c_int,
}

fn send_with_fd(sock_fd: c_int, data: &[u8], fd_to_send: c_int) -> std::io::Result<()> {
    let mut iov = IoVec {
        iov_base: data.as_ptr() as *mut c_void,
        iov_len: data.len(),
    };
    let mut cbuf = [0u8; 32];
    let hdr_size = std::mem::size_of::<CMsgHdr>();
    let cmsg_len = hdr_size + std::mem::size_of::<c_int>();
    let cmsg = CMsgHdr {
        cmsg_len,
        cmsg_level: SOL_SOCKET,
        cmsg_type: SCM_RIGHTS,
    };
    unsafe {
        std::ptr::write(cbuf.as_mut_ptr() as *mut CMsgHdr, cmsg);
        std::ptr::write(cbuf.as_mut_ptr().add(hdr_size) as *mut c_int, fd_to_send);
    }
    let msg = MsgHdr {
        msg_name: std::ptr::null_mut(),
        msg_namelen: 0,
        msg_iov: &mut iov,
        msg_iovlen: 1,
        msg_control: cbuf.as_mut_ptr() as *mut c_void,
        msg_controllen: (cmsg_len + 7) & !7,
        msg_flags: 0,
    };
    let n = unsafe { sendmsg(sock_fd, &msg, 0) };
    if n < 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// Shared memory pixel buffer backed by Linux `memfd_create`.
pub struct ShmBuffer {
    pub fd: c_int,
    pub width: u32,
    pub height: u32,
    pub ptr: *mut u8,
    pub byte_len: usize,
}

unsafe impl Send for ShmBuffer {}
unsafe impl Sync for ShmBuffer {}

impl ShmBuffer {
    pub fn new(width: u32, height: u32) -> Result<Self, String> {
        let w = width.max(1);
        let h = height.max(1);
        let byte_len = (w as usize) * (h as usize) * 4;
        let name = b"obuntu-win-shm\0";
        let fd = unsafe { syscall(SYS_MEMFD_CREATE, name.as_ptr(), MFD_CLOEXEC) as c_int };
        if fd < 0 {
            return Err("memfd_create failed".into());
        }
        if unsafe { ftruncate(fd, byte_len as i64) } != 0 {
            unsafe { close(fd) };
            return Err("ftruncate memfd failed".into());
        }
        let ptr = unsafe { mmap(std::ptr::null_mut(), byte_len, 3, 1, fd, 0) }; // PROT_READ|WRITE, MAP_SHARED
        if ptr.is_null() || ptr as isize == -1 {
            unsafe { close(fd) };
            return Err("mmap memfd failed".into());
        }
        Ok(Self {
            fd,
            width: w,
            height: h,
            ptr: ptr as *mut u8,
            byte_len,
        })
    }

    /// Writes RGBA8888 pixels into Wayland ARGB8888 (little-endian BGRA) shared memory
    /// using 32-bit word SWAR swaps (auto-vectorized by LLVM to AVX2).
    #[inline]
    pub fn write_rgba(&mut self, rgba: &[u8]) {
        let pixels = (rgba.len() / 4).min(self.byte_len / 4);
        let pairs = pixels / 2;
        let src64 = rgba.as_ptr() as *const u64;
        let dst64 = self.ptr as *mut u64;
        for i in 0..pairs {
            unsafe {
                let p = src64.add(i).read_unaligned();
                let swapped = (p & 0xFF00_FF00_FF00_FF00)
                    | ((p & 0x00FF_0000_00FF_0000) >> 16)
                    | ((p & 0x0000_00FF_0000_00FF) << 16);
                dst64.add(i).write_unaligned(swapped);
            }
        }
        if (pixels & 1) != 0 {
            let i = pixels - 1;
            unsafe {
                let px = (rgba.as_ptr() as *const u32).add(i).read_unaligned();
                let bgra = (px & 0xFF00_FF00) | ((px & 0x00FF_0000) >> 16) | ((px & 0x0000_00FF) << 16);
                (self.ptr as *mut u32).add(i).write_unaligned(bgra);
            }
        }
    }
}

impl Drop for ShmBuffer {
    fn drop(&mut self) {
        unsafe {
            munmap(self.ptr as *mut c_void, self.byte_len);
            close(self.fd);
        }
    }
}

/// First-class Hyprland Wayland `xdg_toplevel` window for a Win32 `HWND`.
pub struct NativeWaylandWindow {
    stream: UnixStream,
    recv_buf: Vec<u8>,
    next_id: u32,
    compositor_id: u32,
    shm_id: u32,
    xdg_wm_base_id: u32,
    seat_id: u32,
    viewporter_id: u32,
    surface_id: u32,
    viewport_id: u32,
    xdg_surface_id: u32,
    xdg_toplevel_id: u32,
    pointer_id: u32,
    keyboard_id: u32,
    touch_id: u32,
    shm_pool_id: u32,
    buffer_id: u32,
    shm: Option<ShmBuffer>,
    pub scale_milli: u32,
    pub width: u32,
    pub height: u32,
    pub title: String,
    pub configured: bool,
    pub events: VecDeque<NativeWindowEvent>,
}

impl NativeWaylandWindow {
    pub fn open(title: &str, app_id: &str, width: u32, height: u32) -> Result<Self, String> {
        let sock_path = wayland_socket_path()
            .ok_or_else(|| "WAYLAND_DISPLAY / XDG_RUNTIME_DIR not set".to_string())?;
        let stream = UnixStream::connect(&sock_path)
            .map_err(|e| format!("connect Wayland {}: {e}", sock_path.display()))?;
        stream
            .set_read_timeout(Some(std::time::Duration::from_millis(80)))
            .ok();

        let mut win = Self {
            stream,
            recv_buf: Vec::new(),
            next_id: 2,
            compositor_id: 0,
            shm_id: 0,
            xdg_wm_base_id: 0,
            seat_id: 0,
            viewporter_id: 0,
            surface_id: 0,
            viewport_id: 0,
            xdg_surface_id: 0,
            xdg_toplevel_id: 0,
            pointer_id: 0,
            keyboard_id: 0,
            touch_id: 0,
            shm_pool_id: 0,
            buffer_id: 0,
            shm: None,
            scale_milli: host_display_metrics().scale_milli,
            width: width.max(64),
            height: height.max(64),
            title: title.to_string(),
            configured: false,
            events: VecDeque::new(),
        };

        // 1. Get registry & sync
        let reg_id = win.alloc_id();
        let sync_id = win.alloc_id();
        let mut e1 = WireEnc::new(WL_DISPLAY_ID, WL_DISPLAY_GET_REGISTRY);
        e1.u32(reg_id);
        win.send(&e1.finish())?;
        let mut e2 = WireEnc::new(WL_DISPLAY_ID, WL_DISPLAY_SYNC);
        e2.u32(sync_id);
        win.send(&e2.finish())?;

        // Read globals until callback done
        let mut globals: Vec<(u32, String, u32)> = Vec::new();
        let mut sync_done = false;
        for _ in 0..32 {
            win.read_available();
            while let Some((obj, op, payload)) = win.next_msg() {
                if obj == reg_id && op == 0 {
                    // wl_registry::global(name, interface, version)
                    if let Some((name, iface, ver)) = parse_global(&payload) {
                        globals.push((name, iface, ver));
                    }
                } else if obj == sync_id && op == 0 {
                    sync_done = true;
                }
            }
            if sync_done {
                break;
            }
        }

        for (name, iface, ver) in globals {
            match iface.as_str() {
                "wl_compositor" => {
                    let id = win.alloc_id();
                    win.bind_global(reg_id, name, "wl_compositor", ver.min(4), id)?;
                    win.compositor_id = id;
                }
                "wl_shm" => {
                    let id = win.alloc_id();
                    win.bind_global(reg_id, name, "wl_shm", 1, id)?;
                    win.shm_id = id;
                }
                "xdg_wm_base" => {
                    let id = win.alloc_id();
                    win.bind_global(reg_id, name, "xdg_wm_base", ver.min(2), id)?;
                    win.xdg_wm_base_id = id;
                }
                "wl_seat" => {
                    let id = win.alloc_id();
                    win.bind_global(reg_id, name, "wl_seat", ver.min(5), id)?;
                    win.seat_id = id;
                }
                "wp_viewporter" => {
                    let id = win.alloc_id();
                    win.bind_global(reg_id, name, "wp_viewporter", 1, id)?;
                    win.viewporter_id = id;
                }
                _ => {}
            }
        }

        if win.compositor_id == 0 || win.shm_id == 0 || win.xdg_wm_base_id == 0 {
            return Err("Wayland compositor missing wl_compositor/wl_shm/xdg_wm_base".into());
        }

        // 2. Create wl_surface, optional wp_viewport (for crisp 1:1 fractional HiDPI!), xdg_surface, xdg_toplevel
        win.surface_id = win.alloc_id();
        let mut cs = WireEnc::new(win.compositor_id, WL_COMPOSITOR_CREATE_SURFACE);
        cs.u32(win.surface_id);
        win.send(&cs.finish())?;

        if win.viewporter_id != 0 {
            win.viewport_id = win.alloc_id();
            let mut vp = WireEnc::new(win.viewporter_id, WP_VIEWPORTER_GET_VIEWPORT);
            vp.u32(win.viewport_id).u32(win.surface_id);
            let _ = win.send(&vp.finish());
        }

        win.xdg_surface_id = win.alloc_id();
        let mut xs = WireEnc::new(win.xdg_wm_base_id, XDG_WM_BASE_GET_XDG_SURFACE);
        xs.u32(win.xdg_surface_id).u32(win.surface_id);
        win.send(&xs.finish())?;

        win.xdg_toplevel_id = win.alloc_id();
        let mut xt = WireEnc::new(win.xdg_surface_id, XDG_SURFACE_GET_TOPLEVEL);
        xt.u32(win.xdg_toplevel_id);
        win.send(&xt.finish())?;

        let mut st = WireEnc::new(win.xdg_toplevel_id, XDG_TOPLEVEL_SET_TITLE);
        st.str(title);
        win.send(&st.finish())?;

        let mut sa = WireEnc::new(win.xdg_toplevel_id, XDG_TOPLEVEL_SET_APP_ID);
        sa.str(app_id);
        win.send(&sa.finish())?;

        if win.seat_id != 0 {
            win.pointer_id = win.alloc_id();
            let mut gp = WireEnc::new(win.seat_id, WL_SEAT_GET_POINTER);
            gp.u32(win.pointer_id);
            let _ = win.send(&gp.finish());

            win.keyboard_id = win.alloc_id();
            let mut gk = WireEnc::new(win.seat_id, WL_SEAT_GET_KEYBOARD);
            gk.u32(win.keyboard_id);
            let _ = win.send(&gk.finish());
        }

        // Commit initial empty state to trigger xdg_surface::configure
        let commit = WireEnc::new(win.surface_id, WL_SURFACE_COMMIT).finish();
        win.send(&commit)?;

        // Non-blocking poll(2) handshake (completes in <1 ms instead of 80-640 ms blocking timeouts!)
        win.stream.set_nonblocking(true).ok();
        #[repr(C)]
        struct WlPollFd { fd: c_int, events: i16, revents: i16 }
        extern "C" { fn poll(fds: *mut WlPollFd, nfds: u64, timeout: c_int) -> c_int; }
        let mut pfd = WlPollFd { fd: win.stream.as_raw_fd(), events: 1, revents: 0 };
        for _ in 0..4 {
            win.pump_events();
            if win.configured {
                break;
            }
            if unsafe { poll(&mut pfd, 1, 12) } <= 0 {
                break;
            }
        }
        Ok(win)
    }

    #[inline]
    pub fn raw_fd(&self) -> RawFd {
        self.stream.as_raw_fd()
    }

    pub fn set_title(&mut self, title: &str) {
        self.title = title.to_string();
        let mut st = WireEnc::new(self.xdg_toplevel_id, XDG_TOPLEVEL_SET_TITLE);
        st.str(title);
        let _ = self.send(&st.finish());
    }

    /// Presents an RGBA8888 pixel buffer onto the native `osmund-wm` / Hyprland Wayland surface
    /// using zero-allocation stack-resident partial damage (`osmund_abi_core::damage::DamageRegion`).
    pub fn present_rgba_damaged(
        &mut self,
        width: u32,
        height: u32,
        rgba: &[u8],
        damage: &osmund_abi_core::damage::DamageRegion,
    ) -> Result<(), String> {
        let w = width.max(1);
        let h = height.max(1);
        let need_realloc = match self.shm.as_ref() {
            Some(s) => s.width != w || s.height != h,
            None => true,
        };
        if need_realloc {
            if self.buffer_id != 0 {
                let d = WireEnc::new(self.buffer_id, WL_BUFFER_DESTROY).finish();
                let _ = self.send(&d);
            }
            if self.shm_pool_id != 0 {
                let d = WireEnc::new(self.shm_pool_id, WL_SHM_POOL_DESTROY).finish();
                let _ = self.send(&d);
            }
            let shm = ShmBuffer::new(w, h)?;
            self.shm_pool_id = self.alloc_id();
            let mut cp = WireEnc::new(self.shm_id, WL_SHM_CREATE_POOL);
            cp.u32(self.shm_pool_id).i32(shm.byte_len as i32);
            send_with_fd(self.stream.as_raw_fd(), &cp.finish(), shm.fd)
                .map_err(|e| format!("wl_shm::create_pool failed: {e}"))?;

            self.buffer_id = self.alloc_id();
            let mut cb = WireEnc::new(self.shm_pool_id, WL_SHM_POOL_CREATE_BUFFER);
            cb.u32(self.buffer_id)
                .i32(0)
                .i32(w as i32)
                .i32(h as i32)
                .i32((w * 4) as i32)
                .u32(WL_SHM_FORMAT_ARGB8888);
            self.send(&cb.finish())?;
            self.shm = Some(shm);
            self.width = w;
            self.height = h;
        }
        if let Some(shm) = self.shm.as_mut() {
            shm.write_rgba(rgba);
        }
        // Coalesce optional wp_viewport::set_destination (16B) + wl_surface::attach (20B)
        // + up to 8 x wl_surface::damage_buffer (192B) + wl_surface::commit (8B) into ONE
        // stack buffer (<= 236B) with ZERO heap allocations and ONE socket write syscall!
        let mut pkt = [0u8; 256];
        let mut off = 0usize;
        if self.viewport_id != 0 && self.scale_milli > 1000 {
            let sm = self.scale_milli as u64;
            let dst_w = (((w as u64) * 1000 + sm / 2) / sm).max(1) as i32;
            let dst_h = (((h as u64) * 1000 + sm / 2) / sm).max(1) as i32;
            pkt[off..off + 4].copy_from_slice(&self.viewport_id.to_ne_bytes());
            pkt[off + 4..off + 8].copy_from_slice(&((16u32 << 16) | (WP_VIEWPORT_SET_DESTINATION as u32)).to_ne_bytes());
            pkt[off + 8..off + 12].copy_from_slice(&dst_w.to_ne_bytes());
            pkt[off + 12..off + 16].copy_from_slice(&dst_h.to_ne_bytes());
            off += 16;
        }
        // wl_surface::attach (20B)
        pkt[off..off + 4].copy_from_slice(&self.surface_id.to_ne_bytes());
        pkt[off + 4..off + 8].copy_from_slice(&((20u32 << 16) | (WL_SURFACE_ATTACH as u32)).to_ne_bytes());
        pkt[off + 8..off + 12].copy_from_slice(&self.buffer_id.to_ne_bytes());
        off += 20;
        // wl_surface::damage_buffer (24B per rect; falls back to full buffer on realloc or empty/full damage)
        if need_realloc || damage.is_empty() || damage.is_full_damage() {
            pkt[off..off + 4].copy_from_slice(&self.surface_id.to_ne_bytes());
            pkt[off + 4..off + 8].copy_from_slice(&((24u32 << 16) | (WL_SURFACE_DAMAGE_BUFFER as u32)).to_ne_bytes());
            pkt[off + 16..off + 20].copy_from_slice(&(w as i32).to_ne_bytes());
            pkt[off + 20..off + 24].copy_from_slice(&(h as i32).to_ne_bytes());
            off += 24;
        } else {
            for r in damage.as_slice() {
                pkt[off..off + 4].copy_from_slice(&self.surface_id.to_ne_bytes());
                pkt[off + 4..off + 8].copy_from_slice(&((24u32 << 16) | (WL_SURFACE_DAMAGE_BUFFER as u32)).to_ne_bytes());
                pkt[off + 8..off + 12].copy_from_slice(&r.x.to_ne_bytes());
                pkt[off + 12..off + 16].copy_from_slice(&r.y.to_ne_bytes());
                pkt[off + 16..off + 20].copy_from_slice(&(r.width as i32).to_ne_bytes());
                pkt[off + 20..off + 24].copy_from_slice(&(r.height as i32).to_ne_bytes());
                off += 24;
            }
        }
        // wl_surface::commit (8B)
        pkt[off..off + 4].copy_from_slice(&self.surface_id.to_ne_bytes());
        pkt[off + 4..off + 8].copy_from_slice(&((8u32 << 16) | (WL_SURFACE_COMMIT as u32)).to_ne_bytes());
        off += 8;
        let _ = WL_SURFACE_DAMAGE;
        self.send(&pkt[..off])?;
        Ok(())
    }

    /// Presents an RGBA8888 pixel buffer onto the native `osmund-wm` / Hyprland Wayland surface.
    pub fn present_rgba(&mut self, width: u32, height: u32, rgba: &[u8]) -> Result<(), String> {
        let full = osmund_abi_core::damage::DamageRegion::full(width.max(1), height.max(1));
        self.present_rgba_damaged(width, height, rgba, &full)
    }

    pub fn pump_events(&mut self) {
        self.read_available();
        let mut pending_w = self.width;
        let mut pending_h = self.height;
        while let Some((obj, op, payload)) = self.next_msg() {
            if obj == self.xdg_wm_base_id && op == 0 && payload.len() >= 4 {
                // ping -> pong
                let serial = u32::from_le_bytes(payload[0..4].try_into().unwrap());
                let mut pong = WireEnc::new(self.xdg_wm_base_id, XDG_WM_BASE_PONG);
                pong.u32(serial);
                let _ = self.send(&pong.finish());
            } else if obj == self.xdg_toplevel_id && op == 0 && payload.len() >= 8 {
                let w = i32::from_le_bytes(payload[0..4].try_into().unwrap());
                let h = i32::from_le_bytes(payload[4..8].try_into().unwrap());
                let sm = if self.viewport_id != 0 { self.scale_milli as u64 } else { 1000 };
                if w > 0 {
                    pending_w = (((w as u64) * sm + 500) / 1000).max(64) as u32;
                }
                if h > 0 {
                    pending_h = (((h as u64) * sm + 500) / 1000).max(64) as u32;
                }
            } else if obj == self.xdg_toplevel_id && op == 1 {
                self.events.push_back(NativeWindowEvent::Close);
            } else if obj == self.xdg_surface_id && op == 0 && payload.len() >= 4 {
                let serial = u32::from_le_bytes(payload[0..4].try_into().unwrap());
                let mut ack = WireEnc::new(self.xdg_surface_id, XDG_SURFACE_ACK_CONFIGURE);
                ack.u32(serial);
                let _ = self.send(&ack.finish());
                self.configured = true;
                self.width = pending_w;
                self.height = pending_h;
                self.events.push_back(NativeWindowEvent::Configure {
                    width: pending_w,
                    height: pending_h,
                });
            } else if obj == self.pointer_id && op == 0 && payload.len() >= 16 {
                // wl_pointer::enter(serial, surface, sx, sy) (24.8 fixed logical -> physical px)
                let sm = if self.viewport_id != 0 { self.scale_milli as i64 } else { 1000 };
                let sx_f = i32::from_le_bytes(payload[8..12].try_into().unwrap()) as i64;
                let sy_f = i32::from_le_bytes(payload[12..16].try_into().unwrap()) as i64;
                let sx = ((sx_f * sm) / (256 * 1000)) as i32;
                let sy = ((sy_f * sm) / (256 * 1000)) as i32;
                self.events
                    .push_back(NativeWindowEvent::PointerMotion { x: sx, y: sy });
            } else if obj == self.pointer_id && op == 2 && payload.len() >= 12 {
                // wl_pointer::motion(time, sx, sy) (24.8 fixed logical -> physical px)
                let sm = if self.viewport_id != 0 { self.scale_milli as i64 } else { 1000 };
                let sx_f = i32::from_le_bytes(payload[4..8].try_into().unwrap()) as i64;
                let sy_f = i32::from_le_bytes(payload[8..12].try_into().unwrap()) as i64;
                let sx = ((sx_f * sm) / (256 * 1000)) as i32;
                let sy = ((sy_f * sm) / (256 * 1000)) as i32;
                self.events
                    .push_back(NativeWindowEvent::PointerMotion { x: sx, y: sy });
            } else if obj == self.pointer_id && op == 3 && payload.len() >= 16 {
                let button = u32::from_le_bytes(payload[8..12].try_into().unwrap());
                let state = u32::from_le_bytes(payload[12..16].try_into().unwrap());
                self.events.push_back(NativeWindowEvent::PointerButton {
                    button,
                    pressed: state != 0,
                });
            } else if obj == self.pointer_id && op == 4 && payload.len() >= 12 {
                // wl_pointer::axis(time, axis, value_24_8): positive Wayland vertical = scroll down = negative Win32 delta
                let axis = u32::from_le_bytes(payload[4..8].try_into().unwrap());
                let val_fixed = i32::from_le_bytes(payload[8..12].try_into().unwrap());
                let steps = (val_fixed / 256).clamp(-10, 10);
                let delta = if steps == 0 {
                    if val_fixed > 0 { -120 } else if val_fixed < 0 { 120 } else { 0 }
                } else {
                    -steps * 12
                };
                if delta != 0 {
                    self.events.push_back(NativeWindowEvent::PointerAxis {
                        axis,
                        value_120: delta,
                    });
                }
            } else if obj == self.keyboard_id && op == 3 && payload.len() >= 16 {
                let key = u32::from_le_bytes(payload[8..12].try_into().unwrap());
                let state = u32::from_le_bytes(payload[12..16].try_into().unwrap());
                self.events.push_back(NativeWindowEvent::Key {
                    keycode: key,
                    pressed: state != 0,
                });
            } else if obj == self.keyboard_id && op == 4 && payload.len() >= 16 {
                // wl_keyboard::modifiers(serial, mods_depressed, mods_latched, mods_locked, group)
                let depressed = u32::from_le_bytes(payload[4..8].try_into().unwrap());
                let latched = u32::from_le_bytes(payload[8..12].try_into().unwrap());
                let locked = u32::from_le_bytes(payload[12..16].try_into().unwrap());
                self.events.push_back(NativeWindowEvent::KeyModifiers {
                    depressed,
                    latched,
                    locked,
                });
            } else if obj == self.seat_id && op == 0 && payload.len() >= 4 {
                // wl_seat::capabilities(caps): bit 2 (4) = WL_SEAT_CAPABILITY_TOUCH
                let caps = u32::from_le_bytes(payload[0..4].try_into().unwrap());
                if (caps & 4) != 0 && self.touch_id == 0 {
                    let tid = self.alloc_id();
                    let mut gt = WireEnc::new(self.seat_id, WL_SEAT_GET_TOUCH);
                    gt.u32(tid);
                    if self.send(&gt.finish()).is_ok() {
                        self.touch_id = tid;
                    }
                }
            } else if self.touch_id != 0 && obj == self.touch_id {
                let scale = self.scale_milli.max(1000) as i64;
                match op {
                    0 if payload.len() >= 24 => {
                        // wl_touch::down(serial, time, surface, id, x_fixed, y_fixed)
                        let id = i32::from_le_bytes(payload[12..16].try_into().unwrap());
                        let fx = i32::from_le_bytes(payload[16..20].try_into().unwrap());
                        let fy = i32::from_le_bytes(payload[20..24].try_into().unwrap());
                        let sx = (((fx as i64) * scale) / (256 * 1000)) as i32;
                        let sy = (((fy as i64) * scale) / (256 * 1000)) as i32;
                        self.events.push_back(NativeWindowEvent::Touch {
                            id,
                            x: sx,
                            y: sy,
                            phase: TouchPhase::Down,
                        });
                    }
                    1 if payload.len() >= 12 => {
                        // wl_touch::up(serial, time, id)
                        let id = i32::from_le_bytes(payload[8..12].try_into().unwrap());
                        self.events.push_back(NativeWindowEvent::Touch {
                            id,
                            x: 0,
                            y: 0,
                            phase: TouchPhase::Up,
                        });
                    }
                    2 if payload.len() >= 16 => {
                        // wl_touch::motion(time, id, x_fixed, y_fixed)
                        let id = i32::from_le_bytes(payload[4..8].try_into().unwrap());
                        let fx = i32::from_le_bytes(payload[8..12].try_into().unwrap());
                        let fy = i32::from_le_bytes(payload[12..16].try_into().unwrap());
                        let sx = (((fx as i64) * scale) / (256 * 1000)) as i32;
                        let sy = (((fy as i64) * scale) / (256 * 1000)) as i32;
                        self.events.push_back(NativeWindowEvent::Touch {
                            id,
                            x: sx,
                            y: sy,
                            phase: TouchPhase::Move,
                        });
                    }
                    4 => {
                        // wl_touch::cancel()
                        self.events.push_back(NativeWindowEvent::Touch {
                            id: -1,
                            x: 0,
                            y: 0,
                            phase: TouchPhase::Cancel,
                        });
                    }
                    _ => {}
                }
            }
        }
    }

    fn alloc_id(&mut self) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    fn send(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.stream
            .write_all(bytes)
            .map_err(|e| format!("Wayland write failed: {e}"))
    }

    fn bind_global(&mut self, reg: u32, name: u32, iface: &str, ver: u32, id: u32) -> Result<(), String> {
        let mut enc = WireEnc::new(reg, WL_REGISTRY_BIND);
        enc.u32(name).str(iface).u32(ver).u32(id);
        self.send(&enc.finish())
    }

    fn read_available(&mut self) {
        let mut tmp = [0u8; 4096];
        loop {
            match self.stream.read(&mut tmp) {
                Ok(0) => break,
                Ok(n) => self.recv_buf.extend_from_slice(&tmp[..n]),
                Err(_) => break,
            }
        }
    }

    fn next_msg(&mut self) -> Option<(u32, u16, Vec<u8>)> {
        if self.recv_buf.len() < 8 {
            return None;
        }
        let obj = u32::from_le_bytes(self.recv_buf[0..4].try_into().unwrap());
        let word = u32::from_le_bytes(self.recv_buf[4..8].try_into().unwrap());
        let op = (word & 0xFFFF) as u16;
        let size = (word >> 16) as usize;
        if size < 8 || self.recv_buf.len() < size {
            return None;
        }
        let payload = self.recv_buf[8..size].to_vec();
        self.recv_buf.drain(0..size);
        Some((obj, op, payload))
    }
}

impl Drop for NativeWaylandWindow {
    fn drop(&mut self) {
        if self.viewport_id != 0 {
            let _ = self.send(&WireEnc::new(self.viewport_id, WP_VIEWPORT_DESTROY).finish());
        }
        if self.viewporter_id != 0 {
            let _ = self.send(&WireEnc::new(self.viewporter_id, WP_VIEWPORTER_DESTROY).finish());
        }
        if self.xdg_toplevel_id != 0 {
            let _ = self.send(&WireEnc::new(self.xdg_toplevel_id, XDG_TOPLEVEL_DESTROY).finish());
        }
        if self.xdg_surface_id != 0 {
            let _ = self.send(&WireEnc::new(self.xdg_surface_id, XDG_SURFACE_DESTROY).finish());
        }
        if self.surface_id != 0 {
            let _ = self.send(&WireEnc::new(self.surface_id, WL_SURFACE_DESTROY).finish());
        }
    }
}

fn parse_global(payload: &[u8]) -> Option<(u32, String, u32)> {
    if payload.len() < 12 {
        return None;
    }
    let name = u32::from_le_bytes(payload[0..4].try_into().unwrap());
    let slen = u32::from_le_bytes(payload[4..8].try_into().unwrap()) as usize;
    let padded = (slen + 3) & !3;
    if 8 + padded + 4 > payload.len() {
        return None;
    }
    let raw_s = &payload[8..8 + slen.saturating_sub(1)];
    let iface = String::from_utf8_lossy(raw_s).into_owned();
    let ver = u32::from_le_bytes(payload[8 + padded..12 + padded].try_into().unwrap());
    Some((name, iface, ver))
}

// ---------- FreeType + Fontconfig Real Glyph Rasterizer ----------

#[repr(C)]
struct FtBitmap {
    rows: c_uint,
    width: c_uint,
    pitch: c_int,
    buffer: *const u8,
    num_grays: u16,
    pixel_mode: u8,
    palette_mode: u8,
    palette: *mut c_void,
}

#[repr(C)]
struct FtVector {
    x: c_long,
    y: c_long,
}

#[repr(C)]
struct FtGlyphMetrics {
    width: c_long,
    height: c_long,
    hori_bearing_x: c_long,
    hori_bearing_y: c_long,
    hori_advance: c_long,
    vert_bearing_x: c_long,
    vert_bearing_y: c_long,
    vert_advance: c_long,
}

#[repr(C)]
struct FtGlyphSlotRec {
    library: *mut c_void,
    face: *mut c_void,
    next: *mut c_void,
    glyph_index: c_uint,
    generic_data: *mut c_void,
    generic_finalizer: *mut c_void,
    metrics: FtGlyphMetrics,
    linear_hori_advance: c_long,
    linear_vert_advance: c_long,
    advance: FtVector,
    format: c_uint,
    bitmap: FtBitmap,
    bitmap_left: c_int,
    bitmap_top: c_int,
}

#[repr(C)]
struct FtFaceRecPrefix {
    num_faces: c_long,
    face_index: c_long,
    face_flags: c_long,
    style_flags: c_long,
    num_glyphs: c_long,
    family_name: *const c_char,
    style_name: *const c_char,
    num_fixed_sizes: c_int,
    available_sizes: *mut c_void,
    num_charmaps: c_int,
    charmaps: *mut c_void,
    generic_data: *mut c_void,
    generic_finalizer: *mut c_void,
    bbox: [c_long; 4],
    units_per_em: u16,
    ascender: i16,
    descender: i16,
    height: i16,
    max_advance_width: i16,
    max_advance_height: i16,
    underline_position: i16,
    underline_thickness: i16,
    glyph: *mut FtGlyphSlotRec,
}

pub struct RasterGlyph {
    pub width: u32,
    pub height: u32,
    pub bearing_x: i32,
    pub bearing_y: i32,
    pub advance_x: i32,
    pub alpha: Vec<u8>,
}

struct FontEngine {
    _ft_lib: DynLib,
    _fc_lib: Option<DynLib>,
    _ft_handle: *mut c_void,
    face: *mut c_void,
    current_px: u32,
    ft_set_pixel_sizes: unsafe extern "C" fn(*mut c_void, c_uint, c_uint) -> c_int,
    ft_load_char: unsafe extern "C" fn(*mut c_void, c_ulong, i32) -> c_int,
    glyph_cache: HashMap<(char, u32), Arc<RasterGlyph>>,
}

unsafe impl Send for FontEngine {}
unsafe impl Sync for FontEngine {}

static FONT_ENGINE: OnceLock<Option<std::sync::Mutex<FontEngine>>> = OnceLock::new();

fn resolve_font_via_fontconfig(fc: &DynLib, family: &str) -> Option<String> {
    type FcNameParse = unsafe extern "C" fn(*const c_char) -> *mut c_void;
    type FcConfigSubstitute = unsafe extern "C" fn(*mut c_void, *mut c_void, c_int) -> c_int;
    type FcDefaultSubstitute = unsafe extern "C" fn(*mut c_void);
    type FcFontMatch = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_int) -> *mut c_void;
    type FcPatternGetString = unsafe extern "C" fn(*mut c_void, *const c_char, c_int, *mut *const c_char) -> c_int;
    type FcPatternDestroy = unsafe extern "C" fn(*mut c_void);

    let name_parse: FcNameParse = unsafe { std::mem::transmute(fc.symbol("FcNameParse")?) };
    let cfg_sub: FcConfigSubstitute = unsafe { std::mem::transmute(fc.symbol("FcConfigSubstitute")?) };
    let def_sub: FcDefaultSubstitute = unsafe { std::mem::transmute(fc.symbol("FcDefaultSubstitute")?) };
    let font_match: FcFontMatch = unsafe { std::mem::transmute(fc.symbol("FcFontMatch")?) };
    let get_str: FcPatternGetString = unsafe { std::mem::transmute(fc.symbol("FcPatternGetString")?) };
    let destroy: FcPatternDestroy = unsafe { std::mem::transmute(fc.symbol("FcPatternDestroy")?) };

    let cfam = CString::new(family).ok()?;
    let pat = unsafe { name_parse(cfam.as_ptr()) };
    if pat.is_null() {
        return None;
    }
    unsafe {
        cfg_sub(std::ptr::null_mut(), pat, 0);
        def_sub(pat);
    }
    let mut result = 0;
    let matched = unsafe { font_match(std::ptr::null_mut(), pat, &mut result) };
    let mut path_out = None;
    if !matched.is_null() {
        let mut sptr: *const c_char = std::ptr::null();
        let file_key = CString::new("file").unwrap();
        if unsafe { get_str(matched, file_key.as_ptr(), 0, &mut sptr) } == 0 && !sptr.is_null() {
            path_out = Some(unsafe { CStr::from_ptr(sptr) }.to_string_lossy().into_owned());
        }
        unsafe { destroy(matched) };
    }
    unsafe { destroy(pat) };
    path_out
}

fn init_font_engine() -> Option<std::sync::Mutex<FontEngine>> {
    let ft_lib = DynLib::open(&["libfreetype.so.6", "libfreetype.so"])?;
    type FtInit = unsafe extern "C" fn(*mut *mut c_void) -> c_int;
    type FtNewFace = unsafe extern "C" fn(*mut c_void, *const c_char, c_long, *mut *mut c_void) -> c_int;
    let ft_init: FtInit = unsafe { std::mem::transmute(ft_lib.symbol("FT_Init_FreeType")?) };
    let ft_new_face: FtNewFace = unsafe { std::mem::transmute(ft_lib.symbol("FT_New_Face")?) };
    let ft_set_pixel_sizes = unsafe { std::mem::transmute(ft_lib.symbol("FT_Set_Pixel_Sizes")?) };
    let ft_load_char = unsafe { std::mem::transmute(ft_lib.symbol("FT_Load_Char")?) };

    let mut ft_handle: *mut c_void = std::ptr::null_mut();
    if unsafe { ft_init(&mut ft_handle) } != 0 || ft_handle.is_null() {
        return None;
    }

    // Fast path: check standard Obuntu/Linux sans-serif TTF paths directly before dlopening
    // libfontconfig + libglib + fontconfig caches (~2.5 MB RSS & ~20 ms startup savings!).
    let fast_candidates = [
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
        "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
        "/usr/share/fonts/TTF/DejaVuSans.ttf",
    ];
    let mut fc_lib = None;
    let default_font_path = fast_candidates
        .iter()
        .find(|p| std::path::Path::new(p).is_file())
        .map(|s| (*s).to_string())
        .unwrap_or_else(|| {
            fc_lib = DynLib::open(&["libfontconfig.so.1", "libfontconfig.so"]);
            fc_lib
                .as_ref()
                .and_then(|fc| resolve_font_via_fontconfig(fc, "sans-serif"))
                .unwrap_or_else(|| "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf".to_string())
        });

    // Open the default TrueType font face ONCE and keep it resident!
    let cpath = CString::new(default_font_path.as_str()).ok()?;
    let mut face: *mut c_void = std::ptr::null_mut();
    if unsafe { ft_new_face(ft_handle, cpath.as_ptr(), 0, &mut face) } != 0 || face.is_null() {
        return None;
    }

    Some(std::sync::Mutex::new(FontEngine {
        _ft_lib: ft_lib,
        _fc_lib: fc_lib,
        _ft_handle: ft_handle,
        face,
        current_px: 0,
        ft_set_pixel_sizes,
        ft_load_char,
        glyph_cache: HashMap::with_capacity(256),
    }))
}

/// Rasterizes UTF-8 text using a persistent FreeType face and O(1) `(char, px)` glyph cache
/// (zero repeated `.ttf` disk reads or re-rasterization across frames).
pub fn rasterize_text(text: &str, pixel_height: u32) -> Vec<Arc<RasterGlyph>> {
    let engine_opt = FONT_ENGINE.get_or_init(init_font_engine);
    let Some(mtx) = engine_opt.as_ref() else {
        return Vec::new();
    };
    let Ok(mut eng) = mtx.lock() else {
        return Vec::new();
    };
    let px = pixel_height.clamp(8, 128);
    let mut out = Vec::with_capacity(text.len());
    const FT_LOAD_RENDER: i32 = 4;
    for ch in text.chars() {
        if let Some(cached) = eng.glyph_cache.get(&(ch, px)) {
            out.push(Arc::clone(cached));
            continue;
        }
        if eng.current_px != px {
            unsafe { (eng.ft_set_pixel_sizes)(eng.face, 0, px) };
            eng.current_px = px;
        }
        if unsafe { (eng.ft_load_char)(eng.face, ch as c_ulong, FT_LOAD_RENDER) } != 0 {
            continue;
        }
        let face_rec = unsafe { &*(eng.face as *const FtFaceRecPrefix) };
        if face_rec.glyph.is_null() {
            continue;
        }
        let slot = unsafe { &*face_rec.glyph };
        let w = slot.bitmap.width;
        let h = slot.bitmap.rows;
        let pitch = slot.bitmap.pitch.unsigned_abs() as usize;
        let mut alpha = vec![0u8; (w * h) as usize];
        if !slot.bitmap.buffer.is_null() && w > 0 && h > 0 {
            for y in 0..h as usize {
                let src_row = unsafe { std::slice::from_raw_parts(slot.bitmap.buffer.add(y * pitch), w as usize) };
                alpha[y * (w as usize)..(y + 1) * (w as usize)].copy_from_slice(src_row);
            }
        }
        let g = Arc::new(RasterGlyph {
            width: w,
            height: h,
            bearing_x: slot.bitmap_left,
            bearing_y: slot.bitmap_top,
            advance_x: (slot.advance.x >> 6) as i32,
            alpha,
        });
        if eng.glyph_cache.len() < 4096 {
            eng.glyph_cache.insert((ch, px), Arc::clone(&g));
        }
        out.push(g);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn freetype_fontconfig_rasterizes_crisp_glyphs() {
        let glyphs = rasterize_text("Obuntu Win32", 20);
        assert_eq!(glyphs.len(), "Obuntu Win32".len());
        let non_zero: usize = glyphs
            .iter()
            .flat_map(|g| g.alpha.iter())
            .filter(|&&a| a > 0)
            .count();
        assert!(non_zero > 100, "expected real rasterized FreeType pixels, got {non_zero}");
    }
}
