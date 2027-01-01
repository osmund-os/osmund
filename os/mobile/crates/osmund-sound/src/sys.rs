//! The sound card's kernel calls: the only file in this crate that may use unsafe.
#![allow(unsafe_code)]

use std::fs::File;
use std::io;
use std::os::fd::AsRawFd;

use nix::libc;

pub const ID: usize = 64;

/// Calls that hand the kernel one flat block with no pointer in it that the kernel would follow.
#[derive(Clone, Copy)]
pub enum Block {
    Info,
    Read,
    Write,
    HwParams,
}

/// Calls without data.
#[derive(Clone, Copy)]
pub enum Plain {
    Prepare,
    Start,
    Drop,
}

const fn both(group: u8, number: u8, size: usize) -> u32 {
    (3 << 30) | ((size as u32) << 16) | ((group as u32) << 8) | number as u32
}

impl Block {
    pub const fn size(self) -> usize {
        match self {
            Self::Info => 272,
            Self::Read | Self::Write => 1224,
            Self::HwParams => 608,
        }
    }
    const fn request(self) -> u32 {
        match self {
            Self::Info => both(b'U', 0x11, self.size()),
            Self::Read => both(b'U', 0x12, self.size()),
            Self::Write => both(b'U', 0x13, self.size()),
            Self::HwParams => both(b'A', 0x11, self.size()),
        }
    }
}

fn result(code: i32) -> io::Result<()> {
    if code < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

pub fn block(device: &File, call: Block, data: &mut [u8]) -> io::Result<()> {
    assert_eq!(data.len(), call.size());
    // SAFETY: the request number carries the block's size, `data` is exactly that long, and none of
    // these calls follows a pointer inside the block.
    result(unsafe { libc::ioctl(device.as_raw_fd(), call.request() as _, data.as_mut_ptr()) })
}

pub fn plain(device: &File, call: Plain) -> io::Result<()> {
    let number = match call {
        Plain::Prepare => 0x40,
        Plain::Start => 0x42,
        Plain::Drop => 0x43,
    };
    let request = (u32::from(b'A') << 8) | number;
    // SAFETY: these calls take no argument.
    result(unsafe { libc::ioctl(device.as_raw_fd(), request as _) })
}

#[repr(C)]
struct List {
    offset: u32,
    space: u32,
    used: u32,
    count: u32,
    ids: *mut u8,
    spare: [u8; 50],
}

/// Fills `ids` with control ids from `offset` on. Returns how many were filled and how many there are.
pub fn list(device: &File, offset: u32, ids: &mut [u8]) -> io::Result<(usize, usize)> {
    let mut list = List {
        offset,
        space: (ids.len() / ID) as u32,
        used: 0,
        count: 0,
        ids: ids.as_mut_ptr(),
        spare: [0; 50],
    };
    let request = both(b'U', 0x10, size_of::<List>());
    // SAFETY: `list` is the kernel's own layout, and it writes at most `space` ids of 64 bytes to `ids`,
    // which has room for them.
    result(unsafe { libc::ioctl(device.as_raw_fd(), request as _, &raw mut list) })?;
    Ok((list.used as usize, list.count as usize))
}
