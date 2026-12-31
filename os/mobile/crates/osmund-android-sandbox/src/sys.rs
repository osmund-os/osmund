//! Thin wrappers over the kernel calls the launcher needs. The only unsafe code in this crate.
#![allow(unsafe_code)]

use std::ffi::{CString, OsStr};
use std::io::{Error, Result};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::net::UnixStream;
use std::path::Path;

/// Descriptors that fit in one message.
pub const MAX_FDS: usize = 8;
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

/// Lifts what another process may raise its limit to, and leaves the limit itself.
pub fn raise_ceiling(pid: i32, which: i32, most: u64) -> Result<()> {
    let mut l = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: l is a valid place to read from and write to; null means "not wanted".
    unsafe {
        check(libc::prlimit(pid, which as _, std::ptr::null(), &mut l) as _)?;
        l.rlim_max = l.rlim_max.max(most as libc::rlim_t);
        check(libc::prlimit(pid, which as _, &l, std::ptr::null_mut()) as _).map(drop)
    }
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

/// Sends bytes with descriptors attached to the first of them.
pub fn send_with(to: &UnixStream, bytes: &[u8], fds: &[RawFd]) -> Result<()> {
    if bytes.is_empty() || fds.len() > MAX_FDS {
        return Err(Error::from_raw_os_error(libc::EINVAL));
    }
    let mut sent = 0;
    while sent < bytes.len() {
        let rest = &bytes[sent..];
        let mut iov = libc::iovec {
            iov_base: rest.as_ptr().cast_mut().cast(),
            iov_len: rest.len(),
        };
        let mut space = [0u64; 8];
        // SAFETY: the kernel only reads through these; the control buffer is aligned and has room
        // for MAX_FDS descriptors.
        let n = unsafe {
            let mut m: libc::msghdr = std::mem::zeroed();
            m.msg_iov = &mut iov;
            m.msg_iovlen = 1;
            if sent == 0 && !fds.is_empty() {
                let size = size_of_val(fds) as u32;
                m.msg_control = space.as_mut_ptr().cast();
                m.msg_controllen = libc::CMSG_SPACE(size) as _;
                let h = libc::CMSG_FIRSTHDR(&m);
                (*h).cmsg_level = libc::SOL_SOCKET;
                (*h).cmsg_type = libc::SCM_RIGHTS;
                (*h).cmsg_len = libc::CMSG_LEN(size) as _;
                std::ptr::copy_nonoverlapping(
                    fds.as_ptr().cast(),
                    libc::CMSG_DATA(h),
                    size as usize,
                );
            }
            check(libc::sendmsg(to.as_raw_fd(), &m, libc::MSG_NOSIGNAL) as _)
        };
        match n {
            Err(e) if e.raw_os_error() == Some(libc::EINTR) => continue,
            n => sent += n? as usize,
        }
    }
    Ok(())
}

/// Reads some bytes, and any descriptors that came with them. More than MAX_FDS is an error.
pub fn receive_with(from: &UnixStream, bytes: &mut [u8], fds: &mut Vec<OwnedFd>) -> Result<usize> {
    let mut iov = libc::iovec {
        iov_base: bytes.as_mut_ptr().cast(),
        iov_len: bytes.len(),
    };
    let mut space = [0u64; 8];
    // SAFETY: the kernel fills these within the sizes given. Every descriptor it lists is new and
    // ours, and is wrapped once.
    unsafe {
        let mut m: libc::msghdr = std::mem::zeroed();
        m.msg_iov = &mut iov;
        m.msg_iovlen = 1;
        m.msg_control = space.as_mut_ptr().cast();
        m.msg_controllen = size_of_val(&space) as _;
        let n = loop {
            match check(libc::recvmsg(from.as_raw_fd(), &mut m, libc::MSG_CMSG_CLOEXEC) as _) {
                Err(e) if e.raw_os_error() == Some(libc::EINTR) => continue,
                n => break n? as usize,
            }
        };
        let mut h = libc::CMSG_FIRSTHDR(&m);
        while !h.is_null() {
            if (*h).cmsg_level == libc::SOL_SOCKET && (*h).cmsg_type == libc::SCM_RIGHTS {
                let count =
                    ((*h).cmsg_len as usize - libc::CMSG_LEN(0) as usize) / size_of::<RawFd>();
                for i in 0..count {
                    let fd = libc::CMSG_DATA(h).cast::<RawFd>().add(i).read_unaligned();
                    fds.push(OwnedFd::from_raw_fd(fd));
                }
            }
            h = libc::CMSG_NXTHDR(&m, h);
        }
        if m.msg_flags & libc::MSG_CTRUNC != 0 {
            return Err(Error::other("too many descriptors"));
        }
        Ok(n)
    }
}

/// Shared memory that can never shrink, so nobody who maps it can be tripped up.
pub fn shared_memory(name: &str, size: u64) -> Result<std::fs::File> {
    let n = c(name)?;
    // SAFETY: valid name; the result is a new descriptor that we own.
    let f = unsafe {
        let fd = check(
            libc::memfd_create(n.as_ptr(), libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING) as _,
        )?;
        std::fs::File::from_raw_fd(fd as RawFd)
    };
    f.set_len(size)?;
    // SAFETY: a number in.
    check(unsafe { libc::fcntl(f.as_raw_fd(), libc::F_ADD_SEALS, libc::F_SEAL_SHRINK) } as _)?;
    Ok(f)
}

/// Whether somebody else's shared memory is promised never to shrink. False for anything else.
pub fn cannot_shrink(f: &OwnedFd) -> bool {
    // SAFETY: a number in, a number out.
    let seals = unsafe { libc::fcntl(f.as_raw_fd(), libc::F_GET_SEALS) };
    seals >= 0 && seals & libc::F_SEAL_SHRINK != 0
}

/// The user on the other end of a socket, as the kernel knows it.
pub fn peer_user(s: &UnixStream) -> Result<u32> {
    let mut who = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut size = size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: who and size are valid places to write, and size is who's.
    check(unsafe {
        libc::getsockopt(
            s.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&raw mut who).cast(),
            &mut size,
        )
    } as _)?;
    Ok(who.uid)
}

pub fn send_fd(to: &UnixStream, fd: &OwnedFd) -> Result<()> {
    send_with(to, &[1], &[fd.as_raw_fd()])
}

pub fn receive_fd(from: &UnixStream) -> Result<OwnedFd> {
    let mut fds = Vec::new();
    receive_with(from, &mut [0], &mut fds)?;
    fds.pop()
        .ok_or_else(|| Error::other("the launcher stopped"))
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    #[test]
    fn descriptors_travel_with_their_bytes() {
        let (a, b) = UnixStream::pair().unwrap();
        let files: Vec<_> = (0..3)
            .map(|n| shared_memory("t", 100 + n).unwrap())
            .collect();
        let raw: Vec<_> = files.iter().map(|f| f.as_raw_fd()).collect();
        send_with(&a, b"hello", &raw).unwrap();
        let (mut got, mut buf) = (Vec::new(), [0; 16]);
        assert_eq!(receive_with(&b, &mut buf, &mut got).unwrap(), 5);
        let sizes: Vec<_> = got
            .into_iter()
            .map(|f| std::fs::File::from(f).metadata().unwrap().len())
            .collect();
        assert_eq!(sizes, [100, 101, 102]);
        drop(a);
        assert_eq!((&b).read(&mut buf).unwrap(), 0);
    }

    #[test]
    fn only_sealed_memory_counts() {
        assert!(cannot_shrink(&shared_memory("t", 10).unwrap().into()));
        assert!(shared_memory("t", 10).unwrap().set_len(5).is_err());
        assert!(!cannot_shrink(
            &std::fs::File::open("/dev/null").unwrap().into()
        ));
    }

    #[test]
    fn the_other_end_is_known() {
        let (a, _b) = UnixStream::pair().unwrap();
        // SAFETY: no arguments.
        assert_eq!(peer_user(&a).unwrap(), unsafe { libc::getuid() });
    }
}
