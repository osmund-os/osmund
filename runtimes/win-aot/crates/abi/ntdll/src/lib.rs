//! Native `extern "win64"` `ntdll.dll` implementation backed directly by Obuntu Linux
//! kernel primitives (`mmap`/`mprotect`, `futex`, `clock_gettime`, files, SEH/VEH).

#![allow(non_snake_case, non_camel_case_types)]

#[obuntu_win_abi_macro::win_abi_mod]
mod __win_abi_impl {
use obuntu_win_platform::{ExecPlatform, MemProt, OsPlatform, HOST_PLATFORM};
use obuntu_win_runtime::apiset::SymbolRegistry;
use obuntu_win_runtime::handles::{
    FileHandleData, KernelObject, SectionHandleData, WaitableSignal, INFINITE, WAIT_OBJECT_0,
    WAIT_TIMEOUT,
};
use obuntu_win_runtime::peb_teb::{self, UnicodeString};
use obuntu_win_runtime::seh::{self, ExceptionRecord, VectoredHandlerFn, Win64Context};
use obuntu_win_runtime::WinRuntime;
use std::collections::HashMap;
use std::ffi::c_void;
use std::fs::OpenOptions;
use std::io::{Read, Seek, SeekFrom, Write};
#[cfg(unix)]
use std::os::fd::AsRawFd;
#[cfg(unix)]
use std::os::unix::fs::FileExt;
#[cfg(windows)]
use std::os::windows::fs::FileExt;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

pub const STATUS_SUCCESS: i32 = 0;
pub const STATUS_TIMEOUT: i32 = 0x0000_0102;
pub const STATUS_INVALID_HANDLE: i32 = 0xC000_0008u32 as i32;
pub const STATUS_INVALID_PARAMETER: i32 = 0xC000_000Du32 as i32;
pub const STATUS_NO_MEMORY: i32 = 0xC000_0017u32 as i32;
pub const STATUS_OBJECT_NAME_NOT_FOUND: i32 = 0xC000_0034u32 as i32;
pub const STATUS_END_OF_FILE: i32 = 0xC000_0011u32 as i32;
pub const STATUS_UNSUCCESSFUL: i32 = 0xC000_0001u32 as i32;

pub const PAGE_NOACCESS: u32 = 0x01;
pub const PAGE_READONLY: u32 = 0x02;
pub const PAGE_READWRITE: u32 = 0x04;
pub const PAGE_EXECUTE: u32 = 0x10;
pub const PAGE_EXECUTE_READ: u32 = 0x20;
pub const PAGE_EXECUTE_READWRITE: u32 = 0x40;

#[repr(C)]
pub struct IoStatusBlock {
    pub status: i32,
    pub _pad: u32,
    pub information: usize,
}

#[repr(C)]
pub struct ObjectAttributes {
    pub length: u32,
    pub _pad: u32,
    pub root_directory: usize,
    pub object_name: *const UnicodeString,
    pub attributes: u32,
    pub _pad2: u32,
    pub security_descriptor: *mut c_void,
    pub security_quality_of_service: *mut c_void,
}

#[repr(C)]
pub struct RtlOsVersionInfoW {
    pub dw_os_version_info_size: u32,
    pub dw_major_version: u32,
    pub dw_minor_version: u32,
    pub dw_build_number: u32,
    pub dw_platform_id: u32,
    pub sz_csd_version: [u16; 128],
}

#[repr(C)]
pub struct MemoryBasicInformation {
    pub base_address: usize,
    pub allocation_base: usize,
    pub allocation_protect: u32,
    pub partition_id: u16,
    pub _pad: u16,
    pub region_size: usize,
    pub state: u32,
    pub protect: u32,
    pub mem_type: u32,
    pub _pad2: u32,
}

// Track virtual memory allocations (ptr -> (size, prot))
static VM_ALLOCS: OnceLock<Mutex<HashMap<usize, (usize, u32)>>> = OnceLock::new();

fn vm_map() -> &'static Mutex<HashMap<usize, (usize, u32)>> {
    VM_ALLOCS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn win_prot_to_mem(prot: u32) -> MemProt {
    match prot & 0xFF {
        PAGE_NOACCESS => MemProt::None,
        PAGE_READONLY => MemProt::Read,
        PAGE_EXECUTE | PAGE_EXECUTE_READ => MemProt::ReadExec,
        // Enforce strict W^X: RWX requests map RW until explicitly protected RX, or RX if code.
        PAGE_EXECUTE_READWRITE => MemProt::ReadExec,
        _ => MemProt::ReadWrite,
    }
}

fn read_unicode_string(us: *const UnicodeString) -> String {
    if us.is_null() {
        return String::new();
    }
    let u = unsafe { &*us };
    if u.buffer == 0 || u.length == 0 {
        return String::new();
    }
    let units = unsafe { std::slice::from_raw_parts(u.buffer as *const u16, (u.length / 2) as usize) };
    String::from_utf16_lossy(units)
}

// ---------- Memory Management ----------

pub extern "win64" fn NtAllocateVirtualMemory(
    _process_handle: usize,
    base_address: *mut usize,
    _zero_bits: usize,
    region_size: *mut usize,
    _allocation_type: u32,
    protect: u32,
) -> i32 {
    if base_address.is_null() || region_size.is_null() {
        return STATUS_INVALID_PARAMETER;
    }
    let req_base = unsafe { *base_address };
    let req_size = unsafe { *region_size };
    let len = ((req_size.max(4096) + 4095) & !4095).max(4096);
    let prot = if (protect & 0xFF) == PAGE_EXECUTE_READWRITE {
        MemProt::ReadWrite
    } else {
        win_prot_to_mem(protect)
    };
    let mut map = vm_map().lock().unwrap();
    match HOST_PLATFORM.map_memory(req_base, len, prot) {
        Ok(ptr) => {
            let addr = ptr as usize;
            map.insert(addr, (len, protect));
            unsafe {
                *base_address = addr;
                *region_size = len;
            }
            STATUS_SUCCESS
        }
        Err(_) => STATUS_NO_MEMORY,
    }
}

pub extern "win64" fn NtFreeVirtualMemory(
    _process_handle: usize,
    base_address: *mut usize,
    _region_size: *mut usize,
    free_type: u32,
) -> i32 {
    if base_address.is_null() {
        return STATUS_INVALID_PARAMETER;
    }
    let addr = unsafe { *base_address };
    // MEM_RELEASE = 0x8000; MEM_DECOMMIT = 0x4000 keeps address reservation intact.
    if free_type != 0 && (free_type & 0x8000) == 0 {
        return STATUS_SUCCESS;
    }
    let mut map = vm_map().lock().unwrap();
    if let Some((len, _)) = map.remove(&addr) {
        let _ = HOST_PLATFORM.unmap_memory(addr as *mut u8, len);
    }
    STATUS_SUCCESS
}

pub extern "win64" fn NtProtectVirtualMemory(
    _process_handle: usize,
    base_address: *mut usize,
    region_size: *mut usize,
    new_protect: u32,
    old_protect: *mut u32,
) -> i32 {
    if base_address.is_null() || region_size.is_null() {
        return STATUS_INVALID_PARAMETER;
    }
    let addr = unsafe { *base_address } & !4095;
    let len = (unsafe { *region_size }.max(1) + 4095) & !4095;
    let prev = vm_map()
        .lock()
        .unwrap()
        .get(&addr)
        .map(|&(_, p)| p)
        .unwrap_or(PAGE_READWRITE);
    if !old_protect.is_null() {
        unsafe { *old_protect = prev };
    }
    if HOST_PLATFORM.protect_memory(addr as *mut u8, len, win_prot_to_mem(new_protect)).is_ok() {
        if let Some(entry) = vm_map().lock().unwrap().get_mut(&addr) {
            entry.1 = new_protect;
        }
        STATUS_SUCCESS
    } else {
        STATUS_INVALID_PARAMETER
    }
}

pub extern "win64" fn NtQueryVirtualMemory(
    _process_handle: usize,
    base_address: usize,
    _info_class: u32,
    info: *mut MemoryBasicInformation,
    info_len: usize,
    ret_len: *mut usize,
) -> i32 {
    if info.is_null() || info_len < std::mem::size_of::<MemoryBasicInformation>() {
        return STATUS_INVALID_PARAMETER;
    }
    let page = base_address & !4095;
    let (alloc_base, size, prot) = vm_map()
        .lock()
        .unwrap()
        .iter()
        .find(|&(&b, &(l, _))| page >= b && page < b + l)
        .map(|(&b, &(l, p))| (b, l, p))
        .unwrap_or_else(|| {
            // For addresses on the native host stack (e.g. Go runtime `minit` probing g0 stack),
            // report an authentic 2 MiB stack reservation below `page` so AllocationBase < sp!
            let sp = (&page as *const usize) as usize;
            if page.abs_diff(sp) < 0x100_0000 {
                let stack_lo = page.saturating_sub(0x20_0000) & !0xFFFF;
                (stack_lo, (page - stack_lo) + 4096, PAGE_READWRITE)
            } else {
                (page, 4096, PAGE_READWRITE)
            }
        });
    unsafe {
        *info = MemoryBasicInformation {
            base_address: page,
            allocation_base: alloc_base,
            allocation_protect: prot,
            partition_id: 0,
            _pad: 0,
            region_size: size,
            state: 0x1000, // MEM_COMMIT
            protect: prot,
            mem_type: 0x20000, // MEM_PRIVATE
            _pad2: 0,
        };
        if !ret_len.is_null() {
            *ret_len = std::mem::size_of::<MemoryBasicInformation>();
        }
    }
    STATUS_SUCCESS
}

// ---------- Heap ----------

pub extern "win64" fn RtlCreateHeap(_flags: u32, _base: usize, _reserve: usize, _commit: usize, _lock: usize, _params: usize) -> usize {
    0x0001_0000
}

pub extern "win64" fn RtlDestroyHeap(_heap: usize) -> usize {
    0
}

extern "C" {
    fn malloc(size: usize) -> *mut c_void;
    fn calloc(nmemb: usize, size: usize) -> *mut c_void;
    fn realloc(ptr: *mut c_void, size: usize) -> *mut c_void;
    fn free(ptr: *mut c_void);
    #[cfg(unix)]
    fn malloc_usable_size(ptr: *mut c_void) -> usize;
    #[cfg(windows)]
    #[link_name = "_msize"]
    fn malloc_usable_size(ptr: *mut c_void) -> usize;
    #[cfg(unix)]
    fn mmap(
        addr: *mut c_void,
        length: usize,
        prot: std::ffi::c_int,
        flags: std::ffi::c_int,
        fd: std::ffi::c_int,
        offset: i64,
    ) -> *mut c_void;
    #[cfg(unix)]
    fn munmap(addr: *mut c_void, length: usize) -> std::ffi::c_int;
}

/// Reserves a 64 KiB-aligned virtual address range of `aligned` bytes (matching Windows
/// `dwAllocationGranularity == 65536` so callers like `memmap2` that round view bases down
/// to 64 KiB on `UnmapViewOfFile` can never collide with another thread's mapping).
#[cfg(unix)]
fn reserve_64k_aligned(hint: usize, aligned: usize) -> Option<usize> {
    const GRAN: usize = 0x10000;
    const MAP_PRIVATE_ANON: std::ffi::c_int = 0x22;
    if hint != 0 && (hint & (GRAN - 1)) == 0 {
        let p = unsafe { mmap(hint as *mut c_void, aligned, 0, MAP_PRIVATE_ANON | 0x100000, -1, 0) };
        if !p.is_null() && p as isize != -1 && (p as usize) == hint {
            return Some(hint);
        }
        if !p.is_null() && p as isize != -1 {
            unsafe { munmap(p, aligned) };
        }
    }
    let reserve = aligned.saturating_add(GRAN);
    let raw = unsafe { mmap(std::ptr::null_mut(), reserve, 0, MAP_PRIVATE_ANON, -1, 0) };
    if raw.is_null() || raw as isize == -1 {
        return None;
    }
    let raw_addr = raw as usize;
    let base = (raw_addr + GRAN - 1) & !(GRAN - 1);
    let lead = base - raw_addr;
    if lead > 0 {
        unsafe { munmap(raw_addr as *mut c_void, lead) };
    }
    let trail_start = base + aligned;
    let trail_end = raw_addr + reserve;
    if trail_end > trail_start {
        unsafe { munmap(trail_start as *mut c_void, trail_end - trail_start) };
    }
    Some(base)
}

#[cfg(not(unix))]
fn reserve_64k_aligned(hint: usize, aligned: usize) -> Option<usize> {
    HOST_PLATFORM
        .map_memory(hint, aligned, MemProt::ReadWrite)
        .ok()
        .map(|p| p as usize)
}

/// Lock-free, zero-overhead Windows Heap backed directly by Linux glibc tcache allocator
/// (guaranteed 16-byte aligned on x86_64, zero global mutex, zero HashMap metadata RAM).
#[inline]
pub extern "win64" fn RtlAllocateHeap(_heap: usize, flags: u32, size: usize) -> *mut u8 {
    let sz = size.max(1);
    if (flags & 0x08) != 0 {
        unsafe { calloc(1, sz) as *mut u8 }
    } else {
        unsafe { malloc(sz) as *mut u8 }
    }
}

pub extern "win64" fn RtlReAllocateHeap(_heap: usize, flags: u32, ptr: *mut u8, size: usize) -> *mut u8 {
    if ptr.is_null() {
        return RtlAllocateHeap(_heap, flags, size);
    }
    let new_sz = size.max(1);
    let old_sz = if (flags & 0x08) != 0 {
        unsafe { malloc_usable_size(ptr as *mut c_void) }
    } else {
        0
    };
    let new_ptr = unsafe { realloc(ptr as *mut c_void, new_sz) as *mut u8 };
    if !new_ptr.is_null() && (flags & 0x08) != 0 && new_sz > old_sz {
        unsafe { std::ptr::write_bytes(new_ptr.add(old_sz), 0, new_sz - old_sz) };
    }
    new_ptr
}

#[inline]
pub extern "win64" fn RtlFreeHeap(_heap: usize, _flags: u32, ptr: *mut u8) -> u8 {
    if !ptr.is_null() {
        unsafe { free(ptr as *mut c_void) };
    }
    1
}

#[inline]
pub extern "win64" fn RtlSizeHeap(_heap: usize, _flags: u32, ptr: *mut u8) -> usize {
    if ptr.is_null() {
        0
    } else {
        unsafe { malloc_usable_size(ptr as *mut c_void) }
    }
}

// ---------- File & Section I/O ----------

pub extern "win64" fn NtCreateFile(
    file_handle: *mut usize,
    desired_access: u32,
    obj_attrs: *const ObjectAttributes,
    io_status: *mut IoStatusBlock,
    _alloc_size: *const i64,
    _file_attrs: u32,
    _share_access: u32,
    create_disposition: u32,
    _create_options: u32,
    _ea_buf: *mut c_void,
    _ea_len: u32,
) -> i32 {
    if file_handle.is_null() || obj_attrs.is_null() {
        return STATUS_INVALID_PARAMETER;
    }
    let path_str = read_unicode_string(unsafe { (*obj_attrs).object_name });
    let rt = WinRuntime::global();
    let host_path = rt.vfs.resolve_to_host(&path_str);
    let want_write = (desired_access & 0x5000_0006) != 0; // GENERIC_WRITE | GENERIC_ALL | FILE_WRITE_DATA | FILE_APPEND_DATA
    let want_exec = (desired_access & 0x3000_0020) != 0;  // GENERIC_EXECUTE | GENERIC_ALL | FILE_EXECUTE
    let opened_write = match create_disposition {
        0 | 2 | 3 | 4 | 5 => true,
        _ => want_write,
    };
    let mut opts = OpenOptions::new();
    opts.read(true);
    match create_disposition {
        0 => { opts.write(true).create(true).truncate(true); } // FILE_SUPERSEDE
        1 => { opts.write(want_write); }                       // FILE_OPEN
        2 => { opts.write(true).create_new(true); }            // FILE_CREATE
        3 => { opts.write(true).create(true); }                // FILE_OPEN_IF
        4 => { opts.write(true).truncate(true); }              // FILE_OVERWRITE
        5 => { opts.write(true).create(true).truncate(true); } // FILE_OVERWRITE_IF
        _ => { opts.write(want_write); }
    }
    if let Some(parent) = host_path.parent() {
        if create_disposition != 1 {
            let _ = std::fs::create_dir_all(parent);
        }
    }
    match opts.open(&host_path) {
        Ok(f) => {
            let h = rt.handles.insert(KernelObject::File(Arc::new(FileHandleData {
                file: Mutex::new(f),
                host_path,
                writable: opened_write,
                executable: want_exec,
            })));
            unsafe {
                *file_handle = h;
                if !io_status.is_null() {
                    (*io_status).status = STATUS_SUCCESS;
                    (*io_status).information = 1;
                }
            }
            STATUS_SUCCESS
        }
        Err(_) => STATUS_OBJECT_NAME_NOT_FOUND,
    }
}

pub extern "win64" fn NtReadFile(
    handle: usize,
    _event: usize,
    _apc_routine: usize,
    _apc_ctx: usize,
    io_status: *mut IoStatusBlock,
    buffer: *mut u8,
    length: u32,
    byte_offset: *const i64,
    _key: *const u32,
) -> i32 {
    if buffer.is_null() {
        return STATUS_INVALID_PARAMETER;
    }
    seh::ensure_lazy_range_resident(buffer as usize, length as usize);
    let slice = unsafe { std::slice::from_raw_parts_mut(buffer, length as usize) };
    let rt = WinRuntime::global();
    match rt.handles.get(handle) {
        Some(KernelObject::File(fh)) => {
            let mut f = fh.file.lock().unwrap();
            if !byte_offset.is_null() {
                let off = unsafe { *byte_offset };
                if off >= 0 {
                    let _ = f.seek(SeekFrom::Start(off as u64));
                }
            }
            match f.read(slice) {
                Ok(0) => {
                    if !io_status.is_null() {
                        unsafe {
                            (*io_status).status = STATUS_END_OF_FILE;
                            (*io_status).information = 0;
                        }
                    }
                    STATUS_END_OF_FILE
                }
                Ok(n) => {
                    if !io_status.is_null() {
                        unsafe {
                            (*io_status).status = STATUS_SUCCESS;
                            (*io_status).information = n;
                        }
                    }
                    STATUS_SUCCESS
                }
                Err(_) => STATUS_UNSUCCESSFUL,
            }
        }
        Some(KernelObject::ConsoleIn) => {
            let n = std::io::stdin().read(slice).unwrap_or(0);
            if !io_status.is_null() {
                unsafe {
                    (*io_status).status = STATUS_SUCCESS;
                    (*io_status).information = n;
                }
            }
            STATUS_SUCCESS
        }
        _ => STATUS_INVALID_HANDLE,
    }
}

pub extern "win64" fn NtWriteFile(
    handle: usize,
    _event: usize,
    _apc_routine: usize,
    _apc_ctx: usize,
    io_status: *mut IoStatusBlock,
    buffer: *const u8,
    length: u32,
    byte_offset: *const i64,
    _key: *const u32,
) -> i32 {
    if buffer.is_null() {
        return STATUS_INVALID_PARAMETER;
    }
    seh::ensure_lazy_range_resident(buffer as usize, length as usize);
    let slice = unsafe { std::slice::from_raw_parts(buffer, length as usize) };
    let rt = WinRuntime::global();
    let res = match rt.handles.get(handle) {
        Some(KernelObject::File(fh)) => {
            let mut f = fh.file.lock().unwrap();
            if !byte_offset.is_null() {
                let off = unsafe { *byte_offset };
                if off >= 0 {
                    let _ = f.seek(SeekFrom::Start(off as u64));
                }
            }
            f.write(slice)
        }
        Some(KernelObject::ConsoleOut) => {
            let r = std::io::stdout().write(slice);
            let _ = std::io::stdout().flush();
            r
        }
        Some(KernelObject::ConsoleErr) => {
            let r = std::io::stderr().write(slice);
            let _ = std::io::stderr().flush();
            r
        }
        _ => return STATUS_INVALID_HANDLE,
    };
    match res {
        Ok(n) => {
            if !io_status.is_null() {
                unsafe {
                    (*io_status).status = STATUS_SUCCESS;
                    (*io_status).information = n;
                }
            }
            STATUS_SUCCESS
        }
        Err(_) => STATUS_UNSUCCESSFUL,
    }
}

pub extern "win64" fn NtClose(handle: usize) -> i32 {
    if WinRuntime::global().handles.close(handle) {
        STATUS_SUCCESS
    } else {
        STATUS_INVALID_HANDLE
    }
}

pub extern "win64" fn NtCreateSection(
    section_handle: *mut usize,
    _desired_access: u32,
    _obj_attrs: *const ObjectAttributes,
    max_size: *const i64,
    page_prot: u32,
    _alloc_attrs: u32,
    file_handle: usize,
) -> i32 {
    if section_handle.is_null() {
        return STATUS_INVALID_PARAMETER;
    }
    let rt = WinRuntime::global();
    let prot_base = page_prot & 0xFF;
    let req_write = matches!(prot_base, PAGE_READWRITE | PAGE_EXECUTE_READWRITE);
    let req_exec = matches!(prot_base, PAGE_EXECUTE | PAGE_EXECUTE_READ | PAGE_EXECUTE_READWRITE);
    // Zero-copy kernel page-cache section: dup the OS fd instead of reading the file into RAM!
    let (file_opt, file_len) = if let Some(KernelObject::File(fh)) = rt.handles.get(file_handle) {
        if (req_write && !fh.writable) || (req_exec && !fh.executable) {
            return 0xC000_0022u32 as i32; // STATUS_ACCESS_DENIED
        }
        let f = fh.file.lock().unwrap();
        let len = f.metadata().map(|m| m.len() as usize).unwrap_or(0);
        (f.try_clone().ok(), len)
    } else {
        (None, 0)
    };
    let size = if !max_size.is_null() && unsafe { *max_size } > 0 {
        unsafe { *max_size as usize }
    } else {
        file_len.max(4096)
    };
    let backing = if file_opt.is_none() {
        vec![0u8; size.min(64 * 1024 * 1024)]
    } else {
        Vec::new()
    };
    let h = rt.handles.insert(KernelObject::Section(Arc::new(SectionHandleData {
        file: file_opt,
        backing: Mutex::new(backing),
        size,
    })));
    unsafe { *section_handle = h };
    STATUS_SUCCESS
}

pub extern "win64" fn NtMapViewOfSection(
    section_handle: usize,
    _process_handle: usize,
    base_address: *mut usize,
    _zero_bits: usize,
    _commit_size: usize,
    section_offset: *mut i64,
    view_size: *mut usize,
    _inherit_disp: u32,
    _alloc_type: u32,
    protect: u32,
) -> i32 {
    if base_address.is_null() || view_size.is_null() {
        return STATUS_INVALID_PARAMETER;
    }
    let rt = WinRuntime::global();
    let Some(KernelObject::Section(sec)) = rt.handles.get(section_handle) else {
        return STATUS_INVALID_HANDLE;
    };
    let off = if section_offset.is_null() { 0 } else { unsafe { (*section_offset).max(0) as usize } };
    let req = unsafe { *view_size };
    let len = if req == 0 { sec.size.saturating_sub(off).max(4096) } else { req };
    let aligned = (len + 4095) & !4095;

    // Fast path: zero-copy kernel page-cache mmap(fd) at a 64 KiB-aligned Windows view base!
    let mut map = vm_map().lock().unwrap();
    let Some(base_64k) = reserve_64k_aligned(unsafe { *base_address }, aligned) else {
        return STATUS_NO_MEMORY;
    };
    #[cfg(unix)]
    if let Some(ref f) = sec.file {
        const MAP_FIXED: std::ffi::c_int = 0x10;
        if off % 4096 == 0 {
            let prot_bits = match win_prot_to_mem(protect) {
                MemProt::None => 0,
                MemProt::Read => 1,       // PROT_READ
                MemProt::ReadWrite => 3,  // PROT_READ | PROT_WRITE
                MemProt::ReadExec => 5,   // PROT_READ | PROT_EXEC
            };
            let flags = if prot_bits == 3 { 1 } else { 2 }; // MAP_SHARED if RW else MAP_PRIVATE
            let mut mapped = unsafe {
                mmap(base_64k as *mut c_void, aligned, prot_bits, flags | MAP_FIXED, f.as_raw_fd(), off as i64)
            };
            if (mapped.is_null() || mapped as isize == -1) && flags == 1 {
                // Retry copy-on-write MAP_PRIVATE if fd is read-only
                mapped = unsafe {
                    mmap(base_64k as *mut c_void, aligned, prot_bits, 2 | MAP_FIXED, f.as_raw_fd(), off as i64)
                };
            }
            if !mapped.is_null() && mapped as isize != -1 {
                map.insert(mapped as usize, (aligned, protect));
                unsafe {
                    *base_address = mapped as usize;
                    *view_size = aligned;
                }
                return STATUS_SUCCESS;
            }
        }
    }

    // Fallback for anonymous sections or unaligned offsets (uses pread/seek_read so file cursor is never mutated)
    let ptr = base_64k as *mut u8;
    if HOST_PLATFORM.protect_memory(ptr, aligned, MemProt::ReadWrite).is_err() {
        let _ = HOST_PLATFORM.unmap_memory(ptr, aligned);
        return STATUS_NO_MEMORY;
    }
    if let Some(ref f) = sec.file {
        let slice = unsafe { std::slice::from_raw_parts_mut(ptr, aligned) };
        let mut total = 0usize;
        while total < aligned {
            #[cfg(unix)]
            let r = f.read_at(&mut slice[total..], (off + total) as u64);
            #[cfg(windows)]
            let r = f.seek_read(&mut slice[total..], (off + total) as u64);
            match r {
                Ok(0) | Err(_) => break,
                Ok(n) => total += n,
            }
        }
    } else {
        let data = sec.backing.lock().unwrap();
        let copy_len = data.len().saturating_sub(off).min(aligned);
        if copy_len > 0 {
            unsafe {
                std::ptr::copy_nonoverlapping(data.as_ptr().add(off), ptr, copy_len);
            }
        }
    }
    if win_prot_to_mem(protect) == MemProt::Read {
        let _ = HOST_PLATFORM.protect_memory(ptr, aligned, MemProt::Read);
    }
    map.insert(ptr as usize, (aligned, protect));
    unsafe {
        *base_address = ptr as usize;
        *view_size = aligned;
    }
    STATUS_SUCCESS
}

pub extern "win64" fn NtUnmapViewOfSection(_process_handle: usize, base_address: usize) -> i32 {
    let mut base = base_address;
    let mut sz = 0usize;
    NtFreeVirtualMemory(usize::MAX, &mut base, &mut sz, 0x8000)
}

// ---------- Synchronization: Events, Wait, SRWLock, CriticalSection, ConditionVariable ----------

pub extern "win64" fn NtCreateEvent(
    event_handle: *mut usize,
    _access: u32,
    _obj_attrs: *const ObjectAttributes,
    event_type: u32,
    initial_state: u8,
) -> i32 {
    if event_handle.is_null() {
        return STATUS_INVALID_PARAMETER;
    }
    let manual_reset = event_type == 0; // NotificationEvent = 0, SynchronizationEvent = 1
    let ev = WaitableSignal::new_event(manual_reset, initial_state != 0);
    let h = WinRuntime::global().handles.insert(KernelObject::Signal(ev));
    unsafe { *event_handle = h };
    STATUS_SUCCESS
}

pub extern "win64" fn NtSetEvent(handle: usize, prev_state: *mut i32) -> i32 {
    if let Some(KernelObject::Signal(sig)) = WinRuntime::global().handles.get(handle) {
        if sig.set_event() {
            if !prev_state.is_null() {
                unsafe { *prev_state = 0 };
            }
            return STATUS_SUCCESS;
        }
    }
    STATUS_INVALID_HANDLE
}

pub extern "win64" fn NtResetEvent(handle: usize, prev_state: *mut i32) -> i32 {
    if let Some(KernelObject::Signal(sig)) = WinRuntime::global().handles.get(handle) {
        if sig.reset_event() {
            if !prev_state.is_null() {
                unsafe { *prev_state = 0 };
            }
            return STATUS_SUCCESS;
        }
    }
    STATUS_INVALID_HANDLE
}

pub extern "win64" fn NtWaitForSingleObject(handle: usize, _alertable: u8, timeout: *const i64) -> i32 {
    let ms = if timeout.is_null() {
        INFINITE
    } else {
        let t = unsafe { *timeout };
        if t < 0 {
            ((-t) / 10_000) as u32
        } else {
            0
        }
    };
    let rc = WinRuntime::global()
        .handles
        .wait_single(handle, peb_teb::current_tid(), ms);
    if rc == WAIT_OBJECT_0 {
        STATUS_SUCCESS
    } else if rc == WAIT_TIMEOUT {
        STATUS_TIMEOUT
    } else {
        STATUS_INVALID_HANDLE
    }
}

pub extern "win64" fn NtDelayExecution(_alertable: u8, delay_interval: *const i64) -> i32 {
    if !delay_interval.is_null() {
        let v = unsafe { *delay_interval };
        if v < 0 {
            let ns = ((-v) as u64).saturating_mul(100);
            std::thread::sleep(std::time::Duration::from_nanos(ns));
        }
    }
    STATUS_SUCCESS
}

// In-place lock-free Linux futex Windows CRITICAL_SECTION (40-byte RTL_CRITICAL_SECTION layout).
// Zero global mutex, zero HashMap, zero Arc, zero syscalls on uncontended enter/leave!
#[repr(C)]
struct InPlaceCriticalSection {
    _debug_info: usize,        // +0x00
    waiters: AtomicU32,        // +0x08 (0 on fresh or zero-init)
    recursion: u32,            // +0x0C
    owner_tid: AtomicU32,      // +0x10 (0 = unlocked, else Windows TID >= 1000)
    _pad: u32,                 // +0x14
    _lock_semaphore: usize,    // +0x18
    _spin_count: usize,        // +0x20
}

pub extern "win64" fn RtlInitializeCriticalSection(cs: *mut c_void) -> i32 {
    if !cs.is_null() {
        unsafe { std::ptr::write_bytes(cs as *mut u8, 0, std::mem::size_of::<InPlaceCriticalSection>()) };
    }
    STATUS_SUCCESS
}

pub extern "win64" fn RtlInitializeCriticalSectionAndSpinCount(cs: *mut c_void, spin: u32) -> i32 {
    if !cs.is_null() {
        unsafe {
            std::ptr::write_bytes(cs as *mut u8, 0, std::mem::size_of::<InPlaceCriticalSection>());
            (*(cs as *mut InPlaceCriticalSection))._spin_count = spin as usize;
        }
    }
    STATUS_SUCCESS
}

#[inline]
pub extern "win64" fn RtlEnterCriticalSection(cs: *mut c_void) -> i32 {
    if cs.is_null() {
        return STATUS_INVALID_PARAMETER;
    }
    let c = unsafe { &mut *(cs as *mut InPlaceCriticalSection) };
    let tid = peb_teb::current_tid();
    // Fast path 1: reentrant lock by same thread
    if c.owner_tid.load(Ordering::Relaxed) == tid {
        c.recursion = c.recursion.wrapping_add(1);
        return STATUS_SUCCESS;
    }
    // Fast path 2: uncontended acquire (1 CAS, 0 syscalls!)
    if c.owner_tid
        .compare_exchange(0, tid, Ordering::Acquire, Ordering::Relaxed)
        .is_ok()
    {
        c.recursion = 1;
        return STATUS_SUCCESS;
    }
    // Slow path: contended futex sleep (infinite wait, 0 polling wakeups)
    c.waiters.fetch_add(1, Ordering::AcqRel);
    let owner_ptr = (&c.owner_tid as *const AtomicU32) as *const u32;
    loop {
        match c
            .owner_tid
            .compare_exchange(0, tid, Ordering::Acquire, Ordering::Relaxed)
        {
            Ok(_) => {
                c.waiters.fetch_sub(1, Ordering::Relaxed);
                c.recursion = 1;
                return STATUS_SUCCESS;
            }
            Err(cur) if cur != 0 => {
                HOST_PLATFORM.futex_wait(owner_ptr, cur, None);
            }
            Err(_) => {}
        }
    }
}

#[inline]
pub extern "win64" fn RtlTryEnterCriticalSection(cs: *mut c_void) -> u8 {
    if cs.is_null() {
        return 0;
    }
    let c = unsafe { &mut *(cs as *mut InPlaceCriticalSection) };
    let tid = peb_teb::current_tid();
    if c.owner_tid.load(Ordering::Relaxed) == tid {
        c.recursion = c.recursion.wrapping_add(1);
        return 1;
    }
    if c.owner_tid
        .compare_exchange(0, tid, Ordering::Acquire, Ordering::Relaxed)
        .is_ok()
    {
        c.recursion = 1;
        1
    } else {
        0
    }
}

#[inline]
pub extern "win64" fn RtlLeaveCriticalSection(cs: *mut c_void) -> i32 {
    if cs.is_null() {
        return STATUS_INVALID_PARAMETER;
    }
    let c = unsafe { &mut *(cs as *mut InPlaceCriticalSection) };
    if c.recursion > 1 {
        c.recursion -= 1;
        return STATUS_SUCCESS;
    }
    c.recursion = 0;
    c.owner_tid.store(0, Ordering::Release);
    std::sync::atomic::fence(Ordering::SeqCst);
    if c.waiters.load(Ordering::Acquire) > 0 {
        let owner_ptr = (&c.owner_tid as *const AtomicU32) as *const u32;
        HOST_PLATFORM.futex_wake(owner_ptr, 1);
    }
    STATUS_SUCCESS
}

pub extern "win64" fn RtlDeleteCriticalSection(_cs: *mut c_void) -> i32 {
    STATUS_SUCCESS
}

// Contended-bit in-place futex Windows SRWLOCK (0 syscalls on uncontended acquire/release!)
// Bit 31 = CONTENDED (waiters sleeping), Bit 30 = EXCLUSIVE, Bits 0..29 = shared reader count.
const SRW_CONTENDED: u32 = 0x8000_0000;
const SRW_EXCL: u32 = 0x4000_0000;
const SRW_READERS: u32 = 0x3FFF_FFFF;

pub extern "win64" fn RtlInitializeSRWLock(srw: *mut usize) {
    if !srw.is_null() {
        unsafe { srw.write_unaligned(0) };
    }
}

#[inline]
pub extern "win64" fn RtlAcquireSRWLockExclusive(srw: *mut u32) {
    if srw.is_null() {
        return;
    }
    let a = unsafe { &*(srw as *const AtomicU32) };
    if a.compare_exchange(0, SRW_EXCL, Ordering::Acquire, Ordering::Relaxed)
        .is_ok()
    {
        return;
    }
    loop {
        let cur = a.load(Ordering::Relaxed);
        if (cur & !SRW_CONTENDED) == 0 {
            if a.compare_exchange_weak(cur, cur | SRW_EXCL, Ordering::Acquire, Ordering::Relaxed)
                .is_ok()
            {
                return;
            }
            continue;
        }
        let marked = cur | SRW_CONTENDED;
        if cur != marked
            && a.compare_exchange_weak(cur, marked, Ordering::Relaxed, Ordering::Relaxed)
                .is_err()
        {
            continue;
        }
        HOST_PLATFORM.futex_wait(srw, marked, None);
    }
}

#[inline]
pub extern "win64" fn RtlReleaseSRWLockExclusive(srw: *mut u32) {
    if srw.is_null() {
        return;
    }
    let a = unsafe { &*(srw as *const AtomicU32) };
    let prev = a.swap(0, Ordering::Release);
    if (prev & SRW_CONTENDED) != 0 {
        HOST_PLATFORM.futex_wake(srw, u32::MAX);
    }
}

#[inline]
pub extern "win64" fn RtlAcquireSRWLockShared(srw: *mut u32) {
    if srw.is_null() {
        return;
    }
    let a = unsafe { &*(srw as *const AtomicU32) };
    loop {
        let cur = a.load(Ordering::Acquire);
        if (cur & SRW_EXCL) == 0 {
            if a.compare_exchange_weak(cur, cur + 1, Ordering::Acquire, Ordering::Relaxed)
                .is_ok()
            {
                return;
            }
            continue;
        }
        let marked = cur | SRW_CONTENDED;
        if cur != marked
            && a.compare_exchange_weak(cur, marked, Ordering::Relaxed, Ordering::Relaxed)
                .is_err()
        {
            continue;
        }
        HOST_PLATFORM.futex_wait(srw, marked, None);
    }
}

#[inline]
pub extern "win64" fn RtlReleaseSRWLockShared(srw: *mut u32) {
    if srw.is_null() {
        return;
    }
    let a = unsafe { &*(srw as *const AtomicU32) };
    let prev = a.fetch_sub(1, Ordering::Release);
    if (prev & SRW_READERS) == 1 && (prev & SRW_CONTENDED) != 0 {
        let _ = a.compare_exchange(SRW_CONTENDED, 0, Ordering::Relaxed, Ordering::Relaxed);
        HOST_PLATFORM.futex_wake(srw, u32::MAX);
    }
}

#[inline]
pub extern "win64" fn RtlTryAcquireSRWLockExclusive(srw: *mut u32) -> u8 {
    if srw.is_null() {
        return 0;
    }
    let a = unsafe { &*(srw as *const AtomicU32) };
    let cur = a.load(Ordering::Relaxed);
    if (cur & !SRW_CONTENDED) == 0
        && a.compare_exchange(cur, cur | SRW_EXCL, Ordering::Acquire, Ordering::Relaxed)
            .is_ok()
    {
        1
    } else {
        0
    }
}

#[inline]
pub extern "win64" fn RtlTryAcquireSRWLockShared(srw: *mut u32) -> u8 {
    if srw.is_null() {
        return 0;
    }
    let a = unsafe { &*(srw as *const AtomicU32) };
    let cur = a.load(Ordering::Acquire);
    if (cur & SRW_EXCL) == 0
        && a.compare_exchange(cur, cur + 1, Ordering::Acquire, Ordering::Relaxed)
            .is_ok()
    {
        1
    } else {
        0
    }
}

// In-place futex Windows CONDITION_VARIABLE (low 32 bits = monotonic wake generation counter;
// zero global mutex, zero HashMap, zero Arc, zero lost-wakeup race!)
pub extern "win64" fn RtlInitializeConditionVariable(cv: *mut usize) {
    if !cv.is_null() {
        unsafe { cv.write_unaligned(0) };
    }
}

#[inline]
pub extern "win64" fn RtlWakeConditionVariable(cv: *mut usize) {
    if !cv.is_null() {
        let a = unsafe { &*(cv as *const AtomicU32) };
        a.fetch_add(1, Ordering::Release);
        HOST_PLATFORM.futex_wake(cv as *const u32, 1);
    }
}

#[inline]
pub extern "win64" fn RtlWakeAllConditionVariable(cv: *mut usize) {
    if !cv.is_null() {
        let a = unsafe { &*(cv as *const AtomicU32) };
        a.fetch_add(1, Ordering::Release);
        HOST_PLATFORM.futex_wake(cv as *const u32, u32::MAX);
    }
}

pub extern "win64" fn RtlSleepConditionVariableCS(cv: *mut usize, cs: *mut c_void, timeout_ms: u32) -> i32 {
    if cv.is_null() || cs.is_null() {
        return STATUS_INVALID_PARAMETER;
    }
    let a = unsafe { &*(cv as *const AtomicU32) };
    let seq = a.load(Ordering::Acquire);
    RtlLeaveCriticalSection(cs);
    let timeout = if timeout_ms == INFINITE { None } else { Some(timeout_ms) };
    let start = if timeout.is_some() { Some(std::time::Instant::now()) } else { None };
    HOST_PLATFORM.futex_wait(cv as *const u32, seq, timeout);
    let timed_out = if let Some(st) = start {
        a.load(Ordering::Acquire) == seq && st.elapsed().as_millis() >= timeout_ms as u128
    } else {
        false
    };
    RtlEnterCriticalSection(cs);
    if timed_out { STATUS_TIMEOUT } else { STATUS_SUCCESS }
}

pub extern "win64" fn RtlSleepConditionVariableSRW(cv: *mut usize, srw: *mut u32, timeout_ms: u32, flags: u32) -> i32 {
    if cv.is_null() || srw.is_null() {
        return STATUS_INVALID_PARAMETER;
    }
    let shared = (flags & 1) != 0;
    let a = unsafe { &*(cv as *const AtomicU32) };
    let seq = a.load(Ordering::Acquire);
    if shared {
        RtlReleaseSRWLockShared(srw);
    } else {
        RtlReleaseSRWLockExclusive(srw);
    }
    let timeout = if timeout_ms == INFINITE { None } else { Some(timeout_ms) };
    let start = if timeout.is_some() { Some(std::time::Instant::now()) } else { None };
    HOST_PLATFORM.futex_wait(cv as *const u32, seq, timeout);
    let timed_out = if let Some(st) = start {
        a.load(Ordering::Acquire) == seq && st.elapsed().as_millis() >= timeout_ms as u128
    } else {
        false
    };
    if shared {
        RtlAcquireSRWLockShared(srw);
    } else {
        RtlAcquireSRWLockExclusive(srw);
    }
    if timed_out { STATUS_TIMEOUT } else { STATUS_SUCCESS }
}

// ---------- Version, Time, SEH/VEH, Memory Helpers ----------

pub extern "win64" fn RtlGetCurrentPeb() -> usize {
    WinRuntime::global().peb_addr() as usize
}

pub extern "win64" fn RtlGetNtVersionNumbers(major: *mut u32, minor: *mut u32, build: *mut u32) {
    unsafe {
        if !major.is_null() { *major = 10; }
        if !minor.is_null() { *minor = 0; }
        if !build.is_null() { *build = 0xF000_0000 | 22631; }
    }
}

pub extern "win64" fn NtSetInformationProcess(_h: usize, _cls: u32, _info: *const c_void, _len: u32) -> i32 {
    STATUS_SUCCESS
}

pub extern "win64" fn RtlGetVersion(info: *mut RtlOsVersionInfoW) -> i32 {
    if info.is_null() {
        return STATUS_INVALID_PARAMETER;
    }
    unsafe {
        (*info).dw_major_version = 10;
        (*info).dw_minor_version = 0;
        (*info).dw_build_number = 22631;
        (*info).dw_platform_id = 2; // VER_PLATFORM_WIN32_NT
        (*info).sz_csd_version[0] = 0;
    }
    STATUS_SUCCESS
}

pub extern "win64" fn NtQueryPerformanceCounter(counter: *mut i64, freq: *mut i64) -> i32 {
    if !counter.is_null() {
        unsafe { *counter = (HOST_PLATFORM.monotonic_nanos() / 100) as i64 }; // 10 MHz QPC (matches Windows 10/11)
    }
    if !freq.is_null() {
        unsafe { *freq = 10_000_000 };
    }
    STATUS_SUCCESS
}

pub extern "win64" fn NtTerminateProcess(_handle: usize, exit_code: i32) -> i32 {
    std::process::exit(exit_code);
}

pub extern "win64" fn RtlNtStatusToDosError(status: i32) -> u32 {
    match status {
        STATUS_SUCCESS => 0,
        STATUS_OBJECT_NAME_NOT_FOUND => 2, // ERROR_FILE_NOT_FOUND
        STATUS_INVALID_HANDLE => 6,        // ERROR_INVALID_HANDLE
        STATUS_NO_MEMORY => 8,             // ERROR_NOT_ENOUGH_MEMORY
        STATUS_INVALID_PARAMETER => 87,    // ERROR_INVALID_PARAMETER
        STATUS_TIMEOUT => 258,             // WAIT_TIMEOUT
        _ => 317,
    }
}

pub extern "win64" fn RtlInitUnicodeString(dest: *mut UnicodeString, src: *const u16) {
    if dest.is_null() {
        return;
    }
    if src.is_null() {
        unsafe {
            (*dest).length = 0;
            (*dest).maximum_length = 0;
            (*dest).buffer = 0;
        }
        return;
    }
    let mut len = 0usize;
    while len < 32766 && unsafe { *src.add(len) } != 0 {
        len += 1;
    }
    unsafe {
        (*dest).length = (len * 2) as u16;
        (*dest).maximum_length = ((len + 1) * 2) as u16;
        (*dest).buffer = src as u64;
    }
}

pub extern "win64" fn RtlAddVectoredExceptionHandler(first: u32, handler: VectoredHandlerFn) -> usize {
    seh::add_vectored_exception_handler(first, handler)
}

pub extern "win64" fn RtlRemoveVectoredExceptionHandler(handle: usize) -> u32 {
    seh::remove_vectored_exception_handler(handle)
}

pub extern "win64" fn RtlLookupFunctionEntry(
    control_pc: u64,
    image_base: *mut u64,
    _history: *mut c_void,
) -> *const obuntu_win_pe::RuntimeFunction {
    if let Some((base, rf_ptr)) = seh::lookup_function_entry_ptr(control_pc) {
        if !image_base.is_null() {
            unsafe { *image_base = base };
        }
        rf_ptr
    } else {
        std::ptr::null()
    }
}

pub extern "win64" fn RtlCaptureContext(ctx: *mut Win64Context) {
    if !ctx.is_null() {
        seh::capture_context(unsafe { &mut *ctx });
    }
}

pub extern "win64" fn RtlRestoreContext(ctx: *const Win64Context, _rec: *mut ExceptionRecord) {
    if !ctx.is_null() {
        #[cfg(target_arch = "x86_64")]
        unsafe { seh::restore_context(&*ctx) };
    }
}

pub extern "win64" fn RtlVirtualUnwind(
    handler_type: u32,
    image_base: u64,
    control_pc: u64,
    function_entry: *const obuntu_win_pe::RuntimeFunction,
    context_record: *mut Win64Context,
    handler_data: *mut *mut c_void,
    establisher_frame: *mut u64,
    _context_pointers: *mut c_void,
) -> usize {
    if function_entry.is_null() || context_record.is_null() {
        return 0;
    }
    let rf = unsafe { &*function_entry };
    let ctx = unsafe { &mut *context_record };
    let res = seh::virtual_unwind(handler_type, image_base, control_pc, rf, ctx);
    if !handler_data.is_null() {
        unsafe { *handler_data = res.handler_data };
    }
    if !establisher_frame.is_null() {
        unsafe { *establisher_frame = res.establisher_frame };
    }
    res.handler
}

pub extern "win64" fn RtlRaiseException(rec: *mut ExceptionRecord) {
    if rec.is_null() {
        return;
    }
    let mut ctx = Win64Context::default();
    seh::capture_context(&mut ctx);
    let handled = unsafe { seh::dispatch_exception(&mut *rec, &mut ctx) };
    if !handled {
        eprintln!(
            "[osmund-win-aot] unhandled RtlRaiseException code=0x{:08x}",
            unsafe { (*rec).exception_code }
        );
        std::process::exit(1);
    }
}

pub extern "win64" fn RtlUnwindEx(
    target_frame: usize,
    target_ip: usize,
    exception_record: *mut ExceptionRecord,
    return_value: usize,
    context: *mut Win64Context,
    history: *mut c_void,
) {
    if context.is_null() {
        return;
    }
    let ctx = unsafe { &mut *context };
    if ctx.rip == 0 {
        seh::capture_context(ctx);
    }
    seh::unwind_ex_walk(
        target_frame as u64,
        target_ip as u64,
        exception_record,
        return_value as u64,
        ctx,
        history,
    );
    if target_ip != 0 {
        #[cfg(target_arch = "x86_64")]
        unsafe { seh::restore_context(ctx) };
    }
}

pub extern "win64" fn RtlUnwind(
    target_frame: usize,
    target_ip: usize,
    exception_record: *mut ExceptionRecord,
    return_value: usize,
) {
    let mut ctx = Win64Context::default();
    seh::capture_context(&mut ctx);
    RtlUnwindEx(
        target_frame,
        target_ip,
        exception_record,
        return_value,
        &mut ctx,
        std::ptr::null_mut(),
    );
}

pub extern "win64" fn RtlMoveMemory(dst: *mut u8, src: *const u8, len: usize) {
    if !dst.is_null() && !src.is_null() && len > 0 {
        unsafe { std::ptr::copy(src, dst, len) };
    }
}

pub extern "win64" fn RtlCopyMemory(dst: *mut u8, src: *const u8, len: usize) {
    RtlMoveMemory(dst, src, len);
}

pub extern "win64" fn RtlZeroMemory(dst: *mut u8, len: usize) {
    if !dst.is_null() && len > 0 {
        unsafe { std::ptr::write_bytes(dst, 0, len) };
    }
}

pub extern "win64" fn RtlFillMemory(dst: *mut u8, len: usize, fill: u8) {
    if !dst.is_null() && len > 0 {
        unsafe { std::ptr::write_bytes(dst, fill, len) };
    }
}

pub extern "win64" fn RtlCompareMemory(a: *const u8, b: *const u8, len: usize) -> usize {
    if a.is_null() || b.is_null() {
        return 0;
    }
    let sa = unsafe { std::slice::from_raw_parts(a, len) };
    let sb = unsafe { std::slice::from_raw_parts(b, len) };
    sa.iter().zip(sb.iter()).take_while(|(x, y)| x == y).count()
}

pub extern "win64" fn RtlEqualMemory(a: *const u8, b: *const u8, len: usize) -> u8 {
    if RtlCompareMemory(a, b, len) == len { 1 } else { 0 }
}

pub fn register_symbols(reg: &SymbolRegistry) {
    reg.register_many(
        "ntdll.dll",
        &[
            ("NtAllocateVirtualMemory", NtAllocateVirtualMemory as *const () as usize),
            ("ZwAllocateVirtualMemory", NtAllocateVirtualMemory as *const () as usize),
            ("NtFreeVirtualMemory", NtFreeVirtualMemory as *const () as usize),
            ("ZwFreeVirtualMemory", NtFreeVirtualMemory as *const () as usize),
            ("NtProtectVirtualMemory", NtProtectVirtualMemory as *const () as usize),
            ("ZwProtectVirtualMemory", NtProtectVirtualMemory as *const () as usize),
            ("NtQueryVirtualMemory", NtQueryVirtualMemory as *const () as usize),
            ("NtCreateFile", NtCreateFile as *const () as usize),
            ("NtReadFile", NtReadFile as *const () as usize),
            ("NtWriteFile", NtWriteFile as *const () as usize),
            ("NtClose", NtClose as *const () as usize),
            ("NtCreateSection", NtCreateSection as *const () as usize),
            ("NtMapViewOfSection", NtMapViewOfSection as *const () as usize),
            ("NtUnmapViewOfSection", NtUnmapViewOfSection as *const () as usize),
            ("NtCreateEvent", NtCreateEvent as *const () as usize),
            ("NtSetEvent", NtSetEvent as *const () as usize),
            ("NtResetEvent", NtResetEvent as *const () as usize),
            ("NtWaitForSingleObject", NtWaitForSingleObject as *const () as usize),
            ("NtDelayExecution", NtDelayExecution as *const () as usize),
            ("NtQueryPerformanceCounter", NtQueryPerformanceCounter as *const () as usize),
            ("NtTerminateProcess", NtTerminateProcess as *const () as usize),
            ("RtlGetVersion", RtlGetVersion as *const () as usize),
            ("RtlGetCurrentPeb", RtlGetCurrentPeb as *const () as usize),
            ("RtlGetNtVersionNumbers", RtlGetNtVersionNumbers as *const () as usize),
            ("NtSetInformationProcess", NtSetInformationProcess as *const () as usize),
            ("RtlNtStatusToDosError", RtlNtStatusToDosError as *const () as usize),
            ("RtlInitUnicodeString", RtlInitUnicodeString as *const () as usize),
            ("RtlCreateHeap", RtlCreateHeap as *const () as usize),
            ("RtlDestroyHeap", RtlDestroyHeap as *const () as usize),
            ("RtlAllocateHeap", RtlAllocateHeap as *const () as usize),
            ("RtlReAllocateHeap", RtlReAllocateHeap as *const () as usize),
            ("RtlFreeHeap", RtlFreeHeap as *const () as usize),
            ("RtlSizeHeap", RtlSizeHeap as *const () as usize),
            ("RtlInitializeCriticalSection", RtlInitializeCriticalSection as *const () as usize),
            ("RtlInitializeCriticalSectionAndSpinCount", RtlInitializeCriticalSectionAndSpinCount as *const () as usize),
            ("RtlEnterCriticalSection", RtlEnterCriticalSection as *const () as usize),
            ("RtlTryEnterCriticalSection", RtlTryEnterCriticalSection as *const () as usize),
            ("RtlLeaveCriticalSection", RtlLeaveCriticalSection as *const () as usize),
            ("RtlDeleteCriticalSection", RtlDeleteCriticalSection as *const () as usize),
            ("RtlInitializeSRWLock", RtlInitializeSRWLock as *const () as usize),
            ("RtlAcquireSRWLockExclusive", RtlAcquireSRWLockExclusive as *const () as usize),
            ("RtlReleaseSRWLockExclusive", RtlReleaseSRWLockExclusive as *const () as usize),
            ("RtlAcquireSRWLockShared", RtlAcquireSRWLockShared as *const () as usize),
            ("RtlReleaseSRWLockShared", RtlReleaseSRWLockShared as *const () as usize),
            ("RtlTryAcquireSRWLockExclusive", RtlTryAcquireSRWLockExclusive as *const () as usize),
            ("RtlTryAcquireSRWLockShared", RtlTryAcquireSRWLockShared as *const () as usize),
            ("RtlInitializeConditionVariable", RtlInitializeConditionVariable as *const () as usize),
            ("RtlWakeConditionVariable", RtlWakeConditionVariable as *const () as usize),
            ("RtlWakeAllConditionVariable", RtlWakeAllConditionVariable as *const () as usize),
            ("RtlSleepConditionVariableCS", RtlSleepConditionVariableCS as *const () as usize),
            ("RtlSleepConditionVariableSRW", RtlSleepConditionVariableSRW as *const () as usize),
            ("RtlAddVectoredExceptionHandler", RtlAddVectoredExceptionHandler as *const () as usize),
            ("RtlRemoveVectoredExceptionHandler", RtlRemoveVectoredExceptionHandler as *const () as usize),
            ("RtlLookupFunctionEntry", RtlLookupFunctionEntry as *const () as usize),
            ("RtlVirtualUnwind", RtlVirtualUnwind as *const () as usize),
            ("RtlCaptureContext", RtlCaptureContext as *const () as usize),
            ("RtlRestoreContext", RtlRestoreContext as *const () as usize),
            ("RtlRaiseException", RtlRaiseException as *const () as usize),
            ("RtlUnwind", RtlUnwind as *const () as usize),
            ("RtlUnwindEx", RtlUnwindEx as *const () as usize),
            ("__C_specific_handler", seh::c_specific_handler as *const () as usize),
            ("RtlMoveMemory", RtlMoveMemory as *const () as usize),
            ("RtlCopyMemory", RtlCopyMemory as *const () as usize),
            ("RtlZeroMemory", RtlZeroMemory as *const () as usize),
            ("RtlFillMemory", RtlFillMemory as *const () as usize),
            ("RtlCompareMemory", RtlCompareMemory as *const () as usize),
            ("RtlEqualMemory", RtlEqualMemory as *const () as usize),
        ],
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ntdll_vm_heap_srwlock_and_version_work() {
        let mut base = 0usize;
        let mut sz = 8192usize;
        assert_eq!(NtAllocateVirtualMemory(usize::MAX, &mut base, 0, &mut sz, 0x3000, PAGE_READWRITE), STATUS_SUCCESS);
        assert_ne!(base, 0);
        assert_eq!(sz, 8192);
        let mut old = 0u32;
        assert_eq!(NtProtectVirtualMemory(usize::MAX, &mut base, &mut sz, PAGE_READONLY, &mut old), STATUS_SUCCESS);
        assert_eq!(NtFreeVirtualMemory(usize::MAX, &mut base, &mut sz, 0x8000), STATUS_SUCCESS);

        let p = RtlAllocateHeap(0x10000, 0x08, 128);
        assert!(!p.is_null());
        assert!(RtlSizeHeap(0x10000, 0, p) >= 128);
        assert_eq!(RtlFreeHeap(0x10000, 0, p), 1);

        let mut srw = 0usize;
        RtlInitializeSRWLock(&mut srw);
        RtlAcquireSRWLockExclusive(&mut srw as *mut usize as *mut u32);
        assert_eq!(srw as u32, SRW_EXCL);
        RtlReleaseSRWLockExclusive(&mut srw as *mut usize as *mut u32);
        assert_eq!(srw, 0);

        let mut cs = [0u8; 40];
        assert_eq!(RtlInitializeCriticalSection(cs.as_mut_ptr() as *mut c_void), STATUS_SUCCESS);
        assert_eq!(RtlEnterCriticalSection(cs.as_mut_ptr() as *mut c_void), STATUS_SUCCESS);
        assert_eq!(RtlTryEnterCriticalSection(cs.as_mut_ptr() as *mut c_void), 1);
        assert_eq!(RtlLeaveCriticalSection(cs.as_mut_ptr() as *mut c_void), STATUS_SUCCESS);
        assert_eq!(RtlLeaveCriticalSection(cs.as_mut_ptr() as *mut c_void), STATUS_SUCCESS);
        assert_eq!(RtlDeleteCriticalSection(cs.as_mut_ptr() as *mut c_void), STATUS_SUCCESS);

        let mut ver: RtlOsVersionInfoW = unsafe { std::mem::zeroed() };
        assert_eq!(RtlGetVersion(&mut ver), STATUS_SUCCESS);
        assert_eq!(ver.dw_major_version, 10);
        assert_eq!(ver.dw_build_number, 22631);
    }
}

}
pub use __win_abi_impl::*;
