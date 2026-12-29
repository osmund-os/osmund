//! Core Win32 FFI bindings and dynamic DLL symbol helper (zero third-party crates).

#![allow(non_snake_case, non_camel_case_types, dead_code)]

use crate::spec::to_wide;
use std::ffi::{c_char, c_void, CString};

pub type HANDLE = *mut c_void;
pub type HMODULE = *mut c_void;
pub type HINSTANCE = *mut c_void;
pub type HWND = *mut c_void;
pub type HDC = *mut c_void;
pub type HICON = *mut c_void;
pub type HCURSOR = *mut c_void;
pub type HBRUSH = *mut c_void;
pub type HMENU = *mut c_void;
pub type HMONITOR = *mut c_void;
pub type HGLOBAL = *mut c_void;
pub type BOOL = i32;
pub type DWORD = u32;
pub type WORD = u16;
pub type UINT = u32;
pub type LONG = i32;
pub type HRESULT = i32;
pub type NTSTATUS = i32;
pub type WPARAM = usize;
pub type LPARAM = isize;
pub type LRESULT = isize;
pub type ATOM = u16;

pub const INVALID_HANDLE_VALUE: HANDLE = (-1isize) as HANDLE;
pub const FALSE: BOOL = 0;
pub const TRUE: BOOL = 1;
pub const INFINITE: DWORD = 0xFFFF_FFFF;
pub const WAIT_OBJECT_0: DWORD = 0;
pub const WAIT_TIMEOUT: DWORD = 0x0000_0102;

#[link(name = "kernel32")]
unsafe extern "system" {
    pub fn LoadLibraryW(lpLibFileName: *const u16) -> HMODULE;
    pub fn GetProcAddress(hModule: HMODULE, lpProcName: *const c_char) -> *mut c_void;
    pub fn FreeLibrary(hLibModule: HMODULE) -> BOOL;
    pub fn GetModuleHandleW(lpModuleName: *const u16) -> HMODULE;
    pub fn GetLastError() -> DWORD;
    pub fn CloseHandle(hObject: HANDLE) -> BOOL;
    pub fn GetCurrentProcess() -> HANDLE;
    pub fn GetCurrentProcessId() -> DWORD;
    pub fn DuplicateHandle(
        hSourceProcessHandle: HANDLE,
        hSourceHandle: HANDLE,
        hTargetProcessHandle: HANDLE,
        lpTargetHandle: *mut HANDLE,
        dwDesiredAccess: DWORD,
        bInheritHandle: BOOL,
        dwOptions: DWORD,
    ) -> BOOL;
}

/// Helper to dynamically load a Windows DLL by UTF-8 name.
pub fn load_dll(name: &str) -> Option<HMODULE> {
    let w = to_wide(name);
    let h = unsafe { LoadLibraryW(w.as_ptr()) };
    (!h.is_null()).then_some(h)
}

/// Helper to resolve an exported ASCII symbol from a loaded Windows DLL.
pub fn get_proc(module: HMODULE, name: &str) -> Option<*mut c_void> {
    if module.is_null() {
        return None;
    }
    let c = CString::new(name).ok()?;
    let p = unsafe { GetProcAddress(module, c.as_ptr()) };
    (!p.is_null()).then_some(p)
}
