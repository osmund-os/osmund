//! Contiguous VA-faithful PE loader, base relocations, strict W^X section protection,
//! IAT & delay-load & forwarder linking, recursive DLL loading, PEB LDR registration,
//! TLS callbacks, `DllMain`, and native / AOT execution.

use crate::peb_teb::{self, LdrDataTableEntry, UnicodeString};
use crate::seh;
use crate::WinRuntime;
#[cfg(not(target_arch = "aarch64"))]
use obuntu_win_aot_compiler::arm64_aot::Arm64WinContext;
use obuntu_win_aot_compiler::{x86_aot::X86GuestContext, WxThunkPool};
use obuntu_win_pe::{
    ImportSymbol, PeArch, PeFile, REL_BASED_DIR64, REL_BASED_HIGH, REL_BASED_HIGHLOW, REL_BASED_LOW,
};
use obuntu_win_platform::{ExecPlatform, MemProt, HOST_PLATFORM};
use std::collections::HashMap;
#[cfg(unix)]
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

#[cfg(unix)]
struct MmapPeFile {
    _file: std::fs::File,
    ptr: *mut u8,
    len: usize,
}

#[cfg(unix)]
unsafe impl Send for MmapPeFile {}
#[cfg(unix)]
unsafe impl Sync for MmapPeFile {}

#[cfg(unix)]
impl MmapPeFile {
    fn open(path: &Path) -> Result<Self, String> {
        extern "C" {
            fn mmap(
                addr: *mut std::ffi::c_void,
                length: usize,
                prot: std::ffi::c_int,
                flags: std::ffi::c_int,
                fd: std::ffi::c_int,
                offset: i64,
            ) -> *mut std::ffi::c_void;
        }
        let file = std::fs::File::open(path).map_err(|e| format!("read {}: {e}", path.display()))?;
        let len = file.metadata().map_err(|e| format!("stat {}: {e}", path.display()))?.len() as usize;
        if len == 0 {
            return Err(format!("empty PE file: {}", path.display()));
        }
        // PROT_READ (1), MAP_PRIVATE (2)
        let p = unsafe { mmap(std::ptr::null_mut(), len, 1, 2, file.as_raw_fd(), 0) };
        if p.is_null() || p as isize == -1 {
            return Err(format!("mmap {} failed", path.display()));
        }
        Ok(Self { _file: file, ptr: p as *mut u8, len })
    }

    #[inline]
    fn as_slice(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.ptr, self.len) }
    }

    #[inline]
    fn raw_fd(&self) -> std::ffi::c_int {
        self._file.as_raw_fd()
    }

    fn into_file(self) -> std::fs::File {
        // Clone the fd cleanly before Drop unmaps the temporary read-only PE mmap!
        self._file.try_clone().expect("dup PE fd")
    }
}

#[cfg(unix)]
impl Drop for MmapPeFile {
    fn drop(&mut self) {
        extern "C" {
            fn munmap(addr: *mut std::ffi::c_void, len: usize) -> std::ffi::c_int;
        }
        unsafe { munmap(self.ptr as *mut std::ffi::c_void, self.len) };
    }
}

#[cfg(not(unix))]
struct MmapPeFile {
    _file: std::fs::File,
    bytes: Vec<u8>,
}

#[cfg(not(unix))]
impl MmapPeFile {
    fn open(path: &Path) -> Result<Self, String> {
        let file = std::fs::File::open(path).map_err(|e| format!("read {}: {e}", path.display()))?;
        let bytes = std::fs::read(path).map_err(|e| format!("read {}: {e}", path.display()))?;
        if bytes.is_empty() {
            return Err(format!("empty PE file: {}", path.display()));
        }
        Ok(Self { _file: file, bytes })
    }

    #[inline]
    fn as_slice(&self) -> &[u8] {
        &self.bytes
    }

    #[inline]
    fn raw_fd(&self) -> std::ffi::c_int {
        -1
    }

    fn into_file(self) -> std::fs::File {
        self._file
    }
}

static MISSING_IMPORT_NAMES: OnceLock<Mutex<Vec<String>>> = OnceLock::new();
static MISSING_LOGGED: OnceLock<Mutex<std::collections::HashSet<usize>>> = OnceLock::new();

crate::win_abi_fn! {
    fn report_missing_import(idx: usize) -> usize {
        let logged = MISSING_LOGGED.get_or_init(|| Mutex::new(std::collections::HashSet::new()));
        if logged.lock().unwrap().insert(idx) {
            let names = MISSING_IMPORT_NAMES.get_or_init(|| Mutex::new(Vec::new()));
            let name = names
                .lock()
                .unwrap()
                .get(idx)
                .cloned()
                .unwrap_or_else(|| format!("unknown#{idx}"));
            eprintln!("[osmund-win-aot] MISSING IMPORT CALLED: {name}");
        }
        0
    }
}

fn alloc_missing_import_thunks_batch(pool: &mut WxThunkPool, labels: Vec<String>) -> Vec<usize> {
    if labels.is_empty() {
        return Vec::new();
    }
    let names = MISSING_IMPORT_NAMES.get_or_init(|| Mutex::new(Vec::new()));
    let start_idx = {
        let mut g = names.lock().unwrap();
        let start = g.len();
        g.extend(labels);
        start
    };
    let count = {
        let g = names.lock().unwrap();
        g.len() - start_idx
    };
    // Pack ALL missing-import stubs for this module into ONE single W^X allocation
    // (22 bytes per stub -> ~186 stubs per 4 KiB page instead of 1 page per stub!).
    const STUB_STRIDE: usize = 24;
    let mut code = Vec::with_capacity(count * STUB_STRIDE);
    let report_addr = (report_missing_import as *const () as u64).to_le_bytes();
    for i in 0..count {
        let idx = (start_idx + i) as u64;
        code.extend_from_slice(&[0x48, 0xB9]); // mov rcx, imm64
        code.extend_from_slice(&idx.to_le_bytes());
        code.extend_from_slice(&[0x48, 0xB8]); // mov rax, imm64
        code.extend_from_slice(&report_addr);
        code.extend_from_slice(&[0xFF, 0xE0, 0xCC, 0xCC]); // jmp rax; int3; int3 (24 bytes aligned)
    }
    if let Some(base) = pool.alloc_wx_code(&code) {
        (0..count).map(|i| base + i * STUB_STRIDE).collect()
    } else {
        vec![unresolved_stub as *const () as usize; count]
    }
}

#[derive(Debug, Clone)]
pub struct LoadedModule {
    pub name: String,
    pub host_path: PathBuf,
    pub arch: PeArch,
    pub base: usize,
    pub image_base: u64,
    pub size_of_image: usize,
    pub entry_va: usize,
    pub is_dll: bool,
    pub exports_by_name: HashMap<String, ExportTarget>,
    pub exports_by_ordinal: HashMap<u16, ExportTarget>,
    pub resolved_imports: usize,
    pub unresolved_imports: Vec<String>,
    pub aot_entry_ptr: Option<usize>,
}

/// Registered 32-bit x86 (WoW64) PE32 IAT slot metadata -> native Win64 shim address.
#[derive(Clone)]
struct Wow64ImportEntry {
    dll: String,
    name: String,
    win64_addr: usize,
}

static WOW64_IAT_TABLE: OnceLock<Mutex<HashMap<u32, Wow64ImportEntry>>> = OnceLock::new();

fn wow64_iat_table() -> &'static Mutex<HashMap<u32, Wow64ImportEntry>> {
    WOW64_IAT_TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

const WOW64_STACK_SIZE: usize = 0x10_0000; // 1 MiB guest stack
const WOW64_TEB_SIZE: usize = 0x1000;      // 4 KiB TEB32 page

#[derive(Debug, Clone)]
pub enum ExportTarget {
    Address(usize),
    Forwarder(String),
}

pub struct ModuleLoader {
    modules: HashMap<String, LoadedModule>,
    search_dirs: Vec<PathBuf>,
    aot_pool: WxThunkPool,
    /// Open file descriptors backing zero-overhead `pread` 16 KiB demand-paged sections (0 mmap RSS!).
    _backing_files: Vec<std::fs::File>,
    /// Pinned storage for PEB LDR entries & UTF-16 module names.
    _ldr_entries: Vec<Box<LdrDataTableEntry>>,
    _utf16_storage: Vec<Vec<u16>>,
}

impl ModuleLoader {
    pub fn new() -> Self {
        Self {
            modules: HashMap::new(),
            search_dirs: Vec::new(),
            aot_pool: WxThunkPool::new(),
            _backing_files: Vec::new(),
            _ldr_entries: Vec::new(),
            _utf16_storage: Vec::new(),
        }
    }

    pub fn add_search_dir(&mut self, dir: PathBuf) {
        if !self.search_dirs.contains(&dir) {
            self.search_dirs.push(dir);
        }
    }

    pub fn get_module_by_name(&self, name: &str) -> Option<&LoadedModule> {
        let key = normalize_mod_key(name);
        self.modules.get(&key)
    }

    pub fn get_module_by_base(&self, base: usize) -> Option<&LoadedModule> {
        self.modules.values().find(|m| m.base == base)
    }

    pub fn main_module(&self) -> Option<&LoadedModule> {
        self.modules.values().find(|m| !m.is_dll)
    }

    pub fn all_modules(&self) -> Vec<&LoadedModule> {
        self.modules.values().collect()
    }

    /// Loads a PE32 or PE32+ executable or DLL into contiguous VA memory with strict W^X,
    /// applies base relocations, resolves IAT & delay-load imports (loading dependent
    /// on-disk DLLs recursively when present), registers `.pdata` unwind tables, and
    /// populates PEB `LDR_DATA_TABLE_ENTRY`.
    pub fn load_pe_file(&mut self, rt: &WinRuntime, path: &Path) -> Result<LoadedModule, String> {
        // Zero-copy read-only mmap of PE image file (eliminates multi-MB temporary heap Vec!)
        let mapped_file = MmapPeFile::open(path)?;
        let bytes = mapped_file.as_slice();
        if let Some(dir) = path.parent() {
            self.add_search_dir(dir.to_path_buf());
        }
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("module.exe")
            .to_string();
        let key = normalize_mod_key(&name);
        if let Some(existing) = self.modules.get(&key) {
            return Ok(existing.clone());
        }

        let pe = PeFile::parse(bytes).map_err(|e| format!("PE parse {}: {e}", path.display()))?;
        let arch = pe.arch();
        let page_size = 4096usize;
        let image_size = align_up(pe.optional.size_of_image as usize, page_size).max(page_size);
        let preferred_image_base = pe.optional.image_base;

        // 1. Reserve contiguous VA region (prefer PE's ImageBase for zero-reloc native x64;
        //    for 32-bit x86 WoW64, reserve image + 1 MiB guest stack + 4 KiB TEB32 contiguously!)
        let hint = if arch == PeArch::X86_64 {
            preferred_image_base as usize
        } else {
            0
        };
        let alloc_size = if arch == PeArch::X86 {
            image_size + WOW64_STACK_SIZE + WOW64_TEB_SIZE
        } else {
            image_size
        };
        let base_ptr = HOST_PLATFORM.map_memory(hint, alloc_size, MemProt::ReadWrite)?;
        let base = base_ptr as usize;
        let delta = (base as i64).wrapping_sub(preferred_image_base as i64);

        // 2. Map headers & sections at exact RVAs.
        //    When loaded at preferred ImageBase (delta == 0) and a non-writable section is
        //    4 KiB file-aligned, map its full pages ZERO-COPY from the kernel page cache via
        //    MAP_FIXED|MAP_PRIVATE (so untouched .text/.rdata/.rsrc pages use 0 private dirty RSS!).
        let hdr_len = (pe.optional.size_of_headers as usize)
            .min(bytes.len())
            .min(image_size);
        unsafe {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), base_ptr, hdr_len);
        }
        extern "C" {
            fn mmap(
                addr: *mut std::ffi::c_void,
                length: usize,
                prot: std::ffi::c_int,
                flags: std::ffi::c_int,
                fd: std::ffi::c_int,
                offset: i64,
            ) -> *mut std::ffi::c_void;
        }
        // Pre-parse import tables so we know exact IAT/delay-IAT RVAs before mapping sections
        let mut all_imports = pe.imports().unwrap_or_default();
        all_imports.extend(pe.delay_imports().unwrap_or_default());

        // Track lazy-paged VA tails `(va_start, va_end, file_off, file_len, linux_prot)` so
        // untouched cold 16 KiB chunks use ZERO startup memcpy & ZERO RSS!
        const LAZY_CHUNK: usize = 16384;
        let mut lazy_ranges: Vec<(usize, usize, i64, usize, std::ffi::c_int)> = Vec::new();
        let mut lazy_sec_eager_end: Vec<Option<usize>> = vec![None; pe.sections.len()];

        for (sec_idx, sec) in pe.sections.iter().enumerate() {
            let va = sec.virtual_address as usize;
            let raw = pe.section_data(sec);
            let copy_len = raw.len().min(image_size.saturating_sub(va));
            let span = align_up(sec.mapped_size() as usize, page_size).min(image_size.saturating_sub(va));
            if copy_len == 0 || span == 0 {
                continue;
            }
            // Skip copying `.reloc` into live VA memory when delta == 0 (already parsed from MmapPeFile)
            if delta == 0 && sec.name == ".reloc" && !sec.is_executable() && !sec.is_writable() {
                lazy_sec_eager_end[sec_idx] = Some(0);
                continue;
            }
            let file_off = sec.pointer_to_raw_data as usize;
            let can_file_map = delta == 0
                && !sec.is_writable()
                && va % page_size == 0
                && file_off % page_size == 0
                && copy_len >= page_size
                && (sec.virtual_size as usize) <= copy_len;
            if can_file_map {
                let full_pages = copy_len & !(page_size - 1);
                // Map RW first so IAT patching (if IAT sits inside .rdata) works, then step 8 sets RX/R!
                // PROT_READ|PROT_WRITE (3), MAP_PRIVATE|MAP_FIXED (0x12)
                let p = unsafe {
                    mmap(
                        base_ptr.add(va) as *mut std::ffi::c_void,
                        full_pages,
                        3,
                        0x12,
                        mapped_file.raw_fd(),
                        file_off as i64,
                    )
                };
                if !p.is_null() && p as isize != -1 {
                    let rem = copy_len - full_pages;
                    if rem > 0 {
                        unsafe {
                            std::ptr::copy_nonoverlapping(
                                raw.as_ptr().add(full_pages),
                                base_ptr.add(va + full_pages),
                                rem,
                            );
                        }
                    }
                    continue;
                }
            }

            // Signal-safe 16 KiB `pread(fd)` demand paging for non-4K-file-aligned x64 PE sections when delta == 0:
            // Eagerly copy only the prefix containing any IAT/delay-IAT thunks (or first 16 KiB of `.data`),
            // and leave the cold tail untouched until first read/exec/write (ZERO duplicate mmap RSS!).
            let eligible_lazy = delta == 0
                && arch == PeArch::X86_64
                && va % page_size == 0
                && span >= LAZY_CHUNK * 2
                && (!sec.is_writable() || span >= 128 * 1024);
            if eligible_lazy {
                let mut max_eager = if sec.is_writable() { LAZY_CHUNK } else { 0usize };
                for imp_mod in &all_imports {
                    for entry in &imp_mod.entries {
                        let rva = entry.iat_rva as usize;
                        if rva >= va && rva < va + span {
                            max_eager = max_eager.max((rva - va) + 16);
                        }
                    }
                }
                let eager_end = align_up(max_eager, LAZY_CHUNK).min(span);
                let tail_span = span.saturating_sub(eager_end);
                if tail_span >= LAZY_CHUNK {
                    let eager_copy = eager_end.min(copy_len);
                    if eager_copy > 0 {
                        unsafe {
                            std::ptr::copy_nonoverlapping(raw.as_ptr(), base_ptr.add(va), eager_copy);
                        }
                    }
                    let tail_va = base + va + eager_end;
                    let tail_file_off = (file_off + eager_end) as i64;
                    let tail_file_len = copy_len.saturating_sub(eager_end);
                    let final_prot: std::ffi::c_int = if sec.is_executable() {
                        5 // PROT_READ | PROT_EXEC
                    } else if sec.is_writable() {
                        3 // PROT_READ | PROT_WRITE
                    } else {
                        1 // PROT_READ
                    };
                    lazy_ranges.push((tail_va, tail_va + tail_span, tail_file_off, tail_file_len, final_prot));
                    lazy_sec_eager_end[sec_idx] = Some(eager_end);
                    continue;
                }
            }

            unsafe {
                std::ptr::copy_nonoverlapping(raw.as_ptr(), base_ptr.add(va), copy_len);
            }
        }

        // 3. Apply base relocations if loaded at a different address than preferred ImageBase
        //    (Skip for 32-bit x86 WoW64: AOT guest code runs in its original 32-bit VA space
        //     with `guest_base = base - preferred_image_base`, keeping all 32-bit pointers valid!)
        if delta != 0 && arch != PeArch::X86 {
            if let Ok(relocs) = pe.relocations() {
                for rel in relocs {
                    let off = rel.rva as usize;
                    match rel.kind {
                        REL_BASED_DIR64 if off + 8 <= image_size => unsafe {
                            let p = base_ptr.add(off) as *mut u64;
                            let cur = p.read_unaligned();
                            p.write_unaligned(cur.wrapping_add(delta as u64));
                        },
                        REL_BASED_HIGHLOW if off + 4 <= image_size => unsafe {
                            let p = base_ptr.add(off) as *mut u32;
                            let cur = p.read_unaligned();
                            p.write_unaligned(cur.wrapping_add(delta as u32));
                        },
                        REL_BASED_HIGH if off + 2 <= image_size => unsafe {
                            let p = base_ptr.add(off) as *mut u16;
                            let cur = p.read_unaligned();
                            p.write_unaligned(cur.wrapping_add(((delta >> 16) & 0xFFFF) as u16));
                        },
                        REL_BASED_LOW if off + 2 <= image_size => unsafe {
                            let p = base_ptr.add(off) as *mut u16;
                            let cur = p.read_unaligned();
                            p.write_unaligned(cur.wrapping_add((delta & 0xFFFF) as u16));
                        },
                        _ => {}
                    }
                }
            }
        }

        // 4. Parse exports before resolving imports (allows cyclic DLL export lookup)
        let mut exports_by_name = HashMap::new();
        let mut exports_by_ordinal = HashMap::new();
        if let Ok(Some(exp_dir)) = pe.exports() {
            for e in exp_dir.entries {
                let target = if let Some(fwd) = e.forwarder {
                    ExportTarget::Forwarder(fwd)
                } else {
                    ExportTarget::Address(base + (e.rva as usize))
                };
                exports_by_ordinal.insert(e.ordinal, target.clone());
                if let Some(n) = e.name {
                    exports_by_name.insert(n, target);
                }
            }
        }

        // 5. Resolve IAT & delay-load imports (batch missing-import stubs into ONE W^X page!)
        let mut resolved_imports = 0usize;
        let mut unresolved_imports = Vec::new();
        let mut pending_missing: Vec<(usize, String)> = Vec::new();

        for imp_mod in all_imports {
            let dll_lower = imp_mod.dll_name.to_ascii_lowercase();
            // If this DLL exists next to the executable or in prefix System32 and is not
            // already built-in, load it recursively!
            if let Some(on_disk) = self.find_dll_on_disk(rt, &imp_mod.dll_name) {
                let _ = self.load_pe_file(rt, &on_disk);
            }

            for entry in imp_mod.entries {
                let iat_off = entry.iat_rva as usize;
                let sym_name_opt = match &entry.symbol {
                    ImportSymbol::Name { name, .. } => Some(name.clone()),
                    ImportSymbol::Ordinal(ord) => Some(format!("#{ord}")),
                };
                match self.resolve_import(rt, &dll_lower, &entry.symbol) {
                    Some(target_addr) => {
                        resolved_imports += 1;
                        if pe.optional.is_pe32_plus {
                            if iat_off + 8 <= image_size {
                                unsafe {
                                    (base_ptr.add(iat_off) as *mut u64).write_unaligned(target_addr as u64);
                                }
                            }
                        } else if iat_off + 4 <= image_size {
                            let iat_va32 = (preferred_image_base as u32).wrapping_add(entry.iat_rva);
                            unsafe {
                                (base_ptr.add(iat_off) as *mut u32).write_unaligned(iat_va32);
                            }
                            if let Some(sym_name) = sym_name_opt {
                                wow64_iat_table().lock().unwrap().insert(
                                    iat_va32,
                                    Wow64ImportEntry {
                                        dll: dll_lower.clone(),
                                        name: sym_name,
                                        win64_addr: target_addr,
                                    },
                                );
                            }
                        }
                    }
                    None => {
                        let label = match &entry.symbol {
                            ImportSymbol::Name { name, .. } => format!("{dll_lower}!{name}"),
                            ImportSymbol::Ordinal(ord) => format!("{dll_lower}!#{ord}"),
                        };
                        unresolved_imports.push(label.clone());
                        pending_missing.push((iat_off, label));
                    }
                }
            }
        }
        if !pending_missing.is_empty() {
            let labels: Vec<String> = pending_missing.iter().map(|(_, l)| l.clone()).collect();
            let addrs = alloc_missing_import_thunks_batch(&mut self.aot_pool, labels);
            for ((iat_off, _), target_addr) in pending_missing.into_iter().zip(addrs) {
                if pe.optional.is_pe32_plus {
                    if iat_off + 8 <= image_size {
                        unsafe {
                            (base_ptr.add(iat_off) as *mut u64).write_unaligned(target_addr as u64);
                        }
                    }
                } else if iat_off + 4 <= image_size {
                    unsafe {
                        (base_ptr.add(iat_off) as *mut u32).write_unaligned(target_addr as u32);
                    }
                }
            }
        }

        // 6. Zero-copy `.pdata` registration directly at the live mapped VA (`base + pdata_rva`)
        //    so `.pdata` stays untouched (0 RSS, 0 parse, 0 sort) unless an exception actually occurs!
        if let Some(pdata_dir) = pe.optional.data_directories.get(3) {
            let prva = pdata_dir.rva as usize;
            let psz = pdata_dir.size as usize;
            if prva != 0 && psz >= 12 && prva + psz <= image_size {
                seh::register_pdata_raw(
                    base as u64,
                    pe.optional.size_of_image,
                    base + prva,
                    psz / 12,
                );
            }
        }

        // 7. Compile or zero-copy mmap cached 64 KiB-aligned `.aot.elf` for x86 (32-bit) / ARM64
        let aot_entry_ptr = match arch {
            PeArch::X86 | PeArch::Arm64 => {
                // Content-hash PE bytes (FNV-1a 64-bit + len) for deterministic `.aot.elf` cache lookup
                let mut h = 0xcbf2_9ce4_8422_2325u64 ^ (bytes.len() as u64);
                for &b in bytes.iter().take(65536) {
                    h ^= b as u64;
                    h = h.wrapping_mul(0x0100_0000_01b3);
                }
                let cache_dir = std::env::var_os("XDG_CACHE_HOME")
                    .map(PathBuf::from)
                    .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))
                    .unwrap_or_else(|| PathBuf::from("/tmp"))
                    .join("osmund/win-aot/aot");
                let cache_file = cache_dir.join(format!("v2-{}-{h:016x}.aot.elf", arch.as_str()));
                if let Some((code_base, entry_off)) = self.aot_pool.map_aot_elf_rx(&cache_file) {
                    Some(code_base + (entry_off as usize))
                } else {
                    let art = obuntu_win_aot_compiler::compile_pe(&pe)
                        .map_err(|e| format!("AOT compile failed: {e}"))?;
                    if std::fs::create_dir_all(&cache_dir).is_ok() {
                        let _ = std::fs::write(&cache_file, art.to_aot_elf_bytes());
                    }
                    let code_base = self
                        .aot_pool
                        .alloc_wx_code(&art.native_text)
                        .ok_or_else(|| "failed to allocate W^X AOT page".to_string())?;
                    Some(code_base + (art.native_entry_offset as usize))
                }
            }
            _ => None,
        };

        // 8. Apply strict W^X protections per section (never RWX!), arming lazy 16 KiB demand tails PROT_NONE
        let _ = HOST_PLATFORM.protect_memory(base_ptr, align_up(hdr_len.max(1), page_size), MemProt::Read);
        for (sec_idx, sec) in pe.sections.iter().enumerate() {
            let start = align_down(sec.virtual_address as usize, page_size);
            let span = align_up(sec.mapped_size() as usize, page_size);
            if start + span > image_size || span == 0 {
                continue;
            }
            let prot = if sec.is_executable() {
                MemProt::ReadExec
            } else if sec.is_writable() {
                MemProt::ReadWrite
            } else {
                MemProt::Read
            };
            if let Some(eager_end) = lazy_sec_eager_end[sec_idx] {
                if eager_end > 0 {
                    let _ = HOST_PLATFORM.protect_memory(unsafe { base_ptr.add(start) }, eager_end, prot);
                }
                let tail_len = span.saturating_sub(eager_end);
                if tail_len > 0 {
                    let _ = HOST_PLATFORM.protect_memory(
                        unsafe { base_ptr.add(start + eager_end) },
                        tail_len,
                        MemProt::None,
                    );
                }
            } else {
                let _ = HOST_PLATFORM.protect_memory(unsafe { base_ptr.add(start) }, span, prot);
            }
        }

        // Unmap the temporary MmapPeFile right after reading headers/TLS, keeping ONLY the raw OS fd
        // for `pread` demand paging (ZERO duplicate file-mmap RSS!)
        let tls_opt = if arch == PeArch::X86_64 { pe.tls().ok().flatten() } else { None };
        let is_dll_flag = pe.is_dll();
        let entry_rva = pe.optional.entry_point_rva;
        drop(pe);
        if !lazy_ranges.is_empty() {
            let backing_file = mapped_file.into_file();
            #[cfg(unix)]
            let backing_fd = backing_file.as_raw_fd();
            #[cfg(not(unix))]
            let backing_fd: std::ffi::c_int = -1;
            self._backing_files.push(backing_file);
            for (va_s, va_e, foff, flen, fprot) in lazy_ranges {
                seh::register_lazy_pe_section(va_s, va_e, backing_fd, foff, flen, fprot);
            }
        } else {
            drop(mapped_file);
        }

        let entry_va = if entry_rva != 0 {
            base + (entry_rva as usize)
        } else {
            0
        };

        let module = LoadedModule {
            name: name.clone(),
            host_path: path.to_path_buf(),
            arch,
            base,
            image_base: preferred_image_base,
            size_of_image: image_size,
            entry_va,
            is_dll: is_dll_flag,
            exports_by_name,
            exports_by_ordinal,
            resolved_imports,
            unresolved_imports,
            aot_entry_ptr,
        };

        // 9. Register in PEB LDR linked list
        self.register_in_peb_ldr(rt, &module);

        // 10. Initialize PE static `.tls` template (write _tls_index + per-thread gs:[0x58] array) & invoke TLS callbacks
        if arch == PeArch::X86_64 {
            if let Some(tls) = tls_opt {
                let raw_start = (tls.raw_data_start_va as i64).wrapping_add(delta) as usize;
                let raw_end = (tls.raw_data_end_va as i64).wrapping_add(delta) as usize;
                let idx_va = (tls.address_of_index_va as i64).wrapping_add(delta) as usize;
                let raw_len = raw_end.saturating_sub(raw_start);
                let total_tls = raw_len.saturating_add(tls.size_of_zero_fill as usize).max(64);
                let mut block = vec![0u8; total_tls];
                if raw_len > 0 && raw_start >= base && raw_start + raw_len <= base + image_size {
                    unsafe {
                        std::ptr::copy_nonoverlapping(raw_start as *const u8, block.as_mut_ptr(), raw_len);
                    }
                }
                let slot = peb_teb::register_module_tls_template(block);
                if idx_va >= base && idx_va + 4 <= base + image_size {
                    unsafe { (idx_va as *mut u32).write_unaligned(slot) };
                }

                for cb_va in tls.callbacks_va {
                    let relocated = (cb_va as i64).wrapping_add(delta) as usize;
                    if relocated >= base && relocated < base + image_size {
                        crate::win_fn_alias!(type TlsCb = fn(usize, u32, usize););
                        let cb: TlsCb = unsafe { std::mem::transmute(relocated) };
                        cb(base, 1 /* DLL_PROCESS_ATTACH */, 0);
                    }
                }
            }
        }

        // 11. Invoke DllMain(DLL_PROCESS_ATTACH) if this is a loaded native x64 DLL
        if module.is_dll && module.arch == PeArch::X86_64 && module.entry_va != 0 {
            crate::win_fn_alias!(type DllMainFn = fn(usize, u32, usize) -> i32;);
            let dll_main: DllMainFn = unsafe { std::mem::transmute(module.entry_va) };
            let _ = dll_main(module.base, 1 /* DLL_PROCESS_ATTACH */, 0);
        }

        self.modules.insert(key, module.clone());
        Ok(module)
    }

    pub fn resolve_export_in_loaded(&self, rt: &WinRuntime, dll: &str, name: &str) -> Option<usize> {
        let key = normalize_mod_key(dll);
        let target = self.modules.get(&key)?.exports_by_name.get(name)?.clone();
        match target {
            ExportTarget::Address(a) => Some(a),
            ExportTarget::Forwarder(fwd) => self.resolve_forwarder(rt, &fwd),
        }
    }

    pub fn resolve_export_by_ordinal(&self, rt: &WinRuntime, dll: &str, ord: u16) -> Option<usize> {
        let key = normalize_mod_key(dll);
        let target = self.modules.get(&key)?.exports_by_ordinal.get(&ord)?.clone();
        match target {
            ExportTarget::Address(a) => Some(a),
            ExportTarget::Forwarder(fwd) => self.resolve_forwarder(rt, &fwd),
        }
    }

    fn resolve_import(&self, rt: &WinRuntime, dll: &str, sym: &ImportSymbol) -> Option<usize> {
        match sym {
            ImportSymbol::Name { name, .. } => {
                // Prefer loaded on-disk PE DLLs first (for app-bundled DLLs), then built-in native ABI
                if let Some(a) = self.resolve_export_in_loaded(rt, dll, name) {
                    return Some(a);
                }
                if let Some(a) = rt.symbols.resolve(dll, name) {
                    return Some(a);
                }
                // 32-bit x86 WoW64 stdcall decoration fallback: `_WriteFile@20` / `WriteFile@20` -> `WriteFile`
                if name.contains('@') {
                    let stripped = name.trim_start_matches('_');
                    if let Some(bare) = stripped.split('@').next() {
                        if !bare.is_empty() {
                            return self
                                .resolve_export_in_loaded(rt, dll, bare)
                                .or_else(|| rt.symbols.resolve(dll, bare));
                        }
                    }
                }
                None
            }
            ImportSymbol::Ordinal(ord) => self
                .resolve_export_by_ordinal(rt, dll, *ord)
                .or_else(|| rt.symbols.resolve_ordinal(dll, *ord)),
        }
    }

    fn resolve_forwarder(&self, rt: &WinRuntime, fwd: &str) -> Option<usize> {
        let (target_dll, target_sym) = fwd.split_once('.')?;
        let dll_with_ext = if target_dll.to_ascii_lowercase().ends_with(".dll") {
            target_dll.to_string()
        } else {
            format!("{target_dll}.dll")
        };
        if let Some(a) = self.resolve_export_in_loaded(rt, &dll_with_ext, target_sym) {
            return Some(a);
        }
        rt.symbols.resolve(&dll_with_ext, target_sym)
    }

    fn find_dll_on_disk(&self, rt: &WinRuntime, dll_name: &str) -> Option<PathBuf> {
        let lower = dll_name.to_ascii_lowercase();
        for dir in &self.search_dirs {
            if let Ok(rd) = std::fs::read_dir(dir) {
                for ent in rd.flatten() {
                    if ent.file_name().to_string_lossy().to_ascii_lowercase() == lower {
                        return Some(ent.path());
                    }
                }
            }
        }
        let sys32 = rt.vfs.drive_c().join("Windows/System32").join(dll_name);
        if sys32.exists() {
            return Some(sys32);
        }
        None
    }

    fn register_in_peb_ldr(&mut self, rt: &WinRuntime, module: &LoadedModule) {
        let win_full = rt.vfs.host_to_win(&module.host_path);
        let mut full_u16: Vec<u16> = win_full.encode_utf16().collect();
        full_u16.push(0);
        let mut base_u16: Vec<u16> = module.name.encode_utf16().collect();
        base_u16.push(0);

        let full_ptr = full_u16.as_ptr() as u64;
        let full_bytes = ((full_u16.len() - 1) * 2) as u16;
        let base_ptr = base_u16.as_ptr() as u64;
        let base_bytes = ((base_u16.len() - 1) * 2) as u16;

        let mut entry = Box::new(LdrDataTableEntry {
            in_load_order_links: Default::default(),
            in_memory_order_links: Default::default(),
            in_initialization_order_links: Default::default(),
            dll_base: module.base as u64,
            entry_point: module.entry_va as u64,
            size_of_image: module.size_of_image as u32,
            _pad0: 0,
            full_dll_name: UnicodeString {
                length: full_bytes,
                maximum_length: full_bytes + 2,
                _pad: 0,
                buffer: full_ptr,
            },
            base_dll_name: UnicodeString {
                length: base_bytes,
                maximum_length: base_bytes + 2,
                _pad: 0,
                buffer: base_ptr,
            },
        });

        let ldr_ptr = rt.peb_ldr_ptr();
        unsafe {
            peb_teb::list_insert_tail(
                &mut (*ldr_ptr).in_load_order_module_list,
                &mut entry.in_load_order_links,
            );
            peb_teb::list_insert_tail(
                &mut (*ldr_ptr).in_memory_order_module_list,
                &mut entry.in_memory_order_links,
            );
        }
        self._utf16_storage.push(full_u16);
        self._utf16_storage.push(base_u16);
        self._ldr_entries.push(entry);
    }
}

impl Default for ModuleLoader {
    fn default() -> Self {
        Self::new()
    }
}

/// Executes a loaded PE executable (`x86_64` direct native, or `x86`/`arm64` AOT).
pub fn execute_loaded_module(module: &LoadedModule) -> Result<i32, String> {
    match module.arch {
        PeArch::X86_64 => {
            if module.entry_va == 0 {
                return Err("PE32+ image has zero EntryPoint".into());
            }
            crate::win_fn_alias!(type PeEntryFn = fn() -> i32;);
            let entry: PeEntryFn = unsafe { std::mem::transmute(module.entry_va) };
            Ok(entry())
        }
        PeArch::X86 => {
            let entry_ptr = module
                .aot_entry_ptr
                .ok_or_else(|| "missing x86 AOT entry point".to_string())?;
            let guest_base = (module.base as u64).wrapping_sub(module.image_base);
            let stack_top_va = (module.image_base as u32)
                .wrapping_add(module.size_of_image as u32)
                .wrapping_add((WOW64_STACK_SIZE - 16) as u32);
            let teb32_va = (module.image_base as u32)
                .wrapping_add(module.size_of_image as u32)
                .wrapping_add(WOW64_STACK_SIZE as u32);
            // Initialize TEB32 Self pointer at fs:[0x18]
            unsafe {
                let teb_host = (module.base + module.size_of_image + WOW64_STACK_SIZE) as *mut u32;
                teb_host.add(0x18 / 4).write(teb32_va);
            }
            let mut ctx = X86GuestContext {
                regs: [0, 0, 0, 0, stack_top_va, stack_top_va, 0, 0],
                guest_base,
                host_import_trampoline: wow64_import_dispatch as *const () as u64,
                teb32_addr: teb32_va,
                ..Default::default()
            };
            let f: extern "C" fn(*mut X86GuestContext) = unsafe { std::mem::transmute(entry_ptr) };
            f(&mut ctx);
            Ok(ctx.regs[0] as i32)
        }
        PeArch::Arm64 => {
            #[cfg(target_arch = "aarch64")]
            {
                // Direct zero-translation native ARM64 execution on OSmund Mobile ARM64 hosts!
                if module.entry_va == 0 {
                    return Err("ARM64 PE image has zero EntryPoint".into());
                }
                let entry: extern "C" fn() -> i32 = unsafe { std::mem::transmute(module.entry_va) };
                Ok(entry())
            }
            #[cfg(not(target_arch = "aarch64"))]
            {
                let entry_ptr = module
                    .aot_entry_ptr
                    .ok_or_else(|| "missing ARM64 AOT entry point".to_string())?;
                let mut ctx = Arm64WinContext::default();
                let f: extern "C" fn(*mut Arm64WinContext) = unsafe { std::mem::transmute(entry_ptr) };
                f(&mut ctx);
                Ok(ctx.x[0] as i32)
            }
        }
        other => Err(format!("unsupported architecture {other:?}")),
    }
}

extern "C" fn wow64_import_dispatch(ctx: *mut X86GuestContext) {
    let c = unsafe { &mut *ctx };
    let entry = { wow64_iat_table().lock().unwrap().get(&c.iat_target).cloned() };
    let Some(imp) = entry else {
        eprintln!("[osmund-win-aot] WoW64 unknown IAT target 0x{:08x}", c.iat_target);
        c.regs[0] = 0;
        return;
    };

    let esp = c.regs[4];
    let guest_base = c.guest_base;
    let read_arg = |idx: u32| -> u32 {
        let va = esp.wrapping_add(idx * 4) as u64;
        let host = va.wrapping_add(guest_base) as *const u32;
        unsafe { host.read_unaligned() }
    };
    let guest_ptr = |va32: u32| -> usize {
        if va32 == 0 {
            0
        } else {
            (va32 as u64).wrapping_add(guest_base) as usize
        }
    };

    // Strip leading underscore & `@N` stdcall decoration if present (e.g. `_WriteFile@20`)
    let raw_name = imp.name.trim_start_matches('_');
    let bare = raw_name.split('@').next().unwrap_or(raw_name);
    let addr = imp.win64_addr;

    crate::win_fn_alias!(type FnVoidU32 = fn(u32););
    crate::win_fn_alias!(type FnI32Usize = fn(i32) -> usize;);
    crate::win_fn_alias!(type FnRw = fn(usize, usize, u32, usize, usize) -> i32;);
    crate::win_fn_alias!(type FnUsizeUsize = fn(usize) -> usize;);
    crate::win_fn_alias!(type FnVoidUsize = fn() -> usize;);
    crate::win_fn_alias!(type FnMsgBox = fn(usize, usize, usize, u32) -> i32;);
    crate::win_fn_alias!(type FnShowWin = fn(usize, i32) -> i32;);
    crate::win_fn_alias!(type FnUsizeI32 = fn(usize) -> i32;);

    let (ret, pop_bytes): (u32, u32) = match bare {
        "ExitProcess" => {
            let code = read_arg(0);
            let f: FnVoidU32 = unsafe { std::mem::transmute(addr) };
            f(code);
            (0, 4)
        }
        "GetStdHandle" => {
            let kind = read_arg(0) as i32;
            let f: FnI32Usize = unsafe { std::mem::transmute(addr) };
            (f(kind) as u32, 4)
        }
        "WriteFile" | "ReadFile" => {
            let h = read_arg(0) as usize;
            let buf = guest_ptr(read_arg(1));
            let len = read_arg(2);
            let out_n = guest_ptr(read_arg(3));
            let ov = guest_ptr(read_arg(4));
            let f: FnRw = unsafe { std::mem::transmute(addr) };
            (f(h, buf, len, out_n, ov) as u32, 20)
        }
        "CloseHandle" | "Sleep" | "SetLastError" => {
            let a0 = read_arg(0) as usize;
            let f: FnUsizeUsize = unsafe { std::mem::transmute(addr) };
            (f(a0) as u32, 4)
        }
        "GetTickCount" | "GetCurrentProcessId" | "GetCurrentThreadId" | "GetLastError"
        | "GetProcessHeap" => {
            let f: FnVoidUsize = unsafe { std::mem::transmute(addr) };
            (f() as u32, 0)
        }
        "GetModuleHandleA" | "GetModuleHandleW" | "DeleteFileA" | "DeleteFileW"
        | "OutputDebugStringA" | "lstrlenA" => {
            let p0 = guest_ptr(read_arg(0));
            let f: FnUsizeUsize = unsafe { std::mem::transmute(addr) };
            (f(p0) as u32, 4)
        }
        "MessageBoxA" | "MessageBoxW" => {
            let hwnd = read_arg(0) as usize;
            let text = guest_ptr(read_arg(1));
            let cap = guest_ptr(read_arg(2));
            let ty = read_arg(3);
            let f: FnMsgBox = unsafe { std::mem::transmute(addr) };
            (f(hwnd, text, cap, ty) as u32, 16)
        }
        "ShowWindow" => {
            let hwnd = read_arg(0) as usize;
            let cmd = read_arg(1) as i32;
            let f: FnShowWin = unsafe { std::mem::transmute(addr) };
            (f(hwnd, cmd) as u32, 8)
        }
        "DestroyWindow" | "PostQuitMessage" => {
            let a0 = read_arg(0) as usize;
            let f: FnUsizeI32 = unsafe { std::mem::transmute(addr) };
            (f(a0) as u32, 4)
        }
        _ => {
            eprintln!("[osmund-win-aot] WoW64 unhandled stdcall import: {}!{}", imp.dll, imp.name);
            (0, 0)
        }
    };

    c.regs[0] = ret;
    c.regs[4] = esp.wrapping_add(pop_bytes);
}

crate::win_abi_fn! {
    fn unresolved_stub() -> usize {
        0
    }
}

fn normalize_mod_key(name: &str) -> String {
    let lower = name.trim().to_ascii_lowercase();
    let base = lower.rsplit(['\\', '/']).next().unwrap_or(&lower);
    base.to_string()
}

fn align_up(v: usize, align: usize) -> usize {
    (v + align - 1) & !(align - 1)
}

fn align_down(v: usize, align: usize) -> usize {
    v & !(align - 1)
}

/// Zero-`dyn` `osmund_abi_core::loader::BinaryLoaderBackend` implementation for Windows PE32+/PE32/ARM64.
pub struct WinPeBinaryLoader;

impl obuntu_win_platform::osmund_abi_core::loader::BinaryLoaderBackend for WinPeBinaryLoader {
    #[inline(always)]
    fn supported_packages(&self) -> &'static [obuntu_win_platform::osmund_abi_core::loader::AppPackageKind] {
        use obuntu_win_platform::osmund_abi_core::loader::AppPackageKind;
        const PKGS: &[AppPackageKind] = &[AppPackageKind::WindowsPe];
        PKGS
    }

    fn probe_image(
        &self,
        bytes: &[u8],
    ) -> Result<obuntu_win_platform::osmund_abi_core::loader::LoadedImageSummary, String> {
        use obuntu_win_platform::osmund_abi_core::loader::{GuestArch, LoadedImageSummary};
        use obuntu_win_platform::osmund_abi_core::GuestBinaryFormat;

        let pe = PeFile::parse(bytes).map_err(|e| format!("invalid PE image: {e}"))?;
        let arch = match pe.arch() {
            PeArch::X86_64 | PeArch::X86 => GuestArch::X86_64,
            PeArch::Arm64 => GuestArch::Aarch64,
            other => return Err(format!("unsupported PE machine arch: {other:?}")),
        };
        Ok(LoadedImageSummary {
            format: GuestBinaryFormat::Pe32Plus,
            arch,
            entry_point: pe.optional.image_base.wrapping_add(pe.optional.entry_point_rva as u64),
            segment_count: pe.sections.len(),
            total_mapped_bytes: pe.optional.size_of_image as u64,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use obuntu_win_platform::osmund_abi_core::loader::{AppPackageKind, BinaryLoaderBackend, GuestArch};

    #[test]
    fn win_pe_binary_loader_probes_real_pe64_and_rejects_invalid_bytes() {
        let loader = WinPeBinaryLoader;
        assert_eq!(loader.supported_packages(), &[AppPackageKind::WindowsPe]);
        assert!(loader.probe_image(b"not a pe file").is_err());

        // Minimal valid PE32+ image (DOS + PE\0\0 + COFF + Optional64 + 1 .text section)
        let mut img = vec![0u8; 0x400];
        img[0] = b'M';
        img[1] = b'Z';
        img[0x3C..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        img[0x80..0x84].copy_from_slice(b"PE\0\0");
        // COFF: Machine=AMD64 (0x8664), NumberOfSections=1, SizeOfOptionalHeader=0xF0
        img[0x84..0x86].copy_from_slice(&0x8664u16.to_le_bytes());
        img[0x86..0x88].copy_from_slice(&1u16.to_le_bytes());
        img[0x94..0x96].copy_from_slice(&0x00F0u16.to_le_bytes());
        // Optional header (PE32+ magic 0x020B)
        let opt = 0x98usize;
        img[opt..opt + 2].copy_from_slice(&0x020Bu16.to_le_bytes());
        img[opt + 16..opt + 20].copy_from_slice(&0x1000u32.to_le_bytes()); // EntryPoint RVA
        img[opt + 24..opt + 32].copy_from_slice(&0x0001_4000_0000u64.to_le_bytes()); // ImageBase
        img[opt + 56..opt + 60].copy_from_slice(&0x4000u32.to_le_bytes()); // SizeOfImage
        img[opt + 60..opt + 64].copy_from_slice(&0x200u32.to_le_bytes()); // SizeOfHeaders
        // Section header .text
        let sec = opt + 0xF0;
        img[sec..sec + 5].copy_from_slice(b".text");
        img[sec + 8..sec + 12].copy_from_slice(&0x100u32.to_le_bytes()); // VirtualSize
        img[sec + 12..sec + 16].copy_from_slice(&0x1000u32.to_le_bytes()); // VirtualAddress
        img[sec + 16..sec + 20].copy_from_slice(&0x100u32.to_le_bytes()); // SizeOfRawData
        img[sec + 20..sec + 24].copy_from_slice(&0x200u32.to_le_bytes()); // PointerToRawData
        img[sec + 36..sec + 40].copy_from_slice(&0x6000_0020u32.to_le_bytes()); // RX code

        let summary = loader.probe_image(&img).expect("probe valid PE32+");
        assert_eq!(summary.arch, GuestArch::X86_64);
        assert_eq!(summary.entry_point, 0x0001_4000_1000);
        assert_eq!(summary.segment_count, 1);
        assert_eq!(summary.total_mapped_bytes, 0x4000);
    }
}
