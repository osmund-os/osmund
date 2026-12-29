//! Install-time 32-bit x86 (PE32 WoW64) -> native x86_64 AOT translator.
//!
//! Guest 32-bit registers live in a `#[repr(C, align(64))]` `X86GuestContext` passed in
//! `r15`. Supports full ALU, shifts, bitwise, memory `[reg+disp8/32]` & `[esp+disp]`,
//! `LEA`, `PUSH`/`POP`/`LEAVE`, nested `CALL rel32` + `RET`/`RET imm16` (`stdcall`),
//! `FS:` Win32 TEB reads, and `CALL [iat]` (`FF 15`) direct host Win32 shim invocation.

use crate::{AotArtifact, AotError};
use obuntu_win_pe::{PeArch, PeFile};
use std::collections::HashMap;

/// 32-bit x86 WoW64 guest CPU state (`r15` points here inside translated `.text`).
#[repr(C, align(64))]
#[derive(Debug, Clone, Default)]
pub struct X86GuestContext {
    /// EAX=0, ECX=1, EDX=2, EBX=3, ESP=4, EBP=5, ESI=6, EDI=7 (offsets 0..32)
    pub regs: [u32; 8],
    pub eflags: u32,                // offset 32
    pub eip: u32,                   // offset 36
    pub guest_base: u64,            // offset 40
    pub host_import_trampoline: u64,// offset 48: extern "C" fn(*mut X86GuestContext)
    pub iat_target: u32,            // offset 56
    pub exited: u32,                // offset 60
    pub call_depth: u32,            // offset 64
    pub teb32_addr: u32,            // offset 68
}

const OFF_REGS: u8 = 0;
const OFF_EFLAGS: u8 = 32;
const OFF_EIP: u8 = 36;
const OFF_GUEST_BASE: u8 = 40;
const OFF_HOST_TRAMP: u8 = 48;
const OFF_IAT_TARGET: u8 = 56;
const OFF_EXITED: u8 = 60;
const OFF_CALL_DEPTH: u8 = 64;
const OFF_TEB32: u8 = 68;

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

/// Decodes an x86-32 ModRM (+ optional SIB/disp) memory operand.
/// Emits native x86_64 code computing the 32-bit effective address into `ecx` (zero-extended into `rcx`),
/// returning `(reg_field, consumed_bytes_after_opcode)` when memory operand, or `None` if reg-reg.
fn decode_modrm_ea_ecx(src: &[u8], modrm_pos: usize, out: &mut Vec<u8>) -> Option<(u8, usize)> {
    if modrm_pos >= src.len() {
        return None;
    }
    let modrm = src[modrm_pos];
    let md = modrm >> 6;
    let reg = (modrm >> 3) & 7;
    let rm = modrm & 7;
    if md == 3 {
        return None;
    }
    let mut cur = modrm_pos + 1;
    let mut base_reg = rm;
    let mut has_base = true;
    let mut index_opt: Option<(u8, u8)> = None; // (index_reg, scale)

    if rm == 4 {
        // SIB byte
        if cur >= src.len() { return None; }
        let sib = src[cur];
        cur += 1;
        let scale = sib >> 6;
        let idx = (sib >> 3) & 7;
        let base = sib & 7;
        if idx != 4 {
            index_opt = Some((idx, scale));
        }
        if base == 5 && md == 0 {
            has_base = false;
        } else {
            base_reg = base;
        }
    } else if rm == 5 && md == 0 {
        has_base = false;
    }

    let disp: i32 = match md {
        0 if !has_base => {
            if cur + 4 > src.len() { return None; }
            let d = i32::from_le_bytes(src[cur..cur + 4].try_into().unwrap());
            cur += 4;
            d
        }
        0 => 0,
        1 => {
            if cur + 1 > src.len() { return None; }
            let d = src[cur] as i8 as i32;
            cur += 1;
            d
        }
        2 => {
            if cur + 4 > src.len() { return None; }
            let d = i32::from_le_bytes(src[cur..cur + 4].try_into().unwrap());
            cur += 4;
            d
        }
        _ => return None,
    };

    if has_base {
        // mov ecx, dword ptr [r15 + base_reg*4]
        out.extend_from_slice(&[0x41, 0x8B, 0x4F, OFF_REGS + base_reg * 4]);
    } else {
        // xor ecx, ecx
        out.extend_from_slice(&[0x31, 0xC9]);
    }
    if let Some((idx_reg, scale)) = index_opt {
        // mov edx, dword ptr [r15 + idx_reg*4]
        out.extend_from_slice(&[0x41, 0x8B, 0x57, OFF_REGS + idx_reg * 4]);
        if scale > 0 {
            // shl edx, scale
            out.extend_from_slice(&[0xC1, 0xE2, scale]);
        }
        // add ecx, edx
        out.extend_from_slice(&[0x01, 0xD1]);
    }
    if disp != 0 {
        // add ecx, disp32 (32-bit wrap)
        out.extend_from_slice(&[0x81, 0xC1]);
        out.extend_from_slice(&disp.to_le_bytes());
    }
    Some((reg, cur - modrm_pos))
}

/// Translates a contiguous 32-bit x86 machine-code buffer into a self-contained x86_64
/// function with signature `extern "C" fn(ctx: *mut X86GuestContext)`.
pub fn translate_x86_block(src: &[u8], base_rva: u32) -> X86BlockResult {
    let mut out = Vec::with_capacity(src.len() * 5 + 64);
    let mut pc_map = Vec::new();
    let mut guest_to_native: HashMap<u32, usize> = HashMap::new();
    let mut branch_patches: Vec<(usize, u32)> = Vec::new();

    // Function prologue: push r15; mov r15, rdi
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
            0x90 => {
                out.push(0x90);
                pos += 1;
                decoded += 1;
            }
            0xCC => {
                emit_epilogue_ret(&mut out);
                pos += 1;
                decoded += 1;
            }
            // FS: segment prefix (0x64) -> handle `mov eax, fs:[imm32]` (64 A1 imm32) & `mov r32, fs:[imm32]` (64 8B /r)
            0x64 if pos + 6 <= src.len() && src[pos + 1] == 0xA1 => {
                let off = u32::from_le_bytes(src[pos + 2..pos + 6].try_into().unwrap());
                // mov ecx, [r15 + OFF_TEB32]; add ecx, off; add rcx, [r15 + OFF_GUEST_BASE]; mov eax, [rcx]; store eax
                out.extend_from_slice(&[0x41, 0x8B, 0x4F, OFF_TEB32]);
                if off != 0 {
                    out.extend_from_slice(&[0x81, 0xC1]);
                    out.extend_from_slice(&off.to_le_bytes());
                }
                emit_add_guest_base_rcx(&mut out);
                out.extend_from_slice(&[0x8B, 0x01]);
                emit_store_eax(&mut out, 0);
                pos += 6;
                decoded += 1;
            }
            // PUSH imm8 (6A)
            0x6A if pos + 2 <= src.len() => {
                let imm = src[pos + 1] as i8 as i32 as u32;
                emit_push_imm32(&mut out, imm);
                pos += 2;
                decoded += 1;
            }
            // PUSH imm32 (68)
            0x68 if pos + 5 <= src.len() => {
                let imm = u32::from_le_bytes(src[pos + 1..pos + 5].try_into().unwrap());
                emit_push_imm32(&mut out, imm);
                pos += 5;
                decoded += 1;
            }
            // LEAVE (C9): esp = ebp; pop ebp
            0xC9 => {
                emit_load_eax(&mut out, 5); // ebp
                emit_store_eax(&mut out, 4); // esp
                emit_pop_reg32(&mut out, 5); // pop ebp
                pos += 1;
                decoded += 1;
            }
            // CDQ (99): sign-extend eax into edx
            0x99 => {
                emit_load_eax(&mut out, 0);
                out.push(0x99); // cdq
                out.extend_from_slice(&[0x41, 0x89, 0x57, OFF_REGS + 2 * 4]); // mov [r15 + EDX*4], edx
                pos += 1;
                decoded += 1;
            }
            // MOV r32, imm32 (B8..BF)
            0xB8..=0xBF if pos + 5 <= src.len() => {
                let reg = op - 0xB8;
                let imm = u32::from_le_bytes(src[pos + 1..pos + 5].try_into().unwrap());
                emit_mov_ctx_imm32(&mut out, reg, imm);
                pos += 5;
                decoded += 1;
            }
            // INC r32 (40..47)
            0x40..=0x47 => {
                let reg = op - 0x40;
                out.extend_from_slice(&[0x41, 0xFF, 0x47, OFF_REGS + reg * 4]);
                emit_save_eflags(&mut out);
                pos += 1;
                decoded += 1;
            }
            // DEC r32 (48..4F)
            0x48..=0x4F => {
                let reg = op - 0x48;
                out.extend_from_slice(&[0x41, 0xFF, 0x4F, OFF_REGS + reg * 4]);
                emit_save_eflags(&mut out);
                pos += 1;
                decoded += 1;
            }
            // PUSH r32 (50..57)
            0x50..=0x57 => {
                emit_push_reg32(&mut out, op - 0x50);
                pos += 1;
                decoded += 1;
            }
            // POP r32 (58..5F)
            0x58..=0x5F => {
                emit_pop_reg32(&mut out, op - 0x58);
                pos += 1;
                decoded += 1;
            }
            // LEA r32, [mem] (8D)
            0x8D if pos + 2 <= src.len() => {
                if let Some((dst_reg, used)) = decode_modrm_ea_ecx(src, pos + 1, &mut out) {
                    // mov [r15 + dst_reg*4], ecx
                    out.extend_from_slice(&[0x41, 0x89, 0x4F, OFF_REGS + dst_reg * 4]);
                    pos += 1 + used;
                    decoded += 1;
                } else {
                    pos += 2;
                }
            }
            // MOV r32, r/m32 (8B) and ALU r32, r/m32 (03=ADD, 0B=OR, 23=AND, 2B=SUB, 33=XOR, 3B=CMP)
            0x8B | 0x03 | 0x0B | 0x23 | 0x2B | 0x33 | 0x3B if pos + 2 <= src.len() => {
                let modrm = src[pos + 1];
                if (modrm & 0xC0) == 0xC0 {
                    let dst_reg = (modrm >> 3) & 7;
                    let src_reg = modrm & 7;
                    emit_load_eax(&mut out, dst_reg);
                    if op == 0x8B {
                        emit_load_eax(&mut out, src_reg);
                        emit_store_eax(&mut out, dst_reg);
                    } else {
                        // <op> eax, [r15 + src_reg*4]
                        out.extend_from_slice(&[0x41, op, 0x47, OFF_REGS + src_reg * 4]);
                        emit_save_eflags(&mut out);
                        if op != 0x3B {
                            emit_store_eax(&mut out, dst_reg);
                        }
                    }
                    pos += 2;
                    decoded += 1;
                } else if let Some((dst_reg, used)) = decode_modrm_ea_ecx(src, pos + 1, &mut out) {
                    emit_add_guest_base_rcx(&mut out);
                    if op == 0x8B {
                        out.extend_from_slice(&[0x8B, 0x01]); // mov eax, [rcx]
                        emit_store_eax(&mut out, dst_reg);
                    } else {
                        emit_load_eax(&mut out, dst_reg);
                        out.extend_from_slice(&[op, 0x01]); // <op> eax, [rcx]
                        emit_save_eflags(&mut out);
                        if op != 0x3B {
                            emit_store_eax(&mut out, dst_reg);
                        }
                    }
                    pos += 1 + used;
                    decoded += 1;
                } else {
                    pos += 2;
                }
            }
            // ADD/OR/AND/SUB/XOR/CMP/TEST/MOV r/m32, r32
            0x01 | 0x09 | 0x21 | 0x29 | 0x31 | 0x39 | 0x85 | 0x89 if pos + 2 <= src.len() => {
                let modrm = src[pos + 1];
                if (modrm & 0xC0) == 0xC0 {
                    let src_reg = (modrm >> 3) & 7;
                    let dst_reg = modrm & 7;
                    emit_load_eax(&mut out, src_reg);
                    if op == 0x89 {
                        emit_store_eax(&mut out, dst_reg);
                    } else {
                        out.extend_from_slice(&[0x41, op, 0x47, OFF_REGS + dst_reg * 4]);
                        emit_save_eflags(&mut out);
                    }
                    pos += 2;
                    decoded += 1;
                } else if let Some((src_reg, used)) = decode_modrm_ea_ecx(src, pos + 1, &mut out) {
                    emit_add_guest_base_rcx(&mut out);
                    emit_load_eax(&mut out, src_reg);
                    if op == 0x89 {
                        out.extend_from_slice(&[0x89, 0x01]); // mov [rcx], eax
                    } else {
                        out.extend_from_slice(&[op, 0x01]); // <op> [rcx], eax
                        emit_save_eflags(&mut out);
                    }
                    pos += 1 + used;
                    decoded += 1;
                } else {
                    pos += 2;
                }
            }
            // MOV r/m32, imm32 (C7 /0)
            0xC7 if pos + 6 <= src.len() => {
                let modrm = src[pos + 1];
                if (modrm & 0xC0) == 0xC0 && ((modrm >> 3) & 7) == 0 {
                    let dst = modrm & 7;
                    let imm = u32::from_le_bytes(src[pos + 2..pos + 6].try_into().unwrap());
                    emit_mov_ctx_imm32(&mut out, dst, imm);
                    pos += 6;
                    decoded += 1;
                } else if let Some((0, used)) = decode_modrm_ea_ecx(src, pos + 1, &mut out) {
                    if pos + 1 + used + 4 <= src.len() {
                        let imm = &src[pos + 1 + used..pos + 1 + used + 4];
                        emit_add_guest_base_rcx(&mut out);
                        out.extend_from_slice(&[0xC7, 0x01]); // mov dword ptr [rcx], imm32
                        out.extend_from_slice(imm);
                        pos += 1 + used + 4;
                        decoded += 1;
                    } else {
                        pos += 2;
                    }
                } else {
                    pos += 2;
                }
            }
            // SHL/SHR/SAR r32, imm8 (C1 /4, /5, /7)
            0xC1 if pos + 3 <= src.len() => {
                let modrm = src[pos + 1];
                let imm8 = src[pos + 2];
                if (modrm & 0xC0) == 0xC0 {
                    let ext = (modrm >> 3) & 7;
                    let dst_reg = modrm & 7;
                    out.extend_from_slice(&[0x41, 0xC1, 0x47 | (ext << 3), OFF_REGS + dst_reg * 4, imm8]);
                    emit_save_eflags(&mut out);
                    pos += 3;
                    decoded += 1;
                } else {
                    pos += 3;
                }
            }
            // F7 /2=NOT, /3=NEG r32
            0xF7 if pos + 2 <= src.len() => {
                let modrm = src[pos + 1];
                let ext = (modrm >> 3) & 7;
                if (modrm & 0xC0) == 0xC0 && (ext == 2 || ext == 3) {
                    let dst = modrm & 7;
                    out.extend_from_slice(&[0x41, 0xF7, 0x47 | (ext << 3), OFF_REGS + dst * 4]);
                    emit_save_eflags(&mut out);
                    pos += 2;
                    decoded += 1;
                } else {
                    pos += 2;
                }
            }
            // ADD/OR/AND/SUB/XOR/CMP EAX, imm32 (05, 0D, 25, 2D, 35, 3D)
            0x05 | 0x0D | 0x25 | 0x2D | 0x35 | 0x3D if pos + 5 <= src.len() => {
                emit_load_eax(&mut out, 0);
                out.push(op);
                out.extend_from_slice(&src[pos + 1..pos + 5]);
                emit_save_eflags(&mut out);
                if op != 0x3D {
                    emit_store_eax(&mut out, 0);
                }
                pos += 5;
                decoded += 1;
            }
            // 0x83 /ext r/m32, imm8
            0x83 if pos + 3 <= src.len() => {
                let modrm = src[pos + 1];
                let ext = (modrm >> 3) & 7;
                if (modrm & 0xC0) == 0xC0 {
                    let imm8 = src[pos + 2];
                    let dst_reg = modrm & 7;
                    out.extend_from_slice(&[0x41, 0x83, 0x47 | (ext << 3), OFF_REGS + dst_reg * 4, imm8]);
                    emit_save_eflags(&mut out);
                    pos += 3;
                    decoded += 1;
                } else if let Some((ext_m, used)) = decode_modrm_ea_ecx(src, pos + 1, &mut out) {
                    if pos + 1 + used < src.len() {
                        let imm8 = src[pos + 1 + used];
                        emit_add_guest_base_rcx(&mut out);
                        out.extend_from_slice(&[0x83, 0x01 | (ext_m << 3), imm8]);
                        emit_save_eflags(&mut out);
                        pos += 1 + used + 1;
                        decoded += 1;
                    } else {
                        pos += 3;
                    }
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
            // CALL rel32 (E8): push dummy 4-byte guest return addr so callee `[esp+4]` / `[ebp+8]` args align,
            // inc call_depth, native `call rel32`, dec call_depth, pop 4-byte guest ret addr!
            0xE8 if pos + 5 <= src.len() => {
                let rel = i32::from_le_bytes(src[pos + 1..pos + 5].try_into().unwrap());
                let ret_rva = base_rva.wrapping_add((pos + 5) as u32);
                let target = ret_rva.wrapping_add(rel as u32);
                emit_push_imm32(&mut out, ret_rva);
                out.extend_from_slice(&[0x41, 0xFF, 0x47, OFF_CALL_DEPTH]); // inc dword ptr [r15 + OFF_CALL_DEPTH]
                out.push(0xE8);
                let patch_off = out.len();
                out.extend_from_slice(&0i32.to_le_bytes());
                branch_patches.push((patch_off, target));
                out.extend_from_slice(&[0x41, 0xFF, 0x4F, OFF_CALL_DEPTH]); // dec dword ptr [r15 + OFF_CALL_DEPTH]
                pos += 5;
                decoded += 1;
            }
            // FF 15 imm32: CALL DWORD PTR [imm32] (Win32 PE32 IAT indirect import call!)
            0xFF if pos + 6 <= src.len() && src[pos + 1] == 0x15 => {
                let iat_va = u32::from_le_bytes(src[pos + 2..pos + 6].try_into().unwrap());
                // mov dword ptr [r15 + OFF_IAT_TARGET], iat_va
                out.extend_from_slice(&[0x41, 0xC7, 0x47, OFF_IAT_TARGET]);
                out.extend_from_slice(&iat_va.to_le_bytes());
                // mov rax, [r15 + OFF_HOST_TRAMP]; test rax, rax; je +5; mov rdi, r15; call rax
                out.extend_from_slice(&[0x49, 0x8B, 0x47, OFF_HOST_TRAMP]);
                out.extend_from_slice(&[0x48, 0x85, 0xC0]);
                out.extend_from_slice(&[0x74, 0x05]);
                out.extend_from_slice(&[0x4C, 0x89, 0xFF]);
                out.extend_from_slice(&[0xFF, 0xD0]);
                pos += 6;
                decoded += 1;
            }
            // FF 25 imm32: JMP DWORD PTR [imm32] (Win32 PE32 lld-link IAT import thunk!)
            0xFF if pos + 6 <= src.len() && src[pos + 1] == 0x25 => {
                let iat_va = u32::from_le_bytes(src[pos + 2..pos + 6].try_into().unwrap());
                // If inside nested CALL (call_depth > 0), pop 4-byte guest ret addr so [esp] == arg0
                out.extend_from_slice(&[0x41, 0x83, 0x7F, OFF_CALL_DEPTH, 0]);
                out.extend_from_slice(&[0x7E, 0x05]); // jle +5
                out.extend_from_slice(&[0x41, 0x83, 0x47, OFF_REGS + 4 * 4, 4]); // add esp, 4 (5 bytes)
                // Dispatch import via host_import_trampoline
                out.extend_from_slice(&[0x41, 0xC7, 0x47, OFF_IAT_TARGET]);
                out.extend_from_slice(&iat_va.to_le_bytes());
                out.extend_from_slice(&[0x49, 0x8B, 0x47, OFF_HOST_TRAMP]);
                out.extend_from_slice(&[0x48, 0x85, 0xC0]);
                out.extend_from_slice(&[0x74, 0x05]);
                out.extend_from_slice(&[0x4C, 0x89, 0xFF]);
                out.extend_from_slice(&[0xFF, 0xD0]);
                // Return to native caller if nested, else exit block
                out.extend_from_slice(&[0x41, 0x83, 0x7F, OFF_CALL_DEPTH, 0]);
                out.extend_from_slice(&[0x7E, 0x01]); // jle +1
                out.push(0xC3);
                emit_epilogue_ret(&mut out);
                pos += 6;
                decoded += 1;
            }
            // FF D0..D7: CALL r32 (e.g., clang -O2 hoisting IAT slot into esi then `call esi`)
            0xFF if pos + 2 <= src.len() && (src[pos + 1] & 0xF8) == 0xD0 => {
                let reg = src[pos + 1] & 7;
                emit_load_eax(&mut out, reg);
                out.extend_from_slice(&[0x41, 0x89, 0x47, OFF_IAT_TARGET]);
                out.extend_from_slice(&[0x49, 0x8B, 0x47, OFF_HOST_TRAMP]);
                out.extend_from_slice(&[0x48, 0x85, 0xC0]);
                out.extend_from_slice(&[0x74, 0x05]);
                out.extend_from_slice(&[0x4C, 0x89, 0xFF]);
                out.extend_from_slice(&[0xFF, 0xD0]);
                pos += 2;
                decoded += 1;
            }
            // FF /6: PUSH r/m32 (e.g. `push dword ptr [ebp-4]`)
            0xFF if pos + 2 <= src.len() && ((src[pos + 1] >> 3) & 7) == 6 && (src[pos + 1] & 0xC0) != 0xC0 => {
                if let Some((_, used)) = decode_modrm_ea_ecx(src, pos + 1, &mut out) {
                    emit_add_guest_base_rcx(&mut out);
                    out.extend_from_slice(&[0x8B, 0x01]); // mov eax, [rcx]
                    // push eax onto guest stack
                    out.extend_from_slice(&[0x41, 0x83, 0x6F, OFF_REGS + 4 * 4, 4]);
                    out.extend_from_slice(&[0x41, 0x8B, 0x4F, OFF_REGS + 4 * 4]);
                    emit_add_guest_base_rcx(&mut out);
                    out.extend_from_slice(&[0x89, 0x01]);
                    pos += 1 + used;
                    decoded += 1;
                } else {
                    pos += 2;
                }
            }
            // RET (C3)
            0xC3 => {
                emit_guest_ret(&mut out, 0);
                pos += 1;
                decoded += 1;
            }
            // RET imm16 (C2) — Win32 `stdcall` callee stack cleanup
            0xC2 if pos + 3 <= src.len() => {
                let imm16 = u16::from_le_bytes([src[pos + 1], src[pos + 2]]) as u32;
                emit_guest_ret(&mut out, imm16);
                pos += 3;
                decoded += 1;
            }
            // Two-byte 0x0F opcodes: IMUL (0F AF), near Jcc (0F 80..8F), MOVZX/MOVSX (0F B6/B7/BE/BF)
            0x0F if pos + 2 <= src.len() => {
                let op2 = src[pos + 1];
                if op2 == 0xAF && pos + 3 <= src.len() && (src[pos + 2] & 0xC0) == 0xC0 {
                    let dst_reg = (src[pos + 2] >> 3) & 7;
                    let src_reg = src[pos + 2] & 7;
                    emit_load_eax(&mut out, dst_reg);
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
                } else if matches!(op2, 0xB6 | 0xB7 | 0xBE | 0xBF) && pos + 3 <= src.len() {
                    let modrm = src[pos + 2];
                    if (modrm & 0xC0) == 0xC0 {
                        let dst_reg = (modrm >> 3) & 7;
                        let src_reg = modrm & 7;
                        out.extend_from_slice(&[0x41, 0x0F, op2, 0x47, OFF_REGS + src_reg * 4]);
                        emit_store_eax(&mut out, dst_reg);
                        pos += 3;
                        decoded += 1;
                    } else if let Some((dst_reg, used)) = decode_modrm_ea_ecx(src, pos + 2, &mut out) {
                        emit_add_guest_base_rcx(&mut out);
                        out.extend_from_slice(&[0x0F, op2, 0x01]); // movzx/movsx eax, byte/word ptr [rcx]
                        emit_store_eax(&mut out, dst_reg);
                        pos += 2 + used;
                        decoded += 1;
                    } else {
                        pos += 3;
                    }
                } else {
                    pos += 2;
                }
            }
            _ => {
                pos += 1;
            }
        }
    }

    emit_epilogue_ret(&mut out);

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

fn emit_add_guest_base_rcx(out: &mut Vec<u8>) {
    // add rcx, qword ptr [r15 + OFF_GUEST_BASE]
    out.extend_from_slice(&[0x49, 0x03, 0x4F, OFF_GUEST_BASE]);
}

fn emit_mov_ctx_imm32(out: &mut Vec<u8>, reg: u8, imm: u32) {
    out.extend_from_slice(&[0x41, 0xC7, 0x47, OFF_REGS + reg * 4]);
    out.extend_from_slice(&imm.to_le_bytes());
}

fn emit_load_eax(out: &mut Vec<u8>, reg: u8) {
    out.extend_from_slice(&[0x41, 0x8B, 0x47, OFF_REGS + reg * 4]);
}

fn emit_store_eax(out: &mut Vec<u8>, reg: u8) {
    out.extend_from_slice(&[0x41, 0x89, 0x47, OFF_REGS + reg * 4]);
}

fn emit_push_imm32(out: &mut Vec<u8>, imm: u32) {
    // sub dword ptr [r15 + ESP*4], 4
    out.extend_from_slice(&[0x41, 0x83, 0x6F, OFF_REGS + 4 * 4, 4]);
    out.extend_from_slice(&[0x41, 0x8B, 0x4F, OFF_REGS + 4 * 4]); // mov ecx, [r15 + ESP*4]
    emit_add_guest_base_rcx(out);
    out.extend_from_slice(&[0xC7, 0x01]); // mov dword ptr [rcx], imm32
    out.extend_from_slice(&imm.to_le_bytes());
}

fn emit_push_reg32(out: &mut Vec<u8>, reg: u8) {
    out.extend_from_slice(&[0x41, 0x83, 0x6F, OFF_REGS + 4 * 4, 4]);
    emit_load_eax(out, reg);
    out.extend_from_slice(&[0x41, 0x8B, 0x4F, OFF_REGS + 4 * 4]);
    emit_add_guest_base_rcx(out);
    out.extend_from_slice(&[0x89, 0x01]);
}

fn emit_pop_reg32(out: &mut Vec<u8>, reg: u8) {
    out.extend_from_slice(&[0x41, 0x8B, 0x4F, OFF_REGS + 4 * 4]);
    emit_add_guest_base_rcx(out);
    out.extend_from_slice(&[0x8B, 0x01]);
    emit_store_eax(out, reg);
    out.extend_from_slice(&[0x41, 0x83, 0x47, OFF_REGS + 4 * 4, 4]);
}

fn emit_save_eflags(out: &mut Vec<u8>) {
    // pushfq; pop rdx; mov [r15 + OFF_EFLAGS], edx (preserves RAX!)
    out.extend_from_slice(&[0x9C, 0x5A, 0x41, 0x89, 0x57, OFF_EFLAGS]);
}

fn emit_restore_eflags(out: &mut Vec<u8>) {
    // mov edx, [r15 + OFF_EFLAGS]; push rdx; popfq (preserves RAX!)
    out.extend_from_slice(&[0x41, 0x8B, 0x57, OFF_EFLAGS, 0x52, 0x9D]);
}

/// Emits guest `RET [imm16]`: pops guest return slot (+ `imm16` stdcall args) if inside a nested `CALL`,
/// returning to native caller; otherwise exits the translated block cleanly!
fn emit_guest_ret(out: &mut Vec<u8>, stdcall_bytes: u32) {
    // cmp dword ptr [r15 + OFF_CALL_DEPTH], 0; jle top_level
    out.extend_from_slice(&[0x41, 0x83, 0x7F, OFF_CALL_DEPTH, 0]);
    // Inside nested call: pop 4-byte guest ret addr + stdcall_bytes, then native `ret`!
    // jle rel8 -> skip inner block (8 bytes for add esp,imm32 + 1 byte for ret = 9 bytes)
    out.extend_from_slice(&[0x7E, 0x09]);
    // add dword ptr [r15 + ESP*4], 4 + stdcall_bytes (8 bytes: 41 81 47 disp8 imm32)
    out.extend_from_slice(&[0x41, 0x81, 0x47, OFF_REGS + 4 * 4]);
    out.extend_from_slice(&(4u32 + stdcall_bytes).to_le_bytes());
    out.push(0xC3); // native ret back to CALL site!
    // Top-level return: apply stdcall_bytes if any, mark exited = 1, pop r15, ret
    if stdcall_bytes != 0 {
        out.extend_from_slice(&[0x41, 0x81, 0x47, OFF_REGS + 4 * 4]);
        out.extend_from_slice(&stdcall_bytes.to_le_bytes());
    }
    emit_epilogue_ret(out);
}

fn emit_epilogue_ret(out: &mut Vec<u8>) {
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
        assert_eq!(ctx.regs[0], 55);
        assert_eq!(ctx.regs[1], 0);
        assert_eq!(ctx.exited, 1);
    }

    extern "C" fn mock_win32_import(ctx: *mut X86GuestContext) {
        let c = unsafe { &mut *ctx };
        if c.iat_target == 0x0040_2000 {
            // Mock Win32 `GetTickCount`-style shim adding 1000 to EAX
            c.regs[0] = c.regs[0].wrapping_add(1000);
        }
    }

    #[test]
    fn executes_32bit_x86_stdcall_subroutine_stack_frame_and_iat_import() {
        // main @ 0x1000:
        //   push 7              (6A 07)
        //   push 13             (6A 0D)
        //   call helper (+11)   (E8 0B 00 00 00) -> next pc = 0x1009, target = 0x1014
        //   call [0x00402000]   (FF 15 00 20 40 00) -> adds 1000 via host shim
        //   ret                 (C3)
        //   nop x4              (90 90 90 90)
        // helper @ 0x1014 (`stdcall(a, b) -> (a + b) << 1`):
        //   push ebp            (55)
        //   mov ebp, esp        (89 E5)
        //   mov eax, [ebp+8]    (8B 45 08)  -> 13
        //   add eax, [ebp+12]   (03 45 0C)  -> 20
        //   shl eax, 1          (C1 E0 01)  -> 40
        //   leave               (C9)
        //   ret 8               (C2 08 00)
        let code: &[u8] = &[
            0x6A, 0x07,
            0x6A, 0x0D,
            0xE8, 0x0B, 0x00, 0x00, 0x00,
            0xFF, 0x15, 0x00, 0x20, 0x40, 0x00,
            0xC3,
            0x90, 0x90, 0x90, 0x90,
            // helper @ +0x14
            0x55,
            0x89, 0xE5,
            0x8B, 0x45, 0x08,
            0x03, 0x45, 0x0C,
            0xC1, 0xE0, 0x01,
            0xC9,
            0xC2, 0x08, 0x00,
        ];
        let res = translate_x86_block(code, 0x1000);
        assert_eq!(res.decoded, res.total);

        let mut pool = WxThunkPool::new();
        let entry = pool.alloc_wx_code(&res.code).expect("W^X alloc");
        let f: extern "C" fn(*mut X86GuestContext) = unsafe { std::mem::transmute(entry) };

        let mut guest_mem = vec![0u8; 4096];
        let mut ctx = X86GuestContext {
            guest_base: guest_mem.as_mut_ptr() as u64,
            host_import_trampoline: mock_win32_import as *const () as u64,
            ..Default::default()
        };
        ctx.regs[4] = 2048; // ESP = 2048
        f(&mut ctx);

        assert_eq!(ctx.regs[0], 1040); // ((13 + 7) << 1) + 1000
        assert_eq!(ctx.regs[4], 2048); // stdcall `ret 8` restored ESP cleanly!
        assert_eq!(ctx.exited, 1);
    }
}
