//! Thin wrappers over the kernel calls the launcher needs. The only unsafe code in this crate.
#![allow(unsafe_code)]

use std::ffi::{CString, OsStr};
use std::io::{Error, Result};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::net::UnixStream;
use std::path::Path;

const OPEN_TREE_CLONE: libc::c_ulong = 1;
const AT_RECURSIVE: libc::c_ulong = 0x8000;
const MOVE_MOUNT_F_EMPTY_PATH: libc::c_ulong = 4;
pub const ATTR_RDONLY: u64 = 0x1;
pub const ATTR_NOSUID: u64 = 0x2;
pub const ATTR_NODEV: u64 = 0x4;
pub const ATTR_NOEXEC: u64 = 0x8;
const ATTR_IDMAP: u64 = 0x10_0000;

#[repr(C)]
struct MountAttr {
    set: u64,
    clear: u64,
    propagation: u64,
    userns: u64,
}

fn c(s: impl AsRef<OsStr>) -> Result<CString> {
    CString::new(s.as_ref().as_bytes()).map_err(|_| Error::from_raw_os_error(libc::EINVAL))
}

fn check(r: libc::c_long) -> Result<libc::c_long> {
    if r < 0 {
        Err(Error::last_os_error())
    } else {
        Ok(r)
    }
}

/// Like fork, with new namespaces. Returns 0 in the child. Only safe to call with one thread.
pub fn fork_into(namespaces: i32) -> Result<i32> {
    let one = std::fs::read_dir("/proc/self/task")?.count() == 1;
    if !one {
        return Err(Error::other("the launcher must have one thread"));
    }
    // SAFETY: no new stack and no shared memory, so this behaves as fork; there is no other thread
    // that could hold a lock in the child.
    check(unsafe {
        libc::syscall(
            libc::SYS_clone,
            (namespaces | libc::SIGCHLD) as libc::c_ulong,
            0,
            0,
            0,
            0,
        )
    })
    .map(|p| p as i32)
}

pub fn wait(pid: i32) -> Result<i32> {
    let mut status = 0;
    loop {
        // SAFETY: status is a valid place to write.
        match check(unsafe { libc::waitpid(pid, &mut status, 0) } as libc::c_long) {
            Err(e) if e.raw_os_error() == Some(libc::EINTR) => continue,
            r => r?,
        };
        return Ok(if libc::WIFEXITED(status) {
            libc::WEXITSTATUS(status)
        } else {
            128 + libc::WTERMSIG(status)
        });
    }
}

pub fn mount(
    source: &str,
    target: &Path,
    kind: &str,
    flags: libc::c_ulong,
    options: &str,
) -> Result<()> {
    let (s, t, k, o) = (c(source)?, c(target)?, c(kind)?, c(options)?);
    // SAFETY: all four are valid C strings for the length of the call.
    check(unsafe { libc::mount(s.as_ptr(), t.as_ptr(), k.as_ptr(), flags, o.as_ptr().cast()) } as _)
        .map(drop)
}

/// A copy of a mount that is not attached anywhere yet.
pub fn open_tree(path: &Path, whole: bool) -> Result<OwnedFd> {
    let p = c(path)?;
    let flags =
        OPEN_TREE_CLONE | libc::O_CLOEXEC as libc::c_ulong | if whole { AT_RECURSIVE } else { 0 };
    // SAFETY: valid path; the result is a new descriptor that we own.
    let fd =
        check(unsafe { libc::syscall(libc::SYS_open_tree, libc::AT_FDCWD, p.as_ptr(), flags) })?;
    Ok(unsafe { OwnedFd::from_raw_fd(fd as RawFd) })
}

/// Sets what a mount allows and, with a user namespace, whose ids its files show.
pub fn restrict(tree: &OwnedFd, set: u64, ids: Option<&std::fs::File>) -> Result<()> {
    let attr = MountAttr {
        set: set | if ids.is_some() { ATTR_IDMAP } else { 0 },
        clear: 0,
        propagation: libc::MS_PRIVATE,
        userns: ids.map_or(0, |f| f.as_raw_fd() as u64),
    };
    // SAFETY: attr matches the kernel's struct mount_attr and its size is passed along.
    check(unsafe {
        libc::syscall(
            libc::SYS_mount_setattr,
            tree.as_raw_fd(),
            c"".as_ptr(),
            libc::AT_EMPTY_PATH,
            &attr,
            size_of::<MountAttr>(),
        )
    })
    .map(drop)
}

pub fn attach(tree: &OwnedFd, target: &Path) -> Result<()> {
    let t = c(target)?;
    // SAFETY: valid descriptor and paths.
    check(unsafe {
        libc::syscall(
            libc::SYS_move_mount,
            tree.as_raw_fd(),
            c"".as_ptr(),
            libc::AT_FDCWD,
            t.as_ptr(),
            MOVE_MOUNT_F_EMPTY_PATH,
        )
    })
    .map(drop)
}

/// Makes `root` the root and lets go of the old one completely.
pub fn pivot(root: &Path) -> Result<()> {
    std::env::set_current_dir(root)?;
    // SAFETY: valid C strings. With both paths ".", the old root ends up on top and is detached.
    check(unsafe { libc::syscall(libc::SYS_pivot_root, c".".as_ptr(), c".".as_ptr()) })?;
    check(unsafe { libc::umount2(c".".as_ptr(), libc::MNT_DETACH) } as _)?;
    std::env::set_current_dir("/")
}

pub fn unshare(flags: i32) -> Result<()> {
    // SAFETY: no pointers.
    check(unsafe { libc::unshare(flags) } as _).map(drop)
}

pub fn hostname(name: &str) -> Result<()> {
    // SAFETY: pointer and length describe the same string.
    check(unsafe { libc::sethostname(name.as_ptr().cast(), name.len()) } as _).map(drop)
}

/// Becomes one id, with no other groups.
pub fn become_id(id: u32) -> Result<()> {
    // SAFETY: an empty list and plain numbers. Groups first, while that is still allowed.
    check(unsafe { libc::setgroups(0, std::ptr::null()) } as _)?;
    check(unsafe { libc::setresgid(id, id, id) } as _)?;
    check(unsafe { libc::setresuid(id, id, id) } as _).map(drop)
}

fn prctl(option: i32, a: libc::c_ulong) -> Result<()> {
    // SAFETY: these options take numbers only.
    check(unsafe { libc::prctl(option, a, 0, 0, 0) } as _).map(drop)
}

pub fn umask(mask: libc::mode_t) {
    // SAFETY: a number in, a number out.
    unsafe { libc::umask(mask) };
}

/// Dies with the launcher.
pub fn die_with_parent() -> Result<()> {
    prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL as _)
}

/// No file can give more rights from here on: setuid and file capabilities stop working.
pub fn no_new_rights() -> Result<()> {
    prctl(libc::PR_SET_NO_NEW_PRIVS, 1)
}

/// From here on, every system call of this process and its children goes through `steps`.
pub fn install_filter(steps: &[crate::filter::Step]) -> Result<()> {
    #[repr(C)]
    struct Program {
        len: u16,
        steps: *const crate::filter::Step,
    }
    let len = steps
        .len()
        .try_into()
        .map_err(|_| Error::other("filter is too long"))?;
    let p = Program {
        len,
        steps: steps.as_ptr(),
    };
    // SAFETY: p matches struct sock_fprog and points at steps, which the kernel copies.
    check(unsafe { libc::syscall(libc::SYS_seccomp, libc::SECCOMP_SET_MODE_FILTER, 0, &p) })
        .map(drop)
}

/// Capabilities that not even root in the sandbox can have.
pub fn drop_caps(caps: &[u32]) -> Result<()> {
    caps.iter()
        .try_for_each(|n| prctl(libc::PR_CAPBSET_DROP, *n as _))
}

pub fn new_session() -> Result<()> {
    // SAFETY: no arguments.
    check(unsafe { libc::setsid() } as _).map(drop)
}

/// Everything but stdin, stdout and stderr closes when the new program starts.
pub fn close_rest() -> Result<()> {
    // SAFETY: no pointers; only sets close-on-exec.
    check(unsafe {
        libc::syscall(
            libc::SYS_close_range,
            3,
            libc::c_uint::MAX,
            libc::CLOSE_RANGE_CLOEXEC,
        )
    })
    .map(drop)
}

pub fn send_fd(to: &UnixStream, fd: &OwnedFd) -> Result<()> {
    let mut byte = [1u8];
    let mut iov = libc::iovec {
        iov_base: byte.as_mut_ptr().cast(),
        iov_len: 1,
    };
    let mut space = [0u64; 4];
    // SAFETY: msghdr is plain data; the control buffer is aligned and larger than one descriptor needs.
    unsafe {
        let mut m: libc::msghdr = std::mem::zeroed();
        m.msg_iov = &mut iov;
        m.msg_iovlen = 1;
        m.msg_control = space.as_mut_ptr().cast();
        m.msg_controllen = libc::CMSG_SPACE(4) as _;
        let h = libc::CMSG_FIRSTHDR(&m);
        (*h).cmsg_level = libc::SOL_SOCKET;
        (*h).cmsg_type = libc::SCM_RIGHTS;
        (*h).cmsg_len = libc::CMSG_LEN(4) as _;
        libc::CMSG_DATA(h)
            .cast::<RawFd>()
            .write_unaligned(fd.as_raw_fd());
        check(libc::sendmsg(to.as_raw_fd(), &m, 0) as _).map(drop)
    }
}

pub fn receive_fd(from: &UnixStream) -> Result<OwnedFd> {
    let mut byte = [0u8];
    let mut iov = libc::iovec {
        iov_base: byte.as_mut_ptr().cast(),
        iov_len: 1,
    };
    let mut space = [0u64; 4];
    // SAFETY: as in send_fd; the header is checked before the descriptor is read.
    unsafe {
        let mut m: libc::msghdr = std::mem::zeroed();
        m.msg_iov = &mut iov;
        m.msg_iovlen = 1;
        m.msg_control = space.as_mut_ptr().cast();
        m.msg_controllen = size_of_val(&space) as _;
        check(libc::recvmsg(from.as_raw_fd(), &mut m, libc::MSG_CMSG_CLOEXEC) as _)?;
        let h = libc::CMSG_FIRSTHDR(&m);
        if h.is_null() || (*h).cmsg_type != libc::SCM_RIGHTS {
            return Err(Error::other("the launcher stopped"));
        }
        Ok(OwnedFd::from_raw_fd(
            libc::CMSG_DATA(h).cast::<RawFd>().read_unaligned(),
        ))
    }
}

/// Adds a binder device to a binderfs mount. One that is there already is fine.
pub fn add_binder(control: &std::fs::File, name: &str) -> Result<()> {
    #[repr(C)]
    struct Device {
        name: [u8; 256],
        major: u32,
        minor: u32,
    }
    const BINDER_CTL_ADD: u32 = 0xC108_6201;
    let mut d = Device {
        name: [0; 256],
        major: 0,
        minor: 0,
    };
    d.name[..name.len()].copy_from_slice(name.as_bytes());
    // SAFETY: d matches struct binderfs_device, and the last byte of the name stays zero.
    match check(unsafe { libc::ioctl(control.as_raw_fd(), BINDER_CTL_ADD as _, &mut d) } as _) {
        Err(e) if e.raw_os_error() == Some(libc::EEXIST) => Ok(()),
        r => r.map(drop),
    }
}
