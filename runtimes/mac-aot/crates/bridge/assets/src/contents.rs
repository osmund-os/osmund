//! What is in a file, shown in memory: only what is looked at is read, all processes share it, and
//! the system can take it back at any time.

use obuntu_platform::{try_platform, FileMapping, MemProt};
use std::path::Path;

#[cfg(unix)]
use std::ffi::c_void;
#[cfg(unix)]
use std::os::fd::AsRawFd;

#[cfg(unix)]
unsafe extern "C" {
    fn mmap(at: *mut c_void, len: usize, prot: i32, flags: i32, fd: i32, from: i64) -> *mut c_void;
    fn munmap(at: *mut c_void, len: usize) -> i32;
}

pub enum Contents {
    Here(Vec<u8>),
    Mapped { map: FileMapping, len: usize },
    #[cfg(unix)]
    Shown { at: usize, len: usize },
}
impl Contents {
    pub fn of(path: &Path) -> Option<Contents> {
        let file = std::fs::File::open(path).ok()?;
        let len = usize::try_from(file.metadata().ok()?.len()).ok().filter(|n| *n > 0)?;
        if let Some(p) = try_platform() {
            if let Ok(map) = p.exec.map_file_view(&file, 0, len, MemProt::Read) {
                return Some(Contents::Mapped { map, len });
            }
        }
        #[cfg(unix)]
        {
            const READ: i32 = 1;
            const PRIVATE: i32 = 2;
            const FAILED: usize = usize::MAX;
            // SAFETY: a new place, for as long as the file is.
            let at = unsafe { mmap(std::ptr::null_mut(), len, READ, PRIVATE, file.as_raw_fd(), 0) } as usize;
            if at != FAILED {
                return Some(Contents::Shown { at, len });
            }
        }
        std::fs::read(path).ok().map(Contents::Here)
    }
}
impl std::ops::Deref for Contents {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        match self {
            Contents::Here(v) => v,
            Contents::Mapped { map, len } => &map.as_slice()[..(*len).min(map.len())],
            // SAFETY: it is there until this is dropped.
            #[cfg(unix)]
            Contents::Shown { at, len } => unsafe { std::slice::from_raw_parts(*at as *const u8, *len) },
        }
    }
}
impl Drop for Contents {
    fn drop(&mut self) {
        #[cfg(unix)]
        if let Contents::Shown { at, len } = self {
            // SAFETY: nothing refers to it any more.
            unsafe { munmap(*at as *mut c_void, *len) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_shown_as_it_is() {
        let p = std::env::temp_dir().join(format!("contents-{}", std::process::id()));
        std::fs::write(&p, b"what is in it").unwrap();
        let c = Contents::of(&p).unwrap();
        assert_eq!(&*c, b"what is in it");
        #[cfg(unix)]
        assert!(matches!(c, Contents::Shown { .. } | Contents::Mapped { .. }));
        drop(c);
        std::fs::remove_file(&p).unwrap();
        assert!(Contents::of(&p).is_none());
    }
}
