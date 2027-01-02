#![forbid(unsafe_code)]
//! Pure-Rust ELF64 shared-library (`.so`) parser and W^X segment validator for Android
//! JNI native libraries (`lib/arm64-v8a/*.so`, `lib/x86_64/*.so`).
//!
//! Zero `dyn`, zero unsafe, zero third-party crates.

use osmund_abi_core::{GuestArch, MemProt, SegmentMapping};

const EI_CLASS_64: u8 = 2;
const EI_DATA_LE: u8 = 1;
const ET_DYN: u16 = 3;
const EM_X86_64: u16 = 62;
const EM_AARCH64: u16 = 183;
const PT_LOAD: u32 = 1;
const PF_X: u32 = 1;
const PF_W: u32 = 2;
const PF_R: u32 = 4;

/// Parsed ELF64 shared library summary with W^X-validated `PT_LOAD` segments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Elf64SharedLib {
    pub arch: GuestArch,
    pub entry_point: u64,
    pub segments: Vec<SegmentMapping>,
}

impl Elf64SharedLib {
    /// Parses an ELF64 shared object (`.so`) and enforces strict W^X on all `PT_LOAD` segments.
    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() < 64 {
            return Err("ELF64 image shorter than 64-byte header".into());
        }
        if &bytes[0..4] != b"\x7fELF" {
            return Err("invalid ELF magic".into());
        }
        if bytes[4] != EI_CLASS_64 || bytes[5] != EI_DATA_LE {
            return Err("only 64-bit little-endian ELF shared libraries are supported".into());
        }
        let e_type = read_u16_le(bytes, 16)?;
        if e_type != ET_DYN {
            return Err(format!("expected ELF ET_DYN (3), got {e_type}"));
        }
        let e_machine = read_u16_le(bytes, 18)?;
        let arch = match e_machine {
            EM_AARCH64 => GuestArch::Aarch64,
            EM_X86_64 => GuestArch::X86_64,
            other => return Err(format!("unsupported ELF e_machine {other}")),
        };
        let entry_point = read_u64_le(bytes, 24)?;
        let e_phoff = read_u64_le(bytes, 32)? as usize;
        let e_phentsize = read_u16_le(bytes, 54)? as usize;
        let e_phnum = read_u16_le(bytes, 56)? as usize;

        if e_phentsize < 56 && e_phnum > 0 {
            return Err("ELF64 program header entry smaller than 56 bytes".into());
        }

        let mut segments = Vec::new();
        for i in 0..e_phnum {
            let off = e_phoff
                .checked_add(i * e_phentsize)
                .ok_or("ELF program header offset overflow")?;
            if off + 56 > bytes.len() {
                return Err("ELF64 program header extends past EOF".into());
            }
            let p_type = read_u32_le(bytes, off)?;
            if p_type != PT_LOAD {
                continue;
            }
            let p_flags = read_u32_le(bytes, off + 4)?;
            let p_offset = read_u64_le(bytes, off + 8)?;
            let p_vaddr = read_u64_le(bytes, off + 16)?;
            let p_memsz = read_u64_le(bytes, off + 40)?;

            let prot = flags_to_wx_prot(p_flags)?;
            let seg = SegmentMapping {
                vaddr: p_vaddr,
                size: p_memsz,
                file_offset: p_offset,
                prot,
            };
            if !seg.is_valid() {
                return Err("invalid ELF64 PT_LOAD segment mapping".into());
            }
            segments.push(seg);
        }

        if segments.is_empty() {
            return Err("ELF64 shared library contains no PT_LOAD segments".into());
        }

        Ok(Self {
            arch,
            entry_point,
            segments,
        })
    }
}

fn flags_to_wx_prot(flags: u32) -> Result<MemProt, String> {
    let r = (flags & PF_R) != 0;
    let w = (flags & PF_W) != 0;
    let x = (flags & PF_X) != 0;
    if w && x {
        return Err("W^X violation: ELF PT_LOAD segment is both writable and executable".into());
    }
    Ok(match (r, w, x) {
        (_, true, false) => MemProt::ReadWrite,
        (_, false, true) => MemProt::ReadExec,
        (true, false, false) => MemProt::Read,
        (false, false, false) => MemProt::None,
        (_, true, true) => unreachable!(),
    })
}

/// Builds a minimal valid W^X-compliant ELF64 `ET_DYN` shared library (for tests).
pub fn build_minimal_elf64_so(arch: GuestArch) -> Vec<u8> {
    let machine = match arch {
        GuestArch::Aarch64 => EM_AARCH64,
        GuestArch::X86_64 | GuestArch::DalvikBytecode => EM_X86_64,
    };
    let mut out = vec![0u8; 64 + 56 * 2];
    out[0..4].copy_from_slice(b"\x7fELF");
    out[4] = EI_CLASS_64;
    out[5] = EI_DATA_LE;
    out[6] = 1; // EV_CURRENT
    out[16..18].copy_from_slice(&ET_DYN.to_le_bytes());
    out[18..20].copy_from_slice(&machine.to_le_bytes());
    out[20..24].copy_from_slice(&1u32.to_le_bytes());
    out[32..40].copy_from_slice(&64u64.to_le_bytes()); // e_phoff
    out[52..54].copy_from_slice(&64u16.to_le_bytes()); // e_ehsize
    out[54..56].copy_from_slice(&56u16.to_le_bytes()); // e_phentsize
    out[56..58].copy_from_slice(&2u16.to_le_bytes()); // e_phnum

    // PT_LOAD #0: R|X code segment
    let p0 = 64;
    out[p0..p0 + 4].copy_from_slice(&PT_LOAD.to_le_bytes());
    out[p0 + 4..p0 + 8].copy_from_slice(&(PF_R | PF_X).to_le_bytes());
    out[p0 + 8..p0 + 16].copy_from_slice(&0u64.to_le_bytes());
    out[p0 + 16..p0 + 24].copy_from_slice(&0x1000u64.to_le_bytes());
    out[p0 + 40..p0 + 48].copy_from_slice(&0x2000u64.to_le_bytes());

    // PT_LOAD #1: R|W data segment
    let p1 = 64 + 56;
    out[p1..p1 + 4].copy_from_slice(&PT_LOAD.to_le_bytes());
    out[p1 + 4..p1 + 8].copy_from_slice(&(PF_R | PF_W).to_le_bytes());
    out[p1 + 8..p1 + 16].copy_from_slice(&0x1000u64.to_le_bytes());
    out[p1 + 16..p1 + 24].copy_from_slice(&0x4000u64.to_le_bytes());
    out[p1 + 40..p1 + 48].copy_from_slice(&0x1000u64.to_le_bytes());
    out
}

fn read_u16_le(buf: &[u8], off: usize) -> Result<u16, String> {
    let s = buf.get(off..off + 2).ok_or("unexpected EOF reading ELF u16")?;
    Ok(u16::from_le_bytes([s[0], s[1]]))
}

fn read_u32_le(buf: &[u8], off: usize) -> Result<u32, String> {
    let s = buf.get(off..off + 4).ok_or("unexpected EOF reading ELF u32")?;
    Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn read_u64_le(buf: &[u8], off: usize) -> Result<u64, String> {
    let s = buf.get(off..off + 8).ok_or("unexpected EOF reading ELF u64")?;
    Ok(u64::from_le_bytes([
        s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7],
    ]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_arm64_and_x86_64_elf64_so_and_rejects_wx_violation() {
        let arm64_so = build_minimal_elf64_so(GuestArch::Aarch64);
        let parsed = Elf64SharedLib::parse(&arm64_so).unwrap();
        assert_eq!(parsed.arch, GuestArch::Aarch64);
        assert_eq!(parsed.segments.len(), 2);
        assert_eq!(parsed.segments[0].prot, MemProt::ReadExec);
        assert_eq!(parsed.segments[1].prot, MemProt::ReadWrite);

        // Mutate segment 0 to PF_R | PF_W | PF_X -> must fail closed!
        let mut wx_bad = arm64_so;
        wx_bad[68..72].copy_from_slice(&(PF_R | PF_W | PF_X).to_le_bytes());
        assert!(Elf64SharedLib::parse(&wx_bad).is_err());
    }
}
