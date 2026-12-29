//! Native Linux `HostOs`: `inotify` FS watcher, `epoll`+`timerfd`+`eventfd` poller,
//! `AF_UNIX` IPC channels, `eventfd` signal events, and `/proc`+`/sys` hardware/power probes.

use crate::os::{
    EventPoller, FsEvent, FsEventKind, FsWatcher, HostOs, HostSystemInfo, IpcChannel, PollEvent,
    PollInterest, PowerStatus, ProcessMemoryStats, SignalEvent, ThermalState,
};
use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::io::{Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::io::{AsRawFd, RawFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

const IN_NONBLOCK: c_int = 0o0004000;
const IN_CLOEXEC: c_int = 0o2000000;
const IN_MODIFY: u32 = 0x0000_0002;
const IN_ATTRIB: u32 = 0x0000_0004;
const IN_CLOSE_WRITE: u32 = 0x0000_0008;
const IN_MOVED_FROM: u32 = 0x0000_0040;
const IN_MOVED_TO: u32 = 0x0000_0080;
const IN_CREATE: u32 = 0x0000_0100;
const IN_DELETE: u32 = 0x0000_0200;
const IN_DELETE_SELF: u32 = 0x0000_0400;
const IN_MOVE_SELF: u32 = 0x0000_0800;
const IN_Q_OVERFLOW: u32 = 0x0000_4000;
const IN_ISDIR: u32 = 0x4000_0000;

const EFD_NONBLOCK: c_int = 0o0004000;
const EFD_CLOEXEC: c_int = 0o2000000;
const EPOLL_CLOEXEC: c_int = 0o2000000;
const EPOLL_CTL_ADD: c_int = 1;
const EPOLL_CTL_DEL: c_int = 2;
const EPOLLIN: u32 = 0x001;
const EPOLLOUT: u32 = 0x004;
const EPOLLERR: u32 = 0x008;
const EPOLLHUP: u32 = 0x010;
const EPOLLET: u32 = 1 << 31;
const CLOCK_MONOTONIC: c_int = 1;
const TFD_NONBLOCK: c_int = 0o0004000;
const TFD_CLOEXEC: c_int = 0o2000000;
const POLLIN: i16 = 0x001;
const SC_PAGESIZE: c_int = 30;
const SC_NPROCESSORS_ONLN: c_int = 84;

#[repr(C)]
struct PollFd {
    fd: c_int,
    events: i16,
    revents: i16,
}

#[repr(C)]
struct InotifyEvent {
    wd: c_int,
    mask: u32,
    cookie: u32,
    len: u32,
}

#[repr(C, packed)]
#[derive(Clone, Copy, Default)]
struct EpollEvent {
    events: u32,
    data: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Timespec {
    tv_sec: i64,
    tv_nsec: i64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ITimerSpec {
    it_interval: Timespec,
    it_value: Timespec,
}

unsafe extern "C" {
    fn inotify_init1(flags: c_int) -> c_int;
    fn inotify_add_watch(fd: c_int, path: *const c_char, mask: u32) -> c_int;
    fn eventfd(initval: u32, flags: c_int) -> c_int;
    fn epoll_create1(flags: c_int) -> c_int;
    fn epoll_ctl(epfd: c_int, op: c_int, fd: c_int, event: *mut EpollEvent) -> c_int;
    fn epoll_wait(epfd: c_int, events: *mut EpollEvent, maxevents: c_int, timeout: c_int) -> c_int;
    fn timerfd_create(clockid: c_int, flags: c_int) -> c_int;
    fn timerfd_settime(fd: c_int, flags: c_int, new_value: *const ITimerSpec, old_value: *mut ITimerSpec) -> c_int;
    fn poll(fds: *mut PollFd, nfds: usize, timeout: c_int) -> c_int;
    fn read(fd: c_int, buf: *mut c_void, count: usize) -> isize;
    fn write(fd: c_int, buf: *const c_void, count: usize) -> isize;
    fn close(fd: c_int) -> c_int;
    fn sysconf(name: c_int) -> isize;
}

// ---------------------------------------------------------------------------
// inotify FsWatcher
// ---------------------------------------------------------------------------

pub struct LinuxFsWatcher {
    inotify_fd: RawFd,
    wake_fd: RawFd,
    recursive: bool,
    watches: Mutex<HashMap<c_int, PathBuf>>,
}

impl LinuxFsWatcher {
    fn new(root: &Path, recursive: bool) -> Result<Self, String> {
        let inotify_fd = unsafe { inotify_init1(IN_NONBLOCK | IN_CLOEXEC) };
        if inotify_fd < 0 {
            return Err(format!("inotify_init1 failed: {}", std::io::Error::last_os_error()));
        }
        let wake_fd = unsafe { eventfd(0, EFD_NONBLOCK | EFD_CLOEXEC) };
        if wake_fd < 0 {
            unsafe { close(inotify_fd) };
            return Err(format!("eventfd failed: {}", std::io::Error::last_os_error()));
        }
        let w = Self {
            inotify_fd,
            wake_fd,
            recursive,
            watches: Mutex::new(HashMap::new()),
        };
        w.add_tree(root)?;
        Ok(w)
    }

    fn add_one(&self, path: &Path) -> Result<(), String> {
        let cpath = CString::new(path.as_os_str().as_bytes())
            .map_err(|_| format!("invalid path: {}", path.display()))?;
        let mask = IN_CREATE
            | IN_DELETE
            | IN_DELETE_SELF
            | IN_MODIFY
            | IN_CLOSE_WRITE
            | IN_MOVED_FROM
            | IN_MOVED_TO
            | IN_MOVE_SELF
            | IN_ATTRIB;
        let wd = unsafe { inotify_add_watch(self.inotify_fd, cpath.as_ptr(), mask) };
        if wd < 0 {
            return Err(format!("inotify_add_watch({}) failed: {}", path.display(), std::io::Error::last_os_error()));
        }
        self.watches.lock().unwrap_or_else(|e| e.into_inner()).insert(wd, path.to_path_buf());
        Ok(())
    }

    fn add_tree(&self, dir: &Path) -> Result<(), String> {
        self.add_one(dir)?;
        if self.recursive {
            if let Ok(entries) = std::fs::read_dir(dir) {
                for ent in entries.flatten() {
                    let p = ent.path();
                    if p.is_dir() {
                        let _ = self.add_tree(&p);
                    }
                }
            }
        }
        Ok(())
    }
}

impl Drop for LinuxFsWatcher {
    fn drop(&mut self) {
        unsafe {
            close(self.inotify_fd);
            close(self.wake_fd);
        }
    }
}

impl FsWatcher for LinuxFsWatcher {
    fn poll_events(&self, timeout: Duration) -> Result<Vec<FsEvent>, String> {
        let mut fds = [
            PollFd { fd: self.inotify_fd, events: POLLIN, revents: 0 },
            PollFd { fd: self.wake_fd, events: POLLIN, revents: 0 },
        ];
        let ms = timeout.as_millis().min(i32::MAX as u128) as c_int;
        let rc = unsafe { poll(fds.as_mut_ptr(), fds.len(), ms) };
        if rc <= 0 {
            return Ok(Vec::new());
        }
        if fds[1].revents & POLLIN != 0 {
            let mut v = 0u64;
            unsafe { read(self.wake_fd, (&raw mut v).cast(), 8) };
        }
        if fds[0].revents & POLLIN == 0 {
            return Ok(Vec::new());
        }
        let mut buf = [0u8; 8192];
        let n = unsafe { read(self.inotify_fd, buf.as_mut_ptr().cast(), buf.len()) };
        if n <= 0 {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        let mut off = 0usize;
        let total = n as usize;
        let hdr_sz = std::mem::size_of::<InotifyEvent>();
        while off + hdr_sz <= total {
            let ev = unsafe { std::ptr::read_unaligned(buf.as_ptr().add(off) as *const InotifyEvent) };
            let name_start = off + hdr_sz;
            let name_end = (name_start + ev.len as usize).min(total);
            let name = if ev.len > 0 && name_start < name_end {
                let slice = &buf[name_start..name_end];
                let nul = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
                std::str::from_utf8(&slice[..nul]).ok()
            } else {
                None
            };
            let base = self
                .watches
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&ev.wd)
                .cloned()
                .unwrap_or_default();
            let path = match name {
                Some(nm) if !nm.is_empty() => base.join(nm),
                _ => base,
            };
            let is_dir = (ev.mask & IN_ISDIR) != 0;
            let kind = if (ev.mask & IN_Q_OVERFLOW) != 0 {
                FsEventKind::Overflow
            } else if (ev.mask & IN_CREATE) != 0 {
                if is_dir && self.recursive {
                    let _ = self.add_tree(&path);
                }
                FsEventKind::Created
            } else if (ev.mask & (IN_DELETE | IN_DELETE_SELF)) != 0 {
                FsEventKind::Removed
            } else if (ev.mask & (IN_MOVED_FROM | IN_MOVED_TO | IN_MOVE_SELF)) != 0 {
                FsEventKind::Renamed
            } else if (ev.mask & IN_ATTRIB) != 0 {
                FsEventKind::Metadata
            } else {
                FsEventKind::Modified
            };
            out.push(FsEvent { path, kind, is_dir });
            off = name_end;
        }
        Ok(out)
    }

    fn wake(&self) {
        let one = 1u64;
        unsafe {
            write(self.wake_fd, (&raw const one).cast(), 8);
        }
    }
}

// ---------------------------------------------------------------------------
// epoll + timerfd + eventfd EventPoller
// ---------------------------------------------------------------------------

pub struct LinuxPoller {
    epfd: RawFd,
    wake_fd: RawFd,
    wake_token: Mutex<u64>,
    timers: Mutex<HashMap<u64, RawFd>>,
    timer_tokens: Mutex<HashMap<RawFd, u64>>,
}

const WAKE_SENTINEL_TAG: u64 = 1u64 << 63;
const TIMER_SENTINEL_TAG: u64 = 1u64 << 62;

impl LinuxPoller {
    fn new() -> Result<Self, String> {
        let epfd = unsafe { epoll_create1(EPOLL_CLOEXEC) };
        if epfd < 0 {
            return Err(format!("epoll_create1 failed: {}", std::io::Error::last_os_error()));
        }
        let wake_fd = unsafe { eventfd(0, EFD_NONBLOCK | EFD_CLOEXEC) };
        if wake_fd < 0 {
            unsafe { close(epfd) };
            return Err(format!("eventfd failed: {}", std::io::Error::last_os_error()));
        }
        let mut ev = EpollEvent { events: EPOLLIN, data: WAKE_SENTINEL_TAG };
        if unsafe { epoll_ctl(epfd, EPOLL_CTL_ADD, wake_fd, &mut ev) } != 0 {
            unsafe {
                close(wake_fd);
                close(epfd);
            }
            return Err("epoll_ctl(add wake_fd) failed".into());
        }
        Ok(Self {
            epfd,
            wake_fd,
            wake_token: Mutex::new(0),
            timers: Mutex::new(HashMap::new()),
            timer_tokens: Mutex::new(HashMap::new()),
        })
    }
}

impl Drop for LinuxPoller {
    fn drop(&mut self) {
        for fd in self.timers.lock().unwrap_or_else(|e| e.into_inner()).values() {
            unsafe { close(*fd) };
        }
        unsafe {
            close(self.wake_fd);
            close(self.epfd);
        }
    }
}

impl EventPoller for LinuxPoller {
    fn register_handle(&self, handle: usize, token: u64, interest: PollInterest) -> Result<(), String> {
        let mut mask = 0u32;
        if interest.readable {
            mask |= EPOLLIN;
        }
        if interest.writable {
            mask |= EPOLLOUT;
        }
        if interest.edge_triggered {
            mask |= EPOLLET;
        }
        let mut ev = EpollEvent { events: mask, data: token & !(WAKE_SENTINEL_TAG | TIMER_SENTINEL_TAG) };
        let rc = unsafe { epoll_ctl(self.epfd, EPOLL_CTL_ADD, handle as c_int, &mut ev) };
        if rc != 0 {
            return Err(format!("epoll_ctl(ADD) failed: {}", std::io::Error::last_os_error()));
        }
        Ok(())
    }

    fn unregister_handle(&self, handle: usize) -> Result<(), String> {
        let rc = unsafe { epoll_ctl(self.epfd, EPOLL_CTL_DEL, handle as c_int, std::ptr::null_mut()) };
        if rc != 0 {
            return Err(format!("epoll_ctl(DEL) failed: {}", std::io::Error::last_os_error()));
        }
        Ok(())
    }

    fn set_timer(&self, token: u64, initial: Duration, interval: Option<Duration>) -> Result<(), String> {
        let mut timers = self.timers.lock().unwrap_or_else(|e| e.into_inner());
        let tfd = if let Some(&existing) = timers.get(&token) {
            existing
        } else {
            let fd = unsafe { timerfd_create(CLOCK_MONOTONIC, TFD_NONBLOCK | TFD_CLOEXEC) };
            if fd < 0 {
                return Err(format!("timerfd_create failed: {}", std::io::Error::last_os_error()));
            }
            let mut ev = EpollEvent { events: EPOLLIN, data: TIMER_SENTINEL_TAG | (fd as u64) };
            if unsafe { epoll_ctl(self.epfd, EPOLL_CTL_ADD, fd, &mut ev) } != 0 {
                unsafe { close(fd) };
                return Err("epoll_ctl(ADD timerfd) failed".into());
            }
            timers.insert(token, fd);
            self.timer_tokens.lock().unwrap_or_else(|e| e.into_inner()).insert(fd, token);
            fd
        };
        let to_ts = |d: Duration| Timespec {
            tv_sec: d.as_secs() as i64,
            tv_nsec: d.subsec_nanos() as i64,
        };
        let mut val = to_ts(initial);
        if val.tv_sec == 0 && val.tv_nsec == 0 {
            val.tv_nsec = 1; // arm immediately instead of disarming
        }
        let spec = ITimerSpec {
            it_interval: interval.map(to_ts).unwrap_or_default(),
            it_value: val,
        };
        if unsafe { timerfd_settime(tfd, 0, &spec, std::ptr::null_mut()) } != 0 {
            return Err(format!("timerfd_settime failed: {}", std::io::Error::last_os_error()));
        }
        Ok(())
    }

    fn cancel_timer(&self, token: u64) -> Result<(), String> {
        if let Some(fd) = self.timers.lock().unwrap_or_else(|e| e.into_inner()).remove(&token) {
            self.timer_tokens.lock().unwrap_or_else(|e| e.into_inner()).remove(&fd);
            unsafe {
                epoll_ctl(self.epfd, EPOLL_CTL_DEL, fd, std::ptr::null_mut());
                close(fd);
            }
        }
        Ok(())
    }

    fn wake(&self, token: u64) -> Result<(), String> {
        *self.wake_token.lock().unwrap_or_else(|e| e.into_inner()) = token;
        let one = 1u64;
        let n = unsafe { write(self.wake_fd, (&raw const one).cast(), 8) };
        if n < 0 {
            return Err(format!("eventfd write failed: {}", std::io::Error::last_os_error()));
        }
        Ok(())
    }

    fn wait(&self, out: &mut Vec<PollEvent>, timeout: Option<Duration>) -> Result<usize, String> {
        let mut raw = [EpollEvent::default(); 64];
        let ms = match timeout {
            Some(d) => d.as_millis().min(i32::MAX as u128) as c_int,
            None => -1,
        };
        let n = unsafe { epoll_wait(self.epfd, raw.as_mut_ptr(), raw.len() as c_int, ms) };
        if n < 0 {
            let err = std::io::Error::last_os_error();
            if err.kind() == std::io::ErrorKind::Interrupted {
                return Ok(0);
            }
            return Err(format!("epoll_wait failed: {err}"));
        }
        let count = n as usize;
        for ev in &raw[..count] {
            let data = ev.data;
            let flags = ev.events;
            if data == WAKE_SENTINEL_TAG {
                let mut v = 0u64;
                unsafe { read(self.wake_fd, (&raw mut v).cast(), 8) };
                let tok = *self.wake_token.lock().unwrap_or_else(|e| e.into_inner());
                out.push(PollEvent {
                    token: tok,
                    readable: true,
                    writable: false,
                    error: false,
                    hangup: false,
                    is_timer: false,
                    is_user: true,
                });
            } else if (data & TIMER_SENTINEL_TAG) != 0 {
                let tfd = (data & !TIMER_SENTINEL_TAG) as RawFd;
                let mut exp = 0u64;
                unsafe { read(tfd, (&raw mut exp).cast(), 8) };
                let tok = self
                    .timer_tokens
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .get(&tfd)
                    .copied()
                    .unwrap_or(0);
                out.push(PollEvent {
                    token: tok,
                    readable: true,
                    writable: false,
                    error: false,
                    hangup: false,
                    is_timer: true,
                    is_user: false,
                });
            } else {
                out.push(PollEvent {
                    token: data,
                    readable: (flags & EPOLLIN) != 0,
                    writable: (flags & EPOLLOUT) != 0,
                    error: (flags & EPOLLERR) != 0,
                    hangup: (flags & EPOLLHUP) != 0,
                    is_timer: false,
                    is_user: false,
                });
            }
        }
        Ok(count)
    }
}

// ---------------------------------------------------------------------------
// SignalEvent (eventfd) & Unix IPC Channel
// ---------------------------------------------------------------------------

pub struct LinuxSignalEvent {
    fd: RawFd,
}

impl LinuxSignalEvent {
    fn new() -> Result<Self, String> {
        let fd = unsafe { eventfd(0, EFD_NONBLOCK | EFD_CLOEXEC) };
        if fd < 0 {
            return Err(format!("eventfd failed: {}", std::io::Error::last_os_error()));
        }
        Ok(Self { fd })
    }
}

impl Drop for LinuxSignalEvent {
    fn drop(&mut self) {
        unsafe { close(self.fd) };
    }
}

impl SignalEvent for LinuxSignalEvent {
    fn signal(&self) -> Result<(), String> {
        let one = 1u64;
        if unsafe { write(self.fd, (&raw const one).cast(), 8) } < 0 {
            return Err(format!("eventfd signal failed: {}", std::io::Error::last_os_error()));
        }
        Ok(())
    }

    fn wait(&self, timeout: Option<Duration>) -> Result<bool, String> {
        let mut pfd = PollFd { fd: self.fd, events: POLLIN, revents: 0 };
        let ms = timeout.map_or(-1, |d| d.as_millis().min(i32::MAX as u128) as c_int);
        let rc = unsafe { poll(&mut pfd, 1, ms) };
        if rc < 0 {
            return Err(format!("poll(eventfd) failed: {}", std::io::Error::last_os_error()));
        }
        if rc == 0 {
            return Ok(false);
        }
        let mut v = 0u64;
        unsafe { read(self.fd, (&raw mut v).cast(), 8) };
        Ok(true)
    }

    fn reset(&self) -> Result<(), String> {
        let mut v = 0u64;
        unsafe { read(self.fd, (&raw mut v).cast(), 8) };
        Ok(())
    }

    fn native_handle(&self) -> usize {
        self.fd as usize
    }
}

fn ipc_socket_path(name: &str) -> PathBuf {
    let runtime_dir = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/tmp".into());
    let safe: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' { c } else { '_' })
        .collect();
    PathBuf::from(runtime_dir).join(format!("obuntu-mac-ipc-{safe}.sock"))
}

pub struct LinuxIpcServer {
    path: PathBuf,
    listener: UnixListener,
    stream: Mutex<Option<UnixStream>>,
}

impl Drop for LinuxIpcServer {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

impl IpcChannel for LinuxIpcServer {
    fn send(&self, payload: &[u8], _handles: &[usize]) -> Result<usize, String> {
        let mut guard = self.stream.lock().unwrap_or_else(|e| e.into_inner());
        if guard.is_none() {
            let (s, _) = self.listener.accept().map_err(|e| format!("unix accept: {e}"))?;
            *guard = Some(s);
        }
        let s = guard.as_mut().unwrap();
        s.write(payload).map_err(|e| format!("unix send: {e}"))
    }

    fn recv(&self, buf: &mut [u8], _handles_out: &mut Vec<usize>, timeout: Option<Duration>) -> Result<usize, String> {
        let mut guard = self.stream.lock().unwrap_or_else(|e| e.into_inner());
        if guard.is_none() {
            let (s, _) = self.listener.accept().map_err(|e| format!("unix accept: {e}"))?;
            *guard = Some(s);
        }
        let s = guard.as_mut().unwrap();
        let _ = s.set_read_timeout(timeout);
        s.read(buf).map_err(|e| format!("unix recv: {e}"))
    }

    fn native_handle(&self) -> usize {
        self.listener.as_raw_fd() as usize
    }
}

pub struct LinuxIpcClient {
    stream: Mutex<UnixStream>,
}

impl IpcChannel for LinuxIpcClient {
    fn send(&self, payload: &[u8], _handles: &[usize]) -> Result<usize, String> {
        self.stream
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .write(payload)
            .map_err(|e| format!("unix client send: {e}"))
    }

    fn recv(&self, buf: &mut [u8], _handles_out: &mut Vec<usize>, timeout: Option<Duration>) -> Result<usize, String> {
        let mut s = self.stream.lock().unwrap_or_else(|e| e.into_inner());
        let _ = s.set_read_timeout(timeout);
        s.read(buf).map_err(|e| format!("unix client recv: {e}"))
    }

    fn native_handle(&self) -> usize {
        self.stream.lock().unwrap_or_else(|e| e.into_inner()).as_raw_fd() as usize
    }
}

// ---------------------------------------------------------------------------
// LinuxOs
// ---------------------------------------------------------------------------

pub struct LinuxOs;

impl LinuxOs {
    pub fn new() -> Self {
        Self
    }
}

impl Default for LinuxOs {
    fn default() -> Self {
        Self::new()
    }
}

fn parse_proc_kb(content: &str, key: &str) -> Option<u64> {
    for line in content.lines() {
        if let Some(rest) = line.strip_prefix(key) {
            let num = rest.split_whitespace().next()?.parse::<u64>().ok()?;
            return Some(num * 1024);
        }
    }
    None
}

pub enum LinuxIpcChannel {
    Server(LinuxIpcServer),
    Client(LinuxIpcClient),
}

impl IpcChannel for LinuxIpcChannel {
    fn send(&self, payload: &[u8], handles: &[usize]) -> Result<usize, String> {
        match self {
            Self::Server(s) => s.send(payload, handles),
            Self::Client(c) => c.send(payload, handles),
        }
    }

    fn recv(&self, buf: &mut [u8], handles_out: &mut Vec<usize>, timeout: Option<Duration>) -> Result<usize, String> {
        match self {
            Self::Server(s) => s.recv(buf, handles_out, timeout),
            Self::Client(c) => c.recv(buf, handles_out, timeout),
        }
    }

    fn native_handle(&self) -> usize {
        match self {
            Self::Server(s) => s.native_handle(),
            Self::Client(c) => c.native_handle(),
        }
    }
}

impl HostOs for LinuxOs {
    type Watcher = LinuxFsWatcher;
    type Poller = LinuxPoller;
    type Ipc = LinuxIpcChannel;
    type Signal = LinuxSignalEvent;

    fn watch_directory(&self, path: &Path, recursive: bool) -> Result<Self::Watcher, String> {
        LinuxFsWatcher::new(path, recursive)
    }

    fn create_poller(&self) -> Result<Self::Poller, String> {
        LinuxPoller::new()
    }

    fn create_ipc_server(&self, name: &str) -> Result<Self::Ipc, String> {
        let path = ipc_socket_path(name);
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path).map_err(|e| format!("bind {}: {e}", path.display()))?;
        Ok(LinuxIpcChannel::Server(LinuxIpcServer { path, listener, stream: Mutex::new(None) }))
    }

    fn connect_ipc(&self, name: &str) -> Result<Self::Ipc, String> {
        let path = ipc_socket_path(name);
        let stream = UnixStream::connect(&path).map_err(|e| format!("connect {}: {e}", path.display()))?;
        Ok(LinuxIpcChannel::Client(LinuxIpcClient { stream: Mutex::new(stream) }))
    }

    fn create_signal_event(&self) -> Result<Self::Signal, String> {
        LinuxSignalEvent::new()
    }

    fn system_info(&self) -> HostSystemInfo {
        let page_size = unsafe { sysconf(SC_PAGESIZE) }.max(4096) as usize;
        let logical_cpus = unsafe { sysconf(SC_NPROCESSORS_ONLN) }.max(1) as u32;
        let meminfo = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
        let total_memory_bytes = parse_proc_kb(&meminfo, "MemTotal:").unwrap_or(0);
        let available_memory_bytes = parse_proc_kb(&meminfo, "MemAvailable:").unwrap_or(0);
        let uptime_secs = std::fs::read_to_string("/proc/uptime")
            .ok()
            .and_then(|s| s.split_whitespace().next()?.parse::<f64>().ok())
            .map_or(0, |v| v as u64);
        let hostname = std::fs::read_to_string("/proc/sys/kernel/hostname")
            .map(|s| s.trim().to_owned())
            .unwrap_or_else(|_| "obuntu".into());
        let os_version = std::fs::read_to_string("/proc/sys/kernel/osrelease")
            .map(|s| s.trim().to_owned())
            .unwrap_or_else(|_| "6.x".into());
        let arch = if cfg!(target_arch = "x86_64") { "x86_64" } else { "aarch64" }.into();
        let _ = CStr::from_bytes_with_nul(b"\0");
        HostSystemInfo {
            os_name: "Linux".into(),
            os_version,
            arch,
            hostname,
            logical_cpus,
            physical_cpus: (logical_cpus / 2).max(1),
            page_size,
            total_memory_bytes,
            available_memory_bytes,
            uptime_secs,
        }
    }

    fn process_memory_stats(&self) -> ProcessMemoryStats {
        let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
        let rollup = std::fs::read_to_string("/proc/self/smaps_rollup").unwrap_or_default();
        let rss_bytes = parse_proc_kb(&status, "VmRSS:").unwrap_or(0);
        let virtual_bytes = parse_proc_kb(&status, "VmSize:").unwrap_or(0);
        let private_bytes = parse_proc_kb(&rollup, "Private_Dirty:")
            .unwrap_or(0)
            .saturating_add(parse_proc_kb(&rollup, "Private_Clean:").unwrap_or(0));
        ProcessMemoryStats { rss_bytes, private_bytes, virtual_bytes }
    }

    fn power_status(&self) -> PowerStatus {
        let mut on_ac_power = true;
        let mut has_battery = false;
        let mut battery_percent = 100u8;
        let mut is_charging = false;

        if let Ok(entries) = std::fs::read_dir("/sys/class/power_supply") {
            for ent in entries.flatten() {
                let p = ent.path();
                let kind = std::fs::read_to_string(p.join("type")).unwrap_or_default();
                match kind.trim() {
                    "Mains" => {
                        if let Ok(online) = std::fs::read_to_string(p.join("online")) {
                            on_ac_power = online.trim() == "1";
                        }
                    }
                    "Battery" => {
                        has_battery = true;
                        if let Ok(cap) = std::fs::read_to_string(p.join("capacity")) {
                            if let Ok(pct) = cap.trim().parse::<u8>() {
                                battery_percent = pct.min(100);
                            }
                        }
                        if let Ok(st) = std::fs::read_to_string(p.join("status")) {
                            is_charging = st.trim().eq_ignore_ascii_case("Charging");
                            if st.trim().eq_ignore_ascii_case("Discharging") {
                                on_ac_power = false;
                            }
                        }
                    }
                    _ => {}
                }
            }
        }

        PowerStatus {
            on_ac_power,
            has_battery,
            battery_percent,
            is_charging,
            time_remaining_secs: None,
            thermal_state: ThermalState::Nominal,
        }
    }
}
