//! Standard Linux ELF64 (`ET_DYN`, `EM_X86_64`) emitter and zero-copy reader for cached AOT artifacts.
//!
//! Emits a spec-valid Linux ELF64 shared object inspectable with `readelf`/`objdump`/`perf`,
//! carrying:
//! - `.text`        (AX) native x86_64 code
//! - `.rodata`      (A)  guest read-only segments
//! - `.data`        (AW) guest writable segments
//! - `.got.oma`     (AW) contiguous GOT slot array bound at launch
//! - `.oma.meta`    (A)  fixed binary metadata header (`OMAELF01`)
//! - `.oma.pcmap`   (A)  sorted `(guest_va: u64, native_off: u32, _pad: u32)` table
//! - `.oma.imports` (A)  pre-resolved flat import records + UTF-8 symbol pool
//! - `.oma.rebases` (A)  pre-flattened `(va: u64, target_va: u64)` rebase records
//! - `.oma.objc`    (A)  pre-indexed ObjC/Swift/mod_init section spans

use obuntu_macho::{Arch, ObjcMetadataSections};

pub const OMA_ELF_MAGIC: [u8; 8] = *b"OMAELF01";
pub const OMA_ELF_VERSION: u32 = 1;

/// 64 KiB segment alignment satisfies both Linux 4 KiB `mmap` AND Windows 64 KiB
/// `MapViewOfFile` (`dwAllocationGranularity`) for true zero-copy file-backed W^X mapping
/// on every OS without copy fallbacks.
const SEGMENT_ALIGN: usize = 65536;
const PAGE_ALIGN: usize = 4096;

#[derive(Debug, Clone)]
pub struct OmaImportRecord {
    pub symbol: String,
    pub dylib_ordinal: i32,
    pub bind_va: u64,
    pub addend: i64,
    pub got_slot: u32,
    pub weak: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct OmaMetaHeader {
    pub magic: [u8; 8],
    pub version: u32,
    pub source_arch: u32, // 0 = arm64, 1 = x86_64
    pub flags: u32,       // bit 0 = has_raw_xnu_syscalls
    pub preferred_base: u64,
    pub entry_va: u64,
    pub entry_native_off: u64,
    pub text_guest_va: u64,
    pub text_guest_size: u64,
    pub rodata_guest_va: u64,
    pub data_guest_va: u64,
    pub got_slot_count: u32,
    pub pcmap_count: u32,
    pub import_count: u32,
    pub rebase_count: u32,
}

impl OmaMetaHeader {
    pub const SIZE: usize = 8 + 4 * 3 + 8 * 7 + 4 * 4;

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut b = Vec::with_capacity(Self::SIZE);
        b.extend_from_slice(&self.magic);
        b.extend_from_slice(&self.version.to_le_bytes());
        b.extend_from_slice(&self.source_arch.to_le_bytes());
        b.extend_from_slice(&self.flags.to_le_bytes());
        b.extend_from_slice(&self.preferred_base.to_le_bytes());
        b.extend_from_slice(&self.entry_va.to_le_bytes());
        b.extend_from_slice(&self.entry_native_off.to_le_bytes());
        b.extend_from_slice(&self.text_guest_va.to_le_bytes());
        b.extend_from_slice(&self.text_guest_size.to_le_bytes());
        b.extend_from_slice(&self.rodata_guest_va.to_le_bytes());
        b.extend_from_slice(&self.data_guest_va.to_le_bytes());
        b.extend_from_slice(&self.got_slot_count.to_le_bytes());
        b.extend_from_slice(&self.pcmap_count.to_le_bytes());
        b.extend_from_slice(&self.import_count.to_le_bytes());
        b.extend_from_slice(&self.rebase_count.to_le_bytes());
        debug_assert_eq!(b.len(), Self::SIZE);
        b
    }

    pub fn from_bytes(b: &[u8]) -> Result<Self, String> {
        if b.len() < Self::SIZE {
            return Err("OMA metadata header too short".into());
        }
        let mut magic = [0u8; 8];
        magic.copy_from_slice(&b[0..8]);
        if magic != OMA_ELF_MAGIC {
            return Err("invalid OMAELF01 magic".into());
        }
        let u32_at = |o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap());
        let u64_at = |o: usize| u64::from_le_bytes(b[o..o + 8].try_into().unwrap());
        Ok(Self {
            magic,
            version: u32_at(8),
            source_arch: u32_at(12),
            flags: u32_at(16),
            preferred_base: u64_at(20),
            entry_va: u64_at(28),
            entry_native_off: u64_at(36),
            text_guest_va: u64_at(44),
            text_guest_size: u64_at(52),
            rodata_guest_va: u64_at(60),
            data_guest_va: u64_at(68),
            got_slot_count: u32_at(76),
            pcmap_count: u32_at(80),
            import_count: u32_at(84),
            rebase_count: u32_at(88),
        })
    }

    pub fn arch(&self) -> Arch {
        if self.source_arch == 0 { Arch::Arm64 } else { Arch::X86_64 }
    }
}

pub struct ElfBuildInput {
    pub meta: OmaMetaHeader,
    pub text: Vec<u8>,
    pub rodata: Vec<u8>,
    pub data: Vec<u8>,
    pub pc_map: Vec<(u64, u32)>,
    pub imports: Vec<OmaImportRecord>,
    pub rebases: Vec<(u64, u64)>,
    pub objc: ObjcMetadataSections,
}

fn align_up(v: usize, align: usize) -> usize {
    (v + align - 1) & !(align - 1)
}

fn write_pcmap_into(out: &mut Vec<u8>, pc_map: &[(u64, u32)]) {
    for &(va, off) in pc_map {
        out.extend_from_slice(&va.to_le_bytes());
        out.extend_from_slice(&off.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
    }
}

fn imports_serialized_len(imports: &[OmaImportRecord]) -> usize {
    let table_size = 8 + imports.len() * 32;
    let str_bytes: usize = imports.iter().map(|imp| imp.symbol.len()).sum();
    table_size + str_bytes
}

fn write_imports_into(out: &mut Vec<u8>, imports: &[OmaImportRecord]) {
    // Header: count(u32), strings_off(u32)
    // Per entry (32 bytes): str_off(u32), str_len(u32), dylib_ord(i32), got_slot(u32), bind_va(u64), addend(i64)
    let table_size = 8 + imports.len() * 32;
    out.extend_from_slice(&(imports.len() as u32).to_le_bytes());
    out.extend_from_slice(&(table_size as u32).to_le_bytes());

    let mut s_off = 0u32;
    for imp in imports {
        let s_len = imp.symbol.len() as u32;
        out.extend_from_slice(&s_off.to_le_bytes());
        out.extend_from_slice(&s_len.to_le_bytes());
        out.extend_from_slice(&imp.dylib_ordinal.to_le_bytes());
        out.extend_from_slice(&imp.got_slot.to_le_bytes());
        out.extend_from_slice(&imp.bind_va.to_le_bytes());
        out.extend_from_slice(&imp.addend.to_le_bytes());
        s_off = s_off.wrapping_add(s_len);
    }
    for imp in imports {
        out.extend_from_slice(imp.symbol.as_bytes());
    }
}

fn write_rebases_into(out: &mut Vec<u8>, rebases: &[(u64, u64)]) {
    for &(addr, target) in rebases {
        out.extend_from_slice(&addr.to_le_bytes());
        out.extend_from_slice(&target.to_le_bytes());
    }
}

fn objc_serialized_len(objc: &ObjcMetadataSections) -> usize {
    11 * 16 + 8 + objc.mod_init_funcs.len() * 16
}

fn write_objc_into(out: &mut Vec<u8>, objc: &ObjcMetadataSections) {
    let push_opt = |buf: &mut Vec<u8>, opt: Option<(u64, u64)>| {
        let (a, s) = opt.unwrap_or((0, 0));
        buf.extend_from_slice(&a.to_le_bytes());
        buf.extend_from_slice(&s.to_le_bytes());
    };
    push_opt(out, objc.classlist);
    push_opt(out, objc.nlclslist);
    push_opt(out, objc.catlist);
    push_opt(out, objc.protolist);
    push_opt(out, objc.selrefs);
    push_opt(out, objc.classrefs);
    push_opt(out, objc.superrefs);
    push_opt(out, objc.swift5_types);
    push_opt(out, objc.swift5_proto);
    push_opt(out, objc.swift5_protos);
    push_opt(out, objc.thread_vars);
    out.extend_from_slice(&(objc.mod_init_funcs.len() as u64).to_le_bytes());
    for &(a, s) in &objc.mod_init_funcs {
        out.extend_from_slice(&a.to_le_bytes());
        out.extend_from_slice(&s.to_le_bytes());
    }
}

/// Emit a complete, page-aligned, W^X-compliant Linux ELF64 (`ET_DYN`, `EM_X86_64`) image.
pub fn emit_elf64(input: &ElfBuildInput) -> Vec<u8> {
    emit_elf64_slices(
        &input.meta,
        &input.text,
        &input.rodata,
        &input.data,
        &input.pc_map,
        &input.imports,
        &input.rebases,
        &input.objc,
    )
}

/// Zero-copy-input, single-pass variant of [`emit_elf64`] avoiding intermediate `Vec<u8>` clones
/// and double zero-fills of large `.text`/`.rodata`/`.data`/`.oma.pcmap` payloads.
#[allow(clippy::too_many_arguments)]
pub fn emit_elf64_slices(
    meta: &OmaMetaHeader,
    text: &[u8],
    rodata: &[u8],
    data: &[u8],
    pc_map: &[(u64, u32)],
    imports: &[OmaImportRecord],
    rebases: &[(u64, u64)],
    objc: &ObjcMetadataSections,
) -> Vec<u8> {
    let meta_bytes = meta.to_bytes();
    let pcmap_len = pc_map.len() * 16;
    let imports_len = imports_serialized_len(imports);
    let rebases_len = rebases.len() * 16;
    let objc_len = objc_serialized_len(objc);
    let got_bytes_len = (meta.got_slot_count as usize).max(1) * 8;

    // Section string table
    let section_names = [
        "",
        ".text",
        ".rodata",
        ".oma.meta",
        ".oma.pcmap",
        ".oma.imports",
        ".oma.rebases",
        ".oma.objc",
        ".data",
        ".got.oma",
        ".shstrtab",
    ];
    let mut shstrtab = Vec::with_capacity(128);
    let mut name_offs = [0u32; 11];
    for (idx, name) in section_names.iter().enumerate() {
        name_offs[idx] = shstrtab.len() as u32;
        shstrtab.extend_from_slice(name.as_bytes());
        shstrtab.push(0);
    }

    // Layout (64 KiB PT_LOAD alignment for zero-copy mmap on Linux AND MapViewOfFile on Windows):
    // 0x00000: Elf64_Ehdr (64) + 3 * Elf64_Phdr (3*56 = 168)
    // 0x10000: PT_LOAD #0 (PF_R | PF_X): .text
    // next 64KiB: PT_LOAD #1 (PF_R): .rodata + .oma.*
    // next 64KiB: PT_LOAD #2 (PF_R | PF_W): .data + .got.oma
    // trailing: .shstrtab + Elf64_Shdr table (padded to 4KiB page boundary)
    let text_off = SEGMENT_ALIGN;
    let text_size = text.len();

    let ro_start = align_up(text_off + text_size.max(1), SEGMENT_ALIGN);
    let rodata_off = ro_start;
    let meta_off = align_up(rodata_off + rodata.len(), 16);
    let pcmap_off = align_up(meta_off + meta_bytes.len(), 16);
    let imports_off = align_up(pcmap_off + pcmap_len, 16);
    let rebases_off = align_up(imports_off + imports_len, 16);
    let objc_off = align_up(rebases_off + rebases_len, 16);
    let ro_end = objc_off + objc_len;

    let rw_start = align_up(ro_end.max(ro_start + 1), SEGMENT_ALIGN);
    let data_off = rw_start;
    let got_off = align_up(data_off + data.len(), 16);
    let rw_end = got_off + got_bytes_len;

    let shstrtab_off = align_up(rw_end, 16);
    let shdr_off = align_up(shstrtab_off + shstrtab.len(), 8);
    let num_shdrs = section_names.len();
    let total_size = align_up(shdr_off + num_shdrs * 64, PAGE_ALIGN);

    // Stream sequentially into a pre-sized Vec so large payloads are written ONCE (no upfront
    // `vec![0u8; total_size]` double-write of 150-280 MiB).
    let mut elf = Vec::with_capacity(total_size);
    elf.resize(64 + 3 * 56, 0);

    // --- ELF64 Header (64 bytes) ---
    elf[0..4].copy_from_slice(b"\x7fELF");
    elf[4] = 2; // ELFCLASS64
    elf[5] = 1; // ELFDATA2LSB
    elf[6] = 1; // EV_CURRENT
    elf[7] = 3; // ELFOSABI_LINUX
    elf[16..18].copy_from_slice(&3u16.to_le_bytes()); // ET_DYN
    elf[18..20].copy_from_slice(&62u16.to_le_bytes()); // EM_X86_64
    elf[20..24].copy_from_slice(&1u32.to_le_bytes()); // EV_CURRENT
    let entry_vaddr = (text_off as u64) + meta.entry_native_off;
    elf[24..32].copy_from_slice(&entry_vaddr.to_le_bytes()); // e_entry
    elf[32..40].copy_from_slice(&64u64.to_le_bytes()); // e_phoff
    elf[40..48].copy_from_slice(&(shdr_off as u64).to_le_bytes()); // e_shoff
    elf[52..54].copy_from_slice(&64u16.to_le_bytes()); // e_ehsize
    elf[54..56].copy_from_slice(&56u16.to_le_bytes()); // e_phentsize
    elf[56..58].copy_from_slice(&3u16.to_le_bytes()); // e_phnum
    elf[58..60].copy_from_slice(&64u16.to_le_bytes()); // e_shentsize
    elf[60..62].copy_from_slice(&(num_shdrs as u16).to_le_bytes()); // e_shnum
    elf[62..64].copy_from_slice(&((num_shdrs - 1) as u16).to_le_bytes()); // e_shstrndx

    // --- 3 PT_LOAD Program Headers (strict W^X: RX, R, RW) ---
    write_phdr(&mut elf, 64, 1, 5, text_off as u64, text_off as u64, text_size as u64);
    write_phdr(&mut elf, 64 + 56, 1, 4, ro_start as u64, ro_start as u64, (ro_end - ro_start) as u64);
    write_phdr(&mut elf, 64 + 112, 1, 6, rw_start as u64, rw_start as u64, (rw_end - rw_start) as u64);

    // --- Stream section payloads directly into final offsets ---
    elf.resize(text_off, 0);
    elf.extend_from_slice(text);
    elf.resize(rodata_off, 0);
    elf.extend_from_slice(rodata);
    elf.resize(meta_off, 0);
    elf.extend_from_slice(&meta_bytes);
    elf.resize(pcmap_off, 0);
    write_pcmap_into(&mut elf, pc_map);
    elf.resize(imports_off, 0);
    write_imports_into(&mut elf, imports);
    elf.resize(rebases_off, 0);
    write_rebases_into(&mut elf, rebases);
    elf.resize(objc_off, 0);
    write_objc_into(&mut elf, objc);
    elf.resize(data_off, 0);
    elf.extend_from_slice(data);
    // Pad `.got.oma` with zeros up to shstrtab_off.
    elf.resize(shstrtab_off, 0);
    elf.extend_from_slice(&shstrtab);
    elf.resize(shdr_off, 0);

    // --- Section Headers ---
    const SHT_PROGBITS: u32 = 1;
    const SHT_STRTAB: u32 = 3;
    const SHF_WRITE: u64 = 1;
    const SHF_ALLOC: u64 = 2;
    const SHF_EXEC: u64 = 4;

    let shdrs: [(u32, u32, u64, usize, usize, u64); 11] = [
        (name_offs[0], 0, 0, 0, 0, 0),
        (name_offs[1], SHT_PROGBITS, SHF_ALLOC | SHF_EXEC, text_off, text_size, 16),
        (name_offs[2], SHT_PROGBITS, SHF_ALLOC, rodata_off, rodata.len(), 16),
        (name_offs[3], SHT_PROGBITS, SHF_ALLOC, meta_off, meta_bytes.len(), 16),
        (name_offs[4], SHT_PROGBITS, SHF_ALLOC, pcmap_off, pcmap_len, 16),
        (name_offs[5], SHT_PROGBITS, SHF_ALLOC, imports_off, imports_len, 16),
        (name_offs[6], SHT_PROGBITS, SHF_ALLOC, rebases_off, rebases_len, 16),
        (name_offs[7], SHT_PROGBITS, SHF_ALLOC, objc_off, objc_len, 16),
        (name_offs[8], SHT_PROGBITS, SHF_ALLOC | SHF_WRITE, data_off, data.len(), 16),
        (name_offs[9], SHT_PROGBITS, SHF_ALLOC | SHF_WRITE, got_off, got_bytes_len, 16),
        (name_offs[10], SHT_STRTAB, 0, shstrtab_off, shstrtab.len(), 1),
    ];

    for &(name, ty, flags, off, sz, align) in &shdrs {
        let mut sh = [0u8; 64];
        let addr = if (flags & SHF_ALLOC) != 0 { off as u64 } else { 0 };
        sh[0..4].copy_from_slice(&name.to_le_bytes());
        sh[4..8].copy_from_slice(&ty.to_le_bytes());
        sh[8..16].copy_from_slice(&flags.to_le_bytes());
        sh[16..24].copy_from_slice(&addr.to_le_bytes());
        sh[24..32].copy_from_slice(&(off as u64).to_le_bytes());
        sh[32..40].copy_from_slice(&(sz as u64).to_le_bytes());
        sh[48..56].copy_from_slice(&align.to_le_bytes());
        elf.extend_from_slice(&sh);
    }
    elf.resize(total_size, 0);
    elf
}

fn write_phdr(buf: &mut [u8], off: usize, p_type: u32, p_flags: u32, p_off: u64, p_vaddr: u64, p_size: u64) {
    buf[off..off + 4].copy_from_slice(&p_type.to_le_bytes());
    buf[off + 4..off + 8].copy_from_slice(&p_flags.to_le_bytes());
    buf[off + 8..off + 16].copy_from_slice(&p_off.to_le_bytes());
    buf[off + 16..off + 24].copy_from_slice(&p_vaddr.to_le_bytes());
    buf[off + 24..off + 32].copy_from_slice(&p_vaddr.to_le_bytes());
    buf[off + 32..off + 40].copy_from_slice(&p_size.to_le_bytes());
    buf[off + 40..off + 48].copy_from_slice(&p_size.to_le_bytes());
    buf[off + 48..off + 56].copy_from_slice(&(PAGE_ALIGN as u64).to_le_bytes());
}

/// Zero-copy borrowed import record yielded from `.oma.imports`.
#[derive(Debug, Clone, Copy)]
pub struct OmaImportRef<'a> {
    pub symbol: &'a str,
    pub dylib_ordinal: i32,
    pub bind_va: u64,
    pub addend: i64,
    pub got_slot: u32,
}

/// Zero-copy parsed view of an emitted `.aot.elf` artifact for instant launch-time loading.
#[derive(Debug)]
pub struct ParsedAotElf<'a> {
    pub meta: OmaMetaHeader,
    pub text: &'a [u8],
    pub rodata: &'a [u8],
    pub data: &'a [u8],
    pub pcmap_raw: &'a [u8],
    pub pcmap_file_off: usize,
    pub imports_raw: &'a [u8],
    pub rebases_raw: &'a [u8],
}

impl<'a> ParsedAotElf<'a> {
    pub fn parse(elf: &'a [u8]) -> Result<Self, String> {
        if elf.len() < 64 || &elf[0..4] != b"\x7fELF" {
            return Err("not an ELF64 file".into());
        }
        let shoff = u64::from_le_bytes(elf[40..48].try_into().unwrap()) as usize;
        let shnum = u16::from_le_bytes(elf[60..62].try_into().unwrap()) as usize;
        let shstrndx = u16::from_le_bytes(elf[62..64].try_into().unwrap()) as usize;
        if shoff + shnum * 64 > elf.len() || shstrndx >= shnum {
            return Err("corrupt ELF section header table".into());
        }
        let str_sh = shoff + shstrndx * 64;
        let str_off = u64::from_le_bytes(elf[str_sh + 24..str_sh + 32].try_into().unwrap()) as usize;
        let str_sz = u64::from_le_bytes(elf[str_sh + 32..str_sh + 40].try_into().unwrap()) as usize;
        let shstr = elf.get(str_off..str_off + str_sz).ok_or("corrupt .shstrtab")?;

        let mut meta_raw: Option<&'a [u8]> = None;
        let mut text: &'a [u8] = &[];
        let mut rodata: &'a [u8] = &[];
        let mut data: &'a [u8] = &[];
        let mut pcmap_raw: &'a [u8] = &[];
        let mut pcmap_file_off = 0usize;
        let mut imports_raw: &'a [u8] = &[];
        let mut rebases_raw: &'a [u8] = &[];

        for i in 0..shnum {
            let b = shoff + i * 64;
            let name_i = u32::from_le_bytes(elf[b..b + 4].try_into().unwrap()) as usize;
            let off = u64::from_le_bytes(elf[b + 24..b + 32].try_into().unwrap()) as usize;
            let sz = u64::from_le_bytes(elf[b + 32..b + 40].try_into().unwrap()) as usize;
            if let Some(sub) = shstr.get(name_i..) {
                let end = sub.iter().position(|&c| c == 0).unwrap_or(sub.len());
                if let Ok(name) = std::str::from_utf8(&sub[..end]) {
                    if let Some(payload) = elf.get(off..off + sz) {
                        match name {
                            ".oma.meta" => meta_raw = Some(payload),
                            ".text" => text = payload,
                            ".rodata" => rodata = payload,
                            ".data" => data = payload,
                            ".oma.pcmap" => {
                                pcmap_raw = payload;
                                pcmap_file_off = off;
                            }
                            ".oma.imports" => imports_raw = payload,
                            ".oma.rebases" => rebases_raw = payload,
                            _ => {}
                        }
                    }
                }
            }
        }

        let meta = OmaMetaHeader::from_bytes(meta_raw.ok_or("missing .oma.meta")?)?;
        Ok(Self {
            meta,
            text,
            rodata,
            data,
            pcmap_raw,
            pcmap_file_off,
            imports_raw,
            rebases_raw,
        })
    }

    /// Zero-copy iterator over `.oma.imports` records (zero `String` or `Vec` heap allocations).
    pub fn iter_imports(&self) -> impl Iterator<Item = OmaImportRef<'a>> + '_ {
        let raw = self.imports_raw;
        let (count, strings_off) = if raw.len() >= 8 {
            (
                u32::from_le_bytes(raw[0..4].try_into().unwrap()) as usize,
                u32::from_le_bytes(raw[4..8].try_into().unwrap()) as usize,
            )
        } else {
            (0, 0)
        };
        let safe_count = count.min(raw.len().saturating_sub(8) / 32);
        (0..safe_count).map(move |i| {
            let o = 8 + i * 32;
            let s_off = u32::from_le_bytes(raw[o..o + 4].try_into().unwrap()) as usize;
            let s_len = u32::from_le_bytes(raw[o + 4..o + 8].try_into().unwrap()) as usize;
            let ord = i32::from_le_bytes(raw[o + 8..o + 12].try_into().unwrap());
            let got_slot = u32::from_le_bytes(raw[o + 12..o + 16].try_into().unwrap());
            let bind_va = u64::from_le_bytes(raw[o + 16..o + 24].try_into().unwrap());
            let addend = i64::from_le_bytes(raw[o + 24..o + 32].try_into().unwrap());
            let symbol = raw
                .get(strings_off + s_off..strings_off + s_off + s_len)
                .and_then(|s| std::str::from_utf8(s).ok())
                .unwrap_or("");
            OmaImportRef {
                symbol,
                dylib_ordinal: ord,
                bind_va,
                addend,
                got_slot,
            }
        })
    }

    /// Zero-copy iterator over `(va, target_va)` rebase records in `.oma.rebases`.
    pub fn iter_rebases(&self) -> impl Iterator<Item = (u64, u64)> + '_ {
        let raw = self.rebases_raw;
        let count = raw.len() / 16;
        (0..count).map(move |i| {
            let o = i * 16;
            let a = u64::from_le_bytes(raw[o..o + 8].try_into().unwrap());
            let t = u64::from_le_bytes(raw[o + 8..o + 16].try_into().unwrap());
            (a, t)
        })
    }
}
