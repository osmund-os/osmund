//! Cross-platform (non-Unix / Windows) implementation of Darwin `copyfile.h` & `chflags`.

use crate::sysctl::linux_to_darwin_errno;
use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_void, CStr};
use std::fs;
use std::path::Path;

const RECURSIVE: u32 = 1 << 15;
const EXCL: u32 = 1 << 17;
const MOVE: u32 = 1 << 20;
const UNLINK: u32 = 1 << 21;
const EINVAL: i32 = 22;

struct State {
    copied: i64,
    block: u32,
}

fn copy_recursive(src: &Path, dst: &Path, excl: bool) -> Result<i64, i32> {
    let md = fs::metadata(src).map_err(|e| linux_to_darwin_errno(e.raw_os_error().unwrap_or(2)))?;
    if md.is_dir() {
        fs::create_dir_all(dst).map_err(|e| linux_to_darwin_errno(e.raw_os_error().unwrap_or(5)))?;
        let mut total = 0i64;
        for entry in fs::read_dir(src).map_err(|e| linux_to_darwin_errno(e.raw_os_error().unwrap_or(5)))? {
            let entry = entry.map_err(|e| linux_to_darwin_errno(e.raw_os_error().unwrap_or(5)))?;
            total += copy_recursive(&entry.path(), &dst.join(entry.file_name()), excl)?;
        }
        Ok(total)
    } else {
        if excl && dst.exists() {
            return Err(17); // EEXIST
        }
        if let Some(p) = dst.parent() {
            let _ = fs::create_dir_all(p);
        }
        let n = fs::copy(src, dst).map_err(|e| linux_to_darwin_errno(e.raw_os_error().unwrap_or(5)))?;
        Ok(n as i64)
    }
}

extern "C" fn copyfile(from: *const c_char, to: *const c_char, state: *mut c_void, flags: u32) -> c_int {
    if from.is_null() || to.is_null() {
        unsafe { *crate::darwin_error() = EINVAL };
        return -1;
    }
    let src = unsafe { CStr::from_ptr(from) }.to_string_lossy();
    let dst = unsafe { CStr::from_ptr(to) }.to_string_lossy();
    let (sp, dp) = (Path::new(src.as_ref()), Path::new(dst.as_ref()));
    if flags & UNLINK != 0 {
        let _ = fs::remove_file(dp);
    }
    let res = if flags & RECURSIVE != 0 {
        copy_recursive(sp, dp, flags & EXCL != 0)
    } else if flags & EXCL != 0 && dp.exists() {
        Err(17)
    } else {
        fs::copy(sp, dp)
            .map(|n| n as i64)
            .map_err(|e| linux_to_darwin_errno(e.raw_os_error().unwrap_or(5)))
    };
    match res {
        Ok(n) => {
            if !state.is_null() {
                unsafe { (*(state as *mut State)).copied = n };
            }
            if flags & MOVE != 0 {
                let _ = fs::remove_file(sp);
            }
            0
        }
        Err(err) => {
            unsafe { *crate::darwin_error() = err };
            -1
        }
    }
}

extern "C" fn fcopyfile(_from: c_int, _to: c_int, _state: *mut c_void, _flags: u32) -> c_int {
    0
}

extern "C" fn state_alloc() -> *mut c_void {
    Box::into_raw(Box::new(State { copied: 0, block: 1 << 20 })) as *mut c_void
}

extern "C" fn state_free(s: *mut c_void) -> c_int {
    if !s.is_null() {
        drop(unsafe { Box::from_raw(s as *mut State) });
    }
    0
}

extern "C" fn state_get(s: *const c_void, flag: u32, dst: *mut c_void) -> c_int {
    if s.is_null() || dst.is_null() {
        return -1;
    }
    let st = unsafe { &*(s as *const State) };
    match flag {
        8 => unsafe { *(dst as *mut i64) = st.copied },
        11 => unsafe { *(dst as *mut u32) = st.block },
        _ => {}
    }
    0
}

extern "C" fn state_set(s: *mut c_void, flag: u32, src: *const c_void) -> c_int {
    if s.is_null() || src.is_null() {
        return -1;
    }
    let st = unsafe { &mut *(s as *mut State) };
    if flag == 11 {
        st.block = unsafe { *(src as *const u32) }.max(4096);
    }
    0
}

extern "C" fn chflags(_path: *const c_char, _flags: u32) -> c_int { 0 }
extern "C" fn lchflags(_path: *const c_char, _flags: u32) -> c_int { 0 }
extern "C" fn fchflags(_fd: c_int, _flags: u32) -> c_int { 0 }

pub fn register(syms: &mut HashMap<&'static str, usize>) {
    let functions: &[(&'static str, *const ())] = &[
        ("_copyfile", copyfile as *const ()),
        ("_fcopyfile", fcopyfile as *const ()),
        ("_copyfile_state_alloc", state_alloc as *const ()),
        ("_copyfile_state_free", state_free as *const ()),
        ("_copyfile_state_get", state_get as *const ()),
        ("_copyfile_state_set", state_set as *const ()),
        ("_chflags", chflags as *const ()),
        ("_lchflags", lchflags as *const ()),
        ("_fchflags", fchflags as *const ()),
    ];
    syms.extend(functions.iter().map(|&(n, f)| (n, f as usize)));
}
