//! Install-time AOT compiler, x86_64 PE pre-binder, Win64 <-> SysV64 W^X ABI thunk
//! pool, 32-bit x86 (WoW64) -> x86_64 translator, Windows ARM64 -> x86_64 translator,
//! and 64 KiB page-aligned `.aot.elf` zero-copy W^X cache builder.

pub mod arm64_aot;
pub mod x86_aot;

use obuntu_win_pe::{PeArch, PeError, PeFile, RuntimeFunction};
use std::ffi::c_void;
use std::fmt;

pub const AOT_MAGIC: [u8; 8] = *b"OWINELF1";
pub const AOT_PAGE_ALIGN: usize = 65536; // 64 KiB Windows allocation granularity

#[derive(Debug)]
pub enum AotError {
    Pe(PeError),
    UnsupportedArch(PeArch),
    DecodeError(String),
    Io(std::io::Error),
    CacheCorrupt(&'static str),
}

impl fmt::Display for AotError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Pe(e) => write!(f, "PE error: {e}"),
            Self::UnsupportedArch(a) => write!(f, "unsupported PE architecture: {a:?}"),
            Self::DecodeError(msg) => write!(f, "AOT decode error: {msg}"),
            Self::Io(e) => write!(f, "I/O error: {e}"),
            Self::CacheCorrupt(msg) => write!(f, "corrupt AOT cache: {msg}"),
        }
    }
}

impl std::error::Error for AotError {}
impl From<PeError> for AotError {
    fn from(e: PeError) -> Self {
        Self::Pe(e)
    }
}
impl From<std::io::Error> for AotError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

/// Summary of an AOT compilation or x86_64 pre-bind artifact.
#[derive(Debug, Clone)]
pub struct AotArtifact {
    pub source_arch: PeArch,
    pub original_entry_rva: u32,
    pub image_base: u64,
    pub size_of_image: u32,
    pub native_entry_offset: u32,
    pub native_text: Vec<u8>,
    pub pc_map: Vec<(u32, u32)>, // (guest_rva, native_text_offset)
    pub pdata: Vec<RuntimeFunction>,
    pub decoded_instructions: usize,
    pub total_instructions: usize,
    pub import_count: usize,
    pub reloc_count: usize,
}

impl AotArtifact {
    /// Serializes this artifact into a 64 KiB page-aligned strict-W^X `.aot.elf` container.
    /// Layout:
    ///   [0x00000 .. 0x10000): ELF64 header + program headers + OWINELF1 metadata + pcmap + pdata
    ///   [0x10000 .. align64k): `.text` (RX) — directly mmap-able with `PROT_READ | PROT_EXEC`
    pub fn to_aot_elf_bytes(&self) -> Vec<u8> {
        let text_aligned = align_up(self.native_text.len().max(1), AOT_PAGE_ALIGN);
        let total = AOT_PAGE_ALIGN + text_aligned;
        let mut out = vec![0u8; total];

        // Standard ELF64 header at offset 0 (ET_DYN, EM_X86_64) so `readelf` can inspect it.
        out[0..4].copy_from_slice(b"\x7FELF");
        out[4] = 2; // ELFCLASS64
        out[5] = 1; // ELFDATA2LSB
        out[6] = 1; // EV_CURRENT
        out[16..18].copy_from_slice(&3u16.to_le_bytes()); // ET_DYN
        out[18..20].copy_from_slice(&62u16.to_le_bytes()); // EM_X86_64
        out[20..24].copy_from_slice(&1u32.to_le_bytes()); // EV_CURRENT
        let entry_va = (AOT_PAGE_ALIGN as u64) + (self.native_entry_offset as u64);
        out[24..32].copy_from_slice(&entry_va.to_le_bytes());
        out[32..40].copy_from_slice(&64u64.to_le_bytes()); // e_phoff
        out[52..54].copy_from_slice(&64u16.to_le_bytes()); // e_ehsize
        out[54..56].copy_from_slice(&56u16.to_le_bytes()); // e_phentsize
        out[56..58].copy_from_slice(&2u16.to_le_bytes()); // e_phnum (meta R + text RX)

        // Program Header 0: PT_LOAD (R) metadata page [0..64KiB)
        write_phdr(&mut out[64..120], 1, 4, 0, 0, AOT_PAGE_ALIGN as u64, AOT_PAGE_ALIGN as u64);
        // Program Header 1: PT_LOAD (RX) .text [64KiB..)
        write_phdr(
            &mut out[120..176],
            1,
            5, // PF_R | PF_X
            AOT_PAGE_ALIGN as u64,
            AOT_PAGE_ALIGN as u64,
            self.native_text.len() as u64,
            text_aligned as u64,
        );

        // OWINELF1 metadata header at offset 0x100
        let meta = 0x100;
        out[meta..meta + 8].copy_from_slice(&AOT_MAGIC);
        let arch_code: u32 = match self.source_arch {
            PeArch::X86 => 1,
            PeArch::X86_64 => 2,
            PeArch::Arm64 => 3,
            PeArch::Unknown(v) => 0x10000 | (v as u32),
        };
        out[meta + 8..meta + 12].copy_from_slice(&arch_code.to_le_bytes());
        out[meta + 12..meta + 16].copy_from_slice(&self.original_entry_rva.to_le_bytes());
        out[meta + 16..meta + 24].copy_from_slice(&self.image_base.to_le_bytes());
        out[meta + 24..meta + 28].copy_from_slice(&self.size_of_image.to_le_bytes());
        out[meta + 28..meta + 32].copy_from_slice(&self.native_entry_offset.to_le_bytes());
        out[meta + 32..meta + 36].copy_from_slice(&(self.native_text.len() as u32).to_le_bytes());
        out[meta + 36..meta + 40].copy_from_slice(&(self.pc_map.len() as u32).to_le_bytes());
        out[meta + 40..meta + 44].copy_from_slice(&(self.pdata.len() as u32).to_le_bytes());
        out[meta + 44..meta + 48].copy_from_slice(&(self.import_count as u32).to_le_bytes());
        out[meta + 48..meta + 52].copy_from_slice(&(self.reloc_count as u32).to_le_bytes());

        // Write pc_map entries starting at 0x180 (bounded by metadata page)
        let mut cursor = 0x180usize;
        let max_meta = AOT_PAGE_ALIGN - 16;
        let mut written_pc = 0u32;
        for &(g, n) in &self.pc_map {
            if cursor + 8 > max_meta {
                break;
            }
            out[cursor..cursor + 4].copy_from_slice(&g.to_le_bytes());
            out[cursor + 4..cursor + 8].copy_from_slice(&n.to_le_bytes());
            cursor += 8;
            written_pc += 1;
        }
        out[meta + 36..meta + 40].copy_from_slice(&written_pc.to_le_bytes());

        // Copy native executable .text at 64 KiB offset
        out[AOT_PAGE_ALIGN..AOT_PAGE_ALIGN + self.native_text.len()]
            .copy_from_slice(&self.native_text);
        out
    }

    pub fn from_aot_elf_bytes(bytes: &[u8]) -> Result<Self, AotError> {
        if bytes.len() < AOT_PAGE_ALIGN || &bytes[0..4] != b"\x7FELF" {
            return Err(AotError::CacheCorrupt("bad ELF header"));
        }
        let meta = 0x100;
        if &bytes[meta..meta + 8] != AOT_MAGIC {
            return Err(AotError::CacheCorrupt("missing OWINELF1 magic"));
        }
        let arch_code = u32::from_le_bytes(bytes[meta + 8..meta + 12].try_into().unwrap());
        let source_arch = match arch_code {
            1 => PeArch::X86,
            2 => PeArch::X86_64,
            3 => PeArch::Arm64,
            other => PeArch::Unknown((other & 0xFFFF) as u16),
        };
        let original_entry_rva = u32::from_le_bytes(bytes[meta + 12..meta + 16].try_into().unwrap());
        let image_base = u64::from_le_bytes(bytes[meta + 16..meta + 24].try_into().unwrap());
        let size_of_image = u32::from_le_bytes(bytes[meta + 24..meta + 28].try_into().unwrap());
        let native_entry_offset = u32::from_le_bytes(bytes[meta + 28..meta + 32].try_into().unwrap());
        let text_len = u32::from_le_bytes(bytes[meta + 32..meta + 36].try_into().unwrap()) as usize;
        let pc_len = u32::from_le_bytes(bytes[meta + 36..meta + 40].try_into().unwrap()) as usize;
        let import_count = u32::from_le_bytes(bytes[meta + 44..meta + 48].try_into().unwrap()) as usize;
        let reloc_count = u32::from_le_bytes(bytes[meta + 48..meta + 52].try_into().unwrap()) as usize;

        if AOT_PAGE_ALIGN + text_len > bytes.len() {
            return Err(AotError::CacheCorrupt("truncated .text"));
        }
        let mut pc_map = Vec::with_capacity(pc_len);
        let mut cursor = 0x180usize;
        for _ in 0..pc_len {
            if cursor + 8 > AOT_PAGE_ALIGN {
                break;
            }
            let g = u32::from_le_bytes(bytes[cursor..cursor + 4].try_into().unwrap());
            let n = u32::from_le_bytes(bytes[cursor + 4..cursor + 8].try_into().unwrap());
            pc_map.push((g, n));
            cursor += 8;
        }
        let native_text = bytes[AOT_PAGE_ALIGN..AOT_PAGE_ALIGN + text_len].to_vec();
        Ok(Self {
            source_arch,
            original_entry_rva,
            image_base,
            size_of_image,
            native_entry_offset,
            native_text,
            pc_map,
            pdata: Vec::new(),
            decoded_instructions: 0,
            total_instructions: 0,
            import_count,
            reloc_count,
        })
    }
}

fn write_phdr(
    dst: &mut [u8],
    p_type: u32,
    p_flags: u32,
    p_offset: u64,
    p_vaddr: u64,
    p_filesz: u64,
    p_memsz: u64,
) {
    dst[0..4].copy_from_slice(&p_type.to_le_bytes());
    dst[4..8].copy_from_slice(&p_flags.to_le_bytes());
    dst[8..16].copy_from_slice(&p_offset.to_le_bytes());
    dst[16..24].copy_from_slice(&p_vaddr.to_le_bytes());
    dst[24..32].copy_from_slice(&p_vaddr.to_le_bytes());
    dst[32..40].copy_from_slice(&p_filesz.to_le_bytes());
    dst[40..48].copy_from_slice(&p_memsz.to_le_bytes());
    dst[48..56].copy_from_slice(&(AOT_PAGE_ALIGN as u64).to_le_bytes());
}

fn align_up(v: usize, align: usize) -> usize {
    (v + align - 1) & !(align - 1)
}

/// Compiles or pre-binds any PE32 / PE32+ image (`x86_64`, `x86`, or `arm64`).
pub fn compile_pe(pe: &PeFile<'_>) -> Result<AotArtifact, AotError> {
    match pe.arch() {
        PeArch::X86_64 => prebind_x86_64(pe),
        PeArch::X86 => x86_aot::translate_pe32_x86(pe),
        PeArch::Arm64 => arm64_aot::translate_pe64_arm64(pe),
        other => Err(AotError::UnsupportedArch(other)),
    }
}

/// Zero-translation native x86_64 PE32+ pre-binder.
/// Extracts `.text`, `.pdata` unwind entries, import & relocation metadata.
pub fn prebind_x86_64(pe: &PeFile<'_>) -> Result<AotArtifact, AotError> {
    let imports = pe.imports()?;
    let import_count: usize = imports.iter().map(|m| m.entries.len()).sum();
    let reloc_count = pe.relocations()?.len();
    let pdata = pe.runtime_functions()?;

    let mut text = Vec::new();
    let mut entry_off = 0u32;
    let mut pc_map = Vec::new();
    for sec in &pe.sections {
        if sec.is_executable() {
            let base_off = text.len() as u32;
            let raw = pe.section_data(sec);
            if pe.optional.entry_point_rva >= sec.virtual_address
                && pe.optional.entry_point_rva < sec.virtual_address.saturating_add(sec.mapped_size())
            {
                entry_off = base_off + (pe.optional.entry_point_rva - sec.virtual_address);
            }
            pc_map.push((sec.virtual_address, base_off));
            text.extend_from_slice(raw);
        }
    }

    Ok(AotArtifact {
        source_arch: PeArch::X86_64,
        original_entry_rva: pe.optional.entry_point_rva,
        image_base: pe.optional.image_base,
        size_of_image: pe.optional.size_of_image,
        native_entry_offset: entry_off,
        native_text: text,
        pc_map,
        pdata,
        decoded_instructions: 0,
        total_instructions: 0,
        import_count,
        reloc_count,
    })
}

/// Emits a position-independent x86_64 machine-code stub that bridges a Win64 caller
/// (`rcx, rdx, r8, r9`, stack `[rsp+0x28..]` + 32-byte shadow space) into a Linux
/// System V AMD64 callee (`rdi, rsi, rdx, rcx, r8, r9`, stack args 7..10), preserving
/// Win64 callee-saved registers (`rdi`, `rsi`) and 16-byte stack alignment!
pub fn emit_win64_to_sysv64_thunk(sysv_target: usize) -> Vec<u8> {
    let mut c = Vec::with_capacity(96);
    // Win64 entry: [rsp+0] = retaddr, [rsp+8..0x28] = shadow space, [rsp+0x28] = arg5,
    // [rsp+0x30] = arg6, [rsp+0x38] = arg7, [rsp+0x40] = arg8.
    // Push callee-saved rdi, rsi, rbp (3 pushes = 24 bytes => rsp now 16-byte aligned!)
    c.push(0x57); // push rdi
    c.push(0x56); // push rsi
    c.push(0x55); // push rbp
    c.extend_from_slice(&[0x48, 0x89, 0xE5]); // mov rbp, rsp
    // Stack relative to rbp:
    //   [rbp+0x00] = saved rbp
    //   [rbp+0x08] = saved rsi
    //   [rbp+0x10] = saved rdi
    //   [rbp+0x18] = retaddr
    //   [rbp+0x40] = Win64 arg5 -> SysV r8
    //   [rbp+0x48] = Win64 arg6 -> SysV r9
    //   [rbp+0x50] = Win64 arg7 -> SysV [rsp+0x00]
    //   [rbp+0x58] = Win64 arg8 -> SysV [rsp+0x08]
    //   [rbp+0x60] = Win64 arg9 -> SysV [rsp+0x10]
    //   [rbp+0x68] = Win64 arg10 -> SysV [rsp+0x18]
    // Reserve 32 bytes for up to 4 stack arguments (keeps 16-byte alignment)
    c.extend_from_slice(&[0x48, 0x83, 0xEC, 0x20]); // sub rsp, 0x20

    // Copy arg7..arg10 using rax as scratch
    for i in 0..4u8 {
        let src_off = 0x50u8 + i * 8;
        let dst_off = i * 8;
        c.extend_from_slice(&[0x48, 0x8B, 0x45, src_off]); // mov rax, [rbp + src_off]
        c.extend_from_slice(&[0x48, 0x89, 0x44, 0x24, dst_off]); // mov [rsp + dst_off], rax
    }

    // Shuffle register args:
    //   rdi = rcx (arg1)
    //   rsi = rdx (arg2)
    //   rdx = r8  (arg3)
    //   rcx = r9  (arg4)
    //   r8  = [rbp+0x40] (arg5)
    //   r9  = [rbp+0x48] (arg6)
    c.extend_from_slice(&[0x48, 0x89, 0xCF]); // mov rdi, rcx
    c.extend_from_slice(&[0x48, 0x89, 0xD6]); // mov rsi, rdx
    c.extend_from_slice(&[0x4C, 0x89, 0xC2]); // mov rdx, r8
    c.extend_from_slice(&[0x4C, 0x89, 0xC9]); // mov rcx, r9
    c.extend_from_slice(&[0x4C, 0x8B, 0x45, 0x40]); // mov r8, [rbp+0x40]
    c.extend_from_slice(&[0x4C, 0x8B, 0x4D, 0x48]); // mov r9, [rbp+0x48]

    // mov rax, imm64(sysv_target); call rax
    c.extend_from_slice(&[0x48, 0xB8]);
    c.extend_from_slice(&(sysv_target as u64).to_le_bytes());
    c.extend_from_slice(&[0xFF, 0xD0]); // call rax

    // Epilogue: restore rsp, rbp, rsi, rdi; ret
    c.extend_from_slice(&[0x48, 0x89, 0xEC]); // mov rsp, rbp
    c.push(0x5D); // pop rbp
    c.push(0x5E); // pop rsi
    c.push(0x5F); // pop rdi
    c.push(0xC3); // ret
    c
}

/// Strict W^X page-backed pool for runtime Win64 -> SysV64 ABI thunks
/// (e.g. Vulkan functions resolved via `vkGetInstanceProcAddr` / `vkGetDeviceProcAddr`).
/// Never maps RWX: transitions RW -> write -> RX atomically per page.
pub struct WxThunkPool {
    pages: Vec<(*mut u8, usize)>,
}

unsafe impl Send for WxThunkPool {}
unsafe impl Sync for WxThunkPool {}

#[cfg(unix)]
extern "C" {
    fn mmap(
        addr: *mut c_void,
        length: usize,
        prot: i32,
        flags: i32,
        fd: i32,
        offset: i64,
    ) -> *mut c_void;
    fn mprotect(addr: *mut c_void, len: usize, prot: i32) -> i32;
    fn munmap(addr: *mut c_void, len: usize) -> i32;
}

#[cfg(unix)]
const PROT_READ: i32 = 1;
#[cfg(unix)]
const PROT_WRITE: i32 = 2;
#[cfg(unix)]
const PROT_EXEC: i32 = 4;
#[cfg(unix)]
const MAP_PRIVATE: i32 = 0x02;
#[cfg(unix)]
const MAP_ANONYMOUS: i32 = 0x20;

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn VirtualAlloc(addr: *mut c_void, size: usize, alloc_type: u32, protect: u32) -> *mut c_void;
    fn VirtualProtect(addr: *mut c_void, size: usize, new_prot: u32, old_prot: *mut u32) -> i32;
    fn VirtualFree(addr: *mut c_void, size: usize, free_type: u32) -> i32;
}

#[cfg(windows)]
const MEM_COMMIT_RESERVE: u32 = 0x3000;
#[cfg(windows)]
const MEM_RELEASE: u32 = 0x8000;
#[cfg(windows)]
const PAGE_READWRITE: u32 = 0x04;
#[cfg(windows)]
const PAGE_EXECUTE_READ: u32 = 0x20;

impl WxThunkPool {
    pub fn new() -> Self {
        Self { pages: Vec::new() }
    }

    /// Allocates an executable W^X Win64->SysV64 thunk calling `sysv_fn`.
    pub fn alloc_win64_to_sysv64(&mut self, sysv_fn: usize) -> Option<usize> {
        let code = emit_win64_to_sysv64_thunk(sysv_fn);
        self.alloc_wx_code(&code)
    }

    /// Zero-copy strict-W^X direct `mmap(PROT_READ|PROT_EXEC, MAP_PRIVATE)` of the 64 KiB-aligned
    /// `.text` segment from a cached `.aot.elf` file (zero `memcpy`, zero RW transition on Unix;
    /// W^X `VirtualAlloc` + `VirtualProtect(PAGE_EXECUTE_READ)` on Windows).
    /// Returns `(mapped_text_base, native_entry_offset)` on a valid cache hit.
    pub fn map_aot_elf_rx(&mut self, path: &std::path::Path) -> Option<(usize, u32)> {
        use std::io::Read;
        let mut file = std::fs::File::open(path).ok()?;
        let file_len = file.metadata().ok()?.len() as usize;
        if file_len < AOT_PAGE_ALIGN + 16 {
            return None;
        }
        let mut hdr = [0u8; 0x140];
        file.read_exact(&mut hdr).ok()?;
        let meta = 0x100;
        if &hdr[meta..meta + 8] != &AOT_MAGIC {
            return None;
        }
        let entry_off = u32::from_le_bytes(hdr[meta + 28..meta + 32].try_into().ok()?);
        let text_len = u32::from_le_bytes(hdr[meta + 32..meta + 36].try_into().ok()?) as usize;
        if text_len == 0 || AOT_PAGE_ALIGN + text_len > file_len || (entry_off as usize) >= text_len {
            return None;
        }
        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;
            let map_len = align_up(text_len, 4096);
            let ptr = unsafe {
                mmap(
                    std::ptr::null_mut(),
                    map_len,
                    PROT_READ | PROT_EXEC,
                    MAP_PRIVATE,
                    file.as_raw_fd(),
                    AOT_PAGE_ALIGN as i64,
                )
            };
            if ptr.is_null() || ptr as isize == -1 {
                return None;
            }
            self.pages.push((ptr as *mut u8, map_len));
            Some((ptr as usize, entry_off))
        }
        #[cfg(windows)]
        {
            use std::io::{Seek, SeekFrom};
            file.seek(SeekFrom::Start(AOT_PAGE_ALIGN as u64)).ok()?;
            let mut text = vec![0u8; text_len];
            file.read_exact(&mut text).ok()?;
            let base = self.alloc_wx_code(&text)?;
            Some((base, entry_off))
        }
    }

    /// Copies machine code into a fresh strict W^X page (`RW` -> `RX`).
    pub fn alloc_wx_code(&mut self, code: &[u8]) -> Option<usize> {
        let len = align_up(code.len().max(1), 4096);
        #[cfg(unix)]
        {
            let ptr = unsafe {
                mmap(
                    std::ptr::null_mut(),
                    len,
                    PROT_READ | PROT_WRITE,
                    MAP_PRIVATE | MAP_ANONYMOUS,
                    -1,
                    0,
                )
            };
            if ptr.is_null() || ptr as isize == -1 {
                return None;
            }
            unsafe {
                std::ptr::copy_nonoverlapping(code.as_ptr(), ptr as *mut u8, code.len());
                if mprotect(ptr, len, PROT_READ | PROT_EXEC) != 0 {
                    munmap(ptr, len);
                    return None;
                }
            }
            self.pages.push((ptr as *mut u8, len));
            Some(ptr as usize)
        }
        #[cfg(windows)]
        {
            let ptr = unsafe { VirtualAlloc(std::ptr::null_mut(), len, MEM_COMMIT_RESERVE, PAGE_READWRITE) };
            if ptr.is_null() {
                return None;
            }
            unsafe {
                std::ptr::copy_nonoverlapping(code.as_ptr(), ptr as *mut u8, code.len());
                let mut old = 0u32;
                if VirtualProtect(ptr, len, PAGE_EXECUTE_READ, &mut old) == 0 {
                    VirtualFree(ptr, 0, MEM_RELEASE);
                    return None;
                }
            }
            self.pages.push((ptr as *mut u8, len));
            Some(ptr as usize)
        }
    }
}

impl Default for WxThunkPool {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for WxThunkPool {
    fn drop(&mut self) {
        for (ptr, len) in self.pages.drain(..) {
            #[cfg(unix)]
            unsafe {
                munmap(ptr as *mut c_void, len);
            }
            #[cfg(windows)]
            unsafe {
                let _ = len;
                VirtualFree(ptr as *mut c_void, 0, MEM_RELEASE);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    extern "C" fn sysv_sum8(
        a1: u64,
        a2: u64,
        a3: u64,
        a4: u64,
        a5: u64,
        a6: u64,
        a7: u64,
        a8: u64,
    ) -> u64 {
        a1 * 1 + a2 * 2 + a3 * 3 + a4 * 4 + a5 * 5 + a6 * 6 + a7 * 7 + a8 * 8
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn wx_win64_to_sysv64_thunk_executes_with_8_args() {
        let mut pool = WxThunkPool::new();
        let thunk_addr = pool
            .alloc_win64_to_sysv64(sysv_sum8 as *const () as usize)
            .expect("W^X thunk allocation must succeed");
        let win64_fn: extern "win64" fn(u64, u64, u64, u64, u64, u64, u64, u64) -> u64 =
            unsafe { std::mem::transmute(thunk_addr) };
        let res = win64_fn(10, 20, 30, 40, 50, 60, 70, 80);
        let expected = 10 + 40 + 90 + 160 + 250 + 360 + 490 + 640;
        assert_eq!(res, expected);
    }

    #[test]
    fn aot_elf_64kib_roundtrip_preserves_metadata_and_text() {
        let art = AotArtifact {
            source_arch: PeArch::Arm64,
            original_entry_rva: 0x1000,
            image_base: 0x14000_0000,
            size_of_image: 0x8000,
            native_entry_offset: 0x20,
            native_text: vec![0x90, 0xC3, 0x90, 0xC3],
            pc_map: vec![(0x1000, 0), (0x1004, 2)],
            pdata: Vec::new(),
            decoded_instructions: 2,
            total_instructions: 2,
            import_count: 5,
            reloc_count: 3,
        };
        let bytes = art.to_aot_elf_bytes();
        assert_eq!(bytes.len(), AOT_PAGE_ALIGN * 2);
        assert_eq!(&bytes[0..4], b"\x7FELF");
        let parsed = AotArtifact::from_aot_elf_bytes(&bytes).expect("roundtrip");
        assert_eq!(parsed.source_arch, PeArch::Arm64);
        assert_eq!(parsed.original_entry_rva, 0x1000);
        assert_eq!(parsed.native_entry_offset, 0x20);
        assert_eq!(parsed.native_text, vec![0x90, 0xC3, 0x90, 0xC3]);
        assert_eq!(parsed.pc_map, vec![(0x1000, 0), (0x1004, 2)]);
    }
}
