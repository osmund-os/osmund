//! Native Linux `HostExec`: W^X `mmap`/`mprotect`, zero-copy file mappings,
//! `sigaction`/`sigaltstack`, `%gs` Darwin TLS via `arch_prctl`, and `dlopen`/`dlsym`.

use crate::exec::{
    AltStackGuard, FaultAction, FaultHandler, FaultInfo, FileMapping, HostAbi, HostExec, LibHandle,
    MemProt,
};
use std::cell::Cell;
use std::ffi::{c_char, c_int, c_void, CString};
use std::fs::File;
use std::os::unix::io::AsRawFd;
use std::sync::atomic::{AtomicUsize, Ordering};

const PROT_NONE: c_int = 0;
const PROT_READ: c_int = 1;
const PROT_WRITE: c_int = 2;
const PROT_EXEC: c_int = 4;
const MAP_PRIVATE: c_int = 0x02;
const MAP_ANONYMOUS: c_int = 0x20;
const RTLD_LAZY: c_int = 0x001;
const RTLD_LOCAL: c_int = 0x000;
const RTLD_GLOBAL: c_int = 0x100;
const SS_DISABLE: c_int = 2;
const SIGSEGV: c_int = 11;
const SIGBUS: c_int = 7;
const SIGILL: c_int = 4;
const SIGFPE: c_int = 8;
const SA_SIGINFO: usize = 0x0000_0004;
const SA_ONSTACK: usize = 0x0800_0000;
const SC_PAGESIZE: c_int = 30;

#[repr(C)]
struct StackT {
    ss_sp: *mut c_void,
    ss_flags: c_int,
    ss_size: usize,
}

#[repr(C)]
struct SigSet {
    val: [usize; 16],
}

#[repr(C)]
struct SigAction {
    sa_sigaction: usize,
    sa_flags: usize,
    sa_restorer: usize,
    sa_mask: SigSet,
}

#[repr(C)]
struct SigInfo {
    si_signo: c_int,
    si_errno: c_int,
    si_code: c_int,
    _pad: c_int,
    si_addr: *mut c_void,
}

unsafe extern "C" {
    fn mmap(addr: *mut u8, len: usize, prot: c_int, flags: c_int, fd: c_int, off: i64) -> *mut u8;
    fn mprotect(addr: *mut u8, len: usize, prot: c_int) -> c_int;
    fn munmap(addr: *mut u8, len: usize) -> c_int;
    fn sysconf(name: c_int) -> isize;
    fn sigaltstack(ss: *const StackT, old: *mut StackT) -> c_int;
    fn sigaction(sig: c_int, act: *const SigAction, old: *mut SigAction) -> c_int;
    fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
    #[cfg(target_arch = "x86_64")]
    fn syscall(num: i64, ...) -> i64;
}

static FAULT_HANDLER: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    static DARWIN_TLS_BASE: Cell<usize> = const { Cell::new(0) };
}

fn to_linux_prot(prot: MemProt) -> c_int {
    match prot {
        MemProt::None => PROT_NONE,
        MemProt::Read => PROT_READ,
        MemProt::ReadWrite => PROT_READ | PROT_WRITE,
        MemProt::ReadExec => PROT_READ | PROT_EXEC,
    }
}

fn align_up(n: usize, page: usize) -> usize {
    let p = page.max(4096);
    (n.max(1) + p - 1) & !(p - 1)
}

unsafe fn unmap_file_view(ptr: *mut u8, len: usize, _aux: usize) {
    unsafe {
        munmap(ptr, len);
    }
}

unsafe fn release_alt_stack(ptr: *mut c_void, len: usize) {
    if ptr.is_null() {
        return;
    }
    let ss = StackT { ss_sp: std::ptr::null_mut(), ss_flags: SS_DISABLE, ss_size: 0 };
    unsafe {
        sigaltstack(&ss, std::ptr::null_mut());
        munmap(ptr as *mut u8, len);
    }
}

extern "C" fn linux_fault_trampoline(sig: c_int, info: *const SigInfo, uctx: *mut c_void) {
    let raw = FAULT_HANDLER.load(Ordering::Acquire);
    if raw == 0 {
        std::process::abort();
    }
    let handler: FaultHandler = unsafe { std::mem::transmute(raw) };
    let addr = if info.is_null() { 0 } else { unsafe { (*info).si_addr as u64 } };
    // On Linux x86_64 ucontext_t: uc_mcontext.gregs[REG_RIP (16)] is at offset 168,
    // gregs[REG_ERR (19)] is at offset 192 (bit 1 = write fault).
    let (ip, is_write) = if !uctx.is_null() && cfg!(target_arch = "x86_64") {
        let base = uctx as *const u8;
        let rip = unsafe { *(base.add(168) as *const u64) };
        let err = unsafe { *(base.add(192) as *const u64) };
        (rip, (err & 2) != 0)
    } else {
        (0, false)
    };
    let fi = FaultInfo { ip, addr, code: sig as u32, is_write };
    if handler(&fi) == FaultAction::ContinueSearch {
        std::process::abort();
    }
}

pub struct LinuxExec {
    page_size: usize,
}

impl LinuxExec {
    pub fn new() -> Self {
        let ps = unsafe { sysconf(SC_PAGESIZE) };
        let page_size = if ps > 0 { ps as usize } else { 4096 };
        Self { page_size }
    }
}

impl Default for LinuxExec {
    fn default() -> Self {
        Self::new()
    }
}

impl HostExec for LinuxExec {
    fn native_abi(&self) -> HostAbi {
        HostAbi::SysV64
    }

    fn page_size(&self) -> usize {
        self.page_size
    }

    fn alloc_pages(&self, len: usize, prot: MemProt) -> Result<*mut u8, String> {
        let aligned = align_up(len, self.page_size);
        let p = unsafe {
            mmap(
                std::ptr::null_mut(),
                aligned,
                to_linux_prot(prot),
                MAP_PRIVATE | MAP_ANONYMOUS,
                -1,
                0,
            )
        };
        if p.is_null() || p as isize == -1 {
            return Err(format!("linux mmap({aligned}, {prot:?}) failed: {}", std::io::Error::last_os_error()));
        }
        Ok(p)
    }

    unsafe fn protect_pages(&self, ptr: *mut u8, len: usize, prot: MemProt) -> Result<(), String> {
        if ptr.is_null() || len == 0 {
            return Ok(());
        }
        let aligned = align_up(len, self.page_size);
        let rc = unsafe { mprotect(ptr, aligned, to_linux_prot(prot)) };
        if rc != 0 {
            return Err(format!("linux mprotect({aligned}, {prot:?}) failed: {}", std::io::Error::last_os_error()));
        }
        Ok(())
    }

    unsafe fn free_pages(&self, ptr: *mut u8, len: usize) -> Result<(), String> {
        if ptr.is_null() || len == 0 {
            return Ok(());
        }
        let aligned = align_up(len, self.page_size);
        let rc = unsafe { munmap(ptr, aligned) };
        if rc != 0 {
            return Err(format!("linux munmap({aligned}) failed: {}", std::io::Error::last_os_error()));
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
            return Ok(unsafe { FileMapping::from_raw(std::ptr::null_mut(), 0, 0, unmap_file_view) });
        }
        let aligned = align_up(len, self.page_size);
        let p = unsafe {
            mmap(
                std::ptr::null_mut(),
                aligned,
                to_linux_prot(prot),
                MAP_PRIVATE,
                file.as_raw_fd(),
                offset as i64,
            )
        };
        if p.is_null() || p as isize == -1 {
            return Err(format!(
                "linux file mmap(off={offset}, len={aligned}, {prot:?}) failed: {}",
                std::io::Error::last_os_error()
            ));
        }
        Ok(unsafe { FileMapping::from_raw(p, aligned, 0, unmap_file_view) })
    }

    fn install_fault_handler(&self, handler: FaultHandler) -> Result<(), String> {
        FAULT_HANDLER.store(handler as usize, Ordering::Release);
        let sa = SigAction {
            sa_sigaction: linux_fault_trampoline as *const () as usize,
            sa_flags: SA_SIGINFO | SA_ONSTACK,
            sa_restorer: 0,
            sa_mask: SigSet { val: [0; 16] },
        };
        for sig in [SIGSEGV, SIGBUS, SIGILL, SIGFPE] {
            let rc = unsafe { sigaction(sig, &sa, std::ptr::null_mut()) };
            if rc != 0 {
                return Err(format!("sigaction({sig}) failed: {}", std::io::Error::last_os_error()));
            }
        }
        Ok(())
    }

    fn install_thread_alt_stack(&self, stack_bytes: usize) -> Result<AltStackGuard, String> {
        let len = align_up(stack_bytes.max(16384), self.page_size);
        let mem = self.alloc_pages(len, MemProt::ReadWrite)?;
        let ss = StackT { ss_sp: mem as *mut c_void, ss_flags: 0, ss_size: len };
        if unsafe { sigaltstack(&ss, std::ptr::null_mut()) } != 0 {
            let err = std::io::Error::last_os_error();
            let _ = unsafe { self.free_pages(mem, len) };
            return Err(format!("sigaltstack failed: {err}"));
        }
        Ok(AltStackGuard::new(mem as *mut c_void, len, Some(release_alt_stack)))
    }

    fn set_darwin_tls_base(&self, base: *mut usize) -> Result<(), String> {
        #[cfg(target_arch = "x86_64")]
        {
            const SYS_ARCH_PRCTL: i64 = 158;
            const ARCH_SET_GS: i64 = 0x1001;
            let rc = unsafe { syscall(SYS_ARCH_PRCTL, ARCH_SET_GS, base as usize) };
            if rc != 0 {
                return Err(format!("arch_prctl(ARCH_SET_GS) failed: {}", std::io::Error::last_os_error()));
            }
        }
        let _ = DARWIN_TLS_BASE.try_with(|c| c.set(base as usize));
        Ok(())
    }

    fn get_darwin_tls_base(&self) -> *mut usize {
        DARWIN_TLS_BASE.try_with(|c| c.get()).unwrap_or(0) as *mut usize
    }

    fn open_library(&self, name: &str, global: bool) -> Result<LibHandle, String> {
        let cname = CString::new(name).map_err(|_| format!("invalid library name: {name}"))?;
        let flags = RTLD_LAZY | if global { RTLD_GLOBAL } else { RTLD_LOCAL };
        let h = unsafe { dlopen(cname.as_ptr(), flags) };
        if h.is_null() {
            return Err(format!("dlopen({name}) returned null"));
        }
        Ok(LibHandle(h as usize))
    }

    fn get_symbol(&self, lib: LibHandle, symbol: &str) -> Option<usize> {
        let bytes = symbol.as_bytes();
        if bytes.contains(&0) {
            return None;
        }
        let p = if bytes.len() < 256 {
            let mut stack = [0u8; 256];
            stack[..bytes.len()].copy_from_slice(bytes);
            unsafe { dlsym(lib.as_ptr(), stack.as_ptr() as *const c_char) }
        } else {
            let cname = CString::new(bytes).ok()?;
            unsafe { dlsym(lib.as_ptr(), cname.as_ptr()) }
        };
        (!p.is_null()).then_some(p as usize)
    }

    fn close_library(&self, lib: LibHandle) {
        if !lib.is_null() {
            unsafe {
                dlclose(lib.as_ptr());
            }
        }
    }
}
