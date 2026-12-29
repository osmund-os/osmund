//! Windows x64 Structured Exception Handling (SEH) & Vectored Exception Handling (VEH)
//! backed by PE `.pdata` (`RUNTIME_FUNCTION`) tables and Linux `sigaction`.

use obuntu_win_pe::RuntimeFunction;
use std::cell::UnsafeCell;
use std::ffi::{c_int, c_void};
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

pub const EXCEPTION_CONTINUE_EXECUTION: i32 = -1;
pub const EXCEPTION_CONTINUE_SEARCH: i32 = 0;

pub const STATUS_ACCESS_VIOLATION: u32 = 0xC000_0005;
pub const STATUS_INTEGER_DIVIDE_BY_ZERO: u32 = 0xC000_0094;
pub const STATUS_ILLEGAL_INSTRUCTION: u32 = 0xC000_001D;
pub const STATUS_BREAKPOINT: u32 = 0x8000_0003;

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ExceptionRecord {
    pub exception_code: u32,
    pub exception_flags: u32,
    pub exception_record: u64,
    pub exception_address: u64,
    pub number_parameters: u32,
    pub _pad: u32,
    pub exception_information: [u64; 15],
}

impl Default for ExceptionRecord {
    fn default() -> Self {
        Self {
            exception_code: 0,
            exception_flags: 0,
            exception_record: 0,
            exception_address: 0,
            number_parameters: 0,
            _pad: 0,
            exception_information: [0; 15],
        }
    }
}

/// Windows x64 `CONTEXT` (1232 bytes, 16-byte aligned).
#[repr(C, align(16))]
#[derive(Clone, Copy)]
pub struct Win64Context {
    pub p1_home: u64,
    pub p2_home: u64,
    pub p3_home: u64,
    pub p4_home: u64,
    pub p5_home: u64,
    pub p6_home: u64,
    pub context_flags: u32,
    pub mx_csr: u32,
    pub seg_cs: u16,
    pub seg_ds: u16,
    pub seg_es: u16,
    pub seg_fs: u16,
    pub seg_gs: u16,
    pub seg_ss: u16,
    pub eflags: u32,
    pub dr0: u64,
    pub dr1: u64,
    pub dr2: u64,
    pub dr3: u64,
    pub dr6: u64,
    pub dr7: u64,
    pub rax: u64,
    pub rcx: u64,
    pub rdx: u64,
    pub rbx: u64,
    pub rsp: u64,
    pub rbp: u64,
    pub rsi: u64,
    pub rdi: u64,
    pub r8: u64,
    pub r9: u64,
    pub r10: u64,
    pub r11: u64,
    pub r12: u64,
    pub r13: u64,
    pub r14: u64,
    pub r15: u64,
    pub rip: u64,
    pub _xmm_and_rest: [u8; 976],
}

impl Default for Win64Context {
    fn default() -> Self {
        unsafe { std::mem::zeroed() }
    }
}

#[repr(C)]
pub struct ExceptionPointers {
    pub exception_record: *mut ExceptionRecord,
    pub context_record: *mut Win64Context,
}

pub type VectoredHandlerFn = extern "win64" fn(*mut ExceptionPointers) -> i32;

#[derive(Clone)]
struct RegisteredModulePdata {
    image_base: u64,
    image_end: u64,
    entries: Vec<RuntimeFunction>,
    /// Zero-copy raw `.pdata` slice in pinned `MmapPeFile` (avoids allocating/sorting 10k-50k structs on startup).
    raw_ptr: usize,
    raw_count: usize,
}

// ---------- Lock-free, async-signal-safe 16 KiB `pread` demand pager for PE sections ----------

const LAZY_CHUNK_SIZE: usize = 16384;
const MAX_LAZY_SECTIONS: usize = 128;

#[derive(Clone, Copy)]
struct LazyPeSection {
    va_start: usize,
    va_end: usize,
    fd: c_int,
    file_off: i64,
    file_len: usize,
    final_prot: c_int,
    chunk_states: *const AtomicU8,
    num_chunks: usize,
}

struct LazySectionTable {
    count: AtomicUsize,
    entries: [UnsafeCell<LazyPeSection>; MAX_LAZY_SECTIONS],
}

unsafe impl Sync for LazySectionTable {}

const EMPTY_LAZY: LazyPeSection = LazyPeSection {
    va_start: 0,
    va_end: 0,
    fd: -1,
    file_off: 0,
    file_len: 0,
    final_prot: 1,
    chunk_states: std::ptr::null(),
    num_chunks: 0,
};

static LAZY_SECTIONS: LazySectionTable = LazySectionTable {
    count: AtomicUsize::new(0),
    entries: [const { UnsafeCell::new(EMPTY_LAZY) }; MAX_LAZY_SECTIONS],
};

static LAZY_REG_LOCK: Mutex<()> = Mutex::new(());

extern "C" {
    fn mprotect(addr: *mut c_void, len: usize, prot: c_int) -> c_int;
    fn pread(fd: c_int, buf: *mut c_void, count: usize, offset: i64) -> isize;
}

/// Registers a `PROT_NONE` PE section slice `[va_start .. va_end)` for transparent 16 KiB
/// demand paging backed directly by POSIX async-signal-safe `pread(fd)` from kernel page cache
/// (ZERO duplicate file-mmap RSS, ZERO untouched cold-page RSS!).
/// `final_prot`: Linux prot bits (`1` = RO, `3` = RW, `5` = RX).
pub fn register_lazy_pe_section(
    va_start: usize,
    va_end: usize,
    fd: c_int,
    file_off: i64,
    file_len: usize,
    final_prot: c_int,
) -> bool {
    if va_end <= va_start {
        return false;
    }
    install_signal_handlers();
    let _g = LAZY_REG_LOCK.lock().unwrap();
    let idx = LAZY_SECTIONS.count.load(Ordering::Relaxed);
    if idx >= MAX_LAZY_SECTIONS {
        return false;
    }
    let span = va_end - va_start;
    let num_chunks = (span + LAZY_CHUNK_SIZE - 1) / LAZY_CHUNK_SIZE;
    let states: Vec<AtomicU8> = (0..num_chunks).map(|_| AtomicU8::new(0)).collect();
    let chunk_states = Box::leak(states.into_boxed_slice()).as_ptr();
    unsafe {
        *LAZY_SECTIONS.entries[idx].get() = LazyPeSection {
            va_start,
            va_end,
            fd,
            file_off,
            file_len,
            final_prot,
            chunk_states,
            num_chunks,
        };
    }
    LAZY_SECTIONS.count.store(idx + 1, Ordering::Release);
    true
}

#[inline]
fn materialize_chunk(sec: &LazyPeSection, chunk_idx: usize) -> bool {
    if chunk_idx >= sec.num_chunks {
        return false;
    }
    let state = unsafe { &*sec.chunk_states.add(chunk_idx) };
    match state.compare_exchange(0, 1, Ordering::Acquire, Ordering::Acquire) {
        Ok(0) => {
            let off = chunk_idx * LAZY_CHUNK_SIZE;
            let chunk_va = sec.va_start + off;
            let chunk_len = (sec.va_end - chunk_va).min(LAZY_CHUNK_SIZE);
            unsafe {
                // Temporarily RW to pread directly from OS page cache, then apply strict W^X final_prot!
                if mprotect(chunk_va as *mut c_void, chunk_len, 3) == 0 {
                    if off < sec.file_len && sec.fd >= 0 {
                        let copy_n = (sec.file_len - off).min(chunk_len);
                        let mut done = 0usize;
                        while done < copy_n {
                            let n = pread(
                                sec.fd,
                                (chunk_va + done) as *mut c_void,
                                copy_n - done,
                                sec.file_off + (off + done) as i64,
                            );
                            if n <= 0 {
                                break;
                            }
                            done += n as usize;
                        }
                    }
                    if sec.final_prot != 3 {
                        let _ = mprotect(chunk_va as *mut c_void, chunk_len, sec.final_prot);
                    }
                }
            }
            state.store(2, Ordering::Release);
            true
        }
        Err(1) => {
            while state.load(Ordering::Acquire) == 1 {
                std::hint::spin_loop();
            }
            true
        }
        _ => false, // already ready (state == 2)
    }
}

/// Async-signal-safe fault handler for lazy 64 KiB PE chunks. Returns `true` if the fault
/// was resolved and execution should immediately resume at the faulting instruction.
#[inline]
fn try_fault_in_lazy_pe_page(fault_addr: usize, rip: u64) -> bool {
    let n = LAZY_SECTIONS.count.load(Ordering::Acquire);
    if n == 0 {
        return false;
    }
    for i in 0..n {
        let sec = unsafe { &*LAZY_SECTIONS.entries[i].get() };
        if fault_addr >= sec.va_start && fault_addr < sec.va_end {
            let chunk_idx = (fault_addr - sec.va_start) / LAZY_CHUNK_SIZE;
            if materialize_chunk(sec, chunk_idx) {
                return true;
            }
            // Chunk was already state==2: distinguish a benign 2-thread PROT_NONE race (retry once)
            // from a genuine access violation (e.g. writing to read-only .rdata).
            static LAST_RACE_ADDR: AtomicUsize = AtomicUsize::new(0);
            static LAST_RACE_RIP: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let prev_a = LAST_RACE_ADDR.swap(fault_addr, Ordering::Relaxed);
            let prev_r = LAST_RACE_RIP.swap(rip, Ordering::Relaxed);
            return prev_a != fault_addr || prev_r != rip;
        }
    }
    false
}

/// Ensures any lazy PE section pages overlapping `[ptr .. ptr + len)` are materialized
/// before passing a guest buffer directly to a Linux kernel syscall (`write`/`read`/`send`/`recv`).
#[inline]
pub fn ensure_lazy_range_resident(ptr: usize, len: usize) {
    if len == 0 || ptr == 0 {
        return;
    }
    let n = LAZY_SECTIONS.count.load(Ordering::Acquire);
    if n == 0 {
        return;
    }
    let end = ptr.saturating_add(len);
    for i in 0..n {
        let sec = unsafe { &*LAZY_SECTIONS.entries[i].get() };
        if end <= sec.va_start || ptr >= sec.va_end {
            continue;
        }
        let lo = ptr.max(sec.va_start);
        let hi = end.min(sec.va_end);
        let first_chunk = (lo - sec.va_start) / LAZY_CHUNK_SIZE;
        let last_chunk = (hi - 1 - sec.va_start) / LAZY_CHUNK_SIZE;
        for c in first_chunk..=last_chunk {
            let _ = materialize_chunk(sec, c);
        }
    }
}

struct SehState {
    next_handle: usize,
    veh_handlers: Vec<(usize, VectoredHandlerFn)>,
    unhandled_filter: Option<VectoredHandlerFn>,
    pdata_tables: Vec<RegisteredModulePdata>,
    signals_installed: bool,
}

static SEH: OnceLock<Mutex<SehState>> = OnceLock::new();

fn state() -> &'static Mutex<SehState> {
    SEH.get_or_init(|| {
        Mutex::new(SehState {
            next_handle: 1,
            veh_handlers: Vec::new(),
            unhandled_filter: None,
            pdata_tables: Vec::new(),
            signals_installed: false,
        })
    })
}

pub fn register_pdata(image_base: u64, size_of_image: u32, mut entries: Vec<RuntimeFunction>) {
    entries.sort_by_key(|f| f.begin_address);
    let mut g = state().lock().unwrap();
    g.pdata_tables.push(RegisteredModulePdata {
        image_base,
        image_end: image_base.saturating_add(size_of_image as u64),
        entries,
        raw_ptr: 0,
        raw_count: 0,
    });
}

/// Zero-copy `.pdata` registration directly over a pinned `MmapPeFile` `.pdata` slice
/// (Windows x64 PE `.pdata` is pre-sorted by `begin_address`, saving 10k-50k struct parses on startup!).
pub fn register_pdata_raw(image_base: u64, size_of_image: u32, raw_ptr: usize, raw_count: usize) {
    if raw_ptr == 0 || raw_count == 0 {
        return;
    }
    let mut g = state().lock().unwrap();
    g.pdata_tables.push(RegisteredModulePdata {
        image_base,
        image_end: image_base.saturating_add(size_of_image as u64),
        entries: Vec::new(),
        raw_ptr,
        raw_count,
    });
}

pub fn lookup_function_entry(control_pc: u64) -> Option<(u64, RuntimeFunction)> {
    let g = state().lock().unwrap();
    for m in &g.pdata_tables {
        if control_pc >= m.image_base && control_pc < m.image_end {
            let rva = (control_pc - m.image_base) as u32;
            if m.raw_count > 0 && m.raw_ptr != 0 {
                let mut lo = 0usize;
                let mut hi = m.raw_count;
                let base_p = m.raw_ptr as *const u32;
                while lo < hi {
                    let mid = lo + (hi - lo) / 2;
                    let begin = unsafe { base_p.add(mid * 3).read_unaligned() };
                    let end = unsafe { base_p.add(mid * 3 + 1).read_unaligned() };
                    if rva < begin {
                        hi = mid;
                    } else if rva >= end {
                        lo = mid + 1;
                    } else {
                        let unwind = unsafe { base_p.add(mid * 3 + 2).read_unaligned() };
                        return Some((
                            m.image_base,
                            RuntimeFunction {
                                begin_address: begin,
                                end_address: end,
                                unwind_info_rva: unwind,
                            },
                        ));
                    }
                }
                return None;
            }
            let idx = m
                .entries
                .binary_search_by(|f| {
                    if rva < f.begin_address {
                        std::cmp::Ordering::Greater
                    } else if rva >= f.end_address {
                        std::cmp::Ordering::Less
                    } else {
                        std::cmp::Ordering::Equal
                    }
                })
                .ok()?;
            return Some((m.image_base, m.entries[idx]));
        }
    }
    None
}

pub fn add_vectored_exception_handler(first: u32, handler: VectoredHandlerFn) -> usize {
    // Runtimes like Go/.NET/V8 register VEH at startup before reading live KUSER_SHARED_DATA clocks.
    crate::peb_teb::ensure_kusd_ticker_started();
    let mut g = state().lock().unwrap();
    let h = g.next_handle;
    g.next_handle += 1;
    if first != 0 {
        g.veh_handlers.insert(0, (h, handler));
    } else {
        g.veh_handlers.push((h, handler));
    }
    h
}

pub fn remove_vectored_exception_handler(handle: usize) -> u32 {
    let mut g = state().lock().unwrap();
    let before = g.veh_handlers.len();
    g.veh_handlers.retain(|&(h, _)| h != handle);
    if g.veh_handlers.len() < before { 1 } else { 0 }
}

pub fn set_unhandled_exception_filter(handler: Option<VectoredHandlerFn>) -> Option<VectoredHandlerFn> {
    let mut g = state().lock().unwrap();
    std::mem::replace(&mut g.unhandled_filter, handler)
}

/// Dispatches a software or hardware Windows exception through the VEH chain.
/// Returns `true` if a handler returned `EXCEPTION_CONTINUE_EXECUTION`.
pub fn dispatch_exception(rec: &mut ExceptionRecord, ctx: &mut Win64Context) -> bool {
    let handlers: Vec<VectoredHandlerFn> = {
        let g = state().lock().unwrap();
        g.veh_handlers.iter().map(|&(_, f)| f).collect()
    };
    let mut ptrs = ExceptionPointers {
        exception_record: rec as *mut ExceptionRecord,
        context_record: ctx as *mut Win64Context,
    };
    for h in handlers {
        if h(&mut ptrs) == EXCEPTION_CONTINUE_EXECUTION {
            return true;
        }
    }
    let filter = { state().lock().unwrap().unhandled_filter };
    if let Some(f) = filter {
        if f(&mut ptrs) == EXCEPTION_CONTINUE_EXECUTION {
            return true;
        }
    }
    false
}

// Linux x86_64 sigaction + ucontext_t register indices
const SIGFPE: c_int = 8;
const SIGSEGV: c_int = 11;
const SIGILL: c_int = 4;
const SA_SIGINFO: c_int = 4;
const SA_NODEFER: c_int = 0x4000_0000;

#[repr(C)]
struct SigSet {
    val: [u64; 16],
}

/// Glibc Linux x86_64 `struct sigaction` layout (`sa_mask` comes BEFORE `sa_flags`!).
#[repr(C)]
struct SigAction {
    sa_sigaction: usize,
    sa_mask: SigSet,
    sa_flags: c_int,
    _pad: c_int,
    sa_restorer: usize,
}

#[repr(C)]
struct LinuxSigInfo {
    si_signo: c_int,
    si_errno: c_int,
    si_code: c_int,
    _pad: c_int,
    si_addr: *mut c_void,
}

#[repr(C)]
struct LinuxUContext {
    uc_flags: u64,
    uc_link: *mut c_void,
    uc_stack: [u64; 3],
    gregs: [u64; 23],
}

extern "C" {
    fn sigaction(sig: c_int, act: *const SigAction, oldact: *mut SigAction) -> c_int;
}

// Linux x86_64 REG_* indices in ucontext.uc_mcontext.gregs
const REG_R8: usize = 0;
const REG_R9: usize = 1;
const REG_R10: usize = 2;
const REG_R11: usize = 3;
const REG_R12: usize = 4;
const REG_R13: usize = 5;
const REG_R14: usize = 6;
const REG_R15: usize = 7;
const REG_RDI: usize = 8;
const REG_RSI: usize = 9;
const REG_RBP: usize = 10;
const REG_RBX: usize = 11;
const REG_RDX: usize = 12;
const REG_RAX: usize = 13;
const REG_RCX: usize = 14;
const REG_RSP: usize = 15;
const REG_RIP: usize = 16;
const REG_EFL: usize = 17;

extern "C" fn linux_fault_handler(sig: c_int, info: *const LinuxSigInfo, uctx_raw: *mut c_void) {
    if uctx_raw.is_null() {
        std::process::abort();
    }
    let uctx = unsafe { &mut *(uctx_raw as *mut LinuxUContext) };
    let code = match sig {
        SIGSEGV => STATUS_ACCESS_VIOLATION,
        SIGFPE => STATUS_INTEGER_DIVIDE_BY_ZERO,
        SIGILL => STATUS_ILLEGAL_INSTRUCTION,
        _ => STATUS_ACCESS_VIOLATION,
    };
    let fault_addr = if info.is_null() {
        0
    } else {
        unsafe { (*info).si_addr as u64 }
    };
    // Lock-free, async-signal-safe fast path: demand-page 64 KiB PE sections before VEH/SEH!
    if sig == SIGSEGV && try_fault_in_lazy_pe_page(fault_addr as usize, uctx.gregs[REG_RIP]) {
        return;
    }
    let mut rec = ExceptionRecord {
        exception_code: code,
        exception_address: uctx.gregs[REG_RIP],
        number_parameters: 2,
        ..Default::default()
    };
    rec.exception_information[1] = fault_addr;

    let mut ctx = Win64Context {
        rax: uctx.gregs[REG_RAX],
        rcx: uctx.gregs[REG_RCX],
        rdx: uctx.gregs[REG_RDX],
        rbx: uctx.gregs[REG_RBX],
        rsp: uctx.gregs[REG_RSP],
        rbp: uctx.gregs[REG_RBP],
        rsi: uctx.gregs[REG_RSI],
        rdi: uctx.gregs[REG_RDI],
        r8: uctx.gregs[REG_R8],
        r9: uctx.gregs[REG_R9],
        r10: uctx.gregs[REG_R10],
        r11: uctx.gregs[REG_R11],
        r12: uctx.gregs[REG_R12],
        r13: uctx.gregs[REG_R13],
        r14: uctx.gregs[REG_R14],
        r15: uctx.gregs[REG_R15],
        rip: uctx.gregs[REG_RIP],
        eflags: uctx.gregs[REG_EFL] as u32,
        ..Default::default()
    };

    if dispatch_exception(&mut rec, &mut ctx) {
        uctx.gregs[REG_RAX] = ctx.rax;
        uctx.gregs[REG_RCX] = ctx.rcx;
        uctx.gregs[REG_RDX] = ctx.rdx;
        uctx.gregs[REG_RBX] = ctx.rbx;
        uctx.gregs[REG_RSP] = ctx.rsp;
        uctx.gregs[REG_RBP] = ctx.rbp;
        uctx.gregs[REG_RSI] = ctx.rsi;
        uctx.gregs[REG_RDI] = ctx.rdi;
        uctx.gregs[REG_R8] = ctx.r8;
        uctx.gregs[REG_R9] = ctx.r9;
        uctx.gregs[REG_R10] = ctx.r10;
        uctx.gregs[REG_R11] = ctx.r11;
        uctx.gregs[REG_R12] = ctx.r12;
        uctx.gregs[REG_R13] = ctx.r13;
        uctx.gregs[REG_R14] = ctx.r14;
        uctx.gregs[REG_R15] = ctx.r15;
        uctx.gregs[REG_RIP] = ctx.rip;
        uctx.gregs[REG_EFL] = ctx.eflags as u64;
        return;
    }

    #[repr(C)]
    struct DlInfo {
        dli_fname: *const i8,
        dli_fbase: *mut c_void,
        dli_sname: *const i8,
        dli_saddr: *mut c_void,
    }
    extern "C" {
        fn dladdr(addr: *const c_void, info: *mut DlInfo) -> c_int;
        fn _exit(status: c_int) -> !;
    }
    let mut dli = DlInfo {
        dli_fname: std::ptr::null(),
        dli_fbase: std::ptr::null_mut(),
        dli_sname: std::ptr::null(),
        dli_saddr: std::ptr::null_mut(),
    };
    let sym_hint = if unsafe { dladdr(uctx.gregs[REG_RIP] as *const c_void, &mut dli) } != 0
        && !dli.dli_sname.is_null()
    {
        unsafe { std::ffi::CStr::from_ptr(dli.dli_sname) }
            .to_string_lossy()
            .into_owned()
    } else {
        String::new()
    };
    eprintln!(
        "[obuntu-win-aot] unhandled Windows exception 0x{code:08x} at RIP=0x{:016x} addr=0x{fault_addr:016x} {sym_hint}",
        uctx.gregs[REG_RIP]
    );
    if std::env::var_os("OBUNTU_WIN_TRACE").is_some() {
        eprintln!(
            "  RAX=0x{:016x} RCX=0x{:016x} RDX=0x{:016x} RBX=0x{:016x} RSP=0x{:016x} RBP=0x{:016x}",
            uctx.gregs[REG_RAX], uctx.gregs[REG_RCX], uctx.gregs[REG_RDX],
            uctx.gregs[REG_RBX], uctx.gregs[REG_RSP], uctx.gregs[REG_RBP]
        );
        let sp = uctx.gregs[REG_RSP] as *const u64;
        if (sp as usize) > 0x10000 {
            let mut frames = String::new();
            for i in 0..32usize {
                let v = unsafe { *sp.add(i) };
                if (0x1_0000_0000..0x2_0000_0000).contains(&v) || (0x400000..0x8000_0000).contains(&v) {
                    frames.push_str(&format!(" +0x{:x}:0x{:012x}", i * 8, v));
                }
            }
            if !frames.is_empty() {
                eprintln!("  stack_ret:{frames}");
            }
        }
    }
    unsafe { _exit(128 + sig) };
}

/// Installs native Linux `sigaction` handlers bridging hardware faults into Windows VEH/SEH.
pub fn install_signal_handlers() {
    let mut g = state().lock().unwrap();
    if g.signals_installed {
        return;
    }
    let act = SigAction {
        sa_sigaction: linux_fault_handler as *const () as usize,
        sa_mask: SigSet { val: [0; 16] },
        sa_flags: SA_SIGINFO | SA_NODEFER,
        _pad: 0,
        sa_restorer: 0,
    };
    unsafe {
        sigaction(SIGSEGV, &act, std::ptr::null_mut());
        sigaction(SIGFPE, &act, std::ptr::null_mut());
        sigaction(SIGILL, &act, std::ptr::null_mut());
    }
    g.signals_installed = true;
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    static CAUGHT_CODE: AtomicU32 = AtomicU32::new(0);

    extern "win64" fn test_veh(ep: *mut ExceptionPointers) -> i32 {
        unsafe {
            let rec = &*(*ep).exception_record;
            CAUGHT_CODE.store(rec.exception_code, Ordering::SeqCst);
        }
        EXCEPTION_CONTINUE_EXECUTION
    }

    #[test]
    fn veh_and_pdata_lookup_work() {
        register_pdata(
            0x1_4000_0000,
            0x10000,
            vec![RuntimeFunction {
                begin_address: 0x1000,
                end_address: 0x1080,
                unwind_info_rva: 0x2000,
            }],
        );
        let found = lookup_function_entry(0x1_4000_1040).expect("pdata entry");
        assert_eq!(found.0, 0x1_4000_0000);
        assert_eq!(found.1.unwind_info_rva, 0x2000);

        let h = add_vectored_exception_handler(1, test_veh);
        let mut rec = ExceptionRecord {
            exception_code: 0xE06D_7363,
            ..Default::default()
        };
        let mut ctx = Win64Context::default();
        assert!(dispatch_exception(&mut rec, &mut ctx));
        assert_eq!(CAUGHT_CODE.load(Ordering::SeqCst), 0xE06D_7363);
        assert_eq!(remove_vectored_exception_handler(h), 1);
    }
}
