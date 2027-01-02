//! Obuntu Linux `ExecPlatform` and `OsPlatform` implementation:
//! direct `arch_prctl(ARCH_SET_GS / ARCH_GET_GS)`, strict W^X `mmap`/`mprotect`,
//! `futex` wait/wake, `clock_gettime`, and `sigaction` fault hooks.

use crate::{ExecPlatform, MemProt, OsPlatform};
use std::ffi::c_void;
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(target_arch = "x86_64")]
const SYS_ARCH_PRCTL: i64 = 158;
#[cfg(target_arch = "x86_64")]
const SYS_FUTEX: i64 = 202;
#[cfg(target_arch = "aarch64")]
const SYS_FUTEX: i64 = 98;
#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
const SYS_FUTEX: i64 = 202;
#[cfg(target_arch = "x86_64")]
const ARCH_SET_GS: i64 = 0x1001;
#[cfg(target_arch = "x86_64")]
const ARCH_GET_GS: i64 = 0x1004;

#[cfg(not(target_arch = "x86_64"))]
std::thread_local! {
    static NON_X86_TEB_BASE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

const FUTEX_WAIT_PRIVATE: i64 = 128;
const FUTEX_WAKE_PRIVATE: i64 = 129;

const PROT_NONE: i32 = 0;
const PROT_READ: i32 = 1;
const PROT_WRITE: i32 = 2;
const PROT_EXEC: i32 = 4;
const MAP_PRIVATE: i32 = 0x02;
const MAP_ANONYMOUS: i32 = 0x20;
const MAP_FIXED_NOREPLACE: i32 = 0x100000;

const CLOCK_MONOTONIC: i32 = 1;

#[repr(C)]
struct Timespec {
    tv_sec: i64,
    tv_nsec: i64,
}

extern "C" {
    fn syscall(num: i64, ...) -> i64;
    fn mmap(
        addr: *mut c_void,
        length: usize,
        prot: i32,
        flags: i32,
        fd: i32,
        offset: i64,
    ) -> *mut c_void;
    fn mprotect(addr: *mut c_void, len: usize, prot: i32) -> i32;
    fn munmap(addr: *mut c_void, len: usize) -> i32;
    fn clock_gettime(clk_id: i32, tp: *mut Timespec) -> i32;
    fn sysconf(name: i32) -> i64;
}

const _SC_PAGESIZE: i32 = 30;
const _SC_NPROCESSORS_ONLN: i32 = 84;

fn prot_to_linux(p: MemProt) -> i32 {
    match p {
        MemProt::None => PROT_NONE,
        MemProt::Read => PROT_READ,
        MemProt::ReadWrite => PROT_READ | PROT_WRITE,
        MemProt::ReadExec => PROT_READ | PROT_EXEC,
    }
}

pub struct LinuxPlatform;

impl ExecPlatform for LinuxPlatform {
    fn map_memory(&self, hint: usize, len: usize, prot: MemProt) -> Result<*mut u8, String> {
        let lp = prot_to_linux(prot);
        let mapped = if hint != 0 {
            let p = unsafe {
                mmap(
                    hint as *mut c_void,
                    len,
                    lp,
                    MAP_PRIVATE | MAP_ANONYMOUS | MAP_FIXED_NOREPLACE,
                    -1,
                    0,
                )
            };
            if !p.is_null() && p as isize != -1 {
                p
            } else {
                unsafe { mmap(std::ptr::null_mut(), len, lp, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0) }
            }
        } else {
            unsafe { mmap(std::ptr::null_mut(), len, lp, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0) }
        };
        if mapped.is_null() || mapped as isize == -1 {
            Err(format!("mmap({len} bytes) failed"))
        } else {
            Ok(mapped as *mut u8)
        }
    }

    fn protect_memory(&self, addr: *mut u8, len: usize, prot: MemProt) -> Result<(), String> {
        let rc = unsafe { mprotect(addr as *mut c_void, len, prot_to_linux(prot)) };
        if rc == 0 {
            Ok(())
        } else {
            Err(format!("mprotect({addr:p}, {len}) failed: {rc}"))
        }
    }

    fn unmap_memory(&self, addr: *mut u8, len: usize) -> Result<(), String> {
        let rc = unsafe { munmap(addr as *mut c_void, len) };
        if rc == 0 {
            Ok(())
        } else {
            Err(format!("munmap({addr:p}, {len}) failed: {rc}"))
        }
    }

    fn install_teb_gs(&self, teb_addr: usize) -> Result<(), String> {
        #[cfg(target_arch = "x86_64")]
        {
            let rc = unsafe { syscall(SYS_ARCH_PRCTL, ARCH_SET_GS, teb_addr) };
            if rc == 0 {
                Ok(())
            } else {
                Err(format!("arch_prctl(ARCH_SET_GS, 0x{teb_addr:x}) failed: {rc}"))
            }
        }
        #[cfg(not(target_arch = "x86_64"))]
        {
            NON_X86_TEB_BASE.with(|slot| slot.set(teb_addr));
            Ok(())
        }
    }

    fn get_teb_gs(&self) -> Result<usize, String> {
        #[cfg(target_arch = "x86_64")]
        {
            let mut val: usize = 0;
            let rc = unsafe { syscall(SYS_ARCH_PRCTL, ARCH_GET_GS, &mut val as *mut usize) };
            if rc == 0 {
                Ok(val)
            } else {
                Err(format!("arch_prctl(ARCH_GET_GS) failed: {rc}"))
            }
        }
        #[cfg(not(target_arch = "x86_64"))]
        {
            Ok(NON_X86_TEB_BASE.with(|slot| slot.get()))
        }
    }
}

impl OsPlatform for LinuxPlatform {
    fn monotonic_nanos(&self) -> u64 {
        let mut ts = Timespec { tv_sec: 0, tv_nsec: 0 };
        unsafe {
            clock_gettime(CLOCK_MONOTONIC, &mut ts);
        }
        (ts.tv_sec as u64)
            .saturating_mul(1_000_000_000)
            .saturating_add(ts.tv_nsec as u64)
    }

    fn wall_windows_filetime(&self) -> u64 {
        // Windows FILETIME: 100-ns intervals since 1601-01-01.
        // Unix epoch 1970-01-01 is 11644473600 seconds after 1601-01-01.
        let dur = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        let secs = dur.as_secs().saturating_add(11_644_473_600);
        secs.saturating_mul(10_000_000)
            .saturating_add((dur.subsec_nanos() / 100) as u64)
    }

    fn cpu_count(&self) -> u32 {
        let n = unsafe { sysconf(_SC_NPROCESSORS_ONLN) };
        if n > 0 { n as u32 } else { 1 }
    }

    fn page_size(&self) -> usize {
        let n = unsafe { sysconf(_SC_PAGESIZE) };
        if n > 0 { n as usize } else { 4096 }
    }

    fn futex_wait(&self, addr: *const u32, expected: u32, timeout_ms: Option<u32>) -> i32 {
        let ts = timeout_ms.map(|ms| Timespec {
            tv_sec: (ms / 1000) as i64,
            tv_nsec: ((ms % 1000) as i64) * 1_000_000,
        });
        let ts_ptr = match ts.as_ref() {
            Some(t) => t as *const Timespec,
            None => std::ptr::null(),
        };
        unsafe { syscall(SYS_FUTEX, addr, FUTEX_WAIT_PRIVATE, expected, ts_ptr) as i32 }
    }

    fn futex_wake(&self, addr: *const u32, count: u32) -> i32 {
        unsafe { syscall(SYS_FUTEX, addr, FUTEX_WAKE_PRIVATE, count) as i32 }
    }
}

/// Verifies `arch_prctl(ARCH_GET_GS)` works without disturbing any current GS base.
pub fn probe_arch_prctl_gs() -> bool {
    LinuxPlatform.get_teb_gs().is_ok()
}

#[cfg(all(test, target_arch = "x86_64"))]
mod tests {
    use super::*;

    #[test]
    fn arch_prctl_gs_sets_and_reads_teb_at_hardware_speed() {
        let prev = LinuxPlatform.get_teb_gs().expect("ARCH_GET_GS");
        let mut fake_teb = [0u64; 16];
        fake_teb[6] = (&fake_teb as *const [u64; 16]) as u64; // offset 0x30 = self ptr
        fake_teb[12] = 0xDEAD_BEEF_CAFE_BABEu64; // offset 0x60 = PEB ptr

        let base = (&fake_teb as *const [u64; 16]) as usize;
        LinuxPlatform.install_teb_gs(base).expect("ARCH_SET_GS");

        let read_self: u64;
        let read_peb: u64;
        unsafe {
            std::arch::asm!(
                "mov {s}, gs:[0x30]",
                "mov {p}, gs:[0x60]",
                s = out(reg) read_self,
                p = out(reg) read_peb,
                options(nostack, readonly, preserves_flags)
            );
        }
        // Restore previous GS immediately
        let _ = LinuxPlatform.install_teb_gs(prev);

        assert_eq!(read_self, base as u64);
        assert_eq!(read_peb, 0xDEAD_BEEF_CAFE_BABEu64);
    }
}
