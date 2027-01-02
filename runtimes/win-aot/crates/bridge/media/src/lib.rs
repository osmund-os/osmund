//! Media Foundation (`mfplat.dll`) & DirectShow (`quartz.dll`) bridge backed by
//! native Obuntu hardware video decode (`NVDEC` / `VA-API`).

#![allow(non_snake_case, non_camel_case_types)]

#[obuntu_win_abi_macro::win_abi_mod]
mod __win_abi_impl {
#[cfg(target_os = "linux")]
use obuntu_win_platform::linux_media::{probe_media, HardwareDecodeSession, VideoCodec};
use obuntu_win_runtime::apiset::SymbolRegistry;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

const S_OK: i32 = 0;
const E_INVALIDARG: i32 = 0x8007_0057u32 as i32;

static MF_STARTED: AtomicBool = AtomicBool::new(false);

#[repr(C)]
struct MfBufferVtbl {
    qi: extern "win64" fn(*mut MfBufferObj, *const c_void, *mut *mut c_void) -> i32,
    add_ref: extern "win64" fn(*mut MfBufferObj) -> u32,
    release: extern "win64" fn(*mut MfBufferObj) -> u32,
    lock: extern "win64" fn(*mut MfBufferObj, *mut *mut u8, *mut u32, *mut u32) -> i32,
    unlock: extern "win64" fn(*mut MfBufferObj) -> i32,
    get_current_length: extern "win64" fn(*mut MfBufferObj, *mut u32) -> i32,
    set_current_length: extern "win64" fn(*mut MfBufferObj, u32) -> i32,
    get_max_length: extern "win64" fn(*mut MfBufferObj, *mut u32) -> i32,
}

#[repr(C)]
struct MfBufferObj {
    vtbl: *const MfBufferVtbl,
    refs: AtomicU32,
    data: Vec<u8>,
    cur_len: u32,
}

extern "win64" fn buf_qi(this: *mut MfBufferObj, _: *const c_void, out: *mut *mut c_void) -> i32 {
    buf_addref(this);
    unsafe { *out = this as *mut c_void };
    S_OK
}
extern "win64" fn buf_addref(this: *mut MfBufferObj) -> u32 {
    unsafe { (*this).refs.fetch_add(1, Ordering::Relaxed) + 1 }
}
extern "win64" fn buf_release(this: *mut MfBufferObj) -> u32 {
    let prev = unsafe { (*this).refs.fetch_sub(1, Ordering::AcqRel) };
    if prev <= 1 { let _ = unsafe { Box::from_raw(this) }; 0 } else { prev - 1 }
}
extern "win64" fn buf_lock(this: *mut MfBufferObj, out_ptr: *mut *mut u8, max_len: *mut u32, cur_len: *mut u32) -> i32 {
    let obj = unsafe { &mut *this };
    if !out_ptr.is_null() { unsafe { *out_ptr = obj.data.as_mut_ptr() }; }
    if !max_len.is_null() { unsafe { *max_len = obj.data.len() as u32 }; }
    if !cur_len.is_null() { unsafe { *cur_len = obj.cur_len }; }
    S_OK
}
extern "win64" fn buf_unlock(_: *mut MfBufferObj) -> i32 { S_OK }
extern "win64" fn buf_get_cur(this: *mut MfBufferObj, out: *mut u32) -> i32 {
    if !out.is_null() { unsafe { *out = (*this).cur_len }; }
    S_OK
}
extern "win64" fn buf_set_cur(this: *mut MfBufferObj, len: u32) -> i32 {
    let obj = unsafe { &mut *this };
    obj.cur_len = len.min(obj.data.len() as u32);
    S_OK
}
extern "win64" fn buf_get_max(this: *mut MfBufferObj, out: *mut u32) -> i32 {
    if !out.is_null() { unsafe { *out = (*this).data.len() as u32 }; }
    S_OK
}

static MF_BUF_VTBL: MfBufferVtbl = MfBufferVtbl {
    qi: buf_qi,
    add_ref: buf_addref,
    release: buf_release,
    lock: buf_lock,
    unlock: buf_unlock,
    get_current_length: buf_get_cur,
    set_current_length: buf_set_cur,
    get_max_length: buf_get_max,
};

pub extern "win64" fn MFStartup(_version: u32, _flags: u32) -> i32 {
    #[cfg(target_os = "linux")]
    let _probe = probe_media();
    MF_STARTED.store(true, Ordering::Release);
    S_OK
}

pub extern "win64" fn MFShutdown() -> i32 {
    MF_STARTED.store(false, Ordering::Release);
    S_OK
}

pub extern "win64" fn MFCreateMemoryBuffer(max_len: u32, out: *mut *mut c_void) -> i32 {
    if out.is_null() { return E_INVALIDARG; }
    let obj = Box::new(MfBufferObj {
        vtbl: &MF_BUF_VTBL,
        refs: AtomicU32::new(1),
        data: vec![0u8; max_len as usize],
        cur_len: 0,
    });
    unsafe { *out = Box::into_raw(obj) as *mut c_void };
    S_OK
}

pub extern "win64" fn MFCreateSample(out: *mut *mut c_void) -> i32 {
    if out.is_null() { return E_INVALIDARG; }
    #[cfg(target_os = "linux")]
    {
        let sess = Box::new(HardwareDecodeSession::open(VideoCodec::H264, 1920, 1080));
        unsafe { *out = Box::into_raw(sess) as *mut c_void };
        return S_OK;
    }
    #[cfg(not(target_os = "linux"))]
    {
        MFCreateMemoryBuffer(4096, out)
    }
}

pub extern "win64" fn MFCreateMediaType(out: *mut *mut c_void) -> i32 {
    MFCreateMemoryBuffer(256, out)
}

pub fn register_symbols(reg: &SymbolRegistry) {
    reg.register_many(
        "mfplat.dll",
        &[
            ("MFStartup", MFStartup as *const () as usize),
            ("MFShutdown", MFShutdown as *const () as usize),
            ("MFCreateMemoryBuffer", MFCreateMemoryBuffer as *const () as usize),
            ("MFCreateSample", MFCreateSample as *const () as usize),
            ("MFCreateMediaType", MFCreateMediaType as *const () as usize),
        ],
    );
}

}
pub use __win_abi_impl::*;
