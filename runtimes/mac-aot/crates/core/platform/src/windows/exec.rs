//! Native Windows `HostExec`: W^X `VirtualAlloc`/`VirtualProtect`, zero-copy
//! `CreateFileMappingW` + `MapViewOfFile`, Vectored Exception Handling (VEH),
//! Win32 TLS (`TlsAlloc`), and `LoadLibraryW`/`GetProcAddress`.

#![allow(non_snake_case, non_camel_case_types)]

use crate::spec::to_wide;
use super::win32_ffi::{
    get_proc, load_dll, CloseHandle, FreeLibrary, GetLastError, BOOL, DWORD, HANDLE,
};
use crate::{
    AltStackGuard, FaultAction, FaultHandler, FaultInfo, FileMapping, HostAbi, HostExec, LibHandle,
    MemProt,
};
use std::ffi::c_void;
use std::fs::File;
use std::os::windows::io::AsRawHandle;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;

const MEM_COMMIT: DWORD = 0x1000;
const MEM_RESERVE: DWORD = 0x2000;
const MEM_RELEASE: DWORD = 0x8000;

const PAGE_NOACCESS: DWORD = 0x01;
const PAGE_READONLY: DWORD = 0x02;
const PAGE_READWRITE: DWORD = 0x04;
const PAGE_WRITECOPY: DWORD = 0x08;
const PAGE_EXECUTE_READ: DWORD = 0x20;

const FILE_MAP_COPY: DWORD = 0x0001;
const FILE_MAP_READ: DWORD = 0x0004;
const FILE_MAP_EXECUTE: DWORD = 0x0020;

const GENERIC_READ: DWORD = 0x8000_0000;
const GENERIC_EXECUTE: DWORD = 0x2000_0000;
const FILE_SHARE_READ: DWORD = 0x0000_0001;
const FILE_SHARE_WRITE: DWORD = 0x0000_0002;
const FILE_SHARE_DELETE: DWORD = 0x0000_0004;
const ERROR_ACCESS_DENIED: DWORD = 5;
const INVALID_HANDLE_VALUE: HANDLE = (-1isize) as HANDLE;

const EXCEPTION_CONTINUE_EXECUTION: i32 = -1;
const EXCEPTION_CONTINUE_SEARCH: i32 = 0;
const EXCEPTION_ACCESS_VIOLATION: u32 = 0xC000_0005;

#[repr(C)]
struct SYSTEM_INFO {
    dwOemId: DWORD,
    dwPageSize: DWORD,
    lpMinimumApplicationAddress: *mut c_void,
    lpMaximumApplicationAddress: *mut c_void,
    dwActiveProcessorMask: usize,
    dwNumberOfProcessors: DWORD,
    dwProcessorType: DWORD,
    dwAllocationGranularity: DWORD,
    wProcessorLevel: u16,
    wProcessorRevision: u16,
}

#[repr(C)]
struct EXCEPTION_RECORD {
    ExceptionCode: u32,
    ExceptionFlags: u32,
    ExceptionRecord: *mut EXCEPTION_RECORD,
    ExceptionAddress: *mut c_void,
    NumberParameters: u32,
    _pad: u32,
    ExceptionInformation: [usize; 15],
}

#[repr(C)]
struct EXCEPTION_POINTERS {
    ExceptionRecord: *mut EXCEPTION_RECORD,
    ContextRecord: *mut c_void,
}

type PVECTORED_EXCEPTION_HANDLER = unsafe extern "system" fn(*mut EXCEPTION_POINTERS) -> i32;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetSystemInfo(lpSystemInfo: *mut SYSTEM_INFO);
    fn VirtualAlloc(lpAddress: *mut c_void, dwSize: usize, flAllocationType: DWORD, flProtect: DWORD) -> *mut c_void;
    fn VirtualProtect(lpAddress: *mut c_void, dwSize: usize, flNewProtect: DWORD, lpflOldProtect: *mut DWORD) -> BOOL;
    fn VirtualFree(lpAddress: *mut c_void, dwSize: usize, dwFreeType: DWORD) -> BOOL;
    fn CreateFileMappingW(
        hFile: HANDLE,
        lpFileMappingAttributes: *mut c_void,
        flProtect: DWORD,
        dwMaximumSizeHigh: DWORD,
        dwMaximumSizeLow: DWORD,
        lpName: *const u16,
    ) -> HANDLE;
    fn MapViewOfFile(
        hFileMappingObject: HANDLE,
        dwDesiredAccess: DWORD,
        dwFileOffsetHigh: DWORD,
        dwFileOffsetLow: DWORD,
        dwNumberOfBytesToMap: usize,
    ) -> *mut c_void;
    fn UnmapViewOfFile(lpBaseAddress: *const c_void) -> BOOL;
    fn ReOpenFile(
        hOriginalFile: HANDLE,
        dwDesiredAccess: DWORD,
        dwShareMode: DWORD,
        dwFlagsAndAttributes: DWORD,
    ) -> HANDLE;
    fn AddVectoredExceptionHandler(First: u32, Handler: PVECTORED_EXCEPTION_HANDLER) -> *mut c_void;
    fn SetThreadStackGuarantee(StackSizeInBytes: *mut u32) -> BOOL;
    fn TlsAlloc() -> DWORD;
    fn TlsGetValue(dwTlsIndex: DWORD) -> *mut c_void;
    fn TlsSetValue(dwTlsIndex: DWORD, lpTlsValue: *mut c_void) -> BOOL;
}

static VEH_HANDLER: AtomicUsize = AtomicUsize::new(0);
static DARWIN_TLS_SLOT: OnceLock<DWORD> = OnceLock::new();

fn to_win_page_prot(prot: MemProt) -> DWORD {
    match prot {
        MemProt::None => PAGE_NOACCESS,
        MemProt::Read => PAGE_READONLY,
        MemProt::ReadWrite => PAGE_READWRITE,
        MemProt::ReadExec => PAGE_EXECUTE_READ,
    }
}

unsafe fn unmap_win_file_view(ptr: *mut u8, _len: usize, mapping_handle: usize) {
    unsafe {
        if !ptr.is_null() {
            UnmapViewOfFile(ptr as *const c_void);
        }
        if mapping_handle != 0 {
            CloseHandle(mapping_handle as HANDLE);
        }
    }
}

unsafe extern "system" fn win_veh_trampoline(ep: *mut EXCEPTION_POINTERS) -> i32 {
    let raw = VEH_HANDLER.load(Ordering::Acquire);
    if raw == 0 || ep.is_null() {
        return EXCEPTION_CONTINUE_SEARCH;
    }
    let rec = unsafe { (*ep).ExceptionRecord };
    if rec.is_null() {
        return EXCEPTION_CONTINUE_SEARCH;
    }
    let (code, ip, addr, is_write) = unsafe {
        let r = &*rec;
        let addr = if r.ExceptionCode == EXCEPTION_ACCESS_VIOLATION && r.NumberParameters >= 2 {
            r.ExceptionInformation[1] as u64
        } else {
            0
        };
        let is_write = r.ExceptionCode == EXCEPTION_ACCESS_VIOLATION
            && r.NumberParameters >= 1
            && r.ExceptionInformation[0] == 1;
        (r.ExceptionCode, r.ExceptionAddress as u64, addr, is_write)
    };
    let handler: FaultHandler = unsafe { std::mem::transmute(raw) };
    let info = FaultInfo { ip, addr, code, is_write };
    match handler(&info) {
        FaultAction::ContinueExecution => EXCEPTION_CONTINUE_EXECUTION,
        FaultAction::ContinueSearch => EXCEPTION_CONTINUE_SEARCH,
    }
}

pub struct WindowsExec {
    page_size: usize,
    alloc_granularity: usize,
}

impl WindowsExec {
    pub fn new() -> Self {
        let mut si: SYSTEM_INFO = unsafe { std::mem::zeroed() };
        unsafe { GetSystemInfo(&mut si) };
        Self {
            page_size: (si.dwPageSize as usize).max(4096),
            alloc_granularity: (si.dwAllocationGranularity as usize).max(65536),
        }
    }

    fn tls_slot() -> DWORD {
        *DARWIN_TLS_SLOT.get_or_init(|| unsafe { TlsAlloc() })
    }
}

impl Default for WindowsExec {
    fn default() -> Self {
        Self::new()
    }
}

impl HostExec for WindowsExec {
    fn native_abi(&self) -> HostAbi {
        HostAbi::Win64
    }

    fn page_size(&self) -> usize {
        self.page_size
    }

    fn alloc_pages(&self, len: usize, prot: MemProt) -> Result<*mut u8, String> {
        let sz = len.max(self.page_size);
        let p = unsafe { VirtualAlloc(std::ptr::null_mut(), sz, MEM_COMMIT | MEM_RESERVE, to_win_page_prot(prot)) };
        if p.is_null() {
            return Err(format!("VirtualAlloc({sz}, {prot:?}) failed: err {}", unsafe { GetLastError() }));
        }
        Ok(p as *mut u8)
    }

    unsafe fn protect_pages(&self, ptr: *mut u8, len: usize, prot: MemProt) -> Result<(), String> {
        if ptr.is_null() || len == 0 {
            return Ok(());
        }
        let mut old: DWORD = 0;
        let ok = unsafe { VirtualProtect(ptr as *mut c_void, len, to_win_page_prot(prot), &mut old) };
        if ok == 0 {
            return Err(format!("VirtualProtect({len}, {prot:?}) failed: err {}", unsafe { GetLastError() }));
        }
        Ok(())
    }

    unsafe fn free_pages(&self, ptr: *mut u8, _len: usize) -> Result<(), String> {
        if ptr.is_null() {
            return Ok(());
        }
        let ok = unsafe { VirtualFree(ptr as *mut c_void, 0, MEM_RELEASE) };
        if ok == 0 {
            return Err(format!("VirtualFree failed: err {}", unsafe { GetLastError() }));
        }
        Ok(())
    }

    fn map_file_view(
        &self,
        file: &File,
        offset: u64,
        len: usize,
        prot: MemProt,
    ) -> Result<FileMapping, String> {
        if len == 0 {
            return Ok(unsafe { FileMapping::from_raw(std::ptr::null_mut(), 0, 0, unmap_win_file_view) });
        }
        let (map_prot, view_access) = match prot {
            MemProt::Read => (PAGE_READONLY, FILE_MAP_READ),
            MemProt::ReadWrite => (PAGE_WRITECOPY, FILE_MAP_COPY),
            MemProt::ReadExec => (PAGE_EXECUTE_READ, FILE_MAP_READ | FILE_MAP_EXECUTE),
            MemProt::None => (PAGE_READONLY, FILE_MAP_READ),
        };
        let handle = file.as_raw_handle() as HANDLE;
        let mut need_wx_copy = false;
        let mut effective_view_access = view_access;
        let mut mapping = unsafe {
            CreateFileMappingW(handle, std::ptr::null_mut(), map_prot, 0, 0, std::ptr::null())
        };
        // std::fs::File::open requests GENERIC_READ without GENERIC_EXECUTE, so PAGE_EXECUTE_READ
        // returns ERROR_ACCESS_DENIED (5). ReOpenFile upgrades the handle to GENERIC_READ | GENERIC_EXECUTE
        // for a genuine zero-copy RX file mapping; if ACLs block execute, fall back to a strict W^X copy.
        if mapping.is_null() && prot == MemProt::ReadExec && unsafe { GetLastError() } == ERROR_ACCESS_DENIED {
            let reopened = unsafe {
                ReOpenFile(
                    handle,
                    GENERIC_READ | GENERIC_EXECUTE,
                    FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                    0,
                )
            };
            if !reopened.is_null() && reopened != INVALID_HANDLE_VALUE {
                mapping = unsafe {
                    CreateFileMappingW(reopened, std::ptr::null_mut(), PAGE_EXECUTE_READ, 0, 0, std::ptr::null())
                };
                unsafe { CloseHandle(reopened) };
            }
            if mapping.is_null() {
                mapping = unsafe {
                    CreateFileMappingW(handle, std::ptr::null_mut(), PAGE_READONLY, 0, 0, std::ptr::null())
                };
                effective_view_access = FILE_MAP_READ;
                need_wx_copy = true;
            }
        }
        if mapping.is_null() {
            return Err(format!("CreateFileMappingW({prot:?}) failed: err {}", unsafe { GetLastError() }));
        }
        // Windows MapViewOfFile requires file offsets aligned to dwAllocationGranularity (64 KiB)
        // and rejects mapping past EOF.
        let file_len = file.metadata().map(|m| m.len()).unwrap_or(0);
        let gran = self.alloc_granularity as u64;
        let aligned_off = (offset / gran) * gran;
        let delta = (offset - aligned_off) as usize;
        let map_len = len + delta;
        let avail = file_len.saturating_sub(aligned_off) as usize;
        let view_len = if avail > 0 && map_len > avail { avail } else { map_len };
        let overhang = map_len > avail && avail > 0;
        let view = unsafe {
            MapViewOfFile(
                mapping,
                effective_view_access,
                (aligned_off >> 32) as DWORD,
                (aligned_off & 0xFFFF_FFFF) as DWORD,
                view_len,
            )
        };
        if view.is_null() {
            let err = unsafe { GetLastError() };
            unsafe { CloseHandle(mapping) };
            return Err(format!("MapViewOfFile(off={offset}, len={len}) failed: err {err}"));
        }
        // If offset was aligned to 64 KiB and fits within EOF with desired prot, return zero-copy view.
        if delta == 0 && !need_wx_copy && !overhang {
            Ok(unsafe {
                FileMapping::from_raw(view as *mut u8, len, mapping as usize, unmap_win_file_view)
            })
        } else {
            // Allocate zero-initialized W^X pages for non-64KiB-aligned ELF section offsets or EOF padding,
            // copy available bytes, and protect strictly W^X.
            let pages = self.alloc_pages(len, MemProt::ReadWrite)?;
            let copy_len = len.min(view_len.saturating_sub(delta));
            unsafe {
                if copy_len > 0 {
                    std::ptr::copy_nonoverlapping((view as *const u8).add(delta), pages, copy_len);
                }
                UnmapViewOfFile(view);
                CloseHandle(mapping);
                if prot != MemProt::ReadWrite {
                    self.protect_pages(pages, len, prot)?;
                }
            }
            unsafe fn free_fallback(ptr: *mut u8, _len: usize, _aux: usize) {
                unsafe { VirtualFree(ptr as *mut c_void, 0, MEM_RELEASE) };
            }
            Ok(unsafe { FileMapping::from_raw(pages, len, 0, free_fallback) })
        }
    }

    fn install_fault_handler(&self, handler: FaultHandler) -> Result<(), String> {
        VEH_HANDLER.store(handler as usize, Ordering::Release);
        let h = unsafe { AddVectoredExceptionHandler(1, win_veh_trampoline) };
        if h.is_null() {
            return Err(format!("AddVectoredExceptionHandler failed: err {}", unsafe { GetLastError() }));
        }
        Ok(())
    }

    fn install_thread_alt_stack(&self, stack_bytes: usize) -> Result<AltStackGuard, String> {
        let mut guarantee = stack_bytes.clamp(16384, 256 * 1024) as u32;
        let ok = unsafe { SetThreadStackGuarantee(&mut guarantee) };
        if ok == 0 {
            return Err(format!("SetThreadStackGuarantee failed: err {}", unsafe { GetLastError() }));
        }
        Ok(AltStackGuard::empty())
    }

    fn set_darwin_tls_base(&self, base: *mut usize) -> Result<(), String> {
        let slot = Self::tls_slot();
        if unsafe { TlsSetValue(slot, base as *mut c_void) } == 0 {
            return Err(format!("TlsSetValue failed: err {}", unsafe { GetLastError() }));
        }
        Ok(())
    }

    fn get_darwin_tls_base(&self) -> *mut usize {
        let slot = Self::tls_slot();
        unsafe { TlsGetValue(slot) as *mut usize }
    }

    fn open_library(&self, name: &str, _global: bool) -> Result<LibHandle, String> {
        let w = to_wide(name);
        let _ = w;
        load_dll(name)
            .map(|h| LibHandle(h as usize))
            .ok_or_else(|| format!("LoadLibraryW({name}) failed: err {}", unsafe { GetLastError() }))
    }

    fn get_symbol(&self, lib: LibHandle, symbol: &str) -> Option<usize> {
        get_proc(lib.as_ptr(), symbol).map(|p| p as usize)
    }

    fn close_library(&self, lib: LibHandle) {
        if !lib.is_null() {
            unsafe { FreeLibrary(lib.as_ptr()) };
        }
    }
}
