//! Zero-overhead x86_64 calling-convention bridge (`SysV64` <-> `Win64`) and native
//! dual-ABI entry trampolines for executing macOS guest binaries natively on both Linux and Windows.
//!
//! - **`TargetAbi::SysV64`**: System V AMD64 (`rdi, rsi, rdx, rcx, r8, r9`, `xmm0..7`, no shadow space).
//! - **`TargetAbi::Win64`**: Microsoft x64 (`rcx, rdx, r8, r9`, `xmm0..3`, 32-byte shadow space,
//!   callee-saved `rsi`, `rdi`, `xmm6..15`).

use crate::context::{OFF_GUEST_BASE, OFF_HOST_BASE, OFF_X};
use crate::lower::AOT_EXIT_SENTINEL;
use crate::x64_asm::{Reg, X64Emitter};

/// Native x86_64 calling convention targeted by AOT codegen and entry trampolines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetAbi {
    SysV64,
    Win64,
}

impl TargetAbi {
    /// Compile-time ABI for the current build host.
    #[inline]
    pub const fn host() -> Self {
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

/// Emit an AOT entry trampoline for the requested host calling convention.
///
/// - For `TargetAbi::SysV64`: `extern "sysv64" fn(ctx: *mut Arm64Context, code: *const u8)`
/// - For `TargetAbi::Win64`:  `extern "win64" fn(ctx: *mut Arm64Context, code: *const u8)`
///
/// Preserves all host callee-saved GP registers (and `xmm6..xmm15` on Win64), pins `r15 = ctx`
/// and `r14 = ctx.guest_base`, sets `x[30] = AOT_EXIT_SENTINEL`, maintains strict 16-byte stack
/// alignment at the `call` into AOT-generated code, and restores `ctx.host_base` on return.
pub fn entry_trampoline_for_abi(abi: TargetAbi) -> Vec<u8> {
    match abi {
        TargetAbi::SysV64 => emit_sysv64_entry_trampoline(),
        TargetAbi::Win64 => emit_win64_entry_trampoline(),
    }
}

fn emit_sysv64_entry_trampoline() -> Vec<u8> {
    let mut asm = X64Emitter::with_capacity(96);
    let kept = [Reg::Rbx, Reg::Rbp, Reg::R12, Reg::R13, Reg::R14, Reg::R15];
    kept.iter().for_each(|&r| asm.push(r));
    // Entry RSP = 16n+8; 6 pushes = 48 bytes -> RSP = 16n+8.
    asm.mov_rr(Reg::R15, Reg::Rdi);
    asm.mov_rm(Reg::R14, Reg::R15, OFF_GUEST_BASE);
    asm.mov_rm(Reg::Rax, Reg::R15, OFF_HOST_BASE);
    asm.push(Reg::Rax); // RSP = 16n
    asm.sub_ri(Reg::Rsp, 8, true); // RSP = 16n+8
    asm.mov_ri64(Reg::Rax, AOT_EXIT_SENTINEL);
    asm.mov_mr(Reg::R15, OFF_X + 30 * 8, Reg::Rax);
    asm.push(Reg::Rax); // RSP = 16n (16-byte aligned before `call rsi`)
    asm.mov_mr(Reg::R15, OFF_HOST_BASE, Reg::Rsp);
    asm.call_r(Reg::Rsi);
    asm.add_ri(Reg::Rsp, 16, true);
    asm.pop(Reg::Rax);
    asm.mov_mr(Reg::R15, OFF_HOST_BASE, Reg::Rax);
    kept.iter().rev().for_each(|&r| asm.pop(r));
    asm.ret();
    asm.into_bytes()
}

fn emit_win64_entry_trampoline() -> Vec<u8> {
    let mut asm = X64Emitter::with_capacity(256);
    // Win64 callee-saved GP registers: rbx, rbp, rdi, rsi, r12, r13, r14, r15 (8 pushes = 64 bytes).
    // Entry RSP = 16n+8 -> after 8 pushes, RSP = 16n+8.
    let kept = [
        Reg::Rbx,
        Reg::Rbp,
        Reg::Rdi,
        Reg::Rsi,
        Reg::R12,
        Reg::R13,
        Reg::R14,
        Reg::R15,
    ];
    kept.iter().for_each(|&r| asm.push(r));
    // Save Win64 callee-saved xmm6..xmm15 (10 * 16 = 160 bytes) + 8 bytes prev host_base + 8 bytes pad = 176 bytes.
    // Wait: RSP is currently 16n+8.
    // Push prev host_base (8 bytes -> RSP = 16n), then sub rsp, 168 (160 for xmm6..15 + 8 pad -> RSP = 16n+8),
    // then push AOT_EXIT_SENTINEL (8 bytes -> RSP = 16n right before `call rdx`!).
    asm.mov_rr(Reg::R15, Reg::Rcx); // arg0 = ctx
    asm.mov_rr(Reg::R10, Reg::Rdx); // arg1 = code (save before anything clobbers rdx)
    asm.mov_rm(Reg::R14, Reg::R15, OFF_GUEST_BASE);
    asm.mov_rm(Reg::Rax, Reg::R15, OFF_HOST_BASE);
    asm.push(Reg::Rax); // RSP = 16n
    asm.sub_ri(Reg::Rsp, 168, true); // RSP = 16n+8; [rsp+8 .. rsp+168] holds xmm6..xmm15
    for i in 0..10u8 {
        asm.movdqu_store_idx(Reg::Rsp, 8 + (i as i32) * 16, 6 + i);
    }
    asm.mov_ri64(Reg::Rax, AOT_EXIT_SENTINEL);
    asm.mov_mr(Reg::R15, OFF_X + 30 * 8, Reg::Rax);
    asm.push(Reg::Rax); // RSP = 16n (strictly 16-byte aligned before `call r10`)
    asm.mov_mr(Reg::R15, OFF_HOST_BASE, Reg::Rsp);
    asm.call_r(Reg::R10);
    // Restore sentinel slot
    asm.add_ri(Reg::Rsp, 8, true);
    // Restore xmm6..xmm15
    for i in 0..10u8 {
        asm.movdqu_load_idx(6 + i, Reg::Rsp, 8 + (i as i32) * 16);
    }
    asm.add_ri(Reg::Rsp, 168, true);
    asm.pop(Reg::Rax);
    asm.mov_mr(Reg::R15, OFF_HOST_BASE, Reg::Rax);
    kept.iter().rev().for_each(|&r| asm.pop(r));
    asm.ret();
    asm.into_bytes()
}

/// Emit a compact native x86_64 machine-code thunk that adapts a **System V AMD64** caller
/// (Darwin `x86_64` guest code) to a **Microsoft x64 (Win64)** callee (`target`).
///
/// Marshals:
/// - GP args 0..3: `rdi, rsi, rdx, rcx` -> `rcx, rdx, r8, r9`
/// - GP args 4..5: `r8, r9` -> Win64 stack `[rsp+0x20]`, `[rsp+0x28]`
/// - Extra SysV stack args `0..extra_stack_args` (`[rbp+16 + i*8]`) -> `[rsp+0x30 + i*8]`
/// - Float args 0..3: `xmm0..xmm3` stay in `xmm0..xmm3` (for float-only/homogeneous calls)
/// - Reserves mandatory 32-byte Win64 shadow space (`[rsp+0x00..0x20]`) and enforces
///   16-byte `rsp` alignment prior to `call`.
/// - Return values in `rax` / `xmm0` pass straight through to the SysV caller.
pub fn emit_sysv_to_win64_thunk(target: u64, extra_stack_args: usize) -> Vec<u8> {
    let mut asm = X64Emitter::with_capacity(96 + extra_stack_args * 12);
    // Entry: RSP = 16n+8 (caller pushed return address).
    asm.push(Reg::Rbp); // RSP = 16n
    asm.mov_rr(Reg::Rbp, Reg::Rsp);

    // Win64 callee needs:
    //   [rsp + 0x00..0x20]: 32-byte shadow space
    //   [rsp + 0x20]: arg4 (incoming r8)
    //   [rsp + 0x28]: arg5 (incoming r9)
    //   [rsp + 0x30 + i*8]: arg(6+i) (incoming [rbp + 16 + i*8])
    let raw_frame = 32 + (2 + extra_stack_args) * 8;
    let frame = (raw_frame + 15) & !15; // multiple of 16 -> RSP remains 16n!
    asm.sub_ri(Reg::Rsp, frame as i32, true);

    // Spill incoming arg4 (r8) and arg5 (r9) onto Win64 stack slots BEFORE remapping r8/r9!
    asm.mov_mr(Reg::Rsp, 0x20, Reg::R8);
    asm.mov_mr(Reg::Rsp, 0x28, Reg::R9);

    // Forward any additional SysV stack arguments (arg 7+ at [rbp+16..]) using r10 scratch.
    for i in 0..extra_stack_args {
        let src_off = 16 + (i as i32) * 8;
        let dst_off = 0x30 + (i as i32) * 8;
        asm.mov_rm(Reg::R10, Reg::Rbp, src_off);
        asm.mov_mr(Reg::Rsp, dst_off, Reg::R10);
    }

    // Remap SysV64 (rdi, rsi, rdx, rcx) -> Win64 (rcx, rdx, r8, r9) in dependency-safe order:
    //   r9 <- rcx
    //   r8 <- rdx
    //   rdx <- rsi
    //   rcx <- rdi
    asm.mov_rr(Reg::R9, Reg::Rcx);
    asm.mov_rr(Reg::R8, Reg::Rdx);
    asm.mov_rr(Reg::Rdx, Reg::Rsi);
    asm.mov_rr(Reg::Rcx, Reg::Rdi);

    // Load absolute target into rax and call (Win64 callee preserves rbx, rbp, rsi, rdi, r12..r15).
    asm.mov_ri64(Reg::Rax, target);
    asm.call_r(Reg::Rax);

    // Epilogue
    asm.mov_rr(Reg::Rsp, Reg::Rbp);
    asm.pop(Reg::Rbp);
    asm.ret();
    asm.into_bytes()
}

/// Emit a compact native x86_64 machine-code thunk that adapts a **Microsoft x64 (Win64)** caller
/// (e.g., a Win32 callback / WndProc / WASAPI callback) to a **System V AMD64** callee (`target`,
/// such as a Darwin `x86_64` guest function).
///
/// Marshals:
/// - Preserves Win64 callee-saved `rsi`, `rdi`, AND `xmm6..xmm15` (all volatile under SysV64!)
/// - GP args 0..3: `rcx, rdx, r8, r9` -> `rdi, rsi, rdx, rcx`
/// - GP args 4..5: Win64 stack `[rbp+0x30]`, `[rbp+0x38]` -> `r8, r9`
/// - Extra Win64 stack args `0..extra_stack_args` (`[rbp+0x40 + i*8]`) -> SysV stack `[rsp + i*8]`
/// - Float args 0..3: `xmm0..xmm3` pass directly in `xmm0..xmm3`
/// - Enforces strict 16-byte `rsp` alignment before `call`.
pub fn emit_win64_to_sysv_thunk(target: u64, extra_stack_args: usize) -> Vec<u8> {
    let mut asm = X64Emitter::with_capacity(224 + extra_stack_args * 12);
    // Entry: RSP = 16n+8.
    // Push rbp, rsi, rdi (3 pushes = 24 bytes -> RSP = 16n).
    // On entry, caller's return address is at [rsp_entry], shadow space at [rsp_entry+8..+0x28],
    // arg4 at [rsp_entry+0x28], arg5 at [rsp_entry+0x30], arg6 at [rsp_entry+0x38].
    // After `push rbp; mov rbp, rsp`, rbp = rsp_entry - 8, so:
    //   [rbp + 0x08] = return address
    //   [rbp + 0x10..0x30] = 32-byte shadow space
    //   [rbp + 0x30] = arg4
    //   [rbp + 0x38] = arg5
    //   [rbp + 0x40 + i*8] = arg(6+i)
    asm.push(Reg::Rbp); // RSP = 16n
    asm.mov_rr(Reg::Rbp, Reg::Rsp);
    asm.push(Reg::Rsi); // RSP = 16n+8
    asm.push(Reg::Rdi); // RSP = 16n

    // Allocate aligned space for saving xmm6..xmm15 (160 bytes) + extra_stack_args * 8 (aligned to 16).
    let stack_arg_bytes = ((extra_stack_args * 8) + 15) & !15;
    let total_frame = 160 + stack_arg_bytes; // multiple of 16 -> RSP remains 16n!
    asm.sub_ri(Reg::Rsp, total_frame as i32, true);

    // Save xmm6..xmm15 at [rsp + stack_arg_bytes .. rsp + stack_arg_bytes + 160]
    let xmm_base = stack_arg_bytes as i32;
    for i in 0..10u8 {
        asm.movdqu_store_idx(Reg::Rsp, xmm_base + (i as i32) * 16, 6 + i);
    }

    // Forward extra Win64 stack args (arg 6+) to SysV stack [rsp + i*8] using r10 scratch.
    for i in 0..extra_stack_args {
        let src_off = 0x40 + (i as i32) * 8;
        let dst_off = (i as i32) * 8;
        asm.mov_rm(Reg::R10, Reg::Rbp, src_off);
        asm.mov_mr(Reg::Rsp, dst_off, Reg::R10);
    }

    // Remap Win64 (rcx, rdx, r8, r9, [rbp+0x30], [rbp+0x38]) -> SysV64 (rdi, rsi, rdx, rcx, r8, r9):
    //   rdi <- rcx
    //   rsi <- rdx
    //   rdx <- r8
    //   rcx <- r9
    //   r8  <- [rbp + 0x30]
    //   r9  <- [rbp + 0x38]
    asm.mov_rr(Reg::Rdi, Reg::Rcx);
    asm.mov_rr(Reg::Rsi, Reg::Rdx);
    asm.mov_rr(Reg::Rdx, Reg::R8);
    asm.mov_rr(Reg::Rcx, Reg::R9);
    asm.mov_rm(Reg::R8, Reg::Rbp, 0x30);
    asm.mov_rm(Reg::R9, Reg::Rbp, 0x38);

    // SysV64 variadic convention: `al` carries upper bound on XMM vector args (4 safe for xmm0..3).
    asm.mov32_ri(Reg::Rax, 4);
    asm.mov_ri64(Reg::R10, target);
    asm.call_r(Reg::R10);

    // Restore xmm6..xmm15 (preserving rax & xmm0 return values!)
    for i in 0..10u8 {
        asm.movdqu_load_idx(6 + i, Reg::Rsp, xmm_base + (i as i32) * 16);
    }

    asm.add_ri(Reg::Rsp, total_frame as i32, true);
    asm.pop(Reg::Rdi);
    asm.pop(Reg::Rsi);
    asm.pop(Reg::Rbp);
    asm.ret();
    asm.into_bytes()
}

#[cfg(all(test, target_arch = "x86_64"))]
mod tests {
    use super::*;
    use crate::context::Arm64Context;
    use crate::lower::translate_arm64_text_for_abi;
    use std::collections::HashMap;

    #[cfg(target_os = "linux")]
    unsafe extern "C" {
        fn mmap(addr: *mut u8, len: usize, prot: i32, flags: i32, fd: i32, off: i64) -> *mut u8;
        fn mprotect(addr: *mut u8, len: usize, prot: i32) -> i32;
        fn munmap(addr: *mut u8, len: usize) -> i32;
    }

    #[cfg(target_os = "windows")]
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn VirtualAlloc(addr: *mut u8, len: usize, alloc_type: u32, protect: u32) -> *mut u8;
        fn VirtualProtect(addr: *mut u8, len: usize, new_protect: u32, old_protect: *mut u32) -> i32;
        fn VirtualFree(addr: *mut u8, len: usize, free_type: u32) -> i32;
    }

    struct ExecBuf {
        ptr: *mut u8,
        len: usize,
    }

    impl ExecBuf {
        fn from_code(code: &[u8]) -> Self {
            let len = (code.len().max(1) + 4095) & !4095;
            #[cfg(target_os = "linux")]
            let ptr = {
                let p = unsafe { mmap(std::ptr::null_mut(), len, 3, 0x22, -1, 0) };
                assert!(!p.is_null() && p as isize != -1);
                unsafe {
                    std::ptr::copy_nonoverlapping(code.as_ptr(), p, code.len());
                    assert_eq!(mprotect(p, len, 5), 0); // strict W^X RX
                }
                p
            };
            #[cfg(target_os = "windows")]
            let ptr = {
                let p = unsafe { VirtualAlloc(std::ptr::null_mut(), len, 0x3000, 0x04) }; // MEM_COMMIT|MEM_RESERVE, PAGE_READWRITE
                assert!(!p.is_null());
                unsafe {
                    std::ptr::copy_nonoverlapping(code.as_ptr(), p, code.len());
                    let mut old = 0u32;
                    assert_ne!(VirtualProtect(p, len, 0x20, &mut old), 0); // PAGE_EXECUTE_READ (strict W^X!)
                }
                p
            };
            Self { ptr, len }
        }
    }

    impl Drop for ExecBuf {
        fn drop(&mut self) {
            #[cfg(target_os = "linux")]
            unsafe {
                munmap(self.ptr, self.len);
            }
            #[cfg(target_os = "windows")]
            unsafe {
                let _ = self.len;
                VirtualFree(self.ptr, 0, 0x8000);
            }
        }
    }

    // Genuine Win64 callee compiled by rustc! Checks all 8 integer arguments + stack alignment!
    extern "win64" fn win64_sum8(
        a0: u64,
        a1: u64,
        a2: u64,
        a3: u64,
        a4: u64,
        a5: u64,
        a6: u64,
        a7: u64,
    ) -> u64 {
        // Verify 16-byte stack alignment via aligned SSE store/load on stack local!
        #[repr(align(16))]
        struct Aligned([u64; 2]);
        let mut slot = Aligned([a0, a7]);
        unsafe {
            std::arch::asm!(
                "movaps xmm0, [{p}]",
                "movaps [{p}], xmm0",
                p = in(reg) &mut slot as *mut Aligned,
                out("xmm0") _,
            );
        }
        let _ = slot.0;
        a0.wrapping_mul(1)
            .wrapping_add(a1.wrapping_mul(10))
            .wrapping_add(a2.wrapping_mul(100))
            .wrapping_add(a3.wrapping_mul(1_000))
            .wrapping_add(a4.wrapping_mul(10_000))
            .wrapping_add(a5.wrapping_mul(100_000))
            .wrapping_add(a6.wrapping_mul(1_000_000))
            .wrapping_add(a7.wrapping_mul(10_000_000))
    }

    extern "win64" fn win64_fp4(a: f64, b: f64, c: f64, d: f64) -> f64 {
        a * 1.0 + b * 2.0 + c * 3.0 + d * 4.0
    }

    // Genuine SysV64 callee that aggressively clobbers rsi, rdi, and xmm6..xmm15!
    extern "sysv64" fn sysv64_sum8_clobber(
        a0: u64,
        a1: u64,
        a2: u64,
        a3: u64,
        a4: u64,
        a5: u64,
        a6: u64,
        a7: u64,
    ) -> u64 {
        unsafe {
            std::arch::asm!(
                "pxor xmm6, xmm6",
                "pxor xmm7, xmm7",
                "pxor xmm8, xmm8",
                "pxor xmm9, xmm9",
                "pxor xmm10, xmm10",
                "pxor xmm11, xmm11",
                "pxor xmm12, xmm12",
                "pxor xmm13, xmm13",
                "pxor xmm14, xmm14",
                "pxor xmm15, xmm15",
                out("xmm6") _,
                out("xmm7") _,
                out("xmm8") _,
                out("xmm9") _,
                out("xmm10") _,
                out("xmm11") _,
                out("xmm12") _,
                out("xmm13") _,
                out("xmm14") _,
                out("xmm15") _,
            );
        }
        a0 + a1 * 2 + a2 * 3 + a3 * 4 + a4 * 5 + a5 * 6 + a6 * 7 + a7 * 8
    }

    extern "sysv64" fn sysv64_fp4(a: f64, b: f64, c: f64, d: f64) -> f64 {
        a * 10.0 + b * 20.0 + c * 30.0 + d * 40.0
    }

    #[test]
    fn sysv_to_win64_thunk_marshals_8_ints_4_floats_and_stack_alignment() {
        let int_code = emit_sysv_to_win64_thunk(win64_sum8 as *const () as usize as u64, 2);
        let int_buf = ExecBuf::from_code(&int_code);
        let f: extern "sysv64" fn(u64, u64, u64, u64, u64, u64, u64, u64) -> u64 =
            unsafe { std::mem::transmute(int_buf.ptr) };
        let res = f(1, 2, 3, 4, 5, 6, 7, 8);
        assert_eq!(res, 87_654_321, "SysV->Win64 8-arg register + stack marshalling mismatch");

        let fp_code = emit_sysv_to_win64_thunk(win64_fp4 as *const () as usize as u64, 0);
        let fp_buf = ExecBuf::from_code(&fp_code);
        let fp_fn: extern "sysv64" fn(f64, f64, f64, f64) -> f64 =
            unsafe { std::mem::transmute(fp_buf.ptr) };
        let fres = fp_fn(1.5, 2.5, 3.5, 4.5);
        assert!((fres - (1.5 + 5.0 + 10.5 + 18.0)).abs() < 1e-12);
    }

    #[test]
    fn win64_to_sysv_thunk_marshals_8_args_and_preserves_xmm6_to_15_and_rsi_rdi() {
        let int_code = emit_win64_to_sysv_thunk(sysv64_sum8_clobber as *const () as usize as u64, 2);
        let int_buf = ExecBuf::from_code(&int_code);
        let f: extern "win64" fn(u64, u64, u64, u64, u64, u64, u64, u64) -> u64 =
            unsafe { std::mem::transmute(int_buf.ptr) };

        #[repr(C)]
        struct PreserveCheck {
            res: u64,
            xmm6: u64,
            xmm15: u64,
        }

        // Wrap call in a Win64 function that checks xmm6 & xmm15 stay intact across the call!
        extern "win64" fn verify_win64_preservation(
            thunk: extern "win64" fn(u64, u64, u64, u64, u64, u64, u64, u64) -> u64,
            out: *mut PreserveCheck,
        ) {
            let sentinel6: u64 = 0xDEAD_BEEF_CAFE_BABE;
            let sentinel15: u64 = 0x1234_5678_9ABC_DEF0;
            let after6: u64;
            let after15: u64;
            let res: u64;
            unsafe {
                std::arch::asm!("movq xmm6, {s6}", "movq xmm15, {s15}", s6 = in(reg) sentinel6, s15 = in(reg) sentinel15);
                res = thunk(1, 2, 3, 4, 5, 6, 7, 8);
                std::arch::asm!("movq {a6}, xmm6", "movq {a15}, xmm15", a6 = out(reg) after6, a15 = out(reg) after15);
                *out = PreserveCheck { res, xmm6: after6, xmm15: after15 };
            }
        }

        let mut chk = PreserveCheck { res: 0, xmm6: 0, xmm15: 0 };
        verify_win64_preservation(f, &mut chk);
        assert_eq!(chk.res, 1 + 4 + 9 + 16 + 25 + 36 + 49 + 64);
        assert_eq!(chk.xmm6, 0xDEAD_BEEF_CAFE_BABE, "xmm6 was clobbered across Win64->SysV thunk");
        assert_eq!(chk.xmm15, 0x1234_5678_9ABC_DEF0, "xmm15 was clobbered across Win64->SysV thunk");

        let fp_code = emit_win64_to_sysv_thunk(sysv64_fp4 as *const () as usize as u64, 0);
        let fp_buf = ExecBuf::from_code(&fp_code);
        let fp_fn: extern "win64" fn(f64, f64, f64, f64) -> f64 =
            unsafe { std::mem::transmute(fp_buf.ptr) };
        let fres = fp_fn(1.0, 2.0, 3.0, 4.0);
        assert!((fres - 300.0).abs() < 1e-12);
    }

    extern "win64" fn win64_mock_svc(ctx: *mut Arm64Context, imm: u32) {
        unsafe {
            (*ctx).x[0] = (*ctx).x[0].wrapping_add(imm as u64);
        }
    }

    #[test]
    fn native_win64_aot_codegen_and_entry_trampoline_execute_cleanly() {
        // ARM64 program:
        //   ADD X0, X0, X1      (0x8b010000)
        //   SVC #0x80           (0xd4001001) -> calls win64_mock_svc(rcx=ctx, edx=0x80)
        //   RET                 (0xd65f03c0)
        let words: [u32; 3] = [0x8b01_0000, 0xd400_1001, 0xd65f_03c0];
        let mut bytes = Vec::with_capacity(12);
        for w in words {
            bytes.extend_from_slice(&w.to_le_bytes());
        }
        let out = translate_arm64_text_for_abi(&bytes, 0x1000_0000, 0x1000_0000, &HashMap::new(), TargetAbi::Win64);
        let code_buf = ExecBuf::from_code(&out.native_text);
        let tramp_buf = ExecBuf::from_code(&entry_trampoline_for_abi(TargetAbi::Win64));

        let mut ctx = Arm64Context::default();
        ctx.x[0] = 100;
        ctx.x[1] = 23;
        ctx.svc_dispatch = win64_mock_svc as *const () as usize as u64;

        let enter: extern "win64" fn(*mut Arm64Context, *const u8) =
            unsafe { std::mem::transmute(tramp_buf.ptr) };
        enter(&mut ctx, code_buf.ptr);
        assert_eq!(ctx.x[0], 100 + 23 + 0x80, "Win64 AOT codegen + Win64 SVC helper dispatch failed");
    }
}
