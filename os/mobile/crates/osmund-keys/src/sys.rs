//! The vibrator's one kernel call without a safe wrapper: the only file in this crate that may use unsafe.
#![allow(unsafe_code)]

use std::fs::File;
use std::io;
use std::os::fd::AsRawFd;

/// `EVIOCSFF`: hands the driver one effect
const LOAD: u32 = 1 << 30 | (size_of::<libc::ff_effect>() as u32) << 16 | (b'E' as u32) << 8 | 0x80;
const FF_RUMBLE: u16 = 0x50;

fn rumble(id: i16, ms: u16, strength: u16) -> libc::ff_effect {
    // SAFETY: every field is a plain number, or an array of them, and none of them minds being 0.
    let mut e: libc::ff_effect = unsafe { std::mem::zeroed() };
    e.type_ = FF_RUMBLE;
    e.id = id;
    e.replay.length = ms;
    // struct ff_rumble_effect at the start of the union: strong and weak, 16 bits each
    let both = strength.to_ne_bytes();
    e.u[0] = u64::from_ne_bytes([both[0], both[1], both[0], both[1], 0, 0, 0, 0]);
    e
}

/// Loads a pulse in place of `id`, or as a new one for -1, and gives its number. The kernel ends it after `ms`.
pub fn load(device: &File, id: i16, ms: u16, strength: u16) -> io::Result<i16> {
    let mut e = rumble(id, ms, strength);
    // SAFETY: the request number carries the size of `ff_effect` and `e` is one. The kernel copies it in, follows a
    // pointer in it only for custom waves, which this isn't, and writes no more than the number back.
    if unsafe { libc::ioctl(device.as_raw_fd(), LOAD as _, &raw mut e) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(e.id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_effect_is_laid_out_as_the_kernel_has_it() {
        assert_eq!(size_of::<libc::ff_effect>(), 48);
        assert_eq!(std::mem::offset_of!(libc::ff_effect, u), 16);
        assert_eq!(LOAD, 0x4030_4580);
        let e = rumble(-1, 12, 0x4000);
        assert_eq!(
            (e.type_, e.id, e.replay.length, e.replay.delay),
            (0x50, -1, 12, 0)
        );
        assert_eq!(e.u[0].to_ne_bytes()[..4], [0, 0x40, 0, 0x40]);
    }
}
