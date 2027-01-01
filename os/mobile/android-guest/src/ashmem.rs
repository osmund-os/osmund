//! Loaded into every program of a stock Android image, in place of a kernel patch.
//!
//! Android's library uses ordinary shared memory (memfd) only if the kernel answers the old "ashmem"
//! questions on it, which kernels outside Android do not. This answers them. Our own image does not need
//! it: there the library is built to use memfd directly.
//!
//! It also answers for the kernel's BPF tables, which Android's own firewall keeps and the sandbox
//! refuses, and for clocks that wake the phone. The tables look empty and accept everything. The real firewall is the phone's, outside.
#![no_std]
#![allow(clippy::missing_safety_doc)]

use core::arch::asm;
use core::ffi::{c_int, c_long, c_void};

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}

extern "C" {
    fn __errno() -> *mut c_int;
}

#[cfg(target_arch = "aarch64")]
mod nr {
    pub const IOCTL: usize = 29;
    pub const FCNTL: usize = 25;
    pub const FTRUNCATE: usize = 46;
    pub const LSEEK: usize = 62;
    pub const OPENAT: usize = 56;
    pub const PREAD: usize = 67;
    pub const TIMERFD: usize = 85;
    pub const BPF: usize = 280;
}
#[cfg(target_arch = "x86_64")]
mod nr {
    pub const IOCTL: usize = 16;
    pub const FCNTL: usize = 72;
    pub const FTRUNCATE: usize = 77;
    pub const LSEEK: usize = 8;
    pub const OPENAT: usize = 257;
    pub const PREAD: usize = 17;
    pub const TIMERFD: usize = 283;
    pub const BPF: usize = 321;
}

unsafe fn call(n: usize, a: usize, b: usize, c: usize) -> isize {
    call6(n, a, b, c, 0, 0, 0)
}

#[inline(always)]
unsafe fn call6(n: usize, a: usize, b: usize, c: usize, d: usize, e: usize, f: usize) -> isize {
    let r: isize;
    #[cfg(target_arch = "aarch64")]
    asm!("svc 0", in("x8") n, inlateout("x0") a => r, in("x1") b, in("x2") c, in("x3") d, in("x4") e,
         in("x5") f, options(nostack));
    #[cfg(target_arch = "x86_64")]
    asm!("syscall", inlateout("rax") n => r, in("rdi") a, in("rsi") b, in("rdx") c, in("r10") d, in("r8") e,
         in("r9") f, out("rcx") _, out("r11") _, options(nostack));
    r
}

unsafe fn done(r: isize) -> c_int {
    if (-4095..0).contains(&r) {
        *__errno() = -r as c_int;
        return -1;
    }
    r as c_int
}

const ADD_SEALS: usize = 1033;
const GET_SEALS: usize = 1034;
const SEAL_FUTURE_WRITE: usize = 0x10;

/// `osmund-guest` leaves a small file for each table of Android's network: how big its keys and values are.
const TABLES: &[u8] = b"/dev/osmund-tables/";

unsafe fn open_table(mut path: *const u8) -> isize {
    // .../map_netd_configuration_map: only the last part matters
    let mut name = path;
    while *path != 0 {
        path = path.add(1);
        if *path == b'/' {
            name = path.add(1);
        }
    }
    let mut to = [0u8; 160];
    to[..TABLES.len()].copy_from_slice(TABLES);
    for place in &mut to[TABLES.len()..159] {
        *place = *name;
        if *name == 0 {
            return call6(nr::OPENAT, -100isize as usize, to.as_ptr() as usize, 0x8_0002, 0, 0, 0);
        }
        name = name.add(1);
    }
    -2
}

/// "What is this table?": its number, and the two sizes.
unsafe fn about(ask: *const u32) -> isize {
    let (fd, size, to) = (*ask as usize, *ask.add(1), *ask.add(2).cast::<*mut u32>());
    let mut it = [0u32; 3];
    if size < 16 || call6(nr::PREAD, fd, it.as_mut_ptr() as usize, 12, 0, 0, 0) != 12 {
        return -22;
    }
    for (i, n) in [it[0], 1, it[1], it[2]].into_iter().enumerate() {
        *to.add(i) = n;
    }
    0
}

/// One value. A table of fixed size (kind 2) always has them all, as zeros. The others are empty.
unsafe fn look_up(ask: *const u32) -> isize {
    let (fd, to) = (*ask as usize, *ask.add(4).cast::<*mut u8>());
    let mut it = [0u32; 3];
    if call6(nr::PREAD, fd, it.as_mut_ptr() as usize, 12, 0, 0, 0) != 12 || it[0] != 2 {
        return -2;
    }
    for i in 0..it[2] as usize {
        *to.add(i) = 0;
    }
    0
}

/// Android's libraries ask for BPF through this one function of its C library.
#[no_mangle]
pub unsafe extern "C" fn syscall(n: c_long, a: usize, b: usize, c: usize, d: usize, e: usize, f: usize) -> c_long {
    let r = if n as usize == nr::BPF {
        match a {
            // Other users of BPF carry on without it if they are told so
            7 => open_table(*(b as *const *const u8)),
            15 => about(b as *const u32),
            1 => look_up(b as *const u32),
            4 | 21 => -2, // nothing there
            2 | 3 => 0,
            8 | 9 => 0,
            _ => -1,
        }
    } else {
        call6(n as usize, a, b, c, d, e, f)
    };
    if (-4095..0).contains(&r) {
        *__errno() = -r as c_int;
        return -1;
    }
    r as c_long
}

/// Android's alarms ask for a clock that wakes the phone, which the phone keeps to itself. An ordinary one
/// of the same kind rings all the same, whenever the phone is awake.
#[no_mangle]
pub unsafe extern "C" fn timerfd_create(clock: c_int, flags: c_int) -> c_int {
    let clock = match clock {
        8 => 0,
        9 => 7,
        other => other,
    };
    done(call(nr::TIMERFD, clock as usize, flags as usize, 0))
}

#[no_mangle]
pub unsafe extern "C" fn ioctl(fd: c_int, request: c_int, arg: *mut c_void) -> c_int {
    let (f, what) = (fd as usize, request as u32);
    // 'w' and a small number: only ashmem uses these
    if what >> 8 & 0xff == 0x77 && what & 0xff <= 10 {
        // Only shared memory has seals
        if call(nr::FCNTL, f, GET_SEALS, 0) >= 0 {
            return match what & 0xff {
                3 => done(call(nr::FTRUNCATE, f, arg as usize, 0)),
                // Its size, without moving anybody's place in it for long
                4 => {
                    let here = call(nr::LSEEK, f, 0, 1);
                    let end = call(nr::LSEEK, f, 0, 2);
                    call(nr::LSEEK, f, here as usize, 0);
                    done(end)
                }
                // May it be written from now on?
                5 if arg as usize & 2 == 0 => done(call(nr::FCNTL, f, ADD_SEALS, SEAL_FUTURE_WRITE)),
                6 => 1 | 4 | if call(nr::FCNTL, f, GET_SEALS, 0) as usize & SEAL_FUTURE_WRITE == 0 { 2 } else { 0 },
                _ => 0,
            };
        }
    }
    done(call(nr::IOCTL, f, what as usize, arg as usize))
}

const _: () = assert!(size_of::<c_long>() == 8);
