//! Windows x64 Structured Exception Handling (SEH) & Vectored Exception Handling (VEH)
//! backed by PE `.pdata` (`RUNTIME_FUNCTION`) tables and Linux `sigaction`.

use obuntu_win_pe::RuntimeFunction;
use std::cell::UnsafeCell;
use std::ffi::{c_int, c_void};
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

pub const EXCEPTION_CONTINUE_EXECUTION: i32 = -1;
pub const EXCEPTION_CONTINUE_SEARCH: i32 = 0;

// Win64 EXCEPTION_DISPOSITION values returned by language-specific handlers
pub const DISPOSITION_CONTINUE_EXECUTION: i32 = 0;
pub const DISPOSITION_CONTINUE_SEARCH: i32 = 1;
pub const DISPOSITION_NESTED_EXCEPTION: i32 = 2;
pub const DISPOSITION_COLLIDED_UNWIND: i32 = 3;

// UNWIND_INFO flags
pub const UNW_FLAG_NHANDLER: u8 = 0x0;
pub const UNW_FLAG_EHANDLER: u8 = 0x1;
pub const UNW_FLAG_UHANDLER: u8 = 0x2;
pub const UNW_FLAG_CHAININFO: u8 = 0x4;

// EXCEPTION_RECORD.ExceptionFlags
pub const EXCEPTION_UNWINDING: u32 = 0x02;
pub const EXCEPTION_EXIT_UNWIND: u32 = 0x04;
pub const EXCEPTION_TARGET_UNWIND: u32 = 0x20;
pub const EXCEPTION_UNWIND_MASK: u32 = 0x66;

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

impl Win64Context {
    #[inline]
    pub fn gpr(&self, reg: u8) -> u64 {
        match reg & 0xF {
            0 => self.rax,
            1 => self.rcx,
            2 => self.rdx,
            3 => self.rbx,
            4 => self.rsp,
            5 => self.rbp,
            6 => self.rsi,
            7 => self.rdi,
            8 => self.r8,
            9 => self.r9,
            10 => self.r10,
            11 => self.r11,
            12 => self.r12,
            13 => self.r13,
            14 => self.r14,
            _ => self.r15,
        }
    }

    #[inline]
    pub fn set_gpr(&mut self, reg: u8, val: u64) {
        match reg & 0xF {
            0 => self.rax = val,
            1 => self.rcx = val,
            2 => self.rdx = val,
            3 => self.rbx = val,
            4 => self.rsp = val,
            5 => self.rbp = val,
            6 => self.rsi = val,
            7 => self.rdi = val,
            8 => self.r8 = val,
            9 => self.r9 = val,
            10 => self.r10 = val,
            11 => self.r11 = val,
            12 => self.r12 = val,
            13 => self.r13 = val,
            14 => self.r14 = val,
            _ => self.r15 = val,
        }
    }

    /// Writes 16 bytes into XMM register `0..=15` (`CONTEXT` offset `0x1A0 + reg * 16`).
    #[inline]
    pub fn set_xmm(&mut self, reg: u8, bytes: [u8; 16]) {
        let off = 0xA0usize + ((reg & 0xF) as usize) * 16;
        if off + 16 <= self._xmm_and_rest.len() {
            self._xmm_and_rest[off..off + 16].copy_from_slice(&bytes);
        }
    }

    /// Reads 16 bytes from XMM register `0..=15`.
    #[inline]
    pub fn xmm(&self, reg: u8) -> [u8; 16] {
        let off = 0xA0usize + ((reg & 0xF) as usize) * 16;
        let mut out = [0u8; 16];
        if off + 16 <= self._xmm_and_rest.len() {
            out.copy_from_slice(&self._xmm_and_rest[off..off + 16]);
        }
        out
    }
}

#[repr(C)]
pub struct ExceptionPointers {
    pub exception_record: *mut ExceptionRecord,
    pub context_record: *mut Win64Context,
}

/// Windows x64 `DISPATCHER_CONTEXT` passed to language-specific exception/unwind handlers.
#[repr(C)]
pub struct DispatcherContext {
    pub control_pc: u64,
    pub image_base: u64,
    pub function_entry: *const RuntimeFunction,
    pub establisher_frame: u64,
    pub target_ip: u64,
    pub context_record: *mut Win64Context,
    pub language_handler: usize,
    pub handler_data: *mut c_void,
    pub history_table: *mut c_void,
    pub scope_index: u32,
    pub _pad: u32,
}

crate::win_fn_alias!(
    pub type LanguageHandlerFn = fn(
        *mut ExceptionRecord,
        u64,
        *mut Win64Context,
        *mut DispatcherContext,
    ) -> i32;
);

crate::win_fn_alias!(
    pub type VectoredHandlerFn = fn(*mut ExceptionPointers) -> i32;
);

struct RegisteredModulePdata {
    image_base: u64,
    image_end: u64,
    /// Pinned boxed slice so `lookup_function_entry_ptr` returns stable zero-leak pointers!
    entries: Box<[RuntimeFunction]>,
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

/// Async-signal-safe fault handler for lazy 16 KiB PE chunks. Returns `true` if the fault
/// was resolved and execution should immediately resume at the faulting instruction.
#[inline]
fn try_fault_in_lazy_pe_page(fault_addr: usize, rip: u64, is_write: bool) -> bool {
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
            // Chunk is already state==2 (materialized with final_prot):
            // A write to a non-writable section (.rdata / .text) is always a real AV!
            if is_write && sec.final_prot != 3 {
                return false;
            }
            // Distinguish a benign N-thread concurrent PROT_NONE race (per-thread single retry)
            // from any persistent fault using a lock-free, async-signal-safe 64-slot table keyed by TID.
            extern "C" {
                fn syscall(num: std::ffi::c_long, ...) -> std::ffi::c_long;
            }
            const SYS_GETTID: std::ffi::c_long = 186;
            const SLOTS: usize = 64;
            static LAST_TID: [std::sync::atomic::AtomicU64; SLOTS] =
                [const { std::sync::atomic::AtomicU64::new(0) }; SLOTS];
            static LAST_ADDR: [AtomicUsize; SLOTS] = [const { AtomicUsize::new(0) }; SLOTS];
            static LAST_RIP: [std::sync::atomic::AtomicU64; SLOTS] =
                [const { std::sync::atomic::AtomicU64::new(0) }; SLOTS];

            let tid = unsafe { syscall(SYS_GETTID) } as u64;
            let slot = (tid as usize) & (SLOTS - 1);
            let prev_t = LAST_TID[slot].swap(tid, Ordering::Relaxed);
            let prev_a = LAST_ADDR[slot].swap(fault_addr, Ordering::Relaxed);
            let prev_r = LAST_RIP[slot].swap(rip, Ordering::Relaxed);
            return prev_t != tid || prev_a != fault_addr || prev_r != rip;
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
    let image_end = image_base.saturating_add(size_of_image as u64);
    let mut g = state().lock().unwrap();
    g.pdata_tables.retain(|m| m.image_end <= image_base || m.image_base >= image_end);
    g.pdata_tables.push(RegisteredModulePdata {
        image_base,
        image_end,
        entries: entries.into_boxed_slice(),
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
    let image_end = image_base.saturating_add(size_of_image as u64);
    let mut g = state().lock().unwrap();
    g.pdata_tables.retain(|m| m.image_end <= image_base || m.image_base >= image_end);
    g.pdata_tables.push(RegisteredModulePdata {
        image_base,
        image_end,
        entries: Box::new([]),
        raw_ptr,
        raw_count,
    });
}

/// Removes a module's `.pdata` entries on unload (`FreeLibrary` / unmap).
pub fn unregister_pdata(image_base: u64) {
    let mut g = state().lock().unwrap();
    g.pdata_tables.retain(|m| m.image_base != image_base);
}

/// Zero-allocation, zero-leak `.pdata` lookup returning a stable pointer to `RUNTIME_FUNCTION`
/// (directly inside the pinned PE `.pdata` table or pinned boxed slice).
pub fn lookup_function_entry_ptr(control_pc: u64) -> Option<(u64, *const RuntimeFunction)> {
    let g = state().lock().unwrap();
    for m in g.pdata_tables.iter().rev() {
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
                        let rf_ptr = unsafe { base_p.add(mid * 3) as *const RuntimeFunction };
                        return Some((m.image_base, rf_ptr));
                    }
                }
                continue;
            }
            if let Ok(idx) = m.entries.binary_search_by(|f| {
                if rva < f.begin_address {
                    std::cmp::Ordering::Greater
                } else if rva >= f.end_address {
                    std::cmp::Ordering::Less
                } else {
                    std::cmp::Ordering::Equal
                }
            }) {
                return Some((m.image_base, &m.entries[idx] as *const RuntimeFunction));
            }
        }
    }
    None
}

pub fn lookup_function_entry(control_pc: u64) -> Option<(u64, RuntimeFunction)> {
    let (base, ptr) = lookup_function_entry_ptr(control_pc)?;
    Some((base, unsafe { ptr.read_unaligned() }))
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

/// Captures the live x86_64 CPU register state into `ctx` (`RtlCaptureContext`).
pub fn capture_context(ctx: &mut Win64Context) {
    *ctx = Win64Context::default();
    ctx.context_flags = 0x0010_000F; // CONTEXT_AMD64 | CONTROL | INTEGER | SEGMENTS
    #[cfg(target_arch = "x86_64")]
    unsafe {
        let (rax, rcx, rdx, rbx, rsp, rbp, rsi, rdi): (u64, u64, u64, u64, u64, u64, u64, u64);
        let (r8, r9, r10, r11, r12, r13, r14, r15, rip): (u64, u64, u64, u64, u64, u64, u64, u64, u64);
        std::arch::asm!(
            "mov {rax}, rax",
            "mov {rcx}, rcx",
            "mov {rdx}, rdx",
            "mov {rbx}, rbx",
            "mov {rsp_o}, rsp",
            "mov {rbp_o}, rbp",
            "mov {rsi}, rsi",
            "mov {rdi}, rdi",
            rax = out(reg) rax,
            rcx = out(reg) rcx,
            rdx = out(reg) rdx,
            rbx = out(reg) rbx,
            rsp_o = out(reg) rsp,
            rbp_o = out(reg) rbp,
            rsi = out(reg) rsi,
            rdi = out(reg) rdi,
            options(nomem, nostack, preserves_flags)
        );
        std::arch::asm!(
            "mov {r8}, r8",
            "mov {r9}, r9",
            "mov {r10}, r10",
            "mov {r11}, r11",
            "mov {r12}, r12",
            "mov {r13}, r13",
            "mov {r14}, r14",
            "mov {r15}, r15",
            "lea {rip}, [rip + 0]",
            r8 = out(reg) r8,
            r9 = out(reg) r9,
            r10 = out(reg) r10,
            r11 = out(reg) r11,
            r12 = out(reg) r12,
            r13 = out(reg) r13,
            r14 = out(reg) r14,
            r15 = out(reg) r15,
            rip = out(reg) rip,
            options(nomem, nostack, preserves_flags)
        );
        ctx.rax = rax;
        ctx.rcx = rcx;
        ctx.rdx = rdx;
        ctx.rbx = rbx;
        ctx.rsp = rsp;
        ctx.rbp = rbp;
        ctx.rsi = rsi;
        ctx.rdi = rdi;
        ctx.r8 = r8;
        ctx.r9 = r9;
        ctx.r10 = r10;
        ctx.r11 = r11;
        ctx.r12 = r12;
        ctx.r13 = r13;
        ctx.r14 = r14;
        ctx.r15 = r15;
        ctx.rip = rip;
    }
}

/// Restores non-volatile + return registers from `ctx` and jumps directly to `ctx.rip` (`RtlRestoreContext`).
#[cfg(not(target_arch = "x86_64"))]
pub unsafe fn restore_context(_ctx: &Win64Context) -> ! {
    std::process::abort()
}

#[cfg(target_arch = "x86_64")]
pub unsafe fn restore_context(ctx: &Win64Context) -> ! {
    let p = ctx as *const Win64Context as *const u8;
    // Win64Context offsets: rax=0x78, rcx=0x80, rdx=0x88, rbx=0x90, rsp=0x98, rbp=0xA0,
    // rsi=0xA8, rdi=0xB0, r8=0xB8, r9=0xC0, r10=0xC8, r11=0xD0, r12=0xD8, r13=0xE0, r14=0xE8, r15=0xF0, rip=0xF8
    unsafe {
        std::arch::asm!(
            "mov rbx, [rax + 0x90]",
            "mov rbp, [rax + 0xA0]",
            "mov rsi, [rax + 0xA8]",
            "mov rdi, [rax + 0xB0]",
            "mov r12, [rax + 0xD8]",
            "mov r13, [rax + 0xE0]",
            "mov r14, [rax + 0xE8]",
            "mov r15, [rax + 0xF0]",
            "mov rcx, [rax + 0x80]",
            "mov rdx, [rax + 0x88]",
            "mov r8,  [rax + 0xB8]",
            "mov r9,  [rax + 0xC0]",
            "mov r10, [rax + 0xF8]", // target RIP
            "mov rsp, [rax + 0x98]",
            "mov rax, [rax + 0x78]",
            "jmp r10",
            in("rax") p,
            options(noreturn)
        );
    }
}

#[derive(Debug, Clone, Copy)]
pub struct VirtualUnwindResult {
    pub handler: usize,
    pub handler_data: *mut c_void,
    pub establisher_frame: u64,
}

/// Full Microsoft x64 `.pdata` `UNWIND_INFO` / `UNWIND_CODE` virtual stack unwinder (`RtlVirtualUnwind`).
/// Unwinds one stack frame in `ctx`, supporting all standard x64 unwind opcodes (`UWOP_PUSH_NONVOL`,
/// `UWOP_ALLOC_LARGE`, `UWOP_ALLOC_SMALL`, `UWOP_SET_FPREG`, `UWOP_SAVE_NONVOL`, `UWOP_SAVE_NONVOL_FAR`,
/// `UWOP_EPILOG`, `UWOP_SAVE_XMM128`, `UWOP_SAVE_XMM128_FAR`, `UWOP_PUSH_MACHFRAME`) and `UNW_FLAG_CHAININFO`.
pub fn virtual_unwind(
    handler_type: u32,
    image_base: u64,
    control_pc: u64,
    rf: &RuntimeFunction,
    ctx: &mut Win64Context,
) -> VirtualUnwindResult {
    virtual_unwind_inner(handler_type, image_base, control_pc, rf, ctx, 0)
}

fn virtual_unwind_inner(
    handler_type: u32,
    image_base: u64,
    control_pc: u64,
    rf: &RuntimeFunction,
    ctx: &mut Win64Context,
    depth: u32,
) -> VirtualUnwindResult {
    if depth > 16 || image_base == 0 || rf.unwind_info_rva == 0 {
        return VirtualUnwindResult {
            handler: 0,
            handler_data: std::ptr::null_mut(),
            establisher_frame: ctx.rsp,
        };
    }
    let info_va = image_base.wrapping_add(rf.unwind_info_rva as u64) as *const u8;
    let b0 = unsafe { info_va.read() };
    let size_of_prolog = unsafe { info_va.add(1).read() } as u64;
    let count_of_codes = unsafe { info_va.add(2).read() } as usize;
    let b3 = unsafe { info_va.add(3).read() };
    let flags = b0 >> 3;
    let frame_reg = b3 & 0x0F;
    let frame_offset = ((b3 >> 4) as u64) * 16;

    let pc_in_fn = control_pc.saturating_sub(image_base.wrapping_add(rf.begin_address as u64));
    let in_prolog = pc_in_fn < size_of_prolog;

    // Base address for UWOP_SAVE_NONVOL / UWOP_SAVE_XMM128 relative offsets
    let save_base = if frame_reg != 0 {
        ctx.gpr(frame_reg).saturating_sub(frame_offset)
    } else {
        ctx.rsp
    };

    let codes_ptr = unsafe { info_va.add(4) } as *const u16;
    let mut popped_rip = false;
    let mut i = 0usize;
    while i < count_of_codes {
        let word = unsafe { codes_ptr.add(i).read_unaligned() };
        let code_off = (word & 0xFF) as u64;
        let op = ((word >> 8) & 0x0F) as u8;
        let op_info = ((word >> 12) & 0x0F) as u8;

        let slots_used: usize = match op {
            0 => 1, // UWOP_PUSH_NONVOL
            1 => if op_info == 0 { 2 } else { 3 }, // UWOP_ALLOC_LARGE
            2 => 1, // UWOP_ALLOC_SMALL
            3 => 1, // UWOP_SET_FPREG
            4 => 2, // UWOP_SAVE_NONVOL
            5 => 3, // UWOP_SAVE_NONVOL_FAR
            6 => 1, // UWOP_EPILOG
            8 => 2, // UWOP_SAVE_XMM128
            9 => 3, // UWOP_SAVE_XMM128_FAR
            10 => 1, // UWOP_PUSH_MACHFRAME
            _ => 1,
        };
        if i + slots_used > count_of_codes {
            break;
        }

        // Only unwind operations whose prolog instruction has already executed
        if !in_prolog || pc_in_fn >= code_off {
            match op {
                0 => {
                    // UWOP_PUSH_NONVOL: pop GPR from [rsp]
                    if ctx.rsp > 0x10000 {
                        let val = unsafe { (ctx.rsp as *const u64).read_unaligned() };
                        ctx.set_gpr(op_info, val);
                        ctx.rsp = ctx.rsp.wrapping_add(8);
                    }
                }
                1 => {
                    // UWOP_ALLOC_LARGE
                    let alloc_sz = if op_info == 0 {
                        (unsafe { codes_ptr.add(i + 1).read_unaligned() } as u64) * 8
                    } else {
                        let lo = unsafe { codes_ptr.add(i + 1).read_unaligned() } as u64;
                        let hi = unsafe { codes_ptr.add(i + 2).read_unaligned() } as u64;
                        lo | (hi << 16)
                    };
                    ctx.rsp = ctx.rsp.wrapping_add(alloc_sz);
                }
                2 => {
                    // UWOP_ALLOC_SMALL
                    let alloc_sz = ((op_info as u64) + 1) * 8;
                    ctx.rsp = ctx.rsp.wrapping_add(alloc_sz);
                }
                3 => {
                    // UWOP_SET_FPREG
                    ctx.rsp = ctx.gpr(frame_reg).saturating_sub(frame_offset);
                }
                4 => {
                    // UWOP_SAVE_NONVOL
                    let off = (unsafe { codes_ptr.add(i + 1).read_unaligned() } as u64) * 8;
                    let addr = save_base.wrapping_add(off);
                    if addr > 0x10000 {
                        let val = unsafe { (addr as *const u64).read_unaligned() };
                        ctx.set_gpr(op_info, val);
                    }
                }
                5 => {
                    // UWOP_SAVE_NONVOL_FAR
                    let lo = unsafe { codes_ptr.add(i + 1).read_unaligned() } as u64;
                    let hi = unsafe { codes_ptr.add(i + 2).read_unaligned() } as u64;
                    let addr = save_base.wrapping_add(lo | (hi << 16));
                    if addr > 0x10000 {
                        let val = unsafe { (addr as *const u64).read_unaligned() };
                        ctx.set_gpr(op_info, val);
                    }
                }
                8 => {
                    // UWOP_SAVE_XMM128
                    let off = (unsafe { codes_ptr.add(i + 1).read_unaligned() } as u64) * 16;
                    let addr = save_base.wrapping_add(off);
                    if addr > 0x10000 {
                        let mut bytes = [0u8; 16];
                        unsafe { std::ptr::copy_nonoverlapping(addr as *const u8, bytes.as_mut_ptr(), 16) };
                        ctx.set_xmm(op_info, bytes);
                    }
                }
                9 => {
                    // UWOP_SAVE_XMM128_FAR
                    let lo = unsafe { codes_ptr.add(i + 1).read_unaligned() } as u64;
                    let hi = unsafe { codes_ptr.add(i + 2).read_unaligned() } as u64;
                    let addr = save_base.wrapping_add(lo | (hi << 16));
                    if addr > 0x10000 {
                        let mut bytes = [0u8; 16];
                        unsafe { std::ptr::copy_nonoverlapping(addr as *const u8, bytes.as_mut_ptr(), 16) };
                        ctx.set_xmm(op_info, bytes);
                    }
                }
                10 => {
                    // UWOP_PUSH_MACHFRAME
                    let err_adj = if op_info != 0 { 8u64 } else { 0u64 };
                    if ctx.rsp > 0x10000 {
                        ctx.rip = unsafe { ((ctx.rsp + err_adj) as *const u64).read_unaligned() };
                        ctx.rsp = unsafe { ((ctx.rsp + err_adj + 24) as *const u64).read_unaligned() };
                        popped_rip = true;
                    }
                }
                _ => {}
            }
        }
        i += slots_used;
    }

    let padded_codes = (count_of_codes + 1) & !1;
    let tail_va = unsafe { info_va.add(4 + padded_codes * 2) };

    if (flags & UNW_FLAG_CHAININFO) != 0 {
        let chained = unsafe {
            let p = tail_va as *const u32;
            RuntimeFunction {
                begin_address: p.read_unaligned(),
                end_address: p.add(1).read_unaligned(),
                unwind_info_rva: p.add(2).read_unaligned(),
            }
        };
        return virtual_unwind_inner(handler_type, image_base, control_pc, &chained, ctx, depth + 1);
    }

    let establisher_frame = if frame_reg != 0 { save_base } else { ctx.rsp };

    let mut handler = 0usize;
    let mut handler_data = std::ptr::null_mut();
    if (flags & (handler_type as u8)) != 0 {
        let handler_rva = unsafe { (tail_va as *const u32).read_unaligned() };
        if handler_rva != 0 {
            handler = image_base.wrapping_add(handler_rva as u64) as usize;
            handler_data = unsafe { tail_va.add(4) as *mut c_void };
        }
    }

    // Pop return address into caller RIP (unless UWOP_PUSH_MACHFRAME already restored RIP/RSP)
    if !popped_rip && ctx.rsp > 0x10000 {
        ctx.rip = unsafe { (ctx.rsp as *const u64).read_unaligned() };
        ctx.rsp = ctx.rsp.wrapping_add(8);
    }

    VirtualUnwindResult {
        handler,
        handler_data,
        establisher_frame,
    }
}

/// Executes a full `.pdata` stack unwind (`RtlUnwindEx`): walks frames from `ctx`, invoking
/// every `UNW_FLAG_UHANDLER` termination/C++ destructor handler up to `target_frame`, sets
/// `ctx.rax = return_value`, and sets `ctx.rip = target_ip` when non-zero.
/// Returns the number of unwind handlers invoked.
pub fn unwind_ex_walk(
    target_frame: u64,
    target_ip: u64,
    exception_record: *mut ExceptionRecord,
    return_value: u64,
    ctx: &mut Win64Context,
    history_table: *mut c_void,
) -> usize {
    let mut local_rec = if exception_record.is_null() {
        ExceptionRecord {
            exception_code: 0xC000_0027, // STATUS_UNWIND
            exception_flags: EXCEPTION_UNWINDING,
            ..Default::default()
        }
    } else {
        unsafe { *exception_record }
    };
    local_rec.exception_flags |= EXCEPTION_UNWINDING;
    if target_frame == 0 {
        local_rec.exception_flags |= EXCEPTION_EXIT_UNWIND;
    }

    let rec_ptr = if exception_record.is_null() {
        &mut local_rec as *mut ExceptionRecord
    } else {
        unsafe { (*exception_record).exception_flags = local_rec.exception_flags };
        exception_record
    };

    let mut invoked = 0usize;
    for _ in 0..256 {
        let cur_pc = ctx.rip;
        let Some((image_base, rf)) = lookup_function_entry(cur_pc) else {
            break;
        };
        let mut frame_ctx = *ctx;
        let res = virtual_unwind(UNW_FLAG_UHANDLER as u32, image_base, cur_pc, &rf, &mut frame_ctx);
        let at_target = target_frame != 0 && res.establisher_frame == target_frame;
        if at_target {
            unsafe { (*rec_ptr).exception_flags |= EXCEPTION_TARGET_UNWIND };
        }
        if res.handler != 0 {
            let mut disp = DispatcherContext {
                control_pc: cur_pc,
                image_base,
                function_entry: &rf as *const RuntimeFunction,
                establisher_frame: res.establisher_frame,
                target_ip,
                context_record: ctx as *mut Win64Context,
                language_handler: res.handler,
                handler_data: res.handler_data,
                history_table,
                scope_index: 0,
                _pad: 0,
            };
            let hfn: LanguageHandlerFn = unsafe { std::mem::transmute(res.handler) };
            let _disp_rc = hfn(rec_ptr, res.establisher_frame, ctx as *mut Win64Context, &mut disp);
            invoked += 1;
        }
        if at_target {
            break;
        }
        if frame_ctx.rsp <= ctx.rsp && frame_ctx.rip == ctx.rip {
            break;
        }
        *ctx = frame_ctx;
    }

    ctx.rax = return_value;
    if target_ip != 0 {
        ctx.rip = target_ip;
    }
    invoked
}

crate::win_abi_fn! {
    /// Authentic MSVC x64 `__C_specific_handler` implementation for `__try`/`__except`/`__finally`
    /// `SCOPE_TABLE` records embedded directly after `UNWIND_INFO`.
    pub fn c_specific_handler(
        exception_record: *mut ExceptionRecord,
        establisher_frame: u64,
        context_record: *mut Win64Context,
        dispatcher_ctx: *mut DispatcherContext,
    ) -> i32 {
        if exception_record.is_null() || dispatcher_ctx.is_null() {
            return DISPOSITION_CONTINUE_SEARCH;
        }
        let rec = unsafe { &*exception_record };
        let disp = unsafe { &mut *dispatcher_ctx };
        if disp.handler_data.is_null() {
            return DISPOSITION_CONTINUE_SEARCH;
        }
        let image_base = disp.image_base;
        let control_rva = disp.control_pc.saturating_sub(image_base) as u32;
        let scope_ptr = disp.handler_data as *const u32;
        let scope_count = unsafe { scope_ptr.read_unaligned() }.min(1024);

        if (rec.exception_flags & EXCEPTION_UNWIND_MASK) == 0 {
            // Phase 1: Exception search (evaluate __except filters)
            let mut idx = disp.scope_index;
            while idx < scope_count {
                let base = unsafe { scope_ptr.add(1 + (idx as usize) * 4) };
                let begin = unsafe { base.read_unaligned() };
                let end = unsafe { base.add(1).read_unaligned() };
                let handler = unsafe { base.add(2).read_unaligned() };
                let jump_target = unsafe { base.add(3).read_unaligned() };
                if control_rva >= begin && control_rva < end && jump_target != 0 {
                    let eval = if handler == 1 {
                        1i32 // EXCEPTION_EXECUTE_HANDLER constant filter
                    } else if handler != 0 {
                        let mut ptrs = ExceptionPointers {
                            exception_record,
                            context_record,
                        };
                        let filter_va = image_base.wrapping_add(handler as u64) as usize;
                        crate::win_fn_alias!(type FilterFn = fn(*mut ExceptionPointers, u64) -> i32;);
                        let f: FilterFn = unsafe { std::mem::transmute(filter_va) };
                        f(&mut ptrs, establisher_frame)
                    } else {
                        0
                    };
                    if eval < 0 {
                        return DISPOSITION_CONTINUE_EXECUTION;
                    }
                    if eval > 0 {
                        // Found matching __except block: unwind all inner __finally handlers and redirect to jump_target!
                        let target_ip = image_base.wrapping_add(jump_target as u64);
                        if !context_record.is_null() {
                            let ctx = unsafe { &mut *context_record };
                            unwind_ex_walk(
                                establisher_frame,
                                target_ip,
                                exception_record,
                                rec.exception_code as u64,
                                ctx,
                                disp.history_table,
                            );
                            return DISPOSITION_CONTINUE_EXECUTION;
                        }
                    }
                }
                idx += 1;
                disp.scope_index = idx;
            }
        } else {
            // Phase 2: Unwind (invoke __finally termination handlers whose scope exits)
            let target_rva = disp.target_ip.saturating_sub(image_base) as u32;
            let is_target_frame = (rec.exception_flags & EXCEPTION_TARGET_UNWIND) != 0;
            let mut idx = disp.scope_index;
            while idx < scope_count {
                let base = unsafe { scope_ptr.add(1 + (idx as usize) * 4) };
                let begin = unsafe { base.read_unaligned() };
                let end = unsafe { base.add(1).read_unaligned() };
                let handler = unsafe { base.add(2).read_unaligned() };
                let jump_target = unsafe { base.add(3).read_unaligned() };
                if control_rva >= begin && control_rva < end && jump_target == 0 && handler != 0 {
                    // If target_ip lies inside the same __finally scope, do not terminate it
                    if is_target_frame && target_rva >= begin && target_rva < end {
                        break;
                    }
                    disp.scope_index = idx + 1;
                    let term_va = image_base.wrapping_add(handler as u64) as usize;
                    crate::win_fn_alias!(type FinallyFn = fn(u8, u64););
                    let f: FinallyFn = unsafe { std::mem::transmute(term_va) };
                    f(1 /* abnormal_termination */, establisher_frame);
                }
                idx += 1;
                disp.scope_index = idx;
            }
        }

        DISPOSITION_CONTINUE_SEARCH
    }
}

/// Dispatches a software or hardware Windows exception through VEH -> `.pdata` frame-based SEH -> unhandled filter.
/// Returns `true` if a handler resolved the exception (`EXCEPTION_CONTINUE_EXECUTION` or `__except` target).
pub fn dispatch_exception(rec: &mut ExceptionRecord, ctx: &mut Win64Context) -> bool {
    // 1. Vectored Exception Handlers (VEH)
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

    // 2. Frame-based Structured Exception Handling (`.pdata` + `UNW_FLAG_EHANDLER`)
    let mut walk_ctx = *ctx;
    for _ in 0..128 {
        let pc = walk_ctx.rip;
        let Some((image_base, rf)) = lookup_function_entry(pc) else {
            break;
        };
        let mut next_ctx = walk_ctx;
        let res = virtual_unwind(UNW_FLAG_EHANDLER as u32, image_base, pc, &rf, &mut next_ctx);
        if res.handler != 0 {
            let mut disp = DispatcherContext {
                control_pc: pc,
                image_base,
                function_entry: &rf as *const RuntimeFunction,
                establisher_frame: res.establisher_frame,
                target_ip: 0,
                context_record: ctx as *mut Win64Context,
                language_handler: res.handler,
                handler_data: res.handler_data,
                history_table: std::ptr::null_mut(),
                scope_index: 0,
                _pad: 0,
            };
            let hfn: LanguageHandlerFn = unsafe { std::mem::transmute(res.handler) };
            let disposition = hfn(
                rec as *mut ExceptionRecord,
                res.establisher_frame,
                ctx as *mut Win64Context,
                &mut disp,
            );
            if disposition == DISPOSITION_CONTINUE_EXECUTION {
                return true;
            }
        }
        if next_ctx.rsp <= walk_ctx.rsp && next_ctx.rip == walk_ctx.rip {
            break;
        }
        walk_ctx = next_ctx;
    }

    // 3. Unhandled Exception Filter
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
const REG_ERR: usize = 19;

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
    // Lock-free, async-signal-safe fast path: demand-page 16 KiB PE sections before VEH/SEH!
    let is_write = (uctx.gregs[REG_ERR] & 2) != 0;
    if sig == SIGSEGV && try_fault_in_lazy_pe_page(fault_addr as usize, uctx.gregs[REG_RIP], is_write) {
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
        dli_fname: *const std::ffi::c_char,
        dli_fbase: *mut c_void,
        dli_sname: *const std::ffi::c_char,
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
        "[osmund-win-aot] unhandled Windows exception 0x{code:08x} at RIP=0x{:016x} addr=0x{fault_addr:016x} {sym_hint}",
        uctx.gregs[REG_RIP]
    );
    if std::env::var_os("OSMUND_WIN_TRACE").is_some() || std::env::var_os("OBUNTU_WIN_TRACE").is_some() {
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

    static FINALLY_CALLED: AtomicU32 = AtomicU32::new(0);
    static FILTER_CALLED: AtomicU32 = AtomicU32::new(0);

    extern "win64" fn test_finally_handler(abnormal: u8, _frame: u64) {
        if abnormal != 0 {
            FINALLY_CALLED.fetch_add(1, Ordering::SeqCst);
        }
    }

    extern "win64" fn test_except_filter(ep: *mut ExceptionPointers, _frame: u64) -> i32 {
        let code = unsafe { (*(*ep).exception_record).exception_code };
        if code == 0xDEAD_BEEF {
            FILTER_CALLED.fetch_add(1, Ordering::SeqCst);
            1 // EXCEPTION_EXECUTE_HANDLER
        } else {
            0
        }
    }

    #[test]
    fn pdata_virtual_unwind_c_specific_handler_and_rtl_unwind_ex_work() {
        // Build a synthetic strict-W^X in-memory PE image containing two functions:
        // - Inner function (RVA 0x1000..0x1080): pushes RBX, allocates 32 bytes, has __finally scope
        // - Outer function (RVA 0x2000..0x2080): allocates 16 bytes, has __except filter -> jump_target 0x2060
        let write_tramp = |buf: &mut [u8], rva: usize, target: usize| {
            buf[rva] = 0x48;
            buf[rva + 1] = 0xB8;
            buf[rva + 2..rva + 10].copy_from_slice(&(target as u64).to_le_bytes());
            buf[rva + 10] = 0xFF;
            buf[rva + 11] = 0xE0;
        };
        extern "C" {
            fn mmap(addr: *mut c_void, len: usize, prot: c_int, flags: c_int, fd: c_int, off: i64) -> *mut c_void;
            fn munmap(addr: *mut c_void, len: usize) -> c_int;
        }
        let img_ptr = unsafe { mmap(std::ptr::null_mut(), 0x8000, 3 /* PROT_READ | PROT_WRITE */, 0x22, -1, 0) } as *mut u8;
        assert!(!img_ptr.is_null() && img_ptr as isize != -1);
        let img = unsafe { std::slice::from_raw_parts_mut(img_ptr, 0x8000) };
        let base = img_ptr as u64;

        write_tramp(img, 0x3000, c_specific_handler as *const () as usize);
        write_tramp(img, 0x3020, test_finally_handler as *const () as usize);
        write_tramp(img, 0x3040, test_except_filter as *const () as usize);

        // Inner UNWIND_INFO at RVA 0x4000:
        // flags = EHANDLER | UHANDLER (3), prolog=8, count_of_codes=2:
        //   code 0: off=8, UWOP_ALLOC_SMALL(info=3 => 32 bytes)
        //   code 1: off=4, UWOP_PUSH_NONVOL(reg=3 => RBX)
        // handler RVA = 0x3000 (__C_specific_handler)
        // SCOPE_TABLE: 1 __finally scope (0x1000..0x1080, handler=0x3020, jump=0)
        let inner_ui = 0x4000usize;
        img[inner_ui] = 1 | ((UNW_FLAG_EHANDLER | UNW_FLAG_UHANDLER) << 3);
        img[inner_ui + 1] = 8;
        img[inner_ui + 2] = 2;
        img[inner_ui + 3] = 0;
        fn w16(buf: &mut [u8], off: usize, v: u16) { buf[off..off + 2].copy_from_slice(&v.to_le_bytes()); }
        fn w32(buf: &mut [u8], off: usize, v: u32) { buf[off..off + 4].copy_from_slice(&v.to_le_bytes()); }
        w16(img, inner_ui + 4, (3u16 << 12) | (2u16 << 8) | 8); // ALLOC_SMALL 32 bytes
        w16(img, inner_ui + 6, (3u16 << 12) | (0u16 << 8) | 4); // PUSH_NONVOL RBX
        w32(img, inner_ui + 8, 0x3000); // __C_specific_handler
        w32(img, inner_ui + 12, 1);     // scope count
        w32(img, inner_ui + 16, 0x1000);
        w32(img, inner_ui + 20, 0x1080);
        w32(img, inner_ui + 24, 0x3020); // __finally handler
        w32(img, inner_ui + 28, 0);      // jump_target = 0 => __finally

        // Outer UNWIND_INFO at RVA 0x4100:
        // flags = EHANDLER | UHANDLER (3), prolog=4, count_of_codes=1:
        //   code 0: off=4, UWOP_ALLOC_SMALL(info=1 => 16 bytes)
        // SCOPE_TABLE: 1 __except scope (0x2000..0x2080, filter=0x3040, jump=0x2060)
        let outer_ui = 0x4100usize;
        img[outer_ui] = 1 | ((UNW_FLAG_EHANDLER | UNW_FLAG_UHANDLER) << 3);
        img[outer_ui + 1] = 4;
        img[outer_ui + 2] = 1;
        img[outer_ui + 3] = 0;
        w16(img, outer_ui + 4, (1u16 << 12) | (2u16 << 8) | 4); // ALLOC_SMALL 16 bytes
        w16(img, outer_ui + 6, 0); // padding to even
        w32(img, outer_ui + 8, 0x3000); // __C_specific_handler
        w32(img, outer_ui + 12, 1);     // scope count
        w32(img, outer_ui + 16, 0x2000);
        w32(img, outer_ui + 20, 0x2080);
        w32(img, outer_ui + 24, 0x3040); // __except filter
        w32(img, outer_ui + 28, 0x2060); // __except landing pad RVA

        // Flip synthetic image to strict W^X (PROT_READ | PROT_EXEC) before executing trampolines!
        assert_eq!(unsafe { mprotect(img_ptr as *mut c_void, 0x8000, 5) }, 0);

        register_pdata(
            base,
            0x8000,
            vec![
                RuntimeFunction { begin_address: 0x1000, end_address: 0x1080, unwind_info_rva: inner_ui as u32 },
                RuntimeFunction { begin_address: 0x2000, end_address: 0x2080, unwind_info_rva: outer_ui as u32 },
            ],
        );

        // Construct a synthetic 2-frame stack:
        // stack[0..4]: 32-byte alloc of inner frame
        // stack[4]: saved RBX = 0x1122334455667788
        // stack[5]: return address into outer frame (base + 0x2020)
        // stack[6..8]: 16-byte alloc of outer frame
        // stack[8]: caller return address (0x9999)
        let mut fake_stack = [0u64; 16];
        fake_stack[4] = 0x1122_3344_5566_7788;
        fake_stack[5] = base + 0x2020;
        fake_stack[8] = 0x9999;

        let mut ctx = Win64Context {
            rip: base + 0x1040,
            rsp: fake_stack.as_ptr() as u64,
            rbx: 0xAAAA,
            ..Default::default()
        };
        let mut rec = ExceptionRecord {
            exception_code: 0xDEAD_BEEF,
            exception_address: ctx.rip,
            ..Default::default()
        };

        // 1. Verify single-step virtual_unwind restores RBX and caller RIP accurately
        let mut probe_ctx = ctx;
        let (_, inner_rf) = lookup_function_entry(probe_ctx.rip).unwrap();
        let ures = virtual_unwind(UNW_FLAG_EHANDLER as u32, base, probe_ctx.rip, &inner_rf, &mut probe_ctx);
        assert_eq!(probe_ctx.rbx, 0x1122_3344_5566_7788);
        assert_eq!(probe_ctx.rip, base + 0x2020);
        assert_eq!(ures.handler, (base + 0x3000) as usize);

        // 2. Dispatch exception across both frames: outer __except filter accepts,
        //    RtlUnwindEx unwinds inner frame (running __finally!) and redirects ctx.rip to outer __except pad!
        FINALLY_CALLED.store(0, Ordering::SeqCst);
        FILTER_CALLED.store(0, Ordering::SeqCst);
        assert!(dispatch_exception(&mut rec, &mut ctx));
        assert_eq!(FILTER_CALLED.load(Ordering::SeqCst), 1);
        assert_eq!(FINALLY_CALLED.load(Ordering::SeqCst), 1);
        assert_eq!(ctx.rip, base + 0x2060);
        assert_eq!(ctx.rax, 0xDEAD_BEEF);
        assert_eq!(ctx.rbx, 0x1122_3344_5566_7788);

        // 3. Verify capture_context populates live RSP and RIP
        let mut live = Win64Context::default();
        capture_context(&mut live);
        assert_ne!(live.rsp, 0);
        assert_ne!(live.rip, 0);

        unregister_pdata(base);
        unsafe { munmap(img_ptr as *mut c_void, 0x8000) };
    }
}
