//! Kernel calls that have no safe wrapper elsewhere: the only file in this crate that may use unsafe.
#![allow(unsafe_code)]

use std::fs::{File, OpenOptions};
use std::io;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};

use nix::libc;

fn result(code: i32) -> io::Result<i32> {
    if code < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(code)
    }
}

/// The modem's state as its driver sees it: 0 is off, 3 starting, 4 running, the rest are crashes.
pub fn modem_state(boot: &File) -> io::Result<i32> {
    // SAFETY: this call takes no argument and returns a number.
    result(unsafe { libc::ioctl(boot.as_raw_fd(), 0x6f27 as _) })
}

/// Cuts the modem's power. The driver does nothing unless its `allow_poweroff` is on.
pub fn modem_off(boot: &File) -> io::Result<()> {
    // SAFETY: this call takes no argument.
    result(unsafe { libc::ioctl(boot.as_raw_fd(), 0x6f20 as _) }).map(|_| ())
}

/// Why the modem crashed: a number and the driver's words.
pub fn crash_reason(boot: &File) -> io::Result<(u32, String)> {
    #[repr(C)]
    struct Reason {
        kind: u32,
        text: [u8; 512],
    }
    let mut r = Reason {
        kind: 0,
        text: [0; 512],
    };
    // SAFETY: the kernel fills exactly this structure.
    result(unsafe { libc::ioctl(boot.as_raw_fd(), 0x8204_6f55_u32 as _, &raw mut r) })?;
    let end = r.text.iter().position(|b| *b == 0).unwrap_or(r.text.len());
    Ok((r.kind, String::from_utf8_lossy(&r.text[..end]).into_owned()))
}

/// Makes a block device refuse every write until the phone restarts.
pub fn write_protect(device: &File) -> io::Result<()> {
    let on: libc::c_int = 1;
    // SAFETY: the kernel reads one int.
    result(unsafe { libc::ioctl(device.as_raw_fd(), 0x125d as _, &raw const on) }).map(|_| ())
}

#[repr(C)]
struct LoopConfig {
    fd: u32,
    block_size: u32,
    places: [u64; 5],
    numbers: [u32; 3],
    flags: u32,
    names: [u8; 160],
    init: [u64; 2],
    spare: [u64; 8],
}

/// Gives a file a block device of its own. It goes away with its last user, so keep the returned file open
/// until the device is mounted.
pub fn loop_device(file: &File, read_only: bool) -> io::Result<(File, PathBuf)> {
    const { assert!(size_of::<LoopConfig>() == 304) };
    let control = File::open("/dev/loop-control")?;
    let mut config = LoopConfig {
        fd: file.as_raw_fd().cast_unsigned(),
        block_size: 0,
        places: [0; 5],
        numbers: [0; 3],
        flags: 4 | u32::from(read_only),
        names: [0; 160],
        init: [0; 2],
        spare: [0; 8],
    };
    loop {
        // SAFETY: this call takes no argument and returns the number of a free device.
        let n = result(unsafe { libc::ioctl(control.as_raw_fd(), 0x4c82 as _) })?;
        let path = Path::new("/dev").join(format!("loop{n}"));
        let device = OpenOptions::new()
            .read(true)
            .write(!read_only)
            .open(&path)?;
        // SAFETY: `config` is the kernel's own layout, checked above for its size.
        match result(unsafe { libc::ioctl(device.as_raw_fd(), 0x4c0a as _, &raw mut config) }) {
            Ok(_) => return Ok((device, path)),
            // Someone else was quicker
            Err(e) if e.raw_os_error() == Some(libc::EBUSY) => {}
            Err(e) => return Err(e),
        }
    }
}
