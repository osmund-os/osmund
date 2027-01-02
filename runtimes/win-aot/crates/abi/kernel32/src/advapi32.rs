//! Native `extern "win64"` `advapi32.dll` (Registry APIs, `GetUserName`, `CryptGenRandom`, `RtlGenRandom`).

#[obuntu_win_abi_macro::win_abi_mod]
mod __win_abi_impl {
use obuntu_win_platform::host_security::OpenSsl3;
use obuntu_win_runtime::apiset::SymbolRegistry;
use obuntu_win_runtime::registry::RegValue;
use obuntu_win_runtime::vfs::{read_cstr, read_utf16z, write_cstr, write_utf16z};
use obuntu_win_runtime::WinRuntime;
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::{Mutex, OnceLock};

const ERROR_SUCCESS: i32 = 0;
const ERROR_FILE_NOT_FOUND: i32 = 2;
const ERROR_MORE_DATA: i32 = 234;
const ERROR_NO_MORE_ITEMS: i32 = 259;

pub extern "win64" fn RegOpenKeyExW(
    hkey: usize,
    subkey: *const u16,
    _opts: u32,
    _sam: u32,
    out: *mut usize,
) -> i32 {
    if out.is_null() { return 87; }
    let sub = unsafe { read_utf16z(subkey) };
    match WinRuntime::global().registry.open_key(hkey, &sub) {
        Some(h) => { unsafe { *out = h }; ERROR_SUCCESS }
        None => ERROR_FILE_NOT_FOUND,
    }
}

pub extern "win64" fn RegOpenKeyExA(
    hkey: usize,
    subkey: *const u8,
    _opts: u32,
    _sam: u32,
    out: *mut usize,
) -> i32 {
    if out.is_null() { return 87; }
    let sub = unsafe { read_cstr(subkey) };
    match WinRuntime::global().registry.open_key(hkey, &sub) {
        Some(h) => { unsafe { *out = h }; ERROR_SUCCESS }
        None => ERROR_FILE_NOT_FOUND,
    }
}

pub extern "win64" fn RegCreateKeyExW(
    hkey: usize,
    subkey: *const u16,
    _res: u32,
    _class: *const u16,
    _opts: u32,
    _sam: u32,
    _sec: *mut c_void,
    out: *mut usize,
    disp: *mut u32,
) -> i32 {
    if out.is_null() { return 87; }
    let sub = unsafe { read_utf16z(subkey) };
    match WinRuntime::global().registry.create_key(hkey, &sub) {
        Some(h) => {
            unsafe {
                *out = h;
                if !disp.is_null() { *disp = 1; }
            }
            ERROR_SUCCESS
        }
        None => ERROR_FILE_NOT_FOUND,
    }
}

pub extern "win64" fn RegCreateKeyExA(
    hkey: usize,
    subkey: *const u8,
    _res: u32,
    _class: *const u8,
    _opts: u32,
    _sam: u32,
    _sec: *mut c_void,
    out: *mut usize,
    disp: *mut u32,
) -> i32 {
    if out.is_null() { return 87; }
    let sub = unsafe { read_cstr(subkey) };
    match WinRuntime::global().registry.create_key(hkey, &sub) {
        Some(h) => {
            unsafe {
                *out = h;
                if !disp.is_null() { *disp = 1; }
            }
            ERROR_SUCCESS
        }
        None => ERROR_FILE_NOT_FOUND,
    }
}

pub extern "win64" fn RegSetValueExW(
    hkey: usize,
    name: *const u16,
    _res: u32,
    kind: u32,
    data: *const u8,
    len: u32,
) -> i32 {
    let n = unsafe { read_utf16z(name) };
    let bytes = if data.is_null() || len == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(data, len as usize) }.to_vec()
    };
    if WinRuntime::global().registry.set_value(hkey, &n, RegValue { kind, data: bytes }) {
        ERROR_SUCCESS
    } else {
        6
    }
}

pub extern "win64" fn RegSetValueExA(
    hkey: usize,
    name: *const u8,
    _res: u32,
    kind: u32,
    data: *const u8,
    len: u32,
) -> i32 {
    let n = unsafe { read_cstr(name) };
    let bytes = if data.is_null() || len == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(data, len as usize) }.to_vec()
    };
    if WinRuntime::global().registry.set_value(hkey, &n, RegValue { kind, data: bytes }) {
        ERROR_SUCCESS
    } else {
        6
    }
}

pub extern "win64" fn RegQueryValueExW(
    hkey: usize,
    name: *const u16,
    _res: *mut u32,
    out_kind: *mut u32,
    out_data: *mut u8,
    in_out_len: *mut u32,
) -> i32 {
    let n = unsafe { read_utf16z(name) };
    let Some(val) = WinRuntime::global().registry.query_value(hkey, &n) else {
        return ERROR_FILE_NOT_FOUND;
    };
    if !out_kind.is_null() {
        unsafe { *out_kind = val.kind };
    }
    if in_out_len.is_null() {
        return ERROR_SUCCESS;
    }
    let cap = unsafe { *in_out_len } as usize;
    unsafe { *in_out_len = val.data.len() as u32 };
    if out_data.is_null() {
        return ERROR_SUCCESS;
    }
    if cap < val.data.len() {
        return ERROR_MORE_DATA;
    }
    unsafe { std::ptr::copy_nonoverlapping(val.data.as_ptr(), out_data, val.data.len()) };
    ERROR_SUCCESS
}

pub extern "win64" fn RegQueryValueExA(
    hkey: usize,
    name: *const u8,
    _res: *mut u32,
    out_kind: *mut u32,
    out_data: *mut u8,
    in_out_len: *mut u32,
) -> i32 {
    let n = unsafe { read_cstr(name) };
    let Some(val) = WinRuntime::global().registry.query_value(hkey, &n) else {
        return ERROR_FILE_NOT_FOUND;
    };
    if !out_kind.is_null() {
        unsafe { *out_kind = val.kind };
    }
    // Convert UTF-16 REG_SZ to ASCII if caller uses ANSI query
    let bytes = if val.kind == 1 && val.data.len() % 2 == 0 {
        let units: Vec<u16> = val.data.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        let mut s = String::from_utf16_lossy(&units).trim_end_matches('\0').as_bytes().to_vec();
        s.push(0);
        s
    } else {
        val.data
    };
    if in_out_len.is_null() {
        return ERROR_SUCCESS;
    }
    let cap = unsafe { *in_out_len } as usize;
    unsafe { *in_out_len = bytes.len() as u32 };
    if out_data.is_null() {
        return ERROR_SUCCESS;
    }
    if cap < bytes.len() {
        return ERROR_MORE_DATA;
    }
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), out_data, bytes.len()) };
    ERROR_SUCCESS
}

pub extern "win64" fn RegDeleteValueW(hkey: usize, name: *const u16) -> i32 {
    let n = unsafe { read_utf16z(name) };
    if WinRuntime::global().registry.delete_value(hkey, &n) { ERROR_SUCCESS } else { ERROR_FILE_NOT_FOUND }
}

pub extern "win64" fn RegEnumValueW(
    hkey: usize,
    index: u32,
    out_name: *mut u16,
    in_out_name_len: *mut u32,
    _res: *mut u32,
    out_kind: *mut u32,
    out_data: *mut u8,
    in_out_data_len: *mut u32,
) -> i32 {
    let Some((name, val)) = WinRuntime::global().registry.enum_value(hkey, index as usize) else {
        return ERROR_NO_MORE_ITEMS;
    };
    if !out_name.is_null() && !in_out_name_len.is_null() {
        let cap = unsafe { *in_out_name_len } as usize;
        let written = unsafe { write_utf16z(out_name, cap, &name) };
        unsafe { *in_out_name_len = written as u32 };
    }
    if !out_kind.is_null() {
        unsafe { *out_kind = val.kind };
    }
    if !in_out_data_len.is_null() {
        let cap = unsafe { *in_out_data_len } as usize;
        unsafe { *in_out_data_len = val.data.len() as u32 };
        if !out_data.is_null() && cap >= val.data.len() {
            unsafe { std::ptr::copy_nonoverlapping(val.data.as_ptr(), out_data, val.data.len()) };
        }
    }
    ERROR_SUCCESS
}

pub extern "win64" fn RegCloseKey(hkey: usize) -> i32 {
    let _ = WinRuntime::global().registry.close_key(hkey);
    ERROR_SUCCESS
}

pub extern "win64" fn GetUserNameW(buf: *mut u16, size: *mut u32) -> i32 {
    if size.is_null() { return 0; }
    let cap = unsafe { *size } as usize;
    let n = unsafe { write_utf16z(buf, cap, "obuntu") };
    unsafe { *size = (n + 1) as u32 };
    1
}

pub extern "win64" fn GetUserNameA(buf: *mut u8, size: *mut u32) -> i32 {
    if size.is_null() { return 0; }
    let cap = unsafe { *size } as usize;
    let n = unsafe { write_cstr(buf, cap, "obuntu") };
    unsafe { *size = (n + 1) as u32 };
    1
}

pub extern "win64" fn SystemFunction036(buf: *mut u8, len: u32) -> u8 {
    if buf.is_null() { return 0; }
    let slice = unsafe { std::slice::from_raw_parts_mut(buf, len as usize) };
    if let Some(ossl) = OpenSsl3::global() {
        if ossl.random_bytes(slice) { return 1; }
    }
    0
}

pub extern "win64" fn CryptAcquireContextA(prov: *mut usize, _c: *const u8, _p: *const u8, _t: u32, _f: u32) -> i32 {
    if !prov.is_null() { unsafe { *prov = 0xC001_0001 }; }
    1
}
pub extern "win64" fn CryptAcquireContextW(prov: *mut usize, _c: *const u16, _p: *const u16, _t: u32, _f: u32) -> i32 {
    if !prov.is_null() { unsafe { *prov = 0xC001_0001 }; }
    1
}
pub extern "win64" fn CryptGenRandom(_prov: usize, len: u32, buf: *mut u8) -> i32 {
    SystemFunction036(buf, len) as i32
}
pub extern "win64" fn CryptReleaseContext(_prov: usize, _flags: u32) -> i32 { 1 }

static CRYPT_HASHES: OnceLock<Mutex<HashMap<usize, Vec<u8>>>> = OnceLock::new();
static NEXT_HASH: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0xC002_0001);

pub extern "win64" fn CryptCreateHash(_prov: usize, _alg: u32, _key: usize, _flags: u32, out: *mut usize) -> i32 {
    let h = NEXT_HASH.fetch_add(4, std::sync::atomic::Ordering::Relaxed);
    CRYPT_HASHES.get_or_init(|| Mutex::new(HashMap::new())).lock().unwrap().insert(h, Vec::new());
    if !out.is_null() { unsafe { *out = h }; }
    1
}
pub extern "win64" fn CryptHashData(h: usize, data: *const u8, len: u32, _flags: u32) -> i32 {
    if !data.is_null() && len > 0 {
        let slice = unsafe { std::slice::from_raw_parts(data, len as usize) };
        if let Some(buf) = CRYPT_HASHES.get_or_init(|| Mutex::new(HashMap::new())).lock().unwrap().get_mut(&h) {
            buf.extend_from_slice(slice);
        }
    }
    1
}
pub extern "win64" fn CryptGetHashParam(h: usize, param: u32, out: *mut u8, len_ptr: *mut u32, _flags: u32) -> i32 {
    if len_ptr.is_null() { return 0; }
    // HP_HASHSIZE = 0x0004, HP_HASHVAL = 0x0002
    if param == 4 {
        unsafe {
            if !out.is_null() && *len_ptr >= 4 { *(out as *mut u32) = 16; }
            *len_ptr = 4;
        }
        return 1;
    }
    let data = CRYPT_HASHES.get_or_init(|| Mutex::new(HashMap::new())).lock().unwrap().get(&h).cloned().unwrap_or_default();
    // Deterministic 128-bit digest (dual FNV-1a lanes) for thumbnail/cache keys
    let mut h1: u64 = 0xcbf29ce484222325;
    let mut h2: u64 = 0x84222325cbf29ce4;
    for &b in &data {
        h1 ^= b as u64;
        h1 = h1.wrapping_mul(0x100000001b3);
        h2 ^= (b as u64).wrapping_add(0x9e);
        h2 = h2.wrapping_mul(0x100000001b3);
    }
    let mut digest = [0u8; 16];
    digest[0..8].copy_from_slice(&h1.to_le_bytes());
    digest[8..16].copy_from_slice(&h2.to_le_bytes());
    unsafe {
        if out.is_null() {
            *len_ptr = 16;
        } else {
            let n = (*len_ptr as usize).min(16);
            std::ptr::copy_nonoverlapping(digest.as_ptr(), out, n);
            *len_ptr = n as u32;
        }
    }
    1
}
pub extern "win64" fn CryptDestroyHash(h: usize) -> i32 {
    CRYPT_HASHES.get_or_init(|| Mutex::new(HashMap::new())).lock().unwrap().remove(&h);
    1
}

/// Real `advapi32.dll!GetTokenInformation` supporting `TokenUser` (1), `TokenGroups` (2),
/// `TokenElevationType` (18), `TokenElevation` (20), and `TokenIntegrityLevel` (25).
pub extern "win64" fn GetTokenInformation(
    _token: usize,
    info_class: u32,
    info: *mut u8,
    info_len: u32,
    ret_len: *mut u32,
) -> i32 {
    const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
    // Standard S-1-5-21-1000-1000-1000-1000 SID (28 bytes)
    let sid_bytes: [u8; 28] = [
        1, 5, 0, 0, 0, 0, 0, 5, // revision=1, subauth=5, authority=NT (5)
        21, 0, 0, 0, // SECURITY_NT_NON_UNIQUE (21)
        0xE8, 0x03, 0, 0, // 1000
        0xE8, 0x03, 0, 0, // 1000
        0xE8, 0x03, 0, 0, // 1000
        0xE8, 0x03, 0, 0, // 1000
    ];
    match info_class {
        1 | 25 => {
            // TOKEN_USER / TOKEN_MANDATORY_LABEL: { PSID (8 bytes), DWORD Attributes (4 bytes), pad (4 bytes) } + SID
            let needed = 16 + sid_bytes.len() as u32;
            if !ret_len.is_null() { unsafe { *ret_len = needed }; }
            if info.is_null() || info_len < needed {
                obuntu_win_runtime::peb_teb::set_last_error(ERROR_INSUFFICIENT_BUFFER);
                return 0;
            }
            unsafe {
                let sid_ptr = info.add(16);
                std::ptr::copy_nonoverlapping(sid_bytes.as_ptr(), sid_ptr, sid_bytes.len());
                (info as *mut usize).write_unaligned(sid_ptr as usize);
                (info.add(8) as *mut u32).write_unaligned(0);
            }
            1
        }
        2 => {
            // TOKEN_GROUPS: { DWORD GroupCount = 0 }
            let needed = 8u32;
            if !ret_len.is_null() { unsafe { *ret_len = needed }; }
            if info.is_null() || info_len < needed {
                obuntu_win_runtime::peb_teb::set_last_error(ERROR_INSUFFICIENT_BUFFER);
                return 0;
            }
            unsafe { std::ptr::write_bytes(info, 0, needed as usize) };
            1
        }
        18 | 20 => {
            // TokenElevationType (1 = Default) / TokenElevation (0 = not elevated)
            let needed = 4u32;
            if !ret_len.is_null() { unsafe { *ret_len = needed }; }
            if info.is_null() || info_len < needed {
                obuntu_win_runtime::peb_teb::set_last_error(ERROR_INSUFFICIENT_BUFFER);
                return 0;
            }
            let val: u32 = if info_class == 18 { 1 } else { 0 };
            unsafe { (info as *mut u32).write_unaligned(val) };
            1
        }
        _ => {
            if !ret_len.is_null() { unsafe { *ret_len = 4 }; }
            if !info.is_null() && info_len >= 4 {
                unsafe { (info as *mut u32).write_unaligned(0) };
            }
            1
        }
    }
}

const DEFAULT_USER_SID: [u8; 28] = [
    1, 5, 0, 0, 0, 0, 0, 5, // revision=1, subauth=5, authority=NT (5)
    21, 0, 0, 0, // SECURITY_NT_NON_UNIQUE (21)
    0xE8, 0x03, 0, 0, // 1000
    0xE8, 0x03, 0, 0, // 1000
    0xE8, 0x03, 0, 0, // 1000
    0xE8, 0x03, 0, 0, // 1000
];

#[inline]
fn sid_len_bytes(sid: *const u8) -> usize {
    if sid.is_null() {
        return 0;
    }
    let rev = unsafe { *sid };
    let sub_count = unsafe { *sid.add(1) } as usize;
    if rev != 1 || sub_count > 15 {
        return 0;
    }
    8 + sub_count * 4
}

pub extern "win64" fn IsValidSid(sid: *const u8) -> i32 {
    if sid_len_bytes(sid) >= 8 { 1 } else { 0 }
}

pub extern "win64" fn GetLengthSid(sid: *const u8) -> u32 {
    sid_len_bytes(sid) as u32
}

pub extern "win64" fn EqualSid(sid1: *const u8, sid2: *const u8) -> i32 {
    let l1 = sid_len_bytes(sid1);
    let l2 = sid_len_bytes(sid2);
    if l1 == 0 || l1 != l2 {
        return 0;
    }
    let a = unsafe { std::slice::from_raw_parts(sid1, l1) };
    let b = unsafe { std::slice::from_raw_parts(sid2, l2) };
    if a == b { 1 } else { 0 }
}

pub extern "win64" fn CopySid(dst_len: u32, dst: *mut u8, src: *const u8) -> i32 {
    let len = sid_len_bytes(src);
    if len == 0 || dst.is_null() || (dst_len as usize) < len {
        return 0;
    }
    unsafe { std::ptr::copy_nonoverlapping(src, dst, len) };
    1
}

/// Real `advapi32.dll!GetSecurityInfo` returning a heap-allocated self-relative
/// `SECURITY_DESCRIPTOR` with an authentic owner/group SID (freed by caller via `LocalFree`).
pub extern "win64" fn GetSecurityInfo(
    _handle: usize,
    _obj_type: u32,
    _sec_info: u32,
    ppsid_owner: *mut *mut u8,
    ppsid_group: *mut *mut u8,
    pp_dacl: *mut *mut u8,
    pp_sacl: *mut *mut u8,
    pp_sd: *mut *mut u8,
) -> u32 {
    // Layout: [0..20] SECURITY_DESCRIPTOR_RELATIVE | [24..52] owner/group SID (28 bytes)
    let sd = obuntu_win_ntdll::RtlAllocateHeap(0, 8 /* HEAP_ZERO_MEMORY */, 64);
    if sd.is_null() {
        return 8; // ERROR_NOT_ENOUGH_MEMORY
    }
    unsafe {
        *sd = 1; // Revision = SECURITY_DESCRIPTOR_REVISION
        *(sd.add(2) as *mut u16) = 0x8000; // SE_SELF_RELATIVE
        *(sd.add(4) as *mut u32) = 24; // Owner offset
        *(sd.add(8) as *mut u32) = 24; // Group offset
        let sid_ptr = sd.add(24);
        std::ptr::copy_nonoverlapping(DEFAULT_USER_SID.as_ptr(), sid_ptr, DEFAULT_USER_SID.len());
        if !ppsid_owner.is_null() { *ppsid_owner = sid_ptr; }
        if !ppsid_group.is_null() { *ppsid_group = sid_ptr; }
        if !pp_dacl.is_null() { *pp_dacl = std::ptr::null_mut(); }
        if !pp_sacl.is_null() { *pp_sacl = std::ptr::null_mut(); }
        if !pp_sd.is_null() { *pp_sd = sd; }
    }
    0 // ERROR_SUCCESS
}

pub extern "win64" fn GetNamedSecurityInfoW(
    _name: *const u16,
    obj_type: u32,
    sec_info: u32,
    ppsid_owner: *mut *mut u8,
    ppsid_group: *mut *mut u8,
    pp_dacl: *mut *mut u8,
    pp_sacl: *mut *mut u8,
    pp_sd: *mut *mut u8,
) -> u32 {
    GetSecurityInfo(0, obj_type, sec_info, ppsid_owner, ppsid_group, pp_dacl, pp_sacl, pp_sd)
}

pub extern "win64" fn GetNamedSecurityInfoA(
    _name: *const u8,
    obj_type: u32,
    sec_info: u32,
    ppsid_owner: *mut *mut u8,
    ppsid_group: *mut *mut u8,
    pp_dacl: *mut *mut u8,
    pp_sacl: *mut *mut u8,
    pp_sd: *mut *mut u8,
) -> u32 {
    GetSecurityInfo(0, obj_type, sec_info, ppsid_owner, ppsid_group, pp_dacl, pp_sacl, pp_sd)
}

pub extern "win64" fn DuplicateToken(existing: usize, _level: u32, out_dup: *mut usize) -> i32 {
    if out_dup.is_null() { return 0; }
    unsafe { *out_dup = if existing != 0 { existing } else { 0x7001 } };
    1
}

pub extern "win64" fn DuplicateTokenEx(
    existing: usize,
    _access: u32,
    _attrs: *mut c_void,
    _level: u32,
    _tok_type: u32,
    out_dup: *mut usize,
) -> i32 {
    DuplicateToken(existing, _level, out_dup)
}

pub fn register_symbols(reg: &SymbolRegistry) {
    reg.register_many(
        "advapi32.dll",
        &[
            ("RegOpenKeyExW", RegOpenKeyExW as *const () as usize),
            ("RegOpenKeyExA", RegOpenKeyExA as *const () as usize),
            ("RegCreateKeyExW", RegCreateKeyExW as *const () as usize),
            ("RegCreateKeyExA", RegCreateKeyExA as *const () as usize),
            ("RegSetValueExW", RegSetValueExW as *const () as usize),
            ("RegSetValueExA", RegSetValueExA as *const () as usize),
            ("RegQueryValueExW", RegQueryValueExW as *const () as usize),
            ("RegQueryValueExA", RegQueryValueExA as *const () as usize),
            ("RegDeleteValueW", RegDeleteValueW as *const () as usize),
            ("RegEnumValueW", RegEnumValueW as *const () as usize),
            ("RegCloseKey", RegCloseKey as *const () as usize),
            ("GetUserNameW", GetUserNameW as *const () as usize),
            ("GetUserNameA", GetUserNameA as *const () as usize),
            ("SystemFunction036", SystemFunction036 as *const () as usize),
            ("CryptAcquireContextW", CryptAcquireContextW as *const () as usize),
            ("CryptAcquireContextA", CryptAcquireContextA as *const () as usize),
            ("CryptGenRandom", CryptGenRandom as *const () as usize),
            ("CryptReleaseContext", CryptReleaseContext as *const () as usize),
            ("CryptCreateHash", CryptCreateHash as *const () as usize),
            ("CryptHashData", CryptHashData as *const () as usize),
            ("CryptGetHashParam", CryptGetHashParam as *const () as usize),
            ("CryptDestroyHash", CryptDestroyHash as *const () as usize),
            ("GetTokenInformation", GetTokenInformation as *const () as usize),
            ("DuplicateToken", DuplicateToken as *const () as usize),
            ("DuplicateTokenEx", DuplicateTokenEx as *const () as usize),
            ("GetSecurityInfo", GetSecurityInfo as *const () as usize),
            ("GetNamedSecurityInfoW", GetNamedSecurityInfoW as *const () as usize),
            ("GetNamedSecurityInfoA", GetNamedSecurityInfoA as *const () as usize),
            ("EqualSid", EqualSid as *const () as usize),
            ("IsValidSid", IsValidSid as *const () as usize),
            ("GetLengthSid", GetLengthSid as *const () as usize),
            ("CopySid", CopySid as *const () as usize),
        ],
    );
}

}
pub use __win_abi_impl::*;
