//! Authentic Windows x64 PEB, TEB, PEB_LDR_DATA, and hardware `gs:` installation
//! via `arch_prctl(ARCH_SET_GS)`.

use obuntu_win_platform::linux_exec::LinuxPlatform;
use obuntu_win_platform::{ExecPlatform, OsPlatform};
use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};

static TLS_TEMPLATES: OnceLock<Mutex<Vec<Vec<u8>>>> = OnceLock::new();

fn tls_templates() -> &'static Mutex<Vec<Vec<u8>>> {
    TLS_TEMPLATES.get_or_init(|| Mutex::new(Vec::new()))
}

/// Registers a loaded PE module's static `.tls` template and returns its `_tls_index`.
/// Also installs the slot into the current thread's `gs:[0x58]` TLS pointer array.
pub fn register_module_tls_template(template: Vec<u8>) -> u32 {
    let slot = {
        let mut g = tls_templates().lock().unwrap();
        let idx = g.len();
        g.push(template.clone());
        idx
    };
    CURRENT_TLS.with(|cell| {
        let mut st = cell.borrow_mut();
        if st.ptrs.len() <= slot {
            st.ptrs.resize(slot + 64, 0);
        }
        let boxed = template.into_boxed_slice();
        let ptr = boxed.as_ptr() as u64;
        st.blocks.push(boxed);
        st.ptrs[slot] = ptr;
        let arr_ptr = st.ptrs.as_ptr() as u64;
        drop(st);
        set_thread_local_storage_pointer(arr_ptr);
    });
    slot as u32
}

#[derive(Default)]
struct ThreadTlsStorage {
    ptrs: Vec<u64>,
    blocks: Vec<Box<[u8]>>,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct ListEntry {
    pub flink: u64,
    pub blink: u64,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct UnicodeString {
    pub length: u16,
    pub maximum_length: u16,
    pub _pad: u32,
    pub buffer: u64,
}

/// Windows x64 `PEB_LDR_DATA` (offsets match Windows 10/11 x64).
#[repr(C, align(16))]
pub struct PebLdrData {
    pub length: u32,
    pub initialized: u8,
    pub _pad0: [u8; 3],
    pub ss_handle: u64,
    pub in_load_order_module_list: ListEntry,
    pub in_memory_order_module_list: ListEntry,
    pub in_initialization_order_module_list: ListEntry,
}

/// Windows x64 `LDR_DATA_TABLE_ENTRY` (key fields at canonical Windows x64 offsets).
#[repr(C, align(16))]
pub struct LdrDataTableEntry {
    pub in_load_order_links: ListEntry,           // 0x00
    pub in_memory_order_links: ListEntry,         // 0x10
    pub in_initialization_order_links: ListEntry, // 0x20
    pub dll_base: u64,                            // 0x30
    pub entry_point: u64,                         // 0x38
    pub size_of_image: u32,                       // 0x40
    pub _pad0: u32,
    pub full_dll_name: UnicodeString,             // 0x48
    pub base_dll_name: UnicodeString,             // 0x58
}

/// Windows x64 `RTL_USER_PROCESS_PARAMETERS` (minimal canonical fields).
#[repr(C, align(16))]
pub struct RtlUserProcessParameters {
    pub maximum_length: u32,
    pub length: u32,
    pub flags: u32,
    pub debug_flags: u32,
    pub console_handle: u64,
    pub console_flags: u32,
    pub _pad0: u32,
    pub standard_input: u64,  // 0x20
    pub standard_output: u64, // 0x28
    pub standard_error: u64,  // 0x30
    pub _reserved: [u8; 0x28],
    pub image_path_name: UnicodeString, // 0x60
    pub command_line: UnicodeString,    // 0x70
    pub environment: u64,               // 0x80
}

/// Windows x64 `PEB` laid out at exact Windows 10/11 x64 field offsets.
#[repr(C, align(64))]
pub struct Peb64 {
    pub raw: [u8; 0x400],
}

impl Peb64 {
    pub fn new(image_base: u64, ldr_ptr: u64, params_ptr: u64, process_heap: u64) -> Box<Self> {
        let mut peb = Box::new(Self { raw: [0u8; 0x400] });
        peb.raw[0x02] = 0; // BeingDebugged = 0
        peb.write_u64(0x10, image_base);
        peb.write_u64(0x18, ldr_ptr);
        peb.write_u64(0x20, params_ptr);
        peb.write_u64(0x30, process_heap);
        peb.write_u32(0xA4, LinuxPlatform.cpu_count());
        peb.write_u32(0x118, 10); // OSMajorVersion = 10
        peb.write_u32(0x11C, 0);  // OSMinorVersion = 0
        peb.write_u16(0x120, 22631); // OSBuildNumber = Windows 11 23H2
        peb.write_u32(0x124, 2); // VER_PLATFORM_WIN32_NT
        peb
    }

    pub fn write_u16(&mut self, off: usize, v: u16) {
        self.raw[off..off + 2].copy_from_slice(&v.to_le_bytes());
    }
    pub fn write_u32(&mut self, off: usize, v: u32) {
        self.raw[off..off + 4].copy_from_slice(&v.to_le_bytes());
    }
    pub fn write_u64(&mut self, off: usize, v: u64) {
        self.raw[off..off + 8].copy_from_slice(&v.to_le_bytes());
    }
    pub fn set_image_base(&mut self, base: u64) {
        self.write_u64(0x10, base);
    }
}

/// Windows x64 `TEB` laid out at exact Windows 10/11 x64 offsets so `gs:[0x30]` (Self),
/// `gs:[0x60]` (PEB), `gs:[0x40]` (PID), `gs:[0x48]` (TID), `gs:[0x58]` (TLS array),
/// `gs:[0x68]` (LastErrorValue), and `gs:[0x1480]` (TlsSlots[64]) work natively!
#[repr(C, align(4096))]
pub struct Teb64 {
    pub raw: [u8; 0x2000],
}

impl Teb64 {
    pub fn new(peb_addr: u64, pid: u64, tid: u64) -> Box<Self> {
        let mut teb = Box::new(Self { raw: [0u8; 0x2000] });
        let self_addr = (&*teb as *const Self) as u64;
        // Stack bounds approximation from current stack pointer
        let sp = (&self_addr as *const u64) as u64;
        teb.write_u64(0x00, u64::MAX); // ExceptionList = -1
        teb.write_u64(0x08, (sp + 0x10_0000) & !0xFFF); // StackBase
        teb.write_u64(0x10, sp.saturating_sub(0x40_0000) & !0xFFF); // StackLimit
        teb.write_u64(0x30, self_addr); // NtTib.Self -> TEB*
        teb.write_u64(0x40, pid);       // ClientId.UniqueProcess
        teb.write_u64(0x48, tid);       // ClientId.UniqueThread
        teb.write_u64(0x60, peb_addr);  // ProcessEnvironmentBlock
        teb.write_u32(0x68, 0);         // LastErrorValue
        teb
    }

    pub fn write_u32(&mut self, off: usize, v: u32) {
        self.raw[off..off + 4].copy_from_slice(&v.to_le_bytes());
    }
    pub fn read_u32(&self, off: usize) -> u32 {
        u32::from_le_bytes(self.raw[off..off + 4].try_into().unwrap())
    }
    pub fn write_u64(&mut self, off: usize, v: u64) {
        self.raw[off..off + 8].copy_from_slice(&v.to_le_bytes());
    }
    pub fn read_u64(&self, off: usize) -> u64 {
        u64::from_le_bytes(self.raw[off..off + 8].try_into().unwrap())
    }

    pub fn set_tls_slot(&mut self, idx: u32, val: u64) -> bool {
        if idx < 64 {
            self.write_u64(0x1480 + (idx as usize) * 8, val);
            true
        } else {
            false
        }
    }

    pub fn get_tls_slot(&self, idx: u32) -> u64 {
        if idx < 64 {
            self.read_u64(0x1480 + (idx as usize) * 8)
        } else {
            0
        }
    }

    pub fn set_last_error(&mut self, err: u32) {
        self.write_u32(0x68, err);
    }

    pub fn last_error(&self) -> u32 {
        self.read_u32(0x68)
    }
}

static NEXT_TID: AtomicU32 = AtomicU32::new(1000);
static TLS_BITMAP: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

thread_local! {
    static CURRENT_TEB: RefCell<Option<Box<Teb64>>> = const { RefCell::new(None) };
    static CURRENT_TEB_PTR: Cell<*mut Teb64> = const { Cell::new(std::ptr::null_mut()) };
    static CURRENT_TID: Cell<u32> = const { Cell::new(0) };
    static CURRENT_TLS: RefCell<ThreadTlsStorage> = RefCell::new(ThreadTlsStorage::default());
}

static KUSD_IDLE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static KUSD_ACTIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub const KUSD_ADDR: usize = 0x7FFE_0000;

/// Signals whether the process is idle in a blocking GUI `poll(2)` wait so the
/// `KUSER_SHARED_DATA` clock updater relaxes from 64 Hz to 4 Hz (near-zero idle CPU).
#[inline]
pub fn set_kusd_idle(idle: bool) {
    KUSD_IDLE.store(idle, Ordering::Relaxed);
}

/// Synchronously refreshes `KUSER_SHARED_DATA` timestamps on demand (zero syscalls beyond vDSO).
#[inline]
pub fn refresh_kuser_shared_data() {
    if KUSD_ACTIVE.load(Ordering::Relaxed) {
        update_kusd_clocks(KUSD_ADDR);
    }
}

/// Maps the authentic Windows `KUSER_SHARED_DATA` page at fixed virtual address `0x7FFE_0000`
/// and populates initial timestamps synchronously with **ZERO background threads**!
/// The 64 KiB-stack adaptive clock updater thread is spawned lazily via
/// `ensure_kusd_ticker_started()` only when a runtime registers a VEH handler (Go/.NET/V8)
/// or spawns worker threads.
pub fn init_kuser_shared_data() {
    static INIT: OnceLock<()> = OnceLock::new();
    INIT.get_or_init(|| {
        let Ok(ptr) = LinuxPlatform.map_memory(KUSD_ADDR, 4096, obuntu_win_platform::MemProt::ReadWrite) else {
            return;
        };
        if (ptr as usize) != KUSD_ADDR {
            return;
        }
        let base = KUSD_ADDR;
        unsafe {
            std::ptr::write_bytes(ptr, 0, 4096);
            ((base + 0x004) as *mut u32).write_volatile(0x0FA0_0000);
            ((base + 0x260) as *mut u32).write_volatile(22631);
            ((base + 0x264) as *mut u32).write_volatile(1);
            ((base + 0x268) as *mut u8).write_volatile(1);
            ((base + 0x26C) as *mut u32).write_volatile(10);
            ((base + 0x270) as *mut u32).write_volatile(0);
            ((base + 0x2E8) as *mut u32).write_volatile(LinuxPlatform.cpu_count());
            ((base + 0x368) as *mut i64).write_volatile(10_000_000);
        }
        update_kusd_clocks(base);
        KUSD_ACTIVE.store(true, Ordering::Release);
    });
}

/// Lazily starts the 64 KiB-stack adaptive `KUSER_SHARED_DATA` clock ticker (64 Hz active / 4 Hz idle).
pub fn ensure_kusd_ticker_started() {
    if !KUSD_ACTIVE.load(Ordering::Acquire) {
        return;
    }
    static TICKER: OnceLock<()> = OnceLock::new();
    TICKER.get_or_init(|| {
        let _ = std::thread::Builder::new()
            .name("kusd-tick".into())
            .stack_size(64 * 1024)
            .spawn(move || {
                loop {
                    let ms = if KUSD_IDLE.load(Ordering::Relaxed) { 250 } else { 15 };
                    std::thread::sleep(std::time::Duration::from_millis(ms));
                    update_kusd_clocks(KUSD_ADDR);
                }
            });
    });
}

fn update_kusd_clocks(base: usize) {
    let mono_100ns = LinuxPlatform.monotonic_nanos() / 100;
    let wall_100ns = LinuxPlatform.wall_windows_filetime();
    let ticks_ms = mono_100ns / 10_000;
    // KSYSTEM_TIME layout (12 bytes): LowPart (u32), High1Time (i32), High2Time (i32)
    // Go reads High1Time, LowPart, High2Time in a lock-free loop until High1 == High2!
    let write_ksystime = |off: usize, val: u64| unsafe {
        let lo = (val & 0xFFFF_FFFF) as u32;
        let hi = (val >> 32) as i32;
        ((base + off + 8) as *mut i32).write_volatile(hi);
        std::sync::atomic::fence(Ordering::Release);
        ((base + off) as *mut u32).write_volatile(lo);
        std::sync::atomic::fence(Ordering::Release);
        ((base + off + 4) as *mut i32).write_volatile(hi);
    };
    write_ksystime(0x008, mono_100ns); // InterruptTime
    write_ksystime(0x014, wall_100ns); // SystemTime
    write_ksystime(0x020, 0);          // TimeZoneBias (UTC)
    write_ksystime(0x320, ticks_ms);   // TickCount
}

/// Installs a live Windows x64 TEB into the current thread's `gs:` segment register via
/// `arch_prctl(ARCH_SET_GS)`, populates per-thread `.tls` copies at `gs:[0x58]`,
/// and returns the assigned Windows thread ID.
pub fn init_thread_teb(peb_addr: u64, pid: u32) -> Result<u32, String> {
    init_kuser_shared_data();
    let tid = NEXT_TID.fetch_add(4, Ordering::Relaxed);
    let mut teb = Teb64::new(peb_addr, pid as u64, tid as u64);
    // Clone every loaded module's static `.tls` template for this thread!
    let templates = tls_templates().lock().unwrap().clone();
    let arr_ptr = CURRENT_TLS.with(|cell| {
        let mut st = cell.borrow_mut();
        st.blocks.clear();
        st.ptrs.clear();
        st.ptrs.resize(templates.len().max(64), 0);
        for (i, tpl) in templates.into_iter().enumerate() {
            let boxed = tpl.into_boxed_slice();
            st.ptrs[i] = boxed.as_ptr() as u64;
            st.blocks.push(boxed);
        }
        st.ptrs.as_ptr() as u64
    });
    teb.write_u64(0x58, arr_ptr);

    let teb_addr = (&*teb as *const Teb64) as usize;
    LinuxPlatform.install_teb_gs(teb_addr)?;
    CURRENT_TEB_PTR.with(|p| p.set(teb_addr as *mut Teb64));
    CURRENT_TEB.with(|cell| {
        *cell.borrow_mut() = Some(teb);
    });
    CURRENT_TID.with(|c| c.set(tid));
    Ok(tid)
}

pub fn set_thread_local_storage_pointer(tls_array_ptr: u64) {
    CURRENT_TEB_PTR.with(|p| {
        let ptr = p.get();
        if !ptr.is_null() {
            unsafe { (*ptr).write_u64(0x58, tls_array_ptr) };
        }
    });
}

#[inline]
pub fn current_tid() -> u32 {
    CURRENT_TID.with(|c| {
        let v = c.get();
        if v != 0 { v } else { 1000 }
    })
}

#[inline]
pub fn set_last_error(code: u32) {
    CURRENT_TEB_PTR.with(|p| {
        let ptr = p.get();
        if !ptr.is_null() {
            unsafe { ((ptr as *mut u8).add(0x68) as *mut u32).write_unaligned(code) };
        }
    });
}

#[inline]
pub fn get_last_error() -> u32 {
    CURRENT_TEB_PTR.with(|p| {
        let ptr = p.get();
        if !ptr.is_null() {
            unsafe { ((ptr as *const u8).add(0x68) as *const u32).read_unaligned() }
        } else {
            0
        }
    })
}

pub fn tls_alloc() -> u32 {
    loop {
        let cur = TLS_BITMAP.load(Ordering::Acquire);
        let free = (!cur).trailing_zeros();
        if free >= 64 {
            return u32::MAX; // TLS_OUT_OF_INDEXES
        }
        let next = cur | (1u64 << free);
        if TLS_BITMAP
            .compare_exchange(cur, next, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            return free;
        }
    }
}

pub fn tls_free(idx: u32) -> bool {
    if idx >= 64 {
        return false;
    }
    TLS_BITMAP.fetch_and(!(1u64 << idx), Ordering::AcqRel);
    true
}

#[inline]
pub fn tls_set_value(idx: u32, val: u64) -> bool {
    if idx >= 64 {
        return false;
    }
    CURRENT_TEB_PTR.with(|p| {
        let ptr = p.get();
        if !ptr.is_null() {
            unsafe { ((ptr as *mut u8).add(0x1480 + (idx as usize) * 8) as *mut u64).write_unaligned(val) };
            true
        } else {
            false
        }
    })
}

#[inline]
pub fn tls_get_value(idx: u32) -> u64 {
    if idx >= 64 {
        return 0;
    }
    CURRENT_TEB_PTR.with(|p| {
        let ptr = p.get();
        if !ptr.is_null() {
            unsafe { ((ptr as *const u8).add(0x1480 + (idx as usize) * 8) as *const u64).read_unaligned() }
        } else {
            0
        }
    })
}

/// Initializes a circular doubly-linked `LIST_ENTRY` head.
pub fn init_list_head(head: *mut ListEntry) {
    let addr = head as u64;
    unsafe {
        (*head).flink = addr;
        (*head).blink = addr;
    }
}

/// Appends `entry` to the tail of a `LIST_ENTRY` circular list.
///
/// # Safety
/// Both `head` and `entry` must be valid pinned pointers for the lifetime of the PEB.
pub unsafe fn list_insert_tail(head: *mut ListEntry, entry: *mut ListEntry) {
    let head_addr = head as u64;
    let entry_addr = entry as u64;
    let old_blink = unsafe { (*head).blink } as *mut ListEntry;
    unsafe {
        (*entry).flink = head_addr;
        (*entry).blink = old_blink as u64;
        (*old_blink).flink = entry_addr;
        (*head).blink = entry_addr;
    }
}
