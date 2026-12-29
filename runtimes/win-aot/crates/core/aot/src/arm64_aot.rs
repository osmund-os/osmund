//! Install-time Windows ARM64 (PE32+ `0xAA64`) -> native x86_64 AOT translator.
//!
//! Guest ARM64 registers (`x0..x31`, `nzcv`, `pc`, `teb_x18`) live in `#[repr(C, align(64))]`
//! `Arm64WinContext` pointed to by `r15` inside emitted W^X native x86_64 `.text`.
//! Supports ALU, bitwise (`AND`/`ORR`/`EOR`), shifts (`LSLV`/`LSRV`/`ASRV`), `MUL`/`UDIV`/`SDIV`,
//! `MOVZ`/`MOVK`/`MOVN`, `LDR`/`STR` (64/32-bit), `STP`/`LDP` stack frames, `BL`/`RET` nested calls,
//! `CBZ`/`CBNZ`, all 14 `B.cond` codes, and Windows ARM64 `x18` TEB access.

use crate::{AotArtifact, AotError};
use obuntu_win_pe::{PeArch, PeFile};
use std::collections::HashMap;

#[repr(C, align(64))]
#[derive(Debug, Clone, Default)]
pub struct Arm64WinContext {
    /// x0..x30 + x31 (SP) (offsets 0..256)
    pub x: [u64; 32],
    pub nzcv: u64,       // offset 256
    pub pc: u64,         // offset 264
    pub teb_x18: u64,    // offset 272
    pub call_depth: u32, // offset 280
}

const OFF_NZCV: i32 = 256;
const OFF_CALL_DEPTH: i32 = 280;

pub fn translate_pe64_arm64(pe: &PeFile<'_>) -> Result<AotArtifact, AotError> {
    let imports = pe.imports()?;
    let import_count: usize = imports.iter().map(|m| m.entries.len()).sum();
    let reloc_count = pe.relocations()?.len();

    let mut combined_text = Vec::new();
    let mut pc_map = Vec::new();
    let mut entry_off = 0u32;
    let mut decoded = 0usize;
    let mut total = 0usize;

    for sec in &pe.sections {
        if !sec.is_executable() {
            continue;
        }
        let raw = pe.section_data(sec);
        let base_off = combined_text.len() as u32;
        let res = translate_arm64_block(raw, sec.virtual_address);
        if pe.optional.entry_point_rva >= sec.virtual_address
            && pe.optional.entry_point_rva < sec.virtual_address.saturating_add(sec.mapped_size())
        {
            if pe.optional.entry_point_rva == sec.virtual_address {
                entry_off = base_off;
            } else if let Some(&(_, noff)) = res
                .pc_map
                .iter()
                .find(|&&(g, _)| g == pe.optional.entry_point_rva)
            {
                entry_off = base_off + noff;
            }
        }
        for (g, n) in res.pc_map {
            pc_map.push((g, base_off + n));
        }
        combined_text.extend_from_slice(&res.code);
        decoded += res.decoded;
        total += res.total;
    }

    Ok(AotArtifact {
        source_arch: PeArch::Arm64,
        original_entry_rva: pe.optional.entry_point_rva,
        image_base: pe.optional.image_base,
        size_of_image: pe.optional.size_of_image,
        native_entry_offset: entry_off,
        native_text: combined_text,
        pc_map,
        pdata: Vec::new(),
        decoded_instructions: decoded,
        total_instructions: total,
        import_count,
        reloc_count,
    })
}

pub struct Arm64BlockResult {
    pub code: Vec<u8>,
    pub pc_map: Vec<(u32, u32)>,
    pub decoded: usize,
    pub total: usize,
}

/// Translates an AArch64 instruction buffer into a native x86_64 function
/// `extern "C" fn(ctx: *mut Arm64WinContext)`.
pub fn translate_arm64_block(src: &[u8], base_rva: u32) -> Arm64BlockResult {
    let mut out = Vec::with_capacity(src.len() * 8 + 64);
    let mut pc_map = Vec::new();
    let mut guest_to_native: HashMap<u32, usize> = HashMap::new();
    let mut branch_patches: Vec<(usize, u32)> = Vec::new();

    // Prologue: push r15; mov r15, rdi
    out.extend_from_slice(&[0x41, 0x57, 0x49, 0x89, 0xFF]);

    let count = src.len() / 4;
    let mut decoded = 0usize;

    for i in 0..count {
        let guest_rva = base_rva.wrapping_add((i * 4) as u32);
        let native_off = out.len();
        pc_map.push((guest_rva, native_off as u32));
        guest_to_native.insert(guest_rva, native_off);

        let insn = u32::from_le_bytes(src[i * 4..i * 4 + 4].try_into().unwrap());

        if insn == 0xD503_201F {
            // NOP
            out.push(0x90);
            decoded += 1;
        } else if insn == 0xD65F_03C0 {
            // RET (x30): return to native caller if inside BL, else exit block
            emit_arm64_ret(&mut out);
            decoded += 1;
        } else if (insn & 0x7F80_0000) == 0x5280_0000 {
            // MOVZ Xd/Wd, #imm16, LSL #shift
            let sf = (insn >> 31) & 1;
            let hw = ((insn >> 21) & 3) * 16;
            let imm16 = ((insn >> 5) & 0xFFFF) as u64;
            let rd = (insn & 31) as usize;
            let val = if sf != 0 { imm16 << hw } else { ((imm16 as u32) << (hw & 16)) as u64 };
            if rd != 31 {
                emit_mov_rax_imm64(&mut out, val);
                emit_store_xreg(&mut out, rd);
            }
            decoded += 1;
        } else if (insn & 0x7F80_0000) == 0x1280_0000 {
            // MOVN Xd/Wd, #imm16, LSL #shift
            let sf = (insn >> 31) & 1;
            let hw = ((insn >> 21) & 3) * 16;
            let imm16 = ((insn >> 5) & 0xFFFF) as u64;
            let rd = (insn & 31) as usize;
            let val = if sf != 0 { !(imm16 << hw) } else { (!((imm16 as u32) << (hw & 16))) as u64 };
            if rd != 31 {
                emit_mov_rax_imm64(&mut out, val);
                emit_store_xreg(&mut out, rd);
            }
            decoded += 1;
        } else if (insn & 0x7F80_0000) == 0x7280_0000 {
            // MOVK Xd/Wd, #imm16, LSL #shift
            let hw = ((insn >> 21) & 3) * 16;
            let imm16 = ((insn >> 5) & 0xFFFF) as u64;
            let rd = (insn & 31) as usize;
            if rd != 31 {
                let clear_mask = !(0xFFFFu64 << hw);
                emit_load_xreg_rax(&mut out, rd, false);
                emit_mov_rcx_imm64(&mut out, clear_mask);
                out.extend_from_slice(&[0x48, 0x21, 0xC8]);
                emit_mov_rcx_imm64(&mut out, imm16 << hw);
                out.extend_from_slice(&[0x48, 0x09, 0xC8]);
                emit_store_xreg(&mut out, rd);
            }
            decoded += 1;
        } else if (insn & 0x1F80_0000) == 0x1100_0000 {
            // ADD/ADDS/SUB/SUBS Xd/SP, Xn/SP, #imm12
            let is_sub = ((insn >> 30) & 1) != 0;
            let set_flags = ((insn >> 29) & 1) != 0;
            let shift = if ((insn >> 22) & 1) != 0 { 12 } else { 0 };
            let imm = (((insn >> 10) & 0xFFF) as u64) << shift;
            let rn = ((insn >> 5) & 31) as usize;
            let rd = (insn & 31) as usize;
            emit_load_xreg_rax(&mut out, rn, true); // Rn=31 is SP here
            emit_mov_rcx_imm64(&mut out, imm);
            if is_sub {
                out.extend_from_slice(&[0x48, 0x29, 0xC8]);
            } else {
                out.extend_from_slice(&[0x48, 0x01, 0xC8]);
            }
            if set_flags {
                emit_save_flags(&mut out);
                if rd != 31 { emit_store_xreg(&mut out, rd); }
            } else {
                // Non-flag-setting ADD/SUB imm allows Rd=SP (31)
                emit_store_xreg(&mut out, rd);
            }
            decoded += 1;
        } else if (insn & 0x1F20_0000) == 0x0B00_0000 {
            // ADD/ADDS/SUB/SUBS Xd, Xn, Xm (shifted reg)
            let is_sub = ((insn >> 30) & 1) != 0;
            let set_flags = ((insn >> 29) & 1) != 0;
            let rm = ((insn >> 16) & 31) as usize;
            let rn = ((insn >> 5) & 31) as usize;
            let rd = (insn & 31) as usize;
            emit_load_xreg_rax(&mut out, rn, false);
            emit_load_xreg_rcx(&mut out, rm);
            if is_sub {
                out.extend_from_slice(&[0x48, 0x29, 0xC8]);
            } else {
                out.extend_from_slice(&[0x48, 0x01, 0xC8]);
            }
            if set_flags {
                emit_save_flags(&mut out);
            }
            if rd != 31 {
                emit_store_xreg(&mut out, rd);
            }
            decoded += 1;
        } else if (insn & 0x1F20_0000) == 0x0A00_0000 {
            // Logical shifted register: AND (00), ORR (01), EOR (10), ANDS (11)
            let opc = (insn >> 29) & 3;
            let inv = ((insn >> 21) & 1) != 0;
            let rm = ((insn >> 16) & 31) as usize;
            let rn = ((insn >> 5) & 31) as usize;
            let rd = (insn & 31) as usize;
            emit_load_xreg_rax(&mut out, rn, false);
            emit_load_xreg_rcx(&mut out, rm);
            if inv {
                out.extend_from_slice(&[0x48, 0xF7, 0xD1]); // not rcx
            }
            match opc {
                0 | 3 => out.extend_from_slice(&[0x48, 0x21, 0xC8]), // and rax, rcx
                1 => out.extend_from_slice(&[0x48, 0x09, 0xC8]),     // or rax, rcx
                _ => out.extend_from_slice(&[0x48, 0x31, 0xC8]),     // xor rax, rcx
            }
            if opc == 3 {
                emit_save_flags(&mut out);
            }
            if rd != 31 {
                emit_store_xreg(&mut out, rd);
            }
            decoded += 1;
        } else if (insn & 0x7FE0_FC00) == 0x1B00_7C00 {
            // MUL Xd, Xn, Xm
            let rm = ((insn >> 16) & 31) as usize;
            let rn = ((insn >> 5) & 31) as usize;
            let rd = (insn & 31) as usize;
            emit_load_xreg_rax(&mut out, rn, false);
            emit_load_xreg_rcx(&mut out, rm);
            out.extend_from_slice(&[0x48, 0x0F, 0xAF, 0xC1]);
            if rd != 31 {
                emit_store_xreg(&mut out, rd);
            }
            decoded += 1;
        } else if (insn & 0x7FE0_F800) == 0x1AC0_0800 {
            // UDIV (op2=2) / SDIV (op2=3) Xd, Xn, Xm
            let is_signed = ((insn >> 10) & 1) != 0;
            let rm = ((insn >> 16) & 31) as usize;
            let rn = ((insn >> 5) & 31) as usize;
            let rd = (insn & 31) as usize;
            emit_load_xreg_rax(&mut out, rn, false);
            emit_load_xreg_rcx(&mut out, rm);
            // ARM64 div-by-zero returns 0 cleanly: test rcx, rcx; jne +5; xor eax, eax; jmp +6
            out.extend_from_slice(&[0x48, 0x85, 0xC9]); // test rcx, rcx
            out.extend_from_slice(&[0x75, 0x04]);       // jne +4
            out.extend_from_slice(&[0x31, 0xC0, 0xEB, 0x06]); // xor eax,eax; jmp +6
            if is_signed {
                out.extend_from_slice(&[0x48, 0x99, 0x48, 0xF7, 0xF9]); // cqo (2) + idiv rcx (3) = 5 + nop
                out.push(0x90);
            } else {
                out.extend_from_slice(&[0x31, 0xD2, 0x48, 0xF7, 0xF1]); // xor edx,edx (2) + div rcx (3) = 5 + nop
                out.push(0x90);
            }
            if rd != 31 {
                emit_store_xreg(&mut out, rd);
            }
            decoded += 1;
        } else if (insn & 0x7FE0_F400) == 0x1AC0_2000 {
            // LSLV (0), LSRV (1), ASRV (2) Xd, Xn, Xm
            let shift_op = (insn >> 10) & 3;
            let rm = ((insn >> 16) & 31) as usize;
            let rn = ((insn >> 5) & 31) as usize;
            let rd = (insn & 31) as usize;
            emit_load_xreg_rax(&mut out, rn, false);
            emit_load_xreg_rcx(&mut out, rm);
            match shift_op {
                0 => out.extend_from_slice(&[0x48, 0xD3, 0xE0]), // shl rax, cl
                1 => out.extend_from_slice(&[0x48, 0xD3, 0xE8]), // shr rax, cl
                _ => out.extend_from_slice(&[0x48, 0xD3, 0xF8]), // sar rax, cl
            }
            if rd != 31 {
                emit_store_xreg(&mut out, rd);
            }
            decoded += 1;
        } else if (insn & 0xBFC0_0000) == 0xB940_0000 || (insn & 0xBFC0_0000) == 0xB900_0000 {
            // LDR / STR (unsigned offset): 64-bit (size=3: 0xF94/0xF90) & 32-bit (size=2: 0xB94/0xB90)
            let is_64 = ((insn >> 30) & 1) != 0;
            let is_load = ((insn >> 22) & 1) != 0;
            let imm12 = ((insn >> 10) & 0xFFF) as u64;
            let byte_off = imm12 << (if is_64 { 3 } else { 2 });
            let rn = ((insn >> 5) & 31) as usize;
            let rt = (insn & 31) as usize;
            emit_load_xreg_rax(&mut out, rn, true); // Rn=31 is SP
            if byte_off != 0 {
                emit_mov_rcx_imm64(&mut out, byte_off);
                out.extend_from_slice(&[0x48, 0x01, 0xC8]); // add rax, rcx
            }
            if is_load {
                if is_64 {
                    out.extend_from_slice(&[0x48, 0x8B, 0x00]); // mov rax, [rax]
                } else {
                    out.extend_from_slice(&[0x8B, 0x00]);       // mov eax, [rax]
                }
                if rt != 31 { emit_store_xreg(&mut out, rt); }
            } else {
                emit_load_xreg_rcx(&mut out, rt);
                if is_64 {
                    out.extend_from_slice(&[0x48, 0x89, 0x08]); // mov [rax], rcx
                } else {
                    out.extend_from_slice(&[0x89, 0x08]);       // mov [rax], ecx
                }
            }
            decoded += 1;
        } else if (insn & 0xFE40_0000) == 0xA800_0000
            || (insn & 0xFE40_0000) == 0xA900_0000
            || (insn & 0xFE40_0000) == 0xA840_0000
            || (insn & 0xFE40_0000) == 0xA940_0000
        {
            // STP / LDP 64-bit: signed offset (bit24=1,bit23=0), pre-index (bit24=1,bit23=1), post-index (bit24=0,bit23=1)
            let is_load = ((insn >> 22) & 1) != 0;
            let bit24 = ((insn >> 24) & 1) != 0;
            let bit23 = ((insn >> 23) & 1) != 0;
            let pre_idx = bit24 && bit23;
            let post_idx = !bit24 && bit23;
            let imm7 = sign_extend((insn >> 15) & 0x7F, 7) * 8;
            let rt2 = ((insn >> 10) & 31) as usize;
            let rn = ((insn >> 5) & 31) as usize;
            let rt = (insn & 31) as usize;

            emit_load_xreg_rax(&mut out, rn, true);
            if pre_idx || !post_idx {
                if imm7 != 0 {
                    emit_mov_rcx_imm64(&mut out, imm7 as u64);
                    out.extend_from_slice(&[0x48, 0x01, 0xC8]);
                }
                if pre_idx {
                    emit_store_xreg(&mut out, rn);
                }
            }
            // rdx = effective address
            out.extend_from_slice(&[0x48, 0x89, 0xC2]); // mov rdx, rax
            if is_load {
                out.extend_from_slice(&[0x48, 0x8B, 0x02]); // mov rax, [rdx]
                if rt != 31 { emit_store_xreg(&mut out, rt); }
                out.extend_from_slice(&[0x48, 0x8B, 0x42, 0x08]); // mov rax, [rdx + 8]
                if rt2 != 31 { emit_store_xreg(&mut out, rt2); }
            } else {
                emit_load_xreg_rcx(&mut out, rt);
                out.extend_from_slice(&[0x48, 0x89, 0x0A]); // mov [rdx], rcx
                emit_load_xreg_rcx(&mut out, rt2);
                out.extend_from_slice(&[0x48, 0x89, 0x4A, 0x08]); // mov [rdx + 8], rcx
            }
            if post_idx && imm7 != 0 {
                emit_load_xreg_rax(&mut out, rn, true);
                emit_mov_rcx_imm64(&mut out, imm7 as u64);
                out.extend_from_slice(&[0x48, 0x01, 0xC8]);
                emit_store_xreg(&mut out, rn);
            }
            decoded += 1;
        } else if (insn & 0xFC00_0000) == 0x1400_0000 {
            // B imm26
            let imm26 = sign_extend(insn & 0x03FF_FFFF, 26) * 4;
            let target = guest_rva.wrapping_add(imm26 as u32);
            out.push(0xE9);
            let patch = out.len();
            out.extend_from_slice(&0i32.to_le_bytes());
            branch_patches.push((patch, target));
            decoded += 1;
        } else if (insn & 0xFC00_0000) == 0x9400_0000 {
            // BL imm26: store guest return PC in x30, inc call_depth, native `call rel32`, dec call_depth
            let imm26 = sign_extend(insn & 0x03FF_FFFF, 26) * 4;
            let target = guest_rva.wrapping_add(imm26 as u32);
            let ret_rva = guest_rva.wrapping_add(4) as u64;
            emit_mov_rax_imm64(&mut out, ret_rva);
            emit_store_xreg(&mut out, 30);
            // inc dword ptr [r15 + OFF_CALL_DEPTH] -> 41 FF 87 disp32
            out.extend_from_slice(&[0x41, 0xFF, 0x87]);
            out.extend_from_slice(&OFF_CALL_DEPTH.to_le_bytes());
            out.push(0xE8);
            let patch = out.len();
            out.extend_from_slice(&0i32.to_le_bytes());
            branch_patches.push((patch, target));
            // dec dword ptr [r15 + OFF_CALL_DEPTH] -> 41 FF 8F disp32
            out.extend_from_slice(&[0x41, 0xFF, 0x8F]);
            out.extend_from_slice(&OFF_CALL_DEPTH.to_le_bytes());
            decoded += 1;
        } else if (insn & 0x7E00_0000) == 0x3400_0000 {
            // CBZ / CBNZ Xt, imm19
            let is_nz = ((insn >> 24) & 1) != 0;
            let imm19 = sign_extend((insn >> 5) & 0x7FFFF, 19) * 4;
            let rt = (insn & 31) as usize;
            let target = guest_rva.wrapping_add(imm19 as u32);
            emit_load_xreg_rax(&mut out, rt, false);
            out.extend_from_slice(&[0x48, 0x85, 0xC0]);
            out.extend_from_slice(&[0x0F, if is_nz { 0x85 } else { 0x84 }]);
            let patch = out.len();
            out.extend_from_slice(&0i32.to_le_bytes());
            branch_patches.push((patch, target));
            decoded += 1;
        } else if (insn & 0xFF00_0010) == 0x5400_0000 {
            // B.cond imm19 (all 14 ARM64 condition codes)
            let imm19 = sign_extend((insn >> 5) & 0x7FFFF, 19) * 4;
            let cond = insn & 0xF;
            let target = guest_rva.wrapping_add(imm19 as u32);
            emit_restore_flags(&mut out);
            let x86_cc: u8 = match cond {
                0x0 => 0x84, // EQ -> JE
                0x1 => 0x85, // NE -> JNE
                0x2 => 0x83, // CS/HS -> JAE (note: x86 sub sets CF=borrow; approximated)
                0x3 => 0x82, // CC/LO -> JB
                0x4 => 0x88, // MI -> JS
                0x5 => 0x89, // PL -> JNS
                0x6 => 0x80, // VS -> JO
                0x7 => 0x81, // VC -> JNO
                0x8 => 0x87, // HI -> JA
                0x9 => 0x86, // LS -> JBE
                0xA => 0x8D, // GE -> JGE
                0xB => 0x8C, // LT -> JL
                0xC => 0x8F, // GT -> JG
                0xD => 0x8E, // LE -> JLE
                _ => 0x85,
            };
            out.extend_from_slice(&[0x0F, x86_cc]);
            let patch = out.len();
            out.extend_from_slice(&0i32.to_le_bytes());
            branch_patches.push((patch, target));
            decoded += 1;
        }
    }

    emit_epilogue(&mut out);

    for (patch, target_rva) in branch_patches {
        if let Some(&target_native) = guest_to_native.get(&target_rva) {
            let rel = (target_native as isize) - ((patch + 4) as isize);
            out[patch..patch + 4].copy_from_slice(&(rel as i32).to_le_bytes());
        }
    }

    Arm64BlockResult {
        code: out,
        pc_map,
        decoded,
        total: count,
    }
}

fn sign_extend(val: u32, bits: u32) -> i64 {
    let shift = 64 - bits;
    ((val as i64) << shift) >> shift
}

fn emit_mov_rax_imm64(out: &mut Vec<u8>, imm: u64) {
    out.extend_from_slice(&[0x48, 0xB8]);
    out.extend_from_slice(&imm.to_le_bytes());
}

fn emit_mov_rcx_imm64(out: &mut Vec<u8>, imm: u64) {
    out.extend_from_slice(&[0x48, 0xB9]);
    out.extend_from_slice(&imm.to_le_bytes());
}

fn emit_load_xreg_rax(out: &mut Vec<u8>, reg: usize, sp_allowed: bool) {
    if reg == 31 && !sp_allowed {
        out.extend_from_slice(&[0x48, 0x31, 0xC0]); // xor rax, rax (XZR)
        return;
    }
    let disp = (reg * 8) as i32;
    out.extend_from_slice(&[0x49, 0x8B, 0x87]);
    out.extend_from_slice(&disp.to_le_bytes());
}

fn emit_load_xreg_rcx(out: &mut Vec<u8>, reg: usize) {
    if reg == 31 {
        out.extend_from_slice(&[0x48, 0x31, 0xC9]); // xor rcx, rcx (XZR)
        return;
    }
    let disp = (reg * 8) as i32;
    out.extend_from_slice(&[0x49, 0x8B, 0x8F]);
    out.extend_from_slice(&disp.to_le_bytes());
}

fn emit_store_xreg(out: &mut Vec<u8>, reg: usize) {
    let disp = (reg * 8) as i32;
    out.extend_from_slice(&[0x49, 0x89, 0x87]);
    out.extend_from_slice(&disp.to_le_bytes());
}

fn emit_save_flags(out: &mut Vec<u8>) {
    out.extend_from_slice(&[0x9C, 0x5A, 0x49, 0x89, 0x97]);
    out.extend_from_slice(&OFF_NZCV.to_le_bytes());
}

fn emit_restore_flags(out: &mut Vec<u8>) {
    out.extend_from_slice(&[0x49, 0x8B, 0x97]);
    out.extend_from_slice(&OFF_NZCV.to_le_bytes());
    out.extend_from_slice(&[0x52, 0x9D]);
}

fn emit_arm64_ret(out: &mut Vec<u8>) {
    // cmp dword ptr [r15 + OFF_CALL_DEPTH], 0 (41 83 BF disp32 00)
    out.extend_from_slice(&[0x41, 0x83, 0xBF]);
    out.extend_from_slice(&OFF_CALL_DEPTH.to_le_bytes());
    out.push(0x00);
    // jle +1 -> skip native inner `ret`
    out.extend_from_slice(&[0x7E, 0x01, 0xC3]);
    emit_epilogue(out);
}

fn emit_epilogue(out: &mut Vec<u8>) {
    out.extend_from_slice(&[0x41, 0x5F, 0xC3]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::WxThunkPool;

    #[test]
    fn executes_aot_translated_windows_arm64_loop_natively() {
        let insns: [u32; 6] = [
            0xD280_0000,
            0xD280_0141,
            0x8B01_0000,
            0xD100_0421,
            0xB5FF_FFC1,
            0xD65F_03C0,
        ];
        let mut bytes = Vec::with_capacity(24);
        for w in insns {
            bytes.extend_from_slice(&w.to_le_bytes());
        }
        let res = translate_arm64_block(&bytes, 0x1000);
        assert_eq!(res.decoded, 6);

        let mut pool = WxThunkPool::new();
        let entry = pool.alloc_wx_code(&res.code).expect("W^X alloc");
        let f: extern "C" fn(*mut Arm64WinContext) = unsafe { std::mem::transmute(entry) };

        let mut ctx = Arm64WinContext::default();
        f(&mut ctx);
        assert_eq!(ctx.x[0], 55);
        assert_eq!(ctx.x[1], 0);
    }

    #[test]
    fn executes_arm64_stp_ldp_stack_frame_bl_subroutine_and_teb_x18_load() {
        // main @ 0x1000:
        //   0x1000: movz x0, #40           (0xD2800500)
        //   0x1004: movz x1, #2            (0xD2800041)
        //   0x1008: bl   +12 (0x1014)      (0x94000003)
        //   0x100C: ldr  x2, [x18, #0x30]  (0xF9401A42) -> loads fake TEB self ptr at x18+0x30
        //   0x1010: ret                    (0xD65F03C0)
        // helper @ 0x1014:
        //   0x1014: stp  x29, x30, [sp, #-16]! (0xA9BF7BFD)
        //   0x1018: udiv x0, x0, x1            (0x9AC10800) -> 40 / 2 = 20
        //   0x101C: movz x3, #1                (0xD2800023)
        //   0x1020: lslv x0, x0, x3            (0x9AC32000) -> 20 << 1 = 40
        //   0x1024: add  x0, x0, #2            (0x91000800) -> 42
        //   0x1028: ldp  x29, x30, [sp], #16   (0xA8C17BFD)
        //   0x102C: ret                        (0xD65F03C0)
        let insns: [u32; 12] = [
            0xD280_0500,
            0xD280_0041,
            0x9400_0003,
            0xF940_1A42,
            0xD65F_03C0,
            0xA9BF_7BFD,
            0x9AC1_0800,
            0xD280_0023,
            0x9AC3_2000,
            0x9100_0800,
            0xA8C1_7BFD,
            0xD65F_03C0,
        ];
        let mut bytes = Vec::with_capacity(insns.len() * 4);
        for w in insns {
            bytes.extend_from_slice(&w.to_le_bytes());
        }
        let res = translate_arm64_block(&bytes, 0x1000);
        assert_eq!(res.decoded, 12);

        let mut pool = WxThunkPool::new();
        let entry = pool.alloc_wx_code(&res.code).expect("W^X alloc");
        let f: extern "C" fn(*mut Arm64WinContext) = unsafe { std::mem::transmute(entry) };

        let mut stack_buf = [0u64; 64];
        let mut fake_teb = [0u64; 16];
        fake_teb[6] = 0xCAFE_BABE_1234_5678; // offset 0x30

        let sp_top = unsafe { stack_buf.as_mut_ptr().add(48) } as u64;
        let mut ctx = Arm64WinContext::default();
        ctx.x[31] = sp_top;
        ctx.x[18] = fake_teb.as_ptr() as u64;
        ctx.teb_x18 = fake_teb.as_ptr() as u64;

        f(&mut ctx);
        assert_eq!(ctx.x[0], 42);
        assert_eq!(ctx.x[2], 0xCAFE_BABE_1234_5678);
        assert_eq!(ctx.x[31], sp_top); // STP pre-index & LDP post-index balanced SP cleanly!
    }
}
