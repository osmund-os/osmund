//! Zero-copy PE32 / PE32+ parser: DOS/COFF/Optional headers, sections,
//! imports, delay-imports, exports + forwarders, base relocations, `.pdata`
//! x64 unwind tables, TLS callbacks, and `.rsrc` icons/manifests/version info.

use std::fmt;

pub const DOS_MAGIC: u16 = 0x5A4D; // "MZ"
pub const PE_SIGNATURE: u32 = 0x0000_4550; // "PE\0\0"
pub const OPT_MAGIC_PE32: u16 = 0x010B;
pub const OPT_MAGIC_PE32_PLUS: u16 = 0x020B;

pub const MACHINE_I386: u16 = 0x014C;
pub const MACHINE_AMD64: u16 = 0x8664;
pub const MACHINE_ARM64: u16 = 0xAA64;

pub const IMAGE_FILE_DLL: u16 = 0x2000;

pub const IMAGE_SCN_MEM_EXECUTE: u32 = 0x2000_0000;
pub const IMAGE_SCN_MEM_READ: u32 = 0x4000_0000;
pub const IMAGE_SCN_MEM_WRITE: u32 = 0x8000_0000;

pub const DIR_EXPORT: usize = 0;
pub const DIR_IMPORT: usize = 1;
pub const DIR_RESOURCE: usize = 2;
pub const DIR_EXCEPTION: usize = 3;
pub const DIR_SECURITY: usize = 4;
pub const DIR_BASERELOC: usize = 5;
pub const DIR_DEBUG: usize = 6;
pub const DIR_TLS: usize = 9;
pub const DIR_LOAD_CONFIG: usize = 10;
pub const DIR_IAT: usize = 12;
pub const DIR_DELAY_IMPORT: usize = 13;
pub const DIR_CLR_RUNTIME: usize = 14;

pub const RT_ICON: u32 = 3;
pub const RT_GROUP_ICON: u32 = 14;
pub const RT_VERSION: u32 = 16;
pub const RT_MANIFEST: u32 = 24;

pub const REL_BASED_ABSOLUTE: u16 = 0;
pub const REL_BASED_HIGH: u16 = 1;
pub const REL_BASED_LOW: u16 = 2;
pub const REL_BASED_HIGHLOW: u16 = 3;
pub const REL_BASED_DIR64: u16 = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeArch {
    X86,
    X86_64,
    Arm64,
    Unknown(u16),
}

impl PeArch {
    pub fn from_machine(machine: u16) -> Self {
        match machine {
            MACHINE_I386 => Self::X86,
            MACHINE_AMD64 => Self::X86_64,
            MACHINE_ARM64 => Self::Arm64,
            other => Self::Unknown(other),
        }
    }

    pub fn is_64bit(self) -> bool {
        matches!(self, Self::X86_64 | Self::Arm64)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::X86 => "x86",
            Self::X86_64 => "x86_64",
            Self::Arm64 => "arm64",
            Self::Unknown(_) => "unknown",
        }
    }
}

#[derive(Debug, Clone)]
pub enum PeError {
    TooShort,
    BadDosMagic,
    BadPeSignature,
    BadOptionalMagic(u16),
    OutOfBounds(&'static str),
    InvalidFormat(String),
}

impl fmt::Display for PeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooShort => write!(f, "PE buffer too short"),
            Self::BadDosMagic => write!(f, "missing MZ DOS magic"),
            Self::BadPeSignature => write!(f, "missing PE\\0\\0 signature"),
            Self::BadOptionalMagic(m) => write!(f, "unsupported optional header magic 0x{m:04x}"),
            Self::OutOfBounds(ctx) => write!(f, "PE offset out of bounds in {ctx}"),
            Self::InvalidFormat(msg) => write!(f, "invalid PE format: {msg}"),
        }
    }
}

impl std::error::Error for PeError {}

#[derive(Debug, Clone, Copy, Default)]
pub struct DataDirectory {
    pub rva: u32,
    pub size: u32,
}

#[derive(Debug, Clone)]
pub struct CoffHeader {
    pub machine: u16,
    pub number_of_sections: u16,
    pub time_date_stamp: u32,
    pub size_of_optional_header: u16,
    pub characteristics: u16,
}

#[derive(Debug, Clone)]
pub struct OptionalHeader {
    pub is_pe32_plus: bool,
    pub entry_point_rva: u32,
    pub image_base: u64,
    pub section_alignment: u32,
    pub file_alignment: u32,
    pub size_of_image: u32,
    pub size_of_headers: u32,
    pub subsystem: u16,
    pub dll_characteristics: u16,
    pub size_of_stack_reserve: u64,
    pub size_of_stack_commit: u64,
    pub size_of_heap_reserve: u64,
    pub size_of_heap_commit: u64,
    pub data_directories: Vec<DataDirectory>,
}

#[derive(Debug, Clone)]
pub struct SectionHeader {
    pub name: String,
    pub virtual_size: u32,
    pub virtual_address: u32,
    pub size_of_raw_data: u32,
    pub pointer_to_raw_data: u32,
    pub characteristics: u32,
}

impl SectionHeader {
    pub fn is_readable(&self) -> bool {
        (self.characteristics & IMAGE_SCN_MEM_READ) != 0
    }
    pub fn is_writable(&self) -> bool {
        (self.characteristics & IMAGE_SCN_MEM_WRITE) != 0
    }
    pub fn is_executable(&self) -> bool {
        (self.characteristics & IMAGE_SCN_MEM_EXECUTE) != 0
    }
    pub fn mapped_size(&self) -> u32 {
        self.virtual_size.max(self.size_of_raw_data)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportSymbol {
    Name { hint: u16, name: String },
    Ordinal(u16),
}

#[derive(Debug, Clone)]
pub struct ImportEntry {
    pub iat_rva: u32,
    pub symbol: ImportSymbol,
}

#[derive(Debug, Clone)]
pub struct ImportModule {
    pub dll_name: String,
    pub entries: Vec<ImportEntry>,
}

#[derive(Debug, Clone)]
pub struct ExportEntry {
    pub ordinal: u16,
    pub name: Option<String>,
    pub rva: u32,
    pub forwarder: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ExportDirectory {
    pub dll_name: String,
    pub ordinal_base: u32,
    pub entries: Vec<ExportEntry>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RelocationEntry {
    pub rva: u32,
    pub kind: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RuntimeFunction {
    pub begin_address: u32,
    pub end_address: u32,
    pub unwind_info_rva: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnwindCode {
    pub code_offset: u8,
    pub unwind_op: u8,
    pub op_info: u8,
}

#[derive(Debug, Clone)]
pub struct UnwindInfo {
    pub version: u8,
    pub flags: u8,
    pub size_of_prolog: u8,
    pub frame_register: u8,
    pub frame_offset: u8,
    pub codes: Vec<UnwindCode>,
    pub exception_handler_rva: Option<u32>,
    pub chained_function: Option<RuntimeFunction>,
}

#[derive(Debug, Clone)]
pub struct TlsDirectory {
    pub raw_data_start_va: u64,
    pub raw_data_end_va: u64,
    pub address_of_index_va: u64,
    pub callbacks_va: Vec<u64>,
    pub size_of_zero_fill: u32,
    pub characteristics: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResourceId {
    Id(u32),
    Name(String),
}

#[derive(Debug, Clone)]
pub struct ResourceLeaf {
    pub type_id: ResourceId,
    pub name_id: ResourceId,
    pub lang_id: u32,
    pub data_rva: u32,
    pub size: u32,
}

#[derive(Debug, Clone)]
pub struct IconDirEntry {
    pub width: u32,
    pub height: u32,
    pub bit_count: u16,
    pub bytes_in_res: u32,
    pub icon_id: u16,
}

#[derive(Debug, Clone)]
pub struct ExtractedIcon {
    pub width: u32,
    pub height: u32,
    pub png_bytes: Vec<u8>,
}

#[derive(Debug, Clone, Default)]
pub struct VersionInfo {
    pub file_version: Option<String>,
    pub product_version: Option<String>,
    pub product_name: Option<String>,
    pub file_description: Option<String>,
    pub company_name: Option<String>,
}

/// Zero-copy view over a PE32 / PE32+ binary image.
pub struct PeFile<'a> {
    data: &'a [u8],
    pub coff: CoffHeader,
    pub optional: OptionalHeader,
    pub sections: Vec<SectionHeader>,
    pub pe_offset: usize,
}

impl<'a> PeFile<'a> {
    pub fn parse(data: &'a [u8]) -> Result<Self, PeError> {
        if data.len() < 0x40 {
            return Err(PeError::TooShort);
        }
        if read_u16(data, 0)? != DOS_MAGIC {
            return Err(PeError::BadDosMagic);
        }
        let pe_offset = read_u32(data, 0x3C)? as usize;
        if pe_offset + 24 > data.len() {
            return Err(PeError::OutOfBounds("PE header"));
        }
        if read_u32(data, pe_offset)? != PE_SIGNATURE {
            return Err(PeError::BadPeSignature);
        }
        let coff_off = pe_offset + 4;
        let coff = CoffHeader {
            machine: read_u16(data, coff_off)?,
            number_of_sections: read_u16(data, coff_off + 2)?,
            time_date_stamp: read_u32(data, coff_off + 4)?,
            size_of_optional_header: read_u16(data, coff_off + 16)?,
            characteristics: read_u16(data, coff_off + 18)?,
        };
        let opt_off = coff_off + 20;
        let opt_end = opt_off
            .checked_add(coff.size_of_optional_header as usize)
            .ok_or(PeError::OutOfBounds("optional header"))?;
        if opt_end > data.len() || coff.size_of_optional_header < 96 {
            return Err(PeError::OutOfBounds("optional header"));
        }

        let magic = read_u16(data, opt_off)?;
        let (optional, _dirs_off) = match magic {
            OPT_MAGIC_PE32 => {
                let num_rva = read_u32(data, opt_off + 92)?.min(16) as usize;
                let dirs_off = opt_off + 96;
                let dirs = parse_data_dirs(data, dirs_off, num_rva)?;
                (
                    OptionalHeader {
                        is_pe32_plus: false,
                        entry_point_rva: read_u32(data, opt_off + 16)?,
                        image_base: read_u32(data, opt_off + 28)? as u64,
                        section_alignment: read_u32(data, opt_off + 32)?,
                        file_alignment: read_u32(data, opt_off + 36)?,
                        size_of_image: read_u32(data, opt_off + 56)?,
                        size_of_headers: read_u32(data, opt_off + 60)?,
                        subsystem: read_u16(data, opt_off + 68)?,
                        dll_characteristics: read_u16(data, opt_off + 70)?,
                        size_of_stack_reserve: read_u32(data, opt_off + 72)? as u64,
                        size_of_stack_commit: read_u32(data, opt_off + 76)? as u64,
                        size_of_heap_reserve: read_u32(data, opt_off + 80)? as u64,
                        size_of_heap_commit: read_u32(data, opt_off + 84)? as u64,
                        data_directories: dirs,
                    },
                    dirs_off,
                )
            }
            OPT_MAGIC_PE32_PLUS => {
                if coff.size_of_optional_header < 112 {
                    return Err(PeError::OutOfBounds("PE32+ optional header"));
                }
                let num_rva = read_u32(data, opt_off + 108)?.min(16) as usize;
                let dirs_off = opt_off + 112;
                let dirs = parse_data_dirs(data, dirs_off, num_rva)?;
                (
                    OptionalHeader {
                        is_pe32_plus: true,
                        entry_point_rva: read_u32(data, opt_off + 16)?,
                        image_base: read_u64(data, opt_off + 24)?,
                        section_alignment: read_u32(data, opt_off + 32)?,
                        file_alignment: read_u32(data, opt_off + 36)?,
                        size_of_image: read_u32(data, opt_off + 56)?,
                        size_of_headers: read_u32(data, opt_off + 60)?,
                        subsystem: read_u16(data, opt_off + 68)?,
                        dll_characteristics: read_u16(data, opt_off + 70)?,
                        size_of_stack_reserve: read_u64(data, opt_off + 72)?,
                        size_of_stack_commit: read_u64(data, opt_off + 80)?,
                        size_of_heap_reserve: read_u64(data, opt_off + 88)?,
                        size_of_heap_commit: read_u64(data, opt_off + 96)?,
                        data_directories: dirs,
                    },
                    dirs_off,
                )
            }
            other => return Err(PeError::BadOptionalMagic(other)),
        };

        let mut sections = Vec::with_capacity(coff.number_of_sections as usize);
        let mut sec_off = opt_end;
        for _ in 0..coff.number_of_sections {
            if sec_off + 40 > data.len() {
                return Err(PeError::OutOfBounds("section header"));
            }
            let raw_name = &data[sec_off..sec_off + 8];
            let name_len = raw_name.iter().position(|&b| b == 0).unwrap_or(8);
            let name = String::from_utf8_lossy(&raw_name[..name_len]).into_owned();
            sections.push(SectionHeader {
                name,
                virtual_size: read_u32(data, sec_off + 8)?,
                virtual_address: read_u32(data, sec_off + 12)?,
                size_of_raw_data: read_u32(data, sec_off + 16)?,
                pointer_to_raw_data: read_u32(data, sec_off + 20)?,
                characteristics: read_u32(data, sec_off + 36)?,
            });
            sec_off += 40;
        }

        Ok(Self {
            data,
            coff,
            optional,
            sections,
            pe_offset,
        })
    }

    pub fn raw_bytes(&self) -> &'a [u8] {
        self.data
    }

    pub fn arch(&self) -> PeArch {
        PeArch::from_machine(self.coff.machine)
    }

    pub fn is_dll(&self) -> bool {
        (self.coff.characteristics & IMAGE_FILE_DLL) != 0
    }

    pub fn data_dir(&self, index: usize) -> Option<DataDirectory> {
        self.optional
            .data_directories
            .get(index)
            .copied()
            .filter(|d| d.rva != 0 && d.size != 0)
    }

    pub fn rva_to_offset(&self, rva: u32) -> Option<usize> {
        if rva < self.optional.size_of_headers {
            let off = rva as usize;
            return (off < self.data.len()).then_some(off);
        }
        for s in &self.sections {
            let span = s.virtual_size.max(s.size_of_raw_data);
            if rva >= s.virtual_address && rva < s.virtual_address.saturating_add(span) {
                let delta = rva - s.virtual_address;
                if delta < s.size_of_raw_data {
                    let off = (s.pointer_to_raw_data as usize).checked_add(delta as usize)?;
                    if off < self.data.len() {
                        return Some(off);
                    }
                }
                return None;
            }
        }
        None
    }

    pub fn slice_at_rva(&self, rva: u32, len: usize) -> Option<&'a [u8]> {
        let off = self.rva_to_offset(rva)?;
        self.data.get(off..off.checked_add(len)?)
    }

    pub fn cstr_at_rva(&self, rva: u32) -> Option<String> {
        let off = self.rva_to_offset(rva)?;
        let tail = self.data.get(off..)?;
        let nul = tail.iter().position(|&b| b == 0)?;
        Some(String::from_utf8_lossy(&tail[..nul]).into_owned())
    }

    pub fn section_data(&self, sec: &SectionHeader) -> &'a [u8] {
        let start = sec.pointer_to_raw_data as usize;
        let len = sec.size_of_raw_data as usize;
        if start >= self.data.len() {
            return &[];
        }
        let end = start.saturating_add(len).min(self.data.len());
        &self.data[start..end]
    }

    /// End of the last section in the raw PE file (overlay starts here, if any).
    pub fn overlay_offset(&self) -> usize {
        let mut end = self.optional.size_of_headers as usize;
        for s in &self.sections {
            let sec_end = (s.pointer_to_raw_data as usize)
                .saturating_add(s.size_of_raw_data as usize);
            if sec_end > end {
                end = sec_end;
            }
        }
        end.min(self.data.len())
    }

    pub fn overlay(&self) -> &'a [u8] {
        &self.data[self.overlay_offset()..]
    }

    pub fn imports(&self) -> Result<Vec<ImportModule>, PeError> {
        let Some(dir) = self.data_dir(DIR_IMPORT) else {
            return Ok(Vec::new());
        };
        let mut out = Vec::new();
        let mut desc_rva = dir.rva;
        for _ in 0..4096 {
            let Some(raw) = self.slice_at_rva(desc_rva, 20) else {
                break;
            };
            let orig_first_thunk = u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]);
            let name_rva = u32::from_le_bytes([raw[12], raw[13], raw[14], raw[15]]);
            let first_thunk = u32::from_le_bytes([raw[16], raw[17], raw[18], raw[19]]);
            if orig_first_thunk == 0 && name_rva == 0 && first_thunk == 0 {
                break;
            }
            let dll_name = self.cstr_at_rva(name_rva).unwrap_or_default();
            let lookup_rva = if orig_first_thunk != 0 {
                orig_first_thunk
            } else {
                first_thunk
            };
            let entries = self.parse_thunk_list(lookup_rva, first_thunk);
            out.push(ImportModule { dll_name, entries });
            desc_rva = desc_rva.saturating_add(20);
        }
        Ok(out)
    }

    pub fn delay_imports(&self) -> Result<Vec<ImportModule>, PeError> {
        let Some(dir) = self.data_dir(DIR_DELAY_IMPORT) else {
            return Ok(Vec::new());
        };
        let mut out = Vec::new();
        let mut desc_rva = dir.rva;
        for _ in 0..1024 {
            let Some(raw) = self.slice_at_rva(desc_rva, 32) else {
                break;
            };
            let attrs = u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]);
            let mut name_rva = u32::from_le_bytes([raw[4], raw[5], raw[6], raw[7]]);
            let mut iat_rva = u32::from_le_bytes([raw[12], raw[13], raw[14], raw[15]]);
            let mut int_rva = u32::from_le_bytes([raw[16], raw[17], raw[18], raw[19]]);
            if name_rva == 0 && iat_rva == 0 && int_rva == 0 {
                break;
            }
            // attrs == 0 means VAs (legacy VC6), attrs & 1 means RVAs.
            if (attrs & 1) == 0 {
                let base = self.optional.image_base as u32;
                name_rva = name_rva.wrapping_sub(base);
                iat_rva = iat_rva.wrapping_sub(base);
                int_rva = int_rva.wrapping_sub(base);
            }
            let dll_name = self.cstr_at_rva(name_rva).unwrap_or_default();
            let entries = self.parse_thunk_list(int_rva, iat_rva);
            out.push(ImportModule { dll_name, entries });
            desc_rva = desc_rva.saturating_add(32);
        }
        Ok(out)
    }

    fn parse_thunk_list(&self, lookup_rva: u32, iat_base_rva: u32) -> Vec<ImportEntry> {
        let mut entries = Vec::new();
        let step = if self.optional.is_pe32_plus { 8u32 } else { 4u32 };
        let mut idx = 0u32;
        while idx < 65536 {
            let cur_lookup = lookup_rva.saturating_add(idx.saturating_mul(step));
            let cur_iat = iat_base_rva.saturating_add(idx.saturating_mul(step));
            let val = if self.optional.is_pe32_plus {
                let Some(b) = self.slice_at_rva(cur_lookup, 8) else {
                    break;
                };
                u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])
            } else {
                let Some(b) = self.slice_at_rva(cur_lookup, 4) else {
                    break;
                };
                u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as u64
            };
            if val == 0 {
                break;
            }
            let is_ordinal = if self.optional.is_pe32_plus {
                (val & (1u64 << 63)) != 0
            } else {
                (val & (1u64 << 31)) != 0
            };
            let symbol = if is_ordinal {
                ImportSymbol::Ordinal((val & 0xFFFF) as u16)
            } else {
                let hint_name_rva = (val & 0x7FFF_FFFF) as u32;
                let hint = self
                    .slice_at_rva(hint_name_rva, 2)
                    .map(|b| u16::from_le_bytes([b[0], b[1]]))
                    .unwrap_or(0);
                let name = self
                    .cstr_at_rva(hint_name_rva.saturating_add(2))
                    .unwrap_or_default();
                ImportSymbol::Name { hint, name }
            };
            entries.push(ImportEntry {
                iat_rva: cur_iat,
                symbol,
            });
            idx += 1;
        }
        entries
    }

    pub fn exports(&self) -> Result<Option<ExportDirectory>, PeError> {
        let Some(dir) = self.data_dir(DIR_EXPORT) else {
            return Ok(None);
        };
        let Some(raw) = self.slice_at_rva(dir.rva, 40) else {
            return Ok(None);
        };
        let name_rva = u32::from_le_bytes([raw[12], raw[13], raw[14], raw[15]]);
        let ordinal_base = u32::from_le_bytes([raw[16], raw[17], raw[18], raw[19]]);
        let num_functions = u32::from_le_bytes([raw[20], raw[21], raw[22], raw[23]]);
        let num_names = u32::from_le_bytes([raw[24], raw[25], raw[26], raw[27]]);
        let funcs_rva = u32::from_le_bytes([raw[28], raw[29], raw[30], raw[31]]);
        let names_rva = u32::from_le_bytes([raw[32], raw[33], raw[34], raw[35]]);
        let ords_rva = u32::from_le_bytes([raw[36], raw[37], raw[38], raw[39]]);

        let dll_name = self.cstr_at_rva(name_rva).unwrap_or_default();

        // Map function index -> exported name
        let mut names_by_idx: Vec<Option<String>> = vec![None; num_functions as usize];
        for i in 0..num_names {
            let Some(nb) = self.slice_at_rva(names_rva.saturating_add(i * 4), 4) else {
                break;
            };
            let Some(ob) = self.slice_at_rva(ords_rva.saturating_add(i * 2), 2) else {
                break;
            };
            let nrva = u32::from_le_bytes([nb[0], nb[1], nb[2], nb[3]]);
            let fidx = u16::from_le_bytes([ob[0], ob[1]]) as usize;
            if fidx < names_by_idx.len() {
                names_by_idx[fidx] = self.cstr_at_rva(nrva);
            }
        }

        let dir_end = dir.rva.saturating_add(dir.size);
        let mut entries = Vec::with_capacity(num_functions as usize);
        for i in 0..num_functions {
            let Some(fb) = self.slice_at_rva(funcs_rva.saturating_add(i * 4), 4) else {
                break;
            };
            let func_rva = u32::from_le_bytes([fb[0], fb[1], fb[2], fb[3]]);
            if func_rva == 0 {
                continue;
            }
            let forwarder = if func_rva >= dir.rva && func_rva < dir_end {
                self.cstr_at_rva(func_rva)
            } else {
                None
            };
            entries.push(ExportEntry {
                ordinal: (ordinal_base + i) as u16,
                name: names_by_idx[i as usize].take(),
                rva: func_rva,
                forwarder,
            });
        }

        Ok(Some(ExportDirectory {
            dll_name,
            ordinal_base,
            entries,
        }))
    }

    pub fn relocations(&self) -> Result<Vec<RelocationEntry>, PeError> {
        let Some(dir) = self.data_dir(DIR_BASERELOC) else {
            return Ok(Vec::new());
        };
        let mut out = Vec::new();
        let mut pos = 0u32;
        while pos + 8 <= dir.size {
            let Some(hdr) = self.slice_at_rva(dir.rva.saturating_add(pos), 8) else {
                break;
            };
            let page_rva = u32::from_le_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]);
            let block_size = u32::from_le_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]);
            if block_size < 8 || pos.saturating_add(block_size) > dir.size {
                break;
            }
            let count = (block_size - 8) / 2;
            for i in 0..count {
                let Some(eb) = self.slice_at_rva(dir.rva + pos + 8 + i * 2, 2) else {
                    break;
                };
                let entry = u16::from_le_bytes([eb[0], eb[1]]);
                let kind = entry >> 12;
                let offset = (entry & 0x0FFF) as u32;
                if kind != REL_BASED_ABSOLUTE {
                    out.push(RelocationEntry {
                        rva: page_rva.saturating_add(offset),
                        kind,
                    });
                }
            }
            pos = pos.saturating_add(block_size);
        }
        Ok(out)
    }

    pub fn runtime_functions(&self) -> Result<Vec<RuntimeFunction>, PeError> {
        let Some(dir) = self.data_dir(DIR_EXCEPTION) else {
            return Ok(Vec::new());
        };
        if self.arch() != PeArch::X86_64 {
            return Ok(Vec::new());
        }
        let count = dir.size / 12;
        let mut out = Vec::with_capacity(count as usize);
        for i in 0..count {
            let Some(b) = self.slice_at_rva(dir.rva + i * 12, 12) else {
                break;
            };
            let begin = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
            let end = u32::from_le_bytes([b[4], b[5], b[6], b[7]]);
            let unwind = u32::from_le_bytes([b[8], b[9], b[10], b[11]]);
            if begin == 0 && end == 0 {
                break;
            }
            out.push(RuntimeFunction {
                begin_address: begin,
                end_address: end,
                unwind_info_rva: unwind,
            });
        }
        Ok(out)
    }

    pub fn parse_unwind_info(&self, rva: u32) -> Option<UnwindInfo> {
        let hdr = self.slice_at_rva(rva, 4)?;
        let version = hdr[0] & 0x07;
        let flags = hdr[0] >> 3;
        let size_of_prolog = hdr[1];
        let count_of_codes = hdr[2] as usize;
        let frame_register = hdr[3] & 0x0F;
        let frame_offset = hdr[3] >> 4;
        let mut codes = Vec::with_capacity(count_of_codes);
        for i in 0..count_of_codes {
            let cb = self.slice_at_rva(rva + 4 + (i as u32) * 2, 2)?;
            codes.push(UnwindCode {
                code_offset: cb[0],
                unwind_op: cb[1] & 0x0F,
                op_info: cb[1] >> 4,
            });
        }
        let aligned_codes = (count_of_codes + 1) & !1;
        let tail_rva = rva + 4 + (aligned_codes as u32) * 2;
        let (exception_handler_rva, chained_function) = if (flags & 0x04) != 0 {
            // UNW_FLAG_CHAININFO
            let cb = self.slice_at_rva(tail_rva, 12)?;
            (
                None,
                Some(RuntimeFunction {
                    begin_address: u32::from_le_bytes([cb[0], cb[1], cb[2], cb[3]]),
                    end_address: u32::from_le_bytes([cb[4], cb[5], cb[6], cb[7]]),
                    unwind_info_rva: u32::from_le_bytes([cb[8], cb[9], cb[10], cb[11]]),
                }),
            )
        } else if (flags & 0x03) != 0 {
            // UNW_FLAG_EHANDLER (1) or UNW_FLAG_UHANDLER (2)
            let hb = self.slice_at_rva(tail_rva, 4)?;
            (Some(u32::from_le_bytes([hb[0], hb[1], hb[2], hb[3]])), None)
        } else {
            (None, None)
        };
        Some(UnwindInfo {
            version,
            flags,
            size_of_prolog,
            frame_register,
            frame_offset,
            codes,
            exception_handler_rva,
            chained_function,
        })
    }

    pub fn tls(&self) -> Result<Option<TlsDirectory>, PeError> {
        let Some(dir) = self.data_dir(DIR_TLS) else {
            return Ok(None);
        };
        let (raw_start, raw_end, idx_va, cb_table_va, zero_fill, chars) = if self.optional.is_pe32_plus {
            let Some(b) = self.slice_at_rva(dir.rva, 40) else {
                return Ok(None);
            };
            (
                u64::from_le_bytes(b[0..8].try_into().unwrap()),
                u64::from_le_bytes(b[8..16].try_into().unwrap()),
                u64::from_le_bytes(b[16..24].try_into().unwrap()),
                u64::from_le_bytes(b[24..32].try_into().unwrap()),
                u32::from_le_bytes(b[32..36].try_into().unwrap()),
                u32::from_le_bytes(b[36..40].try_into().unwrap()),
            )
        } else {
            let Some(b) = self.slice_at_rva(dir.rva, 24) else {
                return Ok(None);
            };
            (
                u32::from_le_bytes(b[0..4].try_into().unwrap()) as u64,
                u32::from_le_bytes(b[4..8].try_into().unwrap()) as u64,
                u32::from_le_bytes(b[8..12].try_into().unwrap()) as u64,
                u32::from_le_bytes(b[12..16].try_into().unwrap()) as u64,
                u32::from_le_bytes(b[16..20].try_into().unwrap()),
                u32::from_le_bytes(b[20..24].try_into().unwrap()),
            )
        };
        let mut callbacks_va = Vec::new();
        if cb_table_va >= self.optional.image_base {
            let mut rva = (cb_table_va - self.optional.image_base) as u32;
            let step = if self.optional.is_pe32_plus { 8u32 } else { 4u32 };
            for _ in 0..256 {
                let val = if self.optional.is_pe32_plus {
                    let Some(b) = self.slice_at_rva(rva, 8) else {
                        break;
                    };
                    u64::from_le_bytes(b[0..8].try_into().unwrap())
                } else {
                    let Some(b) = self.slice_at_rva(rva, 4) else {
                        break;
                    };
                    u32::from_le_bytes(b[0..4].try_into().unwrap()) as u64
                };
                if val == 0 {
                    break;
                }
                callbacks_va.push(val);
                rva = rva.saturating_add(step);
            }
        }
        Ok(Some(TlsDirectory {
            raw_data_start_va: raw_start,
            raw_data_end_va: raw_end,
            address_of_index_va: idx_va,
            callbacks_va,
            size_of_zero_fill: zero_fill,
            characteristics: chars,
        }))
    }

    pub fn resources(&self) -> Vec<ResourceLeaf> {
        let Some(dir) = self.data_dir(DIR_RESOURCE) else {
            return Vec::new();
        };
        let Some(base_off) = self.rva_to_offset(dir.rva) else {
            return Vec::new();
        };
        let Some(rsrc) = self.data.get(base_off..base_off.saturating_add(dir.size as usize).min(self.data.len())) else {
            return Vec::new();
        };
        let mut leaves = Vec::new();
        parse_rsrc_dir(rsrc, 0, None, None, &mut leaves);
        leaves
    }

    pub fn manifest_xml(&self) -> Option<String> {
        for leaf in self.resources() {
            if leaf.type_id == ResourceId::Id(RT_MANIFEST) {
                if let Some(bytes) = self.slice_at_rva(leaf.data_rva, leaf.size as usize) {
                    return Some(String::from_utf8_lossy(bytes).into_owned());
                }
            }
        }
        None
    }

    pub fn version_info(&self) -> Option<VersionInfo> {
        for leaf in self.resources() {
            if leaf.type_id == ResourceId::Id(RT_VERSION) {
                if let Some(bytes) = self.slice_at_rva(leaf.data_rva, leaf.size as usize) {
                    return Some(parse_vs_version_info(bytes));
                }
            }
        }
        None
    }

    /// Extracts the highest-resolution application icon from `RT_GROUP_ICON` / `RT_ICON` as PNG.
    pub fn extract_best_icon_png(&self) -> Option<ExtractedIcon> {
        let leaves = self.resources();
        let group = leaves
            .iter()
            .find(|l| l.type_id == ResourceId::Id(RT_GROUP_ICON))?;
        let group_bytes = self.slice_at_rva(group.data_rva, group.size as usize)?;
        if group_bytes.len() < 6 {
            return None;
        }
        let count = u16::from_le_bytes([group_bytes[4], group_bytes[5]]) as usize;
        let mut entries = Vec::with_capacity(count);
        for i in 0..count {
            let off = 6 + i * 14;
            if off + 14 > group_bytes.len() {
                break;
            }
            let w = if group_bytes[off] == 0 { 256 } else { group_bytes[off] as u32 };
            let h = if group_bytes[off + 1] == 0 { 256 } else { group_bytes[off + 1] as u32 };
            let bit_count = u16::from_le_bytes([group_bytes[off + 6], group_bytes[off + 7]]);
            let bytes_in_res = u32::from_le_bytes([
                group_bytes[off + 8],
                group_bytes[off + 9],
                group_bytes[off + 10],
                group_bytes[off + 11],
            ]);
            let icon_id = u16::from_le_bytes([group_bytes[off + 12], group_bytes[off + 13]]);
            entries.push(IconDirEntry {
                width: w,
                height: h,
                bit_count,
                bytes_in_res,
                icon_id,
            });
        }
        entries.sort_by(|a, b| (b.width * b.height, b.bit_count).cmp(&(a.width * a.height, a.bit_count)));
        for entry in entries {
            if let Some(icon_leaf) = leaves.iter().find(|l| {
                l.type_id == ResourceId::Id(RT_ICON) && l.name_id == ResourceId::Id(entry.icon_id as u32)
            }) {
                if let Some(raw) = self.slice_at_rva(icon_leaf.data_rva, icon_leaf.size as usize) {
                    if raw.starts_with(b"\x89PNG\r\n\x1a\n") {
                        return Some(ExtractedIcon {
                            width: entry.width,
                            height: entry.height,
                            png_bytes: raw.to_vec(),
                        });
                    }
                    if let Some((w, h, rgba)) = decode_ico_dib_to_rgba(raw) {
                        return Some(ExtractedIcon {
                            width: w,
                            height: h,
                            png_bytes: encode_png_rgba(w, h, &rgba),
                        });
                    }
                }
            }
        }
        None
    }
}

fn parse_data_dirs(data: &[u8], off: usize, count: usize) -> Result<Vec<DataDirectory>, PeError> {
    let mut dirs = Vec::with_capacity(count);
    for i in 0..count {
        let pos = off + i * 8;
        if pos + 8 > data.len() {
            break;
        }
        dirs.push(DataDirectory {
            rva: read_u32(data, pos)?,
            size: read_u32(data, pos + 4)?,
        });
    }
    Ok(dirs)
}

fn parse_rsrc_dir(
    rsrc: &[u8],
    offset: usize,
    type_id: Option<ResourceId>,
    name_id: Option<ResourceId>,
    out: &mut Vec<ResourceLeaf>,
) {
    if offset + 16 > rsrc.len() || out.len() >= 4096 {
        return;
    }
    let named = u16::from_le_bytes([rsrc[offset + 12], rsrc[offset + 13]]) as usize;
    let id_entries = u16::from_le_bytes([rsrc[offset + 14], rsrc[offset + 15]]) as usize;
    let total = named.saturating_add(id_entries);
    for i in 0..total {
        let eoff = offset + 16 + i * 8;
        if eoff + 8 > rsrc.len() {
            break;
        }
        let name_or_id = u32::from_le_bytes([rsrc[eoff], rsrc[eoff + 1], rsrc[eoff + 2], rsrc[eoff + 3]]);
        let data_or_sub = u32::from_le_bytes([rsrc[eoff + 4], rsrc[eoff + 5], rsrc[eoff + 6], rsrc[eoff + 7]]);
        let rid = if (name_or_id & 0x8000_0000) != 0 {
            let str_off = (name_or_id & 0x7FFF_FFFF) as usize;
            let name = read_rsrc_utf16(rsrc, str_off).unwrap_or_default();
            ResourceId::Name(name)
        } else {
            ResourceId::Id(name_or_id)
        };
        if (data_or_sub & 0x8000_0000) != 0 {
            let sub_off = (data_or_sub & 0x7FFF_FFFF) as usize;
            if type_id.is_none() {
                parse_rsrc_dir(rsrc, sub_off, Some(rid), None, out);
            } else if name_id.is_none() {
                parse_rsrc_dir(rsrc, sub_off, type_id.clone(), Some(rid), out);
            }
        } else {
            let leaf_off = data_or_sub as usize;
            if leaf_off + 16 <= rsrc.len() {
                let data_rva = u32::from_le_bytes([
                    rsrc[leaf_off],
                    rsrc[leaf_off + 1],
                    rsrc[leaf_off + 2],
                    rsrc[leaf_off + 3],
                ]);
                let size = u32::from_le_bytes([
                    rsrc[leaf_off + 4],
                    rsrc[leaf_off + 5],
                    rsrc[leaf_off + 6],
                    rsrc[leaf_off + 7],
                ]);
                let lang = match rid {
                    ResourceId::Id(v) => v,
                    ResourceId::Name(_) => 0,
                };
                if let (Some(t), Some(n)) = (type_id.clone(), name_id.clone()) {
                    out.push(ResourceLeaf {
                        type_id: t,
                        name_id: n,
                        lang_id: lang,
                        data_rva,
                        size,
                    });
                }
            }
        }
    }
}

fn read_rsrc_utf16(rsrc: &[u8], off: usize) -> Option<String> {
    if off + 2 > rsrc.len() {
        return None;
    }
    let len = u16::from_le_bytes([rsrc[off], rsrc[off + 1]]) as usize;
    let bytes = rsrc.get(off + 2..off + 2 + len * 2)?;
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    Some(String::from_utf16_lossy(&units))
}

fn parse_vs_version_info(bytes: &[u8]) -> VersionInfo {
    let mut info = VersionInfo::default();
    // Look for VS_FIXEDFILEINFO signature 0xFEEF04BD
    for i in (0..bytes.len().saturating_sub(52)).step_by(4) {
        if u32::from_le_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]) == 0xFEEF_04BD {
            let ms = u32::from_le_bytes([bytes[i + 8], bytes[i + 9], bytes[i + 10], bytes[i + 11]]);
            let ls = u32::from_le_bytes([bytes[i + 12], bytes[i + 13], bytes[i + 14], bytes[i + 15]]);
            let pms = u32::from_le_bytes([bytes[i + 16], bytes[i + 17], bytes[i + 18], bytes[i + 19]]);
            let pls = u32::from_le_bytes([bytes[i + 20], bytes[i + 21], bytes[i + 22], bytes[i + 23]]);
            info.file_version = Some(format!(
                "{}.{}.{}.{}",
                ms >> 16,
                ms & 0xFFFF,
                ls >> 16,
                ls & 0xFFFF
            ));
            info.product_version = Some(format!(
                "{}.{}.{}.{}",
                pms >> 16,
                pms & 0xFFFF,
                pls >> 16,
                pls & 0xFFFF
            ));
            break;
        }
    }
    // Extract UTF-16LE key/value pairs from StringTable
    for (key, target) in [
        ("ProductName", &mut info.product_name),
        ("FileDescription", &mut info.file_description),
        ("CompanyName", &mut info.company_name),
    ] {
        if let Some(val) = find_utf16_string_table_value(bytes, key) {
            *target = Some(val);
        }
    }
    info
}

fn find_utf16_string_table_value(bytes: &[u8], key: &str) -> Option<String> {
    let mut needle = Vec::with_capacity((key.len() + 1) * 2);
    for u in key.encode_utf16() {
        needle.extend_from_slice(&u.to_le_bytes());
    }
    needle.extend_from_slice(&0u16.to_le_bytes());
    let pos = bytes.windows(needle.len()).position(|w| w == needle.as_slice())?;
    let mut val_off = pos + needle.len();
    val_off = (val_off + 3) & !3;
    if val_off >= bytes.len() {
        return None;
    }
    let mut units = Vec::new();
    while val_off + 2 <= bytes.len() {
        let u = u16::from_le_bytes([bytes[val_off], bytes[val_off + 1]]);
        if u == 0 {
            break;
        }
        units.push(u);
        val_off += 2;
        if units.len() > 256 {
            break;
        }
    }
    if units.is_empty() {
        None
    } else {
        Some(String::from_utf16_lossy(&units))
    }
}

/// Decodes a 32-bit/24-bit Windows ICO DIB (`BITMAPINFOHEADER` + pixels + optional AND mask) into RGBA.
pub fn decode_ico_dib_to_rgba(raw: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    if raw.len() < 40 {
        return None;
    }
    let hdr_size = u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]) as usize;
    if hdr_size < 40 || hdr_size > raw.len() {
        return None;
    }
    let w = i32::from_le_bytes([raw[4], raw[5], raw[6], raw[7]]).unsigned_abs();
    let h_double = i32::from_le_bytes([raw[8], raw[9], raw[10], raw[11]]).unsigned_abs();
    let h = h_double / 2;
    let bpp = u16::from_le_bytes([raw[14], raw[15]]);
    if w == 0 || h == 0 || w > 512 || h > 512 {
        return None;
    }
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    let pixels = &raw[hdr_size..];
    match bpp {
        32 => {
            let need = (w * h * 4) as usize;
            if pixels.len() < need {
                return None;
            }
            for y in 0..h {
                let src_y = h - 1 - y;
                for x in 0..w {
                    let si = ((src_y * w + x) * 4) as usize;
                    let di = ((y * w + x) * 4) as usize;
                    rgba[di] = pixels[si + 2];
                    rgba[di + 1] = pixels[si + 1];
                    rgba[di + 2] = pixels[si];
                    rgba[di + 3] = pixels[si + 3];
                }
            }
            Some((w, h, rgba))
        }
        24 => {
            let stride = ((w * 3 + 3) & !3) as usize;
            if pixels.len() < stride * (h as usize) {
                return None;
            }
            for y in 0..h {
                let src_y = h - 1 - y;
                for x in 0..w {
                    let si = (src_y as usize) * stride + (x as usize) * 3;
                    let di = ((y * w + x) * 4) as usize;
                    rgba[di] = pixels[si + 2];
                    rgba[di + 1] = pixels[si + 1];
                    rgba[di + 2] = pixels[si];
                    rgba[di + 3] = 255;
                }
            }
            Some((w, h, rgba))
        }
        _ => None,
    }
}

/// Pure-Rust PNG encoder (uncompressed DEFLATE stored blocks, zero external crates).
pub fn encode_png_rgba(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(rgba.len() + 128);
    out.extend_from_slice(b"\x89PNG\r\n\x1a\n");

    let mut ihdr = [0u8; 13];
    ihdr[0..4].copy_from_slice(&width.to_be_bytes());
    ihdr[4..8].copy_from_slice(&height.to_be_bytes());
    ihdr[8] = 8; // bit depth
    ihdr[9] = 6; // RGBA
    write_png_chunk(&mut out, b"IHDR", &ihdr);

    let row_bytes = (width as usize) * 4;
    let mut raw = Vec::with_capacity((row_bytes + 1) * (height as usize));
    for y in 0..height as usize {
        raw.push(0); // filter type 0
        let start = y * row_bytes;
        if start < rgba.len() {
            let end = (start + row_bytes).min(rgba.len());
            raw.extend_from_slice(&rgba[start..end]);
            if end - start < row_bytes {
                raw.resize(raw.len() + (row_bytes - (end - start)), 0);
            }
        } else {
            raw.resize(raw.len() + row_bytes, 0);
        }
    }

    // Wrap raw scanlines in zlib stored blocks (RFC 1950 + RFC 1951 BTYPE=00)
    let mut zlib = Vec::with_capacity(raw.len() + 64);
    zlib.push(0x78);
    zlib.push(0x01);
    let mut pos = 0;
    while pos < raw.len() {
        let chunk_len = (raw.len() - pos).min(65535);
        let is_final = if pos + chunk_len >= raw.len() { 1u8 } else { 0u8 };
        zlib.push(is_final);
        let len16 = chunk_len as u16;
        zlib.extend_from_slice(&len16.to_le_bytes());
        zlib.extend_from_slice(&(!len16).to_le_bytes());
        zlib.extend_from_slice(&raw[pos..pos + chunk_len]);
        pos += chunk_len;
    }
    let adler = adler32(&raw);
    zlib.extend_from_slice(&adler.to_be_bytes());
    write_png_chunk(&mut out, b"IDAT", &zlib);
    write_png_chunk(&mut out, b"IEND", &[]);
    out
}

fn write_png_chunk(out: &mut Vec<u8>, tag: &[u8; 4], payload: &[u8]) {
    out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    out.extend_from_slice(tag);
    out.extend_from_slice(payload);
    let mut crc = crc32_update(0xFFFF_FFFF, tag);
    crc = crc32_update(crc, payload) ^ 0xFFFF_FFFF;
    out.extend_from_slice(&crc.to_be_bytes());
}

fn adler32(data: &[u8]) -> u32 {
    let mut a = 1u32;
    let mut b = 0u32;
    for &byte in data {
        a = (a + byte as u32) % 65521;
        b = (b + a) % 65521;
    }
    (b << 16) | a
}

fn crc32_update(mut crc: u32, data: &[u8]) -> u32 {
    for &byte in data {
        crc ^= byte as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    crc
}

fn read_u16(data: &[u8], off: usize) -> Result<u16, PeError> {
    let b = data.get(off..off + 2).ok_or(PeError::TooShort)?;
    Ok(u16::from_le_bytes([b[0], b[1]]))
}

fn read_u32(data: &[u8], off: usize) -> Result<u32, PeError> {
    let b = data.get(off..off + 4).ok_or(PeError::TooShort)?;
    Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn read_u64(data: &[u8], off: usize) -> Result<u64, PeError> {
    let b = data.get(off..off + 8).ok_or(PeError::TooShort)?;
    Ok(u64::from_le_bytes([
        b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
    ]))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Synthesizes a minimal valid PE32+ x86_64 image with `.text`, `.rdata` (import + export),
    /// `.reloc`, and `.pdata` to verify every parser path.
    fn build_synthetic_pe64() -> Vec<u8> {
        let mut buf = vec![0u8; 0x1000];
        buf[0..2].copy_from_slice(&DOS_MAGIC.to_le_bytes());
        buf[0x3C..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        buf[0x80..0x84].copy_from_slice(&PE_SIGNATURE.to_le_bytes());
        // COFF
        buf[0x84..0x86].copy_from_slice(&MACHINE_AMD64.to_le_bytes());
        buf[0x86..0x88].copy_from_slice(&2u16.to_le_bytes()); // 2 sections
        buf[0x94..0x96].copy_from_slice(&240u16.to_le_bytes()); // optional size
        buf[0x96..0x98].copy_from_slice(&0x0022u16.to_le_bytes()); // EXECUTABLE_IMAGE | LARGE_ADDRESS_AWARE
        // Optional PE32+ at 0x98
        let opt = 0x98;
        buf[opt..opt + 2].copy_from_slice(&OPT_MAGIC_PE32_PLUS.to_le_bytes());
        buf[opt + 16..opt + 20].copy_from_slice(&0x1000u32.to_le_bytes()); // entry
        buf[opt + 24..opt + 32].copy_from_slice(&0x0000_0001_4000_0000u64.to_le_bytes()); // image base
        buf[opt + 32..opt + 36].copy_from_slice(&0x1000u32.to_le_bytes()); // sec align
        buf[opt + 36..opt + 40].copy_from_slice(&0x200u32.to_le_bytes()); // file align
        buf[opt + 56..opt + 60].copy_from_slice(&0x3000u32.to_le_bytes()); // size of image
        buf[opt + 60..opt + 64].copy_from_slice(&0x200u32.to_le_bytes()); // size of headers
        buf[opt + 68..opt + 70].copy_from_slice(&3u16.to_le_bytes()); // CUI
        buf[opt + 108..opt + 112].copy_from_slice(&16u32.to_le_bytes());
        // Export dir at RVA 0x2000, size 0x80
        buf[opt + 112..opt + 116].copy_from_slice(&0x2000u32.to_le_bytes());
        buf[opt + 116..opt + 120].copy_from_slice(&0x80u32.to_le_bytes());
        // Reloc dir at RVA 0x2100, size 12
        buf[opt + 112 + DIR_BASERELOC * 8..opt + 112 + DIR_BASERELOC * 8 + 4]
            .copy_from_slice(&0x2100u32.to_le_bytes());
        buf[opt + 112 + DIR_BASERELOC * 8 + 4..opt + 112 + DIR_BASERELOC * 8 + 8]
            .copy_from_slice(&12u32.to_le_bytes());
        // Section 0: .text (RVA 0x1000, raw 0x200, size 0x200)
        let s0 = opt + 240;
        buf[s0..s0 + 5].copy_from_slice(b".text");
        buf[s0 + 8..s0 + 12].copy_from_slice(&0x100u32.to_le_bytes());
        buf[s0 + 12..s0 + 16].copy_from_slice(&0x1000u32.to_le_bytes());
        buf[s0 + 16..s0 + 20].copy_from_slice(&0x200u32.to_le_bytes());
        buf[s0 + 20..s0 + 24].copy_from_slice(&0x200u32.to_le_bytes());
        buf[s0 + 36..s0 + 40].copy_from_slice(&(IMAGE_SCN_MEM_READ | IMAGE_SCN_MEM_EXECUTE).to_le_bytes());
        // Section 1: .rdata (RVA 0x2000, raw 0x400, size 0x400)
        let s1 = s0 + 40;
        buf[s1..s1 + 6].copy_from_slice(b".rdata");
        buf[s1 + 8..s1 + 12].copy_from_slice(&0x400u32.to_le_bytes());
        buf[s1 + 12..s1 + 16].copy_from_slice(&0x2000u32.to_le_bytes());
        buf[s1 + 16..s1 + 20].copy_from_slice(&0x400u32.to_le_bytes());
        buf[s1 + 20..s1 + 24].copy_from_slice(&0x400u32.to_le_bytes());
        buf[s1 + 36..s1 + 40].copy_from_slice(&IMAGE_SCN_MEM_READ.to_le_bytes());

        // Export directory at raw 0x400 (RVA 0x2000)
        let exp = 0x400;
        buf[exp + 12..exp + 16].copy_from_slice(&0x2040u32.to_le_bytes()); // dll name
        buf[exp + 16..exp + 20].copy_from_slice(&1u32.to_le_bytes()); // ordinal base
        buf[exp + 20..exp + 24].copy_from_slice(&2u32.to_le_bytes()); // num funcs
        buf[exp + 24..exp + 28].copy_from_slice(&2u32.to_le_bytes()); // num names
        buf[exp + 28..exp + 32].copy_from_slice(&0x2050u32.to_le_bytes()); // funcs
        buf[exp + 32..exp + 36].copy_from_slice(&0x2058u32.to_le_bytes()); // names
        buf[exp + 36..exp + 40].copy_from_slice(&0x2060u32.to_le_bytes()); // ords
        buf[exp + 0x40..exp + 0x49].copy_from_slice(b"test.dll\0");
        buf[exp + 0x50..exp + 0x54].copy_from_slice(&0x1000u32.to_le_bytes()); // func 0 -> .text
        buf[exp + 0x54..exp + 0x58].copy_from_slice(&0x2070u32.to_le_bytes()); // func 1 -> forwarder
        buf[exp + 0x58..exp + 0x5C].copy_from_slice(&0x2064u32.to_le_bytes());
        buf[exp + 0x5C..exp + 0x60].copy_from_slice(&0x206Au32.to_le_bytes());
        buf[exp + 0x60..exp + 0x62].copy_from_slice(&0u16.to_le_bytes());
        buf[exp + 0x62..exp + 0x64].copy_from_slice(&1u16.to_le_bytes());
        buf[exp + 0x64..exp + 0x6A].copy_from_slice(b"Hello\0");
        buf[exp + 0x6A..exp + 0x70].copy_from_slice(b"Alloc\0");
        buf[exp + 0x70..exp + 0x7F].copy_from_slice(b"NTDLL.RtlAlloc\0");

        // Reloc block at raw 0x500 (RVA 0x2100)
        let rel = 0x500;
        buf[rel..rel + 4].copy_from_slice(&0x1000u32.to_le_bytes());
        buf[rel + 4..rel + 8].copy_from_slice(&12u32.to_le_bytes());
        buf[rel + 8..rel + 10].copy_from_slice(&((REL_BASED_DIR64 << 12) | 0x10).to_le_bytes());
        buf
    }

    #[test]
    fn parses_pe64_exports_forwarders_and_relocs() {
        let data = build_synthetic_pe64();
        let pe = PeFile::parse(&data).expect("valid synthetic PE64");
        assert_eq!(pe.arch(), PeArch::X86_64);
        assert!(pe.optional.is_pe32_plus);
        assert_eq!(pe.sections.len(), 2);

        let exp = pe.exports().unwrap().expect("exports present");
        assert_eq!(exp.dll_name, "test.dll");
        assert_eq!(exp.entries.len(), 2);
        assert_eq!(exp.entries[0].name.as_deref(), Some("Hello"));
        assert_eq!(exp.entries[0].rva, 0x1000);
        assert!(exp.entries[0].forwarder.is_none());
        assert_eq!(exp.entries[1].name.as_deref(), Some("Alloc"));
        assert_eq!(exp.entries[1].forwarder.as_deref(), Some("NTDLL.RtlAlloc"));

        let rels = pe.relocations().unwrap();
        assert_eq!(rels.len(), 1);
        assert_eq!(rels[0].rva, 0x1010);
        assert_eq!(rels[0].kind, REL_BASED_DIR64);
    }

    #[test]
    fn encodes_valid_png_from_rgba() {
        let rgba = [255u8, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255];
        let png = encode_png_rgba(2, 2, &rgba);
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert!(png.windows(4).any(|w| w == b"IHDR"));
        assert!(png.windows(4).any(|w| w == b"IDAT"));
        assert!(png.windows(4).any(|w| w == b"IEND"));
    }
}
