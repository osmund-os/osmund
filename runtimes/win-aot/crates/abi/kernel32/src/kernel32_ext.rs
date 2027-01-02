//! Extended `kernel32.dll` / `kernelbase.dll`, `bcryptprimitives.dll`, `userenv.dll`,
//! and `oleaut32.dll` implementations needed by real-world Rust MSVC, C++ MSVC, and
//! MinGW Windows binaries (`7z`, `rg`, `fd`, `jq`, `sqlite3`, `putty`, `notepad++`, `SumatraPDF`).

#[obuntu_win_abi_macro::win_abi_mod]
mod __win_abi_impl {
use crate::kernel32_impl::{FileTime, SystemTime};
use obuntu_win_ntdll::{RtlAllocateHeap, RtlFreeHeap};
use obuntu_win_platform::host_security::OpenSsl3;
use obuntu_win_platform::{OsPlatform, HOST_PLATFORM};
use obuntu_win_runtime::apiset::SymbolRegistry;
use obuntu_win_runtime::handles::{KernelObject, WAIT_OBJECT_0};
use obuntu_win_runtime::peb_teb;
use obuntu_win_runtime::vfs::{read_cstr, read_utf16z, write_cstr, write_utf16z};
use obuntu_win_runtime::WinRuntime;
use std::ffi::c_void;
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
use std::sync::atomic::{AtomicU64, Ordering};

#[inline]
fn meta_ctime_secs(m: &std::fs::Metadata) -> i64 {
    #[cfg(unix)]
    { m.ctime() }
    #[cfg(not(unix))]
    {
        m.created()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0)
    }
}

#[inline]
fn meta_atime_secs(m: &std::fs::Metadata) -> i64 {
    #[cfg(unix)]
    { m.atime() }
    #[cfg(not(unix))]
    {
        m.accessed()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0)
    }
}

#[inline]
fn meta_mtime_secs(m: &std::fs::Metadata) -> i64 {
    #[cfg(unix)]
    { m.mtime() }
    #[cfg(not(unix))]
    {
        m.modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0)
    }
}

#[inline]
fn meta_nlink(m: &std::fs::Metadata) -> u32 {
    #[cfg(unix)]
    { m.nlink() as u32 }
    #[cfg(not(unix))]
    { let _ = m; 1 }
}

#[inline]
fn meta_ino(m: &std::fs::Metadata) -> u64 {
    #[cfg(unix)]
    { m.ino() }
    #[cfg(not(unix))]
    { let _ = m; 1 }
}

#[repr(C)]
pub struct ConsoleScreenBufferInfo {
    pub dw_size: [i16; 2],
    pub dw_cursor_position: [i16; 2],
    pub w_attributes: u16,
    pub sr_window: [i16; 4],
    pub dw_maximum_window_size: [i16; 2],
}

#[repr(C)]
pub struct ByHandleFileInformation {
    pub dw_file_attributes: u32,
    pub ft_creation_time: FileTime,
    pub ft_last_access_time: FileTime,
    pub ft_last_write_time: FileTime,
    pub dw_volume_serial_number: u32,
    pub n_file_size_high: u32,
    pub n_file_size_low: u32,
    pub n_number_of_links: u32,
    pub n_file_index_high: u32,
    pub n_file_index_low: u32,
}

#[repr(C)]
pub struct Win32FileAttributeData {
    pub dw_file_attributes: u32,
    pub ft_creation_time: FileTime,
    pub ft_last_access_time: FileTime,
    pub ft_last_write_time: FileTime,
    pub n_file_size_high: u32,
    pub n_file_size_low: u32,
}

#[repr(C)]
pub struct MemoryStatusEx {
    pub dw_length: u32,
    pub dw_memory_load: u32,
    pub ull_total_phys: u64,
    pub ull_avail_phys: u64,
    pub ull_total_page_file: u64,
    pub ull_avail_page_file: u64,
    pub ull_total_virtual: u64,
    pub ull_avail_virtual: u64,
    pub ull_avail_extended_virtual: u64,
}

#[repr(C)]
pub struct CpInfo {
    pub max_char_size: u32,
    pub default_char: [u8; 2],
    pub lead_byte: [u8; 12],
}

#[repr(C)]
pub struct TimeZoneInformation {
    pub bias: i32,
    pub standard_name: [u16; 32],
    pub standard_date: SystemTime,
    pub standard_bias: i32,
    pub daylight_name: [u16; 32],
    pub daylight_date: SystemTime,
    pub daylight_bias: i32,
}

fn unix_secs_to_filetime(secs: i64) -> FileTime {
    let ft = (secs.max(0) as u64 + 11_644_473_600).saturating_mul(10_000_000);
    FileTime {
        low_date_time: (ft & 0xFFFF_FFFF) as u32,
        high_date_time: (ft >> 32) as u32,
    }
}

// ---------- Code Pages, Strings, Locale ----------

pub extern "win64" fn IsValidCodePage(cp: u32) -> i32 {
    match cp {
        0 | 437 | 850 | 1252 | 65000 | 65001 => 1,
        _ => 1,
    }
}

pub extern "win64" fn GetOEMCP() -> u32 { 65001 }
pub extern "win64" fn GetConsoleOutputCP() -> u32 { 65001 }
pub extern "win64" fn GetConsoleCP() -> u32 { 65001 }
pub extern "win64" fn AreFileApisANSI() -> i32 { 1 }
pub extern "win64" fn SetFileApisToOEM() {}
pub extern "win64" fn SetFileApisToANSI() {}
pub extern "win64" fn IsDBCSLeadByte(_ch: u8) -> i32 { 0 }
pub extern "win64" fn IsDBCSLeadByteEx(_cp: u32, _ch: u8) -> i32 { 0 }

pub extern "win64" fn GetCPInfo(_cp: u32, info: *mut CpInfo) -> i32 {
    if info.is_null() { return 0; }
    unsafe {
        std::ptr::write_bytes(info as *mut u8, 0, std::mem::size_of::<CpInfo>());
        (*info).max_char_size = 1;
        (*info).default_char[0] = b'?';
    }
    1
}

pub extern "win64" fn GetStringTypeW(info_type: u32, src: *const u16, count: i32, out: *mut u16) -> i32 {
    if src.is_null() || out.is_null() { return 0; }
    let len = if count < 0 {
        let mut n = 0;
        while unsafe { *src.add(n) } != 0 { n += 1; }
        n + 1
    } else {
        count as usize
    };
    for i in 0..len {
        let ch = char::from_u32(unsafe { *src.add(i) } as u32).unwrap_or('\0');
        let mut mask = 0u16;
        if info_type == 1 {
            if ch.is_ascii_uppercase() { mask |= 0x0001 | 0x0100; }
            if ch.is_ascii_lowercase() { mask |= 0x0002 | 0x0100; }
            if ch.is_ascii_digit() { mask |= 0x0004 | 0x0080; }
            if ch.is_ascii_whitespace() { mask |= 0x0008; }
            if ch.is_ascii_punctuation() { mask |= 0x0010; }
            if ch.is_ascii_control() { mask |= 0x0020; }
            if ch == ' ' || ch == '\t' { mask |= 0x0040; }
            if ch.is_ascii_hexdigit() { mask |= 0x0080; }
        }
        unsafe { *out.add(i) = mask };
    }
    1
}

pub extern "win64" fn CompareStringOrdinal(
    s1: *const u16,
    c1: i32,
    s2: *const u16,
    c2: i32,
    ignore_case: i32,
) -> i32 {
    let a = read_u16_slice_or_z(s1, c1);
    let b = read_u16_slice_or_z(s2, c2);
    let ord = if ignore_case != 0 {
        a.to_ascii_lowercase().cmp(&b.to_ascii_lowercase())
    } else {
        a.cmp(&b)
    };
    match ord {
        std::cmp::Ordering::Less => 1,    // CSTR_LESS_THAN
        std::cmp::Ordering::Equal => 2,   // CSTR_EQUAL
        std::cmp::Ordering::Greater => 3, // CSTR_GREATER_THAN
    }
}

pub extern "win64" fn CompareStringW(
    _locale: u32,
    flags: u32,
    s1: *const u16,
    c1: i32,
    s2: *const u16,
    c2: i32,
) -> i32 {
    CompareStringOrdinal(s1, c1, s2, c2, if (flags & 1) != 0 { 1 } else { 0 })
}

pub extern "win64" fn LCMapStringW(
    _locale: u32,
    flags: u32,
    src: *const u16,
    cch_src: i32,
    dst: *mut u16,
    cch_dst: i32,
) -> i32 {
    let s = read_u16_slice_or_z(src, cch_src);
    let mapped = if (flags & 0x0100) != 0 {
        s.to_lowercase()
    } else if (flags & 0x0200) != 0 {
        s.to_uppercase()
    } else {
        s
    };
    let units: Vec<u16> = mapped.encode_utf16().collect();
    if dst.is_null() || cch_dst == 0 {
        return (units.len() + 1) as i32;
    }
    let n = units.len().min(cch_dst as usize);
    unsafe { std::ptr::copy_nonoverlapping(units.as_ptr(), dst, n) };
    if n < cch_dst as usize { unsafe { *dst.add(n) = 0 }; }
    n as i32
}

pub extern "win64" fn LCMapStringEx(
    _locale: *const u16,
    flags: u32,
    src: *const u16,
    cch_src: i32,
    dst: *mut u16,
    cch_dst: i32,
    _ver: *mut c_void,
    _res: *mut c_void,
    _sort: usize,
) -> i32 {
    LCMapStringW(0, flags, src, cch_src, dst, cch_dst)
}

fn read_u16_slice_or_z(p: *const u16, len: i32) -> String {
    if p.is_null() { return String::new(); }
    if len < 0 {
        unsafe { read_utf16z(p) }
    } else {
        let sl = unsafe { std::slice::from_raw_parts(p, len as usize) };
        String::from_utf16_lossy(sl)
    }
}

pub extern "win64" fn lstrcpyW(dst: *mut u16, src: *const u16) -> *mut u16 {
    if !dst.is_null() && !src.is_null() {
        let s = unsafe { read_utf16z(src) };
        unsafe { write_utf16z(dst, s.encode_utf16().count() + 1, &s) };
    }
    dst
}
pub extern "win64" fn lstrcpyA(dst: *mut u8, src: *const u8) -> *mut u8 {
    if !dst.is_null() && !src.is_null() {
        let s = unsafe { read_cstr(src) };
        unsafe { write_cstr(dst, s.len() + 1, &s) };
    }
    dst
}
pub extern "win64" fn lstrcpynA(dst: *mut u8, src: *const u8, max: i32) -> *mut u8 {
    if !dst.is_null() && !src.is_null() && max > 0 {
        let s = unsafe { read_cstr(src) };
        unsafe { write_cstr(dst, max as usize, &s) };
    }
    dst
}
pub extern "win64" fn lstrcpynW(dst: *mut u16, src: *const u16, max: i32) -> *mut u16 {
    if !dst.is_null() && !src.is_null() && max > 0 {
        let s = unsafe { read_utf16z(src) };
        unsafe { write_utf16z(dst, max as usize, &s) };
    }
    dst
}
pub extern "win64" fn lstrcmpW(a: *const u16, b: *const u16) -> i32 {
    let sa = unsafe { read_utf16z(a) };
    let sb = unsafe { read_utf16z(b) };
    match sa.cmp(&sb) {
        std::cmp::Ordering::Less => -1,
        std::cmp::Ordering::Equal => 0,
        std::cmp::Ordering::Greater => 1,
    }
}
pub extern "win64" fn lstrcmpiW(a: *const u16, b: *const u16) -> i32 {
    let sa = unsafe { read_utf16z(a) }.to_ascii_lowercase();
    let sb = unsafe { read_utf16z(b) }.to_ascii_lowercase();
    match sa.cmp(&sb) {
        std::cmp::Ordering::Less => -1,
        std::cmp::Ordering::Equal => 0,
        std::cmp::Ordering::Greater => 1,
    }
}
pub extern "win64" fn lstrcatW(dst: *mut u16, src: *const u16) -> *mut u16 {
    if !dst.is_null() && !src.is_null() {
        let mut s = unsafe { read_utf16z(dst) };
        s.push_str(&unsafe { read_utf16z(src) });
        unsafe { write_utf16z(dst, s.encode_utf16().count() + 1, &s) };
    }
    dst
}
pub extern "win64" fn MulDiv(n: i32, num: i32, den: i32) -> i32 {
    if den == 0 { return -1; }
    let prod = (n as i64) * (num as i64);
    let half = (den as i64).abs() / 2;
    let adj = if (prod >= 0) == (den >= 0) { prod + half } else { prod - half };
    (adj / (den as i64)) as i32
}

// ---------- Thread / Stack / SList / Unwind / Handles ----------

pub extern "win64" fn WaitOnAddress(
    addr: *const u8,
    compare: *const u8,
    size: usize,
    timeout_ms: u32,
) -> i32 {
    if addr.is_null() || compare.is_null() {
        peb_teb::set_last_error(87);
        return 0;
    }
    let matches = |a: *const u8, b: *const u8, sz: usize| -> bool {
        let sa = unsafe { std::slice::from_raw_parts(a, sz) };
        let sb = unsafe { std::slice::from_raw_parts(b, sz) };
        sa == sb
    };
    if !matches(addr, compare, size) {
        return 1;
    }
    let deadline = if timeout_ms == u32::MAX {
        None
    } else {
        Some(std::time::Instant::now() + std::time::Duration::from_millis(timeout_ms as u64))
    };
    // Backed directly by Linux futex on the aligned 32-bit word containing `addr`
    let aligned = ((addr as usize) & !3) as *const u32;
    loop {
        let cur_word = unsafe { std::ptr::read_volatile(aligned) };
        if !matches(addr, compare, size) {
            return 1;
        }
        let slice_ms = match deadline {
            None => None, // Infinite kernel futex sleep (zero 5ms polling wakeups!)
            Some(dl) => {
                let now = std::time::Instant::now();
                if now >= dl {
                    peb_teb::set_last_error(1460); // ERROR_TIMEOUT
                    return 0;
                }
                Some(((dl - now).as_millis() as u32).max(1))
            }
        };
        HOST_PLATFORM.futex_wait(aligned, cur_word, slice_ms);
    }
}

pub extern "win64" fn WakeByAddressSingle(addr: *const u8) {
    if !addr.is_null() {
        let aligned = ((addr as usize) & !3) as *const u32;
        HOST_PLATFORM.futex_wake(aligned, 1);
    }
}

pub extern "win64" fn WakeByAddressAll(addr: *const u8) {
    if !addr.is_null() {
        let aligned = ((addr as usize) & !3) as *const u32;
        HOST_PLATFORM.futex_wake(aligned, u32::MAX);
    }
}

pub extern "win64" fn InitializeSListHead(head: *mut [u64; 2]) {
    if !head.is_null() {
        unsafe {
            (*head)[0] = 0;
            (*head)[1] = 0;
        }
    }
}

pub extern "win64" fn SetThreadStackGuarantee(stack_bytes: *mut u32) -> i32 {
    if !stack_bytes.is_null() {
        let cur = unsafe { *stack_bytes };
        unsafe { *stack_bytes = cur.max(16384) };
    }
    1
}

pub extern "win64" fn RtlPcToFileHeader(pc: usize, base_out: *mut usize) -> usize {
    let rt = WinRuntime::global();
    let loader = rt.loader.lock().unwrap();
    for m in loader.all_modules() {
        if pc >= m.base && pc < m.base + m.size_of_image {
            if !base_out.is_null() { unsafe { *base_out = m.base }; }
            return m.base;
        }
    }
    if !base_out.is_null() { unsafe { *base_out = 0 }; }
    0
}

pub extern "win64" fn RtlVirtualUnwind(
    htype: u32,
    base: usize,
    pc: usize,
    rf: *const c_void,
    ctx: *mut c_void,
    hdata: *mut *mut c_void,
    frame: *mut usize,
    ctx_ptrs: *mut c_void,
) -> usize {
    obuntu_win_ntdll::RtlVirtualUnwind(
        htype,
        base as u64,
        pc as u64,
        rf as *const _,
        ctx as *mut _,
        hdata,
        frame as *mut u64,
        ctx_ptrs,
    )
}

pub extern "win64" fn UnhandledExceptionFilter(_ep: *mut c_void) -> i32 { 1 }
pub extern "win64" fn DebugBreak() {}
pub extern "win64" fn ExitThread(_code: u32) {
    // Let thread finish cleanly
}
pub extern "win64" fn ResumeThread(_h: usize) -> u32 { 0 }
pub extern "win64" fn SuspendThread(_h: usize) -> u32 { 0 }
pub extern "win64" fn GetThreadPriority(_h: usize) -> i32 { 0 }
pub extern "win64" fn SetThreadPriority(_h: usize, _p: i32) -> i32 { 1 }
pub extern "win64" fn FindFirstChangeNotificationW(
    _path: *const u16,
    _watch_subtree: i32,
    _filter: u32,
) -> usize {
    let ev = obuntu_win_runtime::handles::WaitableSignal::new_event(true, false);
    WinRuntime::global().handles.insert(obuntu_win_runtime::handles::KernelObject::Signal(ev))
}
pub extern "win64" fn FindFirstChangeNotificationA(
    _path: *const u8,
    watch_subtree: i32,
    filter: u32,
) -> usize {
    FindFirstChangeNotificationW(std::ptr::null(), watch_subtree, filter)
}
pub extern "win64" fn FindNextChangeNotification(_h: usize) -> i32 { 1 }
pub extern "win64" fn FindCloseChangeNotification(h: usize) -> i32 {
    if WinRuntime::global().handles.close(h) { 1 } else { 0 }
}

struct ThreadpoolWorkItem {
    cb: usize,
    ctx: usize,
    done: std::sync::Arc<obuntu_win_runtime::handles::WaitableSignal>,
}

static TP_WORKS: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<usize, ThreadpoolWorkItem>>> =
    std::sync::OnceLock::new();
static NEXT_TP_WORK: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0x7900_0001);

pub extern "win64" fn CreateThreadpoolWork(cb: usize, ctx: usize, _env: *mut c_void) -> usize {
    let id = NEXT_TP_WORK.fetch_add(4, Ordering::Relaxed);
    let item = ThreadpoolWorkItem {
        cb,
        ctx,
        done: obuntu_win_runtime::handles::WaitableSignal::new_event(true, true),
    };
    TP_WORKS.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new())).lock().unwrap().insert(id, item);
    id
}

pub extern "win64" fn SubmitThreadpoolWork(work: usize) {
    let item_opt = TP_WORKS
        .get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
        .lock()
        .unwrap()
        .get(&work)
        .map(|w| (w.cb, w.ctx, w.done.clone()));
    if let Some((cb, ctx, done)) = item_opt {
        if cb == 0 { return; }
        let _ = done.reset_event();
        let rt = WinRuntime::global();
        let peb_addr = rt.peb_addr();
        let pid = rt.pid;
        std::thread::spawn(move || {
            let _ = obuntu_win_runtime::peb_teb::init_thread_teb(peb_addr, pid);
            let f: extern "win64" fn(usize, usize, usize) = unsafe { std::mem::transmute(cb) };
            f(0, ctx, work);
            let _ = done.set_event();
        });
    }
}

pub extern "win64" fn WaitForThreadpoolWorkCallbacks(work: usize, _cancel: i32) {
    let done = TP_WORKS
        .get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
        .lock()
        .unwrap()
        .get(&work)
        .map(|w| w.done.clone());
    if let Some(d) = done {
        let _ = d.wait(obuntu_win_runtime::peb_teb::current_tid(), 10_000);
    }
}

pub extern "win64" fn CloseThreadpoolWork(work: usize) {
    if let Some(m) = TP_WORKS.get() {
        m.lock().unwrap().remove(&work);
    }
}

pub extern "win64" fn WaitForSingleObjectEx(h: usize, ms: u32, _alert: i32) -> u32 {
    crate::kernel32_impl::WaitForSingleObject(h, ms)
}
pub extern "win64" fn OpenEventW(_acc: u32, _inh: i32, _name: *const u16) -> usize { 0 }
pub extern "win64" fn OpenFileMappingW(_acc: u32, _inh: i32, _name: *const u16) -> usize { 0 }

pub extern "win64" fn DuplicateHandle(
    _src_proc: usize,
    src_h: usize,
    _dst_proc: usize,
    dst_h: *mut usize,
    _acc: u32,
    _inh: i32,
    _opts: u32,
) -> i32 {
    if dst_h.is_null() { return 0; }
    let rt = WinRuntime::global();
    if let Some(obj) = rt.handles.get(src_h) {
        let new_h = rt.handles.insert(obj);
        unsafe { *dst_h = new_h };
        1
    } else {
        unsafe { *dst_h = src_h };
        1
    }
}

pub extern "win64" fn GetHandleInformation(_h: usize, flags: *mut u32) -> i32 {
    if !flags.is_null() { unsafe { *flags = 0 }; }
    1
}

pub extern "win64" fn SetStdHandle(_which: u32, _h: usize) -> i32 { 1 }

// ---------- Console ----------

pub extern "win64" fn GetConsoleScreenBufferInfo(_h: usize, info: *mut ConsoleScreenBufferInfo) -> i32 {
    if info.is_null() { return 0; }
    unsafe {
        *info = ConsoleScreenBufferInfo {
            dw_size: [120, 40],
            dw_cursor_position: [0, 0],
            w_attributes: 7,
            sr_window: [0, 0, 119, 39],
            dw_maximum_window_size: [120, 40],
        };
    }
    1
}

pub extern "win64" fn SetConsoleCtrlHandler(_handler: usize, _add: i32) -> i32 { 1 }
pub extern "win64" fn SetConsoleTextAttribute(_h: usize, _attr: u16) -> i32 { 1 }

pub extern "win64" fn ReadConsoleW(
    _h: usize,
    buf: *mut u16,
    chars: u32,
    out_read: *mut u32,
    _ctrl: *mut c_void,
) -> i32 {
    use std::io::Read;
    if buf.is_null() || chars == 0 { return 0; }
    let mut tmp = vec![0u8; chars as usize];
    let n = std::io::stdin().read(&mut tmp).unwrap_or(0);
    let s = String::from_utf8_lossy(&tmp[..n]);
    let units: Vec<u16> = s.encode_utf16().collect();
    let w = units.len().min(chars as usize);
    unsafe { std::ptr::copy_nonoverlapping(units.as_ptr(), buf, w) };
    if !out_read.is_null() { unsafe { *out_read = w as u32 }; }
    1
}

// ---------- Extended Filesystem & System Info ----------

pub extern "win64" fn GetFileInformationByHandle(h: usize, out: *mut ByHandleFileInformation) -> i32 {
    if out.is_null() { return 0; }
    let Some(KernelObject::File(fh)) = WinRuntime::global().handles.get(h) else { return 0 };
    let meta_res = fh.file.lock().unwrap().metadata();
    let Ok(m) = meta_res else { return 0 };
    let sz = m.len();
    let attrs = if m.is_dir() { 0x10 } else { 0x80 };
    unsafe {
        *out = ByHandleFileInformation {
            dw_file_attributes: attrs,
            ft_creation_time: unix_secs_to_filetime(meta_ctime_secs(&m)),
            ft_last_access_time: unix_secs_to_filetime(meta_atime_secs(&m)),
            ft_last_write_time: unix_secs_to_filetime(meta_mtime_secs(&m)),
            dw_volume_serial_number: 0x0B00_7001,
            n_file_size_high: (sz >> 32) as u32,
            n_file_size_low: (sz & 0xFFFF_FFFF) as u32,
            n_number_of_links: meta_nlink(&m),
            n_file_index_high: (meta_ino(&m) >> 32) as u32,
            n_file_index_low: (meta_ino(&m) & 0xFFFF_FFFF) as u32,
        };
    }
    1
}

pub extern "win64" fn GetFileInformationByHandleEx(
    h: usize,
    info_class: u32,
    buf: *mut u8,
    buf_size: u32,
) -> i32 {
    if buf.is_null() { return 0; }
    let Some(KernelObject::File(fh)) = WinRuntime::global().handles.get(h) else { return 0 };
    let meta_res = fh.file.lock().unwrap().metadata();
    let Ok(m) = meta_res else { return 0 };
    match info_class {
        0 if buf_size >= 40 => {
            // FileBasicInfo
            unsafe { std::ptr::write_bytes(buf, 0, 40) };
            let attrs: u32 = if m.is_dir() { 0x10 } else { 0x80 };
            unsafe { (buf.add(32) as *mut u32).write_unaligned(attrs) };
            1
        }
        1 if buf_size >= 24 => {
            // FileStandardInfo
            let sz = m.len() as i64;
            unsafe {
                std::ptr::write_bytes(buf, 0, 24);
                (buf as *mut i64).write_unaligned(sz);
                (buf.add(8) as *mut i64).write_unaligned(sz);
                (buf.add(16) as *mut u32).write_unaligned(meta_nlink(&m));
                *buf.add(21) = if m.is_dir() { 1 } else { 0 };
            }
            1
        }
        2 if buf_size >= 8 => {
            // FileNameInfo: u32 FileNameLength (bytes) + UTF-16LE path
            let win = WinRuntime::global().vfs.host_to_win(&fh.host_path);
            let units: Vec<u16> = win.encode_utf16().collect();
            let byte_len = units.len() * 2;
            if 4 + byte_len > buf_size as usize {
                peb_teb::set_last_error(234); // ERROR_MORE_DATA
                return 0;
            }
            unsafe {
                (buf as *mut u32).write_unaligned(byte_len as u32);
                std::ptr::copy_nonoverlapping(units.as_ptr() as *const u8, buf.add(4), byte_len);
            }
            1
        }
        _ => 0,
    }
}

pub extern "win64" fn GetVolumeInformationW(
    _root_path: *const u16,
    vol_name: *mut u16,
    vol_name_len: u32,
    serial: *mut u32,
    max_comp_len: *mut u32,
    fs_flags: *mut u32,
    fs_name: *mut u16,
    fs_name_len: u32,
) -> i32 {
    if !vol_name.is_null() && vol_name_len > 0 {
        unsafe { write_utf16z(vol_name, vol_name_len as usize, "OBUNTU") };
    }
    if !serial.is_null() {
        unsafe { *serial = 0x4F42_554E };
    }
    if !max_comp_len.is_null() {
        unsafe { *max_comp_len = 255 };
    }
    if !fs_flags.is_null() {
        // FILE_CASE_SENSITIVE_SEARCH | FILE_CASE_PRESERVED_NAMES | FILE_UNICODE_ON_DISK
        unsafe { *fs_flags = 0x0000_0007 };
    }
    if !fs_name.is_null() && fs_name_len > 0 {
        unsafe { write_utf16z(fs_name, fs_name_len as usize, "NTFS") };
    }
    peb_teb::set_last_error(0);
    1
}

pub extern "win64" fn GetVolumeInformationByHandleW(
    _file: usize,
    vol_name: *mut u16,
    vol_name_len: u32,
    serial: *mut u32,
    max_comp_len: *mut u32,
    fs_flags: *mut u32,
    fs_name: *mut u16,
    fs_name_len: u32,
) -> i32 {
    GetVolumeInformationW(
        std::ptr::null(),
        vol_name,
        vol_name_len,
        serial,
        max_comp_len,
        fs_flags,
        fs_name,
        fs_name_len,
    )
}

pub extern "win64" fn GetFileAttributesExW(path: *const u16, _level: u32, out: *mut Win32FileAttributeData) -> i32 {
    if path.is_null() || out.is_null() { return 0; }
    let s = unsafe { read_utf16z(path) };
    let host = WinRuntime::global().vfs.resolve_to_host(&s);
    let Ok(m) = std::fs::metadata(&host) else {
        peb_teb::set_last_error(2);
        return 0;
    };
    let sz = m.len();
    unsafe {
        *out = Win32FileAttributeData {
            dw_file_attributes: if m.is_dir() { 0x10 } else { 0x80 },
            ft_creation_time: unix_secs_to_filetime(meta_ctime_secs(&m)),
            ft_last_access_time: unix_secs_to_filetime(meta_atime_secs(&m)),
            ft_last_write_time: unix_secs_to_filetime(meta_mtime_secs(&m)),
            n_file_size_high: (sz >> 32) as u32,
            n_file_size_low: (sz & 0xFFFF_FFFF) as u32,
        };
    }
    1
}

pub extern "win64" fn GetFinalPathNameByHandleW(h: usize, buf: *mut u16, cch: u32, _flags: u32) -> u32 {
    let rt = WinRuntime::global();
    let Some(KernelObject::File(fh)) = rt.handles.get(h) else { return 0 };
    let win = rt.vfs.host_to_win(&fh.host_path);
    unsafe { write_utf16z(buf, cch as usize, &win) as u32 }
}

pub extern "win64" fn SetEndOfFile(h: usize) -> i32 {
    use std::io::Seek;
    let Some(KernelObject::File(fh)) = WinRuntime::global().handles.get(h) else { return 0 };
    let mut f = fh.file.lock().unwrap();
    if let Ok(pos) = f.stream_position() {
        if f.set_len(pos).is_ok() { return 1; }
    }
    0
}

pub extern "win64" fn SetFileAttributesW(_path: *const u16, _attrs: u32) -> i32 { 1 }
pub extern "win64" fn SetFileTime(_h: usize, _c: *const FileTime, _a: *const FileTime, _w: *const FileTime) -> i32 { 1 }
pub extern "win64" fn SetFileInformationByHandle(_h: usize, _cls: u32, _buf: *const u8, _sz: u32) -> i32 { 1 }

pub extern "win64" fn CopyFileW(src: *const u16, dst: *const u16, fail_if_exists: i32) -> i32 {
    let rt = WinRuntime::global();
    let s = rt.vfs.resolve_to_host(&unsafe { read_utf16z(src) });
    let d = rt.vfs.resolve_to_host(&unsafe { read_utf16z(dst) });
    if fail_if_exists != 0 && d.exists() { return 0; }
    if let Some(p) = d.parent() { let _ = std::fs::create_dir_all(p); }
    if std::fs::copy(&s, &d).is_ok() { 1 } else { 0 }
}

pub extern "win64" fn MoveFileW(src: *const u16, dst: *const u16) -> i32 {
    let rt = WinRuntime::global();
    let s = rt.vfs.resolve_to_host(&unsafe { read_utf16z(src) });
    let d = rt.vfs.resolve_to_host(&unsafe { read_utf16z(dst) });
    if std::fs::rename(&s, &d).is_ok() { 1 } else { 0 }
}
pub extern "win64" fn MoveFileExW(src: *const u16, dst: *const u16, _flags: u32) -> i32 { MoveFileW(src, dst) }
pub extern "win64" fn MoveFileWithProgressW(src: *const u16, dst: *const u16, _cb: usize, _d: usize, _f: u32) -> i32 {
    MoveFileW(src, dst)
}
pub extern "win64" fn CreateHardLinkW(dst: *const u16, src: *const u16, _sec: *mut c_void) -> i32 {
    let rt = WinRuntime::global();
    let s = rt.vfs.resolve_to_host(&unsafe { read_utf16z(src) });
    let d = rt.vfs.resolve_to_host(&unsafe { read_utf16z(dst) });
    if std::fs::hard_link(&s, &d).is_ok() { 1 } else { 0 }
}

pub extern "win64" fn FindFirstFileExW(
    pattern: *const u16,
    _info_level: u32,
    out: *mut crate::kernel32_impl::Win32FindDataW,
    _search_op: u32,
    _filter: *mut c_void,
    _flags: u32,
) -> usize {
    crate::kernel32_impl::FindFirstFileW(pattern, out)
}

pub extern "win64" fn GetDiskFreeSpaceW(
    _root: *const u16,
    spc: *mut u32,
    bps: *mut u32,
    free_c: *mut u32,
    total_c: *mut u32,
) -> i32 {
    unsafe {
        if !spc.is_null() { *spc = 8; }
        if !bps.is_null() { *bps = 512; }
        if !free_c.is_null() { *free_c = 10_000_000; }
        if !total_c.is_null() { *total_c = 20_000_000; }
    }
    1
}

pub extern "win64" fn GetDiskFreeSpaceExW(_dir: *const u16, avail: *mut u64, total: *mut u64, free: *mut u64) -> i32 {
    let gb64 = 64u64 * 1024 * 1024 * 1024;
    unsafe {
        if !avail.is_null() { *avail = gb64; }
        if !total.is_null() { *total = gb64 * 2; }
        if !free.is_null() { *free = gb64; }
    }
    1
}

pub extern "win64" fn GetLogicalDriveStringsW(len: u32, buf: *mut u16) -> u32 {
    let drives: Vec<u16> = "C:\\\0Z:\\\0\0".encode_utf16().collect();
    if !buf.is_null() && (len as usize) >= drives.len() {
        unsafe { std::ptr::copy_nonoverlapping(drives.as_ptr(), buf, drives.len()) };
    }
    (drives.len() - 1) as u32
}

pub extern "win64" fn GlobalMemoryStatusEx(st: *mut MemoryStatusEx) -> i32 {
    if st.is_null() { return 0; }
    let ram = 32u64 * 1024 * 1024 * 1024;
    unsafe {
        (*st).dw_memory_load = 25;
        (*st).ull_total_phys = ram;
        (*st).ull_avail_phys = ram / 2;
        (*st).ull_total_page_file = ram;
        (*st).ull_avail_page_file = ram / 2;
        (*st).ull_total_virtual = 128u64 * 1024 * 1024 * 1024 * 1024;
        (*st).ull_avail_virtual = 127u64 * 1024 * 1024 * 1024 * 1024;
        (*st).ull_avail_extended_virtual = 0;
    }
    1
}

pub extern "win64" fn GetLargePageMinimum() -> usize { 2 * 1024 * 1024 }
pub extern "win64" fn GetVersion() -> u32 { (22631u32 << 16) | 0x000A }
pub extern "win64" fn GetProcessAffinityMask(_h: usize, proc_m: *mut usize, sys_m: *mut usize) -> i32 {
    unsafe {
        if !proc_m.is_null() { *proc_m = 0xFFFF; }
        if !sys_m.is_null() { *sys_m = 0xFFFF; }
    }
    1
}
pub extern "win64" fn SetProcessAffinityMask(_h: usize, _mask: usize) -> i32 { 1 }
pub extern "win64" fn SetThreadAffinityMask(_h: usize, mask: usize) -> usize { mask }
pub extern "win64" fn GetProcessTimes(_h: usize, c: *mut FileTime, e: *mut FileTime, k: *mut FileTime, u: *mut FileTime) -> i32 {
    let z = FileTime { low_date_time: 0, high_date_time: 0 };
    unsafe {
        if !c.is_null() { *c = z; }
        if !e.is_null() { *e = z; }
        if !k.is_null() { *k = z; }
        if !u.is_null() { *u = z; }
    }
    1
}
pub extern "win64" fn GetTimeZoneInformation(tz: *mut TimeZoneInformation) -> u32 {
    if !tz.is_null() {
        unsafe {
            std::ptr::write_bytes(tz as *mut u8, 0, std::mem::size_of::<TimeZoneInformation>());
            write_utf16z((*tz).standard_name.as_mut_ptr(), 32, "UTC");
            write_utf16z((*tz).daylight_name.as_mut_ptr(), 32, "UTC");
        }
    }
    0 // TIME_ZONE_ID_UNKNOWN / UTC
}
pub extern "win64" fn FileTimeToLocalFileTime(src: *const FileTime, dst: *mut FileTime) -> i32 {
    if !src.is_null() && !dst.is_null() { unsafe { *dst = *src }; }
    1
}
pub extern "win64" fn LocalFileTimeToFileTime(src: *const FileTime, dst: *mut FileTime) -> i32 {
    FileTimeToLocalFileTime(src, dst)
}
pub extern "win64" fn FileTimeToSystemTime(_ft: *const FileTime, st: *mut SystemTime) -> i32 {
    crate::kernel32_impl::GetSystemTime(st);
    1
}
pub extern "win64" fn SystemTimeToFileTime(_st: *const SystemTime, ft: *mut FileTime) -> i32 {
    crate::kernel32_impl::GetSystemTimeAsFileTime(ft);
    1
}
pub extern "win64" fn FileTimeToDosDateTime(_ft: *const FileTime, date: *mut u16, time: *mut u16) -> i32 {
    unsafe {
        if !date.is_null() { *date = (46 << 9) | (12 << 5) | 29; } // 2026-12-29
        if !time.is_null() { *time = 12 << 11; }
    }
    1
}
pub extern "win64" fn DosDateTimeToFileTime(_date: u16, _time: u16, ft: *mut FileTime) -> i32 {
    crate::kernel32_impl::GetSystemTimeAsFileTime(ft);
    1
}
pub extern "win64" fn CompareFileTime(a: *const FileTime, b: *const FileTime) -> i32 {
    if a.is_null() || b.is_null() { return 0; }
    let va = unsafe { (((*a).high_date_time as u64) << 32) | ((*a).low_date_time as u64) };
    let vb = unsafe { (((*b).high_date_time as u64) << 32) | ((*b).low_date_time as u64) };
    match va.cmp(&vb) {
        std::cmp::Ordering::Less => -1,
        std::cmp::Ordering::Equal => 0,
        std::cmp::Ordering::Greater => 1,
    }
}
pub extern "win64" fn DeviceIoControl(_h: usize, _code: u32, _ib: usize, _il: u32, _ob: usize, _ol: u32, _br: *mut u32, _ov: usize) -> i32 { 0 }
pub extern "win64" fn FindFirstStreamW(_f: *const u16, _l: u32, _d: *mut c_void, _fl: u32) -> usize { usize::MAX }
pub extern "win64" fn FindNextStreamW(_h: usize, _d: *mut c_void) -> i32 { 0 }
pub extern "win64" fn OpenProcess(_acc: u32, _inh: i32, _pid: u32) -> usize { usize::MAX }
pub extern "win64" fn GetExitCodeProcess(_h: usize, code: *mut u32) -> i32 {
    if !code.is_null() { unsafe { *code = 0 }; }
    1
}
pub extern "win64" fn GetProcessId(_h: usize) -> u32 {
    WinRuntime::global().pid
}

pub extern "win64" fn GetCompressedFileSizeW(path: *const u16, high: *mut u32) -> u32 {
    if path.is_null() { return u32::MAX; }
    let w = unsafe { read_utf16z(path) };
    let host = WinRuntime::global().vfs.resolve_to_host(&w);
    match std::fs::metadata(&host) {
        Ok(m) => {
            let sz = m.len();
            if !high.is_null() { unsafe { *high = (sz >> 32) as u32 }; }
            (sz & 0xFFFF_FFFF) as u32
        }
        Err(_) => {
            peb_teb::set_last_error(2);
            u32::MAX
        }
    }
}

pub extern "win64" fn GetCompressedFileSizeA(path: *const u8, high: *mut u32) -> u32 {
    if path.is_null() { return u32::MAX; }
    let s = unsafe { read_cstr(path) };
    let host = WinRuntime::global().vfs.resolve_to_host(&s);
    match std::fs::metadata(&host) {
        Ok(m) => {
            let sz = m.len();
            if !high.is_null() { unsafe { *high = (sz >> 32) as u32 }; }
            (sz & 0xFFFF_FFFF) as u32
        }
        Err(_) => {
            peb_teb::set_last_error(2);
            u32::MAX
        }
    }
}

pub extern "win64" fn CreatePipe(r: *mut usize, w: *mut usize, _sec: usize, _sz: u32) -> i32 {
    if r.is_null() || w.is_null() {
        peb_teb::set_last_error(87);
        return 0;
    }
    #[cfg(unix)]
    {
        use std::os::fd::FromRawFd;
        extern "C" {
            fn pipe(fds: *mut std::ffi::c_int) -> std::ffi::c_int;
        }
        let mut fds = [-1 as std::ffi::c_int; 2];
        if unsafe { pipe(fds.as_mut_ptr()) } != 0 {
            peb_teb::set_last_error(8);
            return 0;
        }
        let rf = unsafe { std::fs::File::from_raw_fd(fds[0]) };
        let wf = unsafe { std::fs::File::from_raw_fd(fds[1]) };
        let rt = WinRuntime::global();
        let hr = rt.handles.insert(KernelObject::File(std::sync::Arc::new(
            obuntu_win_runtime::handles::FileHandleData {
                file: std::sync::Mutex::new(rf),
                host_path: std::path::PathBuf::from("/dev/pipe-read"),
                writable: false,
                executable: false,
            },
        )));
        let hw = rt.handles.insert(KernelObject::File(std::sync::Arc::new(
            obuntu_win_runtime::handles::FileHandleData {
                file: std::sync::Mutex::new(wf),
                host_path: std::path::PathBuf::from("/dev/pipe-write"),
                writable: true,
                executable: false,
            },
        )));
        unsafe {
            *r = hr;
            *w = hw;
        }
        return 1;
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::FromRawHandle;
        #[link(name = "kernel32")]
        extern "system" {
            #[link_name = "CreatePipe"]
            fn host_create_pipe(r: *mut *mut c_void, w: *mut *mut c_void, sec: *mut c_void, sz: u32) -> i32;
        }
        let mut rh: *mut c_void = std::ptr::null_mut();
        let mut wh: *mut c_void = std::ptr::null_mut();
        if unsafe { host_create_pipe(&mut rh, &mut wh, std::ptr::null_mut(), _sz) } == 0 {
            peb_teb::set_last_error(8);
            return 0;
        }
        let rf = unsafe { std::fs::File::from_raw_handle(rh) };
        let wf = unsafe { std::fs::File::from_raw_handle(wh) };
        let rt = WinRuntime::global();
        let hr = rt.handles.insert(KernelObject::File(std::sync::Arc::new(
            obuntu_win_runtime::handles::FileHandleData {
                file: std::sync::Mutex::new(rf),
                host_path: std::path::PathBuf::from("pipe-read"),
                writable: false,
                executable: false,
            },
        )));
        let hw = rt.handles.insert(KernelObject::File(std::sync::Arc::new(
            obuntu_win_runtime::handles::FileHandleData {
                file: std::sync::Mutex::new(wf),
                host_path: std::path::PathBuf::from("pipe-write"),
                writable: true,
                executable: false,
            },
        )));
        unsafe {
            *r = hr;
            *w = hw;
        }
        return 1;
    }
}
pub extern "win64" fn CreateWaitableTimerExW(_sec: usize, _name: usize, _flags: u32, _acc: u32) -> usize {
    crate::kernel32_impl::CreateEventW(std::ptr::null_mut(), 1, 1, std::ptr::null())
}
pub extern "win64" fn SetWaitableTimer(_h: usize, _due: *const i64, _period: i32, _cb: usize, _arg: usize, _res: i32) -> i32 { 1 }
pub extern "win64" fn InitializeProcThreadAttributeList(_l: usize, _c: u32, _f: u32, sz: *mut usize) -> i32 {
    if !sz.is_null() { unsafe { *sz = 64 }; }
    1
}
pub extern "win64" fn UpdateProcThreadAttribute(_l: usize, _f: u32, _a: usize, _v: usize, _s: usize, _p: usize, _r: usize) -> i32 { 1 }
pub extern "win64" fn DeleteProcThreadAttributeList(_l: usize) {}

// ---------- bcryptprimitives!ProcessPrng ----------

pub extern "win64" fn ProcessPrng(buf: *mut u8, len: usize) -> i32 {
    if buf.is_null() { return 0; }
    let slice = unsafe { std::slice::from_raw_parts_mut(buf, len) };
    if let Some(ossl) = OpenSsl3::global() {
        if ossl.random_bytes(slice) { return 1; }
    }
    static FALLBACK: AtomicU64 = AtomicU64::new(0x9E37_79B9_7F4A_7C15);
    for b in slice {
        let v = FALLBACK.fetch_add(0x517C_C1B7_2722_0A95, Ordering::Relaxed);
        *b = (v >> 24) as u8;
    }
    1
}

// ---------- userenv!GetUserProfileDirectoryW ----------

pub extern "win64" fn GetUserProfileDirectoryW(_tok: usize, buf: *mut u16, sz: *mut u32) -> i32 {
    if sz.is_null() { return 0; }
    let cap = unsafe { *sz } as usize;
    let written = unsafe { write_utf16z(buf, cap, "C:\\Users\\obuntu") };
    unsafe { *sz = (written + 1) as u32 };
    1
}

// ---------- oleaut32.dll BSTR / VARIANT ----------

pub extern "win64" fn SysAllocStringByteLen(src: *const u8, byte_len: u32) -> *mut u16 {
    let total = 4 + (byte_len as usize) + 2;
    let raw = RtlAllocateHeap(0x10000, 0x08, total);
    if raw.is_null() { return std::ptr::null_mut(); }
    unsafe {
        (raw as *mut u32).write_unaligned(byte_len);
        if !src.is_null() && byte_len > 0 {
            std::ptr::copy_nonoverlapping(src, raw.add(4), byte_len as usize);
        }
        raw.add(4) as *mut u16
    }
}

pub extern "win64" fn SysAllocStringLen(src: *const u16, cch: u32) -> *mut u16 {
    SysAllocStringByteLen(src as *const u8, cch.saturating_mul(2))
}

pub extern "win64" fn SysAllocString(src: *const u16) -> *mut u16 {
    if src.is_null() { return std::ptr::null_mut(); }
    let mut len = 0u32;
    while unsafe { *src.add(len as usize) } != 0 { len += 1; }
    SysAllocStringLen(src, len)
}

pub extern "win64" fn SysFreeString(bstr: *mut u16) {
    if !bstr.is_null() {
        let _ = RtlFreeHeap(0x10000, 0, unsafe { (bstr as *mut u8).sub(4) });
    }
}

pub extern "win64" fn SysStringByteLen(bstr: *const u16) -> u32 {
    if bstr.is_null() { return 0; }
    unsafe { ((bstr as *const u8).sub(4) as *const u32).read_unaligned() }
}

pub extern "win64" fn SysStringLen(bstr: *const u16) -> u32 {
    SysStringByteLen(bstr) / 2
}

pub extern "win64" fn VariantInit(v: *mut u8) {
    if !v.is_null() { unsafe { std::ptr::write_bytes(v, 0, 24) }; }
}

pub extern "win64" fn VariantCopy(dst: *mut u8, src: *const u8) -> i32 {
    if dst.is_null() || src.is_null() { return 0x8007_0057u32 as i32; }
    unsafe { std::ptr::copy_nonoverlapping(src, dst, 24) };
    0
}

pub extern "win64" fn SetDefaultDllDirectories(_flags: u32) -> i32 { 1 }
pub extern "win64" fn SetDllDirectoryW(_path: *const u16) -> i32 { 1 }
pub extern "win64" fn SetProcessDEPPolicy(_flags: u32) -> i32 { 1 }
pub extern "win64" fn IsWow64Process(_h: usize, out: *mut i32) -> i32 {
    if !out.is_null() { unsafe { *out = 0 }; }
    1
}
pub extern "win64" fn GetSystemDefaultLangID() -> u16 { 0x0409 }
pub extern "win64" fn GetUserDefaultLangID() -> u16 { 0x0409 }
pub extern "win64" fn GetUserDefaultLocaleName(buf: *mut u16, len: i32) -> i32 {
    if buf.is_null() || len <= 0 { return 6; }
    unsafe { (write_utf16z(buf, len as usize, "en-US") + 1) as i32 }
}
pub extern "win64" fn IsValidLocaleName(_name: *const u16) -> i32 { 1 }
pub extern "win64" fn LCIDToLocaleName(_lcid: u32, buf: *mut u16, len: i32, _flags: u32) -> i32 {
    GetUserDefaultLocaleName(buf, len)
}
pub extern "win64" fn LocaleNameToLCID(_name: *const u16, _flags: u32) -> u32 { 0x0409 }
pub extern "win64" fn CompareStringEx(
    _loc: *const u16,
    flags: u32,
    s1: *const u16,
    c1: i32,
    s2: *const u16,
    c2: i32,
    _v: *mut c_void,
    _r: *mut c_void,
    _lp: usize,
) -> i32 {
    CompareStringW(0, flags, s1, c1, s2, c2)
}
pub extern "win64" fn RtlCaptureStackBackTrace(_skip: u32, _max: u32, _frames: *mut usize, _hash: *mut u32) -> u16 { 0 }
pub extern "win64" fn SetThreadDescription(_h: usize, _desc: *const u16) -> i32 { 0 }
pub extern "win64" fn SetProcessMitigationPolicy(_pol: u32, _buf: *const c_void, _len: usize) -> i32 { 1 }
pub extern "win64" fn GetCurrentPackageId(_len: *mut u32, _buf: *mut u8) -> i32 { 15700 } // APPMODEL_ERROR_NO_PACKAGE
pub extern "win64" fn GetTempPath2W(len: u32, buf: *mut u16) -> u32 {
    crate::kernel32_impl::GetTempPathW(len, buf)
}

pub extern "win64" fn CancelIo(_h: usize) -> i32 { 1 }
pub extern "win64" fn CancelIoEx(_h: usize, _ov: usize) -> i32 { 1 }
pub extern "win64" fn GetQueuedCompletionStatusEx(
    port: usize,
    entries: *mut u8,
    count: u32,
    num_removed: *mut u32,
    ms: u32,
    _alertable: i32,
) -> i32 {
    if entries.is_null() || count == 0 || num_removed.is_null() { return 0; }
    let mut bytes = 0u32;
    let mut key = 0usize;
    let mut ov = 0usize;
    if crate::kernel32_impl::GetQueuedCompletionStatus(port, &mut bytes, &mut key, &mut ov, ms) != 0 {
        // OVERLAPPED_ENTRY (32 bytes): lpCompletionKey (8), lpOverlapped (8), Internal (8), dwNumberOfBytesTransferred (4)
        unsafe {
            std::ptr::write_bytes(entries, 0, 32);
            (entries as *mut usize).write_unaligned(key);
            (entries.add(8) as *mut usize).write_unaligned(ov);
            (entries.add(24) as *mut u32).write_unaligned(bytes);
            *num_removed = 1;
        }
        1
    } else {
        unsafe { *num_removed = 0 };
        0
    }
}
pub extern "win64" fn SetConsoleCP(_cp: u32) -> i32 { 1 }
pub extern "win64" fn SetConsoleOutputCP(_cp: u32) -> i32 { 1 }
pub extern "win64" fn GetNumberOfConsoleInputEvents(_h: usize, out: *mut u32) -> i32 {
    if !out.is_null() { unsafe { *out = 0 }; }
    1
}
pub extern "win64" fn GetThreadContext(_h: usize, ctx: *mut u8) -> i32 {
    if !ctx.is_null() {
        unsafe { std::ptr::write_bytes(ctx, 0, 1232) };
    }
    1
}
pub extern "win64" fn SetThreadContext(_h: usize, _ctx: *const u8) -> i32 { 1 }
pub extern "win64" fn SetProcessPriorityBoost(_h: usize, _disable: i32) -> i32 { 1 }
pub extern "win64" fn GetErrorMode() -> u32 { 0 }
pub extern "win64" fn WerGetFlags(_proc: usize, flags: *mut u32) -> i32 {
    if !flags.is_null() { unsafe { *flags = 0 }; }
    0
}
pub extern "win64" fn WerSetFlags(_flags: u32) -> i32 { 0 }
pub extern "win64" fn AddVectoredContinueHandler(_first: u32, _h: usize) -> usize { 0x5E00_0001 }
pub extern "win64" fn RemoveVectoredContinueHandler(_h: usize) -> u32 { 1 }
pub extern "win64" fn GetSystemTimes(idle: *mut FileTime, kern: *mut FileTime, user: *mut FileTime) -> i32 {
    let z = FileTime { low_date_time: 1000, high_date_time: 0 };
    unsafe {
        if !idle.is_null() { *idle = z; }
        if !kern.is_null() { *kern = z; }
        if !user.is_null() { *user = z; }
    }
    1
}
pub extern "win64" fn ExpandEnvironmentStringsW(src: *const u16, dst: *mut u16, size: u32) -> u32 {
    let s = unsafe { read_utf16z(src) };
    let need = s.encode_utf16().count() + 1;
    if dst.is_null() || (size as usize) < need { return need as u32; }
    unsafe { (write_utf16z(dst, size as usize, &s) + 1) as u32 }
}
pub extern "win64" fn FindFirstFileA(_pat: *const u8, _out: *mut c_void) -> usize { usize::MAX }
pub extern "win64" fn FindNextFileA(_h: usize, _out: *mut c_void) -> i32 { 0 }

pub extern "win64" fn GetFileAttributesExA(path: *const u8, level: u32, info: *mut Win32FileAttributeData) -> i32 {
    if path.is_null() { return 0; }
    let s = unsafe { read_cstr(path) };
    let u16s: Vec<u16> = s.encode_utf16().chain(Some(0)).collect();
    GetFileAttributesExW(u16s.as_ptr(), level, info)
}

pub extern "win64" fn GetVersionExA(info: *mut u8) -> i32 {
    if info.is_null() { return 0; }
    unsafe {
        let sz = (info as *const u32).read_unaligned();
        if sz >= 148 {
            (info.add(4) as *mut u32).write_unaligned(10); // dwMajorVersion
            (info.add(8) as *mut u32).write_unaligned(0);  // dwMinorVersion
            (info.add(12) as *mut u32).write_unaligned(22631); // dwBuildNumber
            (info.add(16) as *mut u32).write_unaligned(2); // VER_PLATFORM_WIN32_NT
            *info.add(20) = 0; // szCSDVersion
        }
    }
    1
}

pub extern "win64" fn GetConsoleWindow() -> usize { 0 }
pub extern "win64" fn VerSetConditionMask(mask: u64, type_bit: u32, cond: u8) -> u64 {
    mask | ((cond as u64) << ((type_bit.trailing_zeros() * 3).min(60)))
}
pub extern "win64" fn VerifyVersionInfoW(_vi: *const c_void, _mask: u32, _cond: u64) -> i32 { 1 }
pub extern "win64" fn WaitForMultipleObjectsEx(
    count: u32,
    handles: *const usize,
    wait_all: i32,
    ms: u32,
    _alertable: i32,
) -> u32 {
    crate::kernel32_impl::WaitForMultipleObjects(count, handles, wait_all, ms)
}
pub extern "win64" fn QueueUserAPC(_pfn: usize, _thread: usize, _data: usize) -> u32 { 1 }
pub extern "win64" fn GetActiveProcessorCount(_group: u16) -> u32 {
    std::thread::available_parallelism().map(|n| n.get() as u32).unwrap_or(4)
}
pub extern "win64" fn QueryInformationJobObject(
    _job: usize,
    _class: u32,
    info: *mut u8,
    len: u32,
    ret_len: *mut u32,
) -> i32 {
    if !info.is_null() && len > 0 { unsafe { std::ptr::write_bytes(info, 0, len as usize) }; }
    if !ret_len.is_null() { unsafe { *ret_len = len }; }
    1
}
static mut SEC_FUNC_TABLE: [usize; 32] = [0; 32];
pub extern "win64" fn InitSecurityInterfaceA() -> *mut c_void {
    unsafe {
        SEC_FUNC_TABLE[0] = 1; // SECURITY_SUPPORT_PROVIDER_INTERFACE_VERSION
        std::ptr::addr_of_mut!(SEC_FUNC_TABLE) as *mut c_void
    }
}

pub extern "win64" fn SystemTimeToTzSpecificLocalTime(
    _tz: *const c_void,
    utc: *const SystemTime,
    local: *mut SystemTime,
) -> i32 {
    if utc.is_null() || local.is_null() { return 0; }
    unsafe { *local = *utc; }
    1
}

pub extern "win64" fn GetDateFormatW(
    _lcid: u32,
    _flags: u32,
    st: *const SystemTime,
    _fmt: *const u16,
    out: *mut u16,
    cch: i32,
) -> i32 {
    let s = if !st.is_null() {
        let t = unsafe { &*st };
        format!("{:04}-{:02}-{:02}", t.year, t.month, t.day)
    } else {
        "2026-12-29".to_string()
    };
    let need = s.encode_utf16().count() + 1;
    if out.is_null() || cch <= 0 { return need as i32; }
    unsafe { (write_utf16z(out, cch as usize, &s) + 1) as i32 }
}

pub extern "win64" fn GetTimeFormatW(
    _lcid: u32,
    _flags: u32,
    st: *const SystemTime,
    _fmt: *const u16,
    out: *mut u16,
    cch: i32,
) -> i32 {
    let s = if !st.is_null() {
        let t = unsafe { &*st };
        format!("{:02}:{:02}:{:02}", t.hour, t.minute, t.second)
    } else {
        "12:00:00".to_string()
    };
    let need = s.encode_utf16().count() + 1;
    if out.is_null() || cch <= 0 { return need as i32; }
    unsafe { (write_utf16z(out, cch as usize, &s) + 1) as i32 }
}

// ---------- dbghelp.dll & version.dll ----------

pub extern "win64" fn ImageNtHeader(base: *const u8) -> *const u8 {
    if base.is_null() { return std::ptr::null(); }
    unsafe {
        if *base != b'M' || *base.add(1) != b'Z' {
            return std::ptr::null();
        }
        let lfanew = (base.add(0x3C) as *const u32).read_unaligned() as usize;
        let nt = base.add(lfanew);
        if *nt == b'P' && *nt.add(1) == b'E' && *nt.add(2) == 0 && *nt.add(3) == 0 {
            nt
        } else {
            std::ptr::null()
        }
    }
}

pub extern "win64" fn GetFileVersionInfoSizeW(_path: *const u16, handle: *mut u32) -> u32 {
    if !handle.is_null() { unsafe { *handle = 0 }; }
    64
}
pub extern "win64" fn GetFileVersionInfoW(_path: *const u16, _h: u32, len: u32, data: *mut u8) -> i32 {
    if !data.is_null() && len >= 52 {
        unsafe {
            std::ptr::write_bytes(data, 0, len as usize);
            // VS_FIXEDFILEINFO signature 0xFEEF04BD + version 1.0.0.0
            (data as *mut u32).write_unaligned(0xFEEF_04BD);
            (data.add(4) as *mut u32).write_unaligned(0x0001_0000);
            (data.add(8) as *mut u32).write_unaligned(0x0001_0000);
        }
    }
    1
}
pub extern "win64" fn VerQueryValueW(
    block: *const u8,
    sub: *const u16,
    out_buf: *mut *const u8,
    out_len: *mut u32,
) -> i32 {
    let s = unsafe { read_utf16z(sub) };
    if s == "\\" && !block.is_null() {
        if !out_buf.is_null() { unsafe { *out_buf = block }; }
        if !out_len.is_null() { unsafe { *out_len = 52 }; }
        return 1;
    }
    if !out_buf.is_null() { unsafe { *out_buf = std::ptr::null() }; }
    if !out_len.is_null() { unsafe { *out_len = 0 }; }
    0
}
pub extern "win64" fn GetUserDefaultUILanguage() -> u16 { 0x0409 }

// Windows InitOnce* (used by MSVC std::call_once / C++17 / Notepad++)
// Bit 1 = completed (2), Bit 0 = in-progress (1)
pub extern "win64" fn InitOnceBeginInitialize(
    once: *mut usize,
    flags: u32,
    pending: *mut i32,
    ctx: *mut *mut c_void,
) -> i32 {
    if once.is_null() || pending.is_null() {
        peb_teb::set_last_error(87);
        return 0;
    }
    let atom = unsafe { &*(once as *const std::sync::atomic::AtomicUsize) };
    let check_only = (flags & 1) != 0; // INIT_ONCE_CHECK_ONLY
    loop {
        let cur = atom.load(Ordering::Acquire);
        if (cur & 2) != 0 {
            unsafe {
                *pending = 0;
                if !ctx.is_null() { *ctx = (cur & !3) as *mut c_void; }
            }
            return 1;
        }
        if check_only {
            return 0;
        }
        if cur == 0 {
            if atom.compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire).is_ok() {
                unsafe { *pending = 1 };
                return 1;
            }
        } else {
            std::thread::yield_now();
        }
    }
}

pub extern "win64" fn InitOnceComplete(
    once: *mut usize,
    flags: u32,
    ctx: *mut c_void,
) -> i32 {
    if once.is_null() {
        peb_teb::set_last_error(87);
        return 0;
    }
    let atom = unsafe { &*(once as *const std::sync::atomic::AtomicUsize) };
    if (flags & 4) != 0 {
        // INIT_ONCE_INIT_FAILED
        atom.store(0, Ordering::Release);
    } else {
        atom.store(((ctx as usize) & !3) | 2, Ordering::Release);
    }
    1
}
pub extern "win64" fn GetFileTime(
    h: usize,
    creation: *mut FileTime,
    access: *mut FileTime,
    write: *mut FileTime,
) -> i32 {
    let mut info = unsafe { std::mem::zeroed::<ByHandleFileInformation>() };
    if GetFileInformationByHandle(h, &mut info) == 0 {
        return 0;
    }
    unsafe {
        if !creation.is_null() { *creation = info.ft_creation_time; }
        if !access.is_null() { *access = info.ft_last_access_time; }
        if !write.is_null() { *write = info.ft_last_write_time; }
    }
    1
}

pub extern "win64" fn SetErrorMode(_mode: u32) -> u32 { 0 }
pub extern "win64" fn GetLongPathNameW(src: *const u16, dst: *mut u16, len: u32) -> u32 {
    let s = unsafe { read_utf16z(src) };
    let need = s.encode_utf16().count();
    if dst.is_null() || (len as usize) <= need { return (need + 1) as u32; }
    unsafe { write_utf16z(dst, len as usize, &s) as u32 }
}
pub extern "win64" fn GetLocaleInfoW(_lcid: u32, _lctype: u32, buf: *mut u16, len: i32) -> i32 {
    let val = "en-US";
    let need = val.encode_utf16().count() + 1;
    if buf.is_null() || len <= 0 { return need as i32; }
    unsafe { (write_utf16z(buf, len as usize, val) + 1) as i32 }
}
pub extern "win64" fn GetLocaleInfoA(_lcid: u32, _lctype: u32, buf: *mut u8, len: i32) -> i32 {
    let val = "en-US";
    if buf.is_null() || len <= 0 { return (val.len() + 1) as i32; }
    unsafe { (write_cstr(buf, len as usize, val) + 1) as i32 }
}
pub extern "win64" fn GetLocaleInfoEx(_loc: *const u16, lctype: u32, buf: *mut u16, len: i32) -> i32 {
    GetLocaleInfoW(0, lctype, buf, len)
}
pub extern "win64" fn CreateToolhelp32Snapshot(_flags: u32, _pid: u32) -> usize { usize::MAX }
pub extern "win64" fn Module32FirstW(_snap: usize, _me: *mut c_void) -> i32 { 0 }
pub extern "win64" fn Module32NextW(_snap: usize, _me: *mut c_void) -> i32 { 0 }

// ---------- Real PE `.rsrc` Resource Loader (FindResource / LoadResource / LockResource / SizeofResource) ----------

#[repr(C)]
struct RsrcDataEntry {
    offset_to_data: u32,
    size: u32,
    code_page: u32,
    reserved: u32,
}

fn find_pe_resource(hmod: usize, res_type: usize, res_name: usize) -> Option<(usize, u32)> {
    let rt = WinRuntime::global();
    let base = if hmod == 0 {
        rt.loader.lock().unwrap().main_module().map(|m| m.base)?
    } else {
        hmod
    };
    let loader = rt.loader.lock().unwrap();
    let m = loader.get_module_by_base(base)?;
    let img_sz = m.size_of_image;
    drop(loader);

    let slice = unsafe { std::slice::from_raw_parts(base as *const u8, img_sz) };
    if img_sz < 0x100 || &slice[0..2] != b"MZ" { return None; }
    let pe_off = u32::from_le_bytes(slice[0x3C..0x40].try_into().ok()?) as usize;
    if pe_off + 0x90 > img_sz { return None; }
    let opt_off = pe_off + 24;
    let magic = u16::from_le_bytes(slice[opt_off..opt_off + 2].try_into().ok()?);
    let dirs_off = if magic == 0x20B { opt_off + 112 } else { opt_off + 96 };
    // Resource directory is index 2
    let rsrc_rva = u32::from_le_bytes(slice[dirs_off + 16..dirs_off + 20].try_into().ok()?) as usize;
    let rsrc_sz = u32::from_le_bytes(slice[dirs_off + 20..dirs_off + 24].try_into().ok()?) as usize;
    if rsrc_rva == 0 || rsrc_rva + rsrc_sz > img_sz { return None; }
    let rsrc = &slice[rsrc_rva..rsrc_rva + rsrc_sz];

    let match_level = |dir_off: usize, target: usize| -> Option<u32> {
        if dir_off + 16 > rsrc.len() { return None; }
        let named = u16::from_le_bytes([rsrc[dir_off + 12], rsrc[dir_off + 13]]) as usize;
        let ids = u16::from_le_bytes([rsrc[dir_off + 14], rsrc[dir_off + 15]]) as usize;
        let is_int = target < 0x10000;
        let target_str = if !is_int { Some(unsafe { read_utf16z(target as *const u16) }.to_ascii_uppercase()) } else { None };
        for i in 0..(named + ids) {
            let e = dir_off + 16 + i * 8;
            if e + 8 > rsrc.len() { break; }
            let id_or_name = u32::from_le_bytes(rsrc[e..e + 4].try_into().unwrap());
            let sub = u32::from_le_bytes(rsrc[e + 4..e + 8].try_into().unwrap());
            if is_int {
                if (id_or_name & 0x8000_0000) == 0 && id_or_name as usize == target {
                    return Some(sub);
                }
            } else if (id_or_name & 0x8000_0000) != 0 {
                let soff = (id_or_name & 0x7FFF_FFFF) as usize;
                if soff + 2 <= rsrc.len() {
                    let slen = u16::from_le_bytes([rsrc[soff], rsrc[soff + 1]]) as usize;
                    if soff + 2 + slen * 2 <= rsrc.len() {
                        let units: Vec<u16> = rsrc[soff + 2..soff + 2 + slen * 2]
                            .chunks_exact(2)
                            .map(|c| u16::from_le_bytes([c[0], c[1]]))
                            .collect();
                        if String::from_utf16_lossy(&units).to_ascii_uppercase() == *target_str.as_ref().unwrap() {
                            return Some(sub);
                        }
                    }
                }
            }
        }
        None
    };

    let l1 = match_level(0, res_type)?;
    if (l1 & 0x8000_0000) == 0 { return None; }
    let l2 = match_level((l1 & 0x7FFF_FFFF) as usize, res_name)?;
    if (l2 & 0x8000_0000) == 0 { return None; }
    let l3_dir = (l2 & 0x7FFF_FFFF) as usize;
    if l3_dir + 24 > rsrc.len() { return None; }
    let leaf_off = u32::from_le_bytes(rsrc[l3_dir + 20..l3_dir + 24].try_into().unwrap()) as usize;
    if leaf_off + 16 > rsrc.len() { return None; }
    let entry = unsafe { &*(rsrc.as_ptr().add(leaf_off) as *const RsrcDataEntry) };
    let data_va = base + (entry.offset_to_data as usize);
    Some((data_va, entry.size))
}

static RSRC_HANDLES: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<usize, (usize, u32)>>> = std::sync::OnceLock::new();
static NEXT_RSRC: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0x5200_0001);

pub extern "win64" fn FindResourceW(hmod: usize, name: usize, ty: usize) -> usize {
    let Some(found) = find_pe_resource(hmod, ty, name) else { return 0 };
    let h = NEXT_RSRC.fetch_add(4, Ordering::Relaxed);
    RSRC_HANDLES.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new())).lock().unwrap().insert(h, found);
    h
}
pub extern "win64" fn FindResourceExW(hmod: usize, ty: usize, name: usize, _lang: u16) -> usize {
    FindResourceW(hmod, name, ty)
}
pub extern "win64" fn LoadResource(_hmod: usize, hrsrc: usize) -> usize { hrsrc }
pub extern "win64" fn LockResource(hres: usize) -> *const u8 {
    RSRC_HANDLES
        .get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
        .lock()
        .unwrap()
        .get(&hres)
        .map(|&(ptr, _)| ptr as *const u8)
        .unwrap_or(std::ptr::null())
}
pub extern "win64" fn SizeofResource(_hmod: usize, hrsrc: usize) -> u32 {
    RSRC_HANDLES
        .get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
        .lock()
        .unwrap()
        .get(&hrsrc)
        .map(|&(_, sz)| sz)
        .unwrap_or(0)
}

pub extern "win64" fn GetComputerNameExW(_fmt: u32, buf: *mut u16, sz: *mut u32) -> i32 {
    if sz.is_null() { return 0; }
    let name = "OBUNTU-NATIVE";
    let need = name.encode_utf16().count();
    let cap = unsafe { *sz } as usize;
    if buf.is_null() || cap <= need {
        unsafe { *sz = (need + 1) as u32 };
        peb_teb::set_last_error(234); // ERROR_MORE_DATA
        return 0;
    }
    let w = unsafe { write_utf16z(buf, cap, name) };
    unsafe { *sz = w as u32 };
    1
}

pub extern "win64" fn VariantClear(v: *mut u8) -> i32 {
    VariantInit(v);
    0
}

// ---------- Extra Advapi32 Security Tokens/SIDs ----------

pub extern "win64" fn LsaOpenPolicy(_sys: usize, _attr: usize, _acc: u32, out: *mut usize) -> i32 {
    if !out.is_null() { unsafe { *out = 0x7A00_0001 }; }
    0
}
pub extern "win64" fn LsaClose(_h: usize) -> i32 { 0 }
pub extern "win64" fn LookupAccountNameW(
    _sys: *const u16,
    _acct: *const u16,
    _sid: *mut u8,
    cb_sid: *mut u32,
    _dom: *mut u16,
    cch_dom: *mut u32,
    _use: *mut u32,
) -> i32 {
    if !cb_sid.is_null() { unsafe { *cb_sid = 0 }; }
    if !cch_dom.is_null() { unsafe { *cch_dom = 0 }; }
    0
}

pub extern "win64" fn OpenProcessToken(_p: usize, _acc: u32, tok: *mut usize) -> i32 {
    if !tok.is_null() { unsafe { *tok = 0x7000_0001 }; }
    1
}
pub extern "win64" fn OpenThreadToken(_t: usize, _acc: u32, _self: i32, tok: *mut usize) -> i32 {
    OpenProcessToken(0, _acc, tok)
}
pub extern "win64" fn LookupPrivilegeValueW(_sys: *const u16, _name: *const u16, luid: *mut u64) -> i32 {
    if !luid.is_null() { unsafe { luid.write_unaligned(1) }; }
    1
}
pub extern "win64" fn AdjustTokenPrivileges(_t: usize, _d: i32, _n: usize, _bl: u32, _p: usize, _rl: usize) -> i32 { 1 }
pub extern "win64" fn AllocateAndInitializeSid(
    _auth: *const c_void,
    _cnt: u8,
    _s0: u32,
    _s1: u32,
    _s2: u32,
    _s3: u32,
    _s4: u32,
    _s5: u32,
    _s6: u32,
    _s7: u32,
    out_sid: *mut *mut u8,
) -> i32 {
    if !out_sid.is_null() {
        let p = RtlAllocateHeap(0x10000, 0x08, 32);
        if !p.is_null() { unsafe { *p = 1; *out_sid = p; } }
    }
    1
}
pub extern "win64" fn FreeSid(sid: *mut u8) -> *mut u8 {
    let _ = RtlFreeHeap(0x10000, 0, sid);
    std::ptr::null_mut()
}
pub extern "win64" fn CheckTokenMembership(_t: usize, _sid: *mut u8, is_member: *mut i32) -> i32 {
    if !is_member.is_null() { unsafe { *is_member = 0 }; }
    1
}
pub extern "win64" fn GetFileSecurityW(_p: *const u16, _i: u32, _sd: usize, _l: u32, _n: *mut u32) -> i32 { 0 }
pub extern "win64" fn SetFileSecurityW(_p: *const u16, _i: u32, _sd: usize) -> i32 { 1 }

pub fn register_symbols(reg: &SymbolRegistry) {
    let k32: &[(&str, usize)] = &[
        ("IsValidCodePage", IsValidCodePage as *const () as usize),
        ("GetOEMCP", GetOEMCP as *const () as usize),
        ("GetConsoleOutputCP", GetConsoleOutputCP as *const () as usize),
        ("GetConsoleCP", GetConsoleCP as *const () as usize),
        ("AreFileApisANSI", AreFileApisANSI as *const () as usize),
        ("SetFileApisToOEM", SetFileApisToOEM as *const () as usize),
        ("SetFileApisToANSI", SetFileApisToANSI as *const () as usize),
        ("IsDBCSLeadByte", IsDBCSLeadByte as *const () as usize),
        ("IsDBCSLeadByteEx", IsDBCSLeadByteEx as *const () as usize),
        ("GetCPInfo", GetCPInfo as *const () as usize),
        ("GetStringTypeW", GetStringTypeW as *const () as usize),
        ("CompareStringOrdinal", CompareStringOrdinal as *const () as usize),
        ("CompareStringW", CompareStringW as *const () as usize),
        ("LCMapStringW", LCMapStringW as *const () as usize),
        ("LCMapStringEx", LCMapStringEx as *const () as usize),
        ("lstrcpyW", lstrcpyW as *const () as usize),
        ("lstrcpyA", lstrcpyA as *const () as usize),
        ("lstrcpynA", lstrcpynA as *const () as usize),
        ("lstrcpynW", lstrcpynW as *const () as usize),
        ("lstrcmpW", lstrcmpW as *const () as usize),
        ("lstrcmpiW", lstrcmpiW as *const () as usize),
        ("lstrcatW", lstrcatW as *const () as usize),
        ("MulDiv", MulDiv as *const () as usize),
        ("InitializeSListHead", InitializeSListHead as *const () as usize),
        ("WaitOnAddress", WaitOnAddress as *const () as usize),
        ("WakeByAddressSingle", WakeByAddressSingle as *const () as usize),
        ("WakeByAddressAll", WakeByAddressAll as *const () as usize),
        ("SetThreadStackGuarantee", SetThreadStackGuarantee as *const () as usize),
        ("RtlPcToFileHeader", RtlPcToFileHeader as *const () as usize),
        ("RtlVirtualUnwind", RtlVirtualUnwind as *const () as usize),
        ("UnhandledExceptionFilter", UnhandledExceptionFilter as *const () as usize),
        ("DebugBreak", DebugBreak as *const () as usize),
        ("ExitThread", ExitThread as *const () as usize),
        ("ResumeThread", ResumeThread as *const () as usize),
        ("SuspendThread", SuspendThread as *const () as usize),
        ("GetThreadPriority", GetThreadPriority as *const () as usize),
        ("SetThreadPriority", SetThreadPriority as *const () as usize),
        ("WaitForSingleObjectEx", WaitForSingleObjectEx as *const () as usize),
        ("FindFirstChangeNotificationW", FindFirstChangeNotificationW as *const () as usize),
        ("FindFirstChangeNotificationA", FindFirstChangeNotificationA as *const () as usize),
        ("FindNextChangeNotification", FindNextChangeNotification as *const () as usize),
        ("FindCloseChangeNotification", FindCloseChangeNotification as *const () as usize),
        ("CreateThreadpoolWork", CreateThreadpoolWork as *const () as usize),
        ("SubmitThreadpoolWork", SubmitThreadpoolWork as *const () as usize),
        ("WaitForThreadpoolWorkCallbacks", WaitForThreadpoolWorkCallbacks as *const () as usize),
        ("CloseThreadpoolWork", CloseThreadpoolWork as *const () as usize),
        ("OpenEventW", OpenEventW as *const () as usize),
        ("OpenFileMappingW", OpenFileMappingW as *const () as usize),
        ("DuplicateHandle", DuplicateHandle as *const () as usize),
        ("GetHandleInformation", GetHandleInformation as *const () as usize),
        ("SetStdHandle", SetStdHandle as *const () as usize),
        ("GetConsoleScreenBufferInfo", GetConsoleScreenBufferInfo as *const () as usize),
        ("SetConsoleCtrlHandler", SetConsoleCtrlHandler as *const () as usize),
        ("SetConsoleTextAttribute", SetConsoleTextAttribute as *const () as usize),
        ("ReadConsoleW", ReadConsoleW as *const () as usize),
        ("GetFileInformationByHandle", GetFileInformationByHandle as *const () as usize),
        ("GetFileInformationByHandleEx", GetFileInformationByHandleEx as *const () as usize),
        ("GetVolumeInformationW", GetVolumeInformationW as *const () as usize),
        ("GetVolumeInformationByHandleW", GetVolumeInformationByHandleW as *const () as usize),
        ("GetFileAttributesExW", GetFileAttributesExW as *const () as usize),
        ("GetFinalPathNameByHandleW", GetFinalPathNameByHandleW as *const () as usize),
        ("SetEndOfFile", SetEndOfFile as *const () as usize),
        ("SetFileAttributesW", SetFileAttributesW as *const () as usize),
        ("SetFileTime", SetFileTime as *const () as usize),
        ("SetFileInformationByHandle", SetFileInformationByHandle as *const () as usize),
        ("CopyFileW", CopyFileW as *const () as usize),
        ("MoveFileW", MoveFileW as *const () as usize),
        ("MoveFileExW", MoveFileExW as *const () as usize),
        ("MoveFileWithProgressW", MoveFileWithProgressW as *const () as usize),
        ("CreateHardLinkW", CreateHardLinkW as *const () as usize),
        ("FindFirstFileExW", FindFirstFileExW as *const () as usize),
        ("GetDiskFreeSpaceW", GetDiskFreeSpaceW as *const () as usize),
        ("GetDiskFreeSpaceExW", GetDiskFreeSpaceExW as *const () as usize),
        ("GetLogicalDriveStringsW", GetLogicalDriveStringsW as *const () as usize),
        ("GlobalMemoryStatusEx", GlobalMemoryStatusEx as *const () as usize),
        ("GetLargePageMinimum", GetLargePageMinimum as *const () as usize),
        ("GetVersion", GetVersion as *const () as usize),
        ("GetComputerNameExW", GetComputerNameExW as *const () as usize),
        ("SetErrorMode", SetErrorMode as *const () as usize),
        ("GetErrorMode", GetErrorMode as *const () as usize),
        ("GetThreadContext", GetThreadContext as *const () as usize),
        ("SetThreadContext", SetThreadContext as *const () as usize),
        ("CancelIo", CancelIo as *const () as usize),
        ("CancelIoEx", CancelIoEx as *const () as usize),
        ("GetQueuedCompletionStatusEx", GetQueuedCompletionStatusEx as *const () as usize),
        ("SetConsoleCP", SetConsoleCP as *const () as usize),
        ("SetConsoleOutputCP", SetConsoleOutputCP as *const () as usize),
        ("GetNumberOfConsoleInputEvents", GetNumberOfConsoleInputEvents as *const () as usize),
        ("SetProcessPriorityBoost", SetProcessPriorityBoost as *const () as usize),
        ("WerGetFlags", WerGetFlags as *const () as usize),
        ("WerSetFlags", WerSetFlags as *const () as usize),
        ("AddVectoredContinueHandler", AddVectoredContinueHandler as *const () as usize),
        ("RemoveVectoredContinueHandler", RemoveVectoredContinueHandler as *const () as usize),
        ("GetSystemTimes", GetSystemTimes as *const () as usize),
        ("ExpandEnvironmentStringsW", ExpandEnvironmentStringsW as *const () as usize),
        ("FindFirstFileA", FindFirstFileA as *const () as usize),
        ("FindNextFileA", FindNextFileA as *const () as usize),
        ("GetFileAttributesExA", GetFileAttributesExA as *const () as usize),
        ("GetVersionExA", GetVersionExA as *const () as usize),
        ("GetConsoleWindow", GetConsoleWindow as *const () as usize),
        ("VerSetConditionMask", VerSetConditionMask as *const () as usize),
        ("VerifyVersionInfoW", VerifyVersionInfoW as *const () as usize),
        ("WaitForMultipleObjectsEx", WaitForMultipleObjectsEx as *const () as usize),
        ("QueueUserAPC", QueueUserAPC as *const () as usize),
        ("GetActiveProcessorCount", GetActiveProcessorCount as *const () as usize),
        ("QueryInformationJobObject", QueryInformationJobObject as *const () as usize),
        ("SystemTimeToTzSpecificLocalTime", SystemTimeToTzSpecificLocalTime as *const () as usize),
        ("GetDateFormatW", GetDateFormatW as *const () as usize),
        ("GetTimeFormatW", GetTimeFormatW as *const () as usize),
        ("GetUserDefaultUILanguage", GetUserDefaultUILanguage as *const () as usize),
        ("InitOnceBeginInitialize", InitOnceBeginInitialize as *const () as usize),
        ("InitOnceComplete", InitOnceComplete as *const () as usize),
        ("GetFileTime", GetFileTime as *const () as usize),
        ("SetDefaultDllDirectories", SetDefaultDllDirectories as *const () as usize),
        ("SetDllDirectoryW", SetDllDirectoryW as *const () as usize),
        ("SetProcessDEPPolicy", SetProcessDEPPolicy as *const () as usize),
        ("IsWow64Process", IsWow64Process as *const () as usize),
        ("GetSystemDefaultLangID", GetSystemDefaultLangID as *const () as usize),
        ("GetUserDefaultLangID", GetUserDefaultLangID as *const () as usize),
        ("GetUserDefaultLocaleName", GetUserDefaultLocaleName as *const () as usize),
        ("IsValidLocaleName", IsValidLocaleName as *const () as usize),
        ("LCIDToLocaleName", LCIDToLocaleName as *const () as usize),
        ("LocaleNameToLCID", LocaleNameToLCID as *const () as usize),
        ("CompareStringEx", CompareStringEx as *const () as usize),
        ("RtlCaptureStackBackTrace", RtlCaptureStackBackTrace as *const () as usize),
        ("SetThreadDescription", SetThreadDescription as *const () as usize),
        ("SetProcessMitigationPolicy", SetProcessMitigationPolicy as *const () as usize),
        ("GetCurrentPackageId", GetCurrentPackageId as *const () as usize),
        ("GetProcessId", GetProcessId as *const () as usize),
        ("GetCompressedFileSizeA", GetCompressedFileSizeA as *const () as usize),
        ("GetCompressedFileSizeW", GetCompressedFileSizeW as *const () as usize),
        ("GetTempPath2W", GetTempPath2W as *const () as usize),
        ("GetLongPathNameW", GetLongPathNameW as *const () as usize),
        ("GetLocaleInfoW", GetLocaleInfoW as *const () as usize),
        ("GetLocaleInfoA", GetLocaleInfoA as *const () as usize),
        ("GetLocaleInfoEx", GetLocaleInfoEx as *const () as usize),
        ("CreateToolhelp32Snapshot", CreateToolhelp32Snapshot as *const () as usize),
        ("Module32FirstW", Module32FirstW as *const () as usize),
        ("Module32NextW", Module32NextW as *const () as usize),
        ("FindResourceW", FindResourceW as *const () as usize),
        ("FindResourceA", FindResourceW as *const () as usize),
        ("FindResourceExW", FindResourceExW as *const () as usize),
        ("LoadResource", LoadResource as *const () as usize),
        ("LockResource", LockResource as *const () as usize),
        ("SizeofResource", SizeofResource as *const () as usize),
        ("GetProcessAffinityMask", GetProcessAffinityMask as *const () as usize),
        ("SetProcessAffinityMask", SetProcessAffinityMask as *const () as usize),
        ("SetThreadAffinityMask", SetThreadAffinityMask as *const () as usize),
        ("GetProcessTimes", GetProcessTimes as *const () as usize),
        ("GetTimeZoneInformation", GetTimeZoneInformation as *const () as usize),
        ("FileTimeToLocalFileTime", FileTimeToLocalFileTime as *const () as usize),
        ("LocalFileTimeToFileTime", LocalFileTimeToFileTime as *const () as usize),
        ("FileTimeToSystemTime", FileTimeToSystemTime as *const () as usize),
        ("SystemTimeToFileTime", SystemTimeToFileTime as *const () as usize),
        ("FileTimeToDosDateTime", FileTimeToDosDateTime as *const () as usize),
        ("DosDateTimeToFileTime", DosDateTimeToFileTime as *const () as usize),
        ("CompareFileTime", CompareFileTime as *const () as usize),
        ("DeviceIoControl", DeviceIoControl as *const () as usize),
        ("FindFirstStreamW", FindFirstStreamW as *const () as usize),
        ("FindNextStreamW", FindNextStreamW as *const () as usize),
        ("OpenProcess", OpenProcess as *const () as usize),
        ("GetExitCodeProcess", GetExitCodeProcess as *const () as usize),
        ("CreatePipe", CreatePipe as *const () as usize),
        ("CreateWaitableTimerExW", CreateWaitableTimerExW as *const () as usize),
        ("SetWaitableTimer", SetWaitableTimer as *const () as usize),
        ("InitializeProcThreadAttributeList", InitializeProcThreadAttributeList as *const () as usize),
        ("UpdateProcThreadAttribute", UpdateProcThreadAttribute as *const () as usize),
        ("DeleteProcThreadAttributeList", DeleteProcThreadAttributeList as *const () as usize),
    ];
    reg.register_many("kernel32.dll", k32);
    reg.register_many("kernelbase.dll", k32);
    reg.register_many("bcryptprimitives.dll", &[("ProcessPrng", ProcessPrng as *const () as usize)]);
    reg.register_many("userenv.dll", &[("GetUserProfileDirectoryW", GetUserProfileDirectoryW as *const () as usize)]);
    reg.register_many(
        "secur32.dll",
        &[
            ("InitSecurityInterfaceA", InitSecurityInterfaceA as *const () as usize),
            ("InitSecurityInterfaceW", InitSecurityInterfaceA as *const () as usize),
        ],
    );
    reg.register_many(
        "sspicli.dll",
        &[
            ("InitSecurityInterfaceA", InitSecurityInterfaceA as *const () as usize),
            ("InitSecurityInterfaceW", InitSecurityInterfaceA as *const () as usize),
        ],
    );
    reg.register_many("dbghelp.dll", &[("ImageNtHeader", ImageNtHeader as *const () as usize)]);
    reg.register_many(
        "version.dll",
        &[
            ("GetFileVersionInfoSizeW", GetFileVersionInfoSizeW as *const () as usize),
            ("GetFileVersionInfoSizeA", GetFileVersionInfoSizeW as *const () as usize),
            ("GetFileVersionInfoW", GetFileVersionInfoW as *const () as usize),
            ("GetFileVersionInfoA", GetFileVersionInfoW as *const () as usize),
            ("VerQueryValueW", VerQueryValueW as *const () as usize),
            ("VerQueryValueA", VerQueryValueW as *const () as usize),
        ],
    );
    reg.register_many(
        "oleaut32.dll",
        &[
            ("SysAllocString", SysAllocString as *const () as usize),
            ("SysAllocStringLen", SysAllocStringLen as *const () as usize),
            ("SysAllocStringByteLen", SysAllocStringByteLen as *const () as usize),
            ("SysFreeString", SysFreeString as *const () as usize),
            ("SysStringLen", SysStringLen as *const () as usize),
            ("SysStringByteLen", SysStringByteLen as *const () as usize),
            ("VariantInit", VariantInit as *const () as usize),
            ("VariantClear", VariantClear as *const () as usize),
            ("VariantCopy", VariantCopy as *const () as usize),
        ],
    );
    // Standard Windows OLEAUT32.DLL ordinals (used directly by 7-Zip, COM, MSVC apps!)
    reg.register_ordinals(
        "oleaut32.dll",
        &[
            (2, SysAllocString as *const () as usize),
            (4, SysAllocStringLen as *const () as usize),
            (6, SysFreeString as *const () as usize),
            (7, SysStringLen as *const () as usize),
            (8, VariantInit as *const () as usize),
            (9, VariantClear as *const () as usize),
            (10, VariantCopy as *const () as usize),
            (149, SysStringByteLen as *const () as usize),
            (150, SysAllocStringByteLen as *const () as usize),
        ],
    );
    reg.register_many(
        "advapi32.dll",
        &[
            ("OpenProcessToken", OpenProcessToken as *const () as usize),
            ("OpenThreadToken", OpenThreadToken as *const () as usize),
            ("LookupPrivilegeValueW", LookupPrivilegeValueW as *const () as usize),
            ("AdjustTokenPrivileges", AdjustTokenPrivileges as *const () as usize),
            ("AllocateAndInitializeSid", AllocateAndInitializeSid as *const () as usize),
            ("FreeSid", FreeSid as *const () as usize),
            ("CheckTokenMembership", CheckTokenMembership as *const () as usize),
            ("GetFileSecurityW", GetFileSecurityW as *const () as usize),
            ("SetFileSecurityW", SetFileSecurityW as *const () as usize),
            ("LsaOpenPolicy", LsaOpenPolicy as *const () as usize),
            ("LsaClose", LsaClose as *const () as usize),
            ("LookupAccountNameW", LookupAccountNameW as *const () as usize),
        ],
    );
    let _ = WAIT_OBJECT_0;
}

}
pub use __win_abi_impl::*;
