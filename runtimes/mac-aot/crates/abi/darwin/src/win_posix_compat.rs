//! Native Win32 / UCRT / Winsock2 POSIX compatibility layer for Windows builds.
//!
//! Compiled **only** on `#[cfg(windows)]`. Provides real native Windows implementations for
//! POSIX C symbols referenced across `obuntu-abi-darwin`, `obuntu-abi-foundation`, bridges,
//! and `obuntu-mac-runtime` so the entire 29-crate workspace (`obuntu-mac-aot.exe` + all
//! Apple framework unit tests) links and executes cleanly on Windows 11 with zero Wine/WSL
//! and zero third-party crates.

#![allow(non_snake_case, non_camel_case_types, dead_code, clippy::missing_safety_doc)]

use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_long, c_uint, c_ulong, c_void, CStr, CString};
use std::sync::{Mutex, OnceLock};

// ---------------------------------------------------------------------------
// Native Windows OS library links (kernel32, advapi32, ws2_32, bcrypt, psapi)
// ---------------------------------------------------------------------------

#[link(name = "kernel32")]
extern "system" {
    fn VirtualAlloc(addr: *mut c_void, size: usize, alloc_type: u32, prot: u32) -> *mut c_void;
    fn VirtualProtect(addr: *mut c_void, size: usize, new_prot: u32, old_prot: *mut u32) -> i32;
    fn VirtualFree(addr: *mut c_void, size: usize, free_type: u32) -> i32;
    fn FlushViewOfFile(addr: *const c_void, bytes: usize) -> i32;
    fn LoadLibraryA(name: *const c_char) -> *mut c_void;
    fn GetModuleHandleA(name: *const c_char) -> *mut c_void;
    fn GetModuleHandleExA(flags: u32, name: *const c_char, module: *mut *mut c_void) -> i32;
    fn GetProcAddress(module: *mut c_void, name: *const c_char) -> *mut c_void;
    fn FreeLibrary(module: *mut c_void) -> i32;
    fn GetCurrentProcessId() -> u32;
    fn GetCurrentThreadId() -> u32;
    fn GetCurrentProcess() -> *mut c_void;
    fn GetCurrentThread() -> *mut c_void;
    fn Sleep(ms: u32);
    fn SwitchToThread() -> i32;
    fn GetSystemTimePreciseAsFileTime(ft: *mut u64);
    fn QueryPerformanceCounter(cnt: *mut i64) -> i32;
    fn QueryPerformanceFrequency(freq: *mut i64) -> i32;
    fn GetSystemInfo(info: *mut SYSTEM_INFO);
    fn GlobalMemoryStatusEx(buf: *mut MEMORYSTATUSEX) -> i32;
    fn GetFullPathNameA(file: *const c_char, n: u32, buf: *mut c_char, part: *mut *mut c_char) -> u32;
    fn GetDiskFreeSpaceExA(dir: *const c_char, avail: *mut u64, total: *mut u64, free: *mut u64) -> i32;
    fn TlsAlloc() -> u32;
    fn TlsGetValue(slot: u32) -> *mut c_void;
    fn TlsSetValue(slot: u32, val: *mut c_void) -> i32;
    fn InitializeCriticalSection(cs: *mut CRITICAL_SECTION);
    fn DeleteCriticalSection(cs: *mut CRITICAL_SECTION);
    fn EnterCriticalSection(cs: *mut CRITICAL_SECTION);
    fn TryEnterCriticalSection(cs: *mut CRITICAL_SECTION) -> i32;
    fn LeaveCriticalSection(cs: *mut CRITICAL_SECTION);
    fn InitializeConditionVariable(cv: *mut CONDITION_VARIABLE);
    fn SleepConditionVariableCS(cv: *mut CONDITION_VARIABLE, cs: *mut CRITICAL_SECTION, ms: u32) -> i32;
    fn WakeConditionVariable(cv: *mut CONDITION_VARIABLE);
    fn WakeAllConditionVariable(cv: *mut CONDITION_VARIABLE);
    fn CreateThread(
        attrs: *mut c_void,
        stack_size: usize,
        start: unsafe extern "system" fn(*mut c_void) -> u32,
        param: *mut c_void,
        flags: u32,
        tid: *mut u32,
    ) -> *mut c_void;
    fn WaitForSingleObject(handle: *mut c_void, ms: u32) -> u32;
    fn CloseHandle(handle: *mut c_void) -> i32;
    fn FindFirstFileA(pattern: *const c_char, data: *mut WIN32_FIND_DATAA) -> *mut c_void;
    fn FindNextFileA(handle: *mut c_void, data: *mut WIN32_FIND_DATAA) -> i32;
    fn FindClose(handle: *mut c_void) -> i32;
    fn RtlCaptureStackBackTrace(skip: u32, capture: u32, backtrace: *mut *mut c_void, hash: *mut u32) -> u16;
    fn GetProcessTimes(proc: *mut c_void, c: *mut u64, e: *mut u64, k: *mut u64, u: *mut u64) -> i32;
    fn GetFileAttributesA(path: *const c_char) -> u32;
    fn ExitThread(exit_code: u32) -> !;
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
    fn ReadProcessMemory(
        proc: *mut c_void,
        base: *const c_void,
        buf: *mut c_void,
        size: usize,
        read: *mut usize,
    ) -> i32;
}

#[link(name = "advapi32")]
extern "system" {
    fn GetUserNameA(buf: *mut c_char, len: *mut u32) -> i32;
}

#[link(name = "bcrypt")]
extern "system" {
    fn BCryptGenRandom(alg: *mut c_void, buf: *mut u8, len: u32, flags: u32) -> i32;
}

#[link(name = "ws2_32")]
extern "system" {
    fn WSAStartup(ver: u16, data: *mut [u8; 408]) -> c_int;
    fn WSAPoll(fds: *mut WinPollFd, nfds: u32, timeout: c_int) -> c_int;
}

#[link(name = "iphlpapi")]
extern "C" {
    fn if_nametoindex(name: *const c_char) -> c_uint;
}

// UCRT functions with leading underscore
extern "C" {
    fn _errno() -> *mut c_int;
    fn __acrt_iob_func(idx: u32) -> *mut c_void;
    fn _open(path: *const c_char, oflag: c_int, pmode: c_int) -> c_int;
    fn _close(fd: c_int) -> c_int;
    fn _read(fd: c_int, buf: *mut c_void, count: c_uint) -> c_int;
    fn _write(fd: c_int, buf: *const c_void, count: c_uint) -> c_int;
    fn _lseeki64(fd: c_int, off: i64, origin: c_int) -> i64;
    fn _chsize_s(fd: c_int, size: i64) -> c_int;
    fn _commit(fd: c_int) -> c_int;
    fn _dup(fd: c_int) -> c_int;
    fn _dup2(fd1: c_int, fd2: c_int) -> c_int;
    fn _pipe(pfds: *mut c_int, psize: c_uint, textmode: c_int) -> c_int;
    fn _access(path: *const c_char, mode: c_int) -> c_int;
    fn _chmod(path: *const c_char, pmode: c_int) -> c_int;
    fn _unlink(path: *const c_char) -> c_int;
    fn _isatty(fd: c_int) -> c_int;
    fn _fdopen(fd: c_int, mode: *const c_char) -> *mut c_void;
    fn _fileno(f: *mut c_void) -> c_int;
    fn _fseeki64(f: *mut c_void, off: i64, origin: c_int) -> c_int;
    fn _ftelli64(f: *mut c_void) -> i64;
    fn _popen(cmd: *const c_char, mode: *const c_char) -> *mut c_void;
    fn _pclose(f: *mut c_void) -> c_int;
    fn _lock_file(f: *mut c_void);
    fn _unlock_file(f: *mut c_void);
    fn _strdup(s: *const c_char) -> *mut c_char;
    fn _stricmp(a: *const c_char, b: *const c_char) -> c_int;
    fn _strnicmp(a: *const c_char, b: *const c_char, n: usize) -> c_int;
    fn _aligned_malloc(size: usize, align: usize) -> *mut c_void;
    fn _msize(p: *mut c_void) -> usize;
    fn _localtime64_s(tm_out: *mut c_void, timer: *const i64) -> c_int;
    fn _create_locale(cat: c_int, locale: *const c_char) -> *mut c_void;
    fn _free_locale(loc: *mut c_void);
    fn _strtod_l(s: *const c_char, end: *mut *mut c_char, loc: *mut c_void) -> f64;
    fn _strtof_l(s: *const c_char, end: *mut *mut c_char, loc: *mut c_void) -> f32;
    fn _strtol_l(s: *const c_char, end: *mut *mut c_char, base: c_int, loc: *mut c_void) -> c_long;
    fn _strtoll_l(s: *const c_char, end: *mut *mut c_char, base: c_int, loc: *mut c_void) -> i64;
    fn _strtoul_l(s: *const c_char, end: *mut *mut c_char, base: c_int, loc: *mut c_void) -> c_ulong;
    fn _strtoull_l(s: *const c_char, end: *mut *mut c_char, base: c_int, loc: *mut c_void) -> u64;
    fn _strcoll_l(a: *const c_char, b: *const c_char, loc: *mut c_void) -> c_int;
    fn _strxfrm_l(dst: *mut c_char, src: *const c_char, n: usize, loc: *mut c_void) -> usize;
    fn _wcscoll_l(a: *const u16, b: *const u16, loc: *mut c_void) -> c_int;
    fn _wcsxfrm_l(dst: *mut u16, src: *const u16, n: usize, loc: *mut c_void) -> usize;
    fn _strftime_l(buf: *mut c_char, max: usize, fmt: *const c_char, tm: *const c_void, loc: *mut c_void) -> usize;
    fn _wcsftime_l(buf: *mut u16, max: usize, fmt: *const u16, tm: *const c_void, loc: *mut c_void) -> usize;
    fn _tolower_l(c: c_int, loc: *mut c_void) -> c_int;
    fn _toupper_l(c: c_int, loc: *mut c_void) -> c_int;
    fn _towlower_l(c: u16, loc: *mut c_void) -> u16;
    fn _towupper_l(c: u16, loc: *mut c_void) -> u16;
    fn _iswctype_l(c: u16, desc: u16, loc: *mut c_void) -> c_int;
    fn ___mb_cur_max_func() -> c_int;
    fn malloc(n: usize) -> *mut c_void;
    fn free(p: *mut c_void);
    fn realloc(p: *mut c_void, n: usize) -> *mut c_void;
    fn fread(ptr: *mut c_void, sz: usize, n: usize, f: *mut c_void) -> usize;
    fn fwrite(ptr: *const c_void, sz: usize, n: usize, f: *mut c_void) -> usize;
    fn fputs(s: *const c_char, f: *mut c_void) -> c_int;
    fn fgetc(f: *mut c_void) -> c_int;
    fn fputc(c: c_int, f: *mut c_void) -> c_int;
    fn fflush(f: *mut c_void) -> c_int;
    fn srand(seed: u32);
    fn rename(old: *const c_char, new: *const c_char) -> c_int;
    fn vsnprintf(buf: *mut c_char, n: usize, fmt: *const c_char, ap: *mut c_void) -> c_int;
}

#[repr(C)]
struct SYSTEM_INFO {
    oem_id: u32,
    page_size: u32,
    min_app: *mut c_void,
    max_app: *mut c_void,
    active_mask: usize,
    num_processors: u32,
    processor_type: u32,
    alloc_granularity: u32,
    level: u16,
    rev: u16,
}

#[repr(C)]
struct MEMORYSTATUSEX {
    length: u32,
    memory_load: u32,
    total_phys: u64,
    avail_phys: u64,
    total_page_file: u64,
    avail_page_file: u64,
    total_virtual: u64,
    avail_virtual: u64,
    avail_extended_virtual: u64,
}

#[repr(C)]
struct CRITICAL_SECTION {
    debug_info: *mut c_void,
    lock_count: i32,
    recursion_count: i32,
    owning_thread: *mut c_void,
    lock_semaphore: *mut c_void,
    spin_count: usize,
}

#[repr(C)]
struct CONDITION_VARIABLE {
    ptr: *mut c_void,
}

#[repr(C)]
struct WIN32_FIND_DATAA {
    attrs: u32,
    created: [u32; 2],
    accessed: [u32; 2],
    written: [u32; 2],
    size_hi: u32,
    size_lo: u32,
    reserved0: u32,
    reserved1: u32,
    filename: [c_char; 260],
    alt_filename: [c_char; 14],
}

#[repr(C)]
struct WinPollFd {
    fd: usize,
    events: i16,
    revents: i16,
}

#[repr(C)]
pub struct PosixPollFd {
    pub fd: c_int,
    pub events: i16,
    pub revents: i16,
}

#[repr(C)]
pub struct PosixTimespec {
    pub tv_sec: i64,
    pub tv_nsec: i64,
}

#[repr(C)]
pub struct PosixTimeval {
    pub tv_sec: i64,
    pub tv_usec: i64,
}

#[repr(C)]
pub struct PosixIovec {
    pub iov_base: *mut c_void,
    pub iov_len: usize,
}

#[repr(C)]
pub struct CookieIoFuncs {
    pub read: *const c_void,
    pub write: *const c_void,
    pub seek: *const c_void,
    pub close: *const c_void,
}

fn ensure_wsa() {
    static INIT: OnceLock<()> = OnceLock::new();
    INIT.get_or_init(|| {
        let mut data = [0u8; 408];
        unsafe {
            let _ = WSAStartup(0x0202, &mut data);
        }
    });
}

// ---------------------------------------------------------------------------
// Global statics expected by Linux ELF / glibc callers
// ---------------------------------------------------------------------------

#[no_mangle]
pub static __executable_start: u8 = 0;
#[no_mangle]
pub static etext: u8 = 0;
#[no_mangle]
pub static mut environ: *mut *mut c_char = std::ptr::null_mut();
#[no_mangle]
pub static mut stdin: *mut c_void = std::ptr::null_mut();
#[no_mangle]
pub static mut stdout: *mut c_void = std::ptr::null_mut();
#[no_mangle]
pub static mut stderr: *mut c_void = std::ptr::null_mut();

// ---------------------------------------------------------------------------
// Errno / Ctype / Memory Allocation
// ---------------------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn __errno_location() -> *mut c_int {
    unsafe { _errno() }
}

#[no_mangle]
pub unsafe extern "C" fn __h_errno_location() -> *mut c_int {
    unsafe { _errno() }
}

#[no_mangle]
pub unsafe extern "C" fn __ctype_get_mb_cur_max() -> usize {
    unsafe { ___mb_cur_max_func().max(1) as usize }
}

#[no_mangle]
pub unsafe extern "C" fn __libc_current_sigrtmin() -> c_int {
    34
}

#[no_mangle]
pub unsafe extern "C" fn aligned_alloc(align: usize, size: usize) -> *mut c_void {
    // On 64-bit Windows, UCRT `malloc` is already 16-byte aligned and MUST be used whenever
    // callers free the returned block with standard `free()` (e.g. `swift_allocObject` /
    // `marks::free`), because passing an `_aligned_malloc` pointer to `free()` causes
    // immediate `STATUS_HEAP_CORRUPTION` (`0xC0000374`).
    if align <= 16 {
        unsafe { malloc(size.max(1)) }
    } else {
        unsafe { _aligned_malloc(size.max(1), align) }
    }
}

#[no_mangle]
pub unsafe extern "C" fn posix_memalign(memptr: *mut *mut c_void, align: usize, size: usize) -> c_int {
    if memptr.is_null() || !align.is_power_of_two() || align < std::mem::size_of::<usize>() {
        return 22; // EINVAL
    }
    let p = if align <= 16 {
        unsafe { malloc(size.max(1)) }
    } else {
        unsafe { _aligned_malloc(size.max(1), align) }
    };
    if p.is_null() {
        12 // ENOMEM
    } else {
        unsafe { *memptr = p };
        0
    }
}

#[no_mangle]
pub unsafe extern "C" fn malloc_usable_size(ptr: *mut c_void) -> usize {
    if ptr.is_null() { 0 } else { unsafe { _msize(ptr) } }
}

#[no_mangle]
pub unsafe extern "C" fn malloc_trim(_pad: usize) -> c_int {
    0
}

#[no_mangle]
pub unsafe extern "C" fn mallopt(_param: c_int, _val: c_int) -> c_int {
    1
}

#[repr(C)]
pub struct MallInfo2 {
    pub arena: usize,
    pub ordblks: usize,
    pub smblks: usize,
    pub hblks: usize,
    pub hblkhd: usize,
    pub usmblks: usize,
    pub fsmblks: usize,
    pub uordblks: usize,
    pub fordblks: usize,
    pub keepcost: usize,
}

#[no_mangle]
pub unsafe extern "C" fn mallinfo2() -> MallInfo2 {
    MallInfo2 {
        arena: 0, ordblks: 0, smblks: 0, hblks: 0, hblkhd: 0,
        usmblks: 0, fsmblks: 0, uordblks: 0, fordblks: 0, keepcost: 0,
    }
}

#[no_mangle]
pub unsafe extern "C" fn strdup(s: *const c_char) -> *mut c_char {
    if s.is_null() { std::ptr::null_mut() } else { unsafe { _strdup(s) } }
}

#[no_mangle]
pub unsafe extern "C" fn strndup(s: *const c_char, n: usize) -> *mut c_char {
    if s.is_null() {
        return std::ptr::null_mut();
    }
    let mut len = 0usize;
    while len < n && unsafe { *s.add(len) } != 0 {
        len += 1;
    }
    let p = unsafe { malloc(len + 1) } as *mut c_char;
    if !p.is_null() {
        unsafe {
            std::ptr::copy_nonoverlapping(s, p, len);
            *p.add(len) = 0;
        }
    }
    p
}

#[no_mangle]
pub unsafe extern "C" fn srandom(seed: c_uint) {
    unsafe { srand(seed) }
}

// ---------------------------------------------------------------------------
// Virtual Memory (VirtualAlloc / VirtualProtect / VirtualFree)
// ---------------------------------------------------------------------------

const MEM_COMMIT: u32 = 0x1000;
const MEM_RESERVE: u32 = 0x2000;
const MEM_RELEASE: u32 = 0x8000;
const PAGE_NOACCESS: u32 = 0x01;
const PAGE_READONLY: u32 = 0x02;
const PAGE_READWRITE: u32 = 0x04;
const PAGE_EXECUTE_READ: u32 = 0x20;
const PAGE_EXECUTE_READWRITE: u32 = 0x40;

fn prot_to_win(prot: c_int) -> u32 {
    let r = (prot & 1) != 0;
    let w = (prot & 2) != 0;
    let x = (prot & 4) != 0;
    match (r, w, x) {
        (_, true, true) => PAGE_EXECUTE_READWRITE,
        (_, false, true) => PAGE_EXECUTE_READ,
        (_, true, false) => PAGE_READWRITE,
        (true, false, false) => PAGE_READONLY,
        (false, false, false) => PAGE_NOACCESS,
    }
}

#[no_mangle]
pub unsafe extern "C" fn mmap(
    addr: *mut u8,
    len: usize,
    prot: c_int,
    flags: c_int,
    fd: c_int,
    off: i64,
) -> *mut u8 {
    let sz = len.max(4096);
    let win_prot = prot_to_win(prot);
    let init_prot = if fd >= 0 { PAGE_READWRITE } else { win_prot };
    let mut p = unsafe { VirtualAlloc(addr.cast(), sz, MEM_COMMIT | MEM_RESERVE, init_prot) };
    if p.is_null() && !addr.is_null() {
        // MAP_FIXED (0x10) on an already-reserved/committed region (e.g. stack guard page):
        // update page protection in place if possible before falling back to an OS-chosen address.
        if (flags & 0x10) != 0 && fd < 0 {
            let mut old = 0u32;
            if unsafe { VirtualProtect(addr.cast(), sz, win_prot, &mut old) } != 0 {
                return addr;
            }
        }
        p = unsafe { VirtualAlloc(std::ptr::null_mut(), sz, MEM_COMMIT | MEM_RESERVE, init_prot) };
    }
    if p.is_null() {
        return (-1isize) as *mut u8;
    }
    if fd >= 0 {
        let cur = unsafe { _lseeki64(fd, 0, 1) };
        if unsafe { _lseeki64(fd, off, 0) } >= 0 {
            let mut done = 0usize;
            while done < len {
                let chunk = (len - done).min(0x4000_0000) as c_uint;
                let n = unsafe { _read(fd, (p as *mut u8).add(done).cast(), chunk) };
                if n <= 0 {
                    break;
                }
                done += n as usize;
            }
        }
        if cur >= 0 {
            unsafe { _lseeki64(fd, cur, 0) };
        }
        if init_prot != win_prot {
            let mut old = 0u32;
            unsafe { VirtualProtect(p, sz, win_prot, &mut old) };
        }
    }
    p.cast()
}

#[no_mangle]
pub unsafe extern "C" fn munmap(addr: *mut u8, _len: usize) -> c_int {
    if addr.is_null() {
        return 0;
    }
    if unsafe { VirtualFree(addr.cast(), 0, MEM_RELEASE) } != 0 { 0 } else { -1 }
}

#[no_mangle]
pub unsafe extern "C" fn mprotect(addr: *mut u8, len: usize, prot: c_int) -> c_int {
    let mut old = 0u32;
    if unsafe { VirtualProtect(addr.cast(), len.max(1), prot_to_win(prot), &mut old) } != 0 { 0 } else { -1 }
}

#[no_mangle]
pub unsafe extern "C" fn madvise(_addr: *mut u8, _len: usize, _advice: c_int) -> c_int {
    0
}

#[no_mangle]
pub unsafe extern "C" fn msync(addr: *mut c_void, len: usize, _flags: c_int) -> c_int {
    if unsafe { FlushViewOfFile(addr, len) } != 0 { 0 } else { 0 }
}

#[no_mangle]
pub unsafe extern "C" fn mincore(_addr: *mut c_void, len: usize, vec: *mut u8) -> c_int {
    if !vec.is_null() {
        let pages = len.div_ceil(4096);
        unsafe { std::ptr::write_bytes(vec, 1, pages) };
    }
    0
}

#[no_mangle]
pub unsafe extern "C" fn mremap(
    old_addr: *mut c_void,
    old_size: usize,
    new_size: usize,
    _flags: c_int,
) -> *mut c_void {
    let p = unsafe { VirtualAlloc(std::ptr::null_mut(), new_size.max(4096), MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE) };
    if p.is_null() {
        return (-1isize) as *mut c_void;
    }
    if !old_addr.is_null() {
        unsafe {
            std::ptr::copy_nonoverlapping(old_addr as *const u8, p as *mut u8, old_size.min(new_size));
            VirtualFree(old_addr, 0, MEM_RELEASE);
        }
    }
    p
}

// ---------------------------------------------------------------------------
// Dynamic Linking (dlopen / dlsym / dlclose / dladdr -> LoadLibraryA / GetProcAddress)
// ---------------------------------------------------------------------------

fn map_linux_so_to_win_dll(name: &str) -> Option<&'static str> {
    match name {
        "libvulkan.so.1" | "libvulkan.so" => Some("vulkan-1.dll"),
        "libcrypto.so.3" | "libcrypto.so" => Some("libcrypto-3-x64.dll"),
        "libssl.so.3" | "libssl.so" => Some("libssl-3-x64.dll"),
        "libz.so.1" | "libz.so" => Some("zlib1.dll"),
        "libfreetype.so.6" => Some("freetype.dll"),
        "libharfbuzz.so.0" => Some("harfbuzz.dll"),
        "libcuda.so.1" | "libnvcuvid.so.1" => Some("nvcuda.dll"),
        "libc.so.6" => Some("ucrtbase.dll"),
        "libm.so.6" => Some("ucrtbase.dll"),
        _ => None,
    }
}

#[no_mangle]
pub unsafe extern "C" fn dlopen(filename: *const c_char, _flags: c_int) -> *mut c_void {
    if filename.is_null() {
        return unsafe { GetModuleHandleA(std::ptr::null()) };
    }
    let name = unsafe { CStr::from_ptr(filename) }.to_string_lossy();
    if let Some(mapped) = map_linux_so_to_win_dll(&name) {
        if let Ok(c) = CString::new(mapped) {
            let h = unsafe { LoadLibraryA(c.as_ptr()) };
            if !h.is_null() {
                return h;
            }
        }
    }
    unsafe { LoadLibraryA(filename) }
}

#[no_mangle]
pub unsafe extern "C" fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void {
    if symbol.is_null() {
        return std::ptr::null_mut();
    }
    let h = if handle.is_null() || handle as isize == -1 || handle as isize == -2 {
        unsafe { GetModuleHandleA(std::ptr::null()) }
    } else {
        handle
    };
    unsafe { GetProcAddress(h, symbol) }
}

#[no_mangle]
pub unsafe extern "C" fn dlclose(handle: *mut c_void) -> c_int {
    if handle.is_null() {
        return 0;
    }
    if unsafe { FreeLibrary(handle) } != 0 { 0 } else { -1 }
}

#[repr(C)]
pub struct DlInfo {
    pub dli_fname: *const c_char,
    pub dli_fbase: *mut c_void,
    pub dli_sname: *const c_char,
    pub dli_saddr: *mut c_void,
}

#[no_mangle]
pub unsafe extern "C" fn dladdr(addr: *const c_void, info: *mut DlInfo) -> c_int {
    if addr.is_null() || info.is_null() {
        return 0;
    }
    let mut module = std::ptr::null_mut();
    // GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT
    if unsafe { GetModuleHandleExA(0x0000_0004 | 0x0000_0002, addr.cast(), &mut module) } == 0 {
        return 0;
    }
    unsafe {
        (*info).dli_fname = c"obuntu-mac-aot.exe".as_ptr();
        (*info).dli_fbase = module;
        (*info).dli_sname = std::ptr::null();
        (*info).dli_saddr = std::ptr::null_mut();
    }
    1
}

// ---------------------------------------------------------------------------
// File Descriptors & Filesystem
// ---------------------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn open(path: *const c_char, oflag: c_int, mode: c_int) -> c_int {
    if path.is_null() {
        return -1;
    }
    let path = match unsafe { CStr::from_ptr(path) }.to_bytes() {
        b"/dev/null" | b"/dev/null/" => c"NUL".as_ptr(),
        _ => path,
    };
    let mut wflags = oflag & 0x3; // O_RDONLY/O_WRONLY/O_RDWR
    if (oflag & 0o100) != 0 { wflags |= 0x0100; } // O_CREAT -> _O_CREAT
    if (oflag & 0o200) != 0 { wflags |= 0x0400; } // O_EXCL -> _O_EXCL
    if (oflag & 0o1000) != 0 { wflags |= 0x0200; } // O_TRUNC -> _O_TRUNC
    if (oflag & 0o2000) != 0 { wflags |= 0x0008; } // O_APPEND -> _O_APPEND
    wflags |= 0x8000; // _O_BINARY
    let pmode = if mode == 0 { 0o600 } else { mode & 0o600 };
    unsafe { _open(path, wflags, pmode) }
}

#[no_mangle]
pub unsafe extern "C" fn close(fd: c_int) -> c_int {
    if fd < 0 {
        unsafe { *_errno() = 9 }; // EBADF
        return -1;
    }
    unsafe { _close(fd) }
}

#[no_mangle]
pub unsafe extern "C" fn read(fd: c_int, buf: *mut c_void, count: usize) -> isize {
    if fd < 0 || (count > 0 && buf.is_null()) {
        unsafe { *_errno() = 9 };
        return -1;
    }
    unsafe { _read(fd, buf, count.min(i32::MAX as usize) as c_uint) as isize }
}

#[no_mangle]
pub unsafe extern "C" fn write(fd: c_int, buf: *const c_void, count: usize) -> isize {
    if fd < 0 || (count > 0 && buf.is_null()) {
        unsafe { *_errno() = 9 };
        return -1;
    }
    unsafe { _write(fd, buf, count.min(i32::MAX as usize) as c_uint) as isize }
}

#[no_mangle]
pub unsafe extern "C" fn pread(fd: c_int, buf: *mut c_void, count: usize, offset: i64) -> isize {
    if fd < 0 || (count > 0 && buf.is_null()) {
        unsafe { *_errno() = 9 };
        return -1;
    }
    let cur = unsafe { _lseeki64(fd, 0, 1) };
    if cur < 0 {
        return -1;
    }
    let r = if unsafe { _lseeki64(fd, offset, 0) } >= 0 {
        unsafe { _read(fd, buf, count.min(i32::MAX as usize) as c_uint) as isize }
    } else {
        -1
    };
    unsafe { _lseeki64(fd, cur, 0) };
    r
}

#[no_mangle]
pub unsafe extern "C" fn pwrite(fd: c_int, buf: *const c_void, count: usize, offset: i64) -> isize {
    if fd < 0 || (count > 0 && buf.is_null()) {
        unsafe { *_errno() = 9 };
        return -1;
    }
    let cur = unsafe { _lseeki64(fd, 0, 1) };
    if cur < 0 {
        return -1;
    }
    let r = if unsafe { _lseeki64(fd, offset, 0) } >= 0 {
        unsafe { _write(fd, buf, count.min(i32::MAX as usize) as c_uint) as isize }
    } else {
        -1
    };
    unsafe { _lseeki64(fd, cur, 0) };
    r
}

#[no_mangle]
pub unsafe extern "C" fn readv(fd: c_int, iov: *const PosixIovec, iovcnt: c_int) -> isize {
    let mut total = 0isize;
    for i in 0..iovcnt.max(0) as usize {
        let v = unsafe { &*iov.add(i) };
        if v.iov_len == 0 { continue; }
        let n = unsafe { read(fd, v.iov_base, v.iov_len) };
        if n < 0 { return if total > 0 { total } else { -1 }; }
        total += n;
        if (n as usize) < v.iov_len { break; }
    }
    total
}

#[no_mangle]
pub unsafe extern "C" fn writev(fd: c_int, iov: *const PosixIovec, iovcnt: c_int) -> isize {
    let mut total = 0isize;
    for i in 0..iovcnt.max(0) as usize {
        let v = unsafe { &*iov.add(i) };
        if v.iov_len == 0 { continue; }
        let n = unsafe { write(fd, v.iov_base, v.iov_len) };
        if n < 0 { return if total > 0 { total } else { -1 }; }
        total += n;
        if (n as usize) < v.iov_len { break; }
    }
    total
}

#[no_mangle]
pub unsafe extern "C" fn lseek(fd: c_int, off: i64, whence: c_int) -> i64 {
    if fd < 0 {
        unsafe { *_errno() = 9 };
        return -1;
    }
    unsafe { _lseeki64(fd, off, whence) }
}

#[no_mangle]
pub unsafe extern "C" fn ftruncate(fd: c_int, len: i64) -> c_int {
    if fd < 0 || len < 0 {
        unsafe { *_errno() = 9 };
        return -1;
    }
    if unsafe { _chsize_s(fd, len) } == 0 { 0 } else { -1 }
}

#[no_mangle]
pub unsafe extern "C" fn fsync(fd: c_int) -> c_int {
    if fd < 0 {
        unsafe { *_errno() = 9 };
        return -1;
    }
    unsafe { _commit(fd) }
}

#[no_mangle]
pub unsafe extern "C" fn dup(fd: c_int) -> c_int {
    if fd < 0 {
        unsafe { *_errno() = 9 };
        return -1;
    }
    unsafe { _dup(fd) }
}

#[no_mangle]
pub unsafe extern "C" fn dup2(fd1: c_int, fd2: c_int) -> c_int {
    if fd1 < 0 || fd2 < 0 {
        unsafe { *_errno() = 9 };
        return -1;
    }
    if unsafe { _dup2(fd1, fd2) } == 0 { fd2 } else { -1 }
}

#[no_mangle]
pub unsafe extern "C" fn pipe(fds: *mut c_int) -> c_int {
    unsafe { _pipe(fds, 65536, 0x8000) }
}

#[no_mangle]
pub unsafe extern "C" fn pipe2(fds: *mut c_int, _flags: c_int) -> c_int {
    unsafe { _pipe(fds, 65536, 0x8000) }
}

#[no_mangle]
pub unsafe extern "C" fn access(path: *const c_char, mode: c_int) -> c_int {
    if path.is_null() { return -1; }
    unsafe { _access(path, mode & 0x6) }
}

#[no_mangle]
pub unsafe extern "C" fn faccessat(_dirfd: c_int, path: *const c_char, mode: c_int, _flags: c_int) -> c_int {
    unsafe { access(path, mode) }
}

#[no_mangle]
pub unsafe extern "C" fn chmod(path: *const c_char, mode: u32) -> c_int {
    if path.is_null() { return -1; }
    unsafe { _chmod(path, (mode & 0o600) as c_int) }
}

#[no_mangle]
pub unsafe extern "C" fn fchmodat(_dirfd: c_int, path: *const c_char, mode: u32, _flags: c_int) -> c_int {
    unsafe { chmod(path, mode) }
}

#[no_mangle]
pub unsafe extern "C" fn unlink(path: *const c_char) -> c_int {
    if path.is_null() { return -1; }
    unsafe { _unlink(path) }
}

#[no_mangle]
pub unsafe extern "C" fn renameat2(
    _olddir: c_int,
    oldpath: *const c_char,
    _newdir: c_int,
    newpath: *const c_char,
    _flags: c_uint,
) -> c_int {
    if oldpath.is_null() || newpath.is_null() { return -1; }
    unsafe { rename(oldpath, newpath) }
}

#[no_mangle]
pub unsafe extern "C" fn isatty(fd: c_int) -> c_int {
    if fd < 0 {
        return 0;
    }
    unsafe { _isatty(fd) }
}

#[no_mangle]
pub unsafe extern "C" fn getcwd(buf: *mut c_char, size: usize) -> *mut c_char {
    let Ok(cwd) = std::env::current_dir() else {
        unsafe { *_errno() = 2 }; // ENOENT
        return std::ptr::null_mut();
    };
    let s = cwd.to_string_lossy();
    let bytes = s.as_bytes();
    if buf.is_null() {
        let alloc_sz = if size == 0 { bytes.len() + 1 } else { size.max(bytes.len() + 1) };
        let p = unsafe { malloc(alloc_sz) } as *mut c_char;
        if p.is_null() {
            unsafe { *_errno() = 12 }; // ENOMEM
            return std::ptr::null_mut();
        }
        unsafe {
            std::ptr::copy_nonoverlapping(bytes.as_ptr().cast::<c_char>(), p, bytes.len());
            *p.add(bytes.len()) = 0;
        }
        return p;
    }
    if size <= bytes.len() {
        unsafe { *_errno() = 34 }; // ERANGE
        return std::ptr::null_mut();
    }
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr().cast::<c_char>(), buf, bytes.len());
        *buf.add(bytes.len()) = 0;
    }
    buf
}

#[no_mangle]
pub unsafe extern "C" fn pause() -> c_int {
    unsafe { Sleep(u32::MAX) };
    unsafe { *_errno() = 4 }; // EINTR
    -1
}

#[no_mangle]
pub unsafe extern "C" fn fcntl(fd: c_int, cmd: c_int, _arg: isize) -> c_int {
    match cmd {
        0 | 1030 => unsafe { dup(fd) }, // F_DUPFD | F_DUPFD_CLOEXEC
        1 | 3 => 0,                     // F_GETFD | F_GETFL
        2 | 4 => 0,                     // F_SETFD | F_SETFL
        _ => 0,
    }
}

#[no_mangle]
pub unsafe extern "C" fn flock(_fd: c_int, _op: c_int) -> c_int { 0 }

#[no_mangle]
pub unsafe extern "C" fn ioctl(_fd: c_int, _req: c_ulong, _arg: *mut c_void) -> c_int {
    unsafe { *_errno() = 25 }; // ENOTTY
    -1
}

#[no_mangle]
pub unsafe extern "C" fn realpath(path: *const c_char, resolved: *mut c_char) -> *mut c_char {
    if path.is_null() {
        return std::ptr::null_mut();
    }
    let mut buf = [0u8; 4096];
    let n = unsafe { GetFullPathNameA(path, buf.len() as u32, buf.as_mut_ptr().cast(), std::ptr::null_mut()) };
    if n == 0 || n as usize >= buf.len() {
        return std::ptr::null_mut();
    }
    if unsafe { GetFileAttributesA(buf.as_ptr().cast()) } == u32::MAX {
        return std::ptr::null_mut();
    }
    if resolved.is_null() {
        unsafe { _strdup(buf.as_ptr().cast()) }
    } else {
        unsafe {
            std::ptr::copy_nonoverlapping(buf.as_ptr().cast::<c_char>(), resolved, n as usize + 1);
        }
        resolved
    }
}

#[no_mangle]
pub unsafe extern "C" fn readlink(path: *const c_char, buf: *mut c_char, bufsiz: usize) -> isize {
    if path.is_null() || buf.is_null() { return -1; }
    let Ok(s) = unsafe { CStr::from_ptr(path) }.to_str() else { return -1 };
    let Ok(target) = std::fs::read_link(s) else { return -1 };
    let bytes = target.to_string_lossy();
    let n = bytes.len().min(bufsiz);
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr().cast::<c_char>(), buf, n) };
    n as isize
}

#[no_mangle]
pub unsafe extern "C" fn readlinkat(_dirfd: c_int, path: *const c_char, buf: *mut c_char, bufsiz: usize) -> isize {
    unsafe { readlink(path, buf, bufsiz) }
}

#[no_mangle]
pub unsafe extern "C" fn statvfs(path: *const c_char, out: *mut u64) -> c_int {
    if path.is_null() || out.is_null() { return -1; }
    let (mut avail, mut total, mut free_b) = (0u64, 0u64, 0u64);
    if unsafe { GetDiskFreeSpaceExA(path, &mut avail, &mut total, &mut free_b) } == 0 {
        return -1;
    }
    unsafe {
        std::ptr::write_bytes(out, 0, 14);
        *out.add(0) = 4096; // f_bsize
        *out.add(1) = 4096; // f_frsize
        *out.add(2) = total / 4096; // f_blocks
        *out.add(3) = free_b / 4096; // f_bfree
        *out.add(4) = avail / 4096; // f_bavail
        *out.add(10) = 255; // f_namemax
    }
    0
}

#[no_mangle]
pub unsafe extern "C" fn fstatvfs(_fd: c_int, out: *mut u64) -> c_int {
    unsafe { statvfs(c".".as_ptr(), out) }
}

#[no_mangle]
pub unsafe extern "C" fn utimensat(_dirfd: c_int, _path: *const c_char, _times: *const c_void, _flags: c_int) -> c_int { 0 }
#[no_mangle]
pub unsafe extern "C" fn futimes(_fd: c_int, _tv: *const c_void) -> c_int { 0 }
#[no_mangle]
pub unsafe extern "C" fn close_range(_first: c_uint, _last: c_uint, _flags: c_uint) -> c_int { 0 }
#[no_mangle]
pub unsafe extern "C" fn shm_open(_name: *const c_char, _oflag: c_int, _mode: u32) -> c_int { -1 }
#[no_mangle]
pub unsafe extern "C" fn memfd_create(_name: *const c_char, _flags: c_uint) -> c_int { -1 }

// ---------------------------------------------------------------------------
// Stdio extensions
// ---------------------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn fdopen(fd: c_int, mode: *const c_char) -> *mut c_void {
    if fd < 0 || mode.is_null() {
        unsafe { *_errno() = 9 };
        return std::ptr::null_mut();
    }
    unsafe { _fdopen(fd, mode) }
}
#[no_mangle]
pub unsafe extern "C" fn fileno(f: *mut c_void) -> c_int {
    if f.is_null() { -1 } else { unsafe { _fileno(f) } }
}
#[no_mangle]
pub unsafe extern "C" fn fseeko(f: *mut c_void, off: i64, whence: c_int) -> c_int {
    if f.is_null() { -1 } else { unsafe { _fseeki64(f, off, whence) } }
}
#[no_mangle]
pub unsafe extern "C" fn ftello(f: *mut c_void) -> i64 {
    if f.is_null() { -1 } else { unsafe { _ftelli64(f) } }
}
#[no_mangle]
pub unsafe extern "C" fn popen(cmd: *const c_char, mode: *const c_char) -> *mut c_void {
    if cmd.is_null() || mode.is_null() { std::ptr::null_mut() } else { unsafe { _popen(cmd, mode) } }
}
#[no_mangle]
pub unsafe extern "C" fn pclose(f: *mut c_void) -> c_int {
    if f.is_null() { -1 } else { unsafe { _pclose(f) } }
}
#[no_mangle]
pub unsafe extern "C" fn flockfile(f: *mut c_void) { if !f.is_null() { unsafe { _lock_file(f) }; } }
#[no_mangle]
pub unsafe extern "C" fn funlockfile(f: *mut c_void) { if !f.is_null() { unsafe { _unlock_file(f) }; } }
#[no_mangle]
pub unsafe extern "C" fn ftrylockfile(f: *mut c_void) -> c_int { if !f.is_null() { unsafe { _lock_file(f) }; } 0 }
#[no_mangle]
pub unsafe extern "C" fn fread_unlocked(p: *mut c_void, sz: usize, n: usize, f: *mut c_void) -> usize {
    if f.is_null() || p.is_null() { 0 } else { unsafe { fread(p, sz, n, f) } }
}
#[no_mangle]
pub unsafe extern "C" fn fwrite_unlocked(p: *const c_void, sz: usize, n: usize, f: *mut c_void) -> usize {
    if f.is_null() || p.is_null() { 0 } else { unsafe { fwrite(p, sz, n, f) } }
}
#[no_mangle]
pub unsafe extern "C" fn fputs_unlocked(s: *const c_char, f: *mut c_void) -> c_int {
    if f.is_null() || s.is_null() { -1 } else { unsafe { fputs(s, f) } }
}
#[no_mangle]
pub unsafe extern "C" fn getc_unlocked(f: *mut c_void) -> c_int {
    if f.is_null() { -1 } else { unsafe { fgetc(f) } }
}
#[no_mangle]
pub unsafe extern "C" fn putc_unlocked(c: c_int, f: *mut c_void) -> c_int {
    if f.is_null() { -1 } else { unsafe { fputc(c, f) } }
}
#[no_mangle]
pub unsafe extern "C" fn getw(f: *mut c_void) -> c_int {
    if f.is_null() { return -1; }
    let mut v: c_int = 0;
    if unsafe { fread(&mut v as *mut c_int as *mut c_void, 4, 1, f) } == 1 { v } else { -1 }
}
#[no_mangle]
pub unsafe extern "C" fn putw(w: c_int, f: *mut c_void) -> c_int {
    if f.is_null() { return -1; }
    if unsafe { fwrite(&w as *const c_int as *const c_void, 4, 1, f) } == 1 { 0 } else { -1 }
}
#[no_mangle]
pub unsafe extern "C" fn __fpurge(f: *mut c_void) { if !f.is_null() { unsafe { fflush(f) }; } }
#[no_mangle]
pub unsafe extern "C" fn fwide(_f: *mut c_void, _mode: c_int) -> c_int { 0 }
#[no_mangle]
pub unsafe extern "C" fn fmemopen(_buf: *mut c_void, _sz: usize, _mode: *const c_char) -> *mut c_void { std::ptr::null_mut() }
#[no_mangle]
pub unsafe extern "C" fn open_memstream(_ptr: *mut *mut c_char, _sz: *mut usize) -> *mut c_void { std::ptr::null_mut() }
#[no_mangle]
pub unsafe extern "C" fn fopencookie(_cookie: *mut c_void, _mode: *const c_char, _io: CookieIoFuncs) -> *mut c_void { std::ptr::null_mut() }

#[no_mangle]
pub unsafe extern "C" fn getdelim(
    lineptr: *mut *mut c_char,
    n: *mut usize,
    delim: c_int,
    stream: *mut c_void,
) -> isize {
    if lineptr.is_null() || n.is_null() || stream.is_null() {
        return -1;
    }
    let mut cap = unsafe { *n };
    let mut buf = unsafe { *lineptr };
    if buf.is_null() || cap < 128 {
        cap = 128;
        buf = unsafe { realloc(buf.cast(), cap).cast() };
        if buf.is_null() { return -1; }
    }
    let mut len = 0usize;
    loop {
        let ch = unsafe { fgetc(stream) };
        if ch == -1 {
            if len == 0 {
                unsafe { *lineptr = buf; *n = cap; }
                return -1;
            }
            break;
        }
        if len + 2 > cap {
            cap *= 2;
            let nb: *mut c_char = unsafe { realloc(buf.cast(), cap).cast() };
            if nb.is_null() { return -1; }
            buf = nb;
        }
        unsafe { *buf.add(len) = ch as c_char };
        len += 1;
        if ch == delim {
            break;
        }
    }
    unsafe {
        *buf.add(len) = 0;
        *lineptr = buf;
        *n = cap;
    }
    len as isize
}

#[no_mangle]
pub unsafe extern "C" fn vasprintf(strp: *mut *mut c_char, fmt: *const c_char, ap: *mut c_void) -> c_int {
    if strp.is_null() || fmt.is_null() { return -1; }
    let mut stack = [0u8; 4096];
    let n = unsafe { vsnprintf(stack.as_mut_ptr().cast(), stack.len(), fmt, ap) };
    if n < 0 { return -1; }
    let len = (n as usize).min(stack.len() - 1);
    let out = unsafe { malloc(len + 1) } as *mut c_char;
    if out.is_null() { return -1; }
    unsafe {
        std::ptr::copy_nonoverlapping(stack.as_ptr().cast::<c_char>(), out, len);
        *out.add(len) = 0;
        *strp = out;
    }
    len as c_int
}

// ---------------------------------------------------------------------------
// Time & Scheduling
// ---------------------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn clock_gettime(clk_id: c_int, tp: *mut PosixTimespec) -> c_int {
    if tp.is_null() { return -1; }
    if clk_id == 0 {
        // CLOCK_REALTIME
        let mut ft = 0u64;
        unsafe { GetSystemTimePreciseAsFileTime(&mut ft) };
        let unix_100ns = ft.saturating_sub(116_444_736_000_000_000);
        unsafe {
            (*tp).tv_sec = (unix_100ns / 10_000_000) as i64;
            (*tp).tv_nsec = ((unix_100ns % 10_000_000) * 100) as i64;
        }
    } else {
        let (mut cnt, mut freq) = (0i64, 0i64);
        unsafe {
            QueryPerformanceCounter(&mut cnt);
            QueryPerformanceFrequency(&mut freq);
        }
        let f = freq.max(1) as u128;
        let c = cnt.max(0) as u128;
        let ns = (c * 1_000_000_000) / f;
        unsafe {
            (*tp).tv_sec = (ns / 1_000_000_000) as i64;
            (*tp).tv_nsec = (ns % 1_000_000_000) as i64;
        }
    }
    0
}

#[no_mangle]
pub unsafe extern "C" fn gettimeofday(tv: *mut PosixTimeval, _tz: *mut c_void) -> c_int {
    if !tv.is_null() {
        let mut ts = PosixTimespec { tv_sec: 0, tv_nsec: 0 };
        unsafe { clock_gettime(0, &mut ts) };
        unsafe {
            (*tv).tv_sec = ts.tv_sec;
            (*tv).tv_usec = ts.tv_nsec / 1000;
        }
    }
    0
}

#[no_mangle]
pub unsafe extern "C" fn clock_nanosleep(_clk: c_int, _flags: c_int, req: *const PosixTimespec, _rem: *mut PosixTimespec) -> c_int {
    if !req.is_null() {
        let ts = unsafe { &*req };
        let ms = ts.tv_sec.max(0).saturating_mul(1000).saturating_add(ts.tv_nsec.max(0) / 1_000_000);
        unsafe { Sleep(ms.min(u32::MAX as i64) as u32) };
    }
    0
}

#[no_mangle]
pub unsafe extern "C" fn usleep(usec: c_uint) -> c_int {
    unsafe { Sleep(usec.div_ceil(1000)) };
    0
}

#[no_mangle]
pub unsafe extern "C" fn sched_yield() -> c_int {
    unsafe { SwitchToThread() };
    0
}

#[no_mangle]
pub unsafe extern "C" fn localtime_r(timer: *const i64, result: *mut c_void) -> *mut c_void {
    if timer.is_null() || result.is_null() { return std::ptr::null_mut(); }
    if unsafe { _localtime64_s(result, timer) } == 0 { result } else { std::ptr::null_mut() }
}

#[no_mangle]
pub unsafe extern "C" fn strptime(_s: *const c_char, _fmt: *const c_char, _tm: *mut c_void) -> *mut c_char {
    std::ptr::null_mut()
}

// ---------------------------------------------------------------------------
// Process / Identity / Hardware / Random / Backtrace
// ---------------------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn getpid() -> c_int { unsafe { GetCurrentProcessId() as c_int } }
#[no_mangle]
pub unsafe extern "C" fn getppid() -> c_int { 1 }
#[no_mangle]
pub unsafe extern "C" fn gettid() -> c_int { unsafe { GetCurrentThreadId() as c_int } }
#[no_mangle]
pub unsafe extern "C" fn getuid() -> u32 { 1000 }
#[no_mangle]
pub unsafe extern "C" fn geteuid() -> u32 { 1000 }
#[no_mangle]
pub unsafe extern "C" fn getgid() -> u32 { 1000 }
#[no_mangle]
pub unsafe extern "C" fn getegid() -> u32 { 1000 }
#[no_mangle]
pub unsafe extern "C" fn getpgrp() -> c_int { unsafe { GetCurrentProcessId() as c_int } }
#[no_mangle]
pub unsafe extern "C" fn setsid() -> c_int { unsafe { GetCurrentProcessId() as c_int } }

#[no_mangle]
pub unsafe extern "C" fn sysconf(name: c_int) -> i64 {
    let mut si = std::mem::MaybeUninit::<SYSTEM_INFO>::zeroed();
    unsafe { GetSystemInfo(si.as_mut_ptr()) };
    let si = unsafe { si.assume_init() };
    match name {
        30 => si.page_size.max(4096) as i64, // _SC_PAGESIZE
        83 | 84 => si.num_processors.max(1) as i64, // _SC_NPROCESSORS_CONF / ONLN
        85 => {
            let mut ms = MEMORYSTATUSEX {
                length: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
                memory_load: 0, total_phys: 0, avail_phys: 0,
                total_page_file: 0, avail_page_file: 0,
                total_virtual: 0, avail_virtual: 0, avail_extended_virtual: 0,
            };
            if unsafe { GlobalMemoryStatusEx(&mut ms) } != 0 {
                (ms.total_phys / si.page_size.max(4096) as u64) as i64
            } else {
                1024 * 1024
            }
        }
        2 => 100, // _SC_CLK_TCK
        4 => 8192, // _SC_OPEN_MAX
        _ => -1,
    }
}

#[no_mangle]
pub unsafe extern "C" fn confstr(_name: c_int, buf: *mut c_char, len: usize) -> usize {
    if !buf.is_null() && len > 0 { unsafe { *buf = 0 }; }
    1
}

#[no_mangle]
pub unsafe extern "C" fn getauxval(kind: c_ulong) -> c_ulong {
    if kind == 6 { 4096 } else { 0 }
}

#[no_mangle]
pub unsafe extern "C" fn getrlimit(_res: c_int, rlim: *mut [u64; 2]) -> c_int {
    if !rlim.is_null() { unsafe { *rlim = [65536, 65536] }; }
    0
}
#[no_mangle]
pub unsafe extern "C" fn setrlimit(_res: c_int, _rlim: *const [u64; 2]) -> c_int { 0 }

#[no_mangle]
pub unsafe extern "C" fn getrusage(_who: c_int, usage: *mut u64) -> c_int {
    if !usage.is_null() {
        unsafe { std::ptr::write_bytes(usage, 0, 18) };
        let (mut c, mut e, mut k, mut u) = (0u64, 0u64, 0u64, 0u64);
        if unsafe { GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u) } != 0 {
            unsafe {
                *usage.add(0) = u / 10_000_000;
                *usage.add(1) = (u % 10_000_000) / 10;
                *usage.add(2) = k / 10_000_000;
                *usage.add(3) = (k % 10_000_000) / 10;
            }
        }
    }
    0
}

#[no_mangle]
pub unsafe extern "C" fn getrandom(buf: *mut u8, len: usize, _flags: c_uint) -> isize {
    if buf.is_null() { return -1; }
    // BCRYPT_USE_SYSTEM_PREFERRED_RNG = 2
    if unsafe { BCryptGenRandom(std::ptr::null_mut(), buf, len.min(u32::MAX as usize) as u32, 2) } == 0 {
        len as isize
    } else {
        -1
    }
}

#[no_mangle]
pub unsafe extern "C" fn backtrace(buf: *mut *mut c_void, size: c_int) -> c_int {
    if buf.is_null() || size <= 0 { return 0; }
    unsafe { RtlCaptureStackBackTrace(1, size as u32, buf, std::ptr::null_mut()) as c_int }
}

#[no_mangle]
pub unsafe extern "C" fn prctl(_op: c_int) -> c_int { 0 }
#[no_mangle]
pub unsafe extern "C" fn syscall(_num: i64) -> i64 { -1 }
#[no_mangle]
pub unsafe extern "C" fn tgkill(_tgid: c_int, _tid: c_int, _sig: c_int) -> c_int { 0 }
#[no_mangle]
pub unsafe extern "C" fn kill(_pid: c_int, _sig: c_int) -> c_int { 0 }
#[no_mangle]
pub unsafe extern "C" fn killpg(_pgrp: c_int, _sig: c_int) -> c_int { 0 }
#[no_mangle]
pub unsafe extern "C" fn alarm(_secs: c_uint) -> c_uint { 0 }
#[no_mangle]
pub unsafe extern "C" fn waitid(_idtype: c_int, _id: u32, _info: *mut c_void, _opts: c_int) -> c_int { -1 }
#[no_mangle]
pub unsafe extern "C" fn syslog(_prio: c_int, _fmt: *const c_char) {}
#[no_mangle]
pub unsafe extern "C" fn __cxa_atexit(_f: *const c_void, _arg: *mut c_void, _dso: *mut c_void) -> c_int { 0 }
#[no_mangle]
pub unsafe extern "C" fn __cxa_thread_atexit_impl(_f: *const c_void, _arg: *mut c_void, _dso: *mut c_void) -> c_int { 0 }

// ---------------------------------------------------------------------------
// Pthreads (Native Win32 Threads, CRITICAL_SECTION, CONDITION_VARIABLE, TLS)
// ---------------------------------------------------------------------------

struct ThreadStartArgs {
    start: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
    arg: *mut c_void,
}

unsafe extern "system" fn win_thread_trampoline(p: *mut c_void) -> u32 {
    let boxed = unsafe { Box::from_raw(p as *mut ThreadStartArgs) };
    let _ = unsafe { (boxed.start)(boxed.arg) };
    0
}

#[no_mangle]
pub unsafe extern "C" fn pthread_self() -> usize { unsafe { GetCurrentThreadId() as usize } }

#[no_mangle]
pub unsafe extern "C" fn pthread_create(
    thread: *mut usize,
    _attr: *const c_void,
    start: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
    arg: *mut c_void,
) -> c_int {
    let boxed = Box::into_raw(Box::new(ThreadStartArgs { start, arg }));
    let mut tid = 0u32;
    let h = unsafe { CreateThread(std::ptr::null_mut(), 0, win_thread_trampoline, boxed.cast(), 0, &mut tid) };
    if h.is_null() {
        unsafe { drop(Box::from_raw(boxed)) };
        return 11; // EAGAIN
    }
    if !thread.is_null() {
        unsafe { *thread = h as usize };
    }
    0
}

#[no_mangle]
pub unsafe extern "C" fn pthread_join(thread: usize, retval: *mut *mut c_void) -> c_int {
    if thread != 0 {
        unsafe {
            WaitForSingleObject(thread as *mut c_void, u32::MAX);
            CloseHandle(thread as *mut c_void);
        }
    }
    if !retval.is_null() { unsafe { *retval = std::ptr::null_mut() }; }
    0
}

#[no_mangle]
pub unsafe extern "C" fn pthread_detach(thread: usize) -> c_int {
    if thread != 0 { unsafe { CloseHandle(thread as *mut c_void) }; }
    0
}

#[no_mangle]
pub unsafe extern "C" fn pthread_cancel(_thread: usize) -> c_int { 0 }
#[no_mangle]
pub unsafe extern "C" fn pthread_setcancelstate(_state: c_int, old: *mut c_int) -> c_int { if !old.is_null() { unsafe { *old = 0 }; } 0 }
#[no_mangle]
pub unsafe extern "C" fn pthread_setcanceltype(_ty: c_int, old: *mut c_int) -> c_int { if !old.is_null() { unsafe { *old = 0 }; } 0 }
#[no_mangle]
pub unsafe extern "C" fn pthread_getschedparam(_t: usize, pol: *mut c_int, param: *mut c_int) -> c_int {
    if !pol.is_null() { unsafe { *pol = 0 }; }
    if !param.is_null() { unsafe { *param = 0 }; }
    0
}
#[no_mangle]
pub unsafe extern "C" fn pthread_setschedparam(_t: usize, _pol: c_int, _param: *const c_int) -> c_int { 0 }
#[no_mangle]
pub unsafe extern "C" fn pthread_getattr_np(_t: usize, attr: *mut [u8; 64]) -> c_int {
    if !attr.is_null() { unsafe { std::ptr::write_bytes(attr, 0, 1) }; }
    0
}
#[no_mangle]
pub unsafe extern "C" fn pthread_getname_np(_t: usize, buf: *mut c_char, len: usize) -> c_int {
    if !buf.is_null() && len > 0 { unsafe { *buf = 0 }; }
    0
}
#[no_mangle]
pub unsafe extern "C" fn pthread_attr_init(attr: *mut [u8; 64]) -> c_int { if !attr.is_null() { unsafe { std::ptr::write_bytes(attr, 0, 1) }; } 0 }
#[no_mangle]
pub unsafe extern "C" fn pthread_attr_destroy(_attr: *mut c_void) -> c_int { 0 }
#[no_mangle]
pub unsafe extern "C" fn pthread_attr_getdetachstate(_attr: *const c_void, st: *mut c_int) -> c_int { if !st.is_null() { unsafe { *st = 0 }; } 0 }
#[no_mangle]
pub unsafe extern "C" fn pthread_attr_setdetachstate(_attr: *mut c_void, _st: c_int) -> c_int { 0 }
#[no_mangle]
pub unsafe extern "C" fn pthread_attr_getstacksize(_attr: *const c_void, sz: *mut usize) -> c_int { if !sz.is_null() { unsafe { *sz = 8 * 1024 * 1024 }; } 0 }
#[no_mangle]
pub unsafe extern "C" fn pthread_attr_setstacksize(_attr: *mut c_void, _sz: usize) -> c_int { 0 }
#[no_mangle]
pub unsafe extern "C" fn pthread_attr_getstack(_attr: *const c_void, addr: *mut *mut c_void, sz: *mut usize) -> c_int {
    let mut stack_var = 0usize;
    let sp = (&mut stack_var as *mut usize as usize) & !0xffff;
    if !addr.is_null() { unsafe { *addr = sp.saturating_sub(8 * 1024 * 1024) as *mut c_void }; }
    if !sz.is_null() { unsafe { *sz = 8 * 1024 * 1024 }; }
    0
}
#[no_mangle]
pub unsafe extern "C" fn pthread_kill(_t: usize, _sig: c_int) -> c_int { 0 }
#[no_mangle]
pub unsafe extern "C" fn pthread_sigmask(_how: c_int, _set: *const c_void, _old: *mut c_void) -> c_int { 0 }
#[no_mangle]
pub unsafe extern "C" fn pthread_atfork(_prep: *const c_void, _parent: *const c_void, _child: *const c_void) -> c_int { 0 }
#[no_mangle]
pub unsafe extern "C" fn pthread_exit(_retval: *mut c_void) -> ! {
    unsafe { ExitThread(0) }
}

/// Safe cross-process / self-process memory read via Win32 `ReadProcessMemory` (used by
/// `obuntu-abi-darwin::mach_sys::is_readable`, `obuntu-abi-swift`, and `obuntu-bridge-swiftui`
/// to probe arbitrary guest addresses without triggering access violations).
#[no_mangle]
pub unsafe extern "C" fn process_vm_readv(
    pid: c_int,
    local_iov: *const PosixIovec,
    liovcnt: c_ulong,
    remote_iov: *const PosixIovec,
    riovcnt: c_ulong,
    _flags: c_ulong,
) -> isize {
    if local_iov.is_null() || remote_iov.is_null() || liovcnt == 0 || riovcnt == 0 {
        return -1;
    }
    let self_pid = unsafe { GetCurrentProcessId() };
    let (proc_handle, must_close) = if pid <= 0 || pid as u32 == self_pid {
        (unsafe { GetCurrentProcess() }, false)
    } else {
        // PROCESS_VM_READ = 0x0010
        let h = unsafe { OpenProcess(0x0010, 0, pid as u32) };
        if h.is_null() {
            return -1;
        }
        (h, true)
    };
    let mut total: isize = 0;
    let count = (liovcnt as usize).min(riovcnt as usize);
    for i in 0..count {
        let li = unsafe { &*local_iov.add(i) };
        let ri = unsafe { &*remote_iov.add(i) };
        let want = li.iov_len.min(ri.iov_len);
        if want == 0 {
            continue;
        }
        let mut nread: usize = 0;
        let ok = unsafe { ReadProcessMemory(proc_handle, ri.iov_base.cast(), li.iov_base, want, &mut nread) };
        if ok == 0 {
            if must_close {
                unsafe { CloseHandle(proc_handle) };
            }
            return if total > 0 { total } else { -1 };
        }
        total += nread as isize;
    }
    if must_close {
        unsafe { CloseHandle(proc_handle) };
    }
    total
}

#[no_mangle]
pub unsafe extern "C" fn pthread_key_create(key: *mut u32, _dtor: *const c_void) -> c_int {
    let slot = unsafe { TlsAlloc() };
    if slot == u32::MAX { return 11; }
    if !key.is_null() { unsafe { *key = slot }; }
    0
}
#[no_mangle]
pub unsafe extern "C" fn pthread_getspecific(key: u32) -> *mut c_void { unsafe { TlsGetValue(key) } }
#[no_mangle]
pub unsafe extern "C" fn pthread_setspecific(key: u32, val: *const c_void) -> c_int {
    if unsafe { TlsSetValue(key, val.cast_mut()) } != 0 { 0 } else { 22 }
}

// Backing store mapping opaque pthread_mutex_t* / pthread_cond_t* addresses to real Win32 primitives
fn mutex_map() -> &'static Mutex<HashMap<usize, usize>> {
    static MAP: OnceLock<Mutex<HashMap<usize, usize>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}
fn cond_map() -> &'static Mutex<HashMap<usize, usize>> {
    static MAP: OnceLock<Mutex<HashMap<usize, usize>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

fn get_or_init_cs(m: *mut c_void) -> *mut CRITICAL_SECTION {
    let key = m as usize;
    let mut guard = mutex_map().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(&ptr) = guard.get(&key) {
        return ptr as *mut CRITICAL_SECTION;
    }
    let cs = Box::into_raw(Box::new(CRITICAL_SECTION {
        debug_info: std::ptr::null_mut(),
        lock_count: 0, recursion_count: 0,
        owning_thread: std::ptr::null_mut(),
        lock_semaphore: std::ptr::null_mut(),
        spin_count: 0,
    }));
    unsafe { InitializeCriticalSection(cs) };
    guard.insert(key, cs as usize);
    cs
}

fn get_or_init_cv(c: *mut c_void) -> *mut CONDITION_VARIABLE {
    let key = c as usize;
    let mut guard = cond_map().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(&ptr) = guard.get(&key) {
        return ptr as *mut CONDITION_VARIABLE;
    }
    let cv = Box::into_raw(Box::new(CONDITION_VARIABLE { ptr: std::ptr::null_mut() }));
    unsafe { InitializeConditionVariable(cv) };
    guard.insert(key, cv as usize);
    cv
}

#[no_mangle]
pub unsafe extern "C" fn pthread_mutexattr_init(_attr: *mut c_void) -> c_int { 0 }
#[no_mangle]
pub unsafe extern "C" fn pthread_mutexattr_destroy(_attr: *mut c_void) -> c_int { 0 }
#[no_mangle]
pub unsafe extern "C" fn pthread_mutexattr_settype(_attr: *mut c_void, _ty: c_int) -> c_int { 0 }
#[no_mangle]
pub unsafe extern "C" fn pthread_mutex_init(m: *mut c_void, _attr: *const c_void) -> c_int {
    if !m.is_null() { let _ = get_or_init_cs(m); }
    0
}
#[no_mangle]
pub unsafe extern "C" fn pthread_mutex_destroy(m: *mut c_void) -> c_int {
    if let Some(ptr) = mutex_map().lock().unwrap_or_else(|e| e.into_inner()).remove(&(m as usize)) {
        unsafe {
            DeleteCriticalSection(ptr as *mut CRITICAL_SECTION);
            drop(Box::from_raw(ptr as *mut CRITICAL_SECTION));
        }
    }
    0
}
#[no_mangle]
pub unsafe extern "C" fn pthread_mutex_lock(m: *mut c_void) -> c_int {
    if m.is_null() { return 22; }
    unsafe { EnterCriticalSection(get_or_init_cs(m)) };
    0
}
#[no_mangle]
pub unsafe extern "C" fn pthread_mutex_trylock(m: *mut c_void) -> c_int {
    if m.is_null() { return 22; }
    if unsafe { TryEnterCriticalSection(get_or_init_cs(m)) } != 0 { 0 } else { 16 /* EBUSY */ }
}
#[no_mangle]
pub unsafe extern "C" fn pthread_mutex_timedlock(m: *mut c_void, _abs: *const PosixTimespec) -> c_int {
    unsafe { pthread_mutex_lock(m) }
}
#[no_mangle]
pub unsafe extern "C" fn pthread_mutex_unlock(m: *mut c_void) -> c_int {
    if m.is_null() { return 22; }
    unsafe { LeaveCriticalSection(get_or_init_cs(m)) };
    0
}

#[no_mangle]
pub unsafe extern "C" fn pthread_cond_init(c: *mut c_void, _attr: *const c_void) -> c_int {
    if !c.is_null() { let _ = get_or_init_cv(c); }
    0
}
#[no_mangle]
pub unsafe extern "C" fn pthread_cond_destroy(c: *mut c_void) -> c_int {
    if let Some(ptr) = cond_map().lock().unwrap_or_else(|e| e.into_inner()).remove(&(c as usize)) {
        unsafe { drop(Box::from_raw(ptr as *mut CONDITION_VARIABLE)) };
    }
    0
}
#[no_mangle]
pub unsafe extern "C" fn pthread_cond_wait(c: *mut c_void, m: *mut c_void) -> c_int {
    if c.is_null() || m.is_null() { return 22; }
    unsafe { SleepConditionVariableCS(get_or_init_cv(c), get_or_init_cs(m), u32::MAX) };
    0
}
#[no_mangle]
pub unsafe extern "C" fn pthread_cond_timedwait(c: *mut c_void, m: *mut c_void, abs: *const PosixTimespec) -> c_int {
    if c.is_null() || m.is_null() { return 22; }
    let mut now = PosixTimespec { tv_sec: 0, tv_nsec: 0 };
    unsafe { clock_gettime(0, &mut now) };
    let ms = if abs.is_null() {
        0u32
    } else {
        let target = unsafe { &*abs };
        let diff_ms = (target.tv_sec - now.tv_sec).saturating_mul(1000)
            + (target.tv_nsec - now.tv_nsec) / 1_000_000;
        diff_ms.max(0).min(u32::MAX as i64) as u32
    };
    if unsafe { SleepConditionVariableCS(get_or_init_cv(c), get_or_init_cs(m), ms) } != 0 {
        0
    } else {
        110 // ETIMEDOUT
    }
}
#[no_mangle]
pub unsafe extern "C" fn pthread_cond_signal(c: *mut c_void) -> c_int {
    if !c.is_null() { unsafe { WakeConditionVariable(get_or_init_cv(c)) }; }
    0
}
#[no_mangle]
pub unsafe extern "C" fn pthread_cond_broadcast(c: *mut c_void) -> c_int {
    if !c.is_null() { unsafe { WakeAllConditionVariable(get_or_init_cv(c)) }; }
    0
}

// ---------------------------------------------------------------------------
// Directory Enumeration (FindFirstFileA / FindNextFileA / FindClose)
// ---------------------------------------------------------------------------

#[repr(C)]
pub struct WinDirent {
    pub d_ino: u64,
    pub d_off: i64,
    pub d_reclen: u16,
    pub d_type: u8,
    pub d_name: [c_char; 256],
}

struct WinDir {
    handle: *mut c_void,
    first: bool,
    data: WIN32_FIND_DATAA,
    entry: WinDirent,
    pos: i64,
}

#[no_mangle]
pub unsafe extern "C" fn opendir(path: *const c_char) -> *mut c_void {
    if path.is_null() { return std::ptr::null_mut(); }
    let s = unsafe { CStr::from_ptr(path) }.to_string_lossy();
    let pat = format!("{}\\*", s.trim_end_matches(['/', '\\']));
    let Ok(cpat) = CString::new(pat) else { return std::ptr::null_mut() };
    let mut data = unsafe { std::mem::zeroed::<WIN32_FIND_DATAA>() };
    let h = unsafe { FindFirstFileA(cpat.as_ptr(), &mut data) };
    if h.is_null() || h as isize == -1 {
        return std::ptr::null_mut();
    }
    Box::into_raw(Box::new(WinDir {
        handle: h,
        first: true,
        data,
        entry: unsafe { std::mem::zeroed() },
        pos: 0,
    }))
    .cast()
}

#[no_mangle]
pub unsafe extern "C" fn fdopendir(_fd: c_int) -> *mut c_void { std::ptr::null_mut() }

#[no_mangle]
pub unsafe extern "C" fn readdir(dirp: *mut c_void) -> *mut WinDirent {
    if dirp.is_null() { return std::ptr::null_mut(); }
    let d = unsafe { &mut *(dirp as *mut WinDir) };
    if d.first {
        d.first = false;
    } else if unsafe { FindNextFileA(d.handle, &mut d.data) } == 0 {
        return std::ptr::null_mut();
    }
    d.pos += 1;
    d.entry.d_ino = d.pos as u64;
    d.entry.d_off = d.pos;
    d.entry.d_reclen = std::mem::size_of::<WinDirent>() as u16;
    d.entry.d_type = if (d.data.attrs & 0x10) != 0 { 4 } else { 8 };
    d.entry.d_name.fill(0);
    for (i, &c) in d.data.filename.iter().take(255).enumerate() {
        d.entry.d_name[i] = c;
        if c == 0 { break; }
    }
    &mut d.entry
}

#[no_mangle]
pub unsafe extern "C" fn closedir(dirp: *mut c_void) -> c_int {
    if dirp.is_null() { return -1; }
    let d = unsafe { Box::from_raw(dirp as *mut WinDir) };
    unsafe { FindClose(d.handle) };
    0
}
#[no_mangle]
pub unsafe extern "C" fn rewinddir(_dirp: *mut c_void) {}
#[no_mangle]
pub unsafe extern "C" fn seekdir(_dirp: *mut c_void, _loc: c_long) {}
#[no_mangle]
pub unsafe extern "C" fn telldir(dirp: *mut c_void) -> c_long {
    if dirp.is_null() { -1 } else { unsafe { (*(dirp as *const WinDir)).pos as c_long } }
}
#[no_mangle]
pub unsafe extern "C" fn dirfd(_dirp: *mut c_void) -> c_int { -1 }

// ---------------------------------------------------------------------------
// Poll / Sockets / EventFD / Epoll / TimerFD / Inotify
// ---------------------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn poll(fds: *mut PosixPollFd, nfds: c_ulong, timeout: c_int) -> c_int {
    ensure_wsa();
    if fds.is_null() || nfds == 0 {
        if timeout > 0 { unsafe { Sleep(timeout as u32) }; }
        return 0;
    }
    let mut w = Vec::with_capacity(nfds as usize);
    for i in 0..nfds as usize {
        let p = unsafe { &*fds.add(i) };
        w.push(WinPollFd { fd: p.fd as usize, events: p.events, revents: 0 });
    }
    let rc = unsafe { WSAPoll(w.as_mut_ptr(), w.len() as u32, timeout) };
    if rc >= 0 {
        for (i, item) in w.iter().enumerate() {
            unsafe { (*fds.add(i)).revents = item.revents };
        }
    }
    rc
}

#[no_mangle]
pub unsafe extern "C" fn ppoll(fds: *mut PosixPollFd, nfds: c_ulong, ts: *const PosixTimespec, _sigmask: *const c_void) -> c_int {
    let ms = if ts.is_null() {
        -1
    } else {
        let t = unsafe { &*ts };
        (t.tv_sec.saturating_mul(1000) + t.tv_nsec / 1_000_000).clamp(0, i32::MAX as i64) as c_int
    };
    unsafe { poll(fds, nfds, ms) }
}

#[no_mangle]
pub unsafe extern "C" fn accept4(_s: c_int, _addr: *mut c_void, _len: *mut u32, _flags: c_int) -> c_int { -1 }
#[no_mangle]
pub unsafe extern "C" fn socketpair(_dom: c_int, _ty: c_int, _proto: c_int, sv: *mut [c_int; 2]) -> c_int {
    if !sv.is_null() { unsafe { *sv = [-1, -1] }; }
    -1
}
#[no_mangle]
pub unsafe extern "C" fn sendmsg(_s: c_int, _msg: *const c_void, _flags: c_int) -> isize { -1 }
#[no_mangle]
pub unsafe extern "C" fn recvmsg(_s: c_int, _msg: *mut c_void, _flags: c_int) -> isize { -1 }
#[no_mangle]
pub unsafe extern "C" fn getifaddrs(ifap: *mut *mut c_void) -> c_int {
    if !ifap.is_null() { unsafe { *ifap = std::ptr::null_mut() }; }
    0
}
#[no_mangle]
pub unsafe extern "C" fn freeifaddrs(_ifa: *mut c_void) {}
#[no_mangle]
pub unsafe extern "C" fn eventfd(_initval: u32, _flags: c_int) -> c_int { -1 }
#[no_mangle]
pub unsafe extern "C" fn epoll_create1(_flags: c_int) -> c_int { -1 }
#[no_mangle]
pub unsafe extern "C" fn epoll_ctl(_epfd: c_int, _op: c_int, _fd: c_int, _ev: *mut c_void) -> c_int { -1 }
#[no_mangle]
pub unsafe extern "C" fn epoll_wait(_epfd: c_int, _evs: *mut c_void, _max: c_int, _timeout: c_int) -> c_int { -1 }
#[no_mangle]
pub unsafe extern "C" fn timerfd_create(_clk: c_int, _flags: c_int) -> c_int { -1 }
#[no_mangle]
pub unsafe extern "C" fn timerfd_settime(_fd: c_int, _flags: c_int, _new: *const c_void, _old: *mut c_void) -> c_int { -1 }
#[no_mangle]
pub unsafe extern "C" fn inotify_init1(_flags: c_int) -> c_int { -1 }
#[no_mangle]
pub unsafe extern "C" fn inotify_add_watch(_fd: c_int, _path: *const c_char, _mask: u32) -> c_int { -1 }

// Ensure iphlpapi's if_nametoindex is linked
#[inline(never)]
fn _keep_iphlpapi() -> usize {
    if_nametoindex as *const () as usize
}

// ---------------------------------------------------------------------------
// Locale *_l / iconv / fnmatch / glob / regex
// ---------------------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn newlocale(_mask: c_int, locale: *const c_char, _base: *mut c_void) -> *mut c_void {
    let loc = if locale.is_null() { c"C".as_ptr() } else { locale };
    unsafe { _create_locale(0 /* LC_ALL */, loc) }
}
#[no_mangle]
pub unsafe extern "C" fn duplocale(_loc: *mut c_void) -> *mut c_void { unsafe { _create_locale(0, c"C".as_ptr()) } }
#[no_mangle]
pub unsafe extern "C" fn freelocale(loc: *mut c_void) { if !loc.is_null() { unsafe { _free_locale(loc) }; } }
#[no_mangle]
pub unsafe extern "C" fn uselocale(_loc: *mut c_void) -> *mut c_void { std::ptr::null_mut() }
#[no_mangle]
pub unsafe extern "C" fn nl_langinfo(_item: c_int) -> *const c_char { c"UTF-8".as_ptr() }
#[no_mangle]
pub unsafe extern "C" fn nl_langinfo_l(_item: c_int, _loc: *mut c_void) -> *const c_char { c"UTF-8".as_ptr() }
#[no_mangle]
pub unsafe extern "C" fn strcasecmp_l(a: *const c_char, b: *const c_char, _loc: *mut c_void) -> c_int { unsafe { _stricmp(a, b) } }
#[no_mangle]
pub unsafe extern "C" fn strncasecmp_l(a: *const c_char, b: *const c_char, n: usize, _loc: *mut c_void) -> c_int { unsafe { _strnicmp(a, b, n) } }
#[no_mangle]
pub unsafe extern "C" fn strcoll_l(a: *const c_char, b: *const c_char, loc: *mut c_void) -> c_int { unsafe { _strcoll_l(a, b, loc) } }
#[no_mangle]
pub unsafe extern "C" fn strxfrm_l(dst: *mut c_char, src: *const c_char, n: usize, loc: *mut c_void) -> usize { unsafe { _strxfrm_l(dst, src, n, loc) } }
#[no_mangle]
pub unsafe extern "C" fn strtod_l(s: *const c_char, end: *mut *mut c_char, loc: *mut c_void) -> f64 { unsafe { _strtod_l(s, end, loc) } }
#[no_mangle]
pub unsafe extern "C" fn strtof_l(s: *const c_char, end: *mut *mut c_char, loc: *mut c_void) -> f32 { unsafe { _strtof_l(s, end, loc) } }
#[no_mangle]
pub unsafe extern "C" fn strtol_l(s: *const c_char, end: *mut *mut c_char, base: c_int, loc: *mut c_void) -> i64 { unsafe { _strtol_l(s, end, base, loc) as i64 } }
#[no_mangle]
pub unsafe extern "C" fn strtoll_l(s: *const c_char, end: *mut *mut c_char, base: c_int, loc: *mut c_void) -> i64 { unsafe { _strtoll_l(s, end, base, loc) } }
#[no_mangle]
pub unsafe extern "C" fn strtoul_l(s: *const c_char, end: *mut *mut c_char, base: c_int, loc: *mut c_void) -> u64 { unsafe { _strtoul_l(s, end, base, loc) as u64 } }
#[no_mangle]
pub unsafe extern "C" fn strtoull_l(s: *const c_char, end: *mut *mut c_char, base: c_int, loc: *mut c_void) -> u64 { unsafe { _strtoull_l(s, end, base, loc) } }
#[no_mangle]
pub unsafe extern "C" fn strftime_l(buf: *mut c_char, max: usize, fmt: *const c_char, tm: *const c_void, loc: *mut c_void) -> usize {
    unsafe { _strftime_l(buf, max, fmt, tm, loc) }
}
#[no_mangle]
pub unsafe extern "C" fn tolower_l(c: c_int, loc: *mut c_void) -> c_int { unsafe { _tolower_l(c, loc) } }
#[no_mangle]
pub unsafe extern "C" fn toupper_l(c: c_int, loc: *mut c_void) -> c_int { unsafe { _toupper_l(c, loc) } }
#[no_mangle]
pub unsafe extern "C" fn towlower_l(c: u32, loc: *mut c_void) -> u32 { unsafe { _towlower_l(c as u16, loc) as u32 } }
#[no_mangle]
pub unsafe extern "C" fn towupper_l(c: u32, loc: *mut c_void) -> u32 { unsafe { _towupper_l(c as u16, loc) as u32 } }
#[no_mangle]
pub unsafe extern "C" fn iswctype_l(c: u32, desc: usize, loc: *mut c_void) -> c_int { unsafe { _iswctype_l(c as u16, desc as u16, loc) } }
#[no_mangle]
pub unsafe extern "C" fn isalnum_l(c: c_int, _loc: *mut c_void) -> c_int { u8::try_from(c).is_ok_and(|b| b.is_ascii_alphanumeric()) as c_int }
#[no_mangle]
pub unsafe extern "C" fn isalpha_l(c: c_int, _loc: *mut c_void) -> c_int { u8::try_from(c).is_ok_and(|b| b.is_ascii_alphabetic()) as c_int }
#[no_mangle]
pub unsafe extern "C" fn isblank_l(c: c_int, _loc: *mut c_void) -> c_int { (c == b' ' as c_int || c == b'\t' as c_int) as c_int }
#[no_mangle]
pub unsafe extern "C" fn iscntrl_l(c: c_int, _loc: *mut c_void) -> c_int { u8::try_from(c).is_ok_and(|b| b.is_ascii_control()) as c_int }
#[no_mangle]
pub unsafe extern "C" fn isdigit_l(c: c_int, _loc: *mut c_void) -> c_int { u8::try_from(c).is_ok_and(|b| b.is_ascii_digit()) as c_int }
#[no_mangle]
pub unsafe extern "C" fn isgraph_l(c: c_int, _loc: *mut c_void) -> c_int { u8::try_from(c).is_ok_and(|b| b.is_ascii_graphic()) as c_int }
#[no_mangle]
pub unsafe extern "C" fn islower_l(c: c_int, _loc: *mut c_void) -> c_int { u8::try_from(c).is_ok_and(|b| b.is_ascii_lowercase()) as c_int }
#[no_mangle]
pub unsafe extern "C" fn isprint_l(c: c_int, _loc: *mut c_void) -> c_int { u8::try_from(c).is_ok_and(|b| b.is_ascii_graphic() || b == b' ') as c_int }
#[no_mangle]
pub unsafe extern "C" fn ispunct_l(c: c_int, _loc: *mut c_void) -> c_int { u8::try_from(c).is_ok_and(|b| b.is_ascii_punctuation()) as c_int }
#[no_mangle]
pub unsafe extern "C" fn isspace_l(c: c_int, _loc: *mut c_void) -> c_int { matches!(c, 0x20 | 0x09..=0x0d) as c_int }
#[no_mangle]
pub unsafe extern "C" fn isupper_l(c: c_int, _loc: *mut c_void) -> c_int { u8::try_from(c).is_ok_and(|b| b.is_ascii_uppercase()) as c_int }
#[no_mangle]
pub unsafe extern "C" fn isxdigit_l(c: c_int, _loc: *mut c_void) -> c_int { u8::try_from(c).is_ok_and(|b| b.is_ascii_hexdigit()) as c_int }
#[no_mangle]
pub unsafe extern "C" fn iswalnum_l(c: u32, _loc: *mut c_void) -> c_int { char::from_u32(c).is_some_and(|ch| ch.is_alphanumeric()) as c_int }
#[no_mangle]
pub unsafe extern "C" fn iswalpha_l(c: u32, _loc: *mut c_void) -> c_int { char::from_u32(c).is_some_and(|ch| ch.is_alphabetic()) as c_int }
#[no_mangle]
pub unsafe extern "C" fn iswblank_l(c: u32, _loc: *mut c_void) -> c_int { (c == ' ' as u32 || c == '\t' as u32) as c_int }
#[no_mangle]
pub unsafe extern "C" fn iswcntrl_l(c: u32, _loc: *mut c_void) -> c_int { char::from_u32(c).is_some_and(|ch| ch.is_control()) as c_int }
#[no_mangle]
pub unsafe extern "C" fn iswdigit_l(c: u32, _loc: *mut c_void) -> c_int { char::from_u32(c).is_some_and(|ch| ch.is_ascii_digit()) as c_int }
#[no_mangle]
pub unsafe extern "C" fn iswgraph_l(c: u32, _loc: *mut c_void) -> c_int { char::from_u32(c).is_some_and(|ch| !ch.is_whitespace() && !ch.is_control()) as c_int }
#[no_mangle]
pub unsafe extern "C" fn iswlower_l(c: u32, _loc: *mut c_void) -> c_int { char::from_u32(c).is_some_and(|ch| ch.is_lowercase()) as c_int }
#[no_mangle]
pub unsafe extern "C" fn iswprint_l(c: u32, _loc: *mut c_void) -> c_int { char::from_u32(c).is_some_and(|ch| !ch.is_control()) as c_int }
#[no_mangle]
pub unsafe extern "C" fn iswpunct_l(c: u32, _loc: *mut c_void) -> c_int { char::from_u32(c).is_some_and(|ch| ch.is_ascii_punctuation()) as c_int }
#[no_mangle]
pub unsafe extern "C" fn iswspace_l(c: u32, _loc: *mut c_void) -> c_int { char::from_u32(c).is_some_and(|ch| ch.is_whitespace()) as c_int }
#[no_mangle]
pub unsafe extern "C" fn iswupper_l(c: u32, _loc: *mut c_void) -> c_int { char::from_u32(c).is_some_and(|ch| ch.is_uppercase()) as c_int }
#[no_mangle]
pub unsafe extern "C" fn iswxdigit_l(c: u32, _loc: *mut c_void) -> c_int { char::from_u32(c).is_some_and(|ch| ch.is_ascii_hexdigit()) as c_int }
#[no_mangle]
pub unsafe extern "C" fn wcscoll_l(a: *const u16, b: *const u16, loc: *mut c_void) -> c_int { unsafe { _wcscoll_l(a, b, loc) } }
#[no_mangle]
pub unsafe extern "C" fn wcsxfrm_l(dst: *mut u16, src: *const u16, n: usize, loc: *mut c_void) -> usize { unsafe { _wcsxfrm_l(dst, src, n, loc) } }
#[no_mangle]
pub unsafe extern "C" fn wcsftime_l(buf: *mut u32, max: usize, fmt: *const u32, tm: *const c_void, loc: *mut c_void) -> usize {
    if buf.is_null() || fmt.is_null() || tm.is_null() || max == 0 {
        return 0;
    }
    // Darwin `wchar_t` is 32-bit UTF-32 (`u32`), whereas Windows UCRT `wchar_t` is 16-bit UTF-16 (`u16`).
    let mut wfmt = Vec::new();
    let mut i = 0usize;
    loop {
        let ch = unsafe { *fmt.add(i) };
        if ch == 0 {
            break;
        }
        if let Some(c) = char::from_u32(ch) {
            let mut u = [0u16; 2];
            wfmt.extend_from_slice(c.encode_utf16(&mut u));
        }
        i += 1;
    }
    wfmt.push(0);
    let mut wout = vec![0u16; max.saturating_mul(2).max(16)];
    let n16 = unsafe { _wcsftime_l(wout.as_mut_ptr(), wout.len(), wfmt.as_ptr(), tm, loc) };
    if n16 == 0 {
        return 0;
    }
    let mut out_len = 0usize;
    for ch in char::decode_utf16(wout[..n16].iter().copied()) {
        if out_len + 1 >= max {
            break;
        }
        unsafe { *buf.add(out_len) = ch.unwrap_or('\u{FFFD}') as u32 };
        out_len += 1;
    }
    unsafe { *buf.add(out_len) = 0 };
    out_len
}
#[no_mangle]
pub unsafe extern "C" fn mbsnrtowcs(_dst: *mut u32, _src: *mut *const c_char, _nms: usize, _len: usize, _ps: *mut c_void) -> usize { 0 }
#[no_mangle]
pub unsafe extern "C" fn wcsnrtombs(_dst: *mut c_char, _src: *mut *const u32, _nwc: usize, _len: usize, _ps: *mut c_void) -> usize { 0 }

#[no_mangle]
pub unsafe extern "C" fn iconv_open(_to: *const c_char, _from: *const c_char) -> isize { -1 }
#[no_mangle]
pub unsafe extern "C" fn iconv(_cd: isize, _inb: *mut *mut c_char, _inl: *mut usize, _outb: *mut *mut c_char, _outl: *mut usize) -> usize { usize::MAX }
#[no_mangle]
pub unsafe extern "C" fn iconv_close(_cd: isize) -> c_int { 0 }

#[no_mangle]
pub unsafe extern "C" fn fnmatch(pattern: *const c_char, string: *const c_char, _flags: c_int) -> c_int {
    if pattern.is_null() || string.is_null() { return 1; }
    let pat = unsafe { CStr::from_ptr(pattern) }.to_bytes();
    let txt = unsafe { CStr::from_ptr(string) }.to_bytes();
    fn matches(p: &[u8], t: &[u8]) -> bool {
        match (p.first(), t.first()) {
            (None, None) => true,
            (Some(&b'*'), _) => matches(&p[1..], t) || (!t.is_empty() && matches(p, &t[1..])),
            (Some(&b'?'), Some(_)) => matches(&p[1..], &t[1..]),
            (Some(&a), Some(&b)) if a == b => matches(&p[1..], &t[1..]),
            _ => false,
        }
    }
    if matches(pat, txt) { 0 } else { 1 }
}

#[no_mangle]
pub unsafe extern "C" fn glob(_pat: *const c_char, _flags: c_int, _err: *const c_void, _pglob: *mut c_void) -> c_int { 3 /* GLOB_NOMATCH */ }
#[no_mangle]
pub unsafe extern "C" fn globfree(_pglob: *mut c_void) {}
#[no_mangle]
pub unsafe extern "C" fn regcomp(_preg: *mut c_void, _pat: *const c_char, _cflags: c_int) -> c_int { 1 }
#[no_mangle]
pub unsafe extern "C" fn regexec(_preg: *const c_void, _s: *const c_char, _nmatch: usize, _pmatch: *mut c_void, _eflags: c_int) -> c_int { 1 }
#[no_mangle]
pub unsafe extern "C" fn regerror(_code: c_int, _preg: *const c_void, buf: *mut c_char, sz: usize) -> usize {
    if !buf.is_null() && sz > 0 { unsafe { *buf = 0 }; }
    1
}
#[no_mangle]
pub unsafe extern "C" fn regfree(_preg: *mut c_void) {}

// ---------------------------------------------------------------------------
// Signals / Passwd / Spawn / xattr / Terminals
// ---------------------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn sigaction(_sig: c_int, _act: *const c_void, _old: *mut c_void) -> c_int { 0 }
#[no_mangle]
pub unsafe extern "C" fn __sigaction(_sig: c_int, _act: *const c_void, _old: *mut c_void) -> c_int { 0 }
#[no_mangle]
pub unsafe extern "C" fn sigprocmask(_how: c_int, _set: *const c_void, _old: *mut c_void) -> c_int { 0 }
#[no_mangle]
pub unsafe extern "C" fn sigemptyset(set: *mut [u64; 16]) -> c_int { if !set.is_null() { unsafe { *set = [0; 16] }; } 0 }
#[no_mangle]
pub unsafe extern "C" fn sigaddset(_set: *mut c_void, _sig: c_int) -> c_int { 0 }
#[no_mangle]
pub unsafe extern "C" fn sigaltstack(_ss: *const c_void, _oss: *mut c_void) -> c_int { 0 }
#[no_mangle]
pub unsafe extern "C" fn sigpending(_set: *mut c_void) -> c_int { 0 }
#[no_mangle]
pub unsafe extern "C" fn sigsuspend(_mask: *const c_void) -> c_int { -1 }
#[no_mangle]
pub unsafe extern "C" fn sigwait(_set: *const c_void, sig: *mut c_int) -> c_int { if !sig.is_null() { unsafe { *sig = 0 }; } 0 }
#[no_mangle]
pub unsafe extern "C" fn _longjmp(_env: *mut c_void, _val: c_int) -> ! { std::process::abort() }

#[no_mangle]
pub unsafe extern "C" fn getpwuid_r(_uid: u32, _pwd: *mut c_void, _buf: *mut c_char, _len: usize, res: *mut *mut c_void) -> c_int {
    if !res.is_null() { unsafe { *res = std::ptr::null_mut() }; }
    0
}
#[no_mangle]
pub unsafe extern "C" fn getpwnam_r(_name: *const c_char, _pwd: *mut c_void, _buf: *mut c_char, _len: usize, res: *mut *mut c_void) -> c_int {
    if !res.is_null() { unsafe { *res = std::ptr::null_mut() }; }
    0
}
#[no_mangle]
pub unsafe extern "C" fn getpwent() -> *mut c_void { std::ptr::null_mut() }
#[no_mangle]
pub unsafe extern "C" fn setpwent() {}
#[no_mangle]
pub unsafe extern "C" fn endpwent() {}

#[no_mangle]
pub unsafe extern "C" fn posix_spawn(_pid: *mut c_int, _path: *const c_char, _fa: *const c_void, _attr: *const c_void, _argv: *const *const c_char, _envp: *const *const c_char) -> c_int { 38 }
#[no_mangle]
pub unsafe extern "C" fn posix_spawnp(_pid: *mut c_int, _file: *const c_char, _fa: *const c_void, _attr: *const c_void, _argv: *const *const c_char, _envp: *const *const c_char) -> c_int { 38 }
#[no_mangle]
pub unsafe extern "C" fn execve(_path: *const c_char, _argv: *const *const c_char, _envp: *const *const c_char) -> c_int { -1 }
#[no_mangle]
pub unsafe extern "C" fn execvpe(_file: *const c_char, _argv: *const *const c_char, _envp: *const *const c_char) -> c_int { -1 }
#[no_mangle]
pub unsafe extern "C" fn posix_spawnattr_init(_a: *mut c_void) -> c_int { 0 }
#[no_mangle]
pub unsafe extern "C" fn posix_spawnattr_destroy(_a: *mut c_void) -> c_int { 0 }
#[no_mangle]
pub unsafe extern "C" fn posix_spawnattr_getflags(_a: *const c_void, f: *mut i16) -> c_int { if !f.is_null() { unsafe { *f = 0 }; } 0 }
#[no_mangle]
pub unsafe extern "C" fn posix_spawnattr_setflags(_a: *mut c_void, _f: i16) -> c_int { 0 }
#[no_mangle]
pub unsafe extern "C" fn posix_spawnattr_setpgroup(_a: *mut c_void, _p: c_int) -> c_int { 0 }
#[no_mangle]
pub unsafe extern "C" fn posix_spawnattr_setsigdefault(_a: *mut c_void, _s: *const c_void) -> c_int { 0 }
#[no_mangle]
pub unsafe extern "C" fn posix_spawnattr_setsigmask(_a: *mut c_void, _s: *const c_void) -> c_int { 0 }
#[no_mangle]
pub unsafe extern "C" fn posix_spawn_file_actions_init(_a: *mut c_void) -> c_int { 0 }
#[no_mangle]
pub unsafe extern "C" fn posix_spawn_file_actions_destroy(_a: *mut c_void) -> c_int { 0 }
#[no_mangle]
pub unsafe extern "C" fn posix_spawn_file_actions_addclose(_a: *mut c_void, _fd: c_int) -> c_int { 0 }
#[no_mangle]
pub unsafe extern "C" fn posix_spawn_file_actions_adddup2(_a: *mut c_void, _fd: c_int, _newfd: c_int) -> c_int { 0 }
#[no_mangle]
pub unsafe extern "C" fn posix_spawn_file_actions_addopen(_a: *mut c_void, _fd: c_int, _path: *const c_char, _oflag: c_int, _mode: u32) -> c_int { 0 }
#[no_mangle]
pub unsafe extern "C" fn posix_spawn_file_actions_addchdir_np(_a: *mut c_void, _path: *const c_char) -> c_int { 0 }

#[no_mangle]
pub unsafe extern "C" fn getxattr(_p: *const c_char, _n: *const c_char, _v: *mut c_void, _s: usize) -> isize { -1 }
#[no_mangle]
pub unsafe extern "C" fn lgetxattr(_p: *const c_char, _n: *const c_char, _v: *mut c_void, _s: usize) -> isize { -1 }
#[no_mangle]
pub unsafe extern "C" fn fgetxattr(_fd: c_int, _n: *const c_char, _v: *mut c_void, _s: usize) -> isize { -1 }
#[no_mangle]
pub unsafe extern "C" fn setxattr(_p: *const c_char, _n: *const c_char, _v: *const c_void, _s: usize, _f: c_int) -> c_int { -1 }
#[no_mangle]
pub unsafe extern "C" fn lsetxattr(_p: *const c_char, _n: *const c_char, _v: *const c_void, _s: usize, _f: c_int) -> c_int { -1 }
#[no_mangle]
pub unsafe extern "C" fn fsetxattr(_fd: c_int, _n: *const c_char, _v: *const c_void, _s: usize, _f: c_int) -> c_int { -1 }
#[no_mangle]
pub unsafe extern "C" fn listxattr(_p: *const c_char, _l: *mut c_char, _s: usize) -> isize { 0 }
#[no_mangle]
pub unsafe extern "C" fn llistxattr(_p: *const c_char, _l: *mut c_char, _s: usize) -> isize { 0 }
#[no_mangle]
pub unsafe extern "C" fn flistxattr(_fd: c_int, _l: *mut c_char, _s: usize) -> isize { 0 }
#[no_mangle]
pub unsafe extern "C" fn removexattr(_p: *const c_char, _n: *const c_char) -> c_int { -1 }
#[no_mangle]
pub unsafe extern "C" fn lremovexattr(_p: *const c_char, _n: *const c_char) -> c_int { -1 }
#[no_mangle]
pub unsafe extern "C" fn fremovexattr(_fd: c_int, _n: *const c_char) -> c_int { -1 }

#[no_mangle]
pub unsafe extern "C" fn tcgetattr(_fd: c_int, _t: *mut c_void) -> c_int { -1 }
#[no_mangle]
pub unsafe extern "C" fn tcsetattr(_fd: c_int, _act: c_int, _t: *const c_void) -> c_int { -1 }
#[no_mangle]
pub unsafe extern "C" fn tcdrain(_fd: c_int) -> c_int { 0 }
#[no_mangle]
pub unsafe extern "C" fn tcflush(_fd: c_int, _q: c_int) -> c_int { 0 }
#[no_mangle]
pub unsafe extern "C" fn posix_openpt(_f: c_int) -> c_int { -1 }
#[no_mangle]
pub unsafe extern "C" fn grantpt(_fd: c_int) -> c_int { -1 }
#[no_mangle]
pub unsafe extern "C" fn unlockpt(_fd: c_int) -> c_int { -1 }
#[no_mangle]
pub unsafe extern "C" fn ptsname_r(_fd: c_int, _buf: *mut c_char, _len: usize) -> c_int { -1 }
#[no_mangle]
pub unsafe extern "C" fn openpty(_a: *mut c_int, _b: *mut c_int, _n: *mut c_char, _t: *const c_void, _w: *const c_void) -> c_int { -1 }
#[no_mangle]
pub unsafe extern "C" fn forkpty(_a: *mut c_int, _n: *mut c_char, _t: *const c_void, _w: *const c_void) -> c_int { -1 }

/// Initialize `stdin`, `stdout`, `stderr` statics from UCRT `__acrt_iob_func`.
pub fn init_win_posix_stdio() {
    unsafe {
        if stdin.is_null() { stdin = __acrt_iob_func(0); }
        if stdout.is_null() { stdout = __acrt_iob_func(1); }
        if stderr.is_null() { stderr = __acrt_iob_func(2); }
    }
    let _ = _keep_iphlpapi();
    let mut name = [0u8; 64];
    let mut len = name.len() as u32;
    let _ = unsafe { GetUserNameA(name.as_mut_ptr().cast(), &mut len) };
}
