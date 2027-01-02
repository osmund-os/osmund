//! Native `extern "win64"` `kernel32.dll` & `kernelbase.dll` implementation.

#[obuntu_win_abi_macro::win_abi_mod]
mod __win_abi_impl {
use obuntu_win_ntdll::{
    NtAllocateVirtualMemory, NtClose, NtFreeVirtualMemory, NtProtectVirtualMemory,
    NtQueryPerformanceCounter, NtQueryVirtualMemory, RtlAcquireSRWLockExclusive,
    RtlAcquireSRWLockShared, RtlAddVectoredExceptionHandler, RtlAllocateHeap, RtlCreateHeap,
    RtlDeleteCriticalSection, RtlDestroyHeap, RtlEnterCriticalSection, RtlFreeHeap, RtlGetVersion,
    RtlInitializeConditionVariable, RtlInitializeCriticalSection,
    RtlInitializeCriticalSectionAndSpinCount, RtlInitializeSRWLock, RtlLeaveCriticalSection,
    RtlReAllocateHeap, RtlReleaseSRWLockExclusive, RtlReleaseSRWLockShared,
    RtlRemoveVectoredExceptionHandler, RtlSizeHeap, RtlSleepConditionVariableCS,
    RtlSleepConditionVariableSRW, RtlTryEnterCriticalSection, RtlWakeAllConditionVariable,
    RtlWakeConditionVariable, MemoryBasicInformation, RtlOsVersionInfoW, STATUS_SUCCESS,
};
use obuntu_win_platform::HOST_PLATFORM;
use obuntu_win_platform::OsPlatform;
use obuntu_win_runtime::apiset::SymbolRegistry;
use obuntu_win_runtime::handles::{
    FileHandleData, FindHandleData, IocpPacket, IocpQueue, KernelObject, SectionHandleData,
    WaitableSignal, INVALID_HANDLE_VALUE,
};
use obuntu_win_runtime::peb_teb;
use obuntu_win_runtime::seh::{self, ExceptionRecord, VectoredHandlerFn, Win64Context};
use obuntu_win_runtime::vfs::{read_cstr, read_utf16z, write_cstr, write_utf16z};
use obuntu_win_runtime::WinRuntime;
use std::collections::HashMap;
use std::ffi::c_void;
use std::fs::OpenOptions;
use std::io::{Read, Seek, SeekFrom, Write};
use std::sync::{Arc, Mutex, OnceLock};

const STD_INPUT_HANDLE: u32 = (-10i32) as u32;
const STD_OUTPUT_HANDLE: u32 = (-11i32) as u32;
const STD_ERROR_HANDLE: u32 = (-12i32) as u32;

const ERROR_FILE_NOT_FOUND: u32 = 2;
const ERROR_ACCESS_DENIED: u32 = 5;
const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_NO_MORE_FILES: u32 = 18;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
const ERROR_MOD_NOT_FOUND: u32 = 126;
const ERROR_PROC_NOT_FOUND: u32 = 127;
const ERROR_ALREADY_EXISTS: u32 = 183;
const ERROR_ENVVAR_NOT_FOUND: u32 = 203;

const CREATE_NEW: u32 = 1;
const CREATE_ALWAYS: u32 = 2;
const OPEN_EXISTING: u32 = 3;
const OPEN_ALWAYS: u32 = 4;
const TRUNCATE_EXISTING: u32 = 5;

const GENERIC_WRITE: u32 = 0x4000_0000;
const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
const FILE_ATTRIBUTE_NORMAL: u32 = 0x80;

#[repr(C)]
pub struct SystemInfo {
    pub oem_id: u32,
    pub page_size: u32,
    pub min_app_addr: usize,
    pub max_app_addr: usize,
    pub active_proc_mask: usize,
    pub number_of_processors: u32,
    pub processor_type: u32,
    pub allocation_granularity: u32,
    pub processor_level: u16,
    pub processor_revision: u16,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SystemTime {
    pub year: u16,
    pub month: u16,
    pub day_of_week: u16,
    pub day: u16,
    pub hour: u16,
    pub minute: u16,
    pub second: u16,
    pub milliseconds: u16,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct FileTime {
    pub low_date_time: u32,
    pub high_date_time: u32,
}

#[repr(C)]
pub struct StartupInfoW {
    pub cb: u32,
    pub _rest: [u8; 100],
}

#[repr(C)]
pub struct Win32FindDataW {
    pub file_attributes: u32,
    pub creation_time: FileTime,
    pub last_access_time: FileTime,
    pub last_write_time: FileTime,
    pub file_size_high: u32,
    pub file_size_low: u32,
    pub reserved0: u32,
    pub reserved1: u32,
    pub file_name: [u16; 260],
    pub alternate_file_name: [u16; 14],
}

static CMDLINE_A: OnceLock<Vec<u8>> = OnceLock::new();
static CMDLINE_W: OnceLock<Vec<u16>> = OnceLock::new();
static BUILTIN_HMODULES: OnceLock<Mutex<HashMap<usize, String>>> = OnceLock::new();
static NEXT_SYNTH_HMOD: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0x7FFF_0001_0000);

fn synth_hmodules() -> &'static Mutex<HashMap<usize, String>> {
    BUILTIN_HMODULES.get_or_init(|| Mutex::new(HashMap::new()))
}

// ---------- Process / Module / DLL ----------

pub extern "win64" fn GetCurrentProcess() -> usize {
    usize::MAX // (HANDLE)-1
}

pub extern "win64" fn GetCurrentProcessId() -> u32 {
    WinRuntime::global().pid
}

pub extern "win64" fn GetCurrentThread() -> usize {
    usize::MAX - 1 // (HANDLE)-2
}

pub extern "win64" fn GetCurrentThreadId() -> u32 {
    peb_teb::current_tid()
}

pub extern "win64" fn ExitProcess(code: u32) -> ! {
    let _ = std::io::stdout().flush();
    let _ = std::io::stderr().flush();
    extern "C" { fn _exit(status: std::ffi::c_int) -> !; }
    unsafe { _exit(code as std::ffi::c_int) }
}

pub extern "win64" fn TerminateProcess(_h: usize, code: u32) -> i32 {
    let _ = std::io::stdout().flush();
    let _ = std::io::stderr().flush();
    extern "C" { fn _exit(status: std::ffi::c_int) -> !; }
    unsafe { _exit(code as std::ffi::c_int) }
}

pub extern "win64" fn GetLastError() -> u32 {
    peb_teb::get_last_error()
}

pub extern "win64" fn SetLastError(code: u32) {
    peb_teb::set_last_error(code);
}

pub extern "win64" fn GetCommandLineA() -> *const u8 {
    CMDLINE_A
        .get_or_init(|| {
            let mut b = WinRuntime::global()
                .command_line_utf8
                .lock()
                .unwrap()
                .as_bytes()
                .to_vec();
            b.push(0);
            b
        })
        .as_ptr()
}

pub extern "win64" fn GetCommandLineW() -> *const u16 {
    CMDLINE_W
        .get_or_init(|| {
            let s = WinRuntime::global().command_line_utf8.lock().unwrap().clone();
            let mut w: Vec<u16> = s.encode_utf16().collect();
            w.push(0);
            w
        })
        .as_ptr()
}

pub extern "win64" fn GetStartupInfoA(info: *mut StartupInfoW) {
    if !info.is_null() {
        unsafe {
            std::ptr::write_bytes(info as *mut u8, 0, std::mem::size_of::<StartupInfoW>());
            (*info).cb = std::mem::size_of::<StartupInfoW>() as u32;
        }
    }
}

pub extern "win64" fn GetStartupInfoW(info: *mut StartupInfoW) {
    GetStartupInfoA(info);
}

pub extern "win64" fn GetModuleHandleW(name: *const u16) -> usize {
    let rt = WinRuntime::global();
    if name.is_null() {
        return rt
            .loader
            .lock()
            .unwrap()
            .main_module()
            .map(|m| m.base)
            .unwrap_or(0x1_4000_0000);
    }
    let s = unsafe { read_utf16z(name) };
    resolve_or_synth_module(&s)
}

pub extern "win64" fn GetModuleHandleA(name: *const u8) -> usize {
    let rt = WinRuntime::global();
    if name.is_null() {
        return rt
            .loader
            .lock()
            .unwrap()
            .main_module()
            .map(|m| m.base)
            .unwrap_or(0x1_4000_0000);
    }
    let s = unsafe { read_cstr(name) };
    resolve_or_synth_module(&s)
}

fn resolve_or_synth_module(name: &str) -> usize {
    let rt = WinRuntime::global();
    if let Some(m) = rt.loader.lock().unwrap().get_module_by_name(name) {
        return m.base;
    }
    let base = name.trim().rsplit(['\\', '/']).next().unwrap_or(name);
    let low = base.to_ascii_lowercase();
    let dll = if low.ends_with(".dll") || low.ends_with(".exe") {
        low
    } else {
        format!("{low}.dll")
    };
    let mut map = synth_hmodules().lock().unwrap();
    if let Some((&h, _)) = map.iter().find(|(_, v)| *v == &dll) {
        return h;
    }
    let h = NEXT_SYNTH_HMOD.fetch_add(0x10000, std::sync::atomic::Ordering::Relaxed);
    map.insert(h, dll);
    h
}

pub extern "win64" fn LoadLibraryW(name: *const u16) -> usize {
    if name.is_null() {
        peb_teb::set_last_error(ERROR_INVALID_PARAMETER);
        return 0;
    }
    let s = unsafe { read_utf16z(name) };
    load_library_str(&s)
}

pub extern "win64" fn LoadLibraryA(name: *const u8) -> usize {
    if name.is_null() {
        peb_teb::set_last_error(ERROR_INVALID_PARAMETER);
        return 0;
    }
    let s = unsafe { read_cstr(name) };
    load_library_str(&s)
}

pub extern "win64" fn LoadLibraryExW(name: *const u16, _file: usize, _flags: u32) -> usize {
    LoadLibraryW(name)
}

pub extern "win64" fn LoadLibraryExA(name: *const u8, _file: usize, _flags: u32) -> usize {
    LoadLibraryA(name)
}

fn load_library_str(name: &str) -> usize {
    let rt = WinRuntime::global();
    // Try loading on-disk PE DLL first (absolute/VFS path, or sibling of main module)
    let host_candidate = rt.vfs.resolve_to_host(name);
    if host_candidate.is_file() {
        if let Ok(m) = rt.loader.lock().unwrap().load_pe_file(rt, &host_candidate) {
            return m.base;
        }
    }
    let sibling = {
        let loader = rt.loader.lock().unwrap();
        if let Some(m) = loader.get_module_by_name(name) {
            return m.base;
        }
        loader
            .main_module()
            .and_then(|m| m.host_path.parent().map(|d| d.join(name)))
    };
    if let Some(sib) = sibling {
        if sib.is_file() {
            if let Ok(m) = rt.loader.lock().unwrap().load_pe_file(rt, &sib) {
                return m.base;
            }
        }
    }
    // Otherwise return synthetic handle for built-in Windows DLL
    resolve_or_synth_module(name)
}

pub extern "win64" fn FreeLibrary(_hmod: usize) -> i32 {
    1
}

pub extern "win64" fn GetProcAddress(hmod: usize, proc_name: *const u8) -> usize {
    if proc_name.is_null() {
        peb_teb::set_last_error(ERROR_INVALID_PARAMETER);
        return 0;
    }
    let rt = WinRuntime::global();
    let is_ordinal = (proc_name as usize) < 0x10000;
    let loader = rt.loader.lock().unwrap();
    if let Some(m) = loader.get_module_by_base(hmod) {
        let mname = m.name.clone();
        let res = if is_ordinal {
            loader.resolve_export_by_ordinal(rt, &mname, proc_name as u16)
        } else {
            let sym = unsafe { read_cstr(proc_name) };
            loader.resolve_export_in_loaded(rt, &mname, &sym)
        };
        if let Some(addr) = res {
            return addr;
        }
    }
    drop(loader);

    if is_ordinal {
        let dll = synth_hmodules()
            .lock()
            .unwrap()
            .get(&hmod)
            .cloned()
            .unwrap_or_else(|| "kernel32.dll".to_string());
        if let Some(addr) = rt.symbols.resolve_ordinal(&dll, proc_name as u16) {
            return addr;
        }
        peb_teb::set_last_error(ERROR_PROC_NOT_FOUND);
        return 0;
    }
    let sym = unsafe { read_cstr(proc_name) };
    let dll = synth_hmodules()
        .lock()
        .unwrap()
        .get(&hmod)
        .cloned()
        .unwrap_or_else(|| "kernel32.dll".to_string());
    if let Some(addr) = rt.symbols.resolve(&dll, &sym) {
        addr
    } else {
        if std::env::var_os("OSMUND_WIN_TRACE_GPA").is_some() || std::env::var_os("OBUNTU_WIN_TRACE_GPA").is_some() {
            eprintln!("[osmund-win-aot] GetProcAddress MISS: {dll}!{sym}");
        }
        peb_teb::set_last_error(ERROR_PROC_NOT_FOUND);
        0
    }
}

pub extern "win64" fn GetModuleFileNameW(hmod: usize, buf: *mut u16, size: u32) -> u32 {
    let rt = WinRuntime::global();
    let loader = rt.loader.lock().unwrap();
    let win_path = if hmod == 0 {
        loader
            .main_module()
            .map(|m| rt.vfs.host_to_win(&m.host_path))
            .unwrap_or_else(|| "C:\\app.exe".to_string())
    } else if let Some(m) = loader.get_module_by_base(hmod) {
        rt.vfs.host_to_win(&m.host_path)
    } else {
        let dll = synth_hmodules()
            .lock()
            .unwrap()
            .get(&hmod)
            .cloned()
            .unwrap_or_else(|| "kernel32.dll".to_string());
        format!("C:\\Windows\\System32\\{dll}")
    };
    unsafe { write_utf16z(buf, size as usize, &win_path) as u32 }
}

pub extern "win64" fn GetModuleFileNameA(hmod: usize, buf: *mut u8, size: u32) -> u32 {
    let rt = WinRuntime::global();
    let loader = rt.loader.lock().unwrap();
    let win_path = if hmod == 0 {
        loader
            .main_module()
            .map(|m| rt.vfs.host_to_win(&m.host_path))
            .unwrap_or_else(|| "C:\\app.exe".to_string())
    } else if let Some(m) = loader.get_module_by_base(hmod) {
        rt.vfs.host_to_win(&m.host_path)
    } else {
        "C:\\Windows\\System32\\kernel32.dll".to_string()
    };
    unsafe { write_cstr(buf, size as usize, &win_path) as u32 }
}

pub extern "win64" fn GetModuleHandleExW(_flags: u32, name: *const u16, out: *mut usize) -> i32 {
    if out.is_null() {
        return 0;
    }
    let h = GetModuleHandleW(name);
    if h == 0 {
        peb_teb::set_last_error(ERROR_MOD_NOT_FOUND);
        return 0;
    }
    unsafe { *out = h };
    1
}

// ---------- Memory & Heap ----------

pub extern "win64" fn VirtualAlloc(addr: usize, size: usize, alloc_type: u32, protect: u32) -> usize {
    let mut base = addr;
    let mut sz = size;
    if NtAllocateVirtualMemory(usize::MAX, &mut base, 0, &mut sz, alloc_type, protect) == STATUS_SUCCESS {
        base
    } else {
        0
    }
}

pub extern "win64" fn VirtualFree(addr: usize, size: usize, free_type: u32) -> i32 {
    let mut base = addr;
    let mut sz = size;
    if NtFreeVirtualMemory(usize::MAX, &mut base, &mut sz, free_type) == STATUS_SUCCESS { 1 } else { 0 }
}

pub extern "win64" fn VirtualProtect(addr: usize, size: usize, new_prot: u32, old_prot: *mut u32) -> i32 {
    let mut base = addr;
    let mut sz = size;
    if NtProtectVirtualMemory(usize::MAX, &mut base, &mut sz, new_prot, old_prot) == STATUS_SUCCESS {
        1
    } else {
        peb_teb::set_last_error(87); // ERROR_INVALID_PARAMETER
        0
    }
}

pub extern "win64" fn VirtualQuery(addr: usize, info: *mut MemoryBasicInformation, len: usize) -> usize {
    let mut ret = 0usize;
    if NtQueryVirtualMemory(usize::MAX, addr, 0, info, len, &mut ret) == STATUS_SUCCESS {
        ret
    } else {
        0
    }
}

pub extern "win64" fn GetProcessHeap() -> usize {
    0x0001_0000
}
pub extern "win64" fn HeapCreate(flags: u32, init: usize, max: usize) -> usize {
    RtlCreateHeap(flags, 0, max, init, 0, 0)
}
pub extern "win64" fn HeapDestroy(h: usize) -> i32 {
    let _ = RtlDestroyHeap(h);
    1
}
pub extern "win64" fn HeapAlloc(h: usize, flags: u32, size: usize) -> *mut u8 {
    RtlAllocateHeap(h, flags, size)
}
pub extern "win64" fn HeapReAlloc(h: usize, flags: u32, ptr: *mut u8, size: usize) -> *mut u8 {
    RtlReAllocateHeap(h, flags, ptr, size)
}
pub extern "win64" fn HeapFree(h: usize, flags: u32, ptr: *mut u8) -> i32 {
    RtlFreeHeap(h, flags, ptr) as i32
}
pub extern "win64" fn HeapSize(h: usize, flags: u32, ptr: *mut u8) -> usize {
    RtlSizeHeap(h, flags, ptr)
}
pub extern "win64" fn GlobalAlloc(flags: u32, bytes: usize) -> *mut u8 {
    let z = if (flags & 0x40) != 0 { 0x08 } else { 0 };
    RtlAllocateHeap(0x10000, z, bytes)
}
pub extern "win64" fn GlobalFree(ptr: *mut u8) -> *mut u8 {
    let _ = RtlFreeHeap(0x10000, 0, ptr);
    std::ptr::null_mut()
}
pub extern "win64" fn GlobalLock(ptr: *mut u8) -> *mut u8 {
    ptr
}
pub extern "win64" fn GlobalUnlock(_ptr: *mut u8) -> i32 {
    1
}
pub extern "win64" fn LocalAlloc(flags: u32, bytes: usize) -> *mut u8 {
    GlobalAlloc(flags, bytes)
}
pub extern "win64" fn LocalFree(ptr: *mut u8) -> *mut u8 {
    GlobalFree(ptr)
}

// ---------- Console & File I/O ----------

pub extern "win64" fn GetStdHandle(which: u32) -> usize {
    match which {
        STD_INPUT_HANDLE => 0x10,
        STD_OUTPUT_HANDLE => 0x14,
        STD_ERROR_HANDLE => 0x18,
        _ => INVALID_HANDLE_VALUE,
    }
}

pub extern "win64" fn GetFileType(handle: usize) -> u32 {
    extern "C" { fn isatty(fd: i32) -> i32; }
    match WinRuntime::global().handles.get(handle) {
        Some(KernelObject::ConsoleIn) => if unsafe { isatty(0) } == 1 { 2 } else { 3 },
        Some(KernelObject::ConsoleOut) => if unsafe { isatty(1) } == 1 { 2 } else { 3 },
        Some(KernelObject::ConsoleErr) => if unsafe { isatty(2) } == 1 { 2 } else { 3 },
        Some(KernelObject::File(_)) => 1, // FILE_TYPE_DISK
        _ => 0,
    }
}

pub extern "win64" fn GetConsoleMode(h: usize, mode: *mut u32) -> i32 {
    extern "C" { fn isatty(fd: i32) -> i32; }
    let is_tty = match WinRuntime::global().handles.get(h) {
        Some(KernelObject::ConsoleIn) => unsafe { isatty(0) == 1 },
        Some(KernelObject::ConsoleOut) => unsafe { isatty(1) == 1 },
        Some(KernelObject::ConsoleErr) => unsafe { isatty(2) == 1 },
        _ => false,
    };
    if !is_tty {
        peb_teb::set_last_error(6); // ERROR_INVALID_HANDLE
        return 0;
    }
    if !mode.is_null() {
        unsafe { *mode = 0x0007 };
    }
    1
}

pub extern "win64" fn SetConsoleMode(_h: usize, _mode: u32) -> i32 {
    1
}

pub extern "win64" fn WriteConsoleW(
    handle: usize,
    buf: *const u16,
    chars: u32,
    written: *mut u32,
    _reserved: *mut c_void,
) -> i32 {
    if buf.is_null() {
        return 0;
    }
    let slice = unsafe { std::slice::from_raw_parts(buf, chars as usize) };
    let text = String::from_utf16_lossy(slice);
    let _ = match WinRuntime::global().handles.get(handle) {
        Some(KernelObject::ConsoleErr) => {
            let r = std::io::stderr().write_all(text.as_bytes());
            let _ = std::io::stderr().flush();
            r
        }
        _ => {
            let r = std::io::stdout().write_all(text.as_bytes());
            let _ = std::io::stdout().flush();
            r
        }
    };
    if !written.is_null() {
        unsafe { *written = chars };
    }
    1
}

pub extern "win64" fn WriteConsoleA(
    handle: usize,
    buf: *const u8,
    chars: u32,
    written: *mut u32,
    _reserved: *mut c_void,
) -> i32 {
    if buf.is_null() {
        return 0;
    }
    let slice = unsafe { std::slice::from_raw_parts(buf, chars as usize) };
    let _ = match WinRuntime::global().handles.get(handle) {
        Some(KernelObject::ConsoleErr) => {
            let r = std::io::stderr().write_all(slice);
            let _ = std::io::stderr().flush();
            r
        }
        _ => {
            let r = std::io::stdout().write_all(slice);
            let _ = std::io::stdout().flush();
            r
        }
    };
    if !written.is_null() {
        unsafe { *written = chars };
    }
    1
}

pub extern "win64" fn CreateFileW(
    filename: *const u16,
    access: u32,
    _share: u32,
    _sec: *mut c_void,
    disposition: u32,
    _flags: u32,
    _template: usize,
) -> usize {
    if filename.is_null() {
        peb_teb::set_last_error(ERROR_INVALID_PARAMETER);
        return INVALID_HANDLE_VALUE;
    }
    let s = unsafe { read_utf16z(filename) };
    create_file_str(&s, access, disposition)
}

pub extern "win64" fn CreateFileA(
    filename: *const u8,
    access: u32,
    _share: u32,
    _sec: *mut c_void,
    disposition: u32,
    _flags: u32,
    _template: usize,
) -> usize {
    if filename.is_null() {
        peb_teb::set_last_error(ERROR_INVALID_PARAMETER);
        return INVALID_HANDLE_VALUE;
    }
    let s = unsafe { read_cstr(filename) };
    create_file_str(&s, access, disposition)
}

fn create_file_str(path: &str, access: u32, disposition: u32) -> usize {
    let upper = path.to_ascii_uppercase();
    if upper == "CONOUT$" {
        return 0x14;
    }
    if upper == "CONIN$" {
        return 0x10;
    }
    let rt = WinRuntime::global();
    let host = rt.vfs.resolve_to_host(path);
    let mut opts = OpenOptions::new();
    opts.read(true);
    let want_write = (access & (GENERIC_WRITE | 0x1000_0006)) != 0; // GENERIC_WRITE | GENERIC_ALL | FILE_WRITE_DATA | FILE_APPEND_DATA
    let want_exec = (access & 0x3000_0020) != 0;                   // GENERIC_EXECUTE | GENERIC_ALL | FILE_EXECUTE
    let opened_write = match disposition {
        CREATE_NEW | CREATE_ALWAYS | OPEN_ALWAYS | TRUNCATE_EXISTING => true,
        _ => want_write,
    };
    match disposition {
        CREATE_NEW => { opts.write(true).create_new(true); }
        CREATE_ALWAYS => { opts.write(true).create(true).truncate(true); }
        OPEN_EXISTING => { opts.write(want_write); }
        OPEN_ALWAYS => { opts.write(true).create(true); }
        TRUNCATE_EXISTING => { opts.write(true).truncate(true); }
        _ => { opts.write(want_write); }
    }
    if disposition == CREATE_NEW || disposition == CREATE_ALWAYS || disposition == OPEN_ALWAYS {
        if let Some(p) = host.parent() {
            let _ = std::fs::create_dir_all(p);
        }
    }
    let existed = host.exists();
    match opts.open(&host) {
        Ok(f) => {
            if existed && (disposition == CREATE_ALWAYS || disposition == OPEN_ALWAYS) {
                peb_teb::set_last_error(ERROR_ALREADY_EXISTS);
            } else {
                peb_teb::set_last_error(0);
            }
            rt.handles.insert(KernelObject::File(Arc::new(FileHandleData {
                file: Mutex::new(f),
                host_path: host,
                writable: opened_write,
                executable: want_exec,
            })))
        }
        Err(_) => {
            peb_teb::set_last_error(ERROR_FILE_NOT_FOUND);
            INVALID_HANDLE_VALUE
        }
    }
}

pub extern "win64" fn ReadFile(
    handle: usize,
    buf: *mut u8,
    to_read: u32,
    bytes_read: *mut u32,
    _overlapped: *mut c_void,
) -> i32 {
    if buf.is_null() {
        peb_teb::set_last_error(ERROR_INVALID_PARAMETER);
        return 0;
    }
    obuntu_win_runtime::seh::ensure_lazy_range_resident(buf as usize, to_read as usize);
    let slice = unsafe { std::slice::from_raw_parts_mut(buf, to_read as usize) };
    let n = match WinRuntime::global().handles.get(handle) {
        Some(KernelObject::File(fh)) => match fh.file.lock().unwrap().read(slice) {
            Ok(n) => n,
            Err(_) => return 0,
        },
        Some(KernelObject::ConsoleIn) => std::io::stdin().read(slice).unwrap_or(0),
        _ => {
            peb_teb::set_last_error(ERROR_INVALID_HANDLE);
            return 0;
        }
    };
    if !bytes_read.is_null() {
        unsafe { *bytes_read = n as u32 };
    }
    1
}

pub extern "win64" fn WriteFile(
    handle: usize,
    buf: *const u8,
    to_write: u32,
    bytes_written: *mut u32,
    _overlapped: *mut c_void,
) -> i32 {
    if buf.is_null() {
        peb_teb::set_last_error(ERROR_INVALID_PARAMETER);
        return 0;
    }
    obuntu_win_runtime::seh::ensure_lazy_range_resident(buf as usize, to_write as usize);
    let slice = unsafe { std::slice::from_raw_parts(buf, to_write as usize) };
    let res = match WinRuntime::global().handles.get(handle) {
        Some(KernelObject::File(fh)) => fh.file.lock().unwrap().write(slice),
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
        _ => {
            peb_teb::set_last_error(ERROR_INVALID_HANDLE);
            return 0;
        }
    };
    match res {
        Ok(n) => {
            if !bytes_written.is_null() {
                unsafe { *bytes_written = n as u32 };
            }
            1
        }
        Err(_) => 0,
    }
}

pub extern "win64" fn CloseHandle(handle: usize) -> i32 {
    if NtClose(handle) == STATUS_SUCCESS { 1 } else { 0 }
}

pub extern "win64" fn FlushFileBuffers(handle: usize) -> i32 {
    if let Some(KernelObject::File(fh)) = WinRuntime::global().handles.get(handle) {
        let _ = fh.file.lock().unwrap().flush();
    }
    1
}

pub extern "win64" fn SetFilePointerEx(
    handle: usize,
    dist: i64,
    new_pos: *mut i64,
    move_method: u32,
) -> i32 {
    let Some(KernelObject::File(fh)) = WinRuntime::global().handles.get(handle) else {
        peb_teb::set_last_error(ERROR_INVALID_HANDLE);
        return 0;
    };
    let seek = match move_method {
        0 => SeekFrom::Start(dist.max(0) as u64),
        1 => SeekFrom::Current(dist),
        2 => SeekFrom::End(dist),
        _ => return 0,
    };
    let res = fh.file.lock().unwrap().seek(seek);
    match res {
        Ok(pos) => {
            if !new_pos.is_null() {
                unsafe { *new_pos = pos as i64 };
            }
            1
        }
        Err(_) => 0,
    }
}

pub extern "win64" fn SetFilePointer(handle: usize, dist_low: i32, dist_high: *mut i32, method: u32) -> u32 {
    let high = if dist_high.is_null() { 0i64 } else { unsafe { (*dist_high as i64) << 32 } };
    let dist = high | ((dist_low as u32) as i64);
    let mut new_pos = 0i64;
    if SetFilePointerEx(handle, dist, &mut new_pos, method) == 0 {
        return u32::MAX;
    }
    if !dist_high.is_null() {
        unsafe { *dist_high = (new_pos >> 32) as i32 };
    }
    (new_pos & 0xFFFF_FFFF) as u32
}

pub extern "win64" fn GetFileSizeEx(handle: usize, out_size: *mut i64) -> i32 {
    let Some(KernelObject::File(fh)) = WinRuntime::global().handles.get(handle) else {
        return 0;
    };
    let meta_res = fh.file.lock().unwrap().metadata();
    if let Ok(meta) = meta_res {
        if !out_size.is_null() {
            unsafe { *out_size = meta.len() as i64 };
        }
        1
    } else {
        0
    }
}

pub extern "win64" fn GetFileSize(handle: usize, out_high: *mut u32) -> u32 {
    let mut sz = 0i64;
    if GetFileSizeEx(handle, &mut sz) == 0 {
        return u32::MAX;
    }
    if !out_high.is_null() {
        unsafe { *out_high = ((sz as u64) >> 32) as u32 };
    }
    (sz as u64 & 0xFFFF_FFFF) as u32
}

pub extern "win64" fn GetFileAttributesW(path: *const u16) -> u32 {
    let s = unsafe { read_utf16z(path) };
    file_attrs_str(&s)
}

pub extern "win64" fn GetFileAttributesA(path: *const u8) -> u32 {
    let s = unsafe { read_cstr(path) };
    file_attrs_str(&s)
}

fn file_attrs_str(path: &str) -> u32 {
    let host = WinRuntime::global().vfs.resolve_to_host(path);
    match std::fs::metadata(&host) {
        Ok(m) => {
            if m.is_dir() {
                FILE_ATTRIBUTE_DIRECTORY
            } else {
                FILE_ATTRIBUTE_NORMAL
            }
        }
        Err(_) => {
            peb_teb::set_last_error(ERROR_FILE_NOT_FOUND);
            u32::MAX
        }
    }
}

pub extern "win64" fn CreateDirectoryW(path: *const u16, _sec: *mut c_void) -> i32 {
    let host = WinRuntime::global().vfs.resolve_to_host(&unsafe { read_utf16z(path) });
    if std::fs::create_dir_all(&host).is_ok() { 1 } else { 0 }
}

pub extern "win64" fn CreateDirectoryA(path: *const u8, _sec: *mut c_void) -> i32 {
    let host = WinRuntime::global().vfs.resolve_to_host(&unsafe { read_cstr(path) });
    if std::fs::create_dir_all(&host).is_ok() { 1 } else { 0 }
}

pub extern "win64" fn DeleteFileW(path: *const u16) -> i32 {
    let host = WinRuntime::global().vfs.resolve_to_host(&unsafe { read_utf16z(path) });
    if std::fs::remove_file(&host).is_ok() { 1 } else { 0 }
}

pub extern "win64" fn DeleteFileA(path: *const u8) -> i32 {
    let host = WinRuntime::global().vfs.resolve_to_host(&unsafe { read_cstr(path) });
    if std::fs::remove_file(&host).is_ok() { 1 } else { 0 }
}

pub extern "win64" fn RemoveDirectoryW(path: *const u16) -> i32 {
    let host = WinRuntime::global().vfs.resolve_to_host(&unsafe { read_utf16z(path) });
    if std::fs::remove_dir(&host).is_ok() { 1 } else { 0 }
}

fn win_wildcard_match(pattern: &str, name: &str) -> bool {
    if pattern == "*" || pattern == "*.*" {
        return true;
    }
    let p: Vec<char> = pattern.to_ascii_lowercase().chars().collect();
    let s: Vec<char> = name.to_ascii_lowercase().chars().collect();
    let (mut pi, mut si) = (0usize, 0usize);
    let (mut star_p, mut star_s) = (None, 0usize);
    while si < s.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == s[si]) {
            pi += 1;
            si += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_p = Some(pi);
            pi += 1;
            star_s = si;
        } else if let Some(sp) = star_p {
            pi = sp + 1;
            star_s += 1;
            si = star_s;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

pub extern "win64" fn FindFirstFileW(pattern: *const u16, out: *mut Win32FindDataW) -> usize {
    if pattern.is_null() || out.is_null() {
        return INVALID_HANDLE_VALUE;
    }
    let pat = unsafe { read_utf16z(pattern) };
    let host = WinRuntime::global().vfs.resolve_to_host(&pat);
    let (dir, filter) = if pat.ends_with('\\') || pat.ends_with('/') {
        (host.as_path(), "*")
    } else {
        let d = host.parent().unwrap_or_else(|| std::path::Path::new("."));
        let f = host.file_name().and_then(|s| s.to_str()).unwrap_or("*");
        (d, f)
    };
    let mut entries = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        for ent in rd.flatten() {
            let name = ent.file_name().to_string_lossy().into_owned();
            if !win_wildcard_match(filter, &name) {
                continue;
            }
            let meta = ent.metadata().ok();
            let is_dir = meta.as_ref().map(|m| m.is_dir()).unwrap_or(false);
            let len = meta.as_ref().map(|m| m.len()).unwrap_or(0);
            entries.push((name, is_dir, len));
        }
    }
    if entries.is_empty() {
        peb_teb::set_last_error(ERROR_FILE_NOT_FOUND);
        return INVALID_HANDLE_VALUE;
    }
    fill_find_data(out, &entries[0]);
    WinRuntime::global()
        .handles
        .insert(KernelObject::Find(Arc::new(Mutex::new(FindHandleData {
            entries,
            cursor: 1,
        }))))
}

pub extern "win64" fn FindNextFileW(handle: usize, out: *mut Win32FindDataW) -> i32 {
    let Some(KernelObject::Find(f)) = WinRuntime::global().handles.get(handle) else {
        return 0;
    };
    let mut g = f.lock().unwrap();
    if g.cursor >= g.entries.len() {
        peb_teb::set_last_error(ERROR_NO_MORE_FILES);
        return 0;
    }
    let item = g.entries[g.cursor].clone();
    g.cursor += 1;
    fill_find_data(out, &item);
    1
}

pub extern "win64" fn FindClose(handle: usize) -> i32 {
    CloseHandle(handle)
}

fn fill_find_data(out: *mut Win32FindDataW, item: &(String, bool, u64)) {
    unsafe {
        std::ptr::write_bytes(out as *mut u8, 0, std::mem::size_of::<Win32FindDataW>());
        (*out).file_attributes = if item.1 { FILE_ATTRIBUTE_DIRECTORY } else { FILE_ATTRIBUTE_NORMAL };
        (*out).file_size_low = (item.2 & 0xFFFF_FFFF) as u32;
        (*out).file_size_high = (item.2 >> 32) as u32;
        write_utf16z((*out).file_name.as_mut_ptr(), 260, &item.0);
    }
}

pub extern "win64" fn CreateFileMappingW(
    file: usize,
    _sec: *mut c_void,
    protect: u32,
    max_high: u32,
    max_low: u32,
    _name: *const u16,
) -> usize {
    let rt = WinRuntime::global();
    let req_size = (((max_high as u64) << 32) | (max_low as u64)) as usize;
    let prot_base = protect & 0xFF;
    let req_write = matches!(prot_base, 0x04 | 0x40);       // PAGE_READWRITE | PAGE_EXECUTE_READWRITE
    let req_exec = matches!(prot_base, 0x10 | 0x20 | 0x40); // PAGE_EXECUTE | PAGE_EXECUTE_READ | PAGE_EXECUTE_READWRITE
    let (file_opt, file_len) = if let Some(KernelObject::File(fh)) = rt.handles.get(file) {
        if (req_write && !fh.writable) || (req_exec && !fh.executable) {
            peb_teb::set_last_error(5); // ERROR_ACCESS_DENIED
            return 0;
        }
        let f = fh.file.lock().unwrap();
        let len = f.metadata().map(|m| m.len() as usize).unwrap_or(0);
        (f.try_clone().ok(), len)
    } else {
        (None, 0)
    };
    let size = req_size.max(file_len).max(4096);
    let data = if file_opt.is_none() {
        vec![0u8; size.min(64 * 1024 * 1024)]
    } else {
        Vec::new()
    };
    peb_teb::set_last_error(0);
    rt.handles.insert(KernelObject::Section(Arc::new(SectionHandleData {
        file: file_opt,
        backing: Mutex::new(data),
        size,
    })))
}

pub extern "win64" fn CreateFileMappingA(
    file: usize,
    sec: *mut c_void,
    protect: u32,
    max_high: u32,
    max_low: u32,
    _name: *const u8,
) -> usize {
    CreateFileMappingW(file, sec, protect, max_high, max_low, std::ptr::null())
}

pub extern "win64" fn MapViewOfFile(
    mapping: usize,
    access: u32,
    off_high: u32,
    off_low: u32,
    bytes_to_map: usize,
) -> *mut u8 {
    let mut base = 0usize;
    let mut off = (((off_high as u64) << 32) | (off_low as u64)) as i64;
    let mut view_size = bytes_to_map;
    // FILE_MAP_WRITE = 0x02, FILE_MAP_ALL_ACCESS = 0xF001F; FILE_MAP_READ = 0x04 -> PAGE_READONLY (0x02)
    let protect = if (access & 0x02) != 0 { 0x04 } else { 0x02 };
    let st = obuntu_win_ntdll::NtMapViewOfSection(
        mapping,
        usize::MAX,
        &mut base,
        0,
        0,
        &mut off,
        &mut view_size,
        1,
        0,
        protect,
    );
    if st == STATUS_SUCCESS {
        base as *mut u8
    } else {
        peb_teb::set_last_error(5); // ERROR_ACCESS_DENIED
        std::ptr::null_mut()
    }
}

pub extern "win64" fn UnmapViewOfFile(addr: *mut u8) -> i32 {
    if obuntu_win_ntdll::NtUnmapViewOfSection(usize::MAX, addr as usize) == STATUS_SUCCESS { 1 } else { 0 }
}

// ---------- Threads, Synchronization, IOCP, TLS ----------

pub extern "win64" fn CreateThread(
    _sec: *mut c_void,
    _stack_size: usize,
    start_addr: usize,
    param: usize,
    _flags: u32,
    out_tid: *mut u32,
) -> usize {
    let rt = WinRuntime::global();
    let peb_addr = rt.peb_addr();
    let pid = rt.pid;
    let sig = WaitableSignal::new_thread();
    let h = rt.handles.insert(KernelObject::Signal(sig.clone()));
    let (tx, rx) = std::sync::mpsc::channel::<u32>();

    std::thread::spawn(move || {
        let tid = peb_teb::init_thread_teb(peb_addr, pid).unwrap_or(1004);
        let _ = tx.send(tid);
        let entry: extern "win64" fn(usize) -> u32 = unsafe { std::mem::transmute(start_addr) };
        let rc = entry(param);
        sig.complete_thread(rc);
    });

    let tid = rx.recv().unwrap_or(1004);
    if !out_tid.is_null() {
        unsafe { *out_tid = tid };
    }
    h
}

pub extern "win64" fn GetExitCodeThread(handle: usize, out_code: *mut u32) -> i32 {
    if let Some(KernelObject::Signal(sig)) = WinRuntime::global().handles.get(handle) {
        if let Some(ec) = sig.thread_exit_code() {
            if !out_code.is_null() {
                unsafe { *out_code = ec };
            }
            return 1;
        }
    }
    0
}

pub extern "win64" fn Sleep(ms: u32) {
    if ms == 0 {
        std::thread::yield_now();
    } else {
        std::thread::sleep(std::time::Duration::from_millis(ms as u64));
    }
}

pub extern "win64" fn SleepEx(ms: u32, _alertable: i32) -> u32 {
    Sleep(ms);
    0
}

pub extern "win64" fn SwitchToThread() -> i32 {
    std::thread::yield_now();
    1
}

pub extern "win64" fn CreateEventW(_sec: *mut c_void, manual: i32, initial: i32, _name: *const u16) -> usize {
    let ev = WaitableSignal::new_event(manual != 0, initial != 0);
    WinRuntime::global().handles.insert(KernelObject::Signal(ev))
}
pub extern "win64" fn CreateEventA(_sec: *mut c_void, manual: i32, initial: i32, _name: *const u8) -> usize {
    CreateEventW(_sec, manual, initial, std::ptr::null())
}
pub extern "win64" fn SetEvent(h: usize) -> i32 {
    if let Some(KernelObject::Signal(s)) = WinRuntime::global().handles.get(h) {
        if s.set_event() { return 1; }
    }
    0
}
pub extern "win64" fn ResetEvent(h: usize) -> i32 {
    if let Some(KernelObject::Signal(s)) = WinRuntime::global().handles.get(h) {
        if s.reset_event() { return 1; }
    }
    0
}
pub extern "win64" fn CreateMutexW(_sec: *mut c_void, initial_owner: i32, _name: *const u16) -> usize {
    let owner = (initial_owner != 0).then(peb_teb::current_tid);
    let m = WaitableSignal::new_mutex(owner);
    WinRuntime::global().handles.insert(KernelObject::Signal(m))
}
pub extern "win64" fn CreateMutexA(_sec: *mut c_void, initial_owner: i32, _name: *const u8) -> usize {
    CreateMutexW(_sec, initial_owner, std::ptr::null())
}
pub extern "win64" fn ReleaseMutex(h: usize) -> i32 {
    if let Some(KernelObject::Signal(s)) = WinRuntime::global().handles.get(h) {
        if s.release_mutex(peb_teb::current_tid()) { return 1; }
    }
    0
}
pub extern "win64" fn CreateSemaphoreW(_sec: *mut c_void, init: i32, max: i32, _name: *const u16) -> usize {
    let sem = WaitableSignal::new_semaphore(init, max);
    WinRuntime::global().handles.insert(KernelObject::Signal(sem))
}
pub extern "win64" fn CreateSemaphoreA(_sec: *mut c_void, init: i32, max: i32, _name: *const u8) -> usize {
    CreateSemaphoreW(_sec, init, max, std::ptr::null())
}
pub extern "win64" fn ReleaseSemaphore(h: usize, count: i32, prev: *mut i32) -> i32 {
    if let Some(KernelObject::Signal(s)) = WinRuntime::global().handles.get(h) {
        if let Some(p) = s.release_semaphore(count) {
            if !prev.is_null() {
                unsafe { *prev = p };
            }
            return 1;
        }
    }
    0
}
pub extern "win64" fn WaitForSingleObject(h: usize, ms: u32) -> u32 {
    WinRuntime::global().handles.wait_single(h, peb_teb::current_tid(), ms)
}
pub extern "win64" fn WaitForMultipleObjects(count: u32, handles: *const usize, wait_all: i32, ms: u32) -> u32 {
    if handles.is_null() || count == 0 {
        return u32::MAX;
    }
    let slice = unsafe { std::slice::from_raw_parts(handles, count as usize) };
    WinRuntime::global()
        .handles
        .wait_multiple(slice, wait_all != 0, peb_teb::current_tid(), ms)
}
pub extern "win64" fn GetDriveTypeW(_root: *const u16) -> u32 { 3 } // DRIVE_FIXED
pub extern "win64" fn GetDriveTypeA(_root: *const u8) -> u32 { 3 } // DRIVE_FIXED

pub extern "win64" fn CreateIoCompletionPort(
    _file: usize,
    existing: usize,
    _key: usize,
    _threads: u32,
) -> usize {
    if existing != 0 {
        return existing;
    }
    WinRuntime::global()
        .handles
        .insert(KernelObject::Iocp(IocpQueue::new()))
}

pub extern "win64" fn PostQueuedCompletionStatus(
    port: usize,
    bytes: u32,
    key: usize,
    overlapped: usize,
) -> i32 {
    let Some(KernelObject::Iocp(q)) = WinRuntime::global().handles.get(port) else {
        return 0;
    };
    q.post(IocpPacket {
        bytes_transferred: bytes,
        completion_key: key,
        overlapped,
    });
    1
}

pub extern "win64" fn GetQueuedCompletionStatus(
    port: usize,
    bytes: *mut u32,
    key: *mut usize,
    overlapped: *mut usize,
    ms: u32,
) -> i32 {
    let Some(KernelObject::Iocp(q)) = WinRuntime::global().handles.get(port) else {
        peb_teb::set_last_error(6); // ERROR_INVALID_HANDLE
        return 0;
    };
    match q.dequeue(ms) {
        Some(pkt) => {
            if !bytes.is_null() { unsafe { *bytes = pkt.bytes_transferred }; }
            if !key.is_null() { unsafe { *key = pkt.completion_key }; }
            if !overlapped.is_null() { unsafe { *overlapped = pkt.overlapped }; }
            1
        }
        None => {
            peb_teb::set_last_error(258); // WAIT_TIMEOUT
            0
        }
    }
}

pub extern "win64" fn InitializeCriticalSection(cs: *mut c_void) {
    let _ = RtlInitializeCriticalSection(cs);
}
pub extern "win64" fn InitializeCriticalSectionAndSpinCount(cs: *mut c_void, spin: u32) -> i32 {
    let _ = RtlInitializeCriticalSectionAndSpinCount(cs, spin);
    1
}
pub extern "win64" fn InitializeCriticalSectionEx(cs: *mut c_void, spin: u32, _flags: u32) -> i32 {
    let _ = RtlInitializeCriticalSectionAndSpinCount(cs, spin);
    1
}
pub extern "win64" fn EnterCriticalSection(cs: *mut c_void) {
    let _ = RtlEnterCriticalSection(cs);
}
pub extern "win64" fn TryEnterCriticalSection(cs: *mut c_void) -> i32 {
    RtlTryEnterCriticalSection(cs) as i32
}
pub extern "win64" fn LeaveCriticalSection(cs: *mut c_void) {
    let _ = RtlLeaveCriticalSection(cs);
}
pub extern "win64" fn DeleteCriticalSection(cs: *mut c_void) {
    let _ = RtlDeleteCriticalSection(cs);
}

pub extern "win64" fn InitOnceExecuteOnce(
    once: *mut usize,
    init_fn: extern "win64" fn(*mut usize, *mut c_void, *mut *mut c_void) -> i32,
    param: *mut c_void,
    ctx: *mut *mut c_void,
) -> i32 {
    if once.is_null() {
        return 0;
    }
    let state = unsafe { &*(once as *const std::sync::atomic::AtomicUsize) };
    if state.load(std::sync::atomic::Ordering::Acquire) == 2 {
        return 1;
    }
    if state
        .compare_exchange(
            0,
            1,
            std::sync::atomic::Ordering::AcqRel,
            std::sync::atomic::Ordering::Acquire,
        )
        .is_ok()
    {
        let ok = init_fn(once, param, ctx);
        state.store(if ok != 0 { 2 } else { 0 }, std::sync::atomic::Ordering::Release);
        return ok;
    }
    while state.load(std::sync::atomic::Ordering::Acquire) == 1 {
        std::thread::yield_now();
    }
    1
}

pub extern "win64" fn TlsAlloc() -> u32 { peb_teb::tls_alloc() }
pub extern "win64" fn TlsFree(idx: u32) -> i32 { if peb_teb::tls_free(idx) { 1 } else { 0 } }
pub extern "win64" fn TlsGetValue(idx: u32) -> usize { peb_teb::tls_get_value(idx) as usize }
pub extern "win64" fn TlsSetValue(idx: u32, val: usize) -> i32 {
    if peb_teb::tls_set_value(idx, val as u64) { 1 } else { 0 }
}
pub extern "win64" fn FlsAlloc(_cb: usize) -> u32 { TlsAlloc() }
pub extern "win64" fn FlsFree(idx: u32) -> i32 { TlsFree(idx) }
pub extern "win64" fn FlsGetValue(idx: u32) -> usize { TlsGetValue(idx) }
pub extern "win64" fn FlsSetValue(idx: u32, val: usize) -> i32 { TlsSetValue(idx, val) }

// ---------- System Info, Time, Env, Unicode, Debug, SEH ----------

pub extern "win64" fn GetSystemInfo(info: *mut SystemInfo) {
    if info.is_null() {
        return;
    }
    let cpus = HOST_PLATFORM.cpu_count();
    unsafe {
        *info = SystemInfo {
            oem_id: 9, // PROCESSOR_ARCHITECTURE_AMD64
            page_size: 4096,
            min_app_addr: 0x0001_0000,
            max_app_addr: 0x7FFF_FFFE_FFFF,
            active_proc_mask: (1usize << cpus.min(63)) - 1,
            number_of_processors: cpus,
            processor_type: 8664,
            allocation_granularity: 65536,
            processor_level: 6,
            processor_revision: 0x0100,
        };
    }
}

pub extern "win64" fn GetVersionExW(info: *mut RtlOsVersionInfoW) -> i32 {
    if RtlGetVersion(info) == STATUS_SUCCESS { 1 } else { 0 }
}

pub extern "win64" fn QueryPerformanceCounter(counter: *mut i64) -> i32 {
    let _ = NtQueryPerformanceCounter(counter, std::ptr::null_mut());
    1
}

pub extern "win64" fn QueryPerformanceFrequency(freq: *mut i64) -> i32 {
    let _ = NtQueryPerformanceCounter(std::ptr::null_mut(), freq);
    1
}

pub extern "win64" fn GetTickCount64() -> u64 {
    HOST_PLATFORM.monotonic_nanos() / 1_000_000
}

pub extern "win64" fn GetTickCount() -> u32 {
    GetTickCount64() as u32
}

pub extern "win64" fn GetSystemTimeAsFileTime(ft: *mut FileTime) {
    if !ft.is_null() {
        let t = HOST_PLATFORM.wall_windows_filetime();
        unsafe {
            (*ft).low_date_time = (t & 0xFFFF_FFFF) as u32;
            (*ft).high_date_time = (t >> 32) as u32;
        }
    }
}

pub extern "win64" fn GetSystemTime(st: *mut SystemTime) {
    if !st.is_null() {
        unsafe {
            *st = SystemTime {
                year: 2026,
                month: 12,
                day_of_week: 2,
                day: 29,
                hour: 12,
                minute: 0,
                second: 0,
                milliseconds: 0,
            };
        }
    }
}

pub extern "win64" fn GetLocalTime(st: *mut SystemTime) {
    GetSystemTime(st);
}

pub extern "win64" fn IsDebuggerPresent() -> i32 { 0 }

pub extern "win64" fn IsProcessorFeaturePresent(feature: u32) -> i32 {
    match feature {
        6 | 10 | 12 | 17 | 23 => 1, // SSE2, SSE3, CMPXCHG16B, FASTFAIL, XSAVE
        _ => 0,
    }
}

pub extern "win64" fn EncodePointer(ptr: usize) -> usize { ptr ^ 0x5A5A_A5A5_1234_5678 }
pub extern "win64" fn DecodePointer(ptr: usize) -> usize { ptr ^ 0x5A5A_A5A5_1234_5678 }

pub extern "win64" fn GetEnvironmentVariableW(name: *const u16, buf: *mut u16, size: u32) -> u32 {
    let key = unsafe { read_utf16z(name) };
    let upper = key.to_ascii_uppercase();
    let rt = WinRuntime::global();
    let vars = rt.env_vars.lock().unwrap();
    let Some((_, val)) = vars.iter().find(|(k, _)| k.to_ascii_uppercase() == upper) else {
        peb_teb::set_last_error(ERROR_ENVVAR_NOT_FOUND);
        return 0;
    };
    let need = val.encode_utf16().count();
    if (size as usize) <= need {
        peb_teb::set_last_error(ERROR_INSUFFICIENT_BUFFER);
        return (need + 1) as u32;
    }
    unsafe { write_utf16z(buf, size as usize, val) as u32 }
}

pub extern "win64" fn GetEnvironmentVariableA(name: *const u8, buf: *mut u8, size: u32) -> u32 {
    let key = unsafe { read_cstr(name) };
    let upper = key.to_ascii_uppercase();
    let rt = WinRuntime::global();
    let vars = rt.env_vars.lock().unwrap();
    let Some((_, val)) = vars.iter().find(|(k, _)| k.to_ascii_uppercase() == upper) else {
        peb_teb::set_last_error(ERROR_ENVVAR_NOT_FOUND);
        return 0;
    };
    if (size as usize) <= val.len() {
        peb_teb::set_last_error(ERROR_INSUFFICIENT_BUFFER);
        return (val.len() + 1) as u32;
    }
    unsafe { write_cstr(buf, size as usize, val) as u32 }
}

pub extern "win64" fn SetEnvironmentVariableW(name: *const u16, val: *const u16) -> i32 {
    let key = unsafe { read_utf16z(name) };
    let upper = key.to_ascii_uppercase();
    let mut vars = WinRuntime::global().env_vars.lock().unwrap();
    vars.retain(|(k, _)| k.to_ascii_uppercase() != upper);
    if !val.is_null() {
        vars.push((key, unsafe { read_utf16z(val) }));
    }
    1
}

pub extern "win64" fn GetEnvironmentStringsW() -> *mut u16 {
    let vars = WinRuntime::global().env_vars.lock().unwrap();
    let mut block: Vec<u16> = Vec::new();
    for (k, v) in vars.iter() {
        block.extend(format!("{k}={v}").encode_utf16());
        block.push(0);
    }
    block.push(0);
    let ptr = RtlAllocateHeap(0x10000, 0, block.len() * 2) as *mut u16;
    if !ptr.is_null() {
        unsafe { std::ptr::copy_nonoverlapping(block.as_ptr(), ptr, block.len()) };
    }
    ptr
}

pub extern "win64" fn FreeEnvironmentStringsW(ptr: *mut u16) -> i32 {
    RtlFreeHeap(0x10000, 0, ptr as *mut u8) as i32
}

pub extern "win64" fn GetCurrentDirectoryW(len: u32, buf: *mut u16) -> u32 {
    let cwd = WinRuntime::global().vfs.get_cwd();
    let needed = cwd.encode_utf16().count();
    if buf.is_null() || (len as usize) <= needed {
        return (needed + 1) as u32;
    }
    unsafe { write_utf16z(buf, len as usize, &cwd) as u32 }
}

pub extern "win64" fn GetCurrentDirectoryA(len: u32, buf: *mut u8) -> u32 {
    let cwd = WinRuntime::global().vfs.get_cwd();
    unsafe { write_cstr(buf, len as usize, &cwd) as u32 }
}

pub extern "win64" fn SetCurrentDirectoryW(path: *const u16) -> i32 {
    let s = unsafe { read_utf16z(path) };
    WinRuntime::global().vfs.set_cwd(&s);
    1
}

pub extern "win64" fn GetTempPathW(len: u32, buf: *mut u16) -> u32 {
    unsafe { write_utf16z(buf, len as usize, "C:\\Users\\obuntu\\AppData\\Local\\Temp\\") as u32 }
}

pub extern "win64" fn GetTempPathA(len: u32, buf: *mut u8) -> u32 {
    unsafe { write_cstr(buf, len as usize, "C:\\Users\\obuntu\\AppData\\Local\\Temp\\") as u32 }
}

pub extern "win64" fn GetSystemDirectoryW(buf: *mut u16, size: u32) -> u32 {
    unsafe { write_utf16z(buf, size as usize, "C:\\Windows\\System32") as u32 }
}
pub extern "win64" fn GetSystemDirectoryA(buf: *mut u8, size: u32) -> u32 {
    unsafe { write_cstr(buf, size as usize, "C:\\Windows\\System32") as u32 }
}
pub extern "win64" fn GetWindowsDirectoryW(buf: *mut u16, size: u32) -> u32 {
    unsafe { write_utf16z(buf, size as usize, "C:\\Windows") as u32 }
}
pub extern "win64" fn GetWindowsDirectoryA(buf: *mut u8, size: u32) -> u32 {
    unsafe { write_cstr(buf, size as usize, "C:\\Windows") as u32 }
}

pub extern "win64" fn WideCharToMultiByte(
    _cp: u32,
    _flags: u32,
    src: *const u16,
    src_len: i32,
    dst: *mut u8,
    dst_len: i32,
    _def: *const u8,
    _used_def: *mut i32,
) -> i32 {
    if src.is_null() {
        return 0;
    }
    let s = if src_len < 0 {
        let mut s = unsafe { read_utf16z(src) };
        s.push('\0');
        s
    } else {
        let units = unsafe { std::slice::from_raw_parts(src, src_len as usize) };
        String::from_utf16_lossy(units)
    };
    let bytes = s.as_bytes();
    if dst.is_null() || dst_len == 0 {
        return bytes.len() as i32;
    }
    let n = bytes.len().min(dst_len as usize);
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), dst, n) };
    n as i32
}

pub extern "win64" fn MultiByteToWideChar(
    _cp: u32,
    _flags: u32,
    src: *const u8,
    src_len: i32,
    dst: *mut u16,
    dst_len: i32,
) -> i32 {
    if src.is_null() {
        return 0;
    }
    let s = if src_len < 0 {
        let mut s = unsafe { read_cstr(src) };
        s.push('\0');
        s
    } else {
        let bytes = unsafe { std::slice::from_raw_parts(src, src_len as usize) };
        String::from_utf8_lossy(bytes).into_owned()
    };
    let units: Vec<u16> = s.encode_utf16().collect();
    if dst.is_null() || dst_len == 0 {
        return units.len() as i32;
    }
    let n = units.len().min(dst_len as usize);
    unsafe { std::ptr::copy_nonoverlapping(units.as_ptr(), dst, n) };
    n as i32
}

pub extern "win64" fn GetACP() -> u32 { 65001 } // UTF-8
pub extern "win64" fn lstrlenA(s: *const u8) -> i32 { unsafe { read_cstr(s).len() as i32 } }
pub extern "win64" fn lstrlenW(s: *const u16) -> i32 {
    if s.is_null() { return 0; }
    let mut n = 0;
    while unsafe { *s.add(n) } != 0 { n += 1; }
    n as i32
}
pub extern "win64" fn OutputDebugStringA(s: *const u8) {
    let msg = unsafe { read_cstr(s) };
    eprintln!("[OutputDebugString] {msg}");
}
pub extern "win64" fn OutputDebugStringW(s: *const u16) {
    let msg = unsafe { read_utf16z(s) };
    eprintln!("[OutputDebugString] {msg}");
}

pub extern "win64" fn AddVectoredExceptionHandler(first: u32, h: VectoredHandlerFn) -> usize {
    RtlAddVectoredExceptionHandler(first, h)
}
pub extern "win64" fn RemoveVectoredExceptionHandler(h: usize) -> u32 {
    RtlRemoveVectoredExceptionHandler(h)
}
pub extern "win64" fn SetUnhandledExceptionFilter(h: Option<VectoredHandlerFn>) -> Option<VectoredHandlerFn> {
    seh::set_unhandled_exception_filter(h)
}
std::arch::global_asm!(
    ".globl osmund_raise_exception_trampoline",
    "osmund_raise_exception_trampoline:",
    "mov r10, [rsp]",
    "lea r11, [rsp + 8]",
    "sub rsp, 0x508",
    "mov [rsp + 0x78], rax",
    "mov [rsp + 0x80], rcx",
    "mov [rsp + 0x88], rdx",
    "mov [rsp + 0x90], rbx",
    "mov [rsp + 0x98], r11",
    "mov [rsp + 0xA0], rbp",
    "mov [rsp + 0xA8], rsi",
    "mov [rsp + 0xB0], rdi",
    "mov [rsp + 0xB8], r8",
    "mov [rsp + 0xC0], r9",
    "mov [rsp + 0xD8], r12",
    "mov [rsp + 0xE0], r13",
    "mov [rsp + 0xE8], r14",
    "mov [rsp + 0xF0], r15",
    "sub r10, 1",
    "mov [rsp + 0xF8], r10",
    "mov rdi, rcx",
    "mov rsi, rdx",
    "mov rdx, r8",
    "mov rcx, r9",
    "mov r8, rsp",
    "call osmund_raise_exception_inner",
    "mov rbx, [rsp + 0x90]",
    "mov rbp, [rsp + 0xA0]",
    "mov rsi, [rsp + 0xA8]",
    "mov rdi, [rsp + 0xB0]",
    "mov r12, [rsp + 0xD8]",
    "mov r13, [rsp + 0xE0]",
    "mov r14, [rsp + 0xE8]",
    "mov r15, [rsp + 0xF0]",
    "add rsp, 0x508",
    "ret",
);

extern "win64" {
    #[link_name = "osmund_raise_exception_trampoline"]
    pub fn RaiseException(code: u32, flags: u32, nparams: u32, params: *const u64);
}

#[no_mangle]
extern "C" fn osmund_raise_exception_inner(
    code: u32,
    flags: u32,
    nparams: u32,
    params: *const u64,
    ctx_ptr: *mut Win64Context,
) {
    let ctx = unsafe { &mut *ctx_ptr };
    ctx.context_flags = 0x0010_000F;
    let orig_rip = ctx.rip;
    let mut rec = ExceptionRecord {
        exception_code: code,
        exception_flags: flags,
        exception_address: orig_rip,
        number_parameters: nparams.min(15),
        ..Default::default()
    };
    if !params.is_null() {
        for i in 0..rec.number_parameters as usize {
            rec.exception_information[i] = unsafe { *params.add(i) };
        }
    }
    if std::env::var_os("OSMUND_WIN_TRACE").is_some() || std::env::var_os("OBUNTU_WIN_TRACE").is_some() {
        eprintln!(
            "[osmund-win-aot] RaiseException code=0x{code:08x} flags=0x{flags:x} nparams={nparams} rip=0x{orig_rip:x} p0=0x{:x} p1=0x{:x} p2=0x{:x}",
            rec.exception_information[0], rec.exception_information[1], rec.exception_information[2]
        );
        if code == 0xE06D_7363 && rec.exception_information[1] > 0x10000 {
            let obj = rec.exception_information[1] as *const usize;
            let what_ptr = unsafe { *obj.add(1) };
            if what_ptr > 0x10000 && what_ptr < 0x7fff_ffff_ffff {
                let s = unsafe { read_cstr(what_ptr as *const u8) };
                if !s.is_empty() && s.len() < 512 && s.is_ascii() {
                    eprintln!("  C++ std::exception::what(): {s:?}");
                }
            }
        }
    }
    if seh::dispatch_exception(&mut rec, ctx) && ctx.rip != orig_rip {
        unsafe { seh::restore_context(ctx) };
    }
}

pub extern "win64" fn FormatMessageW(
    flags: u32,
    _src: *const c_void,
    msg_id: u32,
    _lang: u32,
    buf: *mut u16,
    size: u32,
    _args: *mut c_void,
) -> u32 {
    if buf.is_null() { return 0; }
    let msg = format!("Windows status/error 0x{msg_id:08x}\r\n");
    if (flags & 0x0100) != 0 {
        // FORMAT_MESSAGE_ALLOCATE_BUFFER: `buf` is a pointer to `LPWSTR`
        let units: Vec<u16> = msg.encode_utf16().chain(std::iter::once(0)).collect();
        let alloc = RtlAllocateHeap(0x10000, 0x08, units.len() * 2) as *mut u16;
        if alloc.is_null() { return 0; }
        unsafe {
            std::ptr::copy_nonoverlapping(units.as_ptr(), alloc, units.len());
            *(buf as *mut *mut u16) = alloc;
        }
        (units.len() - 1) as u32
    } else {
        unsafe { write_utf16z(buf, size as usize, &msg) as u32 }
    }
}

pub extern "win64" fn FormatMessageA(
    flags: u32,
    _src: *const c_void,
    msg_id: u32,
    _lang: u32,
    buf: *mut u8,
    size: u32,
    _args: *mut c_void,
) -> u32 {
    if buf.is_null() { return 0; }
    let msg = format!("Windows status/error 0x{msg_id:08x}\r\n");
    if (flags & 0x0100) != 0 {
        let mut bytes = msg.into_bytes();
        bytes.push(0);
        let alloc = RtlAllocateHeap(0x10000, 0x08, bytes.len());
        if alloc.is_null() { return 0; }
        unsafe {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), alloc, bytes.len());
            *(buf as *mut *mut u8) = alloc;
        }
        (bytes.len() - 1) as u32
    } else {
        unsafe { write_cstr(buf, size as usize, &msg) as u32 }
    }
}

pub extern "win64" fn SetHandleInformation(_h: usize, _mask: u32, _flags: u32) -> i32 { 1 }
pub extern "win64" fn GetFullPathNameW(name: *const u16, len: u32, buf: *mut u16, file_part: *mut *mut u16) -> u32 {
    let s = unsafe { read_utf16z(name) };
    let host = WinRuntime::global().vfs.resolve_to_host(&s);
    let win = WinRuntime::global().vfs.host_to_win(&host);
    let needed = win.encode_utf16().count();
    if buf.is_null() || (len as usize) <= needed {
        return (needed + 1) as u32;
    }
    let written = unsafe { write_utf16z(buf, len as usize, &win) };
    if !file_part.is_null() {
        if let Some(pos) = win.rfind('\\') {
            let u16_off = win[..pos + 1].encode_utf16().count();
            unsafe { *file_part = buf.add(u16_off) };
        } else {
            unsafe { *file_part = buf };
        }
    }
    written as u32
}

pub extern "win64" fn GetStdErrorAccessDenied() -> u32 { ERROR_ACCESS_DENIED }

pub fn register_symbols(reg: &SymbolRegistry) {
    let syms: &[(&str, usize)] = &[
        ("GetCurrentProcess", GetCurrentProcess as *const () as usize),
        ("GetCurrentProcessId", GetCurrentProcessId as *const () as usize),
        ("GetCurrentThread", GetCurrentThread as *const () as usize),
        ("GetCurrentThreadId", GetCurrentThreadId as *const () as usize),
        ("ExitProcess", ExitProcess as *const () as usize),
        ("TerminateProcess", TerminateProcess as *const () as usize),
        ("GetLastError", GetLastError as *const () as usize),
        ("SetLastError", SetLastError as *const () as usize),
        ("GetCommandLineA", GetCommandLineA as *const () as usize),
        ("GetCommandLineW", GetCommandLineW as *const () as usize),
        ("GetStartupInfoA", GetStartupInfoA as *const () as usize),
        ("GetStartupInfoW", GetStartupInfoW as *const () as usize),
        ("GetModuleHandleA", GetModuleHandleA as *const () as usize),
        ("GetModuleHandleW", GetModuleHandleW as *const () as usize),
        ("GetModuleHandleExW", GetModuleHandleExW as *const () as usize),
        ("GetModuleFileNameA", GetModuleFileNameA as *const () as usize),
        ("GetModuleFileNameW", GetModuleFileNameW as *const () as usize),
        ("LoadLibraryA", LoadLibraryA as *const () as usize),
        ("LoadLibraryW", LoadLibraryW as *const () as usize),
        ("LoadLibraryExA", LoadLibraryExA as *const () as usize),
        ("LoadLibraryExW", LoadLibraryExW as *const () as usize),
        ("FreeLibrary", FreeLibrary as *const () as usize),
        ("GetProcAddress", GetProcAddress as *const () as usize),
        ("VirtualAlloc", VirtualAlloc as *const () as usize),
        ("VirtualFree", VirtualFree as *const () as usize),
        ("VirtualProtect", VirtualProtect as *const () as usize),
        ("VirtualQuery", VirtualQuery as *const () as usize),
        ("GetProcessHeap", GetProcessHeap as *const () as usize),
        ("HeapCreate", HeapCreate as *const () as usize),
        ("HeapDestroy", HeapDestroy as *const () as usize),
        ("HeapAlloc", HeapAlloc as *const () as usize),
        ("HeapReAlloc", HeapReAlloc as *const () as usize),
        ("HeapFree", HeapFree as *const () as usize),
        ("HeapSize", HeapSize as *const () as usize),
        ("GlobalAlloc", GlobalAlloc as *const () as usize),
        ("GlobalFree", GlobalFree as *const () as usize),
        ("GlobalLock", GlobalLock as *const () as usize),
        ("GlobalUnlock", GlobalUnlock as *const () as usize),
        ("LocalAlloc", LocalAlloc as *const () as usize),
        ("LocalFree", LocalFree as *const () as usize),
        ("GetStdHandle", GetStdHandle as *const () as usize),
        ("GetFileType", GetFileType as *const () as usize),
        ("GetConsoleMode", GetConsoleMode as *const () as usize),
        ("SetConsoleMode", SetConsoleMode as *const () as usize),
        ("WriteConsoleA", WriteConsoleA as *const () as usize),
        ("WriteConsoleW", WriteConsoleW as *const () as usize),
        ("CreateFileA", CreateFileA as *const () as usize),
        ("CreateFileW", CreateFileW as *const () as usize),
        ("ReadFile", ReadFile as *const () as usize),
        ("WriteFile", WriteFile as *const () as usize),
        ("CloseHandle", CloseHandle as *const () as usize),
        ("FlushFileBuffers", FlushFileBuffers as *const () as usize),
        ("SetFilePointer", SetFilePointer as *const () as usize),
        ("SetFilePointerEx", SetFilePointerEx as *const () as usize),
        ("GetFileSize", GetFileSize as *const () as usize),
        ("GetFileSizeEx", GetFileSizeEx as *const () as usize),
        ("GetFileAttributesA", GetFileAttributesA as *const () as usize),
        ("GetFileAttributesW", GetFileAttributesW as *const () as usize),
        ("CreateDirectoryA", CreateDirectoryA as *const () as usize),
        ("CreateDirectoryW", CreateDirectoryW as *const () as usize),
        ("DeleteFileA", DeleteFileA as *const () as usize),
        ("DeleteFileW", DeleteFileW as *const () as usize),
        ("RemoveDirectoryW", RemoveDirectoryW as *const () as usize),
        ("FindFirstFileW", FindFirstFileW as *const () as usize),
        ("FindNextFileW", FindNextFileW as *const () as usize),
        ("FindClose", FindClose as *const () as usize),
        ("CreateFileMappingW", CreateFileMappingW as *const () as usize),
        ("CreateFileMappingA", CreateFileMappingA as *const () as usize),
        ("MapViewOfFile", MapViewOfFile as *const () as usize),
        ("UnmapViewOfFile", UnmapViewOfFile as *const () as usize),
        ("CreateThread", CreateThread as *const () as usize),
        ("GetExitCodeThread", GetExitCodeThread as *const () as usize),
        ("Sleep", Sleep as *const () as usize),
        ("SleepEx", SleepEx as *const () as usize),
        ("SwitchToThread", SwitchToThread as *const () as usize),
        ("CreateEventA", CreateEventA as *const () as usize),
        ("CreateEventW", CreateEventW as *const () as usize),
        ("SetEvent", SetEvent as *const () as usize),
        ("ResetEvent", ResetEvent as *const () as usize),
        ("CreateMutexA", CreateMutexA as *const () as usize),
        ("CreateMutexW", CreateMutexW as *const () as usize),
        ("ReleaseMutex", ReleaseMutex as *const () as usize),
        ("CreateSemaphoreA", CreateSemaphoreA as *const () as usize),
        ("CreateSemaphoreW", CreateSemaphoreW as *const () as usize),
        ("ReleaseSemaphore", ReleaseSemaphore as *const () as usize),
        ("WaitForSingleObject", WaitForSingleObject as *const () as usize),
        ("WaitForMultipleObjects", WaitForMultipleObjects as *const () as usize),
        ("GetDriveTypeW", GetDriveTypeW as *const () as usize),
        ("GetDriveTypeA", GetDriveTypeA as *const () as usize),
        ("CreateIoCompletionPort", CreateIoCompletionPort as *const () as usize),
        ("PostQueuedCompletionStatus", PostQueuedCompletionStatus as *const () as usize),
        ("GetQueuedCompletionStatus", GetQueuedCompletionStatus as *const () as usize),
        ("InitializeCriticalSection", InitializeCriticalSection as *const () as usize),
        ("InitializeCriticalSectionAndSpinCount", InitializeCriticalSectionAndSpinCount as *const () as usize),
        ("InitializeCriticalSectionEx", InitializeCriticalSectionEx as *const () as usize),
        ("EnterCriticalSection", EnterCriticalSection as *const () as usize),
        ("TryEnterCriticalSection", TryEnterCriticalSection as *const () as usize),
        ("LeaveCriticalSection", LeaveCriticalSection as *const () as usize),
        ("DeleteCriticalSection", DeleteCriticalSection as *const () as usize),
        ("InitializeSRWLock", RtlInitializeSRWLock as *const () as usize),
        ("AcquireSRWLockExclusive", RtlAcquireSRWLockExclusive as *const () as usize),
        ("ReleaseSRWLockExclusive", RtlReleaseSRWLockExclusive as *const () as usize),
        ("AcquireSRWLockShared", RtlAcquireSRWLockShared as *const () as usize),
        ("ReleaseSRWLockShared", RtlReleaseSRWLockShared as *const () as usize),
        ("TryAcquireSRWLockExclusive", obuntu_win_ntdll::RtlTryAcquireSRWLockExclusive as *const () as usize),
        ("TryAcquireSRWLockShared", obuntu_win_ntdll::RtlTryAcquireSRWLockShared as *const () as usize),
        ("InitializeConditionVariable", RtlInitializeConditionVariable as *const () as usize),
        ("WakeConditionVariable", RtlWakeConditionVariable as *const () as usize),
        ("WakeAllConditionVariable", RtlWakeAllConditionVariable as *const () as usize),
        ("SleepConditionVariableCS", RtlSleepConditionVariableCS as *const () as usize),
        ("SleepConditionVariableSRW", RtlSleepConditionVariableSRW as *const () as usize),
        ("InitOnceExecuteOnce", InitOnceExecuteOnce as *const () as usize),
        ("TlsAlloc", TlsAlloc as *const () as usize),
        ("TlsFree", TlsFree as *const () as usize),
        ("TlsGetValue", TlsGetValue as *const () as usize),
        ("TlsSetValue", TlsSetValue as *const () as usize),
        ("FlsAlloc", FlsAlloc as *const () as usize),
        ("FlsFree", FlsFree as *const () as usize),
        ("FlsGetValue", FlsGetValue as *const () as usize),
        ("FlsSetValue", FlsSetValue as *const () as usize),
        ("GetSystemInfo", GetSystemInfo as *const () as usize),
        ("GetNativeSystemInfo", GetSystemInfo as *const () as usize),
        ("GetVersionExW", GetVersionExW as *const () as usize),
        ("QueryPerformanceCounter", QueryPerformanceCounter as *const () as usize),
        ("QueryPerformanceFrequency", QueryPerformanceFrequency as *const () as usize),
        ("GetTickCount", GetTickCount as *const () as usize),
        ("GetTickCount64", GetTickCount64 as *const () as usize),
        ("GetSystemTimeAsFileTime", GetSystemTimeAsFileTime as *const () as usize),
        ("GetSystemTimePreciseAsFileTime", GetSystemTimeAsFileTime as *const () as usize),
        ("GetSystemTime", GetSystemTime as *const () as usize),
        ("GetLocalTime", GetLocalTime as *const () as usize),
        ("IsDebuggerPresent", IsDebuggerPresent as *const () as usize),
        ("IsProcessorFeaturePresent", IsProcessorFeaturePresent as *const () as usize),
        ("EncodePointer", EncodePointer as *const () as usize),
        ("DecodePointer", DecodePointer as *const () as usize),
        ("GetEnvironmentVariableA", GetEnvironmentVariableA as *const () as usize),
        ("GetEnvironmentVariableW", GetEnvironmentVariableW as *const () as usize),
        ("SetEnvironmentVariableW", SetEnvironmentVariableW as *const () as usize),
        ("GetEnvironmentStringsW", GetEnvironmentStringsW as *const () as usize),
        ("FreeEnvironmentStringsW", FreeEnvironmentStringsW as *const () as usize),
        ("GetCurrentDirectoryA", GetCurrentDirectoryA as *const () as usize),
        ("GetCurrentDirectoryW", GetCurrentDirectoryW as *const () as usize),
        ("SetCurrentDirectoryW", SetCurrentDirectoryW as *const () as usize),
        ("GetTempPathA", GetTempPathA as *const () as usize),
        ("GetTempPathW", GetTempPathW as *const () as usize),
        ("GetSystemDirectoryA", GetSystemDirectoryA as *const () as usize),
        ("GetSystemDirectoryW", GetSystemDirectoryW as *const () as usize),
        ("GetWindowsDirectoryA", GetWindowsDirectoryA as *const () as usize),
        ("GetWindowsDirectoryW", GetWindowsDirectoryW as *const () as usize),
        ("WideCharToMultiByte", WideCharToMultiByte as *const () as usize),
        ("MultiByteToWideChar", MultiByteToWideChar as *const () as usize),
        ("GetACP", GetACP as *const () as usize),
        ("lstrlenA", lstrlenA as *const () as usize),
        ("lstrlenW", lstrlenW as *const () as usize),
        ("OutputDebugStringA", OutputDebugStringA as *const () as usize),
        ("OutputDebugStringW", OutputDebugStringW as *const () as usize),
        ("AddVectoredExceptionHandler", AddVectoredExceptionHandler as *const () as usize),
        ("RemoveVectoredExceptionHandler", RemoveVectoredExceptionHandler as *const () as usize),
        ("SetUnhandledExceptionFilter", SetUnhandledExceptionFilter as *const () as usize),
        ("RaiseException", RaiseException as *const () as usize),
        ("FormatMessageW", FormatMessageW as *const () as usize),
        ("FormatMessageA", FormatMessageA as *const () as usize),
        ("SetHandleInformation", SetHandleInformation as *const () as usize),
        ("GetFullPathNameW", GetFullPathNameW as *const () as usize),
    ];
    reg.register_many("kernel32.dll", syms);
    reg.register_many("kernelbase.dll", syms);
}

}
pub use __win_abi_impl::*;
