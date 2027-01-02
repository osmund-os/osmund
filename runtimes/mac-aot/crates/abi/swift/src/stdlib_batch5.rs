//! Batch 5 pure Swift stdlib runtime & ABI symbols:
//! - `__swiftImmortalRefCount`
//! - Foreign UTF-8 / UnicodeScalar / `_StringGuts` / `_StringObject` views
//!   (`UTF8View._foreignIndex*`, `_foreignDistance`, `_foreignSubscript`, `_foreignCount`,
//!   `UnicodeScalarView._foreignIndex*`, `_StringObject.sharedUTF8`,
//!   `_StringGuts.foreignErrorCorrectedScalar`, `_StringGuts.foreignScalarAlign`)
//! - `Double.init?(_ text: Substring)` (`_$sSdySdSgSscfC`)
//! - `CodingKey.{description,debugDescription}` & `Error._userInfo` default extensions
//! - `_CocoaArrayWrapper` subscript/`_copyContents`, `_bridgeCocoaArray`, `ContiguousArray.reserveCapacity`
//! - `Comparable` default `>`, `>=`, `<=` operators
//! - Standard diagnostic traps (`KEY_TYPE_OF_DICTIONARY_VIOLATES_HASHABLE_REQUIREMENTS`,
//!   `ELEMENT_TYPE_OF_SET_VIOLATES_HASHABLE_REQUIREMENTS`, `_diagnoseUnexpectedEnumCaseValue`)

use crate::heap::{swift_allocObject, SwiftHeapObject, IMMORTAL_RC};
use crate::metadata::metadata_stride;
use crate::stdlib::{empty_array_storage_ptr, SwiftString};
use crate::swiftcc::SwiftFrame;
use obuntu_abi_foundation::collections::nsarray_to_vec;
use obuntu_abi_objc::runtime::{is_objc_instance, objc_retain};
use std::collections::HashMap;
use std::ffi::c_void;

pub static SWIFT_IMMORTAL_REF_COUNT: usize = IMMORTAL_RC as usize;

#[inline]
fn valid_ptr(addr: u64) -> bool {
    let a = addr as usize;
    a >= 0x1000 && a < 0x0000_8000_0000_0000 && (a & 7) == 0
}

#[inline]
fn floor_char_boundary(s: &str, mut idx: usize) -> usize {
    idx = idx.min(s.len());
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

// --- Foreign UTF-8 / UnicodeScalar / _StringGuts / _StringObject ---

extern "C" fn body_utf8_foreign_index_after(f: &mut SwiftFrame) {
    let s = SwiftString { count_and_flags: f.arg(1), object: f.arg(2) }.to_utf8_string();
    let off = ((f.arg(0) >> 16) as usize).min(s.len());
    let next = (off + 1).min(s.len());
    f.ret1(((next as u64) << 16) | 1);
}

extern "C" fn body_utf8_foreign_index_before(f: &mut SwiftFrame) {
    let s = SwiftString { count_and_flags: f.arg(1), object: f.arg(2) }.to_utf8_string();
    let off = ((f.arg(0) >> 16) as usize).min(s.len());
    let prev = off.saturating_sub(1);
    f.ret1(((prev as u64) << 16) | 1);
}

extern "C" fn body_utf8_foreign_index_offset(f: &mut SwiftFrame) {
    let s = SwiftString { count_and_flags: f.arg(2), object: f.arg(3) }.to_utf8_string();
    let off = ((f.arg(0) >> 16) as usize).min(s.len()) as isize;
    let delta = f.arg(1) as isize;
    let dst = (off + delta).clamp(0, s.len() as isize) as u64;
    f.ret1((dst << 16) | 1);
}

extern "C" fn body_utf8_foreign_distance(f: &mut SwiftFrame) {
    let a = (f.arg(0) >> 16) as isize;
    let b = (f.arg(1) >> 16) as isize;
    f.ret1((b - a) as u64);
}

extern "C" fn body_utf8_foreign_subscript(f: &mut SwiftFrame) {
    let s = SwiftString { count_and_flags: f.arg(1), object: f.arg(2) }.to_utf8_string();
    let off = (f.arg(0) >> 16) as usize;
    f.ret1(s.as_bytes().get(off).copied().unwrap_or(0) as u64);
}

extern "C" fn body_utf8_foreign_count(f: &mut SwiftFrame) {
    let s = SwiftString { count_and_flags: f.arg(0), object: f.arg(1) }.to_utf8_string();
    f.ret1(s.len() as u64);
}

extern "C" fn body_scalar_foreign_index_after(f: &mut SwiftFrame) {
    let s = SwiftString { count_and_flags: f.arg(1), object: f.arg(2) }.to_utf8_string();
    let off = floor_char_boundary(&s, (f.arg(0) >> 16) as usize);
    let next = s[off..].chars().next().map_or(s.len(), |c| off + c.len_utf8());
    f.ret1(((next as u64) << 16) | 1);
}

extern "C" fn body_scalar_foreign_index_before(f: &mut SwiftFrame) {
    let s = SwiftString { count_and_flags: f.arg(1), object: f.arg(2) }.to_utf8_string();
    let off = floor_char_boundary(&s, (f.arg(0) >> 16) as usize);
    let prev = s[..off].char_indices().next_back().map_or(0, |(i, _)| i);
    f.ret1(((prev as u64) << 16) | 1);
}

extern "C" fn body_string_guts_foreign_scalar(f: &mut SwiftFrame) {
    let s = SwiftString { count_and_flags: f.arg(1), object: f.arg(2) }.to_utf8_string();
    let off = floor_char_boundary(&s, (f.arg(0) >> 16) as usize);
    let (ch, len) = s[off..].chars().next().map_or(('\u{FFFD}', 1), |c| (c, c.len_utf8()));
    f.ret2(ch as u32 as u64, len as u64);
}

extern "C" fn body_string_guts_foreign_scalar_align(f: &mut SwiftFrame) {
    let s = SwiftString { count_and_flags: f.arg(1), object: f.arg(2) }.to_utf8_string();
    let off = floor_char_boundary(&s, (f.arg(0) >> 16) as usize);
    f.ret1(((off as u64) << 16) | 1);
}

extern "C" fn body_string_object_shared_utf8(f: &mut SwiftFrame) {
    let ss = SwiftString { count_and_flags: f.arg(0), object: f.arg(1) };
    // Native large Swift string: direct zero-copy slice pointer into object payload.
    let is_small = (ss.object & 0x2000_0000_0000_0000) != 0;
    let is_native = !is_small && (ss.object & 0x8000_0000_0000_0000) != 0 && (ss.object & 0x4000_0000_0000_0000) == 0;
    if is_native {
        let ptr = ss.object & 0x0000_ffff_ffff_ffff;
        let len = (ss.count_and_flags & 0x0000_ffff_ffff_ffff) as usize;
        if valid_ptr(ptr) {
            f.ret2(ptr + 0x20, len as u64);
            return;
        }
    }
    // Immortal / bridged / small string: return a stable UTF-8 buffer via arena.
    let text = ss.to_utf8_string();
    if text.is_empty() {
        f.ret2(0, 0);
        return;
    }
    let leaked: &'static [u8] = Box::leak(text.into_bytes().into_boxed_slice());
    f.ret2(leaked.as_ptr() as u64, leaked.len() as u64);
}

// --- Double.init?(_ text: Substring) ---

extern "C" fn body_double_init_substring(f: &mut SwiftFrame) {
    let start = (f.arg(0) >> 16) as usize;
    let end = (f.arg(1) >> 16) as usize;
    let whole = SwiftString { count_and_flags: f.arg(2), object: f.arg(3) }.to_utf8_string();
    let lo = floor_char_boundary(&whole, start);
    let hi = floor_char_boundary(&whole, end.max(lo));
    let slice = &whole[lo..hi];
    let parsed = slice.parse::<f64>().ok().or_else(|| match slice.to_ascii_lowercase().as_str() {
        "inf" | "+inf" | "infinity" | "+infinity" => Some(f64::INFINITY),
        "-inf" | "-infinity" => Some(f64::NEG_INFINITY),
        "nan" | "+nan" | "-nan" => Some(f64::NAN),
        _ => None,
    });
    match parsed {
        Some(v) => f.ret2(v.to_bits(), 0),
        None => f.ret2(0, 1),
    }
}

// --- CodingKey.description / debugDescription & Error._userInfo ---

extern "C" fn body_coding_key_description(f: &mut SwiftFrame) {
    let ty = f.arg(0);
    let name = crate::rt::type_name(ty);
    let out = SwiftString::from_bytes(name.as_bytes());
    f.ret2(out.count_and_flags, out.object);
}

extern "C" fn body_error_default_user_info(f: &mut SwiftFrame) {
    f.ret1(0);
}

// --- _CocoaArrayWrapper & _bridgeCocoaArray & ContiguousArray.reserveCapacity ---

extern "C" fn body_cocoa_array_copy_contents(f: &mut SwiftFrame) {
    let lo = f.arg(0) as usize;
    let hi = f.arg(1) as usize;
    let dst = f.arg(2) as *mut *mut c_void;
    let ns = if f.arg(3) != 0 { f.arg(3) } else { f.self_ };
    let untagged = ns & 0x0000_ffff_ffff_ffff;
    if dst.is_null() || !valid_ptr(untagged) || !is_objc_instance(untagged as *const c_void) {
        f.ret1(dst as u64);
        return;
    }
    let elems = nsarray_to_vec(untagged as *const c_void).unwrap_or_default();
    let lo_c = lo.min(elems.len());
    let hi_c = hi.clamp(lo_c, elems.len());
    let n = hi_c - lo_c;
    for (i, &p) in elems[lo_c..hi_c].iter().enumerate() {
        if is_objc_instance(p) {
            objc_retain(p);
        }
        unsafe { *dst.add(i) = p };
    }
    f.ret1(unsafe { dst.add(n) } as u64);
}

extern "C" fn body_cocoa_array_subscript_short(f: &mut SwiftFrame) {
    let idx = f.arg(0) as usize;
    let ns = if f.arg(1) != 0 { f.arg(1) } else { f.self_ };
    let untagged = ns & 0x0000_ffff_ffff_ffff;
    if valid_ptr(untagged) && is_objc_instance(untagged as *const c_void) {
        let elems = nsarray_to_vec(untagged as *const c_void).unwrap_or_default();
        if let Some(&p) = elems.get(idx) {
            if is_objc_instance(p) {
                objc_retain(p);
            }
            f.ret1(p as u64);
            return;
        }
    }
    f.ret1(0);
}

extern "C" fn body_bridge_cocoa_array(f: &mut SwiftFrame) {
    let ns = f.arg(0);
    let elem_md = f.arg(1);
    let untagged = ns & 0x0000_ffff_ffff_ffff;
    if !valid_ptr(untagged) || !is_objc_instance(untagged as *const c_void) {
        f.ret1(empty_array_storage_ptr() as u64);
        return;
    }
    let elems = nsarray_to_vec(untagged as *const c_void).unwrap_or_default();
    if elems.is_empty() {
        f.ret1(empty_array_storage_ptr() as u64);
        return;
    }
    let elem_sz = if valid_ptr(elem_md) {
        metadata_stride(elem_md as *const c_void).max(8)
    } else {
        8
    };
    let cls = crate::collections::array_storage_class_meta();
    let obj = swift_allocObject(cls, 32 + elems.len() * elem_sz, 15);
    if obj.is_null() {
        f.ret1(empty_array_storage_ptr() as u64);
        return;
    }
    unsafe {
        let base = obj as *mut u8;
        *(base.add(0x10) as *mut usize) = elems.len();
        *(base.add(0x18) as *mut usize) = elems.len() << 1;
        if elem_sz == 8 {
            let dst = base.add(0x20) as *mut *mut c_void;
            for (i, &p) in elems.iter().enumerate() {
                if is_objc_instance(p) {
                    objc_retain(p);
                }
                *dst.add(i) = p;
            }
        }
    }
    f.ret1(obj as u64);
}

extern "C" fn body_contiguous_array_reserve_cap(f: &mut SwiftFrame) {
    let min_cap = f.arg(0) as usize;
    let elem_md = f.arg(1);
    if !valid_ptr(f.self_) || min_cap == 0 {
        return;
    }
    let old_ptr = unsafe { *(f.self_ as *const u64) };
    let empty = empty_array_storage_ptr() as u64;
    let elem_sz = if valid_ptr(elem_md) {
        metadata_stride(elem_md as *const c_void).max(1)
    } else {
        8
    };
    let (old_count, old_cap) = if valid_ptr(old_ptr) && old_ptr != empty {
        unsafe {
            let c = (*(old_ptr as *const usize).add(2)).min(16_000_000);
            let cap = (*(old_ptr as *const usize).add(3)) >> 1;
            (c, cap)
        }
    } else {
        (0, 0)
    };
    if old_cap >= min_cap {
        return;
    }
    let new_cap = min_cap.max(old_cap * 2);
    let cls = crate::collections::array_storage_class_meta();
    let obj: *mut SwiftHeapObject = swift_allocObject(cls, 32 + new_cap * elem_sz, 15);
    if obj.is_null() {
        return;
    }
    unsafe {
        let base = obj as *mut u8;
        *(base.add(0x10) as *mut usize) = old_count;
        *(base.add(0x18) as *mut usize) = new_cap << 1;
        if old_count > 0 && valid_ptr(old_ptr) && old_ptr != empty {
            std::ptr::copy_nonoverlapping((old_ptr as *const u8).add(0x20), base.add(0x20), old_count * elem_sz);
        }
        *(f.self_ as *mut u64) = obj as u64;
    }
}

// --- Comparable default operators (>, >=, <=) ---

fn comparable_lt(lhs: u64, rhs: u64, ty: u64, wt: u64) -> bool {
    if !valid_ptr(wt) {
        return false;
    }
    // Comparable witness table: slot 0 = descriptor, slot 1 = Equatable base, slot 2 = `<`
    let lt_fn = unsafe { *((wt as *const usize).add(2)) };
    if lt_fn < 0x1000 {
        return false;
    }
    let (r0, _, _) = crate::swiftcc::call_swift_thunk(lt_fn as u64, ty, 0, lhs, rhs, ty, wt);
    (r0 & 1) != 0
}

extern "C" fn body_comparable_gt(f: &mut SwiftFrame) {
    let r = comparable_lt(f.arg(1), f.arg(0), f.arg(2), f.arg(3));
    f.ret1(u64::from(r));
}

extern "C" fn body_comparable_ge(f: &mut SwiftFrame) {
    let r = !comparable_lt(f.arg(0), f.arg(1), f.arg(2), f.arg(3));
    f.ret1(u64::from(r));
}

extern "C" fn body_comparable_le(f: &mut SwiftFrame) {
    let r = !comparable_lt(f.arg(1), f.arg(0), f.arg(2), f.arg(3));
    f.ret1(u64::from(r));
}

// --- Fatal stdlib invariant diagnostics ---

extern "C" fn body_fatal_hashable_dict(f: &mut SwiftFrame) {
    let name = crate::rt::type_name(f.arg(0));
    panic!("Swift runtime fatal error: key type '{name}' of Dictionary violates Hashable requirements");
}

extern "C" fn body_fatal_hashable_set(f: &mut SwiftFrame) {
    let name = crate::rt::type_name(f.arg(0));
    panic!("Swift runtime fatal error: element type '{name}' of Set violates Hashable requirements");
}

extern "C" fn body_fatal_unexpected_enum(f: &mut SwiftFrame) {
    let name = crate::rt::type_name(f.arg(0));
    panic!("Swift runtime fatal error: unexpected enum case value for '{name}'");
}

#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
crate::swift_entry!(obuntu_b5_utf8_after, body_utf8_foreign_index_after);
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
crate::swift_entry!(obuntu_b5_utf8_before, body_utf8_foreign_index_before);
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
crate::swift_entry!(obuntu_b5_utf8_offset, body_utf8_foreign_index_offset);
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
crate::swift_entry!(obuntu_b5_utf8_dist, body_utf8_foreign_distance);
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
crate::swift_entry!(obuntu_b5_utf8_sub, body_utf8_foreign_subscript);
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
crate::swift_entry!(obuntu_b5_utf8_count, body_utf8_foreign_count);
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
crate::swift_entry!(obuntu_b5_scalar_after, body_scalar_foreign_index_after);
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
crate::swift_entry!(obuntu_b5_scalar_before, body_scalar_foreign_index_before);
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
crate::swift_entry!(obuntu_b5_guts_scalar, body_string_guts_foreign_scalar);
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
crate::swift_entry!(obuntu_b5_guts_align, body_string_guts_foreign_scalar_align);
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
crate::swift_entry!(obuntu_b5_shared_utf8, body_string_object_shared_utf8);
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
crate::swift_entry!(obuntu_b5_double_substr, body_double_init_substring);
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
crate::swift_entry!(obuntu_b5_coding_key_desc, body_coding_key_description);
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
crate::swift_entry!(obuntu_b5_err_userinfo, body_error_default_user_info);
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
crate::swift_entry!(obuntu_b5_cocoa_copy, body_cocoa_array_copy_contents);
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
crate::swift_entry!(obuntu_b5_cocoa_sub, body_cocoa_array_subscript_short);
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
crate::swift_entry!(obuntu_b5_bridge_cocoa_arr, body_bridge_cocoa_array);
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
crate::swift_entry!(obuntu_b5_contig_reserve, body_contiguous_array_reserve_cap);
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
crate::swift_entry!(obuntu_b5_comp_gt, body_comparable_gt);
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
crate::swift_entry!(obuntu_b5_comp_ge, body_comparable_ge);
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
crate::swift_entry!(obuntu_b5_comp_le, body_comparable_le);
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
crate::swift_entry!(obuntu_b5_fatal_dict, body_fatal_hashable_dict);
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
crate::swift_entry!(obuntu_b5_fatal_set, body_fatal_hashable_set);
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
crate::swift_entry!(obuntu_b5_fatal_enum, body_fatal_unexpected_enum);

pub fn register_symbols(syms: &mut HashMap<&'static str, usize>) {
    syms.insert("__swiftImmortalRefCount", &raw const SWIFT_IMMORTAL_REF_COUNT as usize);
    let entries: &[(&'static str, usize)] = &[
        ("_$sSS8UTF8ViewV13_foreignIndex5afterSS0D0VAF_tF", crate::swift_entry_addr!(obuntu_b5_utf8_after)),
        ("_$sSS8UTF8ViewV13_foreignIndex6beforeSS0D0VAF_tF", crate::swift_entry_addr!(obuntu_b5_utf8_before)),
        ("_$sSS8UTF8ViewV13_foreignIndex_8offsetBySS0D0VAF_SitF", crate::swift_entry_addr!(obuntu_b5_utf8_offset)),
        ("_$sSS8UTF8ViewV16_foreignDistance4from2toSiSS5IndexV_AGtF", crate::swift_entry_addr!(obuntu_b5_utf8_dist)),
        ("_$sSS8UTF8ViewV17_foreignSubscript8positions5UInt8VSS5IndexV_tF", crate::swift_entry_addr!(obuntu_b5_utf8_sub)),
        ("_$sSS8UTF8ViewV13_foreignCountSiyF", crate::swift_entry_addr!(obuntu_b5_utf8_count)),
        ("_$sSS17UnicodeScalarViewV13_foreignIndex5afterSS0E0VAF_tF", crate::swift_entry_addr!(obuntu_b5_scalar_after)),
        ("_$sSS17UnicodeScalarViewV13_foreignIndex6beforeSS0E0VAF_tF", crate::swift_entry_addr!(obuntu_b5_scalar_before)),
        ("_$ss11_StringGutsV27foreignErrorCorrectedScalar10startingAts7UnicodeO0F0V_Si12scalarLengthtSS5IndexV_tF", crate::swift_entry_addr!(obuntu_b5_guts_scalar)),
        ("_$ss11_StringGutsV18foreignScalarAlignySS5IndexVAEF", crate::swift_entry_addr!(obuntu_b5_guts_align)),
        ("_$ss13_StringObjectV10sharedUTF8SRys5UInt8VGvg", crate::swift_entry_addr!(obuntu_b5_shared_utf8)),
        ("_$sSdySdSgSscfC", crate::swift_entry_addr!(obuntu_b5_double_substr)),
        ("_$ss9CodingKeyPsE11descriptionSSvg", crate::swift_entry_addr!(obuntu_b5_coding_key_desc)),
        ("_$ss9CodingKeyPsE16debugDescriptionSSvg", crate::swift_entry_addr!(obuntu_b5_coding_key_desc)),
        ("_$ss5ErrorPsE9_userInfoyXlSgvg", crate::swift_entry_addr!(obuntu_b5_err_userinfo)),
        ("_$ss18_CocoaArrayWrapperV13_copyContents8subRange12initializingSpyyXlGSnySiG_AFtF", crate::swift_entry_addr!(obuntu_b5_cocoa_copy)),
        ("_$ss18_CocoaArrayWrapperVyyXlSicig", crate::swift_entry_addr!(obuntu_b5_cocoa_sub)),
        ("_$ss17_bridgeCocoaArrayySayxGyXllF", crate::swift_entry_addr!(obuntu_b5_bridge_cocoa_arr)),
        ("_$ss15ContiguousArrayV15reserveCapacityyySiF", crate::swift_entry_addr!(obuntu_b5_contig_reserve)),
        ("_$sSLsE1goiySbx_xtFZ", crate::swift_entry_addr!(obuntu_b5_comp_gt)),
        ("_$sSLsE2geoiySbx_xtFZ", crate::swift_entry_addr!(obuntu_b5_comp_ge)),
        ("_$sSLsE2leoiySbx_xtFZ", crate::swift_entry_addr!(obuntu_b5_comp_le)),
        ("_$ss53KEY_TYPE_OF_DICTIONARY_VIOLATES_HASHABLE_REQUIREMENTSys5NeverOypXpF", crate::swift_entry_addr!(obuntu_b5_fatal_dict)),
        ("_$ss50ELEMENT_TYPE_OF_SET_VIOLATES_HASHABLE_REQUIREMENTSys5NeverOypXpF", crate::swift_entry_addr!(obuntu_b5_fatal_set)),
        ("_$ss32_diagnoseUnexpectedEnumCaseValue4type03rawE0s5NeverOxm_q_tr0_lF", crate::swift_entry_addr!(obuntu_b5_fatal_enum)),
    ];
    for &(k, v) in entries {
        syms.insert(k, v);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn foreign_utf8_and_double_substring_work() {
        let s = SwiftString::from_bytes(b"3.14159");
        let mut f = SwiftFrame::default();
        f.gpr[0] = (0u64 << 16) | 1;
        f.gpr[1] = (7u64 << 16) | 1;
        f.gpr[2] = s.count_and_flags;
        f.gpr[3] = s.object;
        body_double_init_substring(&mut f);
        assert_eq!(f.ret[1], 0);
        assert!((f64::from_bits(f.ret[0]) - 3.14159).abs() < 1e-9);

        let mut fc = SwiftFrame::default();
        fc.gpr[0] = s.count_and_flags;
        fc.gpr[1] = s.object;
        body_utf8_foreign_count(&mut fc);
        assert_eq!(fc.ret[0], 7);

        let mut fs = SwiftFrame::default();
        fs.gpr[0] = (1u64 << 16) | 1;
        fs.gpr[1] = s.count_and_flags;
        fs.gpr[2] = s.object;
        body_utf8_foreign_subscript(&mut fs);
        assert_eq!(fs.ret[0], b'.' as u64);
    }
}
