//! The few C functions both programs use, from Android's own C library.
#![allow(dead_code)]
use core::ffi::{c_char, c_int, c_long, c_void, CStr};

extern "C" {
    pub fn __errno() -> *mut c_int;
    pub fn _exit(code: c_int) -> !;
    pub fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    pub fn malloc(size: usize) -> *mut c_void;
    pub fn aligned_alloc(align: usize, size: usize) -> *mut c_void;
    pub fn free(p: *mut c_void);
    pub fn strdup(s: *const c_char) -> *mut c_char;
    pub fn syscall(number: c_long, ...) -> c_long;
    pub fn open(path: *const c_char, flags: c_int, ...) -> c_int;
    pub fn close(fd: c_int) -> c_int;
    pub fn read(fd: c_int, buf: *mut c_void, n: usize) -> isize;
    pub fn write(fd: c_int, buf: *const c_void, n: usize) -> isize;
    pub fn unlink(path: *const c_char) -> c_int;
    pub fn rename(from: *const c_char, to: *const c_char) -> c_int;
    pub fn fsync(fd: c_int) -> c_int;
    pub fn pipe2(fds: *mut c_int, flags: c_int) -> c_int;
    pub fn socket(domain: c_int, kind: c_int, protocol: c_int) -> c_int;
    pub fn bind(fd: c_int, address: *const c_void, length: u32) -> c_int;
    pub fn listen(fd: c_int, backlog: c_int) -> c_int;
    pub fn accept4(fd: c_int, address: *mut c_void, length: *mut u32, flags: c_int) -> c_int;
    pub fn poll(fds: *mut PollFd, n: u64, timeout: c_int) -> c_int;
    pub fn umask(mask: u32) -> u32;
    pub fn clock_gettime(clock: c_int, time: *mut [i64; 2]) -> c_int;
    pub fn getrandom(buf: *mut c_void, n: usize, flags: u32) -> isize;
    fn memcmp(a: *const c_void, b: *const c_void, n: usize) -> c_int;
    pub fn signal(number: c_int, handler: usize) -> usize;
}

#[repr(C)]
pub struct PollFd {
    pub fd: c_int,
    pub events: i16,
    pub revents: i16,
}

pub const O_RDWR: c_int = 2;
pub const O_CLOEXEC: c_int = 0o2000000;

pub fn errno() -> c_int {
    unsafe { *__errno() }
}

/// Straight to the kernel's ioctl, past our own stand-in for the C one.
pub fn ioctl(fd: c_int, request: u32, arg: *mut c_void) -> c_int {
    const NR_IOCTL: c_long = 29;
    unsafe { syscall(NR_IOCTL, fd as c_long, request as c_long, arg) as c_int }
}

pub fn bytes<'a>(s: *const c_char) -> &'a [u8] {
    if s.is_null() {
        return b"";
    }
    unsafe { CStr::from_ptr(s) }.to_bytes()
}

/// The compiler asks for this old name, which Android's library has only in its headers.
#[no_mangle]
unsafe extern "C" fn bcmp(a: *const c_void, b: *const c_void, n: usize) -> c_int {
    memcmp(a, b, n)
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    let text = b"fingerprint: internal error\n";
    unsafe {
        write(2, text.as_ptr().cast(), text.len());
        _exit(70)
    }
}
