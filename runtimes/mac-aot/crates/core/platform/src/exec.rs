//! `HostExec`: W^X executable memory, zero-copy file mappings, fault/signal handling,
//! per-thread Darwin TLS, dynamic library loading, and host calling-convention identity.

use std::ffi::c_void;
use std::fs::File;

/// Host x86_64 calling convention.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostAbi {
    /// System V AMD64 ABI (Linux, macOS, BSD).
    SysV64,
    /// Microsoft x64 ABI (Windows: `rcx, rdx, r8, r9`, 32-byte shadow space, callee-saved `rsi/rdi/xmm6-15`).
    Win64,
}

impl HostAbi {
    /// Returns the compile-time host ABI for the current build target.
    #[inline]
    pub const fn current() -> Self {
        #[cfg(target_os = "windows")]
        {
            Self::Win64
        }
        #[cfg(not(target_os = "windows"))]
        {
            Self::SysV64
        }
    }
}

/// Strictly W^X-compliant memory page protection.
///
/// Notice `RWX` is intentionally absent — executable code is always written to `ReadWrite`
/// and transitioned to `ReadExec` (or file-mapped directly as `ReadExec`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemProt {
    None,
    Read,
    ReadWrite,
    ReadExec,
}

/// An opaque handle to a dynamically loaded host library (`dlopen` / `LoadLibraryW`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LibHandle(pub usize);

impl LibHandle {
    pub const NULL: Self = Self(0);
    #[inline]
    pub fn is_null(self) -> bool {
        self.0 == 0
    }
    #[inline]
    pub fn as_ptr(self) -> *mut c_void {
        self.0 as *mut c_void
    }
}

/// Information passed to a platform-independent fault/exception handler.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct FaultInfo {
    /// Faulting instruction pointer (`RIP`).
    pub ip: u64,
    /// Faulting memory address (`si_addr` / `ExceptionInformation[1]`).
    pub addr: u64,
    /// OS-specific signal or NTSTATUS exception code.
    pub code: u32,
    /// True if the fault was a write access violation.
    pub is_write: bool,
}

/// Action returned by a fault handler.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FaultAction {
    /// Resume execution (caller updated machine context / mapped page).
    ContinueExecution,
    /// Propagate to the next handler or default crash behavior.
    ContinueSearch,
}

pub type FaultHandler = extern "C" fn(&FaultInfo) -> FaultAction;

/// RAII guard for a per-thread alternate fault stack (`sigaltstack` on Linux,
/// `SetThreadStackGuarantee` on Windows).
pub struct AltStackGuard {
    ptr: *mut c_void,
    len: usize,
    release: Option<unsafe fn(*mut c_void, usize)>,
}

unsafe impl Send for AltStackGuard {}

impl AltStackGuard {
    pub fn new(ptr: *mut c_void, len: usize, release: Option<unsafe fn(*mut c_void, usize)>) -> Self {
        Self { ptr, len, release }
    }

    pub fn empty() -> Self {
        Self { ptr: std::ptr::null_mut(), len: 0, release: None }
    }

    pub fn as_ptr(&self) -> *mut c_void {
        self.ptr
    }
}

impl Drop for AltStackGuard {
    fn drop(&mut self) {
        if let Some(rel) = self.release.take() {
            unsafe { rel(self.ptr, self.len) };
        }
        self.ptr = std::ptr::null_mut();
        self.len = 0;
    }
}

/// RAII zero-copy file-backed memory mapping (`mmap(MAP_PRIVATE)` on Linux,
/// `CreateFileMappingW` + `MapViewOfFile` on Windows).
pub struct FileMapping {
    ptr: *mut u8,
    len: usize,
    aux_handle: usize,
    unmap: unsafe fn(*mut u8, usize, usize),
}

unsafe impl Send for FileMapping {}
unsafe impl Sync for FileMapping {}

impl FileMapping {
    /// Construct a `FileMapping` from raw OS mapping pointers and an unmap callback.
    ///
    /// # Safety
    /// `ptr` must remain valid for `len` bytes until `unmap(ptr, len, aux_handle)` runs.
    pub unsafe fn from_raw(
        ptr: *mut u8,
        len: usize,
        aux_handle: usize,
        unmap: unsafe fn(*mut u8, usize, usize),
    ) -> Self {
        Self { ptr, len, aux_handle, unmap }
    }

    #[inline]
    pub fn as_ptr(&self) -> *mut u8 {
        self.ptr
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.len
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// View the mapped bytes as a read-only slice.
    #[inline]
    pub fn as_slice(&self) -> &[u8] {
        if self.ptr.is_null() || self.len == 0 {
            &[]
        } else {
            unsafe { std::slice::from_raw_parts(self.ptr, self.len) }
        }
    }

    /// Release ownership of the mapping without unmapping it, returning `(ptr, len, aux_handle)`.
    pub fn into_raw(mut self) -> (*mut u8, usize, usize) {
        let out = (self.ptr, self.len, self.aux_handle);
        self.ptr = std::ptr::null_mut();
        self.len = 0;
        self.aux_handle = 0;
        out
    }
}

impl Drop for FileMapping {
    fn drop(&mut self) {
        if !self.ptr.is_null() && self.len > 0 {
            unsafe { (self.unmap)(self.ptr, self.len, self.aux_handle) };
        }
        self.ptr = std::ptr::null_mut();
        self.len = 0;
        self.aux_handle = 0;
    }
}

/// Narrow Host Execution delegate: W^X memory, zero-copy file views, fault handling,
/// Darwin TLS base arming, dynamic library loading, and ABI identification.
pub trait HostExec: Send + Sync + 'static {
    /// Native x86_64 calling convention of the host OS.
    fn native_abi(&self) -> HostAbi;

    /// Host VM page size in bytes (4096 on x86_64 Linux & Windows).
    fn page_size(&self) -> usize;

    /// Allocate `len` bytes (rounded up to page boundary) of anonymous private memory.
    fn alloc_pages(&self, len: usize, prot: MemProt) -> Result<*mut u8, String>;

    /// Transition page protection of an existing mapping (strictly W^X).
    ///
    /// # Safety
    /// `ptr..ptr+len` must refer to valid allocated pages owned by the caller.
    unsafe fn protect_pages(&self, ptr: *mut u8, len: usize, prot: MemProt) -> Result<(), String>;

    /// Release pages allocated by `alloc_pages`.
    ///
    /// # Safety
    /// `ptr` and `len` must match a prior `alloc_pages` call and not be used afterward.
    unsafe fn free_pages(&self, ptr: *mut u8, len: usize) -> Result<(), String>;

    /// Zero-copy map a byte range of an open file into the process address space.
    /// `ReadWrite` maps copy-on-write (`MAP_PRIVATE` / `FILE_MAP_COPY`); `ReadExec` maps RX.
    fn map_file_view(
        &self,
        file: &File,
        offset: u64,
        len: usize,
        prot: MemProt,
    ) -> Result<FileMapping, String>;

    /// Install a process-wide hardware fault handler (SIGSEGV/SIGBUS vs VEH).
    fn install_fault_handler(&self, handler: FaultHandler) -> Result<(), String>;

    /// Install an alternate stack / stack guarantee for the calling thread.
    fn install_thread_alt_stack(&self, stack_bytes: usize) -> Result<AltStackGuard, String>;

    /// Arm the current thread's Darwin TLS slot base (`arch_prctl(ARCH_SET_GS)` on Linux,
    /// Win32 TLS slot on Windows).
    fn set_darwin_tls_base(&self, base: *mut usize) -> Result<(), String>;

    /// Read the current thread's Darwin TLS slot base.
    fn get_darwin_tls_base(&self) -> *mut usize;

    /// Dynamically open a shared library (`.so` on Linux, `.dll` on Windows).
    fn open_library(&self, name: &str, global: bool) -> Result<LibHandle, String>;

    /// Resolve a symbol address from an open library handle (or `LibHandle::NULL` for global scope).
    fn get_symbol(&self, lib: LibHandle, symbol: &str) -> Option<usize>;

    /// Close a dynamically opened library handle.
    fn close_library(&self, lib: LibHandle);
}
