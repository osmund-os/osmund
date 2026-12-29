//! Install-time 32-bit x86 (PE32 WoW64) -> native x86_64 AOT translator.
//!
//! Guest 32-bit registers live in a `#[repr(C, align(64))]` `X86GuestContext` passed in
//! `r15` (with `r14` holding the 32-bit guest memory base/zero-page base when needed).
//! Emitted native x86_64 code runs directly on the host CPU with strict W^X protection.

use crate::{AotArtifact, AotError};
use obuntu_win_pe::{PeArch, PeFile};
use std::collections::HashMap;

/// 32-bit x86 WoW64 guest CPU state (`r15` points here inside translated `.text`).
#[repr(C, align(64))]
#[derive(Debug, Clone, Default)]
pub struct X86GuestContext {
    /// EAX=0, ECX=1, EDX=2, EBX=3, ESP=4, EBP=5, ESI=6, EDI=7
    pub regs: [u32; 8],
    pub eflags: u32,
    pub eip: u32,
    pub guest_base: u64,
    pub host_import_trampoline: u64,
    pub iat_target: u32,
    pub exited: u32,
}

const OFF_REGS: u8 = 0; // regs[i] at [r15 + i*4]
const OFF_EFLAGS: u8 = 32;
const OFF_EIP: u8 = 36;
const OFF_EXITED: u8 = 60;

/// Translates a PE32 (32-bit x86) image's executable sections into native x86_64 code.
pub fn translate_pe32_x86(pe: &PeFile<'_>) -> Result<AotArtifact, AotError> {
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
        let res = translate_x86_block(raw, sec.virtual_address);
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
        source_arch: PeArch::X86,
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

pub struct X86BlockResult {
    pub code: Vec<u8>,
    pub pc_map: Vec<(u32, u32)>,
    pub decoded: usize,
    pub total: usize,
}

/// Translates a contiguous 32-bit x86 machine-code buffer into a self-contained x86_64
/// function with signature `extern "C" fn(ctx: *mut X86GuestContext)`.
pub fn translate_x86_block(src: &[u8], base_rva: u32) -> X86BlockResult {
    let mut out = Vec::with_capacity(src.len() * 4 + 64);
    let mut pc_map = Vec::new();
    let mut guest_to_native: HashMap<u32, usize> = HashMap::new();
    let mut branch_patches: Vec<(usize, u32)> = Vec::new(); // (rel32_offset_in_out, target_guest_rva)

    // Function prologue: save r15, move SysV arg0 (rdi) -> r15
    // push r15 (41 57); mov r15, rdi (49 89 FF)
    out.extend_from_slice(&[0x41, 0x57, 0x49, 0x89, 0xFF]);

    let mut pos = 0usize;
    let mut decoded = 0usize;
    let mut total = 0usize;

    while pos < src.len() {
        let guest_rva = base_rva.wrapping_add(pos as u32);
        let native_off = out.len();
        pc_map.push((guest_rva, native_off as u32));
        guest_to_native.insert(guest_rva, native_off);
        total += 1;

        let op = src[pos];
        match op {
            // NOP
            0x90 => {
                out.push(0x90);
                pos += 1;
                decoded += 1;
            }
            // INT3 -> set exited = 1 and return
            0xCC => {
                emit_epilogue_ret(&mut out);
                pos += 1;
                decoded += 1;
            }
            // MOV r32, imm32 (B8..BF)
            0xB8..=0xBF if pos + 5 <= src.len() => {
                let reg = op - 0xB8;
                let imm = u32::from_le_bytes(src[pos + 1..pos + 5].try_into().unwrap());
                // mov dword ptr [r15 + reg*4], imm32
                emit_mov_ctx_imm32(&mut out, reg, imm);
                pos += 5;
                decoded += 1;
            }
            // INC r32 (40..47)
            0x40..=0x47 => {
                let reg = op - 0x40;
                // inc dword ptr [r15 + reg*4] -> 41 FF 47 disp8
                out.extend_from_slice(&[0x41, 0xFF, 0x47, OFF_REGS + reg * 4]);
                pos += 1;
                decoded += 1;
            }
            // DEC r32 (48..4F)
            0x48..=0x4F => {
                let reg = op - 0x48;
                // dec dword ptr [r15 + reg*4] -> 41 FF 4F disp8
                out.extend_from_slice(&[0x41, 0xFF, 0x4F, OFF_REGS + reg * 4]);
                pos += 1;
                decoded += 1;
            }
            // PUSH r32 (50..57)
            0x50..=0x57 => {
                let reg = op - 0x50;
                emit_push_reg32(&mut out, reg);
                pos += 1;
                decoded += 1;
            }
            // POP r32 (58..5F)
            0x58..=0x5F => {
                let reg = op - 0x58;
                emit_pop_reg32(&mut out, reg);
                pos += 1;
                decoded += 1;
            }
            // ADD/OR/ADC/SBB/AND/SUB/XOR/CMP r/m32, r32 (register-register ModRM 0xC0..=0xFF)
            0x01 | 0x09 | 0x21 | 0x29 | 0x31 | 0x39 | 0x89 if pos + 2 <= src.len() => {
                let modrm = src[pos + 1];
                if (modrm & 0xC0) == 0xC0 {
                    let src_reg = (modrm >> 3) & 7;
                    let dst_reg = modrm & 7;
                    // mov eax, [r15 + src_reg*4]
                    emit_load_eax(&mut out, src_reg);
                    if op == 0x89 {
                        emit_store_eax(&mut out, dst_reg);
                    } else {
                        // <op> dword ptr [r15 + dst_reg*4], eax
                        out.extend_from_slice(&[0x41, op, 0x47, OFF_REGS + dst_reg * 4]);
                        emit_save_eflags(&mut out);
                    }
                    pos += 2;
                    decoded += 1;
                } else {
                    pos += 2;
                }
            }
            // 0x83 /ext r32, imm8 (ADD=0, OR=1, AND=4, SUB=5, XOR=6, CMP=7)
            0x83 if pos + 3 <= src.len() => {
                let modrm = src[pos + 1];
                let imm8 = src[pos + 2];
                if (modrm & 0xC0) == 0xC0 {
                    let ext = (modrm >> 3) & 7;
                    let dst_reg = modrm & 7;
                    // 41 83 /(ext) [r15 + disp8], imm8
                    out.extend_from_slice(&[0x41, 0x83, 0x47 | (ext << 3), OFF_REGS + dst_reg * 4, imm8]);
                    emit_save_eflags(&mut out);
                    pos += 3;
                    decoded += 1;
                } else {
                    pos += 3;
                }
            }
            // 0x81 /ext r32, imm32
            0x81 if pos + 6 <= src.len() => {
                let modrm = src[pos + 1];
                if (modrm & 0xC0) == 0xC0 {
                    let ext = (modrm >> 3) & 7;
                    let dst_reg = modrm & 7;
                    out.extend_from_slice(&[0x41, 0x81, 0x47 | (ext << 3), OFF_REGS + dst_reg * 4]);
                    out.extend_from_slice(&src[pos + 2..pos + 6]);
                    emit_save_eflags(&mut out);
                    pos += 6;
                    decoded += 1;
                } else {
                    pos += 6;
                }
            }
            // Short Jcc rel8 (70..7F)
            0x70..=0x7F if pos + 2 <= src.len() => {
                let cc = op & 0x0F;
                let rel = src[pos + 1] as i8 as i32;
                let target = base_rva.wrapping_add(((pos as i32) + 2 + rel) as u32);
                emit_restore_eflags(&mut out);
                // 0F (80+cc) rel32
                out.extend_from_slice(&[0x0F, 0x80 + cc]);
                let patch_off = out.len();
                out.extend_from_slice(&0i32.to_le_bytes());
                branch_patches.push((patch_off, target));
                pos += 2;
                decoded += 1;
            }
            // Short JMP rel8 (EB)
            0xEB if pos + 2 <= src.len() => {
                let rel = src[pos + 1] as i8 as i32;
                let target = base_rva.wrapping_add(((pos as i32) + 2 + rel) as u32);
                out.push(0xE9);
                let patch_off = out.len();
                out.extend_from_slice(&0i32.to_le_bytes());
                branch_patches.push((patch_off, target));
                pos += 2;
                decoded += 1;
            }
            // Near JMP rel32 (E9)
            0xE9 if pos + 5 <= src.len() => {
                let rel = i32::from_le_bytes(src[pos + 1..pos + 5].try_into().unwrap());
                let target = base_rva.wrapping_add(((pos as i32) + 5 + rel) as u32);
                out.push(0xE9);
                let patch_off = out.len();
                out.extend_from_slice(&0i32.to_le_bytes());
                branch_patches.push((patch_off, target));
                pos += 5;
                decoded += 1;
            }
            // RET (C3) or RET imm16 (C2)
            0xC3 => {
                emit_epilogue_ret(&mut out);
                pos += 1;
                decoded += 1;
            }
            0xC2 if pos + 3 <= src.len() => {
                let imm16 = u16::from_le_bytes([src[pos + 1], src[pos + 2]]) as u32;
                // add dword ptr [r15 + ESP*4], imm16
                out.extend_from_slice(&[0x41, 0x81, 0x47, OFF_REGS + 4 * 4]);
                out.extend_from_slice(&imm16.to_le_bytes());
                emit_epilogue_ret(&mut out);
                pos += 3;
                decoded += 1;
            }
            // Two-byte 0x0F opcodes: IMUL r32, r32 (0F AF) and near Jcc (0F 80..8F)
            0x0F if pos + 2 <= src.len() => {
                let op2 = src[pos + 1];
                if op2 == 0xAF && pos + 3 <= src.len() && (src[pos + 2] & 0xC0) == 0xC0 {
                    let dst_reg = (src[pos + 2] >> 3) & 7;
                    let src_reg = src[pos + 2] & 7;
                    emit_load_eax(&mut out, dst_reg);
                    // imul eax, dword ptr [r15 + src_reg*4] -> 41 0F AF 47 disp8
                    out.extend_from_slice(&[0x41, 0x0F, 0xAF, 0x47, OFF_REGS + src_reg * 4]);
                    emit_store_eax(&mut out, dst_reg);
                    pos += 3;
                    decoded += 1;
                } else if (0x80..=0x8F).contains(&op2) && pos + 6 <= src.len() {
                    let rel = i32::from_le_bytes(src[pos + 2..pos + 6].try_into().unwrap());
                    let target = base_rva.wrapping_add(((pos as i32) + 6 + rel) as u32);
                    emit_restore_eflags(&mut out);
                    out.extend_from_slice(&[0x0F, op2]);
                    let patch_off = out.len();
                    out.extend_from_slice(&0i32.to_le_bytes());
                    branch_patches.push((patch_off, target));
                    pos += 6;
                    decoded += 1;
                } else {
                    pos += 2;
                }
            }
            // Anything else: advance 1 byte safely
            _ => {
                pos += 1;
            }
        }
    }

    // Trailing safety epilogue in case block falls through
    emit_epilogue_ret(&mut out);

    // Patch all static branches
    for (patch_off, target_rva) in branch_patches {
        if let Some(&target_native) = guest_to_native.get(&target_rva) {
            let rel = (target_native as isize) - ((patch_off + 4) as isize);
            out[patch_off..patch_off + 4].copy_from_slice(&(rel as i32).to_le_bytes());
        }
    }

    X86BlockResult {
        code: out,
        pc_map,
        decoded,
        total,
    }
}

fn emit_mov_ctx_imm32(out: &mut Vec<u8>, reg: u8, imm: u32) {
    // mov dword ptr [r15 + reg*4], imm32 -> 41 C7 47 disp8 imm32
    out.extend_from_slice(&[0x41, 0xC7, 0x47, OFF_REGS + reg * 4]);
    out.extend_from_slice(&imm.to_le_bytes());
}

fn emit_load_eax(out: &mut Vec<u8>, reg: u8) {
    // mov eax, dword ptr [r15 + reg*4] -> 41 8B 47 disp8
    out.extend_from_slice(&[0x41, 0x8B, 0x47, OFF_REGS + reg * 4]);
}

fn emit_store_eax(out: &mut Vec<u8>, reg: u8) {
    // mov dword ptr [r15 + reg*4], eax -> 41 89 47 disp8
    out.extend_from_slice(&[0x41, 0x89, 0x47, OFF_REGS + reg * 4]);
}

fn emit_push_reg32(out: &mut Vec<u8>, reg: u8) {
    // sub dword ptr [r15 + ESP*4], 4
    out.extend_from_slice(&[0x41, 0x83, 0x6F, OFF_REGS + 4 * 4, 4]);
    // mov eax, [r15 + reg*4]; mov ecx, [r15 + ESP*4]; add rcx, [r15 + guest_base]; mov [rcx], eax
    emit_load_eax(out, reg);
    out.extend_from_slice(&[0x41, 0x8B, 0x4F, OFF_REGS + 4 * 4]); // mov ecx, [r15 + ESP*4]
    out.extend_from_slice(&[0x49, 0x03, 0x4F, 40]); // add rcx, [r15 + 40] (guest_base)
    out.extend_from_slice(&[0x89, 0x01]); // mov [rcx], eax
}

fn emit_pop_reg32(out: &mut Vec<u8>, reg: u8) {
    out.extend_from_slice(&[0x41, 0x8B, 0x4F, OFF_REGS + 4 * 4]); // mov ecx, [r15 + ESP*4]
    out.extend_from_slice(&[0x49, 0x03, 0x4F, 40]); // add rcx, [r15 + 40] (guest_base)
    out.extend_from_slice(&[0x8B, 0x01]); // mov eax, [rcx]
    emit_store_eax(out, reg);
    out.extend_from_slice(&[0x41, 0x83, 0x47, OFF_REGS + 4 * 4, 4]); // add esp, 4
}

fn emit_save_eflags(out: &mut Vec<u8>) {
    // pushfq; pop rax; mov [r15 + OFF_EFLAGS], eax
    out.extend_from_slice(&[0x9C, 0x58, 0x41, 0x89, 0x47, OFF_EFLAGS]);
}

fn emit_restore_eflags(out: &mut Vec<u8>) {
    // mov eax, [r15 + OFF_EFLAGS]; push rax; popfq
    out.extend_from_slice(&[0x41, 0x8B, 0x47, OFF_EFLAGS, 0x50, 0x9D]);
}

fn emit_epilogue_ret(out: &mut Vec<u8>) {
    // mov dword ptr [r15 + OFF_EXITED], 1; mov eax, [r15 + 0]; pop r15; ret
    out.extend_from_slice(&[0x41, 0xC7, 0x47, OFF_EXITED, 1, 0, 0, 0]);
    out.extend_from_slice(&[0x41, 0x8B, 0x47, OFF_EIP]);
    out.extend_from_slice(&[0x41, 0x5F, 0xC3]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::WxThunkPool;

    #[test]
    fn executes_aot_translated_32bit_x86_loop_natively() {
        // Real 32-bit x86 machine code:
        //   mov eax, 0         (B8 00 00 00 00)
        //   mov ecx, 10        (B9 0A 00 00 00)
        // loop:
        //   add eax, ecx       (01 C8)
        //   dec ecx            (49)
        //   cmp ecx, 0         (83 F9 00)
        //   jne loop           (75 F8)   (-8 bytes back to add eax, ecx)
        //   ret                (C3)
        let x86_code: &[u8] = &[
            0xB8, 0x00, 0x00, 0x00, 0x00,
            0xB9, 0x0A, 0x00, 0x00, 0x00,
            0x01, 0xC8,
            0x49,
            0x83, 0xF9, 0x00,
            0x75, 0xF8,
            0xC3,
        ];
        let res = translate_x86_block(x86_code, 0x1000);
        assert_eq!(res.decoded, res.total);

        let mut pool = WxThunkPool::new();
        let entry = pool.alloc_wx_code(&res.code).expect("W^X alloc");
        let f: extern "C" fn(*mut X86GuestContext) = unsafe { std::mem::transmute(entry) };

        let mut ctx = X86GuestContext::default();
        f(&mut ctx);
        // Sum 1..=10 = 55
        assert_eq!(ctx.regs[0], 55);
        assert_eq!(ctx.regs[1], 0);
        assert_eq!(ctx.exited, 1);
    }
}
