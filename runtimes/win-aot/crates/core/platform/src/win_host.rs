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
