//! Native `extern "win64"` `ucrtbase.dll` / `msvcrt.dll` / `vcruntime140.dll` CRT implementation.

#[obuntu_win_abi_macro::win_abi_mod]
mod __win_abi_impl {
use obuntu_win_ntdll::{RtlAllocateHeap, RtlFreeHeap, RtlReAllocateHeap, RtlSizeHeap};
use obuntu_win_runtime::apiset::SymbolRegistry;
use obuntu_win_runtime::vfs::read_cstr;
use obuntu_win_runtime::WinRuntime;
use std::ffi::c_void;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::sync::{Mutex, OnceLock};

#[repr(C)]
struct WinFile {
    kind: u32, // 0=stdin, 1=stdout, 2=stderr, 3=file
    eof: u8,
    err: u8,
    file: Option<Mutex<File>>,
}

static STD_FILES: OnceLock<[usize; 3]> = OnceLock::new();
/// Contiguous 3-slot `FILE _iob[3]` array (each slot 48 bytes matching legacy MSVCRT `struct _iobuf`!)
/// so `&_iob[0]`, `&_iob[1]`, `&_iob[2]` work when indexed by offset 48!
#[repr(C)]
struct MsvcrtIobSlot {
    ptr: usize,
    cnt: i32,
    _pad0: u32,
    base: usize,
    flag: i32,
    fd: i32,
    charbuf: i32,
    bufsiz: i32,
    tmpfname: usize,
}
static mut MSVCRT_IOB: [MsvcrtIobSlot; 3] = [
    MsvcrtIobSlot { ptr: 0, cnt: 0, _pad0: 0, base: 0, flag: 0, fd: 0, charbuf: 0, bufsiz: 0, tmpfname: 0 },
    MsvcrtIobSlot { ptr: 0, cnt: 0, _pad0: 0, base: 0, flag: 0, fd: 1, charbuf: 0, bufsiz: 0, tmpfname: 0 },
    MsvcrtIobSlot { ptr: 0, cnt: 0, _pad0: 0, base: 0, flag: 0, fd: 2, charbuf: 0, bufsiz: 0, tmpfname: 0 },
];
static ARGC_STORAGE: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(1);
static ARGV_STORAGE: OnceLock<usize> = OnceLock::new();
static WARGV_STORAGE: OnceLock<usize> = OnceLock::new();
static ENV_STORAGE: OnceLock<usize> = OnceLock::new();
static WENV_STORAGE: OnceLock<usize> = OnceLock::new();
static ATEXIT_FNS: OnceLock<Mutex<Vec<extern "win64" fn()>>> = OnceLock::new();
static FMODE_VAL: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0x4000);
static COMMODE_VAL: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);
static STDIN_EOF: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static TIMEZONE_VAL: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);
static mut INITENV_PTR: usize = 0;
static RAND_STATE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);

thread_local! {
    static CRT_ERRNO: std::cell::Cell<i32> = const { std::cell::Cell::new(0) };
}

fn std_files() -> &'static [usize; 3] {
    STD_FILES.get_or_init(|| {
        let f0 = Box::into_raw(Box::new(WinFile { kind: 0, eof: 0, err: 0, file: None })) as usize;
        let f1 = Box::into_raw(Box::new(WinFile { kind: 1, eof: 0, err: 0, file: None })) as usize;
        let f2 = Box::into_raw(Box::new(WinFile { kind: 2, eof: 0, err: 0, file: None })) as usize;
        [f0, f1, f2]
    })
}

pub extern "win64" fn __acrt_iob_func(idx: u32) -> *mut c_void {
    let files = std_files();
    files.get(idx as usize).copied().unwrap_or(files[1]) as *mut c_void
}

pub extern "win64" fn __iob_func() -> *mut c_void {
    std::ptr::addr_of_mut!(MSVCRT_IOB) as *mut c_void
}

fn stream_kind(stream: *mut c_void) -> Option<u32> {
    if stream.is_null() { return None; }
    let addr = stream as usize;
    let iob_base = std::ptr::addr_of!(MSVCRT_IOB) as usize;
    let slot_sz = std::mem::size_of::<MsvcrtIobSlot>();
    if addr >= iob_base && addr < iob_base + slot_sz * 3 {
        let idx = (addr - iob_base) / slot_sz;
        return Some(idx as u32);
    }
    let wf = unsafe { &*(stream as *const WinFile) };
    Some(wf.kind)
}

pub extern "win64" fn _errno() -> *mut i32 {
    CRT_ERRNO.with(|c| c.as_ptr())
}

// ---------- Memory & Heap ----------

pub extern "win64" fn crt_malloc(sz: usize) -> *mut u8 {
    RtlAllocateHeap(0x10000, 0, sz)
}
pub extern "win64" fn crt_calloc(n: usize, sz: usize) -> *mut u8 {
    RtlAllocateHeap(0x10000, 0x08, n.saturating_mul(sz))
}
pub extern "win64" fn crt_realloc(p: *mut u8, sz: usize) -> *mut u8 {
    RtlReAllocateHeap(0x10000, 0, p, sz)
}
pub extern "win64" fn crt_free(p: *mut u8) {
    let _ = RtlFreeHeap(0x10000, 0, p);
}
pub extern "win64" fn crt_msize(p: *mut u8) -> usize {
    RtlSizeHeap(0x10000, 0, p)
}

pub extern "win64" fn crt_memcpy(dst: *mut u8, src: *const u8, n: usize) -> *mut u8 {
    if !dst.is_null() && !src.is_null() && n > 0 {
        unsafe { std::ptr::copy_nonoverlapping(src, dst, n) };
    }
    dst
}
pub extern "win64" fn crt_memmove(dst: *mut u8, src: *const u8, n: usize) -> *mut u8 {
    if !dst.is_null() && !src.is_null() && n > 0 {
        unsafe { std::ptr::copy(src, dst, n) };
    }
    dst
}
pub extern "win64" fn crt_memset(dst: *mut u8, val: i32, n: usize) -> *mut u8 {
    if !dst.is_null() && n > 0 {
        unsafe { std::ptr::write_bytes(dst, val as u8, n) };
    }
    dst
}
pub extern "win64" fn crt_memcmp(a: *const u8, b: *const u8, n: usize) -> i32 {
    if a.is_null() || b.is_null() { return 0; }
    let sa = unsafe { std::slice::from_raw_parts(a, n) };
    let sb = unsafe { std::slice::from_raw_parts(b, n) };
    match sa.cmp(sb) {
        std::cmp::Ordering::Less => -1,
        std::cmp::Ordering::Equal => 0,
        std::cmp::Ordering::Greater => 1,
    }
}

// ---------- Strings ----------

pub extern "win64" fn crt_strlen(s: *const u8) -> usize {
    if s.is_null() { return 0; }
    let mut i = 0;
    while unsafe { *s.add(i) } != 0 { i += 1; }
    i
}

pub extern "win64" fn crt_strcmp(a: *const u8, b: *const u8) -> i32 {
    let sa = unsafe { read_cstr(a) };
    let sb = unsafe { read_cstr(b) };
    match sa.as_bytes().cmp(sb.as_bytes()) {
        std::cmp::Ordering::Less => -1,
        std::cmp::Ordering::Equal => 0,
        std::cmp::Ordering::Greater => 1,
    }
}

pub extern "win64" fn crt_strncmp(a: *const u8, b: *const u8, n: usize) -> i32 {
    if a.is_null() || b.is_null() || n == 0 { return 0; }
    for i in 0..n {
        let ca = unsafe { *a.add(i) };
        let cb = unsafe { *b.add(i) };
        if ca != cb { return (ca as i32) - (cb as i32); }
        if ca == 0 { return 0; }
    }
    0
}

pub extern "win64" fn crt_stricmp(a: *const u8, b: *const u8) -> i32 {
    let sa = unsafe { read_cstr(a) }.to_ascii_lowercase();
    let sb = unsafe { read_cstr(b) }.to_ascii_lowercase();
    match sa.as_bytes().cmp(sb.as_bytes()) {
        std::cmp::Ordering::Less => -1,
        std::cmp::Ordering::Equal => 0,
        std::cmp::Ordering::Greater => 1,
    }
}

pub extern "win64" fn crt_strcpy(dst: *mut u8, src: *const u8) -> *mut u8 {
    let len = crt_strlen(src);
    crt_memcpy(dst, src, len + 1)
}

pub extern "win64" fn crt_wcslen(s: *const u16) -> usize {
    if s.is_null() { return 0; }
    let mut i = 0;
    while unsafe { *s.add(i) } != 0 { i += 1; }
    i
}

// ---------- Stdio ----------

pub extern "win64" fn crt_puts(s: *const u8) -> i32 {
    let text = unsafe { read_cstr(s) };
    let _ = writeln!(std::io::stdout(), "{text}");
    let _ = std::io::stdout().flush();
    0
}

pub extern "win64" fn crt_putchar(ch: i32) -> i32 {
    let b = [ch as u8];
    let _ = std::io::stdout().write_all(&b);
    let _ = std::io::stdout().flush();
    ch
}

pub extern "win64" fn crt_fputs(s: *const u8, stream: *mut c_void) -> i32 {
    let text = unsafe { read_cstr(s) };
    let n = crt_fwrite(text.as_ptr(), 1, text.len(), stream);
    if n == text.len() { 0 } else { -1 }
}

pub extern "win64" fn crt_fopen(path: *const u8, mode: *const u8) -> *mut c_void {
    let p = unsafe { read_cstr(path) };
    let m = unsafe { read_cstr(mode) };
    let host = WinRuntime::global().vfs.resolve_to_host(&p);
    let mut opts = OpenOptions::new();
    if m.contains('w') {
        opts.write(true).create(true).truncate(true);
        if m.contains('+') { opts.read(true); }
    } else if m.contains('a') {
        opts.append(true).create(true);
        if m.contains('+') { opts.read(true); }
    } else {
        opts.read(true);
        if m.contains('+') { opts.write(true); }
    }
    match opts.open(&host) {
        Ok(f) => Box::into_raw(Box::new(WinFile {
            kind: 3,
            eof: 0,
            err: 0,
            file: Some(Mutex::new(f)),
        })) as *mut c_void,
        Err(_) => std::ptr::null_mut(),
    }
}

pub extern "win64" fn crt_fclose(stream: *mut c_void) -> i32 {
    if stream.is_null() { return -1; }
    let wf = unsafe { &*(stream as *const WinFile) };
    if wf.kind == 3 {
        let _ = unsafe { Box::from_raw(stream as *mut WinFile) };
    }
    0
}

pub extern "win64" fn crt_fwrite(ptr: *const u8, size: usize, count: usize, stream: *mut c_void) -> usize {
    if ptr.is_null() || size == 0 || count == 0 { return 0; }
    let total = size.saturating_mul(count);
    obuntu_win_runtime::seh::ensure_lazy_range_resident(ptr as usize, total);
    let slice = unsafe { std::slice::from_raw_parts(ptr, total) };
    let kind = stream_kind(stream).unwrap_or(1);
    let res = match kind {
        1 => { let r = std::io::stdout().write(slice); let _ = std::io::stdout().flush(); r }
        2 => { let r = std::io::stderr().write(slice); let _ = std::io::stderr().flush(); r }
        3 => {
            let wf = unsafe { &mut *(stream as *mut WinFile) };
            wf.file.as_ref().unwrap().lock().unwrap().write(slice)
        }
        _ => return 0,
    };
    match res {
        Ok(n) => n / size,
        Err(_) => 0,
    }
}

pub extern "win64" fn crt_fread(ptr: *mut u8, size: usize, count: usize, stream: *mut c_void) -> usize {
    if ptr.is_null() || size == 0 || count == 0 || stream.is_null() { return 0; }
    let total = size.saturating_mul(count);
    obuntu_win_runtime::seh::ensure_lazy_range_resident(ptr as usize, total);
    let slice = unsafe { std::slice::from_raw_parts_mut(ptr, total) };
    let kind = stream_kind(stream).unwrap_or(0);
    let res = match kind {
        0 => std::io::stdin().read(slice),
        3 => {
            let wf = unsafe { &mut *(stream as *mut WinFile) };
            wf.file.as_ref().unwrap().lock().unwrap().read(slice)
        }
        _ => return 0,
    };
    match res {
        Ok(0) => {
            if kind == 0 {
                STDIN_EOF.store(true, std::sync::atomic::Ordering::Release);
            } else if kind == 3 {
                unsafe { (*(stream as *mut WinFile)).eof = 1 };
            }
            0
        }
        Ok(n) => n / size,
        Err(_) => {
            if kind == 3 { unsafe { (*(stream as *mut WinFile)).err = 1 }; }
            0
        }
    }
}

pub extern "win64" fn crt_fflush(stream: *mut c_void) -> i32 {
    if stream.is_null() {
        let _ = std::io::stdout().flush();
        let _ = std::io::stderr().flush();
        return 0;
    }
    match stream_kind(stream).unwrap_or(1) {
        1 => { let _ = std::io::stdout().flush(); }
        2 => { let _ = std::io::stderr().flush(); }
        3 => {
            let wf = unsafe { &*(stream as *const WinFile) };
            let _ = wf.file.as_ref().unwrap().lock().unwrap().flush();
        }
        _ => {}
    }
    0
}

pub extern "win64" fn crt_fputc(ch: i32, stream: *mut c_void) -> i32 {
    let b = [ch as u8];
    if crt_fwrite(b.as_ptr(), 1, 1, stream) == 1 { ch & 0xFF } else { -1 }
}

pub extern "win64" fn crt_fgetc(stream: *mut c_void) -> i32 {
    let mut b = [0u8; 1];
    if crt_fread(b.as_mut_ptr(), 1, 1, stream) == 1 { b[0] as i32 } else { -1 }
}

pub extern "win64" fn crt_fgets(buf: *mut u8, max: i32, stream: *mut c_void) -> *mut u8 {
    if buf.is_null() || max <= 1 { return std::ptr::null_mut(); }
    let mut n = 0usize;
    while n + 1 < max as usize {
        let c = crt_fgetc(stream);
        if c < 0 { break; }
        unsafe { *buf.add(n) = c as u8 };
        n += 1;
        if c as u8 == b'\n' { break; }
    }
    if n == 0 { return std::ptr::null_mut(); }
    unsafe { *buf.add(n) = 0 };
    buf
}

pub extern "win64" fn crt_feof(stream: *mut c_void) -> i32 {
    match stream_kind(stream) {
        Some(0) => if STDIN_EOF.load(std::sync::atomic::Ordering::Acquire) { 1 } else { 0 },
        Some(3) => unsafe { (*(stream as *const WinFile)).eof as i32 },
        _ => 0,
    }
}
pub extern "win64" fn crt_ferror(stream: *mut c_void) -> i32 {
    if stream_kind(stream) == Some(3) { unsafe { (*(stream as *const WinFile)).err as i32 } } else { 0 }
}
pub extern "win64" fn crt_clearerr(stream: *mut c_void) {
    match stream_kind(stream) {
        Some(0) => STDIN_EOF.store(false, std::sync::atomic::Ordering::Release),
        Some(3) => unsafe {
            (*(stream as *mut WinFile)).eof = 0;
            (*(stream as *mut WinFile)).err = 0;
        },
        _ => {}
    }
}
pub extern "win64" fn crt_fileno(stream: *mut c_void) -> i32 {
    match stream_kind(stream) {
        Some(0) => 0,
        Some(1) => 1,
        Some(2) => 2,
        _ => 3,
    }
}
pub extern "win64" fn crt_isatty(fd: i32) -> i32 {
    if fd == 0 || fd == 1 || fd == 2 { 0 } else { 0 }
}
pub extern "win64" fn crt_setmode(_fd: i32, _mode: i32) -> i32 { 0x8000 }
pub extern "win64" fn crt_lock_file(_s: *mut c_void) {}
pub extern "win64" fn crt_unlock_file(_s: *mut c_void) {}
static FD_TO_HANDLE: OnceLock<Mutex<std::collections::HashMap<i32, usize>>> = OnceLock::new();
static NEXT_CRT_FD: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(3);

fn fd_map() -> &'static Mutex<std::collections::HashMap<i32, usize>> {
    FD_TO_HANDLE.get_or_init(|| Mutex::new(std::collections::HashMap::new()))
}

pub extern "win64" fn crt_open_osfhandle(osfhandle: usize, _flags: i32) -> i32 {
    let fd = NEXT_CRT_FD.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    fd_map().lock().unwrap().insert(fd, osfhandle);
    fd
}

pub extern "win64" fn crt_dup(fd: i32) -> i32 {
    let h = fd_map().lock().unwrap().get(&fd).copied();
    let Some(old_h) = h else {
        if (0..=2).contains(&fd) {
            return crt_open_osfhandle(0x10 + (fd as usize) * 4, 0);
        }
        return -1;
    };
    let rt = WinRuntime::global();
    let new_h = if let Some(obuntu_win_runtime::handles::KernelObject::File(fh)) = rt.handles.get(old_h) {
        if let Ok(cloned) = fh.file.lock().unwrap().try_clone() {
            rt.handles.insert(obuntu_win_runtime::handles::KernelObject::File(std::sync::Arc::new(
                obuntu_win_runtime::handles::FileHandleData {
                    file: std::sync::Mutex::new(cloned),
                    host_path: fh.host_path.clone(),
                    writable: fh.writable,
                    executable: fh.executable,
                },
            )))
        } else {
            old_h
        }
    } else {
        old_h
    };
    crt_open_osfhandle(new_h, 0)
}

pub extern "win64" fn crt_dup2(old_fd: i32, new_fd: i32) -> i32 {
    if old_fd == new_fd {
        return new_fd;
    }
    let old_h = fd_map().lock().unwrap().get(&old_fd).copied().unwrap_or_else(|| {
        if (0..=2).contains(&old_fd) { 0x10 + (old_fd as usize) * 4 } else { 0 }
    });
    if old_h == 0 {
        return -1;
    }
    let rt = WinRuntime::global();
    let dup_h = if let Some(obuntu_win_runtime::handles::KernelObject::File(fh)) = rt.handles.get(old_h) {
        if let Ok(cloned) = fh.file.lock().unwrap().try_clone() {
            rt.handles.insert(obuntu_win_runtime::handles::KernelObject::File(std::sync::Arc::new(
                obuntu_win_runtime::handles::FileHandleData {
                    file: std::sync::Mutex::new(cloned),
                    host_path: fh.host_path.clone(),
                    writable: fh.writable,
                    executable: fh.executable,
                },
            )))
        } else {
            old_h
        }
    } else {
        old_h
    };
    if let Some(prev) = fd_map().lock().unwrap().insert(new_fd, dup_h) {
        if prev != dup_h && prev != 0x10 && prev != 0x14 && prev != 0x18 {
            let _ = crate::kernel32_impl::CloseHandle(prev);
        }
    }
    new_fd
}

pub extern "win64" fn crt_close_fd(fd: i32) -> i32 {
    if let Some(h) = fd_map().lock().unwrap().remove(&fd) {
        if h != 0x10 && h != 0x14 && h != 0x18 {
            let _ = crate::kernel32_impl::CloseHandle(h);
        }
    }
    0
}

pub extern "win64" fn crt_read_fd(fd: i32, buf: *mut u8, count: u32) -> i32 {
    let h = match fd_map().lock().unwrap().get(&fd).copied() {
        Some(h) => h,
        None if fd == 0 => 0x10,
        None => return -1,
    };
    let mut n = 0u32;
    if crate::kernel32_impl::ReadFile(h, buf, count, &mut n, std::ptr::null_mut()) != 0 {
        n as i32
    } else {
        -1
    }
}

pub extern "win64" fn crt_waccess(path: *const u16, _mode: i32) -> i32 {
    let s = unsafe { obuntu_win_runtime::vfs::read_utf16z(path) };
    if WinRuntime::global().vfs.resolve_to_host(&s).exists() { 0 } else { -1 }
}

pub extern "win64" fn crt_getdrive() -> i32 { 3 } // C:
pub extern "win64" fn crt_putenv(entry: *const u8) -> i32 {
    if entry.is_null() { return -1; }
    let s = unsafe { read_cstr(entry) };
    if let Some((k, v)) = s.split_once('=') {
        let upper = k.to_ascii_uppercase();
        let mut vars = WinRuntime::global().env_vars.lock().unwrap();
        vars.retain(|(ek, _)| ek.to_ascii_uppercase() != upper);
        if !v.is_empty() {
            vars.push((k.to_string(), v.to_string()));
        }
    }
    0
}

pub extern "win64" fn crt_signal(_sig: i32, _handler: usize) -> usize { 0 }

pub extern "win64" fn crt_wcsncmp(a: *const u16, b: *const u16, n: usize) -> i32 {
    if a.is_null() || b.is_null() || n == 0 { return 0; }
    for i in 0..n {
        let ca = unsafe { *a.add(i) };
        let cb = unsafe { *b.add(i) };
        if ca != cb { return (ca as i32) - (cb as i32); }
        if ca == 0 { return 0; }
    }
    0
}

pub extern "win64" fn crt_vsnprintf(buf: *mut u8, cap: usize, fmt: *const u8, va_list: *const u64) -> i32 {
    __stdio_common_vsprintf(0, buf, cap, fmt, std::ptr::null_mut(), va_list)
}

pub extern "win64" fn crt_vscprintf(fmt: *const u8, va_list: *const u64) -> i32 {
    let f = unsafe { read_cstr(fmt) };
    let args = if va_list.is_null() {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(va_list, 8) }.to_vec()
    };
    format_win_printf(&f, &args).len() as i32
}

pub extern "win64" fn crt_get_osfhandle(fd: i32) -> usize {
    match fd {
        0 => 0x10,
        1 => 0x14,
        2 => 0x18,
        other => fd_map().lock().unwrap().get(&other).copied().unwrap_or(usize::MAX),
    }
}
pub extern "win64" fn crt_write_fd(fd: i32, buf: *const u8, count: u32) -> i32 {
    if let Some(h) = fd_map().lock().unwrap().get(&fd).copied() {
        if h == 0x14 {
            return crt_fwrite(buf, 1, count as usize, __acrt_iob_func(1)) as i32;
        }
        if h == 0x18 {
            return crt_fwrite(buf, 1, count as usize, __acrt_iob_func(2)) as i32;
        }
        let mut n = 0u32;
        return if crate::kernel32_impl::WriteFile(h, buf, count, &mut n, std::ptr::null_mut()) != 0 {
            n as i32
        } else {
            -1
        };
    }
    match fd {
        1 => crt_fwrite(buf, 1, count as usize, __acrt_iob_func(1)) as i32,
        2 => crt_fwrite(buf, 1, count as usize, __acrt_iob_func(2)) as i32,
        _ => -1,
    }
}
pub extern "win64" fn crt_wfopen(path: *const u16, mode: *const u16) -> *mut c_void {
    let p = unsafe { obuntu_win_runtime::vfs::read_utf16z(path) };
    let m = unsafe { obuntu_win_runtime::vfs::read_utf16z(mode) };
    let mut pb = p.into_bytes(); pb.push(0);
    let mut mb = m.into_bytes(); mb.push(0);
    crt_fopen(pb.as_ptr(), mb.as_ptr())
}

pub extern "win64" fn crt_fseek(stream: *mut c_void, off: i32, origin: i32) -> i32 {
    if stream.is_null() { return -1; }
    let wf = unsafe { &*(stream as *const WinFile) };
    if wf.kind != 3 { return -1; }
    let sf = match origin {
        0 => SeekFrom::Start(off.max(0) as u64),
        1 => SeekFrom::Current(off as i64),
        2 => SeekFrom::End(off as i64),
        _ => return -1,
    };
    if wf.file.as_ref().unwrap().lock().unwrap().seek(sf).is_ok() { 0 } else { -1 }
}

pub extern "win64" fn crt_ftell(stream: *mut c_void) -> i32 {
    if stream.is_null() { return -1; }
    let wf = unsafe { &*(stream as *const WinFile) };
    if wf.kind != 3 { return -1; }
    wf.file.as_ref().unwrap().lock().unwrap().stream_position().map(|p| p as i32).unwrap_or(-1)
}

/// Formats a printf-style string using up to 6 positional u64 arguments (Win64 va_list or direct).
fn format_win_printf(fmt: &str, args: &[u64]) -> String {
    let mut out = String::with_capacity(fmt.len() + 32);
    let bytes = fmt.as_bytes();
    let mut i = 0;
    let mut arg_idx = 0;
    while i < bytes.len() {
        if bytes[i] != b'%' {
            out.push(bytes[i] as char);
            i += 1;
            continue;
        }
        i += 1;
        if i >= bytes.len() { break; }
        if bytes[i] == b'%' {
            out.push('%');
            i += 1;
            continue;
        }
        // Skip flags, width, precision, length modifiers
        while i < bytes.len() && b"-+ #0123456789.*lhjzIt".contains(&bytes[i]) {
            i += 1;
        }
        if i >= bytes.len() { break; }
        let spec = bytes[i] as char;
        i += 1;
        let val = args.get(arg_idx).copied().unwrap_or(0);
        arg_idx += 1;
        match spec {
            'd' | 'i' => out.push_str(&(val as i64).to_string()),
            'u' => out.push_str(&val.to_string()),
            'x' => out.push_str(&format!("{val:x}")),
            'X' => out.push_str(&format!("{val:X}")),
            'p' => out.push_str(&format!("0x{val:016x}")),
            'c' => out.push((val as u8) as char),
            's' => {
                if val != 0 {
                    out.push_str(&unsafe { read_cstr(val as *const u8) });
                } else {
                    out.push_str("(null)");
                }
            }
            'f' | 'g' | 'e' => {
                let f = f64::from_bits(val);
                out.push_str(&format!("{f:.4}"));
            }
            _ => out.push(spec),
        }
    }
    out
}

pub extern "win64" fn crt_printf(fmt: *const u8, a1: u64, a2: u64, a3: u64) -> i32 {
    let f = unsafe { read_cstr(fmt) };
    let formatted = format_win_printf(&f, &[a1, a2, a3]);
    let _ = std::io::stdout().write_all(formatted.as_bytes());
    let _ = std::io::stdout().flush();
    formatted.len() as i32
}

pub extern "win64" fn crt_fprintf(stream: *mut c_void, fmt: *const u8, a1: u64, a2: u64) -> i32 {
    let f = unsafe { read_cstr(fmt) };
    let formatted = format_win_printf(&f, &[a1, a2]);
    let _ = crt_fwrite(formatted.as_ptr(), 1, formatted.len(), stream);
    formatted.len() as i32
}

pub extern "win64" fn crt_snprintf(buf: *mut u8, cap: usize, fmt: *const u8, a1: u64) -> i32 {
    let f = unsafe { read_cstr(fmt) };
    let formatted = format_win_printf(&f, &[a1]);
    if !buf.is_null() && cap > 0 {
        let n = formatted.len().min(cap - 1);
        unsafe {
            std::ptr::copy_nonoverlapping(formatted.as_ptr(), buf, n);
            *buf.add(n) = 0;
        }
    }
    formatted.len() as i32
}

pub extern "win64" fn __stdio_common_vfprintf(
    _opts: u64,
    stream: *mut c_void,
    fmt: *const u8,
    _locale: *mut c_void,
    va_list: *const u64,
) -> i32 {
    let f = unsafe { read_cstr(fmt) };
    let args = if va_list.is_null() {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(va_list, 8) }.to_vec()
    };
    let formatted = format_win_printf(&f, &args);
    let _ = crt_fwrite(formatted.as_ptr(), 1, formatted.len(), stream);
    formatted.len() as i32
}

pub extern "win64" fn __stdio_common_vsprintf(
    _opts: u64,
    buf: *mut u8,
    cap: usize,
    fmt: *const u8,
    _locale: *mut c_void,
    va_list: *const u64,
) -> i32 {
    let f = unsafe { read_cstr(fmt) };
    let args = if va_list.is_null() {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(va_list, 8) }.to_vec()
    };
    let formatted = format_win_printf(&f, &args);
    if !buf.is_null() && cap > 0 {
        let n = formatted.len().min(cap - 1);
        unsafe {
            std::ptr::copy_nonoverlapping(formatted.as_ptr(), buf, n);
            *buf.add(n) = 0;
        }
    }
    formatted.len() as i32
}

// ---------- CRT Startup / Lifecycle / Math ----------

pub extern "win64" fn _initterm(start: *const usize, end: *const usize) {
    if start.is_null() || end.is_null() { return; }
    let mut cur = start;
    while cur < end {
        let fp = unsafe { *cur };
        if fp != 0 {
            let f: extern "win64" fn() = unsafe { std::mem::transmute(fp) };
            f();
        }
        cur = unsafe { cur.add(1) };
    }
}

pub extern "win64" fn _initterm_e(start: *const usize, end: *const usize) -> i32 {
    if start.is_null() || end.is_null() { return 0; }
    let mut cur = start;
    while cur < end {
        let fp = unsafe { *cur };
        if fp != 0 {
            let f: extern "win64" fn() -> i32 = unsafe { std::mem::transmute(fp) };
            let rc = f();
            if rc != 0 { return rc; }
        }
        cur = unsafe { cur.add(1) };
    }
    0
}

pub extern "win64" fn __p___argc() -> *mut i32 {
    let n = WinRuntime::global().argv_utf8.lock().unwrap().len() as i32;
    ARGC_STORAGE.store(n, std::sync::atomic::Ordering::Relaxed);
    &ARGC_STORAGE as *const std::sync::atomic::AtomicI32 as *mut i32
}

pub extern "win64" fn __p___argv() -> *mut *mut *mut u8 {
    let ptr = *ARGV_STORAGE.get_or_init(|| {
        let args = WinRuntime::global().argv_utf8.lock().unwrap().clone();
        let mut ptrs: Vec<*mut u8> = args
            .into_iter()
            .map(|s| {
                let mut b = s.into_bytes();
                b.push(0);
                let boxed = b.into_boxed_slice();
                Box::into_raw(boxed) as *mut u8
            })
            .collect();
        ptrs.push(std::ptr::null_mut());
        let boxed_ptrs = ptrs.into_boxed_slice();
        let arr_ptr = Box::into_raw(boxed_ptrs) as *mut *mut u8;
        Box::into_raw(Box::new(arr_ptr)) as usize
    });
    ptr as *mut *mut *mut u8
}

pub extern "win64" fn __p___wargv() -> *mut *mut *mut u16 {
    let ptr = *WARGV_STORAGE.get_or_init(|| {
        let args = WinRuntime::global().argv_utf8.lock().unwrap().clone();
        let mut ptrs: Vec<*mut u16> = args
            .into_iter()
            .map(|s| {
                let mut u: Vec<u16> = s.encode_utf16().collect();
                u.push(0);
                Box::into_raw(u.into_boxed_slice()) as *mut u16
            })
            .collect();
        ptrs.push(std::ptr::null_mut());
        let arr_ptr = Box::into_raw(ptrs.into_boxed_slice()) as *mut *mut u16;
        Box::into_raw(Box::new(arr_ptr)) as usize
    });
    ptr as *mut *mut *mut u16
}

pub extern "win64" fn _get_initial_narrow_environment() -> *mut *mut u8 {
    let ptr = *ENV_STORAGE.get_or_init(|| {
        let vars = WinRuntime::global().env_vars.lock().unwrap().clone();
        let mut ptrs: Vec<*mut u8> = vars
            .into_iter()
            .map(|(k, v)| {
                let mut b = format!("{k}={v}").into_bytes();
                b.push(0);
                Box::into_raw(b.into_boxed_slice()) as *mut u8
            })
            .collect();
        ptrs.push(std::ptr::null_mut());
        let arr = Box::into_raw(ptrs.into_boxed_slice()) as *mut *mut u8;
        Box::into_raw(Box::new(arr)) as usize
    });
    unsafe { *(ptr as *const *mut *mut u8) }
}

pub extern "win64" fn __p__environ() -> *mut *mut *mut u8 {
    let _ = _get_initial_narrow_environment();
    (*ENV_STORAGE.get().unwrap()) as *mut *mut *mut u8
}

pub extern "win64" fn _get_initial_wide_environment() -> *mut *mut u16 {
    let ptr = *WENV_STORAGE.get_or_init(|| {
        let vars = WinRuntime::global().env_vars.lock().unwrap().clone();
        let mut ptrs: Vec<*mut u16> = vars
            .into_iter()
            .map(|(k, v)| {
                let mut u: Vec<u16> = format!("{k}={v}").encode_utf16().collect();
                u.push(0);
                Box::into_raw(u.into_boxed_slice()) as *mut u16
            })
            .collect();
        ptrs.push(std::ptr::null_mut());
        let arr = Box::into_raw(ptrs.into_boxed_slice()) as *mut *mut u16;
        Box::into_raw(Box::new(arr)) as usize
    });
    unsafe { *(ptr as *const *mut *mut u16) }
}

pub extern "win64" fn __p__wenviron() -> *mut *mut *mut u16 {
    let _ = _get_initial_wide_environment();
    (*WENV_STORAGE.get().unwrap()) as *mut *mut *mut u16
}

pub extern "win64" fn __getmainargs(
    argc: *mut i32,
    argv: *mut *mut *mut u8,
    env: *mut *mut *mut u8,
    _dowildcard: i32,
    _startinfo: *mut c_void,
) -> i32 {
    unsafe {
        if !argc.is_null() { *argc = *__p___argc(); }
        if !argv.is_null() { *argv = *__p___argv(); }
        if !env.is_null() { *env = _get_initial_narrow_environment(); }
    }
    0
}

pub extern "win64" fn __wgetmainargs(
    argc: *mut i32,
    argv: *mut *mut *mut u16,
    env: *mut *mut *mut u16,
    _dowildcard: i32,
    _startinfo: *mut c_void,
) -> i32 {
    unsafe {
        if !argc.is_null() { *argc = *__p___argc(); }
        if !argv.is_null() { *argv = *__p___wargv(); }
        if !env.is_null() { *env = _get_initial_wide_environment(); }
    }
    0
}

pub extern "win64" fn __p__fmode() -> *mut i32 { &FMODE_VAL as *const _ as *mut i32 }
pub extern "win64" fn _set_new_mode(_m: i32) -> i32 { 0 }
pub extern "win64" fn _set_invalid_parameter_handler(_h: usize) -> usize { 0 }
pub extern "win64" fn _onexit(f: Option<extern "win64" fn()>) -> usize {
    _crt_atexit(f);
    f.map(|x| x as usize).unwrap_or(0)
}
pub extern "win64" fn __dllonexit(f: Option<extern "win64" fn()>, _s: usize, _e: usize) -> usize {
    _onexit(f)
}
pub extern "win64" fn _beginthreadex(
    sec: *mut c_void,
    stack: u32,
    start: usize,
    arg: usize,
    flags: u32,
    tid: *mut u32,
) -> usize {
    crate::kernel32_impl::CreateThread(sec, stack as usize, start, arg, flags, tid)
}
pub extern "win64" fn _endthreadex(_code: u32) {}
pub extern "win64" fn _purecall() {}
pub extern "win64" fn _XcptFilter(_code: u32, _ep: usize) -> i32 { 0 }
pub extern "win64" fn __CxxFrameHandler(
    exception_record: *mut obuntu_win_runtime::seh::ExceptionRecord,
    establisher_frame: u64,
    context_record: *mut obuntu_win_runtime::seh::Win64Context,
    dispatcher_ctx: *mut obuntu_win_runtime::seh::DispatcherContext,
) -> i32 {
    obuntu_win_runtime::cxx_eh::cxx_frame_handler3(
        exception_record,
        establisher_frame,
        context_record,
        dispatcher_ctx,
    )
}
pub extern "win64" fn __CxxFrameHandler4(
    exception_record: *mut obuntu_win_runtime::seh::ExceptionRecord,
    establisher_frame: u64,
    context_record: *mut obuntu_win_runtime::seh::Win64Context,
    dispatcher_ctx: *mut obuntu_win_runtime::seh::DispatcherContext,
) -> i32 {
    obuntu_win_runtime::cxx_eh::cxx_frame_handler4(
        exception_record,
        establisher_frame,
        context_record,
        dispatcher_ctx,
    )
}
pub extern "win64" fn crt_terminate() -> ! { std::process::exit(3) }
pub extern "win64" fn crt_type_info_dtor(_this: usize) {}
static TYPE_INFO_VTBL: [extern "win64" fn(usize); 2] = [crt_type_info_dtor, crt_type_info_dtor];

pub extern "win64" fn crt_strchr(s: *const u8, ch: i32) -> *const u8 {
    if s.is_null() { return std::ptr::null(); }
    let c = ch as u8;
    let mut i = 0;
    loop {
        let b = unsafe { *s.add(i) };
        if b == c { return unsafe { s.add(i) }; }
        if b == 0 { return std::ptr::null(); }
        i += 1;
    }
}
pub extern "win64" fn crt_strrchr(s: *const u8, ch: i32) -> *const u8 {
    if s.is_null() { return std::ptr::null(); }
    let c = ch as u8;
    let mut last = std::ptr::null();
    let mut i = 0;
    loop {
        let b = unsafe { *s.add(i) };
        if b == c { last = unsafe { s.add(i) }; }
        if b == 0 { return last; }
        i += 1;
    }
}
pub extern "win64" fn crt_strstr(hay: *const u8, needle: *const u8) -> *const u8 {
    if hay.is_null() || needle.is_null() { return std::ptr::null(); }
    let hs = unsafe { read_cstr(hay) };
    let ns = unsafe { read_cstr(needle) };
    match hs.find(&ns) {
        Some(pos) => unsafe { hay.add(pos) },
        None => std::ptr::null(),
    }
}
pub extern "win64" fn crt_strnicmp(a: *const u8, b: *const u8, n: usize) -> i32 {
    if a.is_null() || b.is_null() || n == 0 { return 0; }
    for i in 0..n {
        let ca = unsafe { *a.add(i) }.to_ascii_lowercase();
        let cb = unsafe { *b.add(i) }.to_ascii_lowercase();
        if ca != cb { return (ca as i32) - (cb as i32); }
        if ca == 0 { return 0; }
    }
    0
}
pub extern "win64" fn crt_strdup(s: *const u8) -> *mut u8 {
    if s.is_null() { return std::ptr::null_mut(); }
    let len = crt_strlen(s) + 1;
    let p = crt_malloc(len);
    if !p.is_null() { crt_memcpy(p, s, len); }
    p
}
pub extern "win64" fn crt_wcscmp(a: *const u16, b: *const u16) -> i32 {
    let sa = unsafe { obuntu_win_runtime::vfs::read_utf16z(a) };
    let sb = unsafe { obuntu_win_runtime::vfs::read_utf16z(b) };
    match sa.cmp(&sb) {
        std::cmp::Ordering::Less => -1,
        std::cmp::Ordering::Equal => 0,
        std::cmp::Ordering::Greater => 1,
    }
}
pub extern "win64" fn crt_wcsstr(hay: *const u16, needle: *const u16) -> *const u16 {
    if hay.is_null() || needle.is_null() { return std::ptr::null(); }
    let nlen = crt_wcslen(needle);
    if nlen == 0 { return hay; }
    let hlen = crt_wcslen(hay);
    if nlen > hlen { return std::ptr::null(); }
    let hs = unsafe { std::slice::from_raw_parts(hay, hlen) };
    let ns = unsafe { std::slice::from_raw_parts(needle, nlen) };
    match hs.windows(nlen).position(|w| w == ns) {
        Some(pos) => unsafe { hay.add(pos) },
        None => std::ptr::null(),
    }
}
pub extern "win64" fn crt_time64(out: *mut i64) -> i64 {
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    if !out.is_null() { unsafe { *out = t }; }
    t
}
pub extern "win64" fn crt_tzset() {}
static DAYLIGHT_VAL: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);
pub extern "win64" fn __daylight() -> *mut i32 { &DAYLIGHT_VAL as *const _ as *mut i32 }
pub extern "win64" fn __timezone() -> *mut i32 { &TIMEZONE_VAL as *const _ as *mut i32 }
pub extern "win64" fn crt_acos(x: f64) -> f64 { x.acos() }
pub extern "win64" fn crt_asin(x: f64) -> f64 { x.asin() }
pub extern "win64" fn crt_atan(x: f64) -> f64 { x.atan() }
pub extern "win64" fn crt_acosh(x: f64) -> f64 { x.acosh() }
pub extern "win64" fn crt_asinh(x: f64) -> f64 { x.asinh() }
pub extern "win64" fn crt_atanh(x: f64) -> f64 { x.atanh() }
pub extern "win64" fn crt_cosh(x: f64) -> f64 { x.cosh() }
pub extern "win64" fn crt_sinh(x: f64) -> f64 { x.sinh() }
pub extern "win64" fn crt_tanh(x: f64) -> f64 { x.tanh() }
pub extern "win64" fn crt_cbrt(x: f64) -> f64 { x.cbrt() }
pub extern "win64" fn crt_exp2(x: f64) -> f64 { x.exp2() }
pub extern "win64" fn crt_expm1(x: f64) -> f64 { x.exp_m1() }
pub extern "win64" fn crt_log10(x: f64) -> f64 { x.log10() }
pub extern "win64" fn crt_log2(x: f64) -> f64 { x.log2() }
pub extern "win64" fn crt_log1p(x: f64) -> f64 { x.ln_1p() }
pub extern "win64" fn crt_hypot(x: f64, y: f64) -> f64 { x.hypot(y) }
pub extern "win64" fn crt_round(x: f64) -> f64 { x.round() }
pub extern "win64" fn crt_trunc(x: f64) -> f64 { x.trunc() }
pub extern "win64" fn crt_copysign(x: f64, y: f64) -> f64 { x.copysign(y) }
pub extern "win64" fn crt_fdim(x: f64, y: f64) -> f64 { if x > y { x - y } else { 0.0 } }
pub extern "win64" fn crt_fma(a: f64, b: f64, c: f64) -> f64 { a.mul_add(b, c) }
pub extern "win64" fn crt_ldexp(x: f64, exp: i32) -> f64 { x * (2.0f64).powi(exp) }

// C ctype, locale, env, rand_s, fullpath, numeric conversions, qsort/bsearch, string helpers
pub extern "win64" fn crt_isalpha(c: i32) -> i32 { if (c as u8).is_ascii_alphabetic() { 1 } else { 0 } }
pub extern "win64" fn crt_isdigit(c: i32) -> i32 { if (c as u8).is_ascii_digit() { 1 } else { 0 } }
pub extern "win64" fn crt_isalnum(c: i32) -> i32 { if (c as u8).is_ascii_alphanumeric() { 1 } else { 0 } }
pub extern "win64" fn crt_isspace(c: i32) -> i32 { if (c as u8).is_ascii_whitespace() { 1 } else { 0 } }
pub extern "win64" fn crt_isxdigit(c: i32) -> i32 { if (c as u8).is_ascii_hexdigit() { 1 } else { 0 } }
pub extern "win64" fn crt_isupper(c: i32) -> i32 { if (c as u8).is_ascii_uppercase() { 1 } else { 0 } }
pub extern "win64" fn crt_islower(c: i32) -> i32 { if (c as u8).is_ascii_lowercase() { 1 } else { 0 } }
pub extern "win64" fn crt_isprint(c: i32) -> i32 { if (0x20..=0x7E).contains(&c) { 1 } else { 0 } }
pub extern "win64" fn crt_iscntrl(c: i32) -> i32 { if (c as u8).is_ascii_control() { 1 } else { 0 } }
pub extern "win64" fn crt_ispunct(c: i32) -> i32 { if (c as u8).is_ascii_punctuation() { 1 } else { 0 } }
pub extern "win64" fn crt_tolower(c: i32) -> i32 { (c as u8).to_ascii_lowercase() as i32 }
pub extern "win64" fn crt_toupper(c: i32) -> i32 { (c as u8).to_ascii_uppercase() as i32 }
pub extern "win64" fn crt_iswalpha(c: u16) -> i32 { if char::from_u32(c as u32).map(|x| x.is_alphabetic()).unwrap_or(false) { 1 } else { 0 } }
pub extern "win64" fn crt_iswdigit(c: u16) -> i32 { if (c as u8).is_ascii_digit() && c < 128 { 1 } else { 0 } }
pub extern "win64" fn crt_iswspace(c: u16) -> i32 { if char::from_u32(c as u32).map(|x| x.is_whitespace()).unwrap_or(false) { 1 } else { 0 } }
pub extern "win64" fn crt_towlower(c: u16) -> u16 { if c < 128 { (c as u8).to_ascii_lowercase() as u16 } else { c } }
pub extern "win64" fn crt_towupper(c: u16) -> u16 { if c < 128 { (c as u8).to_ascii_uppercase() as u16 } else { c } }

pub extern "win64" fn crt_setlocale(_cat: i32, _loc: *const u8) -> *const u8 {
    b"C\0".as_ptr()
}

pub extern "win64" fn crt_rand_s(out: *mut u32) -> i32 {
    if out.is_null() { return 22; }
    let mut buf = [0u8; 4];
    if let Some(o) = obuntu_win_platform::host_security::OpenSsl3::global() {
        let _ = o.random_bytes(&mut buf);
    }
    unsafe { *out = u32::from_le_bytes(buf) };
    0
}

pub extern "win64" fn crt_getenv(name: *const u8) -> *const u8 {
    if name.is_null() { return std::ptr::null(); }
    let key = unsafe { read_cstr(name) }.to_ascii_uppercase();
    let vars = WinRuntime::global().env_vars.lock().unwrap();
    if let Some((_, val)) = vars.iter().find(|(k, _)| k.to_ascii_uppercase() == key) {
        let mut b = val.as_bytes().to_vec();
        b.push(0);
        let p = crt_malloc(b.len());
        if !p.is_null() {
            unsafe { std::ptr::copy_nonoverlapping(b.as_ptr(), p, b.len()) };
        }
        p
    } else {
        std::ptr::null()
    }
}

pub extern "win64" fn crt_fullpath(dst: *mut u8, rel: *const u8, max_len: usize) -> *mut u8 {
    if rel.is_null() { return std::ptr::null_mut(); }
    let s = unsafe { read_cstr(rel) };
    let host = WinRuntime::global().vfs.resolve_to_host(&s);
    let win = WinRuntime::global().vfs.host_to_win(&host);
    let out_buf = if dst.is_null() {
        crt_malloc(win.len() + 1)
    } else {
        dst
    };
    let cap = if dst.is_null() { win.len() + 1 } else { max_len };
    unsafe { obuntu_win_runtime::vfs::write_cstr(out_buf, cap, &win) };
    out_buf
}

pub extern "win64" fn crt_memchr(p: *const u8, c: i32, n: usize) -> *const u8 {
    if p.is_null() { return std::ptr::null(); }
    let slice = unsafe { std::slice::from_raw_parts(p, n) };
    match slice.iter().position(|&b| b == c as u8) {
        Some(idx) => unsafe { p.add(idx) },
        None => std::ptr::null(),
    }
}

pub extern "win64" fn crt_strncpy(dst: *mut u8, src: *const u8, n: usize) -> *mut u8 {
    if dst.is_null() || src.is_null() { return dst; }
    let mut ended = false;
    for i in 0..n {
        let b = if ended { 0 } else {
            let v = unsafe { *src.add(i) };
            if v == 0 { ended = true; }
            v
        };
        unsafe { *dst.add(i) = b };
    }
    dst
}

pub extern "win64" fn crt_strtol(s: *const u8, endp: *mut *const u8, base: i32) -> i32 {
    crt_strtoll(s, endp, base) as i32
}

pub extern "win64" fn crt_strtoll(s: *const u8, endp: *mut *const u8, base: i32) -> i64 {
    if s.is_null() { return 0; }
    let raw = unsafe { read_cstr(s) };
    let trimmed_len = raw.len() - raw.trim_start().len();
    let rest = &raw[trimmed_len..];
    let (neg, rest2, sign_off) = if let Some(r) = rest.strip_prefix('-') {
        (true, r, 1)
    } else if let Some(r) = rest.strip_prefix('+') {
        (false, r, 1)
    } else {
        (false, rest, 0)
    };
    let (radix, digits, pre_off) = if (base == 0 || base == 16) && (rest2.starts_with("0x") || rest2.starts_with("0X")) {
        (16u32, &rest2[2..], 2)
    } else if base == 0 && rest2.starts_with('0') && rest2.len() > 1 {
        (8u32, &rest2[1..], 1)
    } else if base == 0 {
        (10u32, rest2, 0)
    } else {
        (base.clamp(2, 36) as u32, rest2, 0)
    };
    let mut acc = 0i64;
    let mut consumed = 0usize;
    for b in digits.bytes() {
        let Some(d) = (b as char).to_digit(radix) else { break };
        acc = acc.wrapping_mul(radix as i64).wrapping_add(d as i64);
        consumed += 1;
    }
    if !endp.is_null() {
        let adv = if consumed == 0 { 0 } else { trimmed_len + sign_off + pre_off + consumed };
        unsafe { *endp = s.add(adv) };
    }
    if neg { acc.wrapping_neg() } else { acc }
}

pub extern "win64" fn crt_strtod(s: *const u8, endp: *mut *const u8) -> f64 {
    if s.is_null() { return 0.0; }
    let raw = unsafe { read_cstr(s) };
    let lead = raw.len() - raw.trim_start().len();
    let rest = &raw[lead..];
    // Find longest prefix valid as float
    let mut end = 0;
    let bytes = rest.as_bytes();
    if end < bytes.len() && (bytes[end] == b'+' || bytes[end] == b'-') { end += 1; }
    let mut has_dig = false;
    while end < bytes.len() && bytes[end].is_ascii_digit() { end += 1; has_dig = true; }
    if end < bytes.len() && bytes[end] == b'.' {
        end += 1;
        while end < bytes.len() && bytes[end].is_ascii_digit() { end += 1; has_dig = true; }
    }
    if has_dig && end < bytes.len() && (bytes[end] == b'e' || bytes[end] == b'E') {
        let save = end;
        end += 1;
        if end < bytes.len() && (bytes[end] == b'+' || bytes[end] == b'-') { end += 1; }
        let exp_start = end;
        while end < bytes.len() && bytes[end].is_ascii_digit() { end += 1; }
        if end == exp_start { end = save; }
    }
    if !has_dig {
        if !endp.is_null() { unsafe { *endp = s }; }
        return 0.0;
    }
    let val = rest[..end].parse::<f64>().unwrap_or(0.0);
    if !endp.is_null() { unsafe { *endp = s.add(lead + end) }; }
    val
}

pub extern "win64" fn crt_qsort(
    base: *mut u8,
    num: usize,
    size: usize,
    cmp: extern "win64" fn(*const u8, *const u8) -> i32,
) {
    if base.is_null() || num <= 1 || size == 0 { return; }
    // Insertion/shell sort using guest win64 comparator
    let mut tmp = vec![0u8; size];
    let mut gap = num / 2;
    while gap > 0 {
        for i in gap..num {
            unsafe {
                std::ptr::copy_nonoverlapping(base.add(i * size), tmp.as_mut_ptr(), size);
                let mut j = i;
                while j >= gap && cmp(base.add((j - gap) * size), tmp.as_ptr()) > 0 {
                    std::ptr::copy_nonoverlapping(base.add((j - gap) * size), base.add(j * size), size);
                    j -= gap;
                }
                std::ptr::copy_nonoverlapping(tmp.as_ptr(), base.add(j * size), size);
            }
        }
        gap /= 2;
    }
}

pub extern "win64" fn crt_bsearch(
    key: *const u8,
    base: *const u8,
    num: usize,
    size: usize,
    cmp: extern "win64" fn(*const u8, *const u8) -> i32,
) -> *const u8 {
    if key.is_null() || base.is_null() || num == 0 || size == 0 { return std::ptr::null(); }
    let mut lo = 0usize;
    let mut hi = num;
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        let elem = unsafe { base.add(mid * size) };
        let ord = cmp(key, elem);
        if ord == 0 { return elem; }
        if ord < 0 { hi = mid; } else { lo = mid + 1; }
    }
    std::ptr::null()
}

static mut ACMDLINE_PTR: usize = 0;
static mut WCMDLINE_PTR: usize = 0;
static mut ENVIRON_DATA_PTR: usize = 0;
static mut WENVIRON_DATA_PTR: usize = 0;
static mut ARGV_DATA_PTR: usize = 0;

fn ensure_cmdlines() {
    let a = crate::kernel32_impl::GetCommandLineA() as usize;
    let w = crate::kernel32_impl::GetCommandLineW() as usize;
    unsafe {
        ACMDLINE_PTR = a;
        WCMDLINE_PTR = w;
    }
}

fn ensure_environ_data() -> usize {
    let env = _get_initial_narrow_environment() as usize;
    unsafe {
        ENVIRON_DATA_PTR = env;
        std::ptr::addr_of_mut!(ENVIRON_DATA_PTR) as usize
    }
}

fn ensure_wenviron_data() -> usize {
    let wenv = _get_initial_wide_environment() as usize;
    unsafe {
        WENVIRON_DATA_PTR = wenv;
        std::ptr::addr_of_mut!(WENVIRON_DATA_PTR) as usize
    }
}

fn ensure_argv_data() -> usize {
    let argv = unsafe { *__p___argv() } as usize;
    unsafe {
        ARGV_DATA_PTR = argv;
        std::ptr::addr_of_mut!(ARGV_DATA_PTR) as usize
    }
}

// ---------- Additional MSVCRT / BusyBox / POSIX-compat CRT APIs ----------

pub extern "win64" fn crt_getpid() -> i32 { std::process::id() as i32 }
pub extern "win64" fn crt_amsg_exit(rterrnum: i32) -> ! { std::process::exit(rterrnum.max(1)) }
pub extern "win64" fn crt_mb_cur_max_func() -> i32 { 1 }
pub extern "win64" fn crt_isgraph(c: i32) -> i32 { if (0x21..=0x7E).contains(&c) { 1 } else { 0 } }
pub extern "win64" fn crt_atof(s: *const u8) -> f64 { crt_strtod(s, std::ptr::null_mut()) }

pub extern "win64" fn crt_strcat(dst: *mut u8, src: *const u8) -> *mut u8 {
    if dst.is_null() || src.is_null() { return dst; }
    let dlen = crt_strlen(dst);
    let slen = crt_strlen(src);
    unsafe { std::ptr::copy_nonoverlapping(src, dst.add(dlen), slen + 1) };
    dst
}

pub extern "win64" fn crt_wcscpy(dst: *mut u16, src: *const u16) -> *mut u16 {
    if dst.is_null() || src.is_null() { return dst; }
    let n = crt_wcslen(src) + 1;
    unsafe { std::ptr::copy_nonoverlapping(src, dst, n) };
    dst
}

pub extern "win64" fn crt_wcsnicmp(a: *const u16, b: *const u16, n: usize) -> i32 {
    if a.is_null() || b.is_null() || n == 0 { return 0; }
    for i in 0..n {
        let ca = crt_towlower(unsafe { *a.add(i) });
        let cb = crt_towlower(unsafe { *b.add(i) });
        if ca != cb { return (ca as i32) - (cb as i32); }
        if ca == 0 { return 0; }
    }
    0
}

pub extern "win64" fn crt_strspn(s: *const u8, accept: *const u8) -> usize {
    if s.is_null() || accept.is_null() { return 0; }
    let ss = unsafe { read_cstr(s) };
    let ac = unsafe { read_cstr(accept) };
    ss.bytes().take_while(|b| ac.as_bytes().contains(b)).count()
}

pub extern "win64" fn crt_strcspn(s: *const u8, reject: *const u8) -> usize {
    if s.is_null() || reject.is_null() { return 0; }
    let ss = unsafe { read_cstr(s) };
    let rj = unsafe { read_cstr(reject) };
    ss.bytes().take_while(|b| !rj.as_bytes().contains(b)).count()
}

pub extern "win64" fn crt_strpbrk(s: *const u8, accept: *const u8) -> *const u8 {
    if s.is_null() || accept.is_null() { return std::ptr::null(); }
    let ss = unsafe { read_cstr(s) };
    let ac = unsafe { read_cstr(accept) };
    match ss.bytes().position(|b| ac.as_bytes().contains(&b)) {
        Some(idx) => unsafe { s.add(idx) },
        None => std::ptr::null(),
    }
}

thread_local! {
    static STRTOK_CUR: std::cell::Cell<*mut u8> = const { std::cell::Cell::new(std::ptr::null_mut()) };
}

pub extern "win64" fn crt_strtok(s: *mut u8, delim: *const u8) -> *mut u8 {
    if delim.is_null() { return std::ptr::null_mut(); }
    let mut cur = if !s.is_null() { s } else { STRTOK_CUR.with(|c| c.get()) };
    if cur.is_null() { return std::ptr::null_mut(); }
    let d = unsafe { read_cstr(delim) };
    while unsafe { *cur } != 0 && d.as_bytes().contains(&unsafe { *cur }) {
        cur = unsafe { cur.add(1) };
    }
    if unsafe { *cur } == 0 {
        STRTOK_CUR.with(|c| c.set(std::ptr::null_mut()));
        return std::ptr::null_mut();
    }
    let start = cur;
    while unsafe { *cur } != 0 && !d.as_bytes().contains(&unsafe { *cur }) {
        cur = unsafe { cur.add(1) };
    }
    if unsafe { *cur } != 0 {
        unsafe { *cur = 0 };
        STRTOK_CUR.with(|c| c.set(unsafe { cur.add(1) }));
    } else {
        STRTOK_CUR.with(|c| c.set(std::ptr::null_mut()));
    }
    start
}

pub extern "win64" fn crt_strerror(errnum: i32) -> *const u8 {
    match errnum {
        0 => b"No error\0".as_ptr(),
        2 => b"No such file or directory\0".as_ptr(),
        13 => b"Permission denied\0".as_ptr(),
        17 => b"File exists\0".as_ptr(),
        22 => b"Invalid argument\0".as_ptr(),
        _ => b"Unknown error\0".as_ptr(),
    }
}

pub extern "win64" fn crt_sprintf(buf: *mut u8, fmt: *const u8, a1: u64, a2: u64) -> i32 {
    let f = unsafe { read_cstr(fmt) };
    let formatted = format_win_printf(&f, &[a1, a2]);
    if !buf.is_null() {
        unsafe {
            std::ptr::copy_nonoverlapping(formatted.as_ptr(), buf, formatted.len());
            *buf.add(formatted.len()) = 0;
        }
    }
    formatted.len() as i32
}

pub extern "win64" fn crt_vfprintf(stream: *mut c_void, fmt: *const u8, va_list: *const u64) -> i32 {
    __stdio_common_vfprintf(0, stream, fmt, std::ptr::null_mut(), va_list)
}

pub extern "win64" fn crt_setvbuf(_s: *mut c_void, _buf: *mut u8, _mode: i32, _sz: usize) -> i32 { 0 }
pub extern "win64" fn crt_setbuf(_s: *mut c_void, _buf: *mut u8) {}
pub extern "win64" fn crt_ungetc(_c: i32, _s: *mut c_void) -> i32 { _c }

#[repr(C)]
struct WinLconv {
    decimal_point: *const u8,
    thousands_sep: *const u8,
    grouping: *const u8,
    int_curr_symbol: *const u8,
    currency_symbol: *const u8,
    mon_decimal_point: *const u8,
    mon_thousands_sep: *const u8,
    mon_grouping: *const u8,
    positive_sign: *const u8,
    negative_sign: *const u8,
    int_frac_digits: i8,
    frac_digits: i8,
    p_cs_precedes: i8,
    p_sep_by_space: i8,
    n_cs_precedes: i8,
    n_sep_by_space: i8,
    p_sign_posn: i8,
    n_sign_posn: i8,
}
unsafe impl Sync for WinLconv {}

static C_LCONV: WinLconv = WinLconv {
    decimal_point: b".\0".as_ptr(),
    thousands_sep: b"\0".as_ptr(),
    grouping: b"\0".as_ptr(),
    int_curr_symbol: b"\0".as_ptr(),
    currency_symbol: b"\0".as_ptr(),
    mon_decimal_point: b"\0".as_ptr(),
    mon_thousands_sep: b"\0".as_ptr(),
    mon_grouping: b"\0".as_ptr(),
    positive_sign: b"\0".as_ptr(),
    negative_sign: b"\0".as_ptr(),
    int_frac_digits: 127,
    frac_digits: 127,
    p_cs_precedes: 127,
    p_sep_by_space: 127,
    n_cs_precedes: 127,
    n_sep_by_space: 127,
    p_sign_posn: 127,
    n_sign_posn: 127,
};

pub extern "win64" fn crt_localeconv() -> *const c_void {
    (&C_LCONV as *const WinLconv) as *const c_void
}

pub extern "win64" fn crt_access(path: *const u8, _mode: i32) -> i32 {
    let s = unsafe { read_cstr(path) };
    if WinRuntime::global().vfs.resolve_to_host(&s).exists() { 0 } else { -1 }
}

pub extern "win64" fn crt_getcwd(buf: *mut u8, max_len: i32) -> *mut u8 {
    let cwd = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("/"));
    let win = WinRuntime::global().vfs.host_to_win(&cwd);
    let out = if buf.is_null() {
        crt_malloc(win.len() + 1)
    } else {
        buf
    };
    let cap = if buf.is_null() { win.len() + 1 } else { max_len.max(0) as usize };
    unsafe { obuntu_win_runtime::vfs::write_cstr(out, cap, &win) };
    out
}

pub extern "win64" fn crt_chdir(path: *const u8) -> i32 {
    let s = unsafe { read_cstr(path) };
    let host = WinRuntime::global().vfs.resolve_to_host(&s);
    if std::env::set_current_dir(host).is_ok() { 0 } else { -1 }
}

pub extern "win64" fn crt_mkdir(path: *const u8) -> i32 {
    let s = unsafe { read_cstr(path) };
    let host = WinRuntime::global().vfs.resolve_to_host(&s);
    if std::fs::create_dir(host).is_ok() { 0 } else { -1 }
}

pub extern "win64" fn crt_rmdir(path: *const u8) -> i32 {
    let s = unsafe { read_cstr(path) };
    let host = WinRuntime::global().vfs.resolve_to_host(&s);
    if std::fs::remove_dir(host).is_ok() { 0 } else { -1 }
}

pub extern "win64" fn crt_unlink(path: *const u8) -> i32 {
    let s = unsafe { read_cstr(path) };
    let host = WinRuntime::global().vfs.resolve_to_host(&s);
    if std::fs::remove_file(host).is_ok() { 0 } else { -1 }
}

pub extern "win64" fn crt_rename(oldp: *const u8, newp: *const u8) -> i32 {
    let o = WinRuntime::global().vfs.resolve_to_host(&unsafe { read_cstr(oldp) });
    let n = WinRuntime::global().vfs.resolve_to_host(&unsafe { read_cstr(newp) });
    if std::fs::rename(o, n).is_ok() { 0 } else { -1 }
}

pub extern "win64" fn crt_chmod(_p: *const u8, _m: i32) -> i32 { 0 }
pub extern "win64" fn crt_umask(_m: i32) -> i32 { 0o022 }
pub extern "win64" fn crt_clock() -> i32 { 0 }
pub extern "win64" fn crt_fpreset() {}

pub extern "win64" fn crt_mbstowcs_s(
    ret_val: *mut usize,
    dst: *mut u16,
    dst_words: usize,
    src: *const u8,
    max_count: usize,
) -> i32 {
    if src.is_null() {
        if !ret_val.is_null() { unsafe { *ret_val = 0 }; }
        return 22;
    }
    let s = unsafe { read_cstr(src) };
    let units: Vec<u16> = s.encode_utf16().collect();
    let take = if max_count == usize::MAX { units.len() } else { units.len().min(max_count) };
    if dst.is_null() || dst_words == 0 {
        if !ret_val.is_null() { unsafe { *ret_val = take + 1 }; }
        return 0;
    }
    let copy = take.min(dst_words.saturating_sub(1));
    unsafe {
        std::ptr::copy_nonoverlapping(units.as_ptr(), dst, copy);
        *dst.add(copy) = 0;
    }
    if !ret_val.is_null() { unsafe { *ret_val = copy + 1 }; }
    0
}

pub extern "win64" fn crt_sopen_s(
    pfd: *mut i32,
    path: *const u8,
    oflag: i32,
    _shflag: i32,
    pmode: i32,
) -> i32 {
    let fd = crt_open(path, oflag, pmode);
    if !pfd.is_null() { unsafe { *pfd = fd }; }
    if fd >= 0 { 0 } else { 2 }
}

pub extern "win64" fn crt_fsopen(path: *const u8, mode: *const u8, _shflag: i32) -> *mut c_void {
    crt_fopen(path, mode)
}

pub extern "win64" fn crt_open(path: *const u8, oflag: i32, _pmode: i32) -> i32 {
    let p = unsafe { read_cstr(path) };
    let access = match oflag & 3 {
        1 => 0x4000_0000u32,
        2 => 0xC000_0000u32,
        _ => 0x8000_0000u32,
    };
    let disp = if (oflag & 0x0100) != 0 {
        if (oflag & 0x0200) != 0 { 2 } else { 4 }
    } else {
        3
    };
    let u16s: Vec<u16> = p.encode_utf16().chain(Some(0)).collect();
    let h = crate::kernel32_impl::CreateFileW(u16s.as_ptr(), access, 7, std::ptr::null_mut(), disp, 0x80, 0);
    if h == usize::MAX { -1 } else { crt_open_osfhandle(h, oflag) }
}

pub extern "win64" fn crt_pipe(pfds: *mut i32, psize: u32, textmode: i32) -> i32 {
    if pfds.is_null() {
        return -1;
    }
    let mut hr: usize = 0;
    let mut hw: usize = 0;
    if crate::kernel32_ext::CreatePipe(&mut hr, &mut hw, 0, psize) == 0 {
        return -1;
    }
    let rfd = crt_open_osfhandle(hr, textmode);
    let wfd = crt_open_osfhandle(hw, textmode);
    unsafe {
        *pfds = rfd;
        *pfds.add(1) = wfd;
    }
    0
}

pub extern "win64" fn crt_spawnve(
    mode: i32,
    cmdname: *const u8,
    argv: *const *const u8,
    envp: *const *const u8,
) -> isize {
    if cmdname.is_null() {
        return -1;
    }
    let cmd_str = unsafe { read_cstr(cmdname) };
    let host_path = WinRuntime::global().vfs.resolve_to_host(&cmd_str);
    let mut args: Vec<String> = Vec::new();
    if !argv.is_null() {
        let mut idx = 1usize; // skip argv[0]
        loop {
            let p = unsafe { *argv.add(idx) };
            if p.is_null() {
                break;
            }
            args.push(unsafe { read_cstr(p) });
            idx += 1;
            if idx > 1024 {
                break;
            }
        }
    }
    let mut cmd = if host_path.extension().and_then(|e| e.to_str()).map(|e| e.eq_ignore_ascii_case("exe")).unwrap_or(false) {
        if let Ok(self_exe) = std::env::current_exe() {
            let mut c = std::process::Command::new(self_exe);
            c.arg("run").arg(&host_path);
            c
        } else {
            std::process::Command::new(&host_path)
        }
    } else {
        std::process::Command::new(&host_path)
    };
    // Inherit redirected CRT fds 0/1/2 (e.g. from _pipe + _dup2 in shell pipelines & subshells).
    let rt = WinRuntime::global();
    let stdio_for_fd = |fd: i32| -> Option<std::process::Stdio> {
        let h = fd_map().lock().unwrap().get(&fd).copied()?;
        if let Some(obuntu_win_runtime::handles::KernelObject::File(fh)) = rt.handles.get(h) {
            fh.file.lock().unwrap().try_clone().ok().map(std::process::Stdio::from)
        } else {
            None
        }
    };
    if let Some(s) = stdio_for_fd(0) { cmd.stdin(s); }
    if let Some(s) = stdio_for_fd(1) { cmd.stdout(s); }
    if let Some(s) = stdio_for_fd(2) { cmd.stderr(s); }
    cmd.args(&args);
    if !envp.is_null() {
        let mut idx = 0usize;
        loop {
            let p = unsafe { *envp.add(idx) };
            if p.is_null() {
                break;
            }
            let kv = unsafe { read_cstr(p) };
            if let Some((k, v)) = kv.split_once('=') {
                cmd.env(k, v);
            }
            idx += 1;
            if idx > 1024 {
                break;
            }
        }
    }
    if mode == 0 /* P_WAIT */ {
        match cmd.status() {
            Ok(st) => st.code().unwrap_or(0) as isize,
            Err(_) => -1,
        }
    } else {
        match cmd.spawn() {
            Ok(child) => child.id() as isize,
            Err(_) => -1,
        }
    }
}

pub extern "win64" fn crt_spawnv(mode: i32, cmdname: *const u8, argv: *const *const u8) -> isize {
    crt_spawnve(mode, cmdname, argv, std::ptr::null())
}

pub extern "win64" fn crt_fdopen(fd: i32, _mode: *const u8) -> *mut c_void {
    match fd {
        0 => __acrt_iob_func(0),
        1 => __acrt_iob_func(1),
        2 => __acrt_iob_func(2),
        _ => std::ptr::null_mut(),
    }
}

pub extern "win64" fn crt_lseeki64(fd: i32, offset: i64, origin: i32) -> i64 {
    let Some(h) = fd_map().lock().unwrap().get(&fd).copied() else { return -1 };
    let mut new_pos = 0i64;
    if crate::kernel32_impl::SetFilePointerEx(h, offset, &mut new_pos, origin as u32) != 0 {
        new_pos
    } else {
        -1
    }
}

pub extern "win64" fn crt_telli64(fd: i32) -> i64 { crt_lseeki64(fd, 0, 1) }

#[repr(C)]
struct WinTm {
    tm_sec: i32,
    tm_min: i32,
    tm_hour: i32,
    tm_mday: i32,
    tm_mon: i32,
    tm_year: i32,
    tm_wday: i32,
    tm_yday: i32,
    tm_isdst: i32,
}

static mut STATIC_TM: WinTm = WinTm {
    tm_sec: 0, tm_min: 0, tm_hour: 0, tm_mday: 1, tm_mon: 0, tm_year: 126, tm_wday: 0, tm_yday: 0, tm_isdst: 0,
};

pub extern "win64" fn crt_gmtime64(t_ptr: *const i64) -> *mut c_void {
    let secs = if t_ptr.is_null() { 0 } else { unsafe { *t_ptr } };
    let days = secs.div_euclid(86400);
    let rem = secs.rem_euclid(86400);
    unsafe {
        STATIC_TM.tm_hour = (rem / 3600) as i32;
        STATIC_TM.tm_min = ((rem % 3600) / 60) as i32;
        STATIC_TM.tm_sec = (rem % 60) as i32;
        STATIC_TM.tm_wday = ((days + 4).rem_euclid(7)) as i32;
        STATIC_TM.tm_year = (70 + days / 365) as i32;
        STATIC_TM.tm_mon = ((days.rem_euclid(365)) / 30).min(11) as i32;
        STATIC_TM.tm_mday = ((days.rem_euclid(365)) % 30 + 1) as i32;
        STATIC_TM.tm_yday = (days.rem_euclid(365)) as i32;
        std::ptr::addr_of_mut!(STATIC_TM) as *mut c_void
    }
}

pub extern "win64" fn crt_mktime64(_tm: *const c_void) -> i64 { crt_time64(std::ptr::null_mut()) }
pub extern "win64" fn crt_ctime64(_t: *const i64) -> *const u8 { b"Mon Jan 01 00:00:00 2026\n\0".as_ptr() }
pub extern "win64" fn crt_strftime(buf: *mut u8, max: usize, _fmt: *const u8, _tm: *const c_void) -> usize {
    if buf.is_null() || max == 0 { return 0; }
    let s = "2026-01-01 00:00:00";
    unsafe { obuntu_win_runtime::vfs::write_cstr(buf, max, s) }
}
pub extern "win64" fn crt_fstat64(_fd: i32, st: *mut u8) -> i32 {
    if !st.is_null() { unsafe { std::ptr::write_bytes(st, 0, 48) }; }
    0
}

// Native Win64 x86_64 _setjmp / longjmp (saves & restores Win64 callee-saved GPRs + RSP + RIP + XMM6-15)
std::arch::global_asm!(
    ".globl obuntu_win64_setjmp",
    "obuntu_win64_setjmp:",
    "mov [rcx + 0x00], rdx",    // Frame
    "mov [rcx + 0x08], rbx",
    "mov [rcx + 0x10], rsp",
    "mov [rcx + 0x18], rbp",
    "mov [rcx + 0x20], rsi",
    "mov [rcx + 0x28], rdi",
    "mov [rcx + 0x30], r12",
    "mov [rcx + 0x38], r13",
    "mov [rcx + 0x40], r14",
    "mov [rcx + 0x48], r15",
    "mov rax, [rsp]",           // return RIP
    "mov [rcx + 0x50], rax",
    "movdqu [rcx + 0x60], xmm6",
    "movdqu [rcx + 0x70], xmm7",
    "movdqu [rcx + 0x80], xmm8",
    "movdqu [rcx + 0x90], xmm9",
    "movdqu [rcx + 0xa0], xmm10",
    "movdqu [rcx + 0xb0], xmm11",
    "movdqu [rcx + 0xc0], xmm12",
    "movdqu [rcx + 0xd0], xmm13",
    "movdqu [rcx + 0xe0], xmm14",
    "movdqu [rcx + 0xf0], xmm15",
    "xor eax, eax",
    "ret",
    ".globl obuntu_win64_longjmp",
    "obuntu_win64_longjmp:",
    "mov eax, edx",
    "test eax, eax",
    "jnz 2f",
    "mov eax, 1",
    "2:",
    "mov rbx, [rcx + 0x08]",
    "mov rbp, [rcx + 0x18]",
    "mov rsi, [rcx + 0x20]",
    "mov rdi, [rcx + 0x28]",
    "mov r12, [rcx + 0x30]",
    "mov r13, [rcx + 0x38]",
    "mov r14, [rcx + 0x40]",
    "mov r15, [rcx + 0x48]",
    "movdqu xmm6,  [rcx + 0x60]",
    "movdqu xmm7,  [rcx + 0x70]",
    "movdqu xmm8,  [rcx + 0x80]",
    "movdqu xmm9,  [rcx + 0x90]",
    "movdqu xmm10, [rcx + 0xa0]",
    "movdqu xmm11, [rcx + 0xb0]",
    "movdqu xmm12, [rcx + 0xc0]",
    "movdqu xmm13, [rcx + 0xd0]",
    "movdqu xmm14, [rcx + 0xe0]",
    "movdqu xmm15, [rcx + 0xf0]",
    "mov rsp, [rcx + 0x10]",
    "add rsp, 8",               // pop original call return slot
    "jmp qword ptr [rcx + 0x50]",
);

extern "win64" {
    fn obuntu_win64_setjmp(buf: *mut u8, frame: usize) -> i32;
    fn obuntu_win64_longjmp(buf: *mut u8, val: i32) -> !;
}

pub extern "win64" fn __p__acmdln() -> *mut usize {
    ensure_cmdlines();
    std::ptr::addr_of_mut!(ACMDLINE_PTR)
}

pub extern "win64" fn __p__wcmdln() -> *mut usize {
    ensure_cmdlines();
    std::ptr::addr_of_mut!(WCMDLINE_PTR)
}

pub extern "win64" fn _configure_narrow_argv(_mode: i32) -> i32 { 0 }
pub extern "win64" fn _configure_wide_argv(_mode: i32) -> i32 { 0 }
pub extern "win64" fn _initialize_narrow_environment() -> i32 { 0 }
pub extern "win64" fn _initialize_wide_environment() -> i32 { 0 }
pub extern "win64" fn __set_app_type(_t: i32) {}
pub extern "win64" fn __setusermatherr(_f: usize) {}
pub extern "win64" fn _set_fmode(m: i32) -> i32 { FMODE_VAL.swap(m, std::sync::atomic::Ordering::Relaxed) }
pub extern "win64" fn __p__commode() -> *mut i32 { &COMMODE_VAL as *const _ as *mut i32 }
pub extern "win64" fn _configthreadlocale(_flag: i32) -> i32 { 0 }
pub extern "win64" fn _initialize_onexit_table(_tbl: *mut c_void) -> i32 { 0 }
pub extern "win64" fn _register_onexit_function(_tbl: *mut c_void, f: Option<extern "win64" fn()>) -> i32 {
    if let Some(func) = f {
        ATEXIT_FNS.get_or_init(|| Mutex::new(Vec::new())).lock().unwrap().push(func);
    }
    0
}
pub extern "win64" fn _crt_atexit(f: Option<extern "win64" fn()>) -> i32 {
    _register_onexit_function(std::ptr::null_mut(), f)
}
pub extern "win64" fn crt_exit(code: i32) -> ! {
    if let Some(mtx) = ATEXIT_FNS.get() {
        let fns: Vec<_> = mtx.lock().unwrap().drain(..).rev().collect();
        for f in fns { f(); }
    }
    let _ = std::io::stdout().flush();
    let _ = std::io::stderr().flush();
    extern "C" { fn _exit(status: std::ffi::c_int) -> !; }
    unsafe { _exit(code as std::ffi::c_int) }
}
pub extern "win64" fn crt_abort() -> ! {
    let _ = std::io::stdout().flush();
    let _ = std::io::stderr().flush();
    extern "C" { fn _exit(status: std::ffi::c_int) -> !; }
    unsafe { _exit(3) }
}
pub extern "win64" fn crt_cexit() {}
pub extern "win64" fn __C_specific_handler(
    exception_record: *mut obuntu_win_runtime::seh::ExceptionRecord,
    establisher_frame: u64,
    context_record: *mut obuntu_win_runtime::seh::Win64Context,
    dispatcher_ctx: *mut obuntu_win_runtime::seh::DispatcherContext,
) -> i32 {
    obuntu_win_runtime::seh::c_specific_handler(
        exception_record,
        establisher_frame,
        context_record,
        dispatcher_ctx,
    )
}
pub extern "win64" fn __chkstk() {}
pub extern "win64" fn __security_check_cookie(_c: usize) {}

pub extern "win64" fn crt_atoi(s: *const u8) -> i32 {
    unsafe { read_cstr(s) }.trim().parse::<i32>().unwrap_or(0)
}
pub extern "win64" fn crt_rand() -> i32 {
    let mut x = RAND_STATE.load(std::sync::atomic::Ordering::Relaxed);
    x = x.wrapping_mul(214013).wrapping_add(2531011);
    RAND_STATE.store(x, std::sync::atomic::Ordering::Relaxed);
    ((x >> 16) & 0x7FFF) as i32
}
pub extern "win64" fn crt_srand(seed: u32) {
    RAND_STATE.store(seed, std::sync::atomic::Ordering::Relaxed);
}
pub extern "win64" fn crt_sin(x: f64) -> f64 { x.sin() }
pub extern "win64" fn crt_cos(x: f64) -> f64 { x.cos() }
pub extern "win64" fn crt_tan(x: f64) -> f64 { x.tan() }
pub extern "win64" fn crt_sqrt(x: f64) -> f64 { x.sqrt() }
pub extern "win64" fn crt_pow(x: f64, y: f64) -> f64 { x.powf(y) }
pub extern "win64" fn crt_floor(x: f64) -> f64 { x.floor() }
pub extern "win64" fn crt_ceil(x: f64) -> f64 { x.ceil() }
pub extern "win64" fn crt_fabs(x: f64) -> f64 { x.abs() }
pub extern "win64" fn crt_log(x: f64) -> f64 { x.ln() }
pub extern "win64" fn crt_exp(x: f64) -> f64 { x.exp() }
pub extern "win64" fn crt_atan2(y: f64, x: f64) -> f64 { y.atan2(x) }
pub extern "win64" fn crt_fmod(x: f64, y: f64) -> f64 { x % y }

pub fn register_symbols(reg: &SymbolRegistry) {
    let syms: &[(&str, usize)] = &[
        ("__acrt_iob_func", __acrt_iob_func as *const () as usize),
        ("__iob_func", __iob_func as *const () as usize),
        ("_errno", _errno as *const () as usize),
        ("malloc", crt_malloc as *const () as usize),
        ("calloc", crt_calloc as *const () as usize),
        ("realloc", crt_realloc as *const () as usize),
        ("free", crt_free as *const () as usize),
        ("_msize", crt_msize as *const () as usize),
        ("memcpy", crt_memcpy as *const () as usize),
        ("memmove", crt_memmove as *const () as usize),
        ("memset", crt_memset as *const () as usize),
        ("memcmp", crt_memcmp as *const () as usize),
        ("strlen", crt_strlen as *const () as usize),
        ("strcmp", crt_strcmp as *const () as usize),
        ("strncmp", crt_strncmp as *const () as usize),
        ("_stricmp", crt_stricmp as *const () as usize),
        ("strcpy", crt_strcpy as *const () as usize),
        ("wcslen", crt_wcslen as *const () as usize),
        ("puts", crt_puts as *const () as usize),
        ("putchar", crt_putchar as *const () as usize),
        ("fputs", crt_fputs as *const () as usize),
        ("fopen", crt_fopen as *const () as usize),
        ("fclose", crt_fclose as *const () as usize),
        ("fwrite", crt_fwrite as *const () as usize),
        ("fread", crt_fread as *const () as usize),
        ("fflush", crt_fflush as *const () as usize),
        ("fseek", crt_fseek as *const () as usize),
        ("ftell", crt_ftell as *const () as usize),
        ("printf", crt_printf as *const () as usize),
        ("fprintf", crt_fprintf as *const () as usize),
        ("snprintf", crt_snprintf as *const () as usize),
        ("_snprintf", crt_snprintf as *const () as usize),
        ("__stdio_common_vfprintf", __stdio_common_vfprintf as *const () as usize),
        ("__stdio_common_vsprintf", __stdio_common_vsprintf as *const () as usize),
        ("__stdio_common_vsnprintf_s", __stdio_common_vsprintf as *const () as usize),
        ("_initterm", _initterm as *const () as usize),
        ("_initterm_e", _initterm_e as *const () as usize),
        ("__p___argc", __p___argc as *const () as usize),
        ("__p___argv", __p___argv as *const () as usize),
        ("_configure_narrow_argv", _configure_narrow_argv as *const () as usize),
        ("_configure_wide_argv", _configure_wide_argv as *const () as usize),
        ("_initialize_narrow_environment", _initialize_narrow_environment as *const () as usize),
        ("_initialize_wide_environment", _initialize_wide_environment as *const () as usize),
        ("__set_app_type", __set_app_type as *const () as usize),
        ("__setusermatherr", __setusermatherr as *const () as usize),
        ("_set_fmode", _set_fmode as *const () as usize),
        ("__p__commode", __p__commode as *const () as usize),
        ("_configthreadlocale", _configthreadlocale as *const () as usize),
        ("_initialize_onexit_table", _initialize_onexit_table as *const () as usize),
        ("_register_onexit_function", _register_onexit_function as *const () as usize),
        ("_crt_atexit", _crt_atexit as *const () as usize),
        ("atexit", _crt_atexit as *const () as usize),
        ("exit", crt_exit as *const () as usize),
        ("_exit", crt_exit as *const () as usize),
        ("abort", crt_abort as *const () as usize),
        ("_cexit", crt_cexit as *const () as usize),
        ("_c_exit", crt_cexit as *const () as usize),
        ("__C_specific_handler", __C_specific_handler as *const () as usize),
        ("__chkstk", __chkstk as *const () as usize),
        ("___chkstk_ms", __chkstk as *const () as usize),
        ("__security_check_cookie", __security_check_cookie as *const () as usize),
        ("atoi", crt_atoi as *const () as usize),
        ("rand", crt_rand as *const () as usize),
        ("srand", crt_srand as *const () as usize),
        ("sin", crt_sin as *const () as usize),
        ("cos", crt_cos as *const () as usize),
        ("tan", crt_tan as *const () as usize),
        ("sqrt", crt_sqrt as *const () as usize),
        ("pow", crt_pow as *const () as usize),
        ("floor", crt_floor as *const () as usize),
        ("ceil", crt_ceil as *const () as usize),
        ("fabs", crt_fabs as *const () as usize),
        ("log", crt_log as *const () as usize),
        ("exp", crt_exp as *const () as usize),
        ("atan2", crt_atan2 as *const () as usize),
        ("fmod", crt_fmod as *const () as usize),
        ("acos", crt_acos as *const () as usize),
        ("asin", crt_asin as *const () as usize),
        ("atan", crt_atan as *const () as usize),
        ("acosh", crt_acosh as *const () as usize),
        ("asinh", crt_asinh as *const () as usize),
        ("atanh", crt_atanh as *const () as usize),
        ("cosh", crt_cosh as *const () as usize),
        ("sinh", crt_sinh as *const () as usize),
        ("tanh", crt_tanh as *const () as usize),
        ("cbrt", crt_cbrt as *const () as usize),
        ("exp2", crt_exp2 as *const () as usize),
        ("expm1", crt_expm1 as *const () as usize),
        ("log10", crt_log10 as *const () as usize),
        ("log2", crt_log2 as *const () as usize),
        ("log1p", crt_log1p as *const () as usize),
        ("hypot", crt_hypot as *const () as usize),
        ("round", crt_round as *const () as usize),
        ("trunc", crt_trunc as *const () as usize),
        ("copysign", crt_copysign as *const () as usize),
        ("fdim", crt_fdim as *const () as usize),
        ("fma", crt_fma as *const () as usize),
        ("ldexp", crt_ldexp as *const () as usize),
        // Writable data exports imported via IAT by MSVC/MinGW CRT!
        ("_fmode", &FMODE_VAL as *const _ as usize),
        ("_commode", &COMMODE_VAL as *const _ as usize),
        ("_timezone", &TIMEZONE_VAL as *const _ as usize),
        ("_iob", std::ptr::addr_of!(MSVCRT_IOB) as usize),
        ("__initenv", std::ptr::addr_of!(INITENV_PTR) as usize),
        ("_environ", ensure_environ_data()),
        ("_wenviron", ensure_wenviron_data()),
        ("__argv", ensure_argv_data()),
        ("_acmdln", { ensure_cmdlines(); std::ptr::addr_of!(ACMDLINE_PTR) as usize }),
        ("_wcmdln", { ensure_cmdlines(); std::ptr::addr_of!(WCMDLINE_PTR) as usize }),
        ("__p__acmdln", __p__acmdln as *const () as usize),
        ("__p__wcmdln", __p__wcmdln as *const () as usize),
        ("_getpid", crt_getpid as *const () as usize),
        ("_amsg_exit", crt_amsg_exit as *const () as usize),
        ("___mb_cur_max_func", crt_mb_cur_max_func as *const () as usize),
        ("isgraph", crt_isgraph as *const () as usize),
        ("atof", crt_atof as *const () as usize),
        ("strcat", crt_strcat as *const () as usize),
        ("wcscpy", crt_wcscpy as *const () as usize),
        ("_wcsnicmp", crt_wcsnicmp as *const () as usize),
        ("strspn", crt_strspn as *const () as usize),
        ("strcspn", crt_strcspn as *const () as usize),
        ("strpbrk", crt_strpbrk as *const () as usize),
        ("strtok", crt_strtok as *const () as usize),
        ("strerror", crt_strerror as *const () as usize),
        ("sprintf", crt_sprintf as *const () as usize),
        ("vfprintf", crt_vfprintf as *const () as usize),
        ("putc", crt_fputc as *const () as usize),
        ("ungetc", crt_ungetc as *const () as usize),
        ("setvbuf", crt_setvbuf as *const () as usize),
        ("setbuf", crt_setbuf as *const () as usize),
        ("localeconv", crt_localeconv as *const () as usize),
        ("_access", crt_access as *const () as usize),
        ("_getcwd", crt_getcwd as *const () as usize),
        ("_chdir", crt_chdir as *const () as usize),
        ("_mkdir", crt_mkdir as *const () as usize),
        ("_rmdir", crt_rmdir as *const () as usize),
        ("_unlink", crt_unlink as *const () as usize),
        ("rename", crt_rename as *const () as usize),
        ("_chmod", crt_chmod as *const () as usize),
        ("_umask", crt_umask as *const () as usize),
        ("clock", crt_clock as *const () as usize),
        ("_fpreset", crt_fpreset as *const () as usize),
        ("mbstowcs_s", crt_mbstowcs_s as *const () as usize),
        ("_sopen_s", crt_sopen_s as *const () as usize),
        ("_fsopen", crt_fsopen as *const () as usize),
        ("_open", crt_open as *const () as usize),
        ("_fdopen", crt_fdopen as *const () as usize),
        ("_lseeki64", crt_lseeki64 as *const () as usize),
        ("_telli64", crt_telli64 as *const () as usize),
        ("_gmtime64", crt_gmtime64 as *const () as usize),
        ("_localtime64", crt_gmtime64 as *const () as usize),
        ("_mktime64", crt_mktime64 as *const () as usize),
        ("_ctime64", crt_ctime64 as *const () as usize),
        ("strftime", crt_strftime as *const () as usize),
        ("_fstat64", crt_fstat64 as *const () as usize),
        ("_setjmp", obuntu_win64_setjmp as *const () as usize),
        ("setjmp", obuntu_win64_setjmp as *const () as usize),
        ("longjmp", obuntu_win64_longjmp as *const () as usize),
        ("_strtoi64", crt_strtoll as *const () as usize),
        ("_strtoui64", crt_strtoll as *const () as usize),
        // Startup, env, stdio, strings, threads, C++ runtime
        ("_set_app_type", __set_app_type as *const () as usize),
        ("__p__fmode", __p__fmode as *const () as usize),
        ("__p___wargv", __p___wargv as *const () as usize),
        ("__p__environ", __p__environ as *const () as usize),
        ("__p__wenviron", __p__wenviron as *const () as usize),
        ("_get_initial_narrow_environment", _get_initial_narrow_environment as *const () as usize),
        ("_get_initial_wide_environment", _get_initial_wide_environment as *const () as usize),
        ("__getmainargs", __getmainargs as *const () as usize),
        ("__wgetmainargs", __wgetmainargs as *const () as usize),
        ("_set_new_mode", _set_new_mode as *const () as usize),
        ("_set_invalid_parameter_handler", _set_invalid_parameter_handler as *const () as usize),
        ("_onexit", _onexit as *const () as usize),
        ("__dllonexit", __dllonexit as *const () as usize),
        ("_crt_at_quick_exit", _crt_atexit as *const () as usize),
        ("_beginthreadex", _beginthreadex as *const () as usize),
        ("_endthreadex", _endthreadex as *const () as usize),
        ("_purecall", _purecall as *const () as usize),
        ("_XcptFilter", _XcptFilter as *const () as usize),
        ("__CxxFrameHandler", __CxxFrameHandler as *const () as usize),
        ("__CxxFrameHandler3", __CxxFrameHandler as *const () as usize),
        ("__CxxFrameHandler4", __CxxFrameHandler4 as *const () as usize),
        ("_CxxThrowException", obuntu_win_runtime::cxx_eh::cxx_throw_exception as *const () as usize),
        ("??_7type_info@@6B@", TYPE_INFO_VTBL.as_ptr() as usize),
        ("?terminate@@YAXXZ", crt_terminate as *const () as usize),
        ("??1type_info@@UEAA@XZ", crt_type_info_dtor as *const () as usize),
        ("fputc", crt_fputc as *const () as usize),
        ("fgetc", crt_fgetc as *const () as usize),
        ("fgets", crt_fgets as *const () as usize),
        ("feof", crt_feof as *const () as usize),
        ("ferror", crt_ferror as *const () as usize),
        ("clearerr", crt_clearerr as *const () as usize),
        ("_fileno", crt_fileno as *const () as usize),
        ("_isatty", crt_isatty as *const () as usize),
        ("_setmode", crt_setmode as *const () as usize),
        ("_lock_file", crt_lock_file as *const () as usize),
        ("_unlock_file", crt_unlock_file as *const () as usize),
        ("_get_osfhandle", crt_get_osfhandle as *const () as usize),
        ("_open_osfhandle", crt_open_osfhandle as *const () as usize),
        ("_dup", crt_dup as *const () as usize),
        ("_dup2", crt_dup2 as *const () as usize),
        ("_pipe", crt_pipe as *const () as usize),
        ("_spawnve", crt_spawnve as *const () as usize),
        ("_spawnv", crt_spawnv as *const () as usize),
        ("_spawnvp", crt_spawnv as *const () as usize),
        ("_spawnvpe", crt_spawnve as *const () as usize),
        ("_close", crt_close_fd as *const () as usize),
        ("_read", crt_read_fd as *const () as usize),
        ("_write", crt_write_fd as *const () as usize),
        ("_waccess", crt_waccess as *const () as usize),
        ("_getdrive", crt_getdrive as *const () as usize),
        ("signal", crt_signal as *const () as usize),
        ("_putenv", crt_putenv as *const () as usize),
        ("wcsncmp", crt_wcsncmp as *const () as usize),
        ("_vsnprintf", crt_vsnprintf as *const () as usize),
        ("vsnprintf", crt_vsnprintf as *const () as usize),
        ("_vscprintf", crt_vscprintf as *const () as usize),
        ("_wfopen", crt_wfopen as *const () as usize),
        ("strchr", crt_strchr as *const () as usize),
        ("strrchr", crt_strrchr as *const () as usize),
        ("strstr", crt_strstr as *const () as usize),
        ("_strnicmp", crt_strnicmp as *const () as usize),
        ("_strdup", crt_strdup as *const () as usize),
        ("wcscmp", crt_wcscmp as *const () as usize),
        ("wcsstr", crt_wcsstr as *const () as usize),
        ("_time64", crt_time64 as *const () as usize),
        ("_tzset", crt_tzset as *const () as usize),
        ("__daylight", __daylight as *const () as usize),
        ("__timezone", __timezone as *const () as usize),
        ("isalpha", crt_isalpha as *const () as usize),
        ("isdigit", crt_isdigit as *const () as usize),
        ("isalnum", crt_isalnum as *const () as usize),
        ("isspace", crt_isspace as *const () as usize),
        ("isxdigit", crt_isxdigit as *const () as usize),
        ("isupper", crt_isupper as *const () as usize),
        ("islower", crt_islower as *const () as usize),
        ("isprint", crt_isprint as *const () as usize),
        ("iscntrl", crt_iscntrl as *const () as usize),
        ("ispunct", crt_ispunct as *const () as usize),
        ("tolower", crt_tolower as *const () as usize),
        ("toupper", crt_toupper as *const () as usize),
        ("iswalpha", crt_iswalpha as *const () as usize),
        ("iswdigit", crt_iswdigit as *const () as usize),
        ("iswspace", crt_iswspace as *const () as usize),
        ("towlower", crt_towlower as *const () as usize),
        ("towupper", crt_towupper as *const () as usize),
        ("setlocale", crt_setlocale as *const () as usize),
        ("rand_s", crt_rand_s as *const () as usize),
        ("getenv", crt_getenv as *const () as usize),
        ("_fullpath", crt_fullpath as *const () as usize),
        ("memchr", crt_memchr as *const () as usize),
        ("strncpy", crt_strncpy as *const () as usize),
        ("strtol", crt_strtol as *const () as usize),
        ("strtoll", crt_strtoll as *const () as usize),
        ("strtoul", crt_strtol as *const () as usize),
        ("strtoull", crt_strtoll as *const () as usize),
        ("strtod", crt_strtod as *const () as usize),
        ("qsort", crt_qsort as *const () as usize),
        ("bsearch", crt_bsearch as *const () as usize),
    ];
    reg.register_many("ucrtbase.dll", syms);
    reg.register_many("msvcrt.dll", syms);
    reg.register_many("vcruntime140.dll", syms);
}

}
pub use __win_abi_impl::*;
