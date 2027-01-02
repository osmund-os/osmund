//! The kernel's camera calls. The only file in this crate with unsafe code (the CI check names it).
//!
//! The structures are written from the kernel's own headers: linux/videodev2.h, linux/v4l2-subdev.h
//! and linux/media.h, for 64-bit machines. Every request number is built from the size of its
//! structure, so the kernel can never write past one, and `tests` holds each to the header's number.
#![allow(unsafe_code)]

use std::fs::{File, OpenOptions};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::time::Duration;

#[cfg(not(target_pointer_width = "64"))]
compile_error!("these structures are for 64-bit machines");

/// A structure the kernel may fill in.
///
/// # Safety
/// `repr(C)`, only integers and arrays of them, no gaps: any bytes at all are a valid value.
pub unsafe trait Plain: Copy {
    fn zero() -> Self {
        // SAFETY: all zeros is a valid value of a type made of integers
        unsafe { std::mem::zeroed() }
    }
}

macro_rules! kernel {
    ($($(#[$doc:meta])* $name:ident { $($field:ident: $ty:ty),* $(,)? })*) => { $(
        $(#[$doc])*
        #[repr(C)]
        #[derive(Clone, Copy, Debug)]
        pub struct $name { $(pub $field: $ty),* }
        // The fields add up to the whole, so there are no gaps
        const _: () = assert!(0 $(+ size_of::<$ty>())* == size_of::<$name>());
        // SAFETY: repr(C), integers only, and the line above proves there are no gaps
        unsafe impl Plain for $name {}
    )* };
}

kernel! {
    /// struct v4l2_capability
    Capability { driver: [u8; 16], card: [u8; 32], bus: [u8; 32], version: u32, all: u32, here: u32, reserved: [u32; 3] }
    /// struct v4l2_format, with its union as struct v4l2_pix_format
    Format {
        kind: u32, gap: u32, width: u32, height: u32, fourcc: u32, field: u32, stride: u32, bytes: u32, colorspace: u32,
        private: u32, flags: u32, encoding: u32, quantization: u32, transfer: u32, rest: [u32; 38],
    }
    /// struct v4l2_requestbuffers
    Request { count: u32, kind: u32, memory: u32, capabilities: u32, flags_reserved: u32 }
    /// struct v4l2_buffer
    Buffer {
        index: u32, kind: u32, used: u32, flags: u32, field: u32, gap: u32, seconds: i64, micros: i64, timecode: [u32; 4],
        sequence: u32, memory: u32, offset: u32, offset_high: u32, length: u32, reserved: u32, request: i32, gap2: u32,
    }
    /// struct v4l2_queryctrl
    Query { id: u32, kind: u32, name: [u8; 32], min: i32, max: i32, step: i32, normal: i32, flags: u32, reserved: [u32; 2] }
    /// struct v4l2_control
    Value { id: u32, value: i32 }
    /// struct v4l2_ext_control: packed in the header, so its 64-bit value is two halves here
    WideValue { id: u32, size: u32, reserved: u32, low: u32, high: u32 }
    /// struct v4l2_ext_controls
    WideValues { which: u32, count: u32, bad: u32, request: i32, reserved: u32, gap: u32, list: u64 }
    /// struct v4l2_subdev_format, with its struct v4l2_mbus_framefmt
    PadFormat {
        which: u32, pad: u32, width: u32, height: u32, code: u32, field: u32, colorspace: u32, encoding: u16,
        quantization: u16, transfer: u16, flags: u16, reserved: [u16; 10], stream: u32, reserved2: [u32; 7],
    }
    /// struct media_device_info
    MediaInfo {
        driver: [u8; 16], model: [u8; 32], serial: [u8; 40], bus: [u8; 32], version: u32, hardware: u32, driver_version: u32,
        reserved: [u32; 31],
    }
    /// struct media_v2_topology
    Topology {
        version: u64, entities: u32, gap: u32, entity_list: u64, interfaces: u32, gap2: u32, interface_list: u64, pads: u32,
        gap3: u32, pad_list: u64, links: u32, gap4: u32, link_list: u64,
    }
    /// struct media_v2_entity
    Entity { id: u32, name: [u8; 64], function: u32, flags: u32, reserved: [u32; 5] }
    /// struct media_v2_interface
    Interface { id: u32, kind: u32, flags: u32, reserved: [u32; 9], major: u32, minor: u32, rest: [u32; 14] }
    /// struct media_v2_pad
    Pad { id: u32, entity: u32, flags: u32, index: u32, reserved: [u32; 4] }
    /// struct media_v2_link
    Link { id: u32, source: u32, sink: u32, flags: u32, reserved: [u32; 6] }
    /// struct media_link_desc, with its two struct media_pad_desc
    LinkSetup {
        source: u32, source_pad: u16, gap: u16, source_flags: u32, source_reserved: [u32; 2], sink: u32, sink_pad: u16,
        gap2: u16, sink_flags: u32, sink_reserved: [u32; 2], flags: u32, reserved: [u32; 2],
    }
}

/// _IOR, _IOW and _IOWR of asm-generic/ioctl.h.
const fn request<T>(way: u32, letter: u8, number: u8) -> u32 {
    assert!(size_of::<T>() < 1 << 14);
    way << 30 | (size_of::<T>() as u32) << 16 | (letter as u32) << 8 | number as u32
}
const WRITE: u32 = 1;
const READ: u32 = 2;
const BOTH: u32 = 3;

/// A call and the structure it carries. The public ones have no pointers in theirs.
pub struct Call<T>(u32, std::marker::PhantomData<T>);

impl<T> Call<T> {
    const fn new(way: u32, letter: u8, number: u8) -> Self {
        Self(request::<T>(way, letter, number), std::marker::PhantomData)
    }
}

pub const QUERYCAP: Call<Capability> = Call::new(READ, b'V', 0);
const S_FMT: Call<Format> = Call::new(BOTH, b'V', 5);
const REQBUFS: Call<Request> = Call::new(BOTH, b'V', 8);
const QBUF: Call<Buffer> = Call::new(BOTH, b'V', 15);
const DQBUF: Call<Buffer> = Call::new(BOTH, b'V', 17);
const STREAMON: Call<u32> = Call::new(WRITE, b'V', 18);
const STREAMOFF: Call<u32> = Call::new(WRITE, b'V', 19);
pub const S_CTRL: Call<Value> = Call::new(BOTH, b'V', 28);
pub const QUERYCTRL: Call<Query> = Call::new(BOTH, b'V', 36);
pub const PAD_FORMAT: Call<PadFormat> = Call::new(BOTH, b'V', 5);
pub const MEDIA_INFO: Call<MediaInfo> = Call::new(BOTH, b'|', 0);
pub const SETUP_LINK: Call<LinkSetup> = Call::new(BOTH, b'|', 3);
const QUERYBUF: Call<Buffer> = Call::new(BOTH, b'V', 9);
const G_EXT_CTRLS: Call<WideValues> = Call::new(BOTH, b'V', 71);
const G_TOPOLOGY: Call<Topology> = Call::new(BOTH, b'|', 4);

// SAFETY: one integer
unsafe impl Plain for u32 {}

const CAPTURE: u32 = 1; // V4L2_BUF_TYPE_VIDEO_CAPTURE
const MMAP: u32 = 1; // V4L2_MEMORY_MMAP

/// An open camera or media device file.
#[derive(Debug)]
pub struct Device(File);

impl Device {
    pub fn open(path: &Path) -> io::Result<Self> {
        OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_CLOEXEC)
            .open(path)
            .map(Self)
    }

    fn raw<T: Plain>(&self, call: &Call<T>, data: &mut T) -> io::Result<()> {
        loop {
            // SAFETY: `data` is one writable T and the request number says how big a T is. Calls
            // whose structure holds pointers are private to this file and give them real memory.
            let r =
                unsafe { libc::ioctl(self.0.as_raw_fd(), call.0 as _, std::ptr::from_mut(data)) };
            if r >= 0 {
                return Ok(());
            }
            let e = io::Error::last_os_error();
            if e.kind() != io::ErrorKind::Interrupted {
                return Err(e);
            }
        }
    }

    pub fn call<T: Plain>(&self, call: &Call<T>, data: &mut T) -> io::Result<()> {
        self.raw(call, data)
    }

    // The next calls' structures can hold a pointer for other kinds of buffer or picture. The
    // kind is set here, so that safe code can't make the kernel follow a number as an address.

    pub fn set_format(&self, want: Format) -> io::Result<Format> {
        let mut f = Format {
            kind: CAPTURE,
            ..want
        };
        self.raw(&S_FMT, &mut f)?;
        Ok(f)
    }

    /// Asks the driver for buffers of its own; 0 gives them back. Returns how many there are.
    pub fn buffers(&self, count: u32) -> io::Result<u32> {
        let mut r = Request {
            count,
            kind: CAPTURE,
            memory: MMAP,
            ..Request::zero()
        };
        self.raw(&REQBUFS, &mut r)?;
        Ok(r.count)
    }

    /// Lends a buffer to the camera to fill.
    pub fn lend(&self, index: u32) -> io::Result<()> {
        self.raw(
            &QBUF,
            &mut Buffer {
                index,
                kind: CAPTURE,
                memory: MMAP,
                ..Buffer::zero()
            },
        )
    }

    /// Takes back a filled buffer, if there is one.
    pub fn take(&self) -> io::Result<Option<Buffer>> {
        let mut b = Buffer {
            kind: CAPTURE,
            memory: MMAP,
            ..Buffer::zero()
        };
        match self.raw(&DQBUF, &mut b) {
            Ok(()) => Ok(Some(b)),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub fn run(&self, on: bool) -> io::Result<()> {
        let mut kind = CAPTURE;
        self.raw(if on { &STREAMON } else { &STREAMOFF }, &mut kind)
    }

    /// Reads one control as 64 bits.
    pub fn wide_value(&self, id: u32) -> io::Result<i64> {
        let mut one = [WideValue {
            id,
            ..WideValue::zero()
        }];
        let mut all = WideValues {
            count: 1,
            list: one.as_mut_ptr().expose_provenance() as u64,
            ..WideValues::zero()
        };
        self.raw(&G_EXT_CTRLS, &mut all)?;
        // SAFETY: `one` is still there; read what the kernel put in it, not what we know we did
        let [v] = unsafe { std::ptr::read_volatile(&raw const one) };
        Ok((u64::from(v.high) << 32 | u64::from(v.low)) as i64)
    }

    /// The whole media graph at one moment.
    pub fn topology(&self) -> io::Result<Parts> {
        // It can grow between asking how big and asking what: then ask again
        for _ in 0..8 {
            let mut t = Topology::zero();
            self.raw(&G_TOPOLOGY, &mut t)?;
            let mut entities = vec![Entity::zero(); t.entities as usize];
            let mut interfaces = vec![Interface::zero(); t.interfaces as usize];
            let mut pads = vec![Pad::zero(); t.pads as usize];
            let mut links = vec![Link::zero(); t.links as usize];
            let version = t.version;
            t.entity_list = entities.as_mut_ptr().expose_provenance() as u64;
            t.interface_list = interfaces.as_mut_ptr().expose_provenance() as u64;
            t.pad_list = pads.as_mut_ptr().expose_provenance() as u64;
            t.link_list = links.as_mut_ptr().expose_provenance() as u64;
            // The kernel writes at most as many of each as the counts say, and each list has that many
            match self.raw(&G_TOPOLOGY, &mut t) {
                Err(e) if e.raw_os_error() == Some(libc::ENOSPC) => {}
                Err(e) => return Err(e),
                Ok(()) if t.version != version => {}
                Ok(()) => {
                    return Ok(Parts {
                        entities,
                        interfaces,
                        pads,
                        links,
                    })
                }
            }
        }
        Err(io::Error::other("the camera's parts keep changing"))
    }

    /// Waits until a filled buffer is ready. False when the time is up.
    pub fn ready(&self, wait: Duration) -> io::Result<bool> {
        let mut p = libc::pollfd {
            fd: self.0.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: one valid pollfd
        let n = unsafe { libc::poll(&raw mut p, 1, wait.as_millis().clamp(1, 60_000) as i32) };
        if n < 0 {
            let e = io::Error::last_os_error();
            return if e.kind() == io::ErrorKind::Interrupted {
                Ok(false)
            } else {
                Err(e)
            };
        }
        if p.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0 {
            return Err(io::Error::other("the camera stopped"));
        }
        Ok(n > 0)
    }

    /// Maps one of the driver's buffers. Read only: the camera writes, we look.
    pub fn map(&self, index: u32) -> io::Result<Mapping> {
        let mut b = Buffer {
            index,
            kind: CAPTURE,
            memory: MMAP,
            ..Buffer::zero()
        };
        self.raw(&QUERYBUF, &mut b)?;
        let len = b.length as usize;
        // SAFETY: a new mapping at an address the kernel picks; the result is checked
        let at = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ,
                libc::MAP_SHARED,
                self.0.as_raw_fd(),
                b.offset.into(),
            )
        };
        if at == libc::MAP_FAILED {
            return Err(io::Error::last_os_error());
        }
        Ok(Mapping { at: at.cast(), len })
    }
}

/// Everything in a media graph, as the kernel lists it.
pub struct Parts {
    pub entities: Vec<Entity>,
    pub interfaces: Vec<Interface>,
    pub pads: Vec<Pad>,
    pub links: Vec<Link>,
}

pub struct Mapping {
    at: *const u8,
    len: usize,
}

impl Mapping {
    /// Copies out what the camera wrote. The caller holds the buffer (it was taken back), so the
    /// camera isn't writing it. No reference to this memory is ever made, only copies.
    pub fn copy(&self, used: usize, out: &mut Vec<u8>) {
        let n = used.min(self.len);
        out.clear();
        out.reserve(n);
        // SAFETY: `n` bytes are mapped at `at` for as long as `self` lives, `out` has room for
        // them, the two don't overlap, and the first `n` bytes of `out` are written before set_len
        unsafe {
            std::ptr::copy_nonoverlapping(self.at, out.as_mut_ptr(), n);
            out.set_len(n);
        }
    }
}

impl Drop for Mapping {
    fn drop(&mut self) {
        // SAFETY: exactly the mapping made in `map`, unmapped once
        unsafe { libc::munmap(self.at.cast_mut().cast(), self.len) };
    }
}

/// Gives the memory of a part of a file back and leaves zeros. The file keeps its size, so whoever is reading it
/// isn't cut short.
pub fn blank(file: &File, from: u64, to: u64) -> io::Result<()> {
    if to <= from {
        return Ok(());
    }
    let at = i64::try_from(from).map_err(io::Error::other)?;
    let len = i64::try_from(to - from).map_err(io::Error::other)?;
    let how = libc::FALLOC_FL_PUNCH_HOLE | libc::FALLOC_FL_KEEP_SIZE;
    // SAFETY: plain numbers and a file descriptor that `file` keeps open
    if unsafe { libc::fallocate(file.as_raw_fd(), how, at, len) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// One bit for each processor core, enough for 1024.
type Cores = [u64; 16];

/// The cores this thread may run on.
pub fn cores() -> io::Result<Vec<usize>> {
    let mut set: Cores = [0; 16];
    // SAFETY: the kernel writes at most the given size into `set`, and any bits are valid there
    let r = unsafe {
        libc::sched_getaffinity(0, size_of::<Cores>(), std::ptr::from_mut(&mut set).cast())
    };
    if r != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((0..1024)
        .filter(|c| set[c / 64] >> (c % 64) & 1 == 1)
        .collect())
}

/// Keeps this thread, and those it starts later, on these cores.
pub fn stay_on(cores: &[usize]) -> io::Result<()> {
    let mut set: Cores = [0; 16];
    for c in cores.iter().filter(|c| **c < 1024) {
        set[c / 64] |= 1 << (c % 64);
    }
    // SAFETY: the kernel only reads the given size from `set`, which outlives the call
    let r =
        unsafe { libc::sched_setaffinity(0, size_of::<Cores>(), std::ptr::from_ref(&set).cast()) };
    if r == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Year, month, day, hour, minute and second on this phone's clock, where it is now.
pub fn local_time(seconds: i64) -> Option<[i32; 6]> {
    let mut out = std::mem::MaybeUninit::<libc::tm>::uninit();
    // SAFETY: both point to live values of the right kind; the result is only read when the call says it is filled
    let t = unsafe {
        if libc::localtime_r(&raw const seconds, out.as_mut_ptr()).is_null() {
            return None;
        }
        out.assume_init()
    };
    Some([
        t.tm_year + 1900,
        t.tm_mon + 1,
        t.tm_mday,
        t.tm_hour,
        t.tm_min,
        t.tm_sec,
    ])
}

/// Bytes this user may still write in the file system a folder is on.
pub fn room(folder: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let name = std::ffi::CString::new(folder.as_os_str().as_bytes()).ok()?;
    let mut out = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: a name that ends in a zero, and room for the answer, which is only read when the call succeeded
    let s = unsafe {
        if libc::statvfs(name.as_ptr(), out.as_mut_ptr()) != 0 {
            return None;
        }
        out.assume_init()
    };
    Some(s.f_bavail * s.f_frsize)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The numbers a C program prints for the kernel's headers (tests/uapi.c makes them again).
    #[test]
    fn request_numbers_are_the_headers() {
        assert_eq!(QUERYCAP.0, 0x8068_5600);
        assert_eq!(S_FMT.0, 0xc0d0_5605);
        assert_eq!(REQBUFS.0, 0xc014_5608);
        assert_eq!(QUERYBUF.0, 0xc058_5609);
        assert_eq!(QBUF.0, 0xc058_560f);
        assert_eq!(DQBUF.0, 0xc058_5611);
        assert_eq!(STREAMON.0, 0x4004_5612);
        assert_eq!(STREAMOFF.0, 0x4004_5613);
        assert_eq!(S_CTRL.0, 0xc008_561c);
        assert_eq!(QUERYCTRL.0, 0xc044_5624);
        assert_eq!(G_EXT_CTRLS.0, 0xc020_5647);
        assert_eq!(PAD_FORMAT.0, 0xc058_5605);
        assert_eq!(MEDIA_INFO.0, 0xc100_7c00);
        assert_eq!(SETUP_LINK.0, 0xc034_7c03);
        assert_eq!(G_TOPOLOGY.0, 0xc048_7c04);
    }

    #[test]
    fn fields_are_where_the_headers_put_them() {
        use std::mem::offset_of;
        assert_eq!(
            (
                offset_of!(Format, width),
                offset_of!(Format, stride),
                offset_of!(Format, bytes)
            ),
            (8, 24, 28)
        );
        assert_eq!(
            (offset_of!(Buffer, sequence), offset_of!(Buffer, memory)),
            (56, 60)
        );
        assert_eq!(
            (offset_of!(Buffer, offset), offset_of!(Buffer, length)),
            (64, 72)
        );
        assert_eq!(
            (offset_of!(WideValue, low), size_of::<WideValue>()),
            (12, 20)
        );
        assert_eq!(
            (offset_of!(WideValues, list), offset_of!(Query, min)),
            (24, 40)
        );
        assert_eq!(
            (offset_of!(PadFormat, code), offset_of!(PadFormat, stream)),
            (16, 56)
        );
        assert_eq!(
            (offset_of!(Interface, major), size_of::<Interface>()),
            (48, 112)
        );
        assert_eq!(
            (size_of::<Entity>(), size_of::<Pad>(), size_of::<Link>()),
            (96, 32, 40)
        );
        assert_eq!(
            (offset_of!(LinkSetup, sink), offset_of!(LinkSetup, flags)),
            (20, 40)
        );
        assert_eq!(
            (
                offset_of!(Topology, entity_list),
                offset_of!(Topology, link_list)
            ),
            (16, 64)
        );
    }
}
