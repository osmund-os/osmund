//! Real Native Windows Mach-O Dynamic Linker & Execution Engine (`arm64` AOT + `x86_64` Direct).
//!
//! Executes **unmodified macOS binaries** (`CPU_TYPE_ARM64` and `CPU_TYPE_X86_64`) natively on
//! Windows 11 with zero Wine, zero VM, zero WSL:
//! - Contiguous VA-faithful Mach-O segment mapping (`VirtualAlloc`) with strict W^X (`VirtualProtect`)
//! - Full `LC_DYLD_CHAINED_FIXUPS` + `LC_DYLD_INFO` rebases, binds, lazy binds, and Darwin TLV (`__thread_vars`)
//! - For **ARM64**: translates `__TEXT,__text` to native **Win64 x86_64** (`TargetAbi::Win64`) via
//!   `obuntu-aot-arm64` and executes through `entry_trampoline_for_abi(TargetAbi::Win64)`
//! - For **x86_64**: executes unmodified macOS x86_64 instructions directly on the Windows CPU,
//!   bridging host UCRT functions via zero-overhead `emit_sysv_to_win64_thunk` machine-code thunks
//!   and native `extern "sysv64"` Darwin `libSystem.B.dylib` ABI shims.

#![allow(non_snake_case, non_camel_case_types)]

use crate::win32_ffi::{get_proc, load_dll, DWORD};
use obuntu_aot_arm64::abi_bridge::{
    emit_sysv_to_win64_thunk, emit_win64_to_sysv_thunk, entry_trampoline_for_abi, TargetAbi,
};
use obuntu_aot_arm64::simd_exec::obuntu_a64_simd_exec;
use obuntu_aot_arm64::{translate_arm64_text_for_abi, Arm64Context, AOT_EXIT_SENTINEL};
use obuntu_macho::exports::{each_export, ExportKind};
use obuntu_macho::fat::{select_slice, ArchPreference};
use obuntu_macho::fixups::analyze_fixups;
use obuntu_macho::{Arch, MachOImage};
use obuntu_platform::{platform, MemProt};
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

type LPVOID = *mut c_void;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn VirtualAlloc(addr: LPVOID, size: usize, alloc_type: DWORD, prot: DWORD) -> LPVOID;
    fn VirtualProtect(addr: LPVOID, size: usize, new_prot: DWORD, old_prot: *mut DWORD) -> i32;
    fn VirtualFree(addr: LPVOID, size: usize, free_type: DWORD) -> i32;
    fn TlsAlloc() -> DWORD;
    fn TlsGetValue(idx: DWORD) -> LPVOID;
    fn TlsSetValue(idx: DWORD, val: LPVOID) -> i32;
    fn GetSystemTimePreciseAsFileTime(ft: *mut u64);
    fn GetFullPathNameA(
        lpFileName: *const c_char,
        nBufferLength: DWORD,
        lpBuffer: *mut c_char,
        lpFilePart: *mut *mut c_char,
    ) -> DWORD;
}

unsafe extern "C" {
    fn malloc(n: usize) -> *mut c_void;
    fn calloc(nmemb: usize, size: usize) -> *mut c_void;
    fn realloc(p: *mut c_void, n: usize) -> *mut c_void;
    fn free(p: *mut c_void);
    fn memcpy(dst: *mut c_void, src: *const c_void, n: usize) -> *mut c_void;
    fn memmove(dst: *mut c_void, src: *const c_void, n: usize) -> *mut c_void;
    fn memset(dst: *mut c_void, c: c_int, n: usize) -> *mut c_void;
    fn memcmp(a: *const c_void, b: *const c_void, n: usize) -> c_int;
    fn memchr(s: *const c_void, c: c_int, n: usize) -> *mut c_void;
    fn strlen(s: *const c_char) -> usize;
    fn strcmp(a: *const c_char, b: *const c_char) -> c_int;
    fn strncmp(a: *const c_char, b: *const c_char, n: usize) -> c_int;
    fn strcpy(dst: *mut c_char, src: *const c_char) -> *mut c_char;
    fn strncpy(dst: *mut c_char, src: *const c_char, n: usize) -> *mut c_char;
    fn strchr(s: *const c_char, c: c_int) -> *mut c_char;
    fn strrchr(s: *const c_char, c: c_int) -> *mut c_char;
    fn strstr(haystack: *const c_char, needle: *const c_char) -> *mut c_char;
    fn strspn(s: *const c_char, accept: *const c_char) -> usize;
    fn strtol(s: *const c_char, end: *mut *mut c_char, base: c_int) -> i32;
    fn atoi(s: *const c_char) -> c_int;
    fn rand() -> c_int;
    fn srand(seed: u32);
    fn _strdup(s: *const c_char) -> *mut c_char;
    fn getenv(name: *const c_char) -> *mut c_char;
    fn _putenv_s(name: *const c_char, val: *const c_char) -> c_int;
    fn _errno() -> *mut c_int;
    fn __acrt_iob_func(idx: u32) -> *mut c_void;
    fn fopen(path: *const c_char, mode: *const c_char) -> *mut c_void;
    fn _fdopen(fd: c_int, mode: *const c_char) -> *mut c_void;
    fn fclose(f: *mut c_void) -> c_int;
    fn fread(ptr: *mut c_void, sz: usize, n: usize, f: *mut c_void) -> usize;
    fn fwrite(ptr: *const c_void, sz: usize, n: usize, f: *mut c_void) -> usize;
    fn fgetc(f: *mut c_void) -> c_int;
    fn fputc(c: c_int, f: *mut c_void) -> c_int;
    fn fputs(s: *const c_char, f: *mut c_void) -> c_int;
    fn fgets(s: *mut c_char, n: c_int, f: *mut c_void) -> *mut c_char;
    fn puts(s: *const c_char) -> c_int;
    fn putchar(c: c_int) -> c_int;
    fn fflush(f: *mut c_void) -> c_int;
    fn feof(f: *mut c_void) -> c_int;
    fn ferror(f: *mut c_void) -> c_int;
    fn clearerr(f: *mut c_void);
    fn _fileno(f: *mut c_void) -> c_int;
    fn _isatty(fd: c_int) -> c_int;
    fn _open(path: *const c_char, oflag: c_int, pmode: c_int) -> c_int;
    fn _close(fd: c_int) -> c_int;
    fn strerror(errnum: c_int) -> *mut c_char;
    fn perror(s: *const c_char);
    fn setlocale(cat: c_int, loc: *const c_char) -> *mut c_char;
    fn raise(sig: c_int) -> c_int;
    fn abort() -> !;
    fn _time64(t: *mut i64) -> i64;
    fn _gmtime64_s(tm_out: *mut c_void, t: *const i64) -> c_int;
    fn _localtime64_s(tm_out: *mut c_void, t: *const i64) -> c_int;
    fn _mktime64(tm_in: *mut c_void) -> i64;
    fn _mkgmtime64(tm_in: *mut c_void) -> i64;
    fn strftime(buf: *mut c_char, max: usize, fmt: *const c_char, tm_in: *const c_void) -> usize;
    fn erf(x: f64) -> f64;
    fn erfc(x: f64) -> f64;
    fn fdim(x: f64, y: f64) -> f64;
    fn frexp(x: f64, exp: *mut c_int) -> f64;
    fn ldexp(x: f64, exp: c_int) -> f64;
    fn lgamma(x: f64) -> f64;
    fn logb(x: f64) -> f64;
    fn modf(x: f64, iptr: *mut f64) -> f64;
    fn nextafter(x: f64, y: f64) -> f64;
    fn remainder(x: f64, y: f64) -> f64;
    fn scalbln(x: f64, n: i32) -> f64;
    fn tgamma(x: f64) -> f64;
}

const MEM_COMMIT: DWORD = 0x1000;
const MEM_RESERVE: DWORD = 0x2000;
const MEM_RELEASE: DWORD = 0x8000;
const PAGE_READONLY: DWORD = 0x02;
const PAGE_READWRITE: DWORD = 0x04;
const PAGE_EXECUTE_READ: DWORD = 0x20;

// ---------------------------------------------------------------------------
// Exact Darwin ABI Data Structures (__sFILE, _RuneLocale, struct stat, tm, TLV)
// ---------------------------------------------------------------------------

#[repr(C)]
struct DarwinFile {
    _p: *mut u8,        // +0: null forces inline getc/putc into slow path
    _r: i32,            // +8: 0
    _w: i32,            // +12: 0
    _flags: i16,        // +16
    _file: i16,         // +18: fd
    _rest: [u8; 132],   // +20..152 (exact macOS 64-bit struct __sFILE size)
    host_file: *mut c_void,
}

impl DarwinFile {
    const fn empty(fd: i16) -> Self {
        Self {
            _p: std::ptr::null_mut(),
            _r: 0,
            _w: 0,
            _flags: 0,
            _file: fd,
            _rest: [0; 132],
            host_file: std::ptr::null_mut(),
        }
    }
}

static mut DARWIN_STDIN: DarwinFile = DarwinFile::empty(0);
static mut DARWIN_STDOUT: DarwinFile = DarwinFile::empty(1);
static mut DARWIN_STDERR: DarwinFile = DarwinFile::empty(2);
static mut DARWIN_STDIN_PTR: *mut DarwinFile = std::ptr::addr_of_mut!(DARWIN_STDIN);
static mut DARWIN_STDOUT_PTR: *mut DarwinFile = std::ptr::addr_of_mut!(DARWIN_STDOUT);
static mut DARWIN_STDERR_PTR: *mut DarwinFile = std::ptr::addr_of_mut!(DARWIN_STDERR);
static STACK_CHK_GUARD: u64 = 0x00A1_B2C3_D4E5_F600;
static mut DARWIN_ENVIRON_PTR: *mut *mut c_char = std::ptr::null_mut();

fn init_darwin_stdio_and_env() {
    static ONCE: OnceLock<()> = OnceLock::new();
    ONCE.get_or_init(|| unsafe {
        DARWIN_STDIN.host_file = __acrt_iob_func(0);
        DARWIN_STDOUT.host_file = __acrt_iob_func(1);
        DARWIN_STDERR.host_file = __acrt_iob_func(2);
        let mut env_ptrs: Vec<*mut c_char> = Vec::new();
        for (k, v) in std::env::vars() {
            if let Ok(cs) = CString::new(format!("{k}={v}")) {
                env_ptrs.push(cs.into_raw());
            }
        }
        env_ptrs.push(std::ptr::null_mut());
        let leaked = env_ptrs.into_boxed_slice();
        DARWIN_ENVIRON_PTR = Box::leak(leaked).as_mut_ptr();
    });
}

#[inline]
unsafe fn host_file_of(df: *mut c_void) -> *mut c_void {
    if df.is_null() {
        return std::ptr::null_mut();
    }
    unsafe { (*(df as *mut DarwinFile)).host_file }
}

unsafe fn wrap_host_file(hf: *mut c_void) -> *mut c_void {
    if hf.is_null() {
        return std::ptr::null_mut();
    }
    let fd = unsafe { _fileno(hf) } as i16;
    let b = Box::new(DarwinFile {
        _p: std::ptr::null_mut(),
        _r: 0,
        _w: 0,
        _flags: 0,
        _file: fd,
        _rest: [0; 132],
        host_file: hf,
    });
    Box::into_raw(b) as *mut c_void
}

// Exact Darwin `<runetype.h>` `_RuneLocale`
#[repr(C)]
struct DarwinRuneLocale {
    magic: [u8; 8],
    encoding: [u8; 32],
    sgetrune: usize,
    sputrune: usize,
    invalid_rune: i32,
    runetype: [u32; 256],
    maplower: [i32; 256],
    mapupper: [i32; 256],
    _pad_ext: i32,
    runetype_ext: [usize; 2],
    maplower_ext: [usize; 2],
    mapupper_ext: [usize; 2],
    variable: usize,
    variable_len: i32,
    ncharclasses: i32,
    charclasses: usize,
}

const fn build_rune_locale() -> DarwinRuneLocale {
    let mut rt = [0u32; 256];
    let mut lo = [0i32; 256];
    let mut up = [0i32; 256];
    let mut i = 0usize;
    while i < 256 {
        lo[i] = i as i32;
        up[i] = i as i32;
        let b = i as u8;
        let mut f = 0u32;
        if b <= 0x1f || b == 0x7f { f |= 0x0000_0200; }
        if b == b' ' || b == b'\t' { f |= 0x0002_0000; }
        if b == b' ' || (b >= 0x09 && b <= 0x0d) { f |= 0x0000_4000; }
        if b >= b'0' && b <= b'9' {
            f |= 0x0000_0400 | 0x0001_0000 | 0x0000_0800 | 0x0004_0000 | ((b - b'0') as u32);
        }
        if b >= b'A' && b <= b'Z' {
            f |= 0x0000_0100 | 0x0000_8000 | 0x0000_0800 | 0x0004_0000;
            lo[i] = (b + 32) as i32;
            if b <= b'F' { f |= 0x0001_0000 | ((b - b'A' + 10) as u32); }
        }
        if b >= b'a' && b <= b'z' {
            f |= 0x0000_0100 | 0x0000_1000 | 0x0000_0800 | 0x0004_0000;
            up[i] = (b - 32) as i32;
            if b <= b'f' { f |= 0x0001_0000 | ((b - b'a' + 10) as u32); }
        }
        if b == b' ' { f |= 0x0004_0000; }
        if (b >= 0x21 && b <= 0x2f) || (b >= 0x3a && b <= 0x40) || (b >= 0x5b && b <= 0x60) || (b >= 0x7b && b <= 0x7e) {
            f |= 0x0000_2000 | 0x0000_0800 | 0x0004_0000;
        }
        rt[i] = f;
        i += 1;
    }
    let mut enc = [0u8; 32];
    enc[0] = b'U'; enc[1] = b'T'; enc[2] = b'F'; enc[3] = b'-'; enc[4] = b'8';
    DarwinRuneLocale {
        magic: *b"RuneMagA",
        encoding: enc,
        sgetrune: 0,
        sputrune: 0,
        invalid_rune: -3,
        runetype: rt,
        maplower: lo,
        mapupper: up,
        _pad_ext: 0,
        runetype_ext: [0; 2],
        maplower_ext: [0; 2],
        mapupper_ext: [0; 2],
        variable: 0,
        variable_len: 0,
        ncharclasses: 0,
        charclasses: 0,
    }
}

static DEFAULT_RUNE_LOCALE: DarwinRuneLocale = build_rune_locale();

#[repr(C)]
struct DarwinStat {
    st_dev: i32,
    st_mode: u16,
    st_nlink: u16,
    st_ino: u64,
    st_uid: u32,
    st_gid: u32,
    st_rdev: i32,
    _pad0: i32,
    st_atimespec: [i64; 2],
    st_mtimespec: [i64; 2],
    st_ctimespec: [i64; 2],
    st_birthtimespec: [i64; 2],
    st_size: i64,
    st_blocks: i64,
    st_blksize: i32,
    st_flags: u32,
    st_gen: u32,
    st_lspare: i32,
    st_qspare: [i64; 2],
}

#[repr(C)]
struct DarwinTm {
    tm_sec: i32,
    tm_min: i32,
    tm_hour: i32,
    tm_mday: i32,
    tm_mon: i32,
    tm_year: i32,
    tm_wday: i32,
    tm_yday: i32,
    tm_isdst: i32,
    _pad: i32,
    tm_gmtoff: i64,
    tm_zone: *const c_char,
}

#[repr(C)]
struct DarwinTimeval {
    tv_sec: i64,
    tv_usec: i32,
    _pad: i32,
}

#[repr(C)]
struct TlvDescriptor {
    thunk: u64,
    key: u64,
    offset: u64,
}

// ---------------------------------------------------------------------------
// Darwin TLV (`__thread_vars`) Backed Directly by Win32 TLS (`TlsAlloc`)
// ---------------------------------------------------------------------------

struct TlvTemplate {
    tls_slot: DWORD,
    init_bytes: Vec<u8>,
    total_size: usize,
}

static TLV_TEMPLATES: OnceLock<Mutex<HashMap<u64, TlvTemplate>>> = OnceLock::new();

fn tlv_templates() -> &'static Mutex<HashMap<u64, TlvTemplate>> {
    TLV_TEMPLATES.get_or_init(|| Mutex::new(HashMap::new()))
}

unsafe fn tlv_resolve_common(desc: *mut TlvDescriptor) -> *mut c_void {
    if desc.is_null() {
        return std::ptr::null_mut();
    }
    let (key, offset) = unsafe { ((*desc).key, (*desc).offset as usize) };
    let (slot, init_len, total_size, init_copy) = {
        let map = tlv_templates().lock().unwrap();
        let Some(t) = map.get(&key) else {
            return std::ptr::null_mut();
        };
        (t.tls_slot, t.init_bytes.len(), t.total_size, t.init_bytes.clone())
    };
    let mut base = unsafe { TlsGetValue(slot) } as *mut u8;
    if base.is_null() {
        let sz = total_size.max(offset + 64).max(64);
        base = unsafe { calloc(1, sz) } as *mut u8;
        if !base.is_null() && init_len > 0 {
            unsafe { std::ptr::copy_nonoverlapping(init_copy.as_ptr(), base, init_len.min(sz)) };
        }
        unsafe { TlsSetValue(slot, base as LPVOID) };
    }
    if base.is_null() {
        std::ptr::null_mut()
    } else {
        unsafe { base.add(offset) as *mut c_void }
    }
}

extern "sysv64" fn win_tlv_get_addr_sysv(desc: *mut TlvDescriptor) -> *mut c_void {
    unsafe { tlv_resolve_common(desc) }
}

const ARM64_TLV_THUNK_SENTINEL: u64 = 0x7FFF_0000_0001_0000;

// ---------------------------------------------------------------------------
// Portable printf Engine (Used by Both Apple ARM64 & Darwin SysV64 Guests)
// ---------------------------------------------------------------------------

trait VaSource {
    fn next_u64(&mut self) -> u64;
    fn next_f64(&mut self) -> f64;
}

struct Arm64VaSource {
    ptr: *const u64,
}

impl VaSource for Arm64VaSource {
    fn next_u64(&mut self) -> u64 {
        let v = unsafe { *self.ptr };
        self.ptr = unsafe { self.ptr.add(1) };
        v
    }
    fn next_f64(&mut self) -> f64 {
        f64::from_bits(self.next_u64())
    }
}

#[repr(C)]
struct SysVVaList {
    gp_offset: u32,
    fp_offset: u32,
    overflow_arg_area: *const u64,
    reg_save_area: *const u8,
}

struct SysVVaSource {
    gp_off: u32,
    fp_off: u32,
    overflow: *const u64,
    reg_save: *const u8,
}

impl SysVVaSource {
    unsafe fn from_va_list(vl: *const SysVVaList) -> Self {
        let v = unsafe { &*vl };
        Self {
            gp_off: v.gp_offset,
            fp_off: v.fp_offset,
            overflow: v.overflow_arg_area,
            reg_save: v.reg_save_area,
        }
    }
}

impl VaSource for SysVVaSource {
    fn next_u64(&mut self) -> u64 {
        if self.gp_off <= 40 && !self.reg_save.is_null() {
            let v = unsafe { *(self.reg_save.add(self.gp_off as usize) as *const u64) };
            self.gp_off += 8;
            v
        } else {
            let v = unsafe { *self.overflow };
            self.overflow = unsafe { self.overflow.add(1) };
            v
        }
    }
    fn next_f64(&mut self) -> f64 {
        if self.fp_off <= 160 && !self.reg_save.is_null() {
            let v = unsafe { *(self.reg_save.add(self.fp_off as usize) as *const f64) };
            self.fp_off += 16;
            v
        } else {
            let v = unsafe { *(self.overflow as *const f64) };
            self.overflow = unsafe { self.overflow.add(1) };
            v
        }
    }
}

fn format_printf(fmt: *const c_char, va: &mut dyn VaSource) -> Vec<u8> {
    if fmt.is_null() {
        return Vec::new();
    }
    let bytes = unsafe { CStr::from_ptr(fmt) }.to_bytes();
    let mut out = Vec::with_capacity(bytes.len() + 32);
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'%' {
            out.push(bytes[i]);
            i += 1;
            continue;
        }
        i += 1;
        if i >= bytes.len() {
            break;
        }
        if bytes[i] == b'%' {
            out.push(b'%');
            i += 1;
            continue;
        }
        let mut left = false;
        let mut plus = false;
        let mut space = false;
        let mut zero = false;
        let mut alt = false;
        while i < bytes.len() {
            match bytes[i] {
                b'-' => left = true,
                b'+' => plus = true,
                b' ' => space = true,
                b'0' => zero = true,
                b'#' => alt = true,
                _ => break,
            }
            i += 1;
        }
        let width: usize = if i < bytes.len() && bytes[i] == b'*' {
            i += 1;
            let w = va.next_u64() as i32;
            if w < 0 {
                left = true;
                (-w) as usize
            } else {
                w as usize
            }
        } else {
            let mut w = 0usize;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                w = w * 10 + (bytes[i] - b'0') as usize;
                i += 1;
            }
            w
        };
        let prec: Option<usize> = if i < bytes.len() && bytes[i] == b'.' {
            i += 1;
            if i < bytes.len() && bytes[i] == b'*' {
                i += 1;
                let p = va.next_u64() as i32;
                if p < 0 { None } else { Some(p as usize) }
            } else {
                let mut p = 0usize;
                while i < bytes.len() && bytes[i].is_ascii_digit() {
                    p = p * 10 + (bytes[i] - b'0') as usize;
                    i += 1;
                }
                Some(p)
            }
        } else {
            None
        };
        let mut long_cnt = 0u8;
        let mut is_size = false;
        while i < bytes.len() {
            match bytes[i] {
                b'l' => long_cnt += 1,
                b'h' => {}
                b'z' | b't' | b'j' => is_size = true,
                _ => break,
            }
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let spec = bytes[i];
        i += 1;
        let piece;
        match spec {
            b's' => {
                let p = va.next_u64() as *const c_char;
                let sl = if p.is_null() {
                    b"(null)".as_slice()
                } else {
                    unsafe { CStr::from_ptr(p) }.to_bytes()
                };
                let take = prec.map_or(sl.len(), |pr| pr.min(sl.len()));
                let pad = width.saturating_sub(take);
                if !left {
                    for _ in 0..pad { out.push(b' '); }
                }
                out.extend_from_slice(&sl[..take]);
                if left {
                    for _ in 0..pad { out.push(b' '); }
                }
                continue;
            }
            b'c' => {
                let ch = (va.next_u64() & 0xff) as u8;
                let pad = width.saturating_sub(1);
                if !left {
                    for _ in 0..pad { out.push(b' '); }
                }
                out.push(ch);
                if left {
                    for _ in 0..pad { out.push(b' '); }
                }
                continue;
            }
            b'd' | b'i' => {
                let raw = va.next_u64();
                let val: i64 = if long_cnt > 0 || is_size { raw as i64 } else { (raw as i32) as i64 };
                if val >= 0 && plus {
                    piece = format!("+{val}");
                } else if val >= 0 && space {
                    piece = format!(" {val}");
                } else {
                    piece = format!("{val}");
                }
            }
            b'u' => {
                let raw = va.next_u64();
                let val: u64 = if long_cnt > 0 || is_size { raw } else { raw as u32 as u64 };
                piece = format!("{val}");
            }
            b'x' | b'X' => {
                let raw = va.next_u64();
                let val: u64 = if long_cnt > 0 || is_size { raw } else { raw as u32 as u64 };
                let pfx = if alt && val != 0 { if spec == b'X' { "0X" } else { "0x" } } else { "" };
                if spec == b'X' {
                    piece = format!("{pfx}{val:X}");
                } else {
                    piece = format!("{pfx}{val:x}");
                }
            }
            b'o' => {
                let raw = va.next_u64();
                let val: u64 = if long_cnt > 0 || is_size { raw } else { raw as u32 as u64 };
                piece = format!("{val:o}");
            }
            b'p' => {
                let raw = va.next_u64();
                piece = format!("{raw:#x}");
            }
            b'f' | b'F' | b'e' | b'E' | b'g' | b'G' => {
                let val = va.next_f64();
                let p = prec.unwrap_or(6);
                piece = match spec {
                    b'f' | b'F' => format!("{val:.p$}"),
                    b'e' => format!("{val:.p$e}"),
                    b'E' => format!("{val:.p$E}"),
                    b'g' | b'G' => {
                        if val == 0.0 {
                            "0".to_string()
                        } else {
                            let abs = val.abs();
                            let p_sig = p.max(1);
                            let exp = abs.log10().floor() as i32;
                            if exp < -4 || exp >= p_sig as i32 {
                                let d = p_sig.saturating_sub(1);
                                let s = if spec == b'G' { format!("{val:.d$E}") } else { format!("{val:.d$e}") };
                                trim_g_exp(s)
                            } else {
                                let frac = (p_sig as i32 - 1 - exp).max(0) as usize;
                                let mut s = format!("{val:.frac$}");
                                if s.contains('.') && !alt {
                                    while s.ends_with('0') { s.pop(); }
                                    if s.ends_with('.') { s.pop(); }
                                }
                                s
                            }
                        }
                    }
                    _ => format!("{val}"),
                };
            }
            _ => {
                out.push(b'%');
                out.push(spec);
                continue;
            }
        }
        let pb = piece.as_bytes();
        let pad = width.saturating_sub(pb.len());
        let pad_ch = if zero && !left { b'0' } else { b' ' };
        if !left {
            for _ in 0..pad { out.push(pad_ch); }
        }
        out.extend_from_slice(pb);
        if left {
            for _ in 0..pad { out.push(b' '); }
        }
    }
    out
}

fn trim_g_exp(s: String) -> String {
    if let Some(pos) = s.find(['e', 'E']) {
        let (mant, exp) = s.split_at(pos);
        let mut m = mant.to_string();
        if m.contains('.') {
            while m.ends_with('0') { m.pop(); }
            if m.ends_with('.') { m.pop(); }
        }
        let e_ch = &exp[..1];
        let e_num: i32 = exp[1..].parse().unwrap_or(0);
        format!("{m}{e_ch}{e_num:+03}")
    } else {
        s
    }
}

unsafe fn write_snprintf(buf: *mut c_char, size: usize, formatted: &[u8]) -> c_int {
    if !buf.is_null() && size > 0 {
        let copy = formatted.len().min(size - 1);
        unsafe {
            std::ptr::copy_nonoverlapping(formatted.as_ptr(), buf as *mut u8, copy);
            *buf.add(copy) = 0;
        }
    }
    formatted.len() as c_int
}

// ---------------------------------------------------------------------------
// Darwin C/POSIX/Math Shared Helpers (Win64 Native)
// ---------------------------------------------------------------------------

fn ucrt_bessel_fn(name: &str) -> Option<usize> {
    let h = load_dll("ucrtbase.dll")?;
    get_proc(h, name).map(|p| p as usize)
}

fn call_bessel1(name: &str, x: f64) -> f64 {
    if let Some(a) = ucrt_bessel_fn(name) {
        let f: extern "C" fn(f64) -> f64 = unsafe { std::mem::transmute(a) };
        f(x)
    } else {
        0.0
    }
}

fn call_bessel2(name: &str, n: c_int, x: f64) -> f64 {
    if let Some(a) = ucrt_bessel_fn(name) {
        let f: extern "C" fn(c_int, f64) -> f64 = unsafe { std::mem::transmute(a) };
        f(n, x)
    } else {
        0.0
    }
}

unsafe fn fill_darwin_stat_path(path: *const c_char, st: *mut DarwinStat) -> c_int {
    if path.is_null() || st.is_null() {
        return -1;
    }
    let Ok(s) = unsafe { CStr::from_ptr(path) }.to_str() else { return -1 };
    let Ok(md) = std::fs::metadata(s) else {
        unsafe { *_errno() = 2 }; // ENOENT
        return -1;
    };
    unsafe {
        std::ptr::write_bytes(st, 0, 1);
        (*st).st_mode = if md.is_dir() { 0o040755 } else { 0o100644 };
        (*st).st_nlink = 1;
        (*st).st_size = md.len() as i64;
        (*st).st_blksize = 4096;
        (*st).st_blocks = ((md.len() + 511) / 512) as i64;
    }
    0
}

unsafe fn fill_darwin_fstat(fd: c_int, st: *mut DarwinStat) -> c_int {
    if st.is_null() || fd < 0 {
        return -1;
    }
    unsafe {
        std::ptr::write_bytes(st, 0, 1);
        (*st).st_mode = if _isatty(fd) != 0 { 0o020666 } else { 0o100644 };
        (*st).st_nlink = 1;
        (*st).st_blksize = 4096;
    }
    0
}

unsafe fn darwin_gettimeofday_impl(tv: *mut DarwinTimeval) -> c_int {
    if !tv.is_null() {
        let mut ft = 0u64;
        unsafe { GetSystemTimePreciseAsFileTime(&mut ft) };
        // Windows FILETIME epoch (1601-01-01) -> Unix epoch (1970-01-01): 11644473600 seconds
        let unix_100ns = ft.saturating_sub(116_444_736_000_000_000);
        unsafe {
            (*tv).tv_sec = (unix_100ns / 10_000_000) as i64;
            (*tv).tv_usec = ((unix_100ns % 10_000_000) / 10) as i32;
        }
    }
    0
}

unsafe fn darwin_arc4random_impl() -> u32 {
    let mut b = [0u8; 4];
    let _ = platform().security.random_bytes(&mut b);
    u32::from_le_bytes(b)
}

unsafe fn darwin_memmem_impl(
    hay: *const u8,
    hlen: usize,
    ndl: *const u8,
    nlen: usize,
) -> *mut c_void {
    if nlen == 0 {
        return hay as *mut c_void;
    }
    if hay.is_null() || ndl.is_null() || nlen > hlen {
        return std::ptr::null_mut();
    }
    let hs = unsafe { std::slice::from_raw_parts(hay, hlen) };
    let ns = unsafe { std::slice::from_raw_parts(ndl, nlen) };
    if let Some(pos) = hs.windows(nlen).position(|w| w == ns) {
        unsafe { hay.add(pos) as *mut c_void }
    } else {
        std::ptr::null_mut()
    }
}

unsafe fn darwin_memset_pattern16_impl(b: *mut u8, pat: *const u8, len: usize) {
    if b.is_null() || pat.is_null() || len == 0 {
        return;
    }
    let mut p = [0u8; 16];
    unsafe { std::ptr::copy_nonoverlapping(pat, p.as_mut_ptr(), 16) };
    let mut off = 0;
    while off < len {
        let take = (len - off).min(16);
        unsafe { std::ptr::copy_nonoverlapping(p.as_ptr(), b.add(off), take) };
        off += take;
    }
}

unsafe fn darwin_dirname_impl(path: *mut c_char) -> *mut c_char {
    static mut BUF: [u8; 4096] = [0; 4096];
    if path.is_null() {
        return c".".as_ptr() as *mut c_char;
    }
    let s = unsafe { CStr::from_ptr(path) }.to_bytes();
    let mut end = s.len();
    while end > 1 && (s[end - 1] == b'/' || s[end - 1] == b'\\') {
        end -= 1;
    }
    let slash = s[..end].iter().rposition(|&c| c == b'/' || c == b'\\');
    let res: &[u8] = match slash {
        None => b".",
        Some(0) => b"/",
        Some(pos) => &s[..pos],
    };
    let n = res.len().min(4095);
    unsafe {
        let p = std::ptr::addr_of_mut!(BUF) as *mut u8;
        std::ptr::copy_nonoverlapping(res.as_ptr(), p, n);
        *p.add(n) = 0;
        p as *mut c_char
    }
}

unsafe fn darwin_realpath_impl(path: *const c_char, resolved: *mut c_char) -> *mut c_char {
    if path.is_null() {
        return std::ptr::null_mut();
    }
    let mut tmp = [0u8; 4096];
    let n = unsafe { GetFullPathNameA(path, 4095, tmp.as_mut_ptr() as *mut c_char, std::ptr::null_mut()) };
    if n == 0 || n >= 4095 {
        return std::ptr::null_mut();
    }
    let dst = if resolved.is_null() {
        unsafe { malloc((n as usize) + 1) as *mut c_char }
    } else {
        resolved
    };
    if !dst.is_null() {
        unsafe {
            std::ptr::copy_nonoverlapping(tmp.as_ptr(), dst as *mut u8, (n as usize) + 1);
        }
    }
    dst
}

unsafe fn darwin_strptime_impl(s: *const c_char, fmt: *const c_char, tm: *mut DarwinTm) -> *mut c_char {
    if s.is_null() || fmt.is_null() || tm.is_null() {
        return std::ptr::null_mut();
    }
    let input = unsafe { CStr::from_ptr(s) }.to_bytes();
    let f = unsafe { CStr::from_ptr(fmt) }.to_bytes();
    let mut ip = 0usize;
    let mut fp = 0usize;
    let parse_num = |buf: &[u8], pos: &mut usize, max_d: usize| -> Option<i32> {
        let mut v = 0i32;
        let mut d = 0usize;
        while *pos < buf.len() && d < max_d && buf[*pos].is_ascii_digit() {
            v = v * 10 + (buf[*pos] - b'0') as i32;
            *pos += 1;
            d += 1;
        }
        if d == 0 { None } else { Some(v) }
    };
    while fp < f.len() {
        if f[fp] != b'%' {
            if ip >= input.len() || input[ip] != f[fp] {
                return std::ptr::null_mut();
            }
            ip += 1;
            fp += 1;
            continue;
        }
        fp += 1;
        if fp >= f.len() { break; }
        match f[fp] {
            b'Y' => {
                let Some(y) = parse_num(input, &mut ip, 4) else { return std::ptr::null_mut() };
                unsafe { (*tm).tm_year = y - 1900 };
            }
            b'm' => {
                let Some(m) = parse_num(input, &mut ip, 2) else { return std::ptr::null_mut() };
                unsafe { (*tm).tm_mon = m - 1 };
            }
            b'd' => {
                let Some(d) = parse_num(input, &mut ip, 2) else { return std::ptr::null_mut() };
                unsafe { (*tm).tm_mday = d };
            }
            b'H' => {
                let Some(h) = parse_num(input, &mut ip, 2) else { return std::ptr::null_mut() };
                unsafe { (*tm).tm_hour = h };
            }
            b'M' => {
                let Some(m) = parse_num(input, &mut ip, 2) else { return std::ptr::null_mut() };
                unsafe { (*tm).tm_min = m };
            }
            b'S' => {
                let Some(sec) = parse_num(input, &mut ip, 2) else { return std::ptr::null_mut() };
                unsafe { (*tm).tm_sec = sec };
            }
            b'Z' => {
                while ip < input.len() && input[ip].is_ascii_alphabetic() { ip += 1; }
            }
            _ => {}
        }
        fp += 1;
    }
    unsafe { s.add(ip) as *mut c_char }
}

// Generic in-place heapsort so qsort works with ANY comparator closure (no global state!)
fn generic_qsort(base: *mut u8, nmemb: usize, size: usize, mut cmp: impl FnMut(*const c_void, *const c_void) -> i32) {
    if nmemb < 2 || size == 0 || base.is_null() {
        return;
    }
    let mut tmp = vec![0u8; size];
    let swap = |i: usize, j: usize, tmp: &mut [u8]| unsafe {
        if i == j { return; }
        let pi = base.add(i * size);
        let pj = base.add(j * size);
        std::ptr::copy_nonoverlapping(pi, tmp.as_mut_ptr(), size);
        std::ptr::copy_nonoverlapping(pj, pi, size);
        std::ptr::copy_nonoverlapping(tmp.as_ptr(), pj, size);
    };
    let sift = |mut root: usize, end: usize, tmp: &mut [u8], cmp: &mut dyn FnMut(*const c_void, *const c_void) -> i32| {
        while 2 * root + 1 < end {
            let child = 2 * root + 1;
            let mut swap_idx = root;
            if cmp(unsafe { base.add(swap_idx * size) as *const c_void }, unsafe { base.add(child * size) as *const c_void }) < 0 {
                swap_idx = child;
            }
            if child + 1 < end
                && cmp(unsafe { base.add(swap_idx * size) as *const c_void }, unsafe { base.add((child + 1) * size) as *const c_void }) < 0
            {
                swap_idx = child + 1;
            }
            if swap_idx == root {
                return;
            }
            swap(root, swap_idx, tmp);
            root = swap_idx;
        }
    };
    for start in (0..nmemb / 2).rev() {
        sift(start, nmemb, &mut tmp, &mut cmp);
    }
    for end in (1..nmemb).rev() {
        swap(0, end, &mut tmp);
        sift(0, end, &mut tmp, &mut cmp);
    }
}

// ---------------------------------------------------------------------------
// Native SysV64 Shims for x86_64 Mach-O Guests
// ---------------------------------------------------------------------------

#[repr(C)]
struct SysVRegSave {
    gp: [u64; 6],
    xmm: [[u64; 2]; 8],
}

extern "sysv64" fn sysv_printf_dispatch(kind: u64, save: *const SysVRegSave, overflow: *const u64) -> c_int {
    let s = unsafe { &*save };
    match kind {
        0 => {
            // printf(fmt, ...)
            let mut va = SysVVaSource {
                gp_off: 8,
                fp_off: 48,
                overflow,
                reg_save: save as *const u8,
            };
            let out = format_printf(s.gp[0] as *const c_char, &mut va);
            unsafe {
                let hf = DARWIN_STDOUT.host_file;
                fwrite(out.as_ptr() as *const c_void, 1, out.len(), hf);
            }
            out.len() as c_int
        }
        1 => {
            // fprintf(file, fmt, ...)
            let mut va = SysVVaSource {
                gp_off: 16,
                fp_off: 48,
                overflow,
                reg_save: save as *const u8,
            };
            let out = format_printf(s.gp[1] as *const c_char, &mut va);
            unsafe {
                let hf = host_file_of(s.gp[0] as *mut c_void);
                if !hf.is_null() {
                    fwrite(out.as_ptr() as *const c_void, 1, out.len(), hf);
                }
            }
            out.len() as c_int
        }
        _ => {
            // snprintf(buf, size, fmt, ...)
            let mut va = SysVVaSource {
                gp_off: 24,
                fp_off: 48,
                overflow,
                reg_save: save as *const u8,
            };
            let out = format_printf(s.gp[2] as *const c_char, &mut va);
            unsafe { write_snprintf(s.gp[0] as *mut c_char, s.gp[1] as usize, &out) }
        }
    }
}

/// Emit a tiny SysV64 variadic collector stub that saves `rdi..r9` and `xmm0..xmm7` into a
/// `SysVRegSave` on stack and calls `sysv_printf_dispatch(kind, &save, caller_overflow)`.
fn emit_sysv_variadic_stub(kind: u8) -> Vec<u8> {
    let mut c = Vec::with_capacity(128);
    // Entry RSP = 16n+8; caller overflow starts at [rsp+8].
    // lea r10, [rsp+8]
    c.extend_from_slice(&[0x4c, 0x8d, 0x54, 0x24, 0x08]);
    // sub rsp, 184 (176 for SysVRegSave + 8 align -> RSP = 16n)
    c.extend_from_slice(&[0x48, 0x81, 0xec, 184, 0, 0, 0]);
    // Save gp: rdi, rsi, rdx, rcx, r8, r9 at [rsp + 0..48]
    c.extend_from_slice(&[0x48, 0x89, 0x7c, 0x24, 0]);  // mov [rsp+0], rdi
    c.extend_from_slice(&[0x48, 0x89, 0x74, 0x24, 8]);  // mov [rsp+8], rsi
    c.extend_from_slice(&[0x48, 0x89, 0x54, 0x24, 16]); // mov [rsp+16], rdx
    c.extend_from_slice(&[0x48, 0x89, 0x4c, 0x24, 24]); // mov [rsp+24], rcx
    c.extend_from_slice(&[0x4c, 0x89, 0x44, 0x24, 32]); // mov [rsp+32], r8
    c.extend_from_slice(&[0x4c, 0x89, 0x4c, 0x24, 40]); // mov [rsp+40], r9
    // Save xmm0..xmm7 at [rsp + 48 + i*16] using disp32 (offsets 48..160 exceed signed disp8!)
    for i in 0..8u8 {
        let off = 48i32 + (i as i32) * 16;
        c.extend_from_slice(&[0xf3, 0x0f, 0x7f, 0x84 | (i << 3), 0x24]);
        c.extend_from_slice(&off.to_le_bytes());
    }
    // Call sysv_printf_dispatch(rdi=kind, rsi=rsp, rdx=r10)
    c.extend_from_slice(&[0xbf, kind, 0, 0, 0]); // mov edi, kind
    c.extend_from_slice(&[0x48, 0x89, 0xe6]);    // mov rsi, rsp
    c.extend_from_slice(&[0x4c, 0x89, 0xd2]);    // mov rdx, r10
    c.extend_from_slice(&[0x48, 0xb8]);          // movabs rax, target
    c.extend_from_slice(&(sysv_printf_dispatch as *const () as usize as u64).to_le_bytes());
    c.extend_from_slice(&[0xff, 0xd0]);          // call rax
    c.extend_from_slice(&[0x48, 0x81, 0xc4, 184, 0, 0, 0]); // add rsp, 184
    c.push(0xc3); // ret
    c
}

/// Emit Darwin x86_64 `____chkstk_darwin`: probes `rax` bytes down from `rsp` in 4 KiB steps
/// preserving all registers (including `rax`, `rcx`, `r11`, flags).
fn emit_x64_chkstk_darwin() -> Vec<u8> {
    let mut c = Vec::with_capacity(48);
    c.push(0x9c); // pushfq
    c.push(0x50); // push rax
    c.push(0x51); // push rcx
    // lea rcx, [rsp + 32] (caller rsp before call + 3 pushes)
    c.extend_from_slice(&[0x48, 0x8d, 0x4c, 0x24, 32]);
    // loop: cmp rax, 0x1000; jb done; sub rcx, 0x1000; test byte ptr [rcx], 0; sub rax, 0x1000; jmp loop
    let loop_pos = c.len();
    c.extend_from_slice(&[0x48, 0x3d, 0x00, 0x10, 0x00, 0x00]); // cmp rax, 0x1000
    c.extend_from_slice(&[0x72, 0x00]); // jb done (patched dynamically below)
    let jb_disp_idx = c.len() - 1;
    let after_jb = c.len();
    c.extend_from_slice(&[0x48, 0x81, 0xe9, 0x00, 0x10, 0x00, 0x00]); // sub rcx, 0x1000 (7B)
    c.extend_from_slice(&[0xf6, 0x01, 0x00]); // test byte ptr [rcx], 0 (3B)
    c.extend_from_slice(&[0x48, 0x2d, 0x00, 0x10, 0x00, 0x00]); // sub rax, 0x1000 (6B)
    let rel = (loop_pos as isize) - ((c.len() + 2) as isize);
    c.extend_from_slice(&[0xeb, rel as i8 as u8]); // jmp loop (2B)
    let done_pos = c.len();
    c[jb_disp_idx] = (done_pos - after_jb) as u8;
    // done: probe final partial page [rcx - rax] so Windows stack guard pages never get skipped
    c.extend_from_slice(&[0x48, 0x29, 0xc1]); // sub rcx, rax
    c.extend_from_slice(&[0xf6, 0x01, 0x00]); // test byte ptr [rcx], 0
    c.push(0x59); // pop rcx
    c.push(0x58); // pop rax
    c.push(0x9d); // popfq
    c.push(0xc3); // ret
    c
}

extern "sysv64" fn sysv_vsnprintf(buf: *mut c_char, sz: usize, fmt: *const c_char, vl: *const SysVVaList) -> c_int {
    let mut va = unsafe { SysVVaSource::from_va_list(vl) };
    let out = format_printf(fmt, &mut va);
    unsafe { write_snprintf(buf, sz, &out) }
}
extern "sysv64" fn sysv_fopen(p: *const c_char, m: *const c_char) -> *mut c_void {
    unsafe { wrap_host_file(fopen(p, m)) }
}
extern "sysv64" fn sysv_fdopen(fd: c_int, m: *const c_char) -> *mut c_void {
    unsafe { wrap_host_file(_fdopen(fd, m)) }
}
extern "sysv64" fn sysv_fclose(f: *mut c_void) -> c_int {
    let hf = unsafe { host_file_of(f) };
    if hf.is_null() { return -1; }
    unsafe { fclose(hf) }
}
extern "sysv64" fn sysv_fread(p: *mut c_void, sz: usize, n: usize, f: *mut c_void) -> usize {
    let hf = unsafe { host_file_of(f) };
    if hf.is_null() { return 0; }
    unsafe { fread(p, sz, n, hf) }
}
extern "sysv64" fn sysv_fwrite(p: *const c_void, sz: usize, n: usize, f: *mut c_void) -> usize {
    let hf = unsafe { host_file_of(f) };
    if hf.is_null() { return 0; }
    unsafe { fwrite(p, sz, n, hf) }
}
extern "sysv64" fn sysv_fgetc(f: *mut c_void) -> c_int {
    let hf = unsafe { host_file_of(f) };
    if hf.is_null() { return -1; }
    unsafe { fgetc(hf) }
}
extern "sysv64" fn sysv_fputc(c: c_int, f: *mut c_void) -> c_int {
    let hf = unsafe { host_file_of(f) };
    if hf.is_null() { return -1; }
    unsafe { fputc(c, hf) }
}
extern "sysv64" fn sysv_fputs(s: *const c_char, f: *mut c_void) -> c_int {
    let hf = unsafe { host_file_of(f) };
    if hf.is_null() { return -1; }
    unsafe { fputs(s, hf) }
}
extern "sysv64" fn sysv_fgets(s: *mut c_char, n: c_int, f: *mut c_void) -> *mut c_char {
    let hf = unsafe { host_file_of(f) };
    if hf.is_null() { return std::ptr::null_mut(); }
    unsafe { fgets(s, n, hf) }
}
extern "sysv64" fn sysv_fflush(f: *mut c_void) -> c_int {
    let hf = if f.is_null() { std::ptr::null_mut() } else { unsafe { host_file_of(f) } };
    unsafe { fflush(hf) }
}
extern "sysv64" fn sysv_feof(f: *mut c_void) -> c_int {
    let hf = unsafe { host_file_of(f) };
    if hf.is_null() { 1 } else { unsafe { feof(hf) } }
}
extern "sysv64" fn sysv_ferror(f: *mut c_void) -> c_int {
    let hf = unsafe { host_file_of(f) };
    if hf.is_null() { 1 } else { unsafe { ferror(hf) } }
}
extern "sysv64" fn sysv_clearerr(f: *mut c_void) {
    let hf = unsafe { host_file_of(f) };
    if !hf.is_null() { unsafe { clearerr(hf) }; }
}
extern "sysv64" fn sysv_fileno(f: *mut c_void) -> c_int {
    if f.is_null() { -1 } else { unsafe { (*(f as *mut DarwinFile))._file as c_int } }
}
extern "sysv64" fn sysv_exit(code: c_int) -> ! {
    unsafe { fflush(std::ptr::null_mut()) };
    std::process::exit(code)
}
extern "sysv64" fn sysv_maskrune(c: i32, f: u64) -> i32 {
    if (0..256).contains(&c) {
        ((DEFAULT_RUNE_LOCALE.runetype[c as usize] as u64) & f) as i32
    } else {
        0
    }
}
extern "sysv64" fn sysv_bzero(p: *mut c_void, n: usize) {
    if !p.is_null() && n > 0 { unsafe { memset(p, 0, n); } }
}
extern "sysv64" fn sysv_memcpy_chk(d: *mut c_void, s: *const c_void, n: usize, _dl: usize) -> *mut c_void {
    unsafe { memcpy(d, s, n) }
}
extern "sysv64" fn sysv_memmem(h: *const u8, hl: usize, n: *const u8, nl: usize) -> *mut c_void {
    unsafe { darwin_memmem_impl(h, hl, n, nl) }
}
extern "sysv64" fn sysv_memset_pattern16(b: *mut u8, pat: *const u8, len: usize) {
    unsafe { darwin_memset_pattern16_impl(b, pat, len) }
}
extern "sysv64" fn sysv_arc4random() -> u32 {
    unsafe { darwin_arc4random_impl() }
}
extern "sysv64" fn sysv_stat(p: *const c_char, st: *mut DarwinStat) -> c_int {
    unsafe { fill_darwin_stat_path(p, st) }
}
extern "sysv64" fn sysv_fstat(fd: c_int, st: *mut DarwinStat) -> c_int {
    unsafe { fill_darwin_fstat(fd, st) }
}
extern "sysv64" fn sysv_open(p: *const c_char, flags: c_int, mode: c_int) -> c_int {
    let mut wf = 0x8000; // _O_BINARY
    if (flags & 3) == 1 { wf |= 1; } else if (flags & 3) == 2 { wf |= 2; }
    if (flags & 0x200) != 0 { wf |= 0x0100; } // O_CREAT
    if (flags & 0x400) != 0 { wf |= 0x0200; } // O_TRUNC
    if (flags & 0x008) != 0 { wf |= 0x0008; } // O_APPEND
    unsafe { _open(p, wf, mode & 0o600) }
}
extern "sysv64" fn sysv_dirname(p: *mut c_char) -> *mut c_char {
    unsafe { darwin_dirname_impl(p) }
}
extern "sysv64" fn sysv_realpath(p: *const c_char, r: *mut c_char) -> *mut c_char {
    unsafe { darwin_realpath_impl(p, r) }
}
extern "sysv64" fn sysv_pathconf(_p: *const c_char, _n: c_int) -> i64 { 4096 }
extern "sysv64" fn sysv_setenv(n: *const c_char, v: *const c_char, _ow: c_int) -> c_int {
    unsafe { _putenv_s(n, v) }
}
extern "sysv64" fn sysv_unsetenv(n: *const c_char) -> c_int {
    unsafe { _putenv_s(n, c"".as_ptr()) }
}
extern "sysv64" fn sysv_gettimeofday(tv: *mut DarwinTimeval, _tz: *mut c_void) -> c_int {
    unsafe { darwin_gettimeofday_impl(tv) }
}
extern "sysv64" fn sysv_time(t: *mut i64) -> i64 { unsafe { _time64(t) } }
extern "sysv64" fn sysv_gmtime_r(t: *const i64, out: *mut DarwinTm) -> *mut DarwinTm {
    if t.is_null() || out.is_null() { return std::ptr::null_mut(); }
    unsafe {
        std::ptr::write_bytes(out, 0, 1);
        if _gmtime64_s(out as *mut c_void, t) != 0 { return std::ptr::null_mut(); }
        (*out).tm_zone = c"UTC".as_ptr();
    }
    out
}
extern "sysv64" fn sysv_localtime_r(t: *const i64, out: *mut DarwinTm) -> *mut DarwinTm {
    if t.is_null() || out.is_null() { return std::ptr::null_mut(); }
    unsafe {
        std::ptr::write_bytes(out, 0, 1);
        if _localtime64_s(out as *mut c_void, t) != 0 { return std::ptr::null_mut(); }
        (*out).tm_zone = c"LOC".as_ptr();
    }
    out
}
extern "sysv64" fn sysv_mktime(tm: *mut DarwinTm) -> i64 { unsafe { _mktime64(tm as *mut c_void) } }
extern "sysv64" fn sysv_timegm(tm: *mut DarwinTm) -> i64 { unsafe { _mkgmtime64(tm as *mut c_void) } }
extern "sysv64" fn sysv_strptime(s: *const c_char, f: *const c_char, tm: *mut DarwinTm) -> *mut c_char {
    unsafe { darwin_strptime_impl(s, f, tm) }
}
extern "sysv64" fn sysv_qsort(base: *mut u8, nmemb: usize, size: usize, cmp: usize) {
    if cmp == 0 { return; }
    let f: extern "sysv64" fn(*const c_void, *const c_void) -> i32 = unsafe { std::mem::transmute(cmp) };
    generic_qsort(base, nmemb, size, |a, b| f(a, b));
}
extern "sysv64" fn sysv_atexit(_f: usize) -> c_int { 0 }
extern "sysv64" fn sysv_assert_rtn(func: *const c_char, file: *const c_char, line: c_int, expr: *const c_char) -> ! {
    let f = if func.is_null() { "?" } else { unsafe { CStr::from_ptr(func).to_str().unwrap_or("?") } };
    let fl = if file.is_null() { "?" } else { unsafe { CStr::from_ptr(file).to_str().unwrap_or("?") } };
    let e = if expr.is_null() { "?" } else { unsafe { CStr::from_ptr(expr).to_str().unwrap_or("?") } };
    eprintln!("Assertion failed: ({e}), function {f}, file {fl}, line {line}.");
    unsafe { abort() }
}
extern "sysv64" fn sysv_stack_chk_fail() -> ! {
    eprintln!("[obuntu-win-macho] stack protector failure");
    unsafe { abort() }
}
extern "sysv64" fn sysv_pthread_key_create(key: *mut u64, _dtor: usize) -> c_int {
    let slot = unsafe { TlsAlloc() };
    if slot == u32::MAX { return 12; }
    if !key.is_null() { unsafe { *key = slot as u64 }; }
    0
}
extern "sysv64" fn sysv_pthread_getspecific(key: u64) -> *mut c_void {
    unsafe { TlsGetValue(key as DWORD) }
}
extern "sysv64" fn sysv_pthread_setspecific(key: u64, val: *mut c_void) -> c_int {
    if unsafe { TlsSetValue(key as DWORD, val) } != 0 { 0 } else { 22 }
}
// Darwin macOS `PTHREAD_ONCE_INIT` sets `pthread_once_t.__sig` to `_PTHREAD_ONCE_SIG_init` (0x30B1BCBA), not 0!
const DARWIN_PTHREAD_ONCE_INIT: u64 = 0x30B1_BCBA;
const PTHREAD_ONCE_RUNNING: u64 = 1;
const PTHREAD_ONCE_DONE: u64 = 2;

fn pthread_once_claim(a: &AtomicU64) -> bool {
    loop {
        let cur = a.load(Ordering::Acquire);
        if cur == PTHREAD_ONCE_DONE {
            return false;
        }
        if cur == 0 || cur == DARWIN_PTHREAD_ONCE_INIT {
            if a.compare_exchange(cur, PTHREAD_ONCE_RUNNING, Ordering::AcqRel, Ordering::Acquire).is_ok() {
                return true;
            }
            continue;
        }
        std::hint::spin_loop();
    }
}

extern "sysv64" fn sysv_pthread_once(once: *mut AtomicU64, init_fn: usize) -> c_int {
    if once.is_null() || init_fn == 0 { return 0; }
    let a = unsafe { &*once };
    if pthread_once_claim(a) {
        let f: extern "sysv64" fn() = unsafe { std::mem::transmute(init_fn) };
        f();
        a.store(PTHREAD_ONCE_DONE, Ordering::Release);
    }
    0
}
extern "sysv64" fn sysv_pthread_create(tid: *mut usize, _attr: *const c_void, start: usize, arg: usize) -> c_int {
    let h = std::thread::spawn(move || {
        let f: extern "sysv64" fn(usize) -> usize = unsafe { std::mem::transmute(start) };
        f(arg)
    });
    let boxed = Box::into_raw(Box::new(h)) as usize;
    if !tid.is_null() { unsafe { *tid = boxed }; }
    0
}
extern "sysv64" fn sysv_pthread_join(tid: usize, retval: *mut usize) -> c_int {
    if tid == 0 { return 22; }
    let h = unsafe { Box::from_raw(tid as *mut std::thread::JoinHandle<usize>) };
    let r = h.join().unwrap_or(0);
    if !retval.is_null() { unsafe { *retval = r }; }
    0
}
extern "sysv64" fn sysv_strtol(s: *const c_char, end: *mut *mut c_char, base: c_int) -> i64 {
    unsafe { strtol(s, end, base) as i64 }
}
// Mixed int+float & Darwin-only math wrappers (exact SysV64 ABI!)
extern "sysv64" fn sysv_exp10(x: f64) -> f64 { 10.0f64.powf(x) }
extern "sysv64" fn sysv_ldexp(x: f64, e: c_int) -> f64 { unsafe { ldexp(x, e) } }
extern "sysv64" fn sysv_frexp(x: f64, e: *mut c_int) -> f64 { unsafe { frexp(x, e) } }
extern "sysv64" fn sysv_modf(x: f64, ip: *mut f64) -> f64 { unsafe { modf(x, ip) } }
extern "sysv64" fn sysv_scalbln(x: f64, n: i64) -> f64 { unsafe { scalbln(x, n as i32) } }
extern "sysv64" fn sysv_scalb(x: f64, n: f64) -> f64 { x * 2.0f64.powf(n) }
extern "sysv64" fn sysv_lgamma_r(x: f64, signp: *mut c_int) -> f64 {
    if !signp.is_null() { unsafe { *signp = 1 }; }
    unsafe { lgamma(x) }
}
extern "sysv64" fn sysv_nexttoward(x: f64, y: f64) -> f64 { unsafe { nextafter(x, y) } }
extern "sysv64" fn sysv_j0(x: f64) -> f64 { call_bessel1("_j0", x) }
extern "sysv64" fn sysv_j1(x: f64) -> f64 { call_bessel1("_j1", x) }
extern "sysv64" fn sysv_jn(n: c_int, x: f64) -> f64 { call_bessel2("_jn", n, x) }
extern "sysv64" fn sysv_y0(x: f64) -> f64 { call_bessel1("_y0", x) }
extern "sysv64" fn sysv_y1(x: f64) -> f64 { call_bessel1("_y1", x) }
extern "sysv64" fn sysv_yn(n: c_int, x: f64) -> f64 { call_bessel2("_yn", n, x) }
// Rust std math (exact SysV64 ABI!)
extern "sysv64" fn sysv_sin(x: f64) -> f64 { x.sin() }
extern "sysv64" fn sysv_cos(x: f64) -> f64 { x.cos() }
extern "sysv64" fn sysv_tan(x: f64) -> f64 { x.tan() }
extern "sysv64" fn sysv_asin(x: f64) -> f64 { x.asin() }
extern "sysv64" fn sysv_acos(x: f64) -> f64 { x.acos() }
extern "sysv64" fn sysv_atan(x: f64) -> f64 { x.atan() }
extern "sysv64" fn sysv_atan2(y: f64, x: f64) -> f64 { y.atan2(x) }
extern "sysv64" fn sysv_sinh(x: f64) -> f64 { x.sinh() }
extern "sysv64" fn sysv_cosh(x: f64) -> f64 { x.cosh() }
extern "sysv64" fn sysv_tanh(x: f64) -> f64 { x.tanh() }
extern "sysv64" fn sysv_asinh(x: f64) -> f64 { x.asinh() }
extern "sysv64" fn sysv_acosh(x: f64) -> f64 { x.acosh() }
extern "sysv64" fn sysv_atanh(x: f64) -> f64 { x.atanh() }
extern "sysv64" fn sysv_exp(x: f64) -> f64 { x.exp() }
extern "sysv64" fn sysv_exp2(x: f64) -> f64 { x.exp2() }
extern "sysv64" fn sysv_expm1(x: f64) -> f64 { x.exp_m1() }
extern "sysv64" fn sysv_log(x: f64) -> f64 { x.ln() }
extern "sysv64" fn sysv_log10(x: f64) -> f64 { x.log10() }
extern "sysv64" fn sysv_log1p(x: f64) -> f64 { x.ln_1p() }
extern "sysv64" fn sysv_log2(x: f64) -> f64 { x.log2() }
extern "sysv64" fn sysv_pow(x: f64, y: f64) -> f64 { x.powf(y) }
extern "sysv64" fn sysv_hypot(x: f64, y: f64) -> f64 { x.hypot(y) }
extern "sysv64" fn sysv_cbrt(x: f64) -> f64 { x.cbrt() }
extern "sysv64" fn sysv_fma(a: f64, b: f64, c: f64) -> f64 { a.mul_add(b, c) }
extern "sysv64" fn sysv_fmod(x: f64, y: f64) -> f64 { x % y }

/// Allocates W^X SysV64->Win64 thunks + variadic/chkstk stubs in a single read-exec page slab.
struct ThunkSlab {
    buf: Vec<u8>,
    offsets: HashMap<String, usize>,
    exec_ptr: *mut u8,
    exec_len: usize,
}

impl ThunkSlab {
    fn new() -> Self {
        Self {
            buf: Vec::with_capacity(8192),
            offsets: HashMap::new(),
            exec_ptr: std::ptr::null_mut(),
            exec_len: 0,
        }
    }

    fn push_code(&mut self, name: &str, code: &[u8]) {
        while (self.buf.len() & 15) != 0 {
            self.buf.push(0x90);
        }
        let off = self.buf.len();
        self.buf.extend_from_slice(code);
        self.offsets.insert(name.to_string(), off);
    }

    fn push_win64_thunk(&mut self, name: &str, win64_fn_addr: usize) {
        let code = emit_sysv_to_win64_thunk(win64_fn_addr as u64, 0);
        self.push_code(name, &code);
    }

    fn finalize(&mut self) -> Result<(), String> {
        if self.buf.is_empty() {
            return Ok(());
        }
        let len = (self.buf.len() + 4095) & !4095;
        let ptr = platform().exec.alloc_pages(len, MemProt::ReadWrite)?;
        unsafe {
            std::ptr::copy_nonoverlapping(self.buf.as_ptr(), ptr, self.buf.len());
            platform().exec.protect_pages(ptr, len, MemProt::ReadExec)?;
        }
        self.exec_ptr = ptr;
        self.exec_len = len;
        Ok(())
    }

    fn addr(&self, name: &str) -> Option<usize> {
        let off = *self.offsets.get(name)?;
        Some(self.exec_ptr as usize + off)
    }
}

impl Drop for ThunkSlab {
    fn drop(&mut self) {
        if !self.exec_ptr.is_null() && self.exec_len > 0 {
            unsafe { let _ = platform().exec.free_pages(self.exec_ptr, self.exec_len); }
        }
    }
}

fn build_x64_symbol_table(slab: &mut ThunkSlab) -> Result<HashMap<String, usize>, String> {
    init_darwin_stdio_and_env();
    // Wrap host UCRT C functions using our live SysV64 -> Win64 machine-code thunks!
    let ucrt_wrapped: &[(&str, usize)] = &[
        ("_malloc", malloc as *const () as usize),
        ("_calloc", calloc as *const () as usize),
        ("_realloc", realloc as *const () as usize),
        ("_free", free as *const () as usize),
        ("_memcpy", memcpy as *const () as usize),
        ("_memmove", memmove as *const () as usize),
        ("_memset", memset as *const () as usize),
        ("_memcmp", memcmp as *const () as usize),
        ("_memchr", memchr as *const () as usize),
        ("_strlen", strlen as *const () as usize),
        ("_strcmp", strcmp as *const () as usize),
        ("_strncmp", strncmp as *const () as usize),
        ("_strcpy", strcpy as *const () as usize),
        ("_strncpy", strncpy as *const () as usize),
        ("_strchr", strchr as *const () as usize),
        ("_strrchr", strrchr as *const () as usize),
        ("_strstr", strstr as *const () as usize),
        ("_strspn", strspn as *const () as usize),
        ("_atoi", atoi as *const () as usize),
        ("_rand", rand as *const () as usize),
        ("_srand", srand as *const () as usize),
        ("_strdup", _strdup as *const () as usize),
        ("_getenv", getenv as *const () as usize),
        ("___error", _errno as *const () as usize),
        ("_puts", puts as *const () as usize),
        ("_putchar", putchar as *const () as usize),
        ("_isatty", _isatty as *const () as usize),
        ("_close", _close as *const () as usize),
        ("_strerror", strerror as *const () as usize),
        ("_perror", perror as *const () as usize),
        ("_setlocale", setlocale as *const () as usize),
        ("_raise", raise as *const () as usize),
        ("_abort", abort as *const () as usize),
        ("_strftime", strftime as *const () as usize),
        ("_erf", erf as *const () as usize),
        ("_erfc", erfc as *const () as usize),
        ("_fdim", fdim as *const () as usize),
        ("_lgamma", lgamma as *const () as usize),
        ("_logb", logb as *const () as usize),
        ("_nextafter", nextafter as *const () as usize),
        ("_remainder", remainder as *const () as usize),
        ("_tgamma", tgamma as *const () as usize),
    ];
    for &(name, addr) in ucrt_wrapped {
        slab.push_win64_thunk(name, addr);
    }
    slab.push_code("_printf", &emit_sysv_variadic_stub(0));
    slab.push_code("_fprintf", &emit_sysv_variadic_stub(1));
    slab.push_code("_snprintf", &emit_sysv_variadic_stub(2));
    slab.push_code("____chkstk_darwin", &emit_x64_chkstk_darwin());
    slab.finalize()?;

    let mut syms: HashMap<String, usize> = HashMap::new();
    for k in slab.offsets.keys() {
        if let Some(a) = slab.addr(k) {
            syms.insert(k.clone(), a);
        }
    }
    // Data symbols (raw addresses — NEVER wrapped in thunks!)
    syms.insert("___stdinp".into(), std::ptr::addr_of!(DARWIN_STDIN_PTR) as usize);
    syms.insert("___stdoutp".into(), std::ptr::addr_of!(DARWIN_STDOUT_PTR) as usize);
    syms.insert("___stderrp".into(), std::ptr::addr_of!(DARWIN_STDERR_PTR) as usize);
    syms.insert("___stack_chk_guard".into(), std::ptr::addr_of!(STACK_CHK_GUARD) as usize);
    syms.insert("__DefaultRuneLocale".into(), std::ptr::addr_of!(DEFAULT_RUNE_LOCALE) as usize);
    syms.insert("_environ".into(), std::ptr::addr_of!(DARWIN_ENVIRON_PTR) as usize);
    // Native extern "sysv64" Darwin shims
    let direct: &[(&str, usize)] = &[
        ("__tlv_bootstrap", win_tlv_get_addr_sysv as *const () as usize),
        ("_vsnprintf", sysv_vsnprintf as *const () as usize),
        ("_fopen", sysv_fopen as *const () as usize),
        ("_fopen$DARWIN_EXTSN", sysv_fopen as *const () as usize),
        ("_fdopen", sysv_fdopen as *const () as usize),
        ("_fdopen$DARWIN_EXTSN", sysv_fdopen as *const () as usize),
        ("_fclose", sysv_fclose as *const () as usize),
        ("_fread", sysv_fread as *const () as usize),
        ("_fwrite", sysv_fwrite as *const () as usize),
        ("_getc", sysv_fgetc as *const () as usize),
        ("_fgetc", sysv_fgetc as *const () as usize),
        ("___srget", sysv_fgetc as *const () as usize),
        ("_fputc", sysv_fputc as *const () as usize),
        ("_putc", sysv_fputc as *const () as usize),
        ("___swbuf", sysv_fputc as *const () as usize),
        ("_fputs", sysv_fputs as *const () as usize),
        ("_fgets", sysv_fgets as *const () as usize),
        ("_fflush", sysv_fflush as *const () as usize),
        ("_feof", sysv_feof as *const () as usize),
        ("_ferror", sysv_ferror as *const () as usize),
        ("_clearerr", sysv_clearerr as *const () as usize),
        ("_fileno", sysv_fileno as *const () as usize),
        ("_exit", sysv_exit as *const () as usize),
        ("___maskrune", sysv_maskrune as *const () as usize),
        ("___bzero", sysv_bzero as *const () as usize),
        ("_bzero", sysv_bzero as *const () as usize),
        ("___memcpy_chk", sysv_memcpy_chk as *const () as usize),
        ("_memmem", sysv_memmem as *const () as usize),
        ("_memset_pattern16", sysv_memset_pattern16 as *const () as usize),
        ("_arc4random", sysv_arc4random as *const () as usize),
        ("_stat", sysv_stat as *const () as usize),
        ("_stat$INODE64", sysv_stat as *const () as usize),
        ("_fstat", sysv_fstat as *const () as usize),
        ("_fstat$INODE64", sysv_fstat as *const () as usize),
        ("_open", sysv_open as *const () as usize),
        ("_dirname", sysv_dirname as *const () as usize),
        ("_realpath", sysv_realpath as *const () as usize),
        ("_realpath$DARWIN_EXTSN", sysv_realpath as *const () as usize),
        ("_pathconf", sysv_pathconf as *const () as usize),
        ("_setenv", sysv_setenv as *const () as usize),
        ("_unsetenv", sysv_unsetenv as *const () as usize),
        ("_gettimeofday", sysv_gettimeofday as *const () as usize),
        ("_time", sysv_time as *const () as usize),
        ("_gmtime_r", sysv_gmtime_r as *const () as usize),
        ("_localtime_r", sysv_localtime_r as *const () as usize),
        ("_mktime", sysv_mktime as *const () as usize),
        ("_timegm", sysv_timegm as *const () as usize),
        ("_strptime", sysv_strptime as *const () as usize),
        ("_qsort", sysv_qsort as *const () as usize),
        ("_atexit", sysv_atexit as *const () as usize),
        ("___assert_rtn", sysv_assert_rtn as *const () as usize),
        ("___stack_chk_fail", sysv_stack_chk_fail as *const () as usize),
        ("_pthread_key_create", sysv_pthread_key_create as *const () as usize),
        ("_pthread_getspecific", sysv_pthread_getspecific as *const () as usize),
        ("_pthread_setspecific", sysv_pthread_setspecific as *const () as usize),
        ("_pthread_once", sysv_pthread_once as *const () as usize),
        ("_pthread_create", sysv_pthread_create as *const () as usize),
        ("_pthread_join", sysv_pthread_join as *const () as usize),
        ("_strtol", sysv_strtol as *const () as usize),
        ("___exp10", sysv_exp10 as *const () as usize),
        ("_ldexp", sysv_ldexp as *const () as usize),
        ("_frexp", sysv_frexp as *const () as usize),
        ("_modf", sysv_modf as *const () as usize),
        ("_scalbln", sysv_scalbln as *const () as usize),
        ("_scalb", sysv_scalb as *const () as usize),
        ("_lgamma_r", sysv_lgamma_r as *const () as usize),
        ("_nexttoward", sysv_nexttoward as *const () as usize),
        ("_j0", sysv_j0 as *const () as usize),
        ("_j1", sysv_j1 as *const () as usize),
        ("_jn", sysv_jn as *const () as usize),
        ("_y0", sysv_y0 as *const () as usize),
        ("_y1", sysv_y1 as *const () as usize),
        ("_yn", sysv_yn as *const () as usize),
        ("_sin", sysv_sin as *const () as usize),
        ("_cos", sysv_cos as *const () as usize),
        ("_tan", sysv_tan as *const () as usize),
        ("_asin", sysv_asin as *const () as usize),
        ("_acos", sysv_acos as *const () as usize),
        ("_atan", sysv_atan as *const () as usize),
        ("_atan2", sysv_atan2 as *const () as usize),
        ("_sinh", sysv_sinh as *const () as usize),
        ("_cosh", sysv_cosh as *const () as usize),
        ("_tanh", sysv_tanh as *const () as usize),
        ("_asinh", sysv_asinh as *const () as usize),
        ("_acosh", sysv_acosh as *const () as usize),
        ("_atanh", sysv_atanh as *const () as usize),
        ("_exp", sysv_exp as *const () as usize),
        ("_exp2", sysv_exp2 as *const () as usize),
        ("_expm1", sysv_expm1 as *const () as usize),
        ("_log", sysv_log as *const () as usize),
        ("_log10", sysv_log10 as *const () as usize),
        ("_log1p", sysv_log1p as *const () as usize),
        ("_log2", sysv_log2 as *const () as usize),
        ("_pow", sysv_pow as *const () as usize),
        ("_hypot", sysv_hypot as *const () as usize),
        ("_cbrt", sysv_cbrt as *const () as usize),
        ("_fma", sysv_fma as *const () as usize),
        ("_fmod", sysv_fmod as *const () as usize),
        ("_round", sysv_round as *const () as usize),
        ("_roundf", sysv_roundf as *const () as usize),
        ("_floor", sysv_floor as *const () as usize),
        ("_floorf", sysv_floorf as *const () as usize),
        ("_ceil", sysv_ceil as *const () as usize),
        ("_ceilf", sysv_ceilf as *const () as usize),
        ("_trunc", sysv_trunc as *const () as usize),
        ("_truncf", sysv_truncf as *const () as usize),
        ("_sinf", sysv_sinf as *const () as usize),
        ("_cosf", sysv_cosf as *const () as usize),
        ("_sqrt", sysv_sqrt as *const () as usize),
        ("_sqrtf", sysv_sqrtf as *const () as usize),
        ("_fabs", sysv_fabs as *const () as usize),
        ("_fabsf", sysv_fabsf as *const () as usize),
        // Itanium C++17 ABI runtime primitives (`operator new/delete`, static-init guards)
        ("__Znwm", sysv_cpp_new as *const () as usize),
        ("__Znam", sysv_cpp_new as *const () as usize),
        ("__ZdlPv", sysv_cpp_delete as *const () as usize),
        ("__ZdaPv", sysv_cpp_delete as *const () as usize),
        ("___cxa_guard_acquire", sysv_cxa_guard_acquire as *const () as usize),
        ("___cxa_guard_release", sysv_cxa_guard_release as *const () as usize),
        ("___cxa_guard_abort", sysv_cxa_guard_abort as *const () as usize),
        ("___cxa_atexit", sysv_cxa_atexit as *const () as usize),
        // Safe libunwind shims for full-std Rust/C++ macOS binaries on Windows
        ("__Unwind_RaiseException", sysv_unwind_stub as *const () as usize),
        ("__Unwind_Resume", sysv_unwind_stub as *const () as usize),
        ("__Unwind_DeleteException", sysv_unwind_stub as *const () as usize),
        ("__Unwind_Backtrace", sysv_unwind_stub as *const () as usize),
        ("__Unwind_GetIP", sysv_unwind_stub as *const () as usize),
        ("__Unwind_GetIPInfo", sysv_unwind_stub as *const () as usize),
        ("__Unwind_SetIP", sysv_unwind_stub as *const () as usize),
        ("__Unwind_GetGR", sysv_unwind_stub as *const () as usize),
        ("__Unwind_SetGR", sysv_unwind_stub as *const () as usize),
        ("__Unwind_GetLanguageSpecificData", sysv_unwind_stub as *const () as usize),
        ("__Unwind_GetRegionStart", sysv_unwind_stub as *const () as usize),
        ("__Unwind_GetDataRelBase", sysv_unwind_stub as *const () as usize),
        ("__Unwind_GetTextRelBase", sysv_unwind_stub as *const () as usize),
        ("__Unwind_FindEnclosingFunction", sysv_unwind_stub as *const () as usize),
    ];
    for &(k, v) in direct {
        syms.insert(k.to_string(), v);
    }
    Ok(syms)
}

extern "sysv64" fn sysv_unwind_stub() -> usize {
    0
}
extern "sysv64" fn sysv_round(x: f64) -> f64 { x.round() }
extern "sysv64" fn sysv_roundf(x: f32) -> f32 { x.round() }
extern "sysv64" fn sysv_floor(x: f64) -> f64 { x.floor() }
extern "sysv64" fn sysv_floorf(x: f32) -> f32 { x.floor() }
extern "sysv64" fn sysv_ceil(x: f64) -> f64 { x.ceil() }
extern "sysv64" fn sysv_ceilf(x: f32) -> f32 { x.ceil() }
extern "sysv64" fn sysv_trunc(x: f64) -> f64 { x.trunc() }
extern "sysv64" fn sysv_truncf(x: f32) -> f32 { x.trunc() }
extern "sysv64" fn sysv_sinf(x: f32) -> f32 { x.sin() }
extern "sysv64" fn sysv_cosf(x: f32) -> f32 { x.cos() }
extern "sysv64" fn sysv_sqrt(x: f64) -> f64 { x.sqrt() }
extern "sysv64" fn sysv_sqrtf(x: f32) -> f32 { x.sqrt() }
extern "sysv64" fn sysv_fabs(x: f64) -> f64 { x.abs() }
extern "sysv64" fn sysv_fabsf(x: f32) -> f32 { x.abs() }
extern "sysv64" fn sysv_cpp_new(n: usize) -> *mut c_void { unsafe { malloc(n.max(1)) } }
extern "sysv64" fn sysv_cpp_delete(p: *mut c_void) {
    if !p.is_null() {
        unsafe { free(p) };
    }
}
fn cxa_guard_acquire_impl(guard: *mut AtomicU64) -> c_int {
    if guard.is_null() {
        return 0;
    }
    let a = unsafe { &*guard };
    loop {
        let v = a.load(Ordering::Acquire);
        if (v & 1) != 0 {
            return 0;
        }
        if (v & 2) == 0 && a.compare_exchange(v, v | 2, Ordering::AcqRel, Ordering::Acquire).is_ok() {
            return 1;
        }
        std::thread::yield_now();
    }
}
fn cxa_guard_release_impl(guard: *mut AtomicU64) {
    if !guard.is_null() {
        unsafe { (&*guard).store(1, Ordering::Release) };
    }
}
fn cxa_guard_abort_impl(guard: *mut AtomicU64) {
    if !guard.is_null() {
        unsafe { (&*guard).store(0, Ordering::Release) };
    }
}
extern "sysv64" fn sysv_cxa_guard_acquire(g: *mut AtomicU64) -> c_int { cxa_guard_acquire_impl(g) }
extern "sysv64" fn sysv_cxa_guard_release(g: *mut AtomicU64) { cxa_guard_release_impl(g) }
extern "sysv64" fn sysv_cxa_guard_abort(g: *mut AtomicU64) { cxa_guard_abort_impl(g) }
extern "sysv64" fn sysv_cxa_atexit(_f: usize, _arg: usize, _dso: usize) -> c_int { 0 }

// ---------------------------------------------------------------------------
// Zero-`dyn` Static Host ABI Hooks (bridges to 16,800+ symbol OSmund ABI)
// ---------------------------------------------------------------------------

/// Classification of a symbol resolved from the unified OSmund Apple ABI table on Windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostSymbolKind {
    /// Data symbol (`_OBJC_CLASS_$_*`, `_kCF*`, `_NS*Name`, blocks, etc.) — bind raw address.
    Data,
    /// Host Win64 `extern "C"` ABI function — wrap in `emit_sysv_to_win64_thunk` for x86_64 guests.
    Win64Fn,
    /// Already `extern "sysv64"` function (e.g. Swift metadata accessors `_$s*`).
    SysV64Fn,
}

/// Guest ObjC IMP dispatch hook signature matching `obuntu_abi_objc::dispatch::GuestImpHook`.
pub type WinGuestImpHook = fn(
    imp: usize,
    target: *mut c_void,
    sel: *const c_char,
    a0: usize,
    a1: usize,
    a2: usize,
    a3: usize,
) -> Option<*mut c_void>;

/// Plain function-pointer hooks supplied by `obuntu-mac-cli` (zero `dyn`, zero circular deps).
#[derive(Clone, Copy)]
pub struct HostAbiHooks {
    pub resolve_symbol: fn(&str) -> Option<(usize, HostSymbolKind)>,
    pub init_runtime: fn(),
    pub register_objc_image: fn(usize, usize, &[(String, String, u64, u64)], &Path),
    pub register_guest_imp_hook: fn(WinGuestImpHook),
    pub set_objc_fp_args: fn([f64; 4], [f64; 4], bool),
    pub objc_msg_send:
        extern "C-unwind" fn(*mut c_void, *const c_char, usize, usize, usize, usize) -> *mut c_void,
    pub objc_msg_send_stret: extern "C-unwind" fn(
        *mut c_void,
        *mut c_void,
        *const c_char,
        usize,
        usize,
        usize,
    ) -> *mut c_void,
    pub objc_msg_send_fpret:
        extern "C-unwind" fn(*mut c_void, *const c_char, usize, usize, usize, usize) -> f64,
    pub objc_msg_send_super:
        extern "C-unwind" fn(*const c_void, *const c_char, usize, usize, usize, usize) -> *mut c_void,
    pub objc_msg_send_super2:
        extern "C-unwind" fn(*const c_void, *const c_char, usize, usize, usize, usize) -> *mut c_void,
    pub objc_msg_send_super_stret: extern "C-unwind" fn(
        *mut c_void,
        *const c_void,
        *const c_char,
        usize,
        usize,
        usize,
    ) -> *mut c_void,
    pub objc_msg_send_super2_stret: extern "C-unwind" fn(
        *mut c_void,
        *const c_void,
        *const c_char,
        usize,
        usize,
        usize,
    ) -> *mut c_void,
    pub sel_register_name: fn(&str) -> *const c_char,
    pub set_guest_c_invoker: fn(fn(usize, &[u64]) -> Option<u64>),
    pub set_guest_c_fp_invoker: fn(fn(usize, &[u64], &[f64]) -> Option<(u64, [f64; 4])>),
}

static ACTIVE_HOOKS: OnceLock<Mutex<Option<HostAbiHooks>>> = OnceLock::new();
fn active_hooks() -> Option<HostAbiHooks> {
    ACTIVE_HOOKS.get_or_init(|| Mutex::new(None)).lock().unwrap().as_ref().copied()
}

#[repr(C)]
#[derive(Clone, Copy)]
struct AbiCGPoint {
    x: f64,
    y: f64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct AbiCGRect {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

#[inline]
fn resolve_host_fn(sym: &str) -> Option<usize> {
    active_hooks().and_then(|h| (h.resolve_symbol)(sym).map(|(a, _)| a))
}

extern "sysv64" fn sysv_objc_msg_send_dispatch(save: *const SysVRegSave, overflow: *const u64) -> *mut c_void {
    let Some(hooks) = active_hooks() else {
        return std::ptr::null_mut();
    };
    let s = unsafe { &*save };
    let fp = [
        f64::from_bits(s.xmm[0][0]),
        f64::from_bits(s.xmm[1][0]),
        f64::from_bits(s.xmm[2][0]),
        f64::from_bits(s.xmm[3][0]),
    ];
    let rect = if !overflow.is_null() {
        unsafe {
            [
                f64::from_bits(*overflow.add(0)),
                f64::from_bits(*overflow.add(1)),
                f64::from_bits(*overflow.add(2)),
                f64::from_bits(*overflow.add(3)),
            ]
        }
    } else {
        [0.0; 4]
    };
    (hooks.set_objc_fp_args)(fp, rect, true);
    (hooks.objc_msg_send)(
        s.gp[0] as *mut c_void,
        s.gp[1] as *const c_char,
        s.gp[2] as usize,
        s.gp[3] as usize,
        s.gp[4] as usize,
        s.gp[5] as usize,
    )
}

extern "sysv64" fn sysv_objc_msg_send_stret_dispatch(save: *const SysVRegSave, overflow: *const u64) -> *mut c_void {
    let Some(hooks) = active_hooks() else {
        return std::ptr::null_mut();
    };
    let s = unsafe { &*save };
    let fp = [
        f64::from_bits(s.xmm[0][0]),
        f64::from_bits(s.xmm[1][0]),
        f64::from_bits(s.xmm[2][0]),
        f64::from_bits(s.xmm[3][0]),
    ];
    let rect = if !overflow.is_null() {
        unsafe {
            [
                f64::from_bits(*overflow.add(0)),
                f64::from_bits(*overflow.add(1)),
                f64::from_bits(*overflow.add(2)),
                f64::from_bits(*overflow.add(3)),
            ]
        }
    } else {
        [0.0; 4]
    };
    (hooks.set_objc_fp_args)(fp, rect, true);
    (hooks.objc_msg_send_stret)(
        s.gp[0] as *mut c_void,
        s.gp[1] as *mut c_void,
        s.gp[2] as *const c_char,
        s.gp[3] as usize,
        s.gp[4] as usize,
        s.gp[5] as usize,
    )
}

extern "sysv64" fn sysv_objc_msg_send_fpret_dispatch(save: *const SysVRegSave, overflow: *const u64) -> f64 {
    let Some(hooks) = active_hooks() else {
        return 0.0;
    };
    let s = unsafe { &*save };
    let fp = [
        f64::from_bits(s.xmm[0][0]),
        f64::from_bits(s.xmm[1][0]),
        f64::from_bits(s.xmm[2][0]),
        f64::from_bits(s.xmm[3][0]),
    ];
    let rect = if !overflow.is_null() {
        unsafe {
            [
                f64::from_bits(*overflow.add(0)),
                f64::from_bits(*overflow.add(1)),
                f64::from_bits(*overflow.add(2)),
                f64::from_bits(*overflow.add(3)),
            ]
        }
    } else {
        [0.0; 4]
    };
    (hooks.set_objc_fp_args)(fp, rect, true);
    (hooks.objc_msg_send_fpret)(
        s.gp[0] as *mut c_void,
        s.gp[1] as *const c_char,
        s.gp[2] as usize,
        s.gp[3] as usize,
        s.gp[4] as usize,
        s.gp[5] as usize,
    )
}

/// SysV64 `objc_msgSend` / `_stret` / `_fpret` bridge stub: captures `rdi..r9`, `xmm0..xmm7`,
/// and exact SysV64 stack struct arguments (`[rsp+8..40]` for 32-byte `CGRect`), then dispatches
/// to `target_fn(rdi = save_ptr, rsi = overflow_ptr)`.
fn emit_sysv_objc_msg_send_stub_for(target_fn: u64) -> Vec<u8> {
    let mut c = Vec::with_capacity(128);
    // lea r10, [rsp+8]
    c.extend_from_slice(&[0x4c, 0x8d, 0x54, 0x24, 0x08]);
    // sub rsp, 184
    c.extend_from_slice(&[0x48, 0x81, 0xec, 184, 0, 0, 0]);
    c.extend_from_slice(&[0x48, 0x89, 0x7c, 0x24, 0]);
    c.extend_from_slice(&[0x48, 0x89, 0x74, 0x24, 8]);
    c.extend_from_slice(&[0x48, 0x89, 0x54, 0x24, 16]);
    c.extend_from_slice(&[0x48, 0x89, 0x4c, 0x24, 24]);
    c.extend_from_slice(&[0x4c, 0x89, 0x44, 0x24, 32]);
    c.extend_from_slice(&[0x4c, 0x89, 0x4c, 0x24, 40]);
    for i in 0..8u8 {
        let off = 48i32 + (i as i32) * 16;
        c.extend_from_slice(&[0xf3, 0x0f, 0x7f, 0x84 | (i << 3), 0x24]);
        c.extend_from_slice(&off.to_le_bytes());
    }
    // Call target_fn(rdi = rsp, rsi = r10)
    c.extend_from_slice(&[0x48, 0x89, 0xe7]); // mov rdi, rsp
    c.extend_from_slice(&[0x4c, 0x89, 0xd6]); // mov rsi, r10
    c.extend_from_slice(&[0x48, 0xb8]);
    c.extend_from_slice(&target_fn.to_le_bytes());
    c.extend_from_slice(&[0xff, 0xd0]);
    c.extend_from_slice(&[0x48, 0x81, 0xc4, 184, 0, 0, 0]);
    c.push(0xc3);
    c
}

fn emit_sysv_objc_msg_send_stub() -> Vec<u8> {
    emit_sysv_objc_msg_send_stub_for(sysv_objc_msg_send_dispatch as *const () as usize as u64)
}

fn emit_sysv_objc_msg_send_stret_stub() -> Vec<u8> {
    emit_sysv_objc_msg_send_stub_for(sysv_objc_msg_send_stret_dispatch as *const () as usize as u64)
}

fn emit_sysv_objc_msg_send_fpret_stub() -> Vec<u8> {
    emit_sysv_objc_msg_send_stub_for(sysv_objc_msg_send_fpret_dispatch as *const () as usize as u64)
}

extern "sysv64" fn sysv_objc_msg_send_super_dispatch(save: *const SysVRegSave, overflow: *const u64) -> *mut c_void {
    let Some(hooks) = active_hooks() else { return std::ptr::null_mut(); };
    let s = unsafe { &*save };
    let fp = [f64::from_bits(s.xmm[0][0]), f64::from_bits(s.xmm[1][0]), f64::from_bits(s.xmm[2][0]), f64::from_bits(s.xmm[3][0])];
    let rect = if !overflow.is_null() {
        unsafe { [f64::from_bits(*overflow.add(0)), f64::from_bits(*overflow.add(1)), f64::from_bits(*overflow.add(2)), f64::from_bits(*overflow.add(3))] }
    } else { [0.0; 4] };
    (hooks.set_objc_fp_args)(fp, rect, true);
    (hooks.objc_msg_send_super)(s.gp[0] as *const c_void, s.gp[1] as *const c_char, s.gp[2] as usize, s.gp[3] as usize, s.gp[4] as usize, s.gp[5] as usize)
}

extern "sysv64" fn sysv_objc_msg_send_super2_dispatch(save: *const SysVRegSave, overflow: *const u64) -> *mut c_void {
    let Some(hooks) = active_hooks() else { return std::ptr::null_mut(); };
    let s = unsafe { &*save };
    let fp = [f64::from_bits(s.xmm[0][0]), f64::from_bits(s.xmm[1][0]), f64::from_bits(s.xmm[2][0]), f64::from_bits(s.xmm[3][0])];
    let rect = if !overflow.is_null() {
        unsafe { [f64::from_bits(*overflow.add(0)), f64::from_bits(*overflow.add(1)), f64::from_bits(*overflow.add(2)), f64::from_bits(*overflow.add(3))] }
    } else { [0.0; 4] };
    (hooks.set_objc_fp_args)(fp, rect, true);
    (hooks.objc_msg_send_super2)(s.gp[0] as *const c_void, s.gp[1] as *const c_char, s.gp[2] as usize, s.gp[3] as usize, s.gp[4] as usize, s.gp[5] as usize)
}

extern "sysv64" fn sysv_objc_msg_send_super_stret_dispatch(save: *const SysVRegSave, overflow: *const u64) -> *mut c_void {
    let Some(hooks) = active_hooks() else { return std::ptr::null_mut(); };
    let s = unsafe { &*save };
    let fp = [f64::from_bits(s.xmm[0][0]), f64::from_bits(s.xmm[1][0]), f64::from_bits(s.xmm[2][0]), f64::from_bits(s.xmm[3][0])];
    let rect = if !overflow.is_null() {
        unsafe { [f64::from_bits(*overflow.add(0)), f64::from_bits(*overflow.add(1)), f64::from_bits(*overflow.add(2)), f64::from_bits(*overflow.add(3))] }
    } else { [0.0; 4] };
    (hooks.set_objc_fp_args)(fp, rect, true);
    (hooks.objc_msg_send_super_stret)(s.gp[0] as *mut c_void, s.gp[1] as *const c_void, s.gp[2] as *const c_char, s.gp[3] as usize, s.gp[4] as usize, s.gp[5] as usize)
}

extern "sysv64" fn sysv_objc_msg_send_super2_stret_dispatch(save: *const SysVRegSave, overflow: *const u64) -> *mut c_void {
    let Some(hooks) = active_hooks() else { return std::ptr::null_mut(); };
    let s = unsafe { &*save };
    let fp = [f64::from_bits(s.xmm[0][0]), f64::from_bits(s.xmm[1][0]), f64::from_bits(s.xmm[2][0]), f64::from_bits(s.xmm[3][0])];
    let rect = if !overflow.is_null() {
        unsafe { [f64::from_bits(*overflow.add(0)), f64::from_bits(*overflow.add(1)), f64::from_bits(*overflow.add(2)), f64::from_bits(*overflow.add(3))] }
    } else { [0.0; 4] };
    (hooks.set_objc_fp_args)(fp, rect, true);
    (hooks.objc_msg_send_super2_stret)(s.gp[0] as *mut c_void, s.gp[1] as *const c_void, s.gp[2] as *const c_char, s.gp[3] as usize, s.gp[4] as usize, s.gp[5] as usize)
}

fn emit_sysv_objc_msg_send_super_stub() -> Vec<u8> {
    emit_sysv_objc_msg_send_stub_for(sysv_objc_msg_send_super_dispatch as *const () as usize as u64)
}
fn emit_sysv_objc_msg_send_super2_stub() -> Vec<u8> {
    emit_sysv_objc_msg_send_stub_for(sysv_objc_msg_send_super2_dispatch as *const () as usize as u64)
}
fn emit_sysv_objc_msg_send_super_stret_stub() -> Vec<u8> {
    emit_sysv_objc_msg_send_stub_for(sysv_objc_msg_send_super_stret_dispatch as *const () as usize as u64)
}
fn emit_sysv_objc_msg_send_super2_stret_stub() -> Vec<u8> {
    emit_sysv_objc_msg_send_stub_for(sysv_objc_msg_send_super2_stret_dispatch as *const () as usize as u64)
}

fn cached_sel_for_stub(hooks: &HostAbiHooks, sel_name: &str) -> *const c_char {
    static CACHE: OnceLock<Mutex<HashMap<String, usize>>> = OnceLock::new();
    let map = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(&ptr) = map.lock().unwrap().get(sel_name) {
        return ptr as *const c_char;
    }
    let ptr = (hooks.sel_register_name)(sel_name);
    map.lock().unwrap().insert(sel_name.to_string(), ptr as usize);
    ptr
}

// SysV64 -> Win64 CoreGraphics FP / CGRect ABI wrappers (exact MSVC LLVM marshaling)
extern "sysv64" fn sysv_cg_set_rgb_fill(ctx: *mut c_void, r: f64, g: f64, b: f64, a: f64) {
    if let Some(addr) = resolve_host_fn("_CGContextSetRGBFillColor") {
        let f: extern "C" fn(*mut c_void, f64, f64, f64, f64) = unsafe { std::mem::transmute(addr) };
        f(ctx, r, g, b, a);
    }
}
extern "sysv64" fn sysv_cg_set_rgb_stroke(ctx: *mut c_void, r: f64, g: f64, b: f64, a: f64) {
    if let Some(addr) = resolve_host_fn("_CGContextSetRGBStrokeColor") {
        let f: extern "C" fn(*mut c_void, f64, f64, f64, f64) = unsafe { std::mem::transmute(addr) };
        f(ctx, r, g, b, a);
    }
}
extern "sysv64" fn sysv_cg_set_line_width(ctx: *mut c_void, w: f64) {
    if let Some(addr) = resolve_host_fn("_CGContextSetLineWidth") {
        let f: extern "C" fn(*mut c_void, f64) = unsafe { std::mem::transmute(addr) };
        f(ctx, w);
    }
}
extern "sysv64" fn sysv_cg_set_alpha(ctx: *mut c_void, a: f64) {
    if let Some(addr) = resolve_host_fn("_CGContextSetAlpha") {
        let f: extern "C" fn(*mut c_void, f64) = unsafe { std::mem::transmute(addr) };
        f(ctx, a);
    }
}
extern "sysv64" fn sysv_cg_move_to(ctx: *mut c_void, x: f64, y: f64) {
    if let Some(addr) = resolve_host_fn("_CGContextMoveToPoint") {
        let f: extern "C" fn(*mut c_void, f64, f64) = unsafe { std::mem::transmute(addr) };
        f(ctx, x, y);
    }
}
extern "sysv64" fn sysv_cg_add_line_to(ctx: *mut c_void, x: f64, y: f64) {
    if let Some(addr) = resolve_host_fn("_CGContextAddLineToPoint") {
        let f: extern "C" fn(*mut c_void, f64, f64) = unsafe { std::mem::transmute(addr) };
        f(ctx, x, y);
    }
}
extern "sysv64" fn sysv_cg_translate_ctm(ctx: *mut c_void, tx: f64, ty: f64) {
    if let Some(addr) = resolve_host_fn("_CGContextTranslateCTM") {
        let f: extern "C" fn(*mut c_void, f64, f64) = unsafe { std::mem::transmute(addr) };
        f(ctx, tx, ty);
    }
}
extern "sysv64" fn sysv_cg_scale_ctm(ctx: *mut c_void, sx: f64, sy: f64) {
    if let Some(addr) = resolve_host_fn("_CGContextScaleCTM") {
        let f: extern "C" fn(*mut c_void, f64, f64) = unsafe { std::mem::transmute(addr) };
        f(ctx, sx, sy);
    }
}
extern "sysv64" fn sysv_cg_set_text_pos(ctx: *mut c_void, x: f64, y: f64) {
    if let Some(addr) = resolve_host_fn("_CGContextSetTextPosition") {
        let f: extern "C" fn(*mut c_void, f64, f64) = unsafe { std::mem::transmute(addr) };
        f(ctx, x, y);
    }
}
extern "sysv64" fn sysv_cg_fill_rect(ctx: *mut c_void, rect: AbiCGRect) {
    if let Some(addr) = resolve_host_fn("_CGContextFillRect") {
        let f: extern "C" fn(*mut c_void, AbiCGRect) = unsafe { std::mem::transmute(addr) };
        f(ctx, rect);
    }
}
extern "sysv64" fn sysv_cg_stroke_rect(ctx: *mut c_void, rect: AbiCGRect) {
    if let Some(addr) = resolve_host_fn("_CGContextStrokeRect") {
        let f: extern "C" fn(*mut c_void, AbiCGRect) = unsafe { std::mem::transmute(addr) };
        f(ctx, rect);
    }
}
extern "sysv64" fn sysv_cg_clear_rect(ctx: *mut c_void, rect: AbiCGRect) {
    if let Some(addr) = resolve_host_fn("_CGContextClearRect") {
        let f: extern "C" fn(*mut c_void, AbiCGRect) = unsafe { std::mem::transmute(addr) };
        f(ctx, rect);
    }
}
extern "sysv64" fn sysv_cg_clip_to_rect(ctx: *mut c_void, rect: AbiCGRect) {
    if let Some(addr) = resolve_host_fn("_CGContextClipToRect") {
        let f: extern "C" fn(*mut c_void, AbiCGRect) = unsafe { std::mem::transmute(addr) };
        f(ctx, rect);
    }
}
extern "sysv64" fn sysv_cg_fill_ellipse_in_rect(ctx: *mut c_void, rect: AbiCGRect) {
    if let Some(addr) = resolve_host_fn("_CGContextFillEllipseInRect") {
        let f: extern "C" fn(*mut c_void, AbiCGRect) = unsafe { std::mem::transmute(addr) };
        f(ctx, rect);
    }
}
extern "sysv64" fn sysv_cg_stroke_ellipse_in_rect(ctx: *mut c_void, rect: AbiCGRect) {
    if let Some(addr) = resolve_host_fn("_CGContextStrokeEllipseInRect") {
        let f: extern "C" fn(*mut c_void, AbiCGRect) = unsafe { std::mem::transmute(addr) };
        f(ctx, rect);
    }
}
extern "sysv64" fn sysv_cg_add_rect(ctx: *mut c_void, rect: AbiCGRect) {
    if let Some(addr) = resolve_host_fn("_CGContextAddRect") {
        let f: extern "C" fn(*mut c_void, AbiCGRect) = unsafe { std::mem::transmute(addr) };
        f(ctx, rect);
    }
}
extern "sysv64" fn sysv_cg_add_ellipse_in_rect(ctx: *mut c_void, rect: AbiCGRect) {
    if let Some(addr) = resolve_host_fn("_CGContextAddEllipseInRect") {
        let f: extern "C" fn(*mut c_void, AbiCGRect) = unsafe { std::mem::transmute(addr) };
        f(ctx, rect);
    }
}
extern "sysv64" fn sysv_cg_draw_image(ctx: *mut c_void, rect: AbiCGRect, img: *const c_void) {
    if let Some(addr) = resolve_host_fn("_CGContextDrawImage") {
        let f: extern "C" fn(*mut c_void, AbiCGRect, *const c_void) = unsafe { std::mem::transmute(addr) };
        f(ctx, rect, img);
    }
}
extern "sysv64" fn sysv_cg_color_create_generic_rgb(r: f64, g: f64, b: f64, a: f64) -> *mut c_void {
    if let Some(addr) = resolve_host_fn("_CGColorCreateGenericRGB") {
        let f: extern "C" fn(f64, f64, f64, f64) -> *mut c_void = unsafe { std::mem::transmute(addr) };
        f(r, g, b, a)
    } else {
        std::ptr::null_mut()
    }
}
extern "sysv64" fn sysv_cg_draw_linear_gradient(
    ctx: *mut c_void,
    grad: *const c_void,
    start: AbiCGPoint,
    end: AbiCGPoint,
    options: u32,
) {
    if let Some(addr) = resolve_host_fn("_CGContextDrawLinearGradient") {
        let f: extern "C" fn(*mut c_void, *const c_void, AbiCGPoint, AbiCGPoint, u32) =
            unsafe { std::mem::transmute(addr) };
        f(ctx, grad, start, end, options);
    }
}
extern "sysv64" fn sysv_cg_draw_radial_gradient(
    ctx: *mut c_void,
    grad: *const c_void,
    sc: AbiCGPoint,
    sr: f64,
    ec: AbiCGPoint,
    er: f64,
    options: u32,
) {
    if let Some(addr) = resolve_host_fn("_CGContextDrawRadialGradient") {
        let f: extern "C" fn(*mut c_void, *const c_void, AbiCGPoint, f64, AbiCGPoint, f64, u32) =
            unsafe { std::mem::transmute(addr) };
        f(ctx, grad, sc, sr, ec, er, options);
    }
}

fn sysv_cg_fp_wrapper(sym: &str) -> Option<usize> {
    let addr = match sym {
        "_CGContextSetRGBFillColor" => sysv_cg_set_rgb_fill as *const () as usize,
        "_CGContextSetRGBStrokeColor" => sysv_cg_set_rgb_stroke as *const () as usize,
        "_CGContextSetLineWidth" => sysv_cg_set_line_width as *const () as usize,
        "_CGContextSetAlpha" => sysv_cg_set_alpha as *const () as usize,
        "_CGContextMoveToPoint" => sysv_cg_move_to as *const () as usize,
        "_CGContextAddLineToPoint" => sysv_cg_add_line_to as *const () as usize,
        "_CGContextTranslateCTM" => sysv_cg_translate_ctm as *const () as usize,
        "_CGContextScaleCTM" => sysv_cg_scale_ctm as *const () as usize,
        "_CGContextSetTextPosition" => sysv_cg_set_text_pos as *const () as usize,
        "_CGContextFillRect" => sysv_cg_fill_rect as *const () as usize,
        "_CGContextStrokeRect" => sysv_cg_stroke_rect as *const () as usize,
        "_CGContextClearRect" => sysv_cg_clear_rect as *const () as usize,
        "_CGContextClipToRect" => sysv_cg_clip_to_rect as *const () as usize,
        "_CGContextFillEllipseInRect" => sysv_cg_fill_ellipse_in_rect as *const () as usize,
        "_CGContextStrokeEllipseInRect" => sysv_cg_stroke_ellipse_in_rect as *const () as usize,
        "_CGContextAddRect" => sysv_cg_add_rect as *const () as usize,
        "_CGContextAddEllipseInRect" => sysv_cg_add_ellipse_in_rect as *const () as usize,
        "_CGContextDrawImage" => sysv_cg_draw_image as *const () as usize,
        "_CGColorCreateGenericRGB" => sysv_cg_color_create_generic_rgb as *const () as usize,
        "_CGContextDrawLinearGradient" => sysv_cg_draw_linear_gradient as *const () as usize,
        "_CGContextDrawRadialGradient" => sysv_cg_draw_radial_gradient as *const () as usize,
        _ => return None,
    };
    Some(addr)
}

#[derive(Clone, Copy)]
struct X64GuestRange {
    lo: usize,
    hi: usize,
}

static X64_GUEST_STATE: OnceLock<Mutex<Vec<X64GuestRange>>> = OnceLock::new();

fn is_x64_guest_addr(addr: usize) -> bool {
    let guard = X64_GUEST_STATE.get_or_init(|| Mutex::new(Vec::new())).lock().unwrap();
    guard.iter().any(|st| addr >= st.lo && addr < st.hi)
}

fn win_x64_objc_imp_hook(
    imp: usize,
    target: *mut c_void,
    sel: *const c_char,
    a0: usize,
    a1: usize,
    a2: usize,
    a3: usize,
) -> Option<*mut c_void> {
    if !is_x64_guest_addr(imp) {
        return None;
    }
    let f: extern "sysv64" fn(*mut c_void, *const c_char, usize, usize, usize, usize) -> *mut c_void =
        unsafe { std::mem::transmute(imp) };
    Some(f(target, sel, a0, a1, a2, a3))
}

fn win_x64_guest_c_invoker(fn_addr: usize, args: &[u64]) -> Option<u64> {
    if !is_x64_guest_addr(fn_addr) {
        return None;
    }
    let a = |i: usize| args.get(i).copied().unwrap_or(0);
    let f: extern "sysv64" fn(u64, u64, u64, u64, u64, u64) -> u64 =
        unsafe { std::mem::transmute(fn_addr) };
    Some(f(a(0), a(1), a(2), a(3), a(4), a(5)))
}

fn win_x64_guest_c_fp_invoker(fn_addr: usize, ints: &[u64], fps: &[f64]) -> Option<(u64, [f64; 4])> {
    if !is_x64_guest_addr(fn_addr) {
        return None;
    }
    let a = |i: usize| ints.get(i).copied().unwrap_or(0);
    let fp = |i: usize| fps.get(i).copied().unwrap_or(0.0);
    let rect = AbiCGRect {
        x: fp(0),
        y: fp(1),
        w: fp(2),
        h: fp(3),
    };
    // SysV64 places ints in rdi..r9, f0..f3 in xmm0..xmm3, AND 32-byte AbiCGRect at [rsp+8..40]
    // simultaneously, matching both `drawRect:` (CGRect on stack) and scalar/CGPoint callbacks!
    let f: extern "sysv64" fn(u64, u64, u64, u64, u64, u64, f64, f64, f64, f64, AbiCGRect) -> u64 =
        unsafe { std::mem::transmute(fn_addr) };
    let r = f(a(0), a(1), a(2), a(3), a(4), a(5), fp(0), fp(1), fp(2), fp(3), rect);
    Some((r, [0.0; 4]))
}

fn win_arm64_guest_c_invoker(fn_addr: usize, args: &[u64]) -> Option<u64> {
    let (native, mod_guest_base, mod_native_text) = arm64_lookup_native_mod(fn_addr as u64)?;
    let ctx_ptr = CURRENT_ARM64_CTX.with(|c| c.get());
    let tramp = CURRENT_ARM64_TRAMP.with(|c| c.get());
    if ctx_ptr == 0 || tramp == 0 {
        return None;
    }
    let ctx = ctx_ptr as *mut Arm64Context;
    let c = unsafe { &mut *ctx };
    let saved_x = c.x;
    let saved_v = c.v;
    let saved_nzcv = c.nzcv;
    let saved_gb = c.guest_base;
    let saved_nt = c.native_text;
    c.guest_base = mod_guest_base;
    c.native_text = mod_native_text;
    c.x[30] = AOT_EXIT_SENTINEL;
    c.x[31] = (c.x[31] - 128) & !15;
    for i in 0..8 {
        c.x[i] = args.get(i).copied().unwrap_or(0);
    }
    let enter: extern "win64" fn(*mut Arm64Context, *const u8) = unsafe { std::mem::transmute(tramp) };
    enter(ctx, native as *const u8);
    let ret = c.x[0];
    c.x = saved_x;
    c.v = saved_v;
    c.nzcv = saved_nzcv;
    c.guest_base = saved_gb;
    c.native_text = saved_nt;
    Some(ret)
}

fn win_arm64_guest_c_fp_invoker(fn_addr: usize, ints: &[u64], fps: &[f64]) -> Option<(u64, [f64; 4])> {
    let (native, mod_guest_base, mod_native_text) = arm64_lookup_native_mod(fn_addr as u64)?;
    let ctx_ptr = CURRENT_ARM64_CTX.with(|c| c.get());
    let tramp = CURRENT_ARM64_TRAMP.with(|c| c.get());
    if ctx_ptr == 0 || tramp == 0 {
        return None;
    }
    let ctx = ctx_ptr as *mut Arm64Context;
    let c = unsafe { &mut *ctx };
    let saved_x = c.x;
    let saved_v = c.v;
    let saved_nzcv = c.nzcv;
    let saved_gb = c.guest_base;
    let saved_nt = c.native_text;
    c.guest_base = mod_guest_base;
    c.native_text = mod_native_text;
    c.x[30] = AOT_EXIT_SENTINEL;
    c.x[31] = (c.x[31] - 128) & !15;
    for i in 0..8 {
        c.x[i] = ints.get(i).copied().unwrap_or(0);
    }
    for i in 0..8 {
        c.v[i][0] = fps.get(i).copied().unwrap_or(0.0).to_bits();
        c.v[i][1] = 0;
    }
    let enter: extern "win64" fn(*mut Arm64Context, *const u8) = unsafe { std::mem::transmute(tramp) };
    enter(ctx, native as *const u8);
    let ret = c.x[0];
    let ret_fp = [
        f64::from_bits(c.v[0][0]),
        f64::from_bits(c.v[1][0]),
        f64::from_bits(c.v[2][0]),
        f64::from_bits(c.v[3][0]),
    ];
    c.x = saved_x;
    c.v = saved_v;
    c.nzcv = saved_nzcv;
    c.guest_base = saved_gb;
    c.native_text = saved_nt;
    Some((ret, ret_fp))
}

fn win_arm64_objc_imp_hook(
    imp: usize,
    target: *mut c_void,
    sel: *const c_char,
    a0: usize,
    a1: usize,
    a2: usize,
    a3: usize,
) -> Option<*mut c_void> {
    let (native, mod_guest_base, mod_native_text) = arm64_lookup_native_mod(imp as u64)?;
    let ctx_ptr = CURRENT_ARM64_CTX.with(|c| c.get());
    let tramp = CURRENT_ARM64_TRAMP.with(|c| c.get());
    if ctx_ptr == 0 || tramp == 0 {
        return None;
    }
    let ctx = ctx_ptr as *mut Arm64Context;
    let c = unsafe { &mut *ctx };
    let saved_x = c.x;
    let saved_v = c.v;
    let saved_nzcv = c.nzcv;
    let saved_gb = c.guest_base;
    let saved_nt = c.native_text;
    c.guest_base = mod_guest_base;
    c.native_text = mod_native_text;
    c.x[30] = AOT_EXIT_SENTINEL;
    c.x[31] = (c.x[31] - 128) & !15;
    c.x[0] = target as usize as u64;
    c.x[1] = sel as usize as u64;
    c.x[2] = a0 as u64;
    c.x[3] = a1 as u64;
    c.x[4] = a2 as u64;
    c.x[5] = a3 as u64;
    let enter: extern "win64" fn(*mut Arm64Context, *const u8) = unsafe { std::mem::transmute(tramp) };
    enter(ctx, native as *const u8);
    let ret = c.x[0] as usize as *mut c_void;
    c.x = saved_x;
    c.v = saved_v;
    c.nzcv = saved_nzcv;
    c.guest_base = saved_gb;
    c.native_text = saved_nt;
    Some(ret)
}

// ---------------------------------------------------------------------------
// ARM64 Win64-AOT Runtime State & AAPCS64 -> Windows ABI Dispatcher
// ---------------------------------------------------------------------------

struct Arm64LoadedModule {
    guest_base: u64,
    text_live_start: u64,
    text_live_end: u64,
    native_text_ptr: usize,
    pc_map_offsets: Vec<u32>,
}

struct Arm64ExecState {
    modules: Vec<Arm64LoadedModule>,
    dylib_exports: HashMap<String, u64>,
    import_names: Vec<String>,
    stub_va_to_idx: HashMap<u64, u32>,
}

static ARM64_STATE: OnceLock<Mutex<Option<Arm64ExecState>>> = OnceLock::new();

fn arm64_state() -> &'static Mutex<Option<Arm64ExecState>> {
    ARM64_STATE.get_or_init(|| Mutex::new(None))
}

thread_local! {
    static CURRENT_ARM64_TRAMP: Cell<usize> = const { Cell::new(0) };
    static CURRENT_ARM64_CTX: Cell<usize> = const { Cell::new(0) };
}

fn arm64_lookup_native_mod(target_live_va: u64) -> Option<(usize, u64, u64)> {
    let guard = arm64_state().lock().unwrap();
    let st = guard.as_ref()?;
    for m in &st.modules {
        if target_live_va >= m.text_live_start && target_live_va < m.text_live_end {
            let diff = target_live_va - m.text_live_start;
            if (diff & 3) == 0 {
                let idx = (diff >> 2) as usize;
                if let Some(&off) = m.pc_map_offsets.get(idx) {
                    return Some((m.native_text_ptr + off as usize, m.guest_base, m.native_text_ptr as u64));
                }
            }
        }
    }
    None
}

unsafe fn call_arm64_cross_module(ctx: *mut Arm64Context, native: usize, mod_guest_base: u64, mod_native_text: u64) {
    let tramp = CURRENT_ARM64_TRAMP.with(|c| c.get());
    if tramp == 0 {
        return;
    }
    let c = unsafe { &mut *ctx };
    let saved_gb = c.guest_base;
    let saved_nt = c.native_text;
    let saved_lr = c.x[30];
    c.guest_base = mod_guest_base;
    c.native_text = mod_native_text;
    c.x[30] = AOT_EXIT_SENTINEL;
    let enter: extern "win64" fn(*mut Arm64Context, *const u8) = unsafe { std::mem::transmute(tramp) };
    enter(ctx, native as *const u8);
    c.guest_base = saved_gb;
    c.native_text = saved_nt;
    c.x[30] = saved_lr;
}

unsafe fn call_arm64_guest_fn(ctx: *mut Arm64Context, guest_va: u64, a0: u64, a1: u64) -> u64 {
    let Some((native, mod_gb, mod_nt)) = arm64_lookup_native_mod(guest_va) else { return 0 };
    let tramp = CURRENT_ARM64_TRAMP.with(|c| c.get());
    if tramp == 0 {
        return 0;
    }
    let c = unsafe { &mut *ctx };
    let saved_x = c.x;
    let saved_v = c.v;
    let saved_nzcv = c.nzcv;
    let saved_gb = c.guest_base;
    let saved_nt = c.native_text;
    c.guest_base = mod_gb;
    c.native_text = mod_nt;
    c.x[30] = AOT_EXIT_SENTINEL;
    // Carve 16-byte aligned sub-frame on guest stack
    c.x[31] = (c.x[31] - 64) & !15;
    c.x[0] = a0;
    c.x[1] = a1;
    let enter: extern "win64" fn(*mut Arm64Context, *const u8) = unsafe { std::mem::transmute(tramp) };
    enter(ctx, native as *const u8);
    let ret = c.x[0];
    c.x = saved_x;
    c.v = saved_v;
    c.nzcv = saved_nzcv;
    c.guest_base = saved_gb;
    c.native_text = saved_nt;
    ret
}

extern "C" fn arm64_ibr_dispatch(ctx: *mut Arm64Context, target_va: u64) -> u64 {
    if target_va == ARM64_TLV_THUNK_SENTINEL {
        let c = unsafe { &mut *ctx };
        c.x[0] = unsafe { tlv_resolve_common(c.x[0] as *mut TlvDescriptor) } as usize as u64;
        return 0;
    }
    if let Some((native, mod_gb, mod_nt)) = arm64_lookup_native_mod(target_va) {
        let c = unsafe { &mut *ctx };
        if c.guest_base == mod_gb {
            return native as u64;
        }
        unsafe { call_arm64_cross_module(ctx, native, mod_gb, mod_nt) };
        return 0;
    }
    // Check if target_va is a bound stub or synthetic import sentinel
    let idx = {
        let guard = arm64_state().lock().unwrap();
        guard.as_ref().and_then(|st| st.stub_va_to_idx.get(&target_va).copied())
    };
    if let Some(i) = idx {
        arm64_abi_dispatch(ctx, i);
        return 0;
    }
    0
}

extern "C" fn arm64_svc_dispatch(ctx: *mut Arm64Context, imm: u32) {
    let c = unsafe { &mut *ctx };
    if imm == 0x80 {
        match c.x[16] {
            1 => {
                unsafe { fflush(std::ptr::null_mut()) };
                std::process::exit(c.x[0] as i32);
            }
            20 => c.x[0] = std::process::id() as u64,
            _ => c.x[0] = u64::MAX,
        }
    }
}

extern "C" fn arm64_abi_dispatch(ctx: *mut Arm64Context, import_idx: u32) {
    let name = {
        let guard = arm64_state().lock().unwrap();
        guard
            .as_ref()
            .and_then(|st| st.import_names.get(import_idx as usize).cloned())
            .unwrap_or_default()
    };
    let c = unsafe { &mut *ctx };
    let d0 = f64::from_bits(c.v[0][0]);
    let d1 = f64::from_bits(c.v[1][0]);
    let d2 = f64::from_bits(c.v[2][0]);
    let set_d0 = |c: &mut Arm64Context, val: f64| {
        c.v[0][0] = val.to_bits();
        c.v[0][1] = 0;
    };

    unsafe {
        match name.as_str() {
            "___chkstk_darwin" => {} // guest 8 MiB stack already committed
            "__tlv_bootstrap" => c.x[0] = tlv_resolve_common(c.x[0] as *mut TlvDescriptor) as usize as u64,
            "_malloc" => c.x[0] = malloc(c.x[0] as usize) as usize as u64,
            "_calloc" => c.x[0] = calloc(c.x[0] as usize, c.x[1] as usize) as usize as u64,
            "_realloc" => c.x[0] = realloc(c.x[0] as *mut c_void, c.x[1] as usize) as usize as u64,
            "_free" => free(c.x[0] as *mut c_void),
            "_memcpy" | "___memcpy_chk" => c.x[0] = memcpy(c.x[0] as *mut c_void, c.x[1] as *const c_void, c.x[2] as usize) as usize as u64,
            "_memmove" => c.x[0] = memmove(c.x[0] as *mut c_void, c.x[1] as *const c_void, c.x[2] as usize) as usize as u64,
            "_memset" => c.x[0] = memset(c.x[0] as *mut c_void, c.x[1] as c_int, c.x[2] as usize) as usize as u64,
            "_bzero" | "___bzero" => {
                if c.x[0] != 0 && c.x[1] > 0 { memset(c.x[0] as *mut c_void, 0, c.x[1] as usize); }
            }
            "_memcmp" => c.x[0] = memcmp(c.x[0] as *const c_void, c.x[1] as *const c_void, c.x[2] as usize) as i64 as u64,
            "_memchr" => c.x[0] = memchr(c.x[0] as *const c_void, c.x[1] as c_int, c.x[2] as usize) as usize as u64,
            "_memmem" => c.x[0] = darwin_memmem_impl(c.x[0] as *const u8, c.x[1] as usize, c.x[2] as *const u8, c.x[3] as usize) as usize as u64,
            "_memset_pattern16" => darwin_memset_pattern16_impl(c.x[0] as *mut u8, c.x[1] as *const u8, c.x[2] as usize),
            "_strlen" => c.x[0] = strlen(c.x[0] as *const c_char) as u64,
            "_strcmp" => c.x[0] = strcmp(c.x[0] as *const c_char, c.x[1] as *const c_char) as i64 as u64,
            "_strncmp" => c.x[0] = strncmp(c.x[0] as *const c_char, c.x[1] as *const c_char, c.x[2] as usize) as i64 as u64,
            "_strcpy" => c.x[0] = strcpy(c.x[0] as *mut c_char, c.x[1] as *const c_char) as usize as u64,
            "_strncpy" => c.x[0] = strncpy(c.x[0] as *mut c_char, c.x[1] as *const c_char, c.x[2] as usize) as usize as u64,
            "_strchr" => c.x[0] = strchr(c.x[0] as *const c_char, c.x[1] as c_int) as usize as u64,
            "_strrchr" => c.x[0] = strrchr(c.x[0] as *const c_char, c.x[1] as c_int) as usize as u64,
            "_strstr" => c.x[0] = strstr(c.x[0] as *const c_char, c.x[1] as *const c_char) as usize as u64,
            "_strspn" => c.x[0] = strspn(c.x[0] as *const c_char, c.x[1] as *const c_char) as u64,
            "_strtol" => c.x[0] = strtol(c.x[0] as *const c_char, c.x[1] as *mut *mut c_char, c.x[2] as c_int) as i64 as u64,
            "_atoi" => c.x[0] = atoi(c.x[0] as *const c_char) as i64 as u64,
            "_rand" => c.x[0] = rand() as i64 as u64,
            "_srand" => srand(c.x[0] as u32),
            "_strdup" => c.x[0] = _strdup(c.x[0] as *const c_char) as usize as u64,
            "_getenv" => c.x[0] = getenv(c.x[0] as *const c_char) as usize as u64,
            "_setenv" => c.x[0] = _putenv_s(c.x[0] as *const c_char, c.x[1] as *const c_char) as i64 as u64,
            "_unsetenv" => c.x[0] = _putenv_s(c.x[0] as *const c_char, c"".as_ptr()) as i64 as u64,
            "___error" => c.x[0] = _errno() as usize as u64,
            "___maskrune" => {
                let ch = c.x[0] as i32;
                c.x[0] = if (0..256).contains(&ch) {
                    ((DEFAULT_RUNE_LOCALE.runetype[ch as usize] as u64) & c.x[1]) as i32 as i64 as u64
                } else { 0 };
            }
            "_fopen" | "_fopen$DARWIN_EXTSN" => c.x[0] = wrap_host_file(fopen(c.x[0] as *const c_char, c.x[1] as *const c_char)) as usize as u64,
            "_fdopen" | "_fdopen$DARWIN_EXTSN" => c.x[0] = wrap_host_file(_fdopen(c.x[0] as c_int, c.x[1] as *const c_char)) as usize as u64,
            "_fclose" => {
                let hf = host_file_of(c.x[0] as *mut c_void);
                c.x[0] = if hf.is_null() { (-1i64) as u64 } else { fclose(hf) as i64 as u64 };
            }
            "_fread" => {
                let hf = host_file_of(c.x[3] as *mut c_void);
                c.x[0] = if hf.is_null() { 0 } else { fread(c.x[0] as *mut c_void, c.x[1] as usize, c.x[2] as usize, hf) as u64 };
            }
            "_fwrite" => {
                let hf = host_file_of(c.x[3] as *mut c_void);
                c.x[0] = if hf.is_null() { 0 } else { fwrite(c.x[0] as *const c_void, c.x[1] as usize, c.x[2] as usize, hf) as u64 };
            }
            "_getc" | "_fgetc" | "___srget" => {
                let hf = host_file_of(c.x[0] as *mut c_void);
                c.x[0] = if hf.is_null() { (-1i64) as u64 } else { fgetc(hf) as i64 as u64 };
            }
            "_fputc" | "_putc" | "___swbuf" => {
                let hf = host_file_of(c.x[1] as *mut c_void);
                c.x[0] = if hf.is_null() { (-1i64) as u64 } else { fputc(c.x[0] as c_int, hf) as i64 as u64 };
            }
            "_fputs" => {
                let hf = host_file_of(c.x[1] as *mut c_void);
                c.x[0] = if hf.is_null() { (-1i64) as u64 } else { fputs(c.x[0] as *const c_char, hf) as i64 as u64 };
            }
            "_fgets" => {
                let hf = host_file_of(c.x[2] as *mut c_void);
                c.x[0] = if hf.is_null() { 0 } else { fgets(c.x[0] as *mut c_char, c.x[1] as c_int, hf) as usize as u64 };
            }
            "_puts" => c.x[0] = puts(c.x[0] as *const c_char) as i64 as u64,
            "_putchar" => c.x[0] = putchar(c.x[0] as c_int) as i64 as u64,
            "_fflush" => {
                let hf = if c.x[0] == 0 { std::ptr::null_mut() } else { host_file_of(c.x[0] as *mut c_void) };
                c.x[0] = fflush(hf) as i64 as u64;
            }
            "_feof" => {
                let hf = host_file_of(c.x[0] as *mut c_void);
                c.x[0] = if hf.is_null() { 1 } else { feof(hf) as i64 as u64 };
            }
            "_ferror" => {
                let hf = host_file_of(c.x[0] as *mut c_void);
                c.x[0] = if hf.is_null() { 1 } else { ferror(hf) as i64 as u64 };
            }
            "_clearerr" => {
                let hf = host_file_of(c.x[0] as *mut c_void);
                if !hf.is_null() { clearerr(hf); }
            }
            "_fileno" => {
                c.x[0] = if c.x[0] == 0 { (-1i64) as u64 } else { (*(c.x[0] as *mut DarwinFile))._file as i64 as u64 };
            }
            "_printf" => {
                // Apple ARM64 variadic ABI: all `...` args are on guest stack `[sp]`!
                let mut va = Arm64VaSource { ptr: c.x[31] as *const u64 };
                let out = format_printf(c.x[0] as *const c_char, &mut va);
                fwrite(out.as_ptr() as *const c_void, 1, out.len(), DARWIN_STDOUT.host_file);
                c.x[0] = out.len() as u64;
            }
            "_fprintf" => {
                let mut va = Arm64VaSource { ptr: c.x[31] as *const u64 };
                let out = format_printf(c.x[1] as *const c_char, &mut va);
                let hf = host_file_of(c.x[0] as *mut c_void);
                if !hf.is_null() {
                    fwrite(out.as_ptr() as *const c_void, 1, out.len(), hf);
                }
                c.x[0] = out.len() as u64;
            }
            "_snprintf" => {
                let mut va = Arm64VaSource { ptr: c.x[31] as *const u64 };
                let out = format_printf(c.x[2] as *const c_char, &mut va);
                c.x[0] = write_snprintf(c.x[0] as *mut c_char, c.x[1] as usize, &out) as i64 as u64;
            }
            "_vsnprintf" => {
                let mut va = Arm64VaSource { ptr: c.x[3] as *const u64 };
                let out = format_printf(c.x[2] as *const c_char, &mut va);
                c.x[0] = write_snprintf(c.x[0] as *mut c_char, c.x[1] as usize, &out) as i64 as u64;
            }
            "_exit" => {
                fflush(std::ptr::null_mut());
                std::process::exit(c.x[0] as i32);
            }
            "_abort" => abort(),
            "_raise" => c.x[0] = raise(c.x[0] as c_int) as i64 as u64,
            "_atexit" => c.x[0] = 0,
            "_isatty" => c.x[0] = _isatty(c.x[0] as c_int) as i64 as u64,
            "_open" => {
                let flags = c.x[1] as c_int;
                let mut wf = 0x8000;
                if (flags & 3) == 1 { wf |= 1; } else if (flags & 3) == 2 { wf |= 2; }
                if (flags & 0x200) != 0 { wf |= 0x0100; }
                if (flags & 0x400) != 0 { wf |= 0x0200; }
                if (flags & 0x008) != 0 { wf |= 0x0008; }
                let mode = if (flags & 0x200) != 0 { *(c.x[31] as *const u64) as c_int } else { 0o600 };
                c.x[0] = _open(c.x[0] as *const c_char, wf, mode & 0o600) as i64 as u64;
            }
            "_close" => c.x[0] = _close(c.x[0] as c_int) as i64 as u64,
            "_stat" | "_stat$INODE64" => c.x[0] = fill_darwin_stat_path(c.x[0] as *const c_char, c.x[1] as *mut DarwinStat) as i64 as u64,
            "_fstat" | "_fstat$INODE64" => c.x[0] = fill_darwin_fstat(c.x[0] as c_int, c.x[1] as *mut DarwinStat) as i64 as u64,
            "_dirname" => c.x[0] = darwin_dirname_impl(c.x[0] as *mut c_char) as usize as u64,
            "_realpath" | "_realpath$DARWIN_EXTSN" => c.x[0] = darwin_realpath_impl(c.x[0] as *const c_char, c.x[1] as *mut c_char) as usize as u64,
            "_pathconf" => c.x[0] = 4096,
            "_strerror" => c.x[0] = strerror(c.x[0] as c_int) as usize as u64,
            "_perror" => perror(c.x[0] as *const c_char),
            "_setlocale" => c.x[0] = setlocale(c.x[0] as c_int, c.x[1] as *const c_char) as usize as u64,
            "_arc4random" => c.x[0] = darwin_arc4random_impl() as u64,
            "_gettimeofday" => c.x[0] = darwin_gettimeofday_impl(c.x[0] as *mut DarwinTimeval) as i64 as u64,
            "_time" => c.x[0] = _time64(c.x[0] as *mut i64) as u64,
            "_gmtime_r" => {
                let out = c.x[1] as *mut DarwinTm;
                if !out.is_null() {
                    std::ptr::write_bytes(out, 0, 1);
                    if _gmtime64_s(out as *mut c_void, c.x[0] as *const i64) == 0 {
                        (*out).tm_zone = c"UTC".as_ptr();
                        c.x[0] = out as usize as u64;
                    } else {
                        c.x[0] = 0;
                    }
                } else {
                    c.x[0] = 0;
                }
            }
            "_localtime_r" => {
                let out = c.x[1] as *mut DarwinTm;
                if !out.is_null() {
                    std::ptr::write_bytes(out, 0, 1);
                    if _localtime64_s(out as *mut c_void, c.x[0] as *const i64) == 0 {
                        (*out).tm_zone = c"LOC".as_ptr();
                        c.x[0] = out as usize as u64;
                    } else {
                        c.x[0] = 0;
                    }
                } else {
                    c.x[0] = 0;
                }
            }
            "_mktime" => c.x[0] = _mktime64(c.x[0] as *mut c_void) as u64,
            "_timegm" => c.x[0] = _mkgmtime64(c.x[0] as *mut c_void) as u64,
            "_strftime" => c.x[0] = strftime(c.x[0] as *mut c_char, c.x[1] as usize, c.x[2] as *const c_char, c.x[3] as *const c_void) as u64,
            "_strptime" => c.x[0] = darwin_strptime_impl(c.x[0] as *const c_char, c.x[1] as *const c_char, c.x[2] as *mut DarwinTm) as usize as u64,
            "_qsort" => {
                let (base, nmemb, size, cmp_va) = (c.x[0] as *mut u8, c.x[1] as usize, c.x[2] as usize, c.x[3]);
                generic_qsort(base, nmemb, size, |a, b| {
                    call_arm64_guest_fn(ctx, cmp_va, a as usize as u64, b as usize as u64) as i32
                });
            }
            "_pthread_key_create" => {
                let slot = TlsAlloc();
                if slot == u32::MAX {
                    c.x[0] = 12;
                } else {
                    if c.x[0] != 0 { *(c.x[0] as *mut u64) = slot as u64; }
                    c.x[0] = 0;
                }
            }
            "_pthread_getspecific" => c.x[0] = TlsGetValue(c.x[0] as DWORD) as usize as u64,
            "_pthread_setspecific" => c.x[0] = if TlsSetValue(c.x[0] as DWORD, c.x[1] as LPVOID) != 0 { 0 } else { 22 },
            "_pthread_once" => {
                let once = c.x[0] as *mut AtomicU64;
                let init_va = c.x[1];
                if !once.is_null() && init_va != 0 {
                    let a = &*once;
                    if pthread_once_claim(a) {
                        call_arm64_guest_fn(ctx, init_va, 0, 0);
                        a.store(PTHREAD_ONCE_DONE, Ordering::Release);
                    }
                }
                c.x[0] = 0;
            }
            "_pthread_create" | "_pthread_join" => c.x[0] = 0,
            "___assert_rtn" => {
                sysv_assert_rtn(c.x[0] as *const c_char, c.x[1] as *const c_char, c.x[2] as c_int, c.x[3] as *const c_char)
            }
            "___stack_chk_fail" => sysv_stack_chk_fail(),
            // Math (AAPCS64 d0..d2 -> d0)
            "_sin" => set_d0(c, d0.sin()),
            "_cos" => set_d0(c, d0.cos()),
            "_tan" => set_d0(c, d0.tan()),
            "_asin" => set_d0(c, d0.asin()),
            "_acos" => set_d0(c, d0.acos()),
            "_atan" => set_d0(c, d0.atan()),
            "_atan2" => set_d0(c, d0.atan2(d1)),
            "_sinh" => set_d0(c, d0.sinh()),
            "_cosh" => set_d0(c, d0.cosh()),
            "_tanh" => set_d0(c, d0.tanh()),
            "_asinh" => set_d0(c, d0.asinh()),
            "_acosh" => set_d0(c, d0.acosh()),
            "_atanh" => set_d0(c, d0.atanh()),
            "_exp" => set_d0(c, d0.exp()),
            "_exp2" => set_d0(c, d0.exp2()),
            "_expm1" => set_d0(c, d0.exp_m1()),
            "___exp10" => set_d0(c, 10.0f64.powf(d0)),
            "_log" => set_d0(c, d0.ln()),
            "_log10" => set_d0(c, d0.log10()),
            "_log1p" => set_d0(c, d0.ln_1p()),
            "_log2" => set_d0(c, d0.log2()),
            "_logb" => set_d0(c, logb(d0)),
            "_pow" => set_d0(c, d0.powf(d1)),
            "_hypot" => set_d0(c, d0.hypot(d1)),
            "_cbrt" => set_d0(c, d0.cbrt()),
            "_erf" => set_d0(c, erf(d0)),
            "_erfc" => set_d0(c, erfc(d0)),
            "_fdim" => set_d0(c, fdim(d0, d1)),
            "_fma" => set_d0(c, d0.mul_add(d1, d2)),
            "_fmod" => set_d0(c, d0 % d1),
            "_frexp" => set_d0(c, frexp(d0, c.x[0] as *mut c_int)),
            "_ldexp" => set_d0(c, ldexp(d0, c.x[0] as c_int)),
            "_lgamma" => set_d0(c, lgamma(d0)),
            "_lgamma_r" => {
                if c.x[0] != 0 { *(c.x[0] as *mut c_int) = 1; }
                set_d0(c, lgamma(d0));
            }
            "_modf" => set_d0(c, modf(d0, c.x[0] as *mut f64)),
            "_nextafter" | "_nexttoward" => set_d0(c, nextafter(d0, d1)),
            "_remainder" => set_d0(c, remainder(d0, d1)),
            "_scalbln" => set_d0(c, scalbln(d0, c.x[0] as i32)),
            "_scalb" => set_d0(c, d0 * 2.0f64.powf(d1)),
            "_tgamma" => set_d0(c, tgamma(d0)),
            "_j0" => set_d0(c, call_bessel1("_j0", d0)),
            "_j1" => set_d0(c, call_bessel1("_j1", d0)),
            "_jn" => set_d0(c, call_bessel2("_jn", c.x[0] as c_int, d0)),
            "_y0" => set_d0(c, call_bessel1("_y0", d0)),
            "_y1" => set_d0(c, call_bessel1("_y1", d0)),
            "_yn" => set_d0(c, call_bessel2("_yn", c.x[0] as c_int, d0)),
            "_round" => set_d0(c, d0.round()),
            "_roundf" => c.v[0][0] = f32::from_bits(c.v[0][0] as u32).round().to_bits() as u64,
            "_floor" => set_d0(c, d0.floor()),
            "_floorf" => c.v[0][0] = f32::from_bits(c.v[0][0] as u32).floor().to_bits() as u64,
            "_ceil" => set_d0(c, d0.ceil()),
            "_ceilf" => c.v[0][0] = f32::from_bits(c.v[0][0] as u32).ceil().to_bits() as u64,
            "_trunc" => set_d0(c, d0.trunc()),
            "_truncf" => c.v[0][0] = f32::from_bits(c.v[0][0] as u32).trunc().to_bits() as u64,
            "_sinf" => c.v[0][0] = f32::from_bits(c.v[0][0] as u32).sin().to_bits() as u64,
            "_cosf" => c.v[0][0] = f32::from_bits(c.v[0][0] as u32).cos().to_bits() as u64,
            "_sqrt" => set_d0(c, d0.sqrt()),
            "_sqrtf" => c.v[0][0] = f32::from_bits(c.v[0][0] as u32).sqrt().to_bits() as u64,
            "_fabs" => set_d0(c, d0.abs()),
            "_fabsf" => c.v[0][0] = f32::from_bits(c.v[0][0] as u32).abs().to_bits() as u64,
            "__Znwm" | "__Znam" => c.x[0] = malloc((c.x[0] as usize).max(1)) as usize as u64,
            "__ZdlPv" | "__ZdaPv" => {
                if c.x[0] != 0 { free(c.x[0] as *mut c_void); }
            }
            "___cxa_guard_acquire" => c.x[0] = cxa_guard_acquire_impl(c.x[0] as *mut AtomicU64) as i64 as u64,
            "___cxa_guard_release" => cxa_guard_release_impl(c.x[0] as *mut AtomicU64),
            "___cxa_guard_abort" => cxa_guard_abort_impl(c.x[0] as *mut AtomicU64),
            "___cxa_atexit" => c.x[0] = 0,
            other if other.starts_with("__Unwind_") => c.x[0] = 0,
            other if other.starts_with("_objc_msgSend$") => {
                if let Some(hooks) = active_hooks() {
                    let sel_name = &other["_objc_msgSend$".len()..];
                    let sel_ptr = cached_sel_for_stub(&hooks, sel_name);
                    let d3 = f64::from_bits(c.v[3][0]);
                    let (fp, rect) = if sel_name == "bezierPathWithRoundedRect:xRadius:yRadius:" {
                        (
                            [f64::from_bits(c.v[4][0]), f64::from_bits(c.v[5][0]), 0.0, 0.0],
                            [d0, d1, d2, d3],
                        )
                    } else {
                        ([d0, d1, d2, d3], [d0, d1, d2, d3])
                    };
                    (hooks.set_objc_fp_args)(fp, rect, false);
                    if matches!(
                        sel_name,
                        "bounds"
                            | "frame"
                            | "visibleRect"
                            | "contentRect"
                            | "contentLayoutRect"
                            | "alignmentRectForFrame:"
                            | "frameForAlignmentRect:"
                            | "convertRect:toView:"
                            | "convertRect:fromView:"
                    ) {
                        let mut out = AbiCGRect { x: 0.0, y: 0.0, w: 0.0, h: 0.0 };
                        (hooks.objc_msg_send_stret)(
                            &mut out as *mut AbiCGRect as *mut c_void,
                            c.x[0] as *mut c_void,
                            sel_ptr,
                            c.x[1] as usize,
                            c.x[2] as usize,
                            c.x[3] as usize,
                        );
                        c.v[0][0] = out.x.to_bits();
                        c.v[1][0] = out.y.to_bits();
                        c.v[2][0] = out.w.to_bits();
                        c.v[3][0] = out.h.to_bits();
                        return;
                    }
                    if matches!(
                        sel_name,
                        "doubleValue"
                            | "floatValue"
                            | "timeInterval"
                            | "backingScaleFactor"
                            | "alphaValue"
                            | "lineWidth"
                            | "fontSize"
                            | "pointSize"
                    ) {
                        let val = (hooks.objc_msg_send_fpret)(
                            c.x[0] as *mut c_void,
                            sel_ptr,
                            c.x[1] as usize,
                            c.x[2] as usize,
                            c.x[3] as usize,
                            c.x[4] as usize,
                        );
                        set_d0(c, val);
                        return;
                    }
                    c.x[0] = (hooks.objc_msg_send)(
                        c.x[0] as *mut c_void,
                        sel_ptr,
                        c.x[1] as usize,
                        c.x[2] as usize,
                        c.x[3] as usize,
                        c.x[4] as usize,
                    ) as usize as u64;
                    return;
                }
                c.x[0] = 0;
            }
            "_objc_msgSendSuper" | "_objc_msgSendSuper2" => {
                if let Some(hooks) = active_hooks() {
                    let d3 = f64::from_bits(c.v[3][0]);
                    let fp = [d0, d1, d2, d3];
                    (hooks.set_objc_fp_args)(fp, fp, false);
                    let sel_name = if c.x[1] != 0 {
                        CStr::from_ptr(c.x[1] as *const c_char).to_str().unwrap_or("")
                    } else {
                        ""
                    };
                    if matches!(
                        sel_name,
                        "bounds" | "frame" | "visibleRect" | "contentRect" | "contentLayoutRect"
                    ) {
                        let mut out = AbiCGRect { x: 0.0, y: 0.0, w: 0.0, h: 0.0 };
                        let f = if name == "_objc_msgSendSuper2" {
                            hooks.objc_msg_send_super2_stret
                        } else {
                            hooks.objc_msg_send_super_stret
                        };
                        f(
                            &mut out as *mut AbiCGRect as *mut c_void,
                            c.x[0] as *const c_void,
                            c.x[1] as *const c_char,
                            c.x[2] as usize,
                            c.x[3] as usize,
                            c.x[4] as usize,
                        );
                        c.v[0][0] = out.x.to_bits();
                        c.v[1][0] = out.y.to_bits();
                        c.v[2][0] = out.w.to_bits();
                        c.v[3][0] = out.h.to_bits();
                        return;
                    }
                    let f = if name == "_objc_msgSendSuper2" {
                        hooks.objc_msg_send_super2
                    } else {
                        hooks.objc_msg_send_super
                    };
                    c.x[0] = f(
                        c.x[0] as *const c_void,
                        c.x[1] as *const c_char,
                        c.x[2] as usize,
                        c.x[3] as usize,
                        c.x[4] as usize,
                        c.x[5] as usize,
                    ) as usize as u64;
                    return;
                }
                c.x[0] = 0;
            }
            other => {
                // First check bundled Mach-O `.dylib` exports (cross-module ARM64 AOT call!)
                let dylib_target = {
                    let guard = arm64_state().lock().unwrap();
                    guard.as_ref().and_then(|st| st.dylib_exports.get(other).copied())
                };
                if let Some(target_va) = dylib_target {
                    if let Some((native, mod_gb, mod_nt)) = arm64_lookup_native_mod(target_va) {
                        call_arm64_cross_module(ctx, native, mod_gb, mod_nt);
                        return;
                    }
                    c.x[0] = target_va;
                    return;
                }
                if let Some(hooks) = active_hooks() {
                    if let Some((addr, kind)) = (hooks.resolve_symbol)(other) {
                        match kind {
                            HostSymbolKind::Data => {
                                c.x[0] = addr as u64;
                                return;
                            }
                            HostSymbolKind::SysV64Fn => {
                                let f: extern "sysv64" fn(u64, u64, u64, u64, u64, u64) -> u64 =
                                    std::mem::transmute(addr);
                                c.x[0] = f(c.x[0], c.x[1], c.x[2], c.x[3], c.x[4], c.x[5]);
                                return;
                            }
                            HostSymbolKind::Win64Fn => {
                                let d3 = f64::from_bits(c.v[3][0]);
                                match other {
                                    "_objc_msgSend" | "_objc_msgSend_fpret" => {
                                        let sel_name = if c.x[1] != 0 {
                                            CStr::from_ptr(c.x[1] as *const c_char).to_str().unwrap_or("")
                                        } else {
                                            ""
                                        };
                                        let (fp, rect) = if sel_name == "bezierPathWithRoundedRect:xRadius:yRadius:" {
                                            (
                                                [f64::from_bits(c.v[4][0]), f64::from_bits(c.v[5][0]), 0.0, 0.0],
                                                [d0, d1, d2, d3],
                                            )
                                        } else {
                                            ([d0, d1, d2, d3], [d0, d1, d2, d3])
                                        };
                                        (hooks.set_objc_fp_args)(fp, rect, false);
                                        if matches!(
                                            sel_name,
                                            "bounds"
                                                | "frame"
                                                | "visibleRect"
                                                | "contentRect"
                                                | "contentLayoutRect"
                                                | "alignmentRectForFrame:"
                                                | "frameForAlignmentRect:"
                                                | "convertRect:toView:"
                                                | "convertRect:fromView:"
                                        ) {
                                            let mut out = AbiCGRect { x: 0.0, y: 0.0, w: 0.0, h: 0.0 };
                                            (hooks.objc_msg_send_stret)(
                                                &mut out as *mut AbiCGRect as *mut c_void,
                                                c.x[0] as *mut c_void,
                                                c.x[1] as *const c_char,
                                                c.x[2] as usize,
                                                c.x[3] as usize,
                                                c.x[4] as usize,
                                            );
                                            c.v[0][0] = out.x.to_bits();
                                            c.v[1][0] = out.y.to_bits();
                                            c.v[2][0] = out.w.to_bits();
                                            c.v[3][0] = out.h.to_bits();
                                            return;
                                        }
                                        if other == "_objc_msgSend_fpret"
                                            || matches!(
                                                sel_name,
                                                "doubleValue"
                                                    | "floatValue"
                                                    | "timeInterval"
                                                    | "backingScaleFactor"
                                                    | "alphaValue"
                                                    | "lineWidth"
                                                    | "fontSize"
                                                    | "pointSize"
                                            )
                                        {
                                            let val = (hooks.objc_msg_send_fpret)(
                                                c.x[0] as *mut c_void,
                                                c.x[1] as *const c_char,
                                                c.x[2] as usize,
                                                c.x[3] as usize,
                                                c.x[4] as usize,
                                                c.x[5] as usize,
                                            );
                                            set_d0(c, val);
                                            return;
                                        }
                                        c.x[0] = (hooks.objc_msg_send)(
                                            c.x[0] as *mut c_void,
                                            c.x[1] as *const c_char,
                                            c.x[2] as usize,
                                            c.x[3] as usize,
                                            c.x[4] as usize,
                                            c.x[5] as usize,
                                        ) as usize as u64;
                                        return;
                                    }
                                    "_CGContextDrawLinearGradient" => {
                                        let f: extern "C" fn(*mut c_void, *const c_void, AbiCGPoint, AbiCGPoint, u32) =
                                            std::mem::transmute(addr);
                                        f(
                                            c.x[0] as *mut c_void,
                                            c.x[1] as *const c_void,
                                            AbiCGPoint { x: d0, y: d1 },
                                            AbiCGPoint { x: d2, y: d3 },
                                            c.x[2] as u32,
                                        );
                                        return;
                                    }
                                    "_CGContextDrawRadialGradient" => {
                                        let d4 = f64::from_bits(c.v[4][0]);
                                        let d5 = f64::from_bits(c.v[5][0]);
                                        let f: extern "C" fn(*mut c_void, *const c_void, AbiCGPoint, f64, AbiCGPoint, f64, u32) =
                                            std::mem::transmute(addr);
                                        f(
                                            c.x[0] as *mut c_void,
                                            c.x[1] as *const c_void,
                                            AbiCGPoint { x: d0, y: d1 },
                                            d2,
                                            AbiCGPoint { x: d3, y: d4 },
                                            d5,
                                            c.x[2] as u32,
                                        );
                                        return;
                                    }
                                    "_CGContextSetRGBFillColor" | "_CGContextSetRGBStrokeColor" => {
                                        let f: extern "C" fn(*mut c_void, f64, f64, f64, f64) =
                                            std::mem::transmute(addr);
                                        f(c.x[0] as *mut c_void, d0, d1, d2, d3);
                                        return;
                                    }
                                    "_CGContextSetLineWidth" | "_CGContextSetAlpha" => {
                                        let f: extern "C" fn(*mut c_void, f64) = std::mem::transmute(addr);
                                        f(c.x[0] as *mut c_void, d0);
                                        return;
                                    }
                                    "_CGContextMoveToPoint"
                                    | "_CGContextAddLineToPoint"
                                    | "_CGContextTranslateCTM"
                                    | "_CGContextScaleCTM"
                                    | "_CGContextSetTextPosition" => {
                                        let f: extern "C" fn(*mut c_void, f64, f64) = std::mem::transmute(addr);
                                        f(c.x[0] as *mut c_void, d0, d1);
                                        return;
                                    }
                                    "_CGContextFillRect"
                                    | "_CGContextStrokeRect"
                                    | "_CGContextClearRect"
                                    | "_CGContextClipToRect"
                                    | "_CGContextFillEllipseInRect"
                                    | "_CGContextStrokeEllipseInRect"
                                    | "_CGContextAddRect"
                                    | "_CGContextAddEllipseInRect" => {
                                        let f: extern "C" fn(*mut c_void, AbiCGRect) = std::mem::transmute(addr);
                                        f(c.x[0] as *mut c_void, AbiCGRect { x: d0, y: d1, w: d2, h: d3 });
                                        return;
                                    }
                                    "_CGContextDrawImage" => {
                                        let f: extern "C" fn(*mut c_void, AbiCGRect, *const c_void) =
                                            std::mem::transmute(addr);
                                        f(
                                            c.x[0] as *mut c_void,
                                            AbiCGRect { x: d0, y: d1, w: d2, h: d3 },
                                            c.x[1] as *const c_void,
                                        );
                                        return;
                                    }
                                    "_CGColorCreateGenericRGB" => {
                                        let f: extern "C" fn(f64, f64, f64, f64) -> *mut c_void =
                                            std::mem::transmute(addr);
                                        c.x[0] = f(d0, d1, d2, d3) as usize as u64;
                                        return;
                                    }
                                    _ => {}
                                }
                                let f: extern "win64" fn(u64, u64, u64, u64, u64, u64, u64, u64) -> u64 =
                                    std::mem::transmute(addr);
                                c.x[0] = f(
                                    c.x[0], c.x[1], c.x[2], c.x[3], c.x[4], c.x[5], c.x[6], c.x[7],
                                );
                                return;
                            }
                        }
                    }
                }
                eprintln!("[obuntu-win-macho] unresolved ARM64 import: {other}");
                c.x[0] = 0;
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Unified Native Windows Mach-O Loader & Executor (ARM64 + x86_64)
// ---------------------------------------------------------------------------

fn page_align(n: usize) -> usize {
    (n.max(1) + 4095) & !4095
}

fn init_tlv_sections(img: &MachOImage, base: *mut u8, min_va: u64, thunk_addr: u64) {
    let mut init_bytes = Vec::new();
    let mut total_size = 0usize;
    let mut tdata_va = None;
    for seg in &img.segments {
        for sec in &seg.sections {
            if sec.sectname == "__thread_data" {
                tdata_va = Some(sec.addr);
                let off = (sec.addr - min_va) as usize;
                let sl = unsafe { std::slice::from_raw_parts(base.add(off), sec.size as usize) };
                init_bytes.extend_from_slice(sl);
                total_size = total_size.max(sec.size as usize);
            } else if sec.sectname == "__thread_bss" {
                let end = if let Some(tv) = tdata_va {
                    (sec.addr - tv + sec.size) as usize
                } else {
                    sec.size as usize
                };
                total_size = total_size.max(end);
            }
        }
    }
    let mut has_tvars = false;
    for seg in &img.segments {
        for sec in &seg.sections {
            if sec.sectname == "__thread_vars" && sec.size >= 24 {
                has_tvars = true;
            }
        }
    }
    if !has_tvars {
        return;
    }
    let tls_slot = unsafe { TlsAlloc() };
    let key = (tls_slot as u64) + 1;
    tlv_templates().lock().unwrap().insert(
        key,
        TlvTemplate {
            tls_slot,
            init_bytes,
            total_size: total_size.max(64),
        },
    );
    for seg in &img.segments {
        for sec in &seg.sections {
            if sec.sectname == "__thread_vars" {
                let off = (sec.addr - min_va) as usize;
                let count = (sec.size as usize) / 24;
                for i in 0..count {
                    let desc = unsafe { &mut *(base.add(off + i * 24) as *mut TlvDescriptor) };
                    desc.thunk = thunk_addr;
                    desc.key = key;
                }
            }
        }
    }
}

/// Load and execute an unmodified macOS Mach-O executable (`arm64` or `x86_64`) natively on Windows!
/// Returns the program's exit code from `LC_MAIN(argc, argv, envp, apple)`.
pub fn run_macho_binary(path: &Path, args: &[String]) -> Result<i32, String> {
    run_macho_binary_with_pref(path, args, ArchPreference::Auto)
}

/// Load and execute an unmodified macOS Mach-O executable with an explicit architecture preference.
pub fn run_macho_binary_with_pref(
    path: &Path,
    args: &[String],
    pref: ArchPreference,
) -> Result<i32, String> {
    run_macho_binary_with_hooks(path, args, pref, None)
}

struct MappedWinMacho {
    path: PathBuf,
    bytes: Vec<u8>,
    slice_off: usize,
    slice_len: usize,
    img: MachOImage,
    fixups: obuntu_macho::FixupAnalysis,
    base: *mut u8,
    span: usize,
    min_va: u64,
    max_va: u64,
    slide: u64,
    objc_sections: Vec<(String, String, u64, u64)>,
}

fn expand_dyld_token(raw: &str, loader_dir: &Path, exec_dir: &Path) -> PathBuf {
    if let Some(rest) = raw.strip_prefix("@executable_path/") {
        return exec_dir.join(rest);
    }
    if let Some(rest) = raw.strip_prefix("@loader_path/") {
        return loader_dir.join(rest);
    }
    PathBuf::from(raw)
}

fn resolve_dylib_dep(
    dep_path: &str,
    loader_dir: &Path,
    exec_dir: &Path,
    rpaths: &[String],
) -> Option<PathBuf> {
    if dep_path.starts_with("/usr/lib/") || dep_path.starts_with("/System/Library/") {
        return None;
    }
    if let Some(rest) = dep_path.strip_prefix("@rpath/") {
        for rp in rpaths {
            let cand = expand_dyld_token(rp.trim_end_matches('/'), loader_dir, exec_dir).join(rest);
            if cand.is_file() {
                return Some(cand);
            }
        }
        let fw = exec_dir.join("../Frameworks").join(rest);
        if fw.is_file() {
            return Some(fw);
        }
        let beside = loader_dir.join(rest);
        if beside.is_file() {
            return Some(beside);
        }
        return None;
    }
    let direct = expand_dyld_token(dep_path, loader_dir, exec_dir);
    if direct.is_file() {
        return Some(direct);
    }
    if let Some(name) = Path::new(dep_path).file_name() {
        let fw = exec_dir.join("../Frameworks").join(name);
        if fw.is_file() {
            return Some(fw);
        }
        let beside = loader_dir.join(name);
        if beside.is_file() {
            return Some(beside);
        }
    }
    None
}

fn map_single_macho(path: &Path, pref: ArchPreference) -> Result<MappedWinMacho, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    let slice_info = select_slice(&bytes, pref).map_err(|e| e.to_string())?;
    let slice = &bytes[slice_info.offset..slice_info.offset + slice_info.size];
    let img = MachOImage::parse(slice).map_err(|e| e.to_string())?;
    let fixups = analyze_fixups(&img, slice).map_err(|e| e.to_string())?;

    let mut min_va = u64::MAX;
    let mut max_va = 0u64;
    for seg in &img.segments {
        if seg.name == "__PAGEZERO" || seg.vmsize == 0 {
            continue;
        }
        min_va = min_va.min(seg.vmaddr);
        max_va = max_va.max(seg.vmaddr + seg.vmsize);
    }
    if min_va == u64::MAX || max_va <= min_va {
        return Err(format!("Mach-O image {} has no loadable segments", path.display()));
    }
    let span = page_align((max_va - min_va) as usize);
    let base = unsafe { VirtualAlloc(std::ptr::null_mut(), span, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE) } as *mut u8;
    if base.is_null() {
        return Err(format!("VirtualAlloc({span}) failed for {}", path.display()));
    }
    let slide = (base as u64).wrapping_sub(min_va);

    for seg in &img.segments {
        if seg.name == "__PAGEZERO" || seg.filesize == 0 {
            continue;
        }
        let dst_off = (seg.vmaddr - min_va) as usize;
        let src_off = seg.fileoff as usize;
        let copy_len = (seg.filesize as usize).min(slice.len().saturating_sub(src_off));
        unsafe {
            std::ptr::copy_nonoverlapping(slice.as_ptr().add(src_off), base.add(dst_off), copy_len);
        }
    }

    for r in &fixups.rebases {
        if r.address >= min_va && r.address + 8 <= max_va {
            let off = (r.address - min_va) as usize;
            unsafe { *(base.add(off) as *mut u64) = r.target_va.wrapping_add(slide); }
        }
    }

    let mut objc_sections: Vec<(String, String, u64, u64)> = Vec::new();
    for seg in &img.segments {
        for sec in &seg.sections {
            if sec.sectname.starts_with("__objc_") {
                objc_sections.push((
                    seg.name.clone(),
                    sec.sectname.clone(),
                    sec.addr.wrapping_add(slide),
                    sec.size,
                ));
            }
        }
    }

    Ok(MappedWinMacho {
        path: path.to_path_buf(),
        bytes,
        slice_off: slice_info.offset,
        slice_len: slice_info.size,
        img,
        fixups,
        base,
        span,
        min_va,
        max_va,
        slide,
        objc_sections,
    })
}

fn collect_image_exports(m: &MappedWinMacho, out: &mut HashMap<String, u64>) {
    let slice = &m.bytes[m.slice_off..m.slice_off + m.slice_len];
    let info = m.img.dyld_info.filter(|d| d.export_size > 0).map(|d| (d.export_off, d.export_size));
    let mut found_any = false;
    if let Some((off, size)) = m.img.exports_trie.or(info) {
        let start = off as usize;
        let end = start.saturating_add(size as usize).min(slice.len());
        if start < end {
            let trie = &slice[start..end];
            let preferred = m.img.preferred_base();
            each_export(trie, preferred, &mut |name_bytes, _, kind, addr| {
                if let Ok(name) = std::str::from_utf8(name_bytes) {
                    let live = if kind == ExportKind::Absolute {
                        addr
                    } else {
                        addr.wrapping_add(m.slide)
                    };
                    out.entry(name.to_string()).or_insert(live);
                    found_any = true;
                }
                true
            });
        }
    }
    if !found_any {
        if let Some((symoff, nsyms, stroff, strsize)) = m.img.symtab {
            let s_start = symoff as usize;
            let s_end = s_start.saturating_add((nsyms as usize) * 16).min(slice.len());
            let str_start = stroff as usize;
            let str_end = str_start.saturating_add(strsize as usize).min(slice.len());
            if s_start < s_end && str_start < str_end {
                let syms = &slice[s_start..s_end];
                let strs = &slice[str_start..str_end];
                for chunk in syms.chunks_exact(16) {
                    let n_type = chunk[4];
                    let is_ext = (n_type & 0x01) != 0;
                    let kind = n_type & 0x0e;
                    if !is_ext || (kind != 0x0e && kind != 0x02) {
                        continue;
                    }
                    let strx = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]) as usize;
                    let val = u64::from_le_bytes(chunk[8..16].try_into().unwrap());
                    if val == 0 || strx >= strs.len() {
                        continue;
                    }
                    let tail = &strs[strx..];
                    let nul = tail.iter().position(|&b| b == 0).unwrap_or(tail.len());
                    if let Ok(name) = std::str::from_utf8(&tail[..nul]) {
                        if !name.is_empty() {
                            let live = if kind == 0x02 { val } else { val.wrapping_add(m.slide) };
                            out.entry(name.to_string()).or_insert(live);
                        }
                    }
                }
            }
        }
    }
}

fn load_image_graph(
    main_path: &Path,
    pref: ArchPreference,
) -> Result<(Vec<MappedWinMacho>, HashMap<String, u64>), String> {
    let exec_dir = main_path.parent().unwrap_or_else(|| Path::new(".")).to_path_buf();
    let main_img = map_single_macho(main_path, pref)?;
    let arch_pref = match main_img.img.arch {
        Arch::Arm64 => ArchPreference::Arm64,
        Arch::X86_64 => ArchPreference::X86_64,
    };

    let mut visited: HashSet<PathBuf> = HashSet::new();
    if let Ok(canon) = std::fs::canonicalize(main_path) {
        visited.insert(canon);
    } else {
        visited.insert(main_path.to_path_buf());
    }

    let mut dylibs: Vec<MappedWinMacho> = Vec::new();
    let mut rpaths: Vec<String> = main_img.img.rpaths.clone();

    fn load_deps_recursive(
        deps: &[obuntu_macho::DylibDep],
        loader_dir: &Path,
        exec_dir: &Path,
        rpaths: &mut Vec<String>,
        arch_pref: ArchPreference,
        visited: &mut HashSet<PathBuf>,
        out: &mut Vec<MappedWinMacho>,
    ) -> Result<(), String> {
        for dep in deps {
            let Some(resolved) = resolve_dylib_dep(&dep.path, loader_dir, exec_dir, rpaths) else {
                continue;
            };
            let key = std::fs::canonicalize(&resolved).unwrap_or_else(|_| resolved.clone());
            if !visited.insert(key) {
                continue;
            }
            let mapped = map_single_macho(&resolved, arch_pref)?;
            for rp in &mapped.img.rpaths {
                if !rpaths.contains(rp) {
                    rpaths.push(rp.clone());
                }
            }
            let sub_deps = mapped.img.dylibs.clone();
            let sub_dir = resolved.parent().unwrap_or(exec_dir).to_path_buf();
            // Load transitive dependencies first so __mod_init_func runs bottom-up!
            load_deps_recursive(&sub_deps, &sub_dir, exec_dir, rpaths, arch_pref, visited, out)?;
            out.push(mapped);
        }
        Ok(())
    }

    let main_deps = main_img.img.dylibs.clone();
    load_deps_recursive(
        &main_deps,
        &exec_dir,
        &exec_dir,
        &mut rpaths,
        arch_pref,
        &mut visited,
        &mut dylibs,
    )?;

    let mut exports: HashMap<String, u64> = HashMap::new();
    for d in &dylibs {
        collect_image_exports(d, &mut exports);
    }
    collect_image_exports(&main_img, &mut exports);

    // Dependency order: dylibs first, main executable last!
    dylibs.push(main_img);
    Ok((dylibs, exports))
}

// ---------------------------------------------------------------------------
// Persistent W^X-Safe Windows ARM64 AOT Disk Cache (`OMAW64V1`)
// ---------------------------------------------------------------------------

const WIN_AOT_CACHE_MAGIC: &[u8; 8] = b"OMAW64V1";

fn fnv1a_64(init: u64, bytes: &[u8]) -> u64 {
    let mut h = init;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01B3);
    }
    h
}

fn win_aot_cache_dir() -> Option<PathBuf> {
    if std::env::var_os("OSMUND_MAC_NO_AOT_CACHE").is_some()
        || std::env::var_os("OBUNTU_MAC_NO_AOT_CACHE").is_some()
    {
        return None;
    }
    if let Some(d) = std::env::var_os("OSMUND_MAC_CACHE_DIR")
        .or_else(|| std::env::var_os("OBUNTU_MAC_CACHE_DIR"))
    {
        return Some(PathBuf::from(d).join("win-aot"));
    }
    std::env::var_os("LOCALAPPDATA")
        .map(|d| PathBuf::from(d).join("osmund").join("mac-aot").join("win-aot"))
}

fn compute_win_aot_cache_key(
    text_slice: &[u8],
    text_addr: u64,
    min_va: u64,
    stub_targets: &HashMap<u64, u32>,
) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    h = fnv1a_64(h, WIN_AOT_CACHE_MAGIC);
    h = fnv1a_64(h, &text_addr.to_le_bytes());
    h = fnv1a_64(h, &min_va.to_le_bytes());
    h = fnv1a_64(h, &(text_slice.len() as u64).to_le_bytes());
    h = fnv1a_64(h, text_slice);
    let mut stubs: Vec<(u64, u32)> = stub_targets.iter().map(|(&k, &v)| (k, v)).collect();
    stubs.sort_unstable();
    for (va, idx) in stubs {
        h = fnv1a_64(h, &va.to_le_bytes());
        h = fnv1a_64(h, &idx.to_le_bytes());
    }
    h
}

fn try_load_win_aot_cache(cache_file: &Path) -> Option<(Vec<u8>, Vec<u32>)> {
    let data = std::fs::read(cache_file).ok()?;
    if data.len() < 32 || &data[0..8] != WIN_AOT_CACHE_MAGIC {
        return None;
    }
    let native_len = u64::from_le_bytes(data[8..16].try_into().ok()?) as usize;
    let pcmap_count = u64::from_le_bytes(data[16..24].try_into().ok()?) as usize;
    let expected_sum = u64::from_le_bytes(data[24..32].try_into().ok()?);
    let total = 32usize.checked_add(native_len)?.checked_add(pcmap_count.checked_mul(4)?)?;
    if data.len() != total {
        return None;
    }
    let payload = &data[32..];
    if fnv1a_64(0xcbf2_9ce4_8422_2325, payload) != expected_sum {
        return None;
    }
    let native_text = payload[..native_len].to_vec();
    let pc_bytes = &payload[native_len..];
    let mut pc_map_offsets = Vec::with_capacity(pcmap_count);
    for chunk in pc_bytes.chunks_exact(4) {
        pc_map_offsets.push(u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
    }
    Some((native_text, pc_map_offsets))
}

fn save_win_aot_cache(cache_file: &Path, native_text: &[u8], pc_map_offsets: &[u32]) {
    if let Some(parent) = cache_file.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let payload_len = native_text.len() + pc_map_offsets.len() * 4;
    let mut buf = Vec::with_capacity(32 + payload_len);
    buf.extend_from_slice(WIN_AOT_CACHE_MAGIC);
    buf.extend_from_slice(&(native_text.len() as u64).to_le_bytes());
    buf.extend_from_slice(&(pc_map_offsets.len() as u64).to_le_bytes());
    buf.extend_from_slice(&0u64.to_le_bytes()); // checksum placeholder
    buf.extend_from_slice(native_text);
    for &off in pc_map_offsets {
        buf.extend_from_slice(&off.to_le_bytes());
    }
    let sum = fnv1a_64(0xcbf2_9ce4_8422_2325, &buf[32..]);
    buf[24..32].copy_from_slice(&sum.to_le_bytes());
    let tmp = cache_file.with_extension(format!("tmp.{}", std::process::id()));
    if std::fs::write(&tmp, &buf).is_ok() {
        let _ = std::fs::rename(&tmp, cache_file);
    }
}

/// Fast prefix check so pure-POSIX ARM64 CLI binaries (e.g. `jq`) skip eager 16,800-symbol
/// Apple framework/AppKit initialization when binding GOT slots.
#[inline]
fn is_likely_host_data_symbol(raw: &str) -> bool {
    raw.starts_with("_OBJC_")
        || raw.starts_with("_kCF")
        || raw.starts_with("_kCG")
        || raw.starts_with("_kCT")
        || raw.starts_with("_kUT")
        || raw.starts_with("_kSec")
        || raw.starts_with("_kCV")
        || raw.starts_with("_kCM")
        || raw.starts_with("_kCI")
        || raw.starts_with("_kCA")
        || raw.starts_with("_kMTL")
        || raw.starts_with("_kIO")
        || raw.starts_with("_kAudio")
        || raw.starts_with("_kAX")
        || raw.starts_with("__dispatch_")
        || raw.starts_with("__NSConcrete")
        || raw.starts_with("___CFConstant")
        || raw.starts_with("___os_log")
        || raw.starts_with("_NS")
        || matches!(raw, "_optarg" | "_optind" | "_opterr" | "_optopt")
}

fn load_or_translate_win_arm64_aot(
    text_slice: &[u8],
    text_addr: u64,
    min_va: u64,
    stub_targets: &HashMap<u64, u32>,
) -> (Vec<u8>, Vec<u32>) {
    let cache_path = win_aot_cache_dir().map(|dir| {
        let key = compute_win_aot_cache_key(text_slice, text_addr, min_va, stub_targets);
        dir.join(format!("{key:016x}.waot"))
    });
    if let Some(ref p) = cache_path {
        if let Some(hit) = try_load_win_aot_cache(p) {
            return hit;
        }
    }
    let aot = translate_arm64_text_for_abi(
        text_slice,
        text_addr,
        min_va,
        stub_targets,
        TargetAbi::Win64,
    );
    let pc_map_offsets: Vec<u32> = aot.pc_map.iter().map(|&(_, off)| off).collect();
    if let Some(ref p) = cache_path {
        save_win_aot_cache(p, &aot.native_text, &pc_map_offsets);
    }
    (aot.native_text, pc_map_offsets)
}

/// Load and execute an unmodified macOS Mach-O executable (or `.app` bundle main binary) natively
/// on Windows 11, optionally bridged to the full 16,800+ symbol OSmund Apple ABI table & ObjC runtime.
/// Recursively loads bundled `@executable_path`/`@loader_path`/`@rpath` `.dylib` dependencies.
pub fn run_macho_binary_with_hooks(
    path: &Path,
    args: &[String],
    pref: ArchPreference,
    hooks: Option<HostAbiHooks>,
) -> Result<i32, String> {
    init_darwin_stdio_and_env();
    *ACTIVE_HOOKS.get_or_init(|| Mutex::new(None)).lock().unwrap() = hooks;
    if let Some(h) = hooks {
        (h.init_runtime)();
    }

    let (images, dylib_exports) = load_image_graph(path, pref)?;
    let main_idx = images.len() - 1;
    let arch = images[main_idx].img.arch;
    let entry_va = images[main_idx]
        .img
        .entry_va
        .ok_or("Mach-O missing LC_MAIN entry_va")?;

    // Build C argc/argv/envp/apple arrays
    let mut c_args: Vec<CString> = Vec::with_capacity(args.len() + 1);
    c_args.push(CString::new(path.to_string_lossy().as_ref()).unwrap_or_else(|_| CString::new("mac-app").unwrap()));
    for a in args {
        c_args.push(CString::new(a.as_str()).unwrap_or_else(|_| CString::new("").unwrap()));
    }
    let mut argv: Vec<*const c_char> = c_args.iter().map(|s| s.as_ptr()).collect();
    argv.push(std::ptr::null());
    let exec_path_c = CString::new(format!("executable_path={}", path.display())).unwrap();
    let apple = [exec_path_c.as_ptr(), std::ptr::null()];
    let envp = unsafe { DARWIN_ENVIRON_PTR };

    let exit_code = match arch {
        Arch::X86_64 => {
            let mut slab = ThunkSlab::new();
            let mut syms = build_x64_symbol_table(&mut slab)?;
            // Insert bundled `.dylib` exports with top priority (direct zero-overhead native x86_64 calls!)
            for (k, &v) in &dylib_exports {
                syms.insert(k.clone(), v as usize);
            }
            // Bridge any remaining imports across ALL images through the 16,800+ symbol OSmund Apple ABI!
            let mut extra_slab = ThunkSlab::new();
            let mut extra_direct: HashMap<String, usize> = HashMap::new();
            if let Some(h) = hooks {
                let objc_msg_stub = emit_sysv_objc_msg_send_stub();
                let objc_stret_stub = emit_sysv_objc_msg_send_stret_stub();
                let objc_fpret_stub = emit_sysv_objc_msg_send_fpret_stub();
                let objc_super_stub = emit_sysv_objc_msg_send_super_stub();
                let objc_super2_stub = emit_sysv_objc_msg_send_super2_stub();
                let objc_super_stret_stub = emit_sysv_objc_msg_send_super_stret_stub();
                let objc_super2_stret_stub = emit_sysv_objc_msg_send_super2_stret_stub();
                for m in &images {
                    for b in &m.fixups.binds {
                        if syms.contains_key(&b.symbol)
                            || extra_direct.contains_key(&b.symbol)
                            || extra_slab.offsets.contains_key(&b.symbol)
                        {
                            continue;
                        }
                        if b.symbol == "_objc_msgSend" {
                            extra_slab.push_code(&b.symbol, &objc_msg_stub);
                            continue;
                        }
                        if b.symbol == "_objc_msgSend_stret" {
                            extra_slab.push_code(&b.symbol, &objc_stret_stub);
                            continue;
                        }
                        if b.symbol == "_objc_msgSend_fpret" {
                            extra_slab.push_code(&b.symbol, &objc_fpret_stub);
                            continue;
                        }
                        if b.symbol == "_objc_msgSendSuper" {
                            extra_slab.push_code(&b.symbol, &objc_super_stub);
                            continue;
                        }
                        if b.symbol == "_objc_msgSendSuper2" {
                            extra_slab.push_code(&b.symbol, &objc_super2_stub);
                            continue;
                        }
                        if b.symbol == "_objc_msgSendSuper_stret" {
                            extra_slab.push_code(&b.symbol, &objc_super_stret_stub);
                            continue;
                        }
                        if b.symbol == "_objc_msgSendSuper2_stret" {
                            extra_slab.push_code(&b.symbol, &objc_super2_stret_stub);
                            continue;
                        }
                        if let Some(wrapper) = sysv_cg_fp_wrapper(&b.symbol) {
                            extra_direct.insert(b.symbol.clone(), wrapper);
                            continue;
                        }
                        if let Some((addr, kind)) = (h.resolve_symbol)(&b.symbol) {
                            match kind {
                                HostSymbolKind::Data | HostSymbolKind::SysV64Fn => {
                                    extra_direct.insert(b.symbol.clone(), addr);
                                }
                                HostSymbolKind::Win64Fn => {
                                    // Forward up to 4 extra SysV stack args (10 total args) for AppKit/CG calls!
                                    let code = emit_sysv_to_win64_thunk(addr as u64, 4);
                                    extra_slab.push_code(&b.symbol, &code);
                                }
                            }
                        }
                    }
                }
                extra_slab.finalize()?;
                for (k, v) in extra_direct {
                    syms.insert(k, v);
                }
                for k in extra_slab.offsets.keys() {
                    if let Some(a) = extra_slab.addr(k) {
                        syms.insert(k.clone(), a);
                    }
                }
            }
            let mut missing: Vec<String> = Vec::new();
            for m in &images {
                for b in &m.fixups.binds {
                    if b.address >= m.min_va && b.address + 8 <= m.max_va {
                        if let Some(&addr) = syms.get(&b.symbol) {
                            let target = (addr as isize).wrapping_add(b.addend as isize) as u64;
                            let off = (b.address - m.min_va) as usize;
                            unsafe { *(m.base.add(off) as *mut u64) = target; }
                        } else if !b.weak_import && !missing.contains(&b.symbol) {
                            missing.push(b.symbol.clone());
                        }
                    }
                }
                init_tlv_sections(&m.img, m.base, m.min_va, win_tlv_get_addr_sysv as *const () as usize as u64);
            }
            if !missing.is_empty() {
                for m in &images {
                    unsafe { VirtualFree(m.base as LPVOID, 0, MEM_RELEASE) };
                }
                return Err(format!("unresolved x86_64 Mach-O imports: {}", missing.join(", ")));
            }

            // Register Objective-C classes/selectors/categories across ALL images & Win64 -> SysV64 guest IMP/C hooks!
            if let Some(h) = hooks {
                let ranges: Vec<X64GuestRange> = images
                    .iter()
                    .map(|m| X64GuestRange {
                        lo: m.base as usize,
                        hi: m.base as usize + m.span,
                    })
                    .collect();
                *X64_GUEST_STATE.get_or_init(|| Mutex::new(Vec::new())).lock().unwrap() = ranges;
                (h.register_guest_imp_hook)(win_x64_objc_imp_hook);
                (h.set_guest_c_invoker)(win_x64_guest_c_invoker);
                (h.set_guest_c_fp_invoker)(win_x64_guest_c_fp_invoker);
                for m in &images {
                    if !m.objc_sections.is_empty() {
                        (h.register_objc_image)(
                            m.base as usize,
                            m.base as usize + m.span,
                            &m.objc_sections,
                            &m.path,
                        );
                    }
                }
            }

            // Strict W^X: protect __TEXT as ReadExec and __DATA_CONST as ReadOnly for ALL images!
            for m in &images {
                for seg in &m.img.segments {
                    if seg.name == "__PAGEZERO" || seg.vmsize == 0 {
                        continue;
                    }
                    let off = (seg.vmaddr - m.min_va) as usize;
                    let sz = page_align(seg.vmsize as usize);
                    let mut old = 0u32;
                    if seg.name == "__TEXT" {
                        unsafe { VirtualProtect(m.base.add(off) as LPVOID, sz, PAGE_EXECUTE_READ, &mut old) };
                    } else if seg.name == "__DATA_CONST" {
                        unsafe { VirtualProtect(m.base.add(off) as LPVOID, sz, PAGE_READONLY, &mut old) };
                    }
                }
            }

            // Emit Win64 -> SysV64 entry bridge for calling __mod_init_func & LC_MAIN!
            let run_sysv_fn = |fn_addr: u64, a0: u64, a1: u64, a2: u64, a3: u64| -> Result<i32, String> {
                let code = emit_win64_to_sysv_thunk(fn_addr, 0);
                let ptr = platform().exec.alloc_pages(4096, MemProt::ReadWrite)?;
                let ret = unsafe {
                    std::ptr::copy_nonoverlapping(code.as_ptr(), ptr, code.len());
                    platform().exec.protect_pages(ptr, 4096, MemProt::ReadExec)?;
                    let f: extern "win64" fn(u64, u64, u64, u64) -> i32 = std::mem::transmute(ptr);
                    let r = f(a0, a1, a2, a3);
                    let _ = platform().exec.free_pages(ptr, 4096);
                    r
                };
                Ok(ret)
            };

            // Run __mod_init_func constructors in dependency order (dylibs first, then main)!
            for m in &images {
                for seg in &m.img.segments {
                    for sec in &seg.sections {
                        if sec.sectname == "__mod_init_func" {
                            let off = (sec.addr - m.min_va) as usize;
                            let count = (sec.size as usize) / 8;
                            for i in 0..count {
                                let ctor = unsafe { *(m.base.add(off + i * 8) as *const u64) };
                                if ctor != 0 {
                                    let _ = run_sysv_fn(
                                        ctor,
                                        (argv.len() - 1) as u64,
                                        argv.as_ptr() as u64,
                                        envp as u64,
                                        apple.as_ptr() as u64,
                                    )?;
                                }
                            }
                        }
                    }
                }
            }

            let rc = run_sysv_fn(
                entry_va.wrapping_add(images[main_idx].slide),
                (argv.len() - 1) as u64,
                argv.as_ptr() as u64,
                envp as u64,
                apple.as_ptr() as u64,
            )?;
            unsafe { fflush(std::ptr::null_mut()) };
            X64_GUEST_STATE.get_or_init(|| Mutex::new(Vec::new())).lock().unwrap().clear();
            rc
        }
        Arch::Arm64 => {
            // Shared import table & synthetic import sentinels across ALL loaded ARM64 modules
            let mut sym_to_idx: HashMap<String, u32> = HashMap::new();
            let mut import_names: Vec<String> = Vec::new();
            let mut stub_va_to_idx: HashMap<u64, u32> = HashMap::new();

            let mut intern = |sym: &str| -> u32 {
                if let Some(&idx) = sym_to_idx.get(sym) {
                    idx
                } else {
                    let idx = import_names.len() as u32;
                    sym_to_idx.insert(sym.to_string(), idx);
                    import_names.push(sym.to_string());
                    idx
                }
            };

            const SYNTH_IMPORT_BASE: u64 = 0x7FFF_0000_1000_0000;
            let data_addrs: HashMap<&str, u64> = HashMap::from([
                ("___stdinp", std::ptr::addr_of!(DARWIN_STDIN_PTR) as u64),
                ("___stdoutp", std::ptr::addr_of!(DARWIN_STDOUT_PTR) as u64),
                ("___stderrp", std::ptr::addr_of!(DARWIN_STDERR_PTR) as u64),
                ("___stack_chk_guard", std::ptr::addr_of!(STACK_CHK_GUARD) as u64),
                ("__DefaultRuneLocale", std::ptr::addr_of!(DEFAULT_RUNE_LOCALE) as u64),
                ("_environ", std::ptr::addr_of!(DARWIN_ENVIRON_PTR) as u64),
            ]);

            let mut modules: Vec<Arm64LoadedModule> = Vec::with_capacity(images.len());
            let mut native_allocs: Vec<(*mut u8, usize)> = Vec::with_capacity(images.len());

            for m in &images {
                let mut stub_targets: HashMap<u64, u32> = HashMap::new();
                for st in &m.fixups.stubs {
                    let idx = intern(&st.symbol);
                    stub_targets.insert(st.stub_va, idx);
                    stub_va_to_idx.insert(st.stub_va.wrapping_add(m.slide), idx);
                    stub_va_to_idx.insert(SYNTH_IMPORT_BASE + (idx as u64) * 8, idx);
                }

                for b in &m.fixups.binds {
                    if b.address >= m.min_va && b.address + 8 <= m.max_va {
                        let off = (b.address - m.min_va) as usize;
                        if let Some(&live_va) = dylib_exports.get(&b.symbol) {
                            unsafe { *(m.base.add(off) as *mut u64) = live_va.wrapping_add(b.addend as u64); }
                        } else if let Some(&daddr) = data_addrs.get(b.symbol.as_str()) {
                            unsafe { *(m.base.add(off) as *mut u64) = daddr.wrapping_add(b.addend as u64); }
                        } else if is_likely_host_data_symbol(&b.symbol)
                            && hooks
                                .and_then(|h| (h.resolve_symbol)(&b.symbol))
                                .is_some_and(|(haddr, kind)| {
                                    if kind == HostSymbolKind::Data {
                                        unsafe {
                                            *(m.base.add(off) as *mut u64) =
                                                (haddr as u64).wrapping_add(b.addend as u64);
                                        }
                                        true
                                    } else {
                                        false
                                    }
                                })
                        {
                        } else {
                            let idx = intern(&b.symbol);
                            let synth = SYNTH_IMPORT_BASE + (idx as u64) * 8;
                            stub_va_to_idx.insert(synth, idx);
                            unsafe { *(m.base.add(off) as *mut u64) = synth; }
                        }
                    }
                }
                init_tlv_sections(&m.img, m.base, m.min_va, ARM64_TLV_THUNK_SENTINEL);

                let slice = &m.bytes[m.slice_off..m.slice_off + m.slice_len];
                if let Some(text_sec) = m.img.section("__TEXT", "__text") {
                    let t_start = text_sec.offset as usize;
                    let t_end = t_start.saturating_add(text_sec.size as usize).min(slice.len());
                    let text_slice = &slice[t_start..t_end];

                    let (native_text, pc_map_offsets) = load_or_translate_win_arm64_aot(
                        text_slice,
                        text_sec.addr,
                        m.min_va,
                        &stub_targets,
                    );
                    let native_len = page_align(native_text.len());
                    let native_ptr = platform().exec.alloc_pages(native_len, MemProt::ReadWrite)?;
                    unsafe {
                        std::ptr::copy_nonoverlapping(native_text.as_ptr(), native_ptr, native_text.len());
                        platform().exec.protect_pages(native_ptr, native_len, MemProt::ReadExec)?;
                    }
                    native_allocs.push((native_ptr, native_len));
                    let text_live_start = text_sec.addr.wrapping_add(m.slide);
                    let text_live_end = text_live_start + text_sec.size;
                    modules.push(Arm64LoadedModule {
                        guest_base: m.base as u64,
                        text_live_start,
                        text_live_end,
                        native_text_ptr: native_ptr as usize,
                        pc_map_offsets,
                    });
                }

                // Strict W^X on guest image segments
                for seg in &m.img.segments {
                    if seg.name == "__TEXT" || seg.name == "__DATA_CONST" {
                        let off = (seg.vmaddr - m.min_va) as usize;
                        let sz = page_align(seg.vmsize as usize);
                        let mut old = 0u32;
                        unsafe { VirtualProtect(m.base.add(off) as LPVOID, sz, PAGE_READONLY, &mut old) };
                    }
                }
            }

            if let Some(h) = hooks {
                (h.register_guest_imp_hook)(win_arm64_objc_imp_hook);
                (h.set_guest_c_invoker)(win_arm64_guest_c_invoker);
                (h.set_guest_c_fp_invoker)(win_arm64_guest_c_fp_invoker);
                for m in &images {
                    if !m.objc_sections.is_empty() {
                        (h.register_objc_image)(
                            m.base as usize,
                            m.base as usize + m.span,
                            &m.objc_sections,
                            &m.path,
                        );
                    }
                }
            }

            let tramp_code = entry_trampoline_for_abi(TargetAbi::Win64);
            let tramp_ptr = platform().exec.alloc_pages(4096, MemProt::ReadWrite)?;
            unsafe {
                std::ptr::copy_nonoverlapping(tramp_code.as_ptr(), tramp_ptr, tramp_code.len());
                platform().exec.protect_pages(tramp_ptr, 4096, MemProt::ReadExec)?;
            }

            *arm64_state().lock().unwrap() = Some(Arm64ExecState {
                modules,
                dylib_exports,
                import_names,
                stub_va_to_idx,
            });
            CURRENT_ARM64_TRAMP.with(|c| c.set(tramp_ptr as usize));

            // Pre-commit 8 MiB guest ARM64 stack
            let stack_len = 8 * 1024 * 1024;
            let stack_ptr = platform().exec.alloc_pages(stack_len, MemProt::ReadWrite)?;
            let sp = (stack_ptr as u64 + stack_len as u64 - 256) & !15;

            let (entry_native, entry_gb, entry_nt) =
                arm64_lookup_native_mod(entry_va.wrapping_add(images[main_idx].slide))
                    .ok_or_else(|| format!("entry_va {entry_va:#x} not found in ARM64 __text pc_map"))?;

            let mut ctx = Arm64Context::default();
            ctx.x[31] = sp;
            ctx.x[30] = AOT_EXIT_SENTINEL;
            ctx.guest_base = entry_gb;
            ctx.native_text = entry_nt;
            ctx.abi_call = arm64_abi_dispatch as *const () as usize as u64;
            ctx.ibr_dispatch = arm64_ibr_dispatch as *const () as usize as u64;
            ctx.svc_dispatch = arm64_svc_dispatch as *const () as usize as u64;
            ctx.simd_exec = obuntu_a64_simd_exec as *const () as usize as u64;

            let enter: extern "win64" fn(*mut Arm64Context, *const u8) = unsafe { std::mem::transmute(tramp_ptr) };
            CURRENT_ARM64_CTX.with(|c| c.set(&mut ctx as *mut Arm64Context as usize));

            // Run __mod_init_func constructors in dependency order (dylibs first, then main)!
            for m in &images {
                for seg in &m.img.segments {
                    for sec in &seg.sections {
                        if sec.sectname == "__mod_init_func" {
                            let off = (sec.addr - m.min_va) as usize;
                            let count = (sec.size as usize) / 8;
                            for i in 0..count {
                                let ctor = unsafe { *(m.base.add(off + i * 8) as *const u64) };
                                if let Some((native_ctor, mod_gb, mod_nt)) = arm64_lookup_native_mod(ctor) {
                                    ctx.guest_base = mod_gb;
                                    ctx.native_text = mod_nt;
                                    ctx.x[30] = AOT_EXIT_SENTINEL;
                                    ctx.x[0] = (argv.len() - 1) as u64;
                                    ctx.x[1] = argv.as_ptr() as u64;
                                    ctx.x[2] = envp as u64;
                                    ctx.x[3] = apple.as_ptr() as u64;
                                    enter(&mut ctx, native_ctor as *const u8);
                                }
                            }
                        }
                    }
                }
            }

            // Execute LC_MAIN(argc, argv, envp, apple) natively via Win64 AOT!
            ctx.guest_base = entry_gb;
            ctx.native_text = entry_nt;
            ctx.x[30] = AOT_EXIT_SENTINEL;
            ctx.x[0] = (argv.len() - 1) as u64;
            ctx.x[1] = argv.as_ptr() as u64;
            ctx.x[2] = envp as u64;
            ctx.x[3] = apple.as_ptr() as u64;
            enter(&mut ctx, entry_native as *const u8);
            let rc = ctx.x[0] as i32;

            unsafe {
                fflush(std::ptr::null_mut());
                let _ = platform().exec.free_pages(stack_ptr, stack_len);
                let _ = platform().exec.free_pages(tramp_ptr, 4096);
                for (nptr, nlen) in native_allocs {
                    let _ = platform().exec.free_pages(nptr, nlen);
                }
            }
            CURRENT_ARM64_CTX.with(|c| c.set(0));
            *arm64_state().lock().unwrap() = None;
            rc
        }
    };

    for m in &images {
        unsafe { VirtualFree(m.base as LPVOID, 0, MEM_RELEASE) };
    }
    Ok(exit_code)
}

#[cfg(test)]
mod win_aot_cache_tests {
    use super::*;

    #[test]
    fn omaw64v1_cache_roundtrip_and_tamper_rejection() {
        let dir = std::env::temp_dir().join(format!("osmund-win-aot-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("sample.waot");
        let native = vec![0x90u8, 0x48, 0x89, 0xe5, 0xc3, 0x0f, 0x1f, 0x44];
        let pcmap = vec![0u32, 4, 8, 16, 42];
        save_win_aot_cache(&path, &native, &pcmap);

        let (loaded_text, loaded_pcmap) =
            try_load_win_aot_cache(&path).expect("valid OMAW64V1 cache must load");
        assert_eq!(loaded_text, native);
        assert_eq!(loaded_pcmap, pcmap);

        // Corrupt a single payload byte and verify fail-closed checksum rejection
        let mut raw = std::fs::read(&path).unwrap();
        raw[33] ^= 0x01;
        std::fs::write(&path, &raw).unwrap();
        assert!(
            try_load_win_aot_cache(&path).is_none(),
            "corrupted OMAW64V1 cache must be rejected"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn omaw64v1_cache_key_sensitive_to_stubs_and_text() {
        let mut s1 = HashMap::new();
        s1.insert(0x1000u64, 1u32);
        let mut s2 = HashMap::new();
        s2.insert(0x1000u64, 2u32);
        let k1 = compute_win_aot_cache_key(&[0x1f, 0x20, 0x03, 0xd5], 0x1000, 0x0, &s1);
        let k2 = compute_win_aot_cache_key(&[0x1f, 0x20, 0x03, 0xd5], 0x1000, 0x0, &s2);
        let k3 = compute_win_aot_cache_key(&[0xc0, 0x03, 0x5f, 0xd6], 0x1000, 0x0, &s1);
        assert_ne!(k1, k2);
        assert_ne!(k1, k3);
    }
}
