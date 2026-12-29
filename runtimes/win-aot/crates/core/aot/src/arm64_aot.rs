//! Install-time Windows ARM64 (PE32+ `0xAA64`) -> native x86_64 AOT translator.
//!
//! Guest ARM64 registers (`x0..x31`, `nzcv`, `pc`) live in `#[repr(C, align(64))]`
//! `Arm64WinContext` pointed to by `r15` inside emitted W^X native x86_64 `.text`.

use crate::{AotArtifact, AotError};
use obuntu_win_pe::{PeArch, PeFile};
use std::collections::HashMap;

#[repr(C, align(64))]
#[derive(Debug, Clone, Default)]
pub struct Arm64WinContext {
    /// x0..x30 + x31 (SP)
    pub x: [u64; 32],
    pub nzcv: u64,
    pub pc: u64,
    pub teb_x18: u64,
}

const OFF_NZCV: i32 = 256;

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
            // Entry starts at block prologue (`base_off`) when entry is at section start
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
    let mut out = Vec::with_capacity(src.len() * 6 + 64);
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
            // RET (x30)
            emit_epilogue(&mut out);
            decoded += 1;
        } else if (insn & 0x7F80_0000) == 0x5280_0000 {
            // MOVZ Xd/Wd, #imm16, LSL #shift
            let sf = (insn >> 31) & 1;
            let hw = ((insn >> 21) & 3) * 16;
            let imm16 = ((insn >> 5) & 0xFFFF) as u64;
            let rd = (insn & 31) as usize;
            let val = if sf != 0 {
                imm16 << hw
            } else {
                ((imm16 as u32) << (hw & 16)) as u64
            };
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
                emit_load_xreg_rax(&mut out, rd);
                // mov rcx, clear_mask; and rax, rcx; mov rcx, (imm16<<hw); or rax, rcx
                emit_mov_rcx_imm64(&mut out, clear_mask);
                out.extend_from_slice(&[0x48, 0x21, 0xC8]); // and rax, rcx
                emit_mov_rcx_imm64(&mut out, imm16 << hw);
                out.extend_from_slice(&[0x48, 0x09, 0xC8]); // or rax, rcx
                emit_store_xreg(&mut out, rd);
            }
            decoded += 1;
        } else if (insn & 0x1F80_0000) == 0x1100_0000 {
            // ADD/ADDS/SUB/SUBS Xd/Wd, Xn/Wn, #imm12 (sh)
            let is_sub = ((insn >> 30) & 1) != 0;
            let set_flags = ((insn >> 29) & 1) != 0;
            let shift = if ((insn >> 22) & 1) != 0 { 12 } else { 0 };
            let imm = (((insn >> 10) & 0xFFF) as u64) << shift;
            let rn = ((insn >> 5) & 31) as usize;
            let rd = (insn & 31) as usize;
            emit_load_xreg_rax(&mut out, rn);
            emit_mov_rcx_imm64(&mut out, imm);
            if is_sub {
                out.extend_from_slice(&[0x48, 0x29, 0xC8]); // sub rax, rcx
            } else {
                out.extend_from_slice(&[0x48, 0x01, 0xC8]); // add rax, rcx
            }
            if set_flags {
                emit_save_flags(&mut out);
            }
            if rd != 31 {
                emit_store_xreg(&mut out, rd);
            }
            decoded += 1;
        } else if (insn & 0x1F20_0000) == 0x0B00_0000 {
            // ADD/ADDS/SUB/SUBS Xd, Xn, Xm (shifted reg, shift=0)
            let is_sub = ((insn >> 30) & 1) != 0;
            let set_flags = ((insn >> 29) & 1) != 0;
            let rm = ((insn >> 16) & 31) as usize;
            let rn = ((insn >> 5) & 31) as usize;
            let rd = (insn & 31) as usize;
            emit_load_xreg_rax(&mut out, rn);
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
        } else if (insn & 0x7FE0_FC00) == 0x1B00_7C00 {
            // MUL Xd, Xn, Xm (MADD with Ra=XZR)
            let rm = ((insn >> 16) & 31) as usize;
            let rn = ((insn >> 5) & 31) as usize;
            let rd = (insn & 31) as usize;
            emit_load_xreg_rax(&mut out, rn);
            emit_load_xreg_rcx(&mut out, rm);
            out.extend_from_slice(&[0x48, 0x0F, 0xAF, 0xC1]); // imul rax, rcx
            if rd != 31 {
                emit_store_xreg(&mut out, rd);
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
        } else if (insn & 0x7E00_0000) == 0x3400_0000 {
            // CBZ / CBNZ Xt, imm19
            let is_nz = ((insn >> 24) & 1) != 0;
            let imm19 = sign_extend((insn >> 5) & 0x7FFFF, 19) * 4;
            let rt = (insn & 31) as usize;
            let target = guest_rva.wrapping_add(imm19 as u32);
            emit_load_xreg_rax(&mut out, rt);
            out.extend_from_slice(&[0x48, 0x85, 0xC0]); // test rax, rax
            out.extend_from_slice(&[0x0F, if is_nz { 0x85 } else { 0x84 }]); // jne / je rel32
            let patch = out.len();
            out.extend_from_slice(&0i32.to_le_bytes());
            branch_patches.push((patch, target));
            decoded += 1;
        } else if (insn & 0xFF00_0010) == 0x5400_0000 {
            // B.cond imm19
            let imm19 = sign_extend((insn >> 5) & 0x7FFFF, 19) * 4;
            let cond = insn & 0xF;
            let target = guest_rva.wrapping_add(imm19 as u32);
            emit_restore_flags(&mut out);
            let x86_cc: u8 = match cond {
                0x0 => 0x84, // EQ -> JE
                0x1 => 0x85, // NE -> JNE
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

fn emit_load_xreg_rax(out: &mut Vec<u8>, reg: usize) {
    if reg == 31 {
        out.extend_from_slice(&[0x48, 0x31, 0xC0]); // xor rax, rax
        return;
    }
    let disp = (reg * 8) as i32;
    // mov rax, [r15 + disp32] -> 49 8B 87 disp32
    out.extend_from_slice(&[0x49, 0x8B, 0x87]);
    out.extend_from_slice(&disp.to_le_bytes());
}

fn emit_load_xreg_rcx(out: &mut Vec<u8>, reg: usize) {
    if reg == 31 {
        out.extend_from_slice(&[0x48, 0x31, 0xC9]); // xor rcx, rcx
        return;
    }
    let disp = (reg * 8) as i32;
    // mov rcx, [r15 + disp32] -> 49 8B 8F disp32
    out.extend_from_slice(&[0x49, 0x8B, 0x8F]);
    out.extend_from_slice(&disp.to_le_bytes());
}

fn emit_store_xreg(out: &mut Vec<u8>, reg: usize) {
    let disp = (reg * 8) as i32;
    // mov [r15 + disp32], rax -> 49 89 87 disp32
    out.extend_from_slice(&[0x49, 0x89, 0x87]);
    out.extend_from_slice(&disp.to_le_bytes());
}

fn emit_save_flags(out: &mut Vec<u8>) {
    // pushfq; pop rdx; mov [r15 + OFF_NZCV], rdx
    out.extend_from_slice(&[0x9C, 0x5A, 0x49, 0x89, 0x97]);
    out.extend_from_slice(&OFF_NZCV.to_le_bytes());
}

fn emit_restore_flags(out: &mut Vec<u8>) {
    // mov rdx, [r15 + OFF_NZCV]; push rdx; popfq
    out.extend_from_slice(&[0x49, 0x8B, 0x97]);
    out.extend_from_slice(&OFF_NZCV.to_le_bytes());
    out.extend_from_slice(&[0x52, 0x9D]);
}

fn emit_epilogue(out: &mut Vec<u8>) {
    // pop r15; ret
    out.extend_from_slice(&[0x41, 0x5F, 0xC3]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::WxThunkPool;

    #[test]
    fn executes_aot_translated_windows_arm64_loop_natively() {
        // Real ARM64 machine code:
        //   movz x0, #0          (0xD2800000)
        //   movz x1, #10         (0xD2800141)
        // loop:
        //   add  x0, x0, x1      (0x8B010000)
        //   sub  x1, x1, #1      (0xD1000421)
        //   cbnz x1, -8          (0xB5FFFFC1)
        //   ret                  (0xD65F03C0)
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
}
