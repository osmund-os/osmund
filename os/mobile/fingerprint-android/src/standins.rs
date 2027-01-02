//! Loaded into each of Google's programs, in place of a few things only a full Android has.
//!
//! - SELinux. This Linux has none, and Android's service managers stop without it. Their list of who may
//!   do what is about apps, and here there are none: the private root is the boundary.
//! - Services that will never come (display, light sensor, power, statistics). Android's library waits for
//!   a missing one for seconds or for ever, so only the services that do run here are looked for.
//! - Wake locks. The phone is awake while a finger is being read.
#![no_std]
mod c;

use core::ffi::{c_char, c_int, c_void, CStr};
use core::ptr::null_mut;

const CONTEXT: &CStr = c"u:r:osmund_fingerprint:s0";
const EINVAL: c_int = 22;

/// Every service that runs in this root starts with one of these.
const HERE: [&[u8]; 5] = [
    b"android.hardware.biometrics.fingerprint.",
    b"android.hardware.gatekeeper.",
    b"android.hardware.security.keymint.",
    b"android.hardware.security.secureclock.",
    b"android.hardware.security.sharedsecret.",
];

fn fresh_context(out: *mut *mut c_char) -> c_int {
    unsafe { *out = c::strdup(CONTEXT.as_ptr()) };
    0
}

#[no_mangle]
extern "C" fn getcon(out: *mut *mut c_char) -> c_int {
    fresh_context(out)
}
#[no_mangle]
extern "C" fn getpidcon(_pid: c_int, out: *mut *mut c_char) -> c_int {
    fresh_context(out)
}
#[no_mangle]
extern "C" fn selabel_lookup(
    _: *mut c_void,
    out: *mut *mut c_char,
    _: *const c_char,
    _: c_int,
) -> c_int {
    fresh_context(out)
}
#[no_mangle]
extern "C" fn selabel_close(_: *mut c_void) {}
#[no_mangle]
extern "C" fn selinux_check_access(
    _: *const c_char,
    _: *const c_char,
    _: *const c_char,
    _: *const c_char,
    _: *mut c_void,
) -> c_int {
    0
}
#[no_mangle]
extern "C" fn selinux_status_open(_: c_int) -> c_int {
    0
}
#[no_mangle]
extern "C" fn selinux_status_updated() -> c_int {
    0
}
/// Only ever handed back to selabel_lookup and selabel_close.
fn a_handle() -> *mut c_void {
    CONTEXT.as_ptr().cast_mut().cast()
}
#[no_mangle]
extern "C" fn selinux_android_service_context_handle() -> *mut c_void {
    a_handle()
}
#[no_mangle]
extern "C" fn selinux_android_vendor_service_context_handle() -> *mut c_void {
    a_handle()
}

/// `android::IPCThreadState::getCallingSid() const`: who is asking, which the kernel can't tell us here.
#[no_mangle]
extern "C" fn _ZNK7android14IPCThreadState13getCallingSidEv(_: *const c_void) -> *const c_char {
    CONTEXT.as_ptr()
}

/// A service manager first registers in a way that makes the kernel attach each caller's SELinux context.
/// Without SELinux the kernel then fails every call. Refused here, Android falls back to the plain way.
#[no_mangle]
extern "C" fn ioctl(fd: c_int, request: c_int, arg: *mut c_void) -> c_int {
    const BINDER_SET_CONTEXT_MGR_EXT: u32 = 0x4018_620d; // _IOW('b', 13, struct flat_binder_object)
    if request as u32 == BINDER_SET_CONTEXT_MGR_EXT {
        unsafe { *c::__errno() = EINVAL };
        return -1;
    }
    c::ioctl(fd, request as u32, arg)
}

fn is_here(name: *const c_char) -> bool {
    let name = c::bytes(name);
    HERE.iter().any(|h| name.starts_with(h))
}

/// Android's own function of this name, which ours hides.
unsafe fn androids(name: &CStr) -> *mut c_void {
    const RTLD_NEXT: *mut c_void = -1isize as *mut c_void;
    c::dlsym(RTLD_NEXT, name.as_ptr())
}

fn look_for(function: &CStr, name: *const c_char) -> *mut c_void {
    if !is_here(name) {
        return null_mut();
    }
    let f = unsafe { androids(function) };
    if f.is_null() {
        return null_mut();
    }
    let f: extern "C" fn(*const c_char) -> *mut c_void = unsafe { core::mem::transmute(f) };
    f(name)
}

#[no_mangle]
extern "C" fn AServiceManager_getService(name: *const c_char) -> *mut c_void {
    look_for(c"AServiceManager_getService", name)
}
#[no_mangle]
extern "C" fn AServiceManager_checkService(name: *const c_char) -> *mut c_void {
    look_for(c"AServiceManager_checkService", name)
}
#[no_mangle]
extern "C" fn AServiceManager_waitForService(name: *const c_char) -> *mut c_void {
    look_for(c"AServiceManager_waitForService", name)
}
#[no_mangle]
extern "C" fn AServiceManager_isDeclared(name: *const c_char) -> bool {
    is_here(name)
}

#[no_mangle]
extern "C" fn acquire_wake_lock(_: c_int, id: *const c_char) -> c_int {
    c::bytes(id).len() as c_int
}
#[no_mangle]
extern "C" fn release_wake_lock(id: *const c_char) -> c_int {
    c::bytes(id).len() as c_int
}
