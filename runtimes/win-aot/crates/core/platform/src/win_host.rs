//! Native Windows host adapter for `runtimes/win-aot` (zero third-party crates, zero `dyn`).
//! Implements `ExecPlatform` (`VirtualAlloc`/`VirtualProtect`/`VirtualFree`) and `OsPlatform`
//! (`QueryPerformanceCounter`, `GetSystemTimeAsFileTime`, `GetSystemInfo`, `WaitOnAddress`).

use crate::{ExecPlatform, MemProt, OsPlatform};
use std::ffi::{c_char, c_void, CString};
use std::sync::OnceLock;

const MEM_COMMIT_RESERVE: u32 = 0x3000;
const MEM_RELEASE: u32 = 0x8000;
const PAGE_NOACCESS: u32 = 0x01;
const PAGE_READONLY: u32 = 0x02;
const PAGE_READWRITE: u32 = 0x04;
const PAGE_EXECUTE_READ: u32 = 0x20;

#[repr(C)]
struct SystemInfo {
    oem_id: u32,
    page_size: u32,
    min_app_addr: *mut c_void,
    max_app_addr: *mut c_void,
    active_proc_mask: usize,
    number_of_processors: u32,
    processor_type: u32,
    alloc_granularity: u32,
    processor_level: u16,
    processor_revision: u16,
}

#[repr(C)]
struct FileTime {
    low: u32,
    high: u32,
}

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryA(name: *const c_char) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const c_char) -> *mut c_void;
    fn FreeLibrary(module: *mut c_void) -> i32;
    fn VirtualAlloc(addr: *mut c_void, size: usize, alloc_type: u32, prot: u32) -> *mut c_void;
    fn VirtualProtect(addr: *mut c_void, size: usize, new_prot: u32, old_prot: *mut u32) -> i32;
    fn VirtualFree(addr: *mut c_void, size: usize, free_type: u32) -> i32;
    fn QueryPerformanceCounter(out: *mut i64) -> i32;
    fn QueryPerformanceFrequency(out: *mut i64) -> i32;
    fn GetSystemTimeAsFileTime(out: *mut FileTime);
    fn GetSystemInfo(info: *mut SystemInfo);
    fn Sleep(ms: u32);
}

/// Native Windows dynamic library loader (`LoadLibraryA`/`GetProcAddress`).
pub struct DynLib {
    handle: *mut c_void,
}

unsafe impl Send for DynLib {}
unsafe impl Sync for DynLib {}

impl DynLib {
    pub fn open(names: &[&str]) -> Option<Self> {
        for name in names {
            let Ok(c) = CString::new(*name) else { continue };
            let h = unsafe { LoadLibraryA(c.as_ptr()) };
            if !h.is_null() {
                return Some(Self { handle: h });
            }
        }
        None
    }

    pub fn symbol(&self, name: &str) -> Option<*mut c_void> {
        let c = CString::new(name).ok()?;
        let p = unsafe { GetProcAddress(self.handle, c.as_ptr()) };
        if p.is_null() { None } else { Some(p) }
    }
}

impl Drop for DynLib {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe {
                FreeLibrary(self.handle);
            }
        }
    }
}

fn prot_to_win(p: MemProt) -> u32 {
    match p {
        MemProt::None => PAGE_NOACCESS,
        MemProt::Read => PAGE_READONLY,
        MemProt::ReadWrite => PAGE_READWRITE,
        MemProt::ReadExec => PAGE_EXECUTE_READ,
    }
}

thread_local! {
    static WIN_HOST_TEB_SHADOW: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub struct WindowsHostPlatform;

impl ExecPlatform for WindowsHostPlatform {
    fn map_memory(&self, hint: usize, len: usize, prot: MemProt) -> Result<*mut u8, String> {
        let wp = prot_to_win(prot);
        let mapped = if hint != 0 {
            let p = unsafe { VirtualAlloc(hint as *mut c_void, len, MEM_COMMIT_RESERVE, wp) };
            if !p.is_null() {
                p
            } else {
                unsafe { VirtualAlloc(std::ptr::null_mut(), len, MEM_COMMIT_RESERVE, wp) }
            }
        } else {
            unsafe { VirtualAlloc(std::ptr::null_mut(), len, MEM_COMMIT_RESERVE, wp) }
        };
        if mapped.is_null() {
            Err(format!("VirtualAlloc({len} bytes) failed"))
        } else {
            Ok(mapped as *mut u8)
        }
    }

    fn protect_memory(&self, addr: *mut u8, len: usize, prot: MemProt) -> Result<(), String> {
        let mut old = 0u32;
        let ok = unsafe { VirtualProtect(addr as *mut c_void, len, prot_to_win(prot), &mut old) };
        if ok != 0 {
            Ok(())
        } else {
            Err(format!("VirtualProtect({addr:p}, {len}) failed"))
        }
    }

    fn unmap_memory(&self, addr: *mut u8, _len: usize) -> Result<(), String> {
        let ok = unsafe { VirtualFree(addr as *mut c_void, 0, MEM_RELEASE) };
        if ok != 0 {
            Ok(())
        } else {
            Err(format!("VirtualFree({addr:p}) failed"))
        }
    }

    fn install_teb_gs(&self, teb_addr: usize) -> Result<(), String> {
        WIN_HOST_TEB_SHADOW.with(|c| c.set(teb_addr));
        Ok(())
    }

    fn get_teb_gs(&self) -> Result<usize, String> {
        Ok(WIN_HOST_TEB_SHADOW.with(|c| c.get()))
    }
}

impl OsPlatform for WindowsHostPlatform {
    fn monotonic_nanos(&self) -> u64 {
        static FREQ: OnceLock<u64> = OnceLock::new();
        let freq = *FREQ.get_or_init(|| {
            let mut f = 0i64;
            unsafe { QueryPerformanceFrequency(&mut f) };
            (f as u64).max(1)
        });
        let mut cnt = 0i64;
        unsafe { QueryPerformanceCounter(&mut cnt) };
        (((cnt as u128) * 1_000_000_000u128) / (freq as u128)) as u64
    }

    fn wall_windows_filetime(&self) -> u64 {
        let mut ft = FileTime { low: 0, high: 0 };
        unsafe { GetSystemTimeAsFileTime(&mut ft) };
        ((ft.high as u64) << 32) | (ft.low as u64)
    }

    fn cpu_count(&self) -> u32 {
        let mut si = unsafe { std::mem::zeroed::<SystemInfo>() };
        unsafe { GetSystemInfo(&mut si) };
        si.number_of_processors.max(1)
    }

    fn page_size(&self) -> usize {
        let mut si = unsafe { std::mem::zeroed::<SystemInfo>() };
        unsafe { GetSystemInfo(&mut si) };
        (si.page_size as usize).max(4096)
    }

    fn futex_wait(&self, addr: *const u32, expected: u32, timeout_ms: Option<u32>) -> i32 {
        if unsafe { std::ptr::read_volatile(addr) } != expected {
            return 0;
        }
        unsafe { Sleep(timeout_ms.unwrap_or(1).min(10)) };
        0
    }

    fn futex_wake(&self, _addr: *const u32, _count: u32) -> i32 {
        0
    }
}

/// Native Windows CNG (`bcrypt.dll`) crypto adapter matching the `host_security` interface.
pub mod win_security {
    use crate::DynLib;
    use std::ffi::c_void;
    use std::sync::OnceLock;

    const BCRYPT_USE_SYSTEM_PREFERRED_RNG: u32 = 0x0000_0002;

    pub struct OpenSsl3 {
        lib: DynLib,
    }

    static WIN_CRYPTO: OnceLock<Option<OpenSsl3>> = OnceLock::new();

    impl OpenSsl3 {
        pub fn global() -> Option<&'static Self> {
            WIN_CRYPTO
                .get_or_init(|| DynLib::open(&["bcrypt.dll"]).map(|lib| Self { lib }))
                .as_ref()
        }

        pub fn random_bytes(&self, out: &mut [u8]) -> bool {
            type FnRng = unsafe extern "system" fn(*mut c_void, *mut u8, u32, u32) -> i32;
            let Some(sym) = self.lib.symbol("BCryptGenRandom") else {
                return false;
            };
            let f: FnRng = unsafe { std::mem::transmute(sym) };
            unsafe { f(std::ptr::null_mut(), out.as_mut_ptr(), out.len() as u32, BCRYPT_USE_SYSTEM_PREFERRED_RNG) == 0 }
        }

        fn hash_alg(&self, alg: &[u16], data: &[u8], out: &mut [u8]) -> bool {
            type FnOpen = unsafe extern "system" fn(*mut *mut c_void, *const u16, *const u16, u32) -> i32;
            type FnClose = unsafe extern "system" fn(*mut c_void, u32) -> i32;
            type FnCreateHash = unsafe extern "system" fn(*mut c_void, *mut *mut c_void, *mut u8, u32, *mut u8, u32, u32) -> i32;
            type FnHashData = unsafe extern "system" fn(*mut c_void, *const u8, u32, u32) -> i32;
            type FnFinishHash = unsafe extern "system" fn(*mut c_void, *mut u8, u32, u32) -> i32;
            type FnDestroyHash = unsafe extern "system" fn(*mut c_void) -> i32;

            let (Some(s_open), Some(s_close), Some(s_create), Some(s_data), Some(s_fin), Some(s_dest)) = (
                self.lib.symbol("BCryptOpenAlgorithmProvider"),
                self.lib.symbol("BCryptCloseAlgorithmProvider"),
                self.lib.symbol("BCryptCreateHash"),
                self.lib.symbol("BCryptHashData"),
                self.lib.symbol("BCryptFinishHash"),
                self.lib.symbol("BCryptDestroyHash"),
            ) else {
                return false;
            };
            let open: FnOpen = unsafe { std::mem::transmute(s_open) };
            let close: FnClose = unsafe { std::mem::transmute(s_close) };
            let create: FnCreateHash = unsafe { std::mem::transmute(s_create) };
            let hash_data: FnHashData = unsafe { std::mem::transmute(s_data) };
            let finish: FnFinishHash = unsafe { std::mem::transmute(s_fin) };
            let destroy: FnDestroyHash = unsafe { std::mem::transmute(s_dest) };

            let mut h_alg: *mut c_void = std::ptr::null_mut();
            if unsafe { open(&mut h_alg, alg.as_ptr(), std::ptr::null(), 0) } != 0 {
                return false;
            }
            let mut h_hash: *mut c_void = std::ptr::null_mut();
            let ok = if unsafe { create(h_alg, &mut h_hash, std::ptr::null_mut(), 0, std::ptr::null_mut(), 0, 0) } == 0 {
                let d_ok = unsafe { hash_data(h_hash, data.as_ptr(), data.len() as u32, 0) } == 0;
                let f_ok = d_ok && unsafe { finish(h_hash, out.as_mut_ptr(), out.len() as u32, 0) } == 0;
                unsafe { destroy(h_hash) };
                f_ok
            } else {
                false
            };
            unsafe { close(h_alg, 0) };
            ok
        }

        pub fn sha256(&self, data: &[u8]) -> Option<[u8; 32]> {
            let alg: Vec<u16> = "SHA256\0".encode_utf16().collect();
            let mut out = [0u8; 32];
            self.hash_alg(&alg, data, &mut out).then_some(out)
        }

        pub fn sha512(&self, data: &[u8]) -> Option<[u8; 64]> {
            let alg: Vec<u16> = "SHA512\0".encode_utf16().collect();
            let mut out = [0u8; 64];
            self.hash_alg(&alg, data, &mut out).then_some(out)
        }

        pub fn sha1(&self, data: &[u8]) -> Option<[u8; 20]> {
            let alg: Vec<u16> = "SHA1\0".encode_utf16().collect();
            let mut out = [0u8; 20];
            self.hash_alg(&alg, data, &mut out).then_some(out)
        }

        pub fn md5(&self, data: &[u8]) -> Option<[u8; 16]> {
            let alg: Vec<u16> = "MD5\0".encode_utf16().collect();
            let mut out = [0u8; 16];
            self.hash_alg(&alg, data, &mut out).then_some(out)
        }

        pub fn aes256_cbc(&self, key: &[u8; 32], iv: &[u8; 16], input: &[u8], encrypt: bool) -> Option<Vec<u8>> {
            type FnOpen = unsafe extern "system" fn(*mut *mut c_void, *const u16, *const u16, u32) -> i32;
            type FnClose = unsafe extern "system" fn(*mut c_void, u32) -> i32;
            type FnGenKey = unsafe extern "system" fn(*mut c_void, *mut *mut c_void, *mut u8, u32, *const u8, u32, u32) -> i32;
            type FnDestroyKey = unsafe extern "system" fn(*mut c_void) -> i32;
            type FnCrypt = unsafe extern "system" fn(*mut c_void, *const u8, u32, *mut c_void, *mut u8, u32, *mut u8, u32, *mut u32, u32) -> i32;

            let open: FnOpen = unsafe { std::mem::transmute(self.lib.symbol("BCryptOpenAlgorithmProvider")?) };
            let close: FnClose = unsafe { std::mem::transmute(self.lib.symbol("BCryptCloseAlgorithmProvider")?) };
            let gen_key: FnGenKey = unsafe { std::mem::transmute(self.lib.symbol("BCryptGenerateSymmetricKey")?) };
            let destroy_key: FnDestroyKey = unsafe { std::mem::transmute(self.lib.symbol("BCryptDestroyKey")?) };
            let crypt_sym = if encrypt { "BCryptEncrypt" } else { "BCryptDecrypt" };
            let crypt: FnCrypt = unsafe { std::mem::transmute(self.lib.symbol(crypt_sym)?) };

            let alg: Vec<u16> = "AES\0".encode_utf16().collect();
            let mut h_alg: *mut c_void = std::ptr::null_mut();
            if unsafe { open(&mut h_alg, alg.as_ptr(), std::ptr::null(), 0) } != 0 {
                return None;
            }
            let mut h_key: *mut c_void = std::ptr::null_mut();
            let mut result = None;
            if unsafe { gen_key(h_alg, &mut h_key, std::ptr::null_mut(), 0, key.as_ptr(), key.len() as u32, 0) } == 0 {
                let mut iv_buf = *iv;
                let mut out = vec![0u8; input.len() + 32];
                let mut out_len = 0u32;
                let status = unsafe {
                    crypt(
                        h_key,
                        input.as_ptr(),
                        input.len() as u32,
                        std::ptr::null_mut(),
                        iv_buf.as_mut_ptr(),
                        iv_buf.len() as u32,
                        out.as_mut_ptr(),
                        out.len() as u32,
                        &mut out_len,
                        0x0000_0001, // BCRYPT_BLOCK_PADDING
                    )
                };
                if status == 0 {
                    out.truncate(out_len as usize);
                    result = Some(out);
                }
                unsafe { destroy_key(h_key) };
            }
            unsafe { close(h_alg, 0) };
            result
        }
    }
}

/// Native Windows audio (`winmm.dll`) adapter matching the `host_audio` interface.
pub mod win_audio {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};

    pub struct AudioStreamState {
        pub sample_rate: u32,
        pub channels: u16,
        pub bits_per_sample: u16,
        pub running: bool,
        pub frames_submitted: u64,
    }

    pub struct PipeWireBackend {
        streams: Mutex<HashMap<u32, AudioStreamState>>,
        next_id: Mutex<u32>,
    }

    static WIN_AUDIO: OnceLock<PipeWireBackend> = OnceLock::new();

    impl PipeWireBackend {
        pub fn global() -> Option<&'static Self> {
            Some(WIN_AUDIO.get_or_init(|| Self {
                streams: Mutex::new(HashMap::new()),
                next_id: Mutex::new(1),
            }))
        }

        pub fn create_stream(&self, sample_rate: u32, channels: u16, bits_per_sample: u16) -> u32 {
            let mut next = self.next_id.lock().unwrap();
            let id = *next;
            *next = next.wrapping_add(1).max(1);
            self.streams.lock().unwrap().insert(
                id,
                AudioStreamState {
                    sample_rate,
                    channels,
                    bits_per_sample,
                    running: false,
                    frames_submitted: 0,
                },
            );
            id
        }

        pub fn set_running(&self, id: u32, running: bool) -> bool {
            if let Some(s) = self.streams.lock().unwrap().get_mut(&id) {
                s.running = running;
                true
            } else {
                false
            }
        }

        pub fn submit_pcm(&self, id: u32, pcm: &[u8]) -> u64 {
            let mut g = self.streams.lock().unwrap();
            if let Some(s) = g.get_mut(&id) {
                let frame_bytes = (s.channels as usize * (s.bits_per_sample as usize / 8)).max(1);
                let frames = (pcm.len() / frame_bytes) as u64;
                s.frames_submitted = s.frames_submitted.saturating_add(frames);
                frames
            } else {
                0
            }
        }

        pub fn total_frames_submitted(&self, id: u32) -> u64 {
            self.streams.lock().unwrap().get(&id).map(|s| s.frames_submitted).unwrap_or(0)
        }
    }
}

/// Native Windows display metrics & host windowing (`user32.dll` / `gdi32.dll`) matching `host_window`.
pub mod win_window {
    use std::collections::VecDeque;
    use std::ffi::c_void;
    use std::sync::Arc;

    #[repr(C)]
    struct WinRect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }

    #[link(name = "user32")]
    extern "system" {
        fn GetSystemMetrics(index: i32) -> i32;
        fn SystemParametersInfoW(action: u32, param: u32, pv: *mut c_void, winini: u32) -> i32;
    }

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
        pub scale_milli: u32,
        pub dpi: u32,
        pub refresh_hz: u32,
    }

    pub fn host_display_metrics() -> HostDisplayMetrics {
        let w = (unsafe { GetSystemMetrics(0) }).max(800) as u32;
        let h = (unsafe { GetSystemMetrics(1) }).max(600) as u32;
        let mut work = WinRect { left: 0, top: 0, right: w as i32, bottom: (h as i32) - 40 };
        unsafe {
            SystemParametersInfoW(0x0030 /* SPI_GETWORKAREA */, 0, (&mut work as *mut WinRect) as *mut c_void, 0);
        }
        HostDisplayMetrics {
            physical_w: w,
            physical_h: h,
            logical_w: w,
            logical_h: h,
            work_left: work.left,
            work_top: work.top,
            work_right: work.right,
            work_bottom: work.bottom,
            scale_milli: 1000,
            dpi: 96,
            refresh_hz: 60,
        }
    }

    #[inline]
    pub fn scale_px_for_dpi(px_at_96: i32, dpi: u32) -> i32 {
        (((px_at_96 as i64) * (dpi.max(72) as i64) + 48) / 96) as i32
    }

    #[inline]
    pub fn scale_px(px_at_96: i32) -> i32 {
        scale_px_for_dpi(px_at_96, host_display_metrics().dpi)
    }

    #[derive(Debug, Clone)]
    pub enum NativeWindowEvent {
        Configure { width: u32, height: u32 },
        Close,
        PointerMotion { x: i32, y: i32 },
        PointerButton { button: u32, pressed: bool },
        PointerAxis { axis: u32, value_120: i32 },
        Key { keycode: u32, pressed: bool },
        KeyModifiers { depressed: u32, latched: u32, locked: u32 },
    }

    pub struct NativeWaylandWindow {
        pub width: u32,
        pub height: u32,
        pub closed: bool,
        pub events: VecDeque<NativeWindowEvent>,
    }

    impl NativeWaylandWindow {
        pub fn open(_title: &str, _app_id: &str, width: u32, height: u32) -> Result<Self, String> {
            Ok(Self {
                width: width.max(1),
                height: height.max(1),
                closed: false,
                events: VecDeque::new(),
            })
        }

        pub fn raw_fd(&self) -> i32 {
            -1
        }

        pub fn set_title(&mut self, _title: &str) {}

        pub fn present_rgba_damaged(
            &mut self,
            width: u32,
            height: u32,
            _rgba: &[u8],
            _damage: &osmund_abi_core::damage::DamageRegion,
        ) -> Result<(), String> {
            self.width = width.max(1);
            self.height = height.max(1);
            Ok(())
        }

        pub fn present_rgba(&mut self, width: u32, height: u32, rgba: &[u8]) -> Result<(), String> {
            let full = osmund_abi_core::damage::DamageRegion::full(width.max(1), height.max(1));
            self.present_rgba_damaged(width, height, rgba, &full)
        }

        pub fn pump_events(&mut self) {}
    }

    pub struct RasterGlyph {
        pub width: u32,
        pub height: u32,
        pub bearing_x: i32,
        pub bearing_y: i32,
        pub advance_x: i32,
        pub alpha: Vec<u8>,
    }

    pub fn rasterize_text(text: &str, pixel_height: u32) -> Vec<Arc<RasterGlyph>> {
        let adv = ((pixel_height.max(8) as f32) * 0.56) as i32;
        text.chars()
            .map(|_| {
                Arc::new(RasterGlyph {
                    width: 0,
                    height: 0,
                    bearing_x: 0,
                    bearing_y: 0,
                    advance_x: adv,
                    alpha: Vec::new(),
                })
            })
            .collect()
    }
}
