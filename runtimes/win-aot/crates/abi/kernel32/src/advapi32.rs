//! Native `extern "win64"` `advapi32.dll` (Registry APIs, `GetUserName`, `CryptGenRandom`, `RtlGenRandom`).

use obuntu_win_platform::linux_security::OpenSsl3;
use obuntu_win_runtime::apiset::SymbolRegistry;
use obuntu_win_runtime::registry::RegValue;
use obuntu_win_runtime::vfs::{read_cstr, read_utf16z, write_cstr, write_utf16z};
use obuntu_win_runtime::WinRuntime;
use std::ffi::c_void;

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
        ],
    );
}
