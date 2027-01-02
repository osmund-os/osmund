//! Authentic Microsoft x64 MSVC C++ Exception Handling (`__CxxFrameHandler3`,
//! `__CxxFrameHandler4`, and `_CxxThrowException`):
//! - RTTI `TypeDescriptor` name matching across `ThrowInfo` / `CatchableTypeArray`
//! - `UnwindMapEntry` RAII destructor invocation in exact reverse state order
//! - `TryBlockMapEntry` + `HandlerType` catch matching (`catch(T&)`, `catch(T)`, `catch(...)`)
//! - Compressed FH4 (`__CxxFrameHandler4`) variable-length integer decoding
//! - Thread-local active exception tracking for `throw;` rethrows.

#![allow(non_snake_case, non_camel_case_types)]

use crate::seh::{
    self, DispatcherContext, ExceptionRecord, Win64Context, DISPOSITION_CONTINUE_EXECUTION,
    DISPOSITION_CONTINUE_SEARCH, EXCEPTION_UNWIND_MASK,
};
use std::cell::RefCell;

pub const EH_EXCEPTION_NUMBER: u32 = 0xE06D_7363; // 'msc' | 0xE0000000
pub const EH_MAGIC_NUMBER1: u64 = 0x1993_0520;
const EXCEPTION_NONCONTINUABLE: u32 = 0x01;

#[derive(Clone, Copy, Default)]
struct ActiveCxxException {
    obj: usize,
    throw_info: usize,
    throw_image_base: u64,
}

thread_local! {
    static CURRENT_CXX_EXCEPTION: RefCell<Option<ActiveCxxException>> = const { RefCell::new(None) };
}

// ---------- MSVC x64 FH3 Structures ----------

#[repr(C)]
#[derive(Clone, Copy)]
struct FuncInfo3 {
    magic_number: u32,
    max_state: i32,
    disp_unwind_map: u32,
    n_try_blocks: u32,
    disp_try_block_map: u32,
    n_ip_map_entries: u32,
    disp_ip_to_state_map: u32,
    disp_unwind_help: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct UnwindMapEntry3 {
    to_state: i32,
    action_rva: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct TryBlockMapEntry3 {
    try_low: i32,
    try_high: i32,
    catch_high: i32,
    n_catches: i32,
    disp_handler_array: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct HandlerType3 {
    adjectives: u32,
    disp_type: u32,
    disp_catch_obj: i32,
    disp_of_handler: u32,
    disp_frame: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct IpToStateEntry3 {
    ip_rva: u32,
    state: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct ThrowInfo {
    attributes: u32,
    pmfn_unwind: u32,
    p_forward_compat: u32,
    p_catchable_type_array: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CatchableType {
    properties: u32,
    p_type: u32,
    this_disp: [i32; 3],
    size_or_offset: i32,
    copy_fn: u32,
}

unsafe fn read_cstr_at(addr: u64) -> Option<String> {
    if addr < 0x10000 {
        return None;
    }
    let p = addr as *const u8;
    let mut len = 0usize;
    while len < 512 {
        let b = unsafe { *p.add(len) };
        if b == 0 {
            break;
        }
        len += 1;
    }
    let bytes = unsafe { std::slice::from_raw_parts(p, len) };
    Some(String::from_utf8_lossy(bytes).into_owned())
}

/// Reads the decorated RTTI name string at `TypeDescriptor + 16` (`pVFTable` + `spare` = 16 bytes on x64).
unsafe fn read_type_descriptor_name(image_base: u64, td_rva: u32) -> Option<String> {
    if td_rva == 0 {
        return None;
    }
    unsafe { read_cstr_at(image_base.wrapping_add(td_rva as u64).wrapping_add(16)) }
}

/// Checks whether a thrown C++ object (`ThrowInfo`) matches a `HandlerType`'s `TypeDescriptor`
/// (or matches unconditionally for `catch(...)` when `handler_td_rva == 0`).
/// Returns `Some(catchable_size_or_0)` if matched.
unsafe fn match_rtti_type(
    handler_base: u64,
    handler_td_rva: u32,
    throw_base: u64,
    throw_info_addr: u64,
) -> Option<(i32, i32)> {
    if handler_td_rva == 0 {
        // `catch (...)` matches everything
        return Some((0, 0));
    }
    if throw_info_addr < 0x10000 {
        return None;
    }
    let handler_name = unsafe { read_type_descriptor_name(handler_base, handler_td_rva)? };
    let ti = unsafe { (throw_info_addr as *const ThrowInfo).read_unaligned() };
    if ti.p_catchable_type_array == 0 {
        return None;
    }
    let cta_va = throw_base.wrapping_add(ti.p_catchable_type_array as u64);
    if cta_va < 0x10000 {
        return None;
    }
    let n_types = unsafe { (cta_va as *const i32).read_unaligned() }.clamp(0, 64) as usize;
    let rvas_ptr = (cta_va + 4) as *const u32;
    for i in 0..n_types {
        let ct_rva = unsafe { rvas_ptr.add(i).read_unaligned() };
        if ct_rva == 0 {
            continue;
        }
        let ct = unsafe { (throw_base.wrapping_add(ct_rva as u64) as *const CatchableType).read_unaligned() };
        if let Some(thrown_name) = unsafe { read_type_descriptor_name(throw_base, ct.p_type) } {
            if thrown_name == handler_name {
                return Some((ct.size_or_offset, ct.this_disp[0]));
            }
        }
    }
    None
}

fn lookup_fh3_state(image_base: u64, fi: &FuncInfo3, control_rva: u32) -> i32 {
    if fi.n_ip_map_entries == 0 || fi.disp_ip_to_state_map == 0 {
        return -1;
    }
    let entries = image_base.wrapping_add(fi.disp_ip_to_state_map as u64) as *const IpToStateEntry3;
    let mut state = -1i32;
    for i in 0..(fi.n_ip_map_entries.min(4096) as usize) {
        let e = unsafe { entries.add(i).read_unaligned() };
        if e.ip_rva <= control_rva {
            state = e.state;
        } else {
            break;
        }
    }
    state
}

fn unwind_fh3_states(image_base: u64, fi: &FuncInfo3, establisher_frame: u64, mut cur_state: i32, target_state: i32) {
    if fi.disp_unwind_map == 0 || fi.max_state <= 0 {
        return;
    }
    let map = image_base.wrapping_add(fi.disp_unwind_map as u64) as *const UnwindMapEntry3;
    let mut guard = 0usize;
    while cur_state > target_state && cur_state >= 0 && cur_state < fi.max_state && guard < 1024 {
        let entry = unsafe { map.add(cur_state as usize).read_unaligned() };
        cur_state = entry.to_state;
        if entry.action_rva != 0 {
            let funclet_va = image_base.wrapping_add(entry.action_rva as u64) as usize;
            crate::win_fn_alias!(type UnwindFuncletFn = fn(u64, u64););
            let f: UnwindFuncletFn = unsafe { std::mem::transmute(funclet_va) };
            f(0, establisher_frame);
        }
        guard += 1;
    }
}

/// Writes the caught C++ object (reference/pointer or by-value copy) into the catch frame slot.
unsafe fn bind_catch_object(
    establisher_frame: u64,
    disp_catch_obj: i32,
    adjectives: u32,
    obj_addr: u64,
    size_bytes: i32,
    this_disp: i32,
) {
    if disp_catch_obj == 0 || obj_addr == 0 || establisher_frame < 0x10000 {
        return;
    }
    let slot_addr = (establisher_frame as i64).wrapping_add(disp_catch_obj as i64) as u64;
    if slot_addr < 0x10000 {
        return;
    }
    let adjusted_obj = (obj_addr as i64).wrapping_add(this_disp as i64) as u64;
    // HT_IsReference (0x08) or pointer catch (size_bytes <= 0): store pointer to object
    if (adjectives & 0x08) != 0 || size_bytes <= 0 {
        unsafe { (slot_addr as *mut u64).write_unaligned(adjusted_obj) };
    } else {
        let n = (size_bytes as usize).min(4096);
        unsafe { std::ptr::copy_nonoverlapping(adjusted_obj as *const u8, slot_addr as *mut u8, n) };
    }
}

/// Authentic MSVC x64 `__CxxFrameHandler3` personality routine.
#[cfg(target_arch = "x86_64")]
pub extern "win64" fn cxx_frame_handler3(
    exception_record: *mut ExceptionRecord,
    establisher_frame: u64,
    context_record: *mut Win64Context,
    dispatcher_ctx: *mut DispatcherContext,
) -> i32 {
    cxx_frame_handler3_impl(exception_record, establisher_frame, context_record, dispatcher_ctx)
}

#[cfg(not(target_arch = "x86_64"))]
pub extern "C" fn cxx_frame_handler3(
    exception_record: *mut ExceptionRecord,
    establisher_frame: u64,
    context_record: *mut Win64Context,
    dispatcher_ctx: *mut DispatcherContext,
) -> i32 {
    cxx_frame_handler3_impl(exception_record, establisher_frame, context_record, dispatcher_ctx)
}

fn cxx_frame_handler3_impl(
    exception_record: *mut ExceptionRecord,
    establisher_frame: u64,
    context_record: *mut Win64Context,
    dispatcher_ctx: *mut DispatcherContext,
) -> i32 {
    if exception_record.is_null() || dispatcher_ctx.is_null() {
        return DISPOSITION_CONTINUE_SEARCH;
    }
    let rec = unsafe { &*exception_record };
    let disp = unsafe { &mut *dispatcher_ctx };
    if disp.handler_data.is_null() || disp.image_base == 0 {
        return DISPOSITION_CONTINUE_SEARCH;
    }
    let image_base = disp.image_base;
    let func_info_rva = unsafe { (disp.handler_data as *const u32).read_unaligned() };
    if func_info_rva == 0 {
        return DISPOSITION_CONTINUE_SEARCH;
    }
    let fi = unsafe { (image_base.wrapping_add(func_info_rva as u64) as *const FuncInfo3).read_unaligned() };
    if (fi.magic_number & 0x1FFF_FFFF) < 0x1993_0520 {
        return DISPOSITION_CONTINUE_SEARCH;
    }
    let control_rva = disp.control_pc.saturating_sub(image_base) as u32;
    let cur_state = lookup_fh3_state(image_base, &fi, control_rva);

    // Phase 2: Stack Unwind -> invoke RAII object destructors in reverse state order
    if (rec.exception_flags & EXCEPTION_UNWIND_MASK) != 0 {
        if (rec.exception_flags & seh::EXCEPTION_TARGET_UNWIND) != 0 && disp.target_ip == 0 {
            // Target frame partial unwind (`cur_state` -> `try_low - 1`) is performed directly
            // by the catching Phase-1 `cxx_frame_handler3` which knows the exact `try_low` state.
            return DISPOSITION_CONTINUE_SEARCH;
        }
        let target_state = if (rec.exception_flags & seh::EXCEPTION_TARGET_UNWIND) != 0 && disp.target_ip != 0 {
            let target_rva = disp.target_ip.saturating_sub(image_base) as u32;
            lookup_fh3_state(image_base, &fi, target_rva)
        } else {
            -1
        };
        unwind_fh3_states(image_base, &fi, establisher_frame, cur_state, target_state);
        return DISPOSITION_CONTINUE_SEARCH;
    }

    // Phase 1: Exception Search (only match MSVC C++ exceptions 0xE06D7363)
    if rec.exception_code != EH_EXCEPTION_NUMBER || rec.number_parameters < 3 {
        return DISPOSITION_CONTINUE_SEARCH;
    }
    let thrown_obj = rec.exception_information[1];
    let throw_info = rec.exception_information[2];
    let throw_base = if rec.number_parameters >= 4 && rec.exception_information[3] != 0 {
        rec.exception_information[3]
    } else {
        image_base
    };

    if fi.n_try_blocks == 0 || fi.disp_try_block_map == 0 {
        return DISPOSITION_CONTINUE_SEARCH;
    }
    let try_blocks = image_base.wrapping_add(fi.disp_try_block_map as u64) as *const TryBlockMapEntry3;
    for tb_i in 0..(fi.n_try_blocks.min(256) as usize) {
        let tb = unsafe { try_blocks.add(tb_i).read_unaligned() };
        if cur_state < tb.try_low || cur_state > tb.try_high {
            continue;
        }
        if tb.n_catches <= 0 || tb.disp_handler_array == 0 {
            continue;
        }
        let handlers = image_base.wrapping_add(tb.disp_handler_array as u64) as *const HandlerType3;
        for h_i in 0..(tb.n_catches.min(64) as usize) {
            let h = unsafe { handlers.add(h_i).read_unaligned() };
            let matched = unsafe { match_rtti_type(image_base, h.disp_type, throw_base, throw_info) };
            if let Some((size_bytes, this_disp)) = matched {
                // 1. Unwind all inner frames (running their RAII destructors & __finally blocks)
                if !context_record.is_null() {
                    let ctx = unsafe { &mut *context_record };
                    seh::unwind_ex_walk(
                        establisher_frame,
                        0,
                        exception_record,
                        0,
                        ctx,
                        disp.history_table,
                    );
                }
                // 2. Unwind locals inside this function's try block down to `try_low - 1`
                unwind_fh3_states(image_base, &fi, establisher_frame, cur_state, tb.try_low - 1);

                // 3. Bind the caught C++ object into the handler's frame slot
                unsafe {
                    bind_catch_object(
                        establisher_frame,
                        h.disp_catch_obj,
                        h.adjectives,
                        thrown_obj,
                        size_bytes,
                        this_disp,
                    );
                }

                // 4. Invoke the catch funclet -> returns continuation RIP!
                if h.disp_of_handler != 0 {
                    let catch_va = image_base.wrapping_add(h.disp_of_handler as u64) as usize;
                    crate::win_fn_alias!(type CatchFuncletFn = fn(u64, u64) -> u64;);
                    let f: CatchFuncletFn = unsafe { std::mem::transmute(catch_va) };
                    let cont_ip = f(0, establisher_frame);
                    if !context_record.is_null() && cont_ip != 0 {
                        let ctx = unsafe { &mut *context_record };
                        ctx.rip = cont_ip;
                        ctx.rax = 0;
                        return DISPOSITION_CONTINUE_EXECUTION;
                    }
                }
            }
        }
    }

    DISPOSITION_CONTINUE_SEARCH
}

// ---------- MSVC x64 FH4 (`__CxxFrameHandler4`) Compressed Integer & Unwind Support ----------

/// Decodes Microsoft FH4's compressed unsigned 32-bit integer format (1..5 bytes).
pub fn read_fh4_uint(ptr: &mut *const u8) -> u32 {
    let b0 = unsafe { **ptr };
    let (val, adv) = if (b0 & 1) == 0 {
        ((b0 >> 1) as u32, 1usize)
    } else if (b0 & 3) == 1 {
        let w = unsafe { (*ptr as *const u16).read_unaligned() };
        ((w >> 2) as u32, 2usize)
    } else if (b0 & 7) == 3 {
        let b1 = unsafe { *ptr.add(1) } as u32;
        let b2 = unsafe { *ptr.add(2) } as u32;
        ((((b2 << 16) | (b1 << 8) | (b0 as u32)) >> 3), 3usize)
    } else if (b0 & 15) == 7 {
        let d = unsafe { (*ptr as *const u32).read_unaligned() };
        (d >> 4, 4usize)
    } else {
        let d = unsafe { (ptr.add(1) as *const u32).read_unaligned() };
        (d, 5usize)
    };
    unsafe { *ptr = ptr.add(adv) };
    val
}

/// Authentic MSVC x64 `__CxxFrameHandler4` personality routine supporting compressed FH4 tables.
#[cfg(target_arch = "x86_64")]
pub extern "win64" fn cxx_frame_handler4(
    exception_record: *mut ExceptionRecord,
    establisher_frame: u64,
    context_record: *mut Win64Context,
    dispatcher_ctx: *mut DispatcherContext,
) -> i32 {
    cxx_frame_handler4_impl(exception_record, establisher_frame, context_record, dispatcher_ctx)
}

#[cfg(not(target_arch = "x86_64"))]
pub extern "C" fn cxx_frame_handler4(
    exception_record: *mut ExceptionRecord,
    establisher_frame: u64,
    context_record: *mut Win64Context,
    dispatcher_ctx: *mut DispatcherContext,
) -> i32 {
    cxx_frame_handler4_impl(exception_record, establisher_frame, context_record, dispatcher_ctx)
}

fn cxx_frame_handler4_impl(
    exception_record: *mut ExceptionRecord,
    establisher_frame: u64,
    context_record: *mut Win64Context,
    dispatcher_ctx: *mut DispatcherContext,
) -> i32 {
    if exception_record.is_null() || dispatcher_ctx.is_null() {
        return DISPOSITION_CONTINUE_SEARCH;
    }
    let rec = unsafe { &*exception_record };
    let disp = unsafe { &mut *dispatcher_ctx };
    if disp.handler_data.is_null() || disp.image_base == 0 {
        return DISPOSITION_CONTINUE_SEARCH;
    }
    let image_base = disp.image_base;
    let fi4_rva = unsafe { (disp.handler_data as *const u32).read_unaligned() };
    if fi4_rva == 0 {
        return DISPOSITION_CONTINUE_SEARCH;
    }
    let mut p = image_base.wrapping_add(fi4_rva as u64) as *const u8;
    let header = unsafe { *p };
    unsafe { p = p.add(1) };

    // FH4 header bits: 0=isCatchFunclet, 1=isSeparated, 2=BBT, 3=UnwindMap, 4=TryBlockMap, 5=EHs
    let has_bbt = (header & 0x04) != 0;
    let has_unwind_map = (header & 0x08) != 0;
    let has_try_block_map = (header & 0x10) != 0;
    if has_bbt {
        let _ = read_fh4_uint(&mut p);
    }
    let unwind_map_rva = if has_unwind_map {
        let r = unsafe { (p as *const i32).read_unaligned() } as u32;
        unsafe { p = p.add(4) };
        r
    } else {
        0
    };
    let try_block_map_rva = if has_try_block_map {
        let r = unsafe { (p as *const i32).read_unaligned() } as u32;
        unsafe { p = p.add(4) };
        r
    } else {
        0
    };
    let ip2state_rva = unsafe { (p as *const i32).read_unaligned() } as u32;

    // Decode IP -> State table (delta-encoded RVAs relative to function begin_address)
    let fn_begin_rva = if !disp.function_entry.is_null() {
        unsafe { (*disp.function_entry).begin_address }
    } else {
        0
    };
    let control_rva = disp.control_pc.saturating_sub(image_base) as u32;
    let mut cur_state = -1i32;
    if ip2state_rva != 0 {
        let mut ip_p = image_base.wrapping_add(ip2state_rva as u64) as *const u8;
        let count = read_fh4_uint(&mut ip_p).min(4096);
        let mut prev_ip = fn_begin_rva;
        for _ in 0..count {
            let delta = read_fh4_uint(&mut ip_p);
            let encoded_state = read_fh4_uint(&mut ip_p);
            prev_ip = prev_ip.wrapping_add(delta);
            if prev_ip <= control_rva {
                cur_state = (encoded_state as i32) - 1;
            } else {
                break;
            }
        }
    }

    // Parse compressed UnwindMap4 entries: (next_offset, action_type, action_rva)
    let mut uw_entries: Vec<(i32, u32)> = Vec::new();
    if unwind_map_rva != 0 {
        let mut uwp = image_base.wrapping_add(unwind_map_rva as u64) as *const u8;
        let n = read_fh4_uint(&mut uwp).min(1024) as usize;
        for idx in 0..n {
            let next_and_type = read_fh4_uint(&mut uwp);
            let ty = next_and_type & 3;
            let next_off = (next_and_type >> 2) as i32;
            let to_state = (idx as i32) - next_off;
            let action_rva = match ty {
                0 => 0,
                1 | 2 => {
                    let r = unsafe { (uwp as *const i32).read_unaligned() } as u32;
                    unsafe { uwp = uwp.add(4) };
                    let _obj = read_fh4_uint(&mut uwp);
                    r
                }
                _ => {
                    let r = unsafe { (uwp as *const i32).read_unaligned() } as u32;
                    unsafe { uwp = uwp.add(4) };
                    r
                }
            };
            uw_entries.push((to_state, action_rva));
        }
    }

    if (rec.exception_flags & EXCEPTION_UNWIND_MASK) != 0 {
        if (rec.exception_flags & seh::EXCEPTION_TARGET_UNWIND) != 0 && disp.target_ip == 0 {
            return DISPOSITION_CONTINUE_SEARCH;
        }
        let mut st = cur_state;
        let mut guard = 0usize;
        while st >= 0 && (st as usize) < uw_entries.len() && guard < 1024 {
            let (to_state, action_rva) = uw_entries[st as usize];
            st = to_state;
            if action_rva != 0 {
                let va = image_base.wrapping_add(action_rva as u64) as usize;
                crate::win_fn_alias!(type UnwindFuncletFn = fn(u64, u64););
                let f: UnwindFuncletFn = unsafe { std::mem::transmute(va) };
                f(0, establisher_frame);
            }
            guard += 1;
        }
        return DISPOSITION_CONTINUE_SEARCH;
    }

    // Phase 1: TryBlockMap4 search
    if rec.exception_code != EH_EXCEPTION_NUMBER || rec.number_parameters < 3 || try_block_map_rva == 0 {
        return DISPOSITION_CONTINUE_SEARCH;
    }
    let thrown_obj = rec.exception_information[1];
    let throw_info = rec.exception_information[2];
    let throw_base = if rec.number_parameters >= 4 && rec.exception_information[3] != 0 {
        rec.exception_information[3]
    } else {
        image_base
    };

    let mut tbp = image_base.wrapping_add(try_block_map_rva as u64) as *const u8;
    let n_tb = read_fh4_uint(&mut tbp).min(256);
    for _ in 0..n_tb {
        let try_low = read_fh4_uint(&mut tbp) as i32;
        let try_high = read_fh4_uint(&mut tbp) as i32;
        let _catch_high = read_fh4_uint(&mut tbp) as i32;
        let handler_arr_rva = unsafe { (tbp as *const i32).read_unaligned() } as u32;
        unsafe { tbp = tbp.add(4) };
        if cur_state < try_low || cur_state > try_high || handler_arr_rva == 0 {
            continue;
        }
        let mut hp = image_base.wrapping_add(handler_arr_rva as u64) as *const u8;
        let n_h = read_fh4_uint(&mut hp).min(64);
        for _ in 0..n_h {
            let h_hdr = unsafe { *hp };
            unsafe { hp = hp.add(1) };
            let adjectives = if (h_hdr & 0x01) != 0 { read_fh4_uint(&mut hp) } else { 0 };
            let disp_type = if (h_hdr & 0x02) != 0 {
                let r = unsafe { (hp as *const i32).read_unaligned() } as u32;
                unsafe { hp = hp.add(4) };
                r
            } else {
                0
            };
            let disp_catch_obj = if (h_hdr & 0x04) != 0 { read_fh4_uint(&mut hp) as i32 } else { 0 };
            let disp_of_handler = unsafe { (hp as *const i32).read_unaligned() } as u32;
            unsafe { hp = hp.add(4) };
            let cont_mode = (h_hdr >> 4) & 3;
            let mut cont_rva = 0u32;
            if cont_mode == 1 {
                cont_rva = if (h_hdr & 0x08) != 0 {
                    let r = unsafe { (hp as *const i32).read_unaligned() } as u32;
                    unsafe { hp = hp.add(4) };
                    r
                } else {
                    fn_begin_rva.wrapping_add(read_fh4_uint(&mut hp))
                };
            }
            if let Some((size_bytes, this_disp)) =
                unsafe { match_rtti_type(image_base, disp_type, throw_base, throw_info) }
            {
                if !context_record.is_null() {
                    let ctx = unsafe { &mut *context_record };
                    seh::unwind_ex_walk(establisher_frame, 0, exception_record, 0, ctx, disp.history_table);
                }
                unsafe {
                    bind_catch_object(
                        establisher_frame,
                        disp_catch_obj,
                        adjectives,
                        thrown_obj,
                        size_bytes,
                        this_disp,
                    );
                }
                if disp_of_handler != 0 {
                    let catch_va = image_base.wrapping_add(disp_of_handler as u64) as usize;
                    crate::win_fn_alias!(type CatchFuncletFn = fn(u64, u64) -> u64;);
                    let f: CatchFuncletFn = unsafe { std::mem::transmute(catch_va) };
                    let ret_ip = f(0, establisher_frame);
                    let final_ip = if ret_ip != 0 { ret_ip } else if cont_rva != 0 { image_base.wrapping_add(cont_rva as u64) } else { 0 };
                    if !context_record.is_null() && final_ip != 0 {
                        let ctx = unsafe { &mut *context_record };
                        ctx.rip = final_ip;
                        return DISPOSITION_CONTINUE_EXECUTION;
                    }
                }
            }
        }
    }

    DISPOSITION_CONTINUE_SEARCH
}

#[cfg(target_arch = "x86_64")]
std::arch::global_asm!(
    ".globl osmund_cxx_throw_trampoline",
    "osmund_cxx_throw_trampoline:",
    "mov r10, [rsp]",
    "lea r11, [rsp + 8]",
    "sub rsp, 0x508",
    "mov [rsp + 0x78], rax",
    "mov [rsp + 0x80], rcx",
    "mov [rsp + 0x88], rdx",
    "mov [rsp + 0x90], rbx",
    "mov [rsp + 0x98], r11",
    "mov [rsp + 0xA0], rbp",
    "mov [rsp + 0xA8], rsi",
    "mov [rsp + 0xB0], rdi",
    "mov [rsp + 0xB8], r8",
    "mov [rsp + 0xC0], r9",
    "mov [rsp + 0xD8], r12",
    "mov [rsp + 0xE0], r13",
    "mov [rsp + 0xE8], r14",
    "mov [rsp + 0xF0], r15",
    "sub r10, 1",
    "mov [rsp + 0xF8], r10",
    "mov rdi, rcx",
    "mov rsi, rdx",
    "mov rdx, rsp",
    "call osmund_cxx_throw_inner",
    "mov rbx, [rsp + 0x90]",
    "mov rbp, [rsp + 0xA0]",
    "mov rsi, [rsp + 0xA8]",
    "mov rdi, [rsp + 0xB0]",
    "mov r12, [rsp + 0xD8]",
    "mov r13, [rsp + 0xE0]",
    "mov r14, [rsp + 0xE8]",
    "mov r15, [rsp + 0xF0]",
    "add rsp, 0x508",
    "ret",
);

#[cfg(target_arch = "x86_64")]
extern "win64" {
    /// Raises a genuine MSVC C++ exception (`0xE06D7363`) with exact live caller CPU context.
    #[link_name = "osmund_cxx_throw_trampoline"]
    pub fn cxx_throw_exception(obj: usize, throw_info: usize);
}

#[cfg(not(target_arch = "x86_64"))]
pub extern "C" fn cxx_throw_exception(obj: usize, throw_info: usize) {
    let mut ctx = Win64Context::default();
    osmund_cxx_throw_inner(obj, throw_info, &mut ctx as *mut Win64Context);
}

#[no_mangle]
extern "C" fn osmund_cxx_throw_inner(obj: usize, throw_info: usize, ctx_ptr: *mut Win64Context) {
    let ctx = unsafe { &mut *ctx_ptr };
    ctx.context_flags = 0x0010_000F;
    let active = if obj == 0 && throw_info == 0 {
        CURRENT_CXX_EXCEPTION.with(|c| c.borrow().unwrap_or_default())
    } else {
        let base = crate::WinRuntime::try_global()
            .and_then(|rt| {
                let l = rt.loader.lock().unwrap();
                l.all_modules()
                    .iter()
                    .find(|m| throw_info >= m.base && throw_info < m.base + m.size_of_image)
                    .map(|m| m.base as u64)
            })
            .unwrap_or(0);
        let entry = ActiveCxxException {
            obj,
            throw_info,
            throw_image_base: base,
        };
        CURRENT_CXX_EXCEPTION.with(|c| *c.borrow_mut() = Some(entry));
        entry
    };

    let mut rec = ExceptionRecord {
        exception_code: EH_EXCEPTION_NUMBER,
        exception_flags: EXCEPTION_NONCONTINUABLE,
        exception_address: ctx.rip,
        number_parameters: 4,
        ..Default::default()
    };
    rec.exception_information[0] = EH_MAGIC_NUMBER1;
    rec.exception_information[1] = active.obj as u64;
    rec.exception_information[2] = active.throw_info as u64;
    rec.exception_information[3] = active.throw_image_base;

    if seh::dispatch_exception(&mut rec, ctx) && ctx.rip != 0 {
        #[cfg(target_arch = "x86_64")]
        unsafe { seh::restore_context(ctx) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use obuntu_win_pe::RuntimeFunction;
    use std::ffi::{c_int, c_void};
    use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

    static DTOR_INNER_CALLED: AtomicU32 = AtomicU32::new(0);
    static DTOR_TRY_CALLED: AtomicU32 = AtomicU32::new(0);
    static CAUGHT_OBJ_PTR: AtomicU64 = AtomicU64::new(0);
    static CONT_TARGET: AtomicU64 = AtomicU64::new(0);

    extern "win64" fn inner_dtor(_unused: u64, _frame: u64) {
        DTOR_INNER_CALLED.fetch_add(1, Ordering::SeqCst);
    }

    extern "win64" fn try_local_dtor(_unused: u64, _frame: u64) {
        DTOR_TRY_CALLED.fetch_add(1, Ordering::SeqCst);
    }

    extern "win64" fn catch_my_error(_unused: u64, establisher_frame: u64) -> u64 {
        // Read bound reference pointer stored at establisher_frame + 0x10
        let ptr = unsafe { ((establisher_frame + 0x10) as *const u64).read_unaligned() };
        CAUGHT_OBJ_PTR.store(ptr, Ordering::SeqCst);
        CONT_TARGET.load(Ordering::SeqCst)
    }

    #[test]
    fn cxx_frame_handler3_rtti_catch_and_raii_destructor_unwind_work() {
        extern "C" {
            fn mmap(addr: *mut c_void, len: usize, prot: c_int, flags: c_int, fd: c_int, off: i64) -> *mut c_void;
            fn mprotect(addr: *mut c_void, len: usize, prot: c_int) -> c_int;
            fn munmap(addr: *mut c_void, len: usize) -> c_int;
        }
        let img_ptr = unsafe { mmap(std::ptr::null_mut(), 0x10000, 3, 0x22, -1, 0) } as *mut u8;
        assert!(!img_ptr.is_null() && img_ptr as isize != -1);
        let img = unsafe { std::slice::from_raw_parts_mut(img_ptr, 0x10000) };
        let base = img_ptr as u64;

        fn write_tramp(buf: &mut [u8], rva: usize, target: usize) {
            buf[rva] = 0x48;
            buf[rva + 1] = 0xB8;
            buf[rva + 2..rva + 10].copy_from_slice(&(target as u64).to_le_bytes());
            buf[rva + 10] = 0xFF;
            buf[rva + 11] = 0xE0;
        }
        fn w16(buf: &mut [u8], off: usize, v: u16) { buf[off..off + 2].copy_from_slice(&v.to_le_bytes()); }
        fn w32(buf: &mut [u8], off: usize, v: u32) { buf[off..off + 4].copy_from_slice(&v.to_le_bytes()); }

        // Trampolines
        write_tramp(img, 0x3000, cxx_frame_handler3 as *const () as usize);
        write_tramp(img, 0x3020, inner_dtor as *const () as usize);
        write_tramp(img, 0x3040, try_local_dtor as *const () as usize);
        write_tramp(img, 0x3060, catch_my_error as *const () as usize);

        // RTTI TypeDescriptors:
        // 0x5000: ".?AVMyError@@\0" (name at +16)
        // 0x5040: ".?AVOtherError@@\0" (name at +16)
        img[0x5010..0x5010 + 14].copy_from_slice(b".?AVMyError@@\0");
        img[0x5050..0x5050 + 17].copy_from_slice(b".?AVOtherError@@\0");

        // CatchableType (0x5100) -> p_type = 0x5000
        w32(img, 0x5100, 0);      // properties
        w32(img, 0x5104, 0x5000); // p_type
        w32(img, 0x5114, 8);      // size_or_offset
        // CatchableTypeArray (0x5140): n=1, [0x5100]
        w32(img, 0x5140, 1);
        w32(img, 0x5144, 0x5100);
        // ThrowInfo (0x5180): p_catchable_type_array = 0x5140
        w32(img, 0x518C, 0x5140);

        // Inner function (RVA 0x1000..0x1080): FuncInfo3 at 0x6000 (1 unwind state -> inner_dtor at 0x3020)
        // UnwindMap at 0x6040: [{to_state: -1, action_rva: 0x3020}]
        w32(img, 0x6040, (-1i32) as u32);
        w32(img, 0x6044, 0x3020);
        // IpToStateMap at 0x6060: [{ip: 0x1000, state: 0}]
        w32(img, 0x6060, 0x1000);
        w32(img, 0x6064, 0);
        // FuncInfo3 at 0x6000
        w32(img, 0x6000, 0x1993_0522);
        w32(img, 0x6004, 1);      // max_state
        w32(img, 0x6008, 0x6040); // disp_unwind_map
        w32(img, 0x6014, 1);      // n_ip_map_entries
        w32(img, 0x6018, 0x6060); // disp_ip_to_state_map

        // Inner UNWIND_INFO at 0x4000 (ALLOC_SMALL 16 bytes, handler=__CxxFrameHandler3, handler_data=0x6000)
        img[0x4000] = 1 | ((seh::UNW_FLAG_EHANDLER | seh::UNW_FLAG_UHANDLER) << 3);
        img[0x4001] = 4;
        img[0x4002] = 1;
        w16(img, 0x4004, (1u16 << 12) | (2u16 << 8) | 4);
        w32(img, 0x4008, 0x3000); // __CxxFrameHandler3
        w32(img, 0x400C, 0x6000); // FuncInfo3 RVA

        // Outer function (RVA 0x2000..0x2080): FuncInfo3 at 0x6100
        // UnwindMap at 0x6140: state 0 -> {to_state: -1, action: 0x3040 (try_local_dtor)}
        w32(img, 0x6140, (-1i32) as u32);
        w32(img, 0x6144, 0x3040);
        // HandlerType3 array at 0x6160:
        //   [0]: OtherError (0x5040) -> must NOT match
        //   [1]: MyError&   (0x5000, adj=0x08 ref, catch_obj=+0x10, handler=0x3060) -> MUST match!
        w32(img, 0x6160, 0x08);   // adjectives
        w32(img, 0x6164, 0x5040); // OtherError
        w32(img, 0x6168, 0x10);
        w32(img, 0x616C, 0x3060);
        w32(img, 0x6174, 0x08);   // adjectives (HT_IsReference)
        w32(img, 0x6178, 0x5000); // MyError
        w32(img, 0x617C, 0x10);   // disp_catch_obj = +0x10
        w32(img, 0x6180, 0x3060); // catch_my_error
        // TryBlockMapEntry3 at 0x61A0: try_low=0, try_high=0, catch_high=1, n_catches=2, handlers=0x6160
        w32(img, 0x61A0, 0);
        w32(img, 0x61A4, 0);
        w32(img, 0x61A8, 1);
        w32(img, 0x61AC, 2);
        w32(img, 0x61B0, 0x6160);
        // IpToStateMap at 0x61C0: [{ip: 0x2000, state: 0}]
        w32(img, 0x61C0, 0x2000);
        w32(img, 0x61C4, 0);
        // FuncInfo3 at 0x6100
        w32(img, 0x6100, 0x1993_0522);
        w32(img, 0x6104, 1);
        w32(img, 0x6108, 0x6140);
        w32(img, 0x610C, 1);      // n_try_blocks
        w32(img, 0x6110, 0x61A0); // disp_try_block_map
        w32(img, 0x6114, 1);
        w32(img, 0x6118, 0x61C0);

        // Outer UNWIND_INFO at 0x4100 (ALLOC_SMALL 16 bytes)
        img[0x4100] = 1 | ((seh::UNW_FLAG_EHANDLER | seh::UNW_FLAG_UHANDLER) << 3);
        img[0x4101] = 4;
        img[0x4102] = 1;
        w16(img, 0x4104, (1u16 << 12) | (2u16 << 8) | 4);
        w32(img, 0x4108, 0x3000);
        w32(img, 0x410C, 0x6100);

        // Strict W^X flip to PROT_READ | PROT_EXEC
        assert_eq!(unsafe { mprotect(img_ptr as *mut c_void, 0x10000, 5) }, 0);

        seh::register_pdata(
            base,
            0x10000,
            vec![
                RuntimeFunction { begin_address: 0x1000, end_address: 0x1080, unwind_info_rva: 0x4000 },
                RuntimeFunction { begin_address: 0x2000, end_address: 0x2080, unwind_info_rva: 0x4100 },
            ],
        );

        let mut stack = [0u64; 16];
        stack[2] = base + 0x2020; // inner return address -> inside outer try block
        stack[5] = 0x7777;        // outer return address
        let thrown_value: u64 = 0x1234_5678_9ABC_DEF0;
        CONT_TARGET.store(base + 0x2070, Ordering::SeqCst);
        DTOR_INNER_CALLED.store(0, Ordering::SeqCst);
        DTOR_TRY_CALLED.store(0, Ordering::SeqCst);
        CAUGHT_OBJ_PTR.store(0, Ordering::SeqCst);

        let mut rec = ExceptionRecord {
            exception_code: EH_EXCEPTION_NUMBER,
            exception_flags: EXCEPTION_NONCONTINUABLE,
            number_parameters: 4,
            ..Default::default()
        };
        rec.exception_information[0] = EH_MAGIC_NUMBER1;
        rec.exception_information[1] = (&thrown_value as *const u64) as u64;
        rec.exception_information[2] = base + 0x5180;
        rec.exception_information[3] = base;

        let mut ctx = Win64Context {
            rip: base + 0x1020,
            rsp: stack.as_ptr() as u64,
            ..Default::default()
        };

        assert!(seh::dispatch_exception(&mut rec, &mut ctx));
        assert_eq!(DTOR_INNER_CALLED.load(Ordering::SeqCst), 1);
        assert_eq!(DTOR_TRY_CALLED.load(Ordering::SeqCst), 1);
        assert_eq!(CAUGHT_OBJ_PTR.load(Ordering::SeqCst), (&thrown_value as *const u64) as u64);
        assert_eq!(ctx.rip, base + 0x2070);

        // Verify FH4 compressed integer decoder across 1-, 2-, and 4-byte encodings
        let encoded = [0x0Au8, 0x05, 0x01, 0x0F, 0x78, 0x56, 0x34, 0x12];
        let mut p = encoded.as_ptr();
        assert_eq!(read_fh4_uint(&mut p), 5);
        assert_eq!(read_fh4_uint(&mut p), 0x41);
        assert_eq!(read_fh4_uint(&mut p), 0x1234_5678);

        seh::unregister_pdata(base);
        unsafe { munmap(img_ptr as *mut c_void, 0x10000) };
    }
}
