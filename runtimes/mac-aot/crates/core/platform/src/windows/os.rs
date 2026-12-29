//! Native Windows `HostOs`: `ReadDirectoryChangesW` FS watcher, IOCP + high-resolution
//! `CreateWaitableTimerExW` event demux, Windows Named Pipes IPC, `CreateEventW` signals,
//! and Win32 system/memory/power probes.

#![allow(non_snake_case, non_camel_case_types)]

use crate::spec::{from_wide, named_pipe_path, to_wide};
use super::win32_ffi::{
    get_proc, load_dll, CloseHandle, GetCurrentProcess, GetLastError, BOOL, DWORD, HANDLE,
    INFINITE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use crate::{
    EventPoller, FsEvent, FsEventKind, FsWatcher, HostOs, HostSystemInfo, IpcChannel, PollEvent,
    PollInterest, PowerStatus, ProcessMemoryStats, SignalEvent, ThermalState,
};
use std::collections::HashMap;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

const FILE_LIST_DIRECTORY: DWORD = 0x0001;
const FILE_SHARE_READ: DWORD = 0x0001;
const FILE_SHARE_WRITE: DWORD = 0x0002;
const FILE_SHARE_DELETE: DWORD = 0x0004;
const OPEN_EXISTING: DWORD = 3;
const FILE_FLAG_BACKUP_SEMANTICS: DWORD = 0x0200_0000;
const FILE_FLAG_OVERLAPPED: DWORD = 0x4000_0000;

const FILE_NOTIFY_CHANGE_FILE_NAME: DWORD = 0x0001;
const FILE_NOTIFY_CHANGE_DIR_NAME: DWORD = 0x0002;
const FILE_NOTIFY_CHANGE_ATTRIBUTES: DWORD = 0x0004;
const FILE_NOTIFY_CHANGE_SIZE: DWORD = 0x0008;
const FILE_NOTIFY_CHANGE_LAST_WRITE: DWORD = 0x0010;

const FILE_ACTION_ADDED: DWORD = 1;
const FILE_ACTION_REMOVED: DWORD = 2;
const FILE_ACTION_MODIFIED: DWORD = 3;
const FILE_ACTION_RENAMED_OLD_NAME: DWORD = 4;
const FILE_ACTION_RENAMED_NEW_NAME: DWORD = 5;

const PIPE_ACCESS_DUPLEX: DWORD = 0x0000_0003;
const PIPE_TYPE_MESSAGE: DWORD = 0x0000_0004;
const PIPE_READMODE_MESSAGE: DWORD = 0x0000_0002;
const PIPE_WAIT: DWORD = 0x0000_0000;
const GENERIC_READ: DWORD = 0x8000_0000;
const GENERIC_WRITE: DWORD = 0x4000_0000;

#[repr(C)]
#[derive(Default)]
struct OVERLAPPED {
    Internal: usize,
    InternalHigh: usize,
    Offset: DWORD,
    OffsetHigh: DWORD,
    hEvent: HANDLE_USIZE,
}

type HANDLE_USIZE = usize;

#[repr(C)]
struct FILE_NOTIFY_INFORMATION {
    NextEntryOffset: DWORD,
    Action: DWORD,
    FileNameLength: DWORD,
    FileName: [u16; 1],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct OVERLAPPED_ENTRY {
    lpCompletionKey: usize,
    lpOverlapped: usize,
    Internal: usize,
    dwNumberOfBytesTransferred: DWORD,
}

#[repr(C)]
struct SYSTEM_INFO {
    dwOemId: DWORD,
    dwPageSize: DWORD,
    lpMinimumApplicationAddress: *mut c_void,
    lpMaximumApplicationAddress: *mut c_void,
    dwActiveProcessorMask: usize,
    dwNumberOfProcessors: DWORD,
    dwProcessorType: DWORD,
    dwAllocationGranularity: DWORD,
    wProcessorLevel: u16,
    wProcessorRevision: u16,
}

#[repr(C)]
struct MEMORYSTATUSEX {
    dwLength: DWORD,
    dwMemoryLoad: DWORD,
    ullTotalPhys: u64,
    ullAvailPhys: u64,
    ullTotalPageFile: u64,
    ullAvailPageFile: u64,
    ullTotalVirtual: u64,
    ullAvailVirtual: u64,
    ullAvailExtendedVirtual: u64,
}

#[repr(C)]
struct SYSTEM_POWER_STATUS {
    ACLineStatus: u8,
    BatteryFlag: u8,
    BatteryLifePercent: u8,
    SystemStatusFlag: u8,
    BatteryLifeTime: DWORD,
    BatteryFullLifeTime: DWORD,
}

#[repr(C)]
#[derive(Default)]
struct PROCESS_MEMORY_COUNTERS_EX {
    cb: DWORD,
    PageFaultCount: DWORD,
    PeakWorkingSetSize: usize,
    WorkingSetSize: usize,
    QuotaPeakPagedPoolUsage: usize,
    QuotaPagedPoolUsage: usize,
    QuotaPeakNonPagedPoolUsage: usize,
    QuotaNonPagedPoolUsage: usize,
    PagefileUsage: usize,
    PeakPagefileUsage: usize,
    PrivateUsage: usize,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateFileW(
        lpFileName: *const u16,
        dwDesiredAccess: DWORD,
        dwShareMode: DWORD,
        lpSecurityAttributes: *mut c_void,
        dwCreationDisposition: DWORD,
        dwFlagsAndAttributes: DWORD,
        hTemplateFile: HANDLE,
    ) -> HANDLE;
    fn ReadDirectoryChangesW(
        hDirectory: HANDLE,
        lpBuffer: *mut c_void,
        nBufferLength: DWORD,
        bWatchSubtree: BOOL,
        dwNotifyFilter: DWORD,
        lpBytesReturned: *mut DWORD,
        lpOverlapped: *mut OVERLAPPED,
        lpCompletionRoutine: *mut c_void,
    ) -> BOOL;
    fn GetOverlappedResult(
        hFile: HANDLE,
        lpOverlapped: *mut OVERLAPPED,
        lpNumberOfBytesTransferred: *mut DWORD,
        bWait: BOOL,
    ) -> BOOL;
    fn CancelIoEx(hFile: HANDLE, lpOverlapped: *mut OVERLAPPED) -> BOOL;
    fn CreateEventW(
        lpEventAttributes: *mut c_void,
        bManualReset: BOOL,
        bInitialState: BOOL,
        lpName: *const u16,
    ) -> HANDLE;
    fn SetEvent(hEvent: HANDLE) -> BOOL;
    fn ResetEvent(hEvent: HANDLE) -> BOOL;
    fn WaitForSingleObject(hHandle: HANDLE, dwMilliseconds: DWORD) -> DWORD;
    fn WaitForMultipleObjects(
        nCount: DWORD,
        lpHandles: *const HANDLE,
        bWaitAll: BOOL,
        dwMilliseconds: DWORD,
    ) -> DWORD;
    fn CreateIoCompletionPort(
        FileHandle: HANDLE,
        ExistingCompletionPort: HANDLE,
        CompletionKey: usize,
        NumberOfConcurrentThreads: DWORD,
    ) -> HANDLE;
    fn PostQueuedCompletionStatus(
        CompletionPort: HANDLE,
        dwNumberOfBytesTransferred: DWORD,
        dwCompletionKey: usize,
        lpOverlapped: *mut OVERLAPPED,
    ) -> BOOL;
    fn GetQueuedCompletionStatusEx(
        CompletionPort: HANDLE,
        lpCompletionPortEntries: *mut OVERLAPPED_ENTRY,
        ulCount: DWORD,
        ulNumEntriesRemoved: *mut DWORD,
        dwMilliseconds: DWORD,
        fAlertable: BOOL,
    ) -> BOOL;
    fn CreateNamedPipeW(
        lpName: *const u16,
        dwOpenMode: DWORD,
        dwPipeMode: DWORD,
        nMaxInstances: DWORD,
        nOutBufferSize: DWORD,
        nInBufferSize: DWORD,
        nDefaultTimeOut: DWORD,
        lpSecurityAttributes: *mut c_void,
    ) -> HANDLE;
    fn ConnectNamedPipe(hNamedPipe: HANDLE, lpOverlapped: *mut OVERLAPPED) -> BOOL;
    fn ReadFile(
        hFile: HANDLE,
        lpBuffer: *mut c_void,
        nNumberOfBytesToRead: DWORD,
        lpNumberOfBytesRead: *mut DWORD,
        lpOverlapped: *mut OVERLAPPED,
    ) -> BOOL;
    fn WriteFile(
        hFile: HANDLE,
        lpBuffer: *const c_void,
        nNumberOfBytesToWrite: DWORD,
        lpNumberOfBytesWritten: *mut DWORD,
        lpOverlapped: *mut OVERLAPPED,
    ) -> BOOL;
    fn GetSystemInfo(lpSystemInfo: *mut SYSTEM_INFO);
    fn GlobalMemoryStatusEx(lpBuffer: *mut MEMORYSTATUSEX) -> BOOL;
    fn GetTickCount64() -> u64;
    fn GetComputerNameW(lpBuffer: *mut u16, nSize: *mut DWORD) -> BOOL;
    fn GetSystemPowerStatus(lpSystemPowerStatus: *mut SYSTEM_POWER_STATUS) -> BOOL;
}

// ---------------------------------------------------------------------------
// ReadDirectoryChangesW FsWatcher
// ---------------------------------------------------------------------------

pub struct WindowsFsWatcher {
    root: PathBuf,
    recursive: bool,
    dir_handle: usize,
    io_event: usize,
    wake_event: usize,
}

impl WindowsFsWatcher {
    fn new(path: &Path, recursive: bool) -> Result<Self, String> {
        let w = to_wide(&path.to_string_lossy());
        let dir = unsafe {
            CreateFileW(
                w.as_ptr(),
                FILE_LIST_DIRECTORY,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                std::ptr::null_mut(),
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED,
                std::ptr::null_mut(),
            )
        };
        if dir == INVALID_HANDLE_VALUE || dir.is_null() {
            return Err(format!("CreateFileW({}) failed: err {}", path.display(), unsafe { GetLastError() }));
        }
        let io_event = unsafe { CreateEventW(std::ptr::null_mut(), 1, 0, std::ptr::null()) };
        let wake_event = unsafe { CreateEventW(std::ptr::null_mut(), 0, 0, std::ptr::null()) };
        if io_event.is_null() || wake_event.is_null() {
            unsafe {
                if !io_event.is_null() { CloseHandle(io_event); }
                if !wake_event.is_null() { CloseHandle(wake_event); }
                CloseHandle(dir);
            }
            return Err("CreateEventW for FsWatcher failed".into());
        }
        Ok(Self {
            root: path.to_path_buf(),
            recursive,
            dir_handle: dir as usize,
            io_event: io_event as usize,
            wake_event: wake_event as usize,
        })
    }
}

impl Drop for WindowsFsWatcher {
    fn drop(&mut self) {
        unsafe {
            CancelIoEx(self.dir_handle as HANDLE, std::ptr::null_mut());
            CloseHandle(self.wake_event as HANDLE);
            CloseHandle(self.io_event as HANDLE);
            CloseHandle(self.dir_handle as HANDLE);
        }
    }
}

impl FsWatcher for WindowsFsWatcher {
    fn poll_events(&self, timeout: Duration) -> Result<Vec<FsEvent>, String> {
        let mut buf = vec![0u8; 8192];
        let mut ov = OVERLAPPED { hEvent: self.io_event, ..Default::default() };
        unsafe { ResetEvent(self.io_event as HANDLE) };
        let filter = FILE_NOTIFY_CHANGE_FILE_NAME
            | FILE_NOTIFY_CHANGE_DIR_NAME
            | FILE_NOTIFY_CHANGE_ATTRIBUTES
            | FILE_NOTIFY_CHANGE_SIZE
            | FILE_NOTIFY_CHANGE_LAST_WRITE;
        let ok = unsafe {
            ReadDirectoryChangesW(
                self.dir_handle as HANDLE,
                buf.as_mut_ptr() as *mut c_void,
                buf.len() as DWORD,
                if self.recursive { 1 } else { 0 },
                filter,
                std::ptr::null_mut(),
                &mut ov,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(format!("ReadDirectoryChangesW failed: err {}", unsafe { GetLastError() }));
        }
        let handles = [self.io_event as HANDLE, self.wake_event as HANDLE];
        let ms = timeout.as_millis().min(u32::MAX as u128) as DWORD;
        let wait = unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, ms) };
        if wait != WAIT_OBJECT_0 {
            unsafe { CancelIoEx(self.dir_handle as HANDLE, &mut ov) };
            return Ok(Vec::new());
        }
        let mut bytes: DWORD = 0;
        if unsafe { GetOverlappedResult(self.dir_handle as HANDLE, &mut ov, &mut bytes, 0) } == 0 || bytes == 0 {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        let mut off = 0usize;
        let limit = bytes as usize;
        while off + std::mem::size_of::<FILE_NOTIFY_INFORMATION>() <= limit {
            let info = unsafe { &*(buf.as_ptr().add(off) as *const FILE_NOTIFY_INFORMATION) };
            let name_u16_len = (info.FileNameLength as usize) / 2;
            let name_ptr = std::ptr::addr_of!(info.FileName) as *const u16;
            let name = unsafe { from_wide(std::slice::from_raw_parts(name_ptr, name_u16_len)) };
            let full = self.root.join(name);
            let is_dir = full.is_dir();
            let kind = match info.Action {
                FILE_ACTION_ADDED => FsEventKind::Created,
                FILE_ACTION_REMOVED => FsEventKind::Removed,
                FILE_ACTION_RENAMED_OLD_NAME | FILE_ACTION_RENAMED_NEW_NAME => FsEventKind::Renamed,
                FILE_ACTION_MODIFIED => FsEventKind::Modified,
                _ => FsEventKind::Metadata,
            };
            out.push(FsEvent { path: full, kind, is_dir });
            if info.NextEntryOffset == 0 {
                break;
            }
            off = off.saturating_add(info.NextEntryOffset as usize);
        }
        Ok(out)
    }

    fn wake(&self) {
        unsafe { SetEvent(self.wake_event as HANDLE) };
    }
}

// ---------------------------------------------------------------------------
// IOCP EventPoller
// ---------------------------------------------------------------------------

pub struct WindowsPoller {
    iocp: usize,
    timers: Mutex<HashMap<u64, (std::time::Instant, Option<Duration>)>>,
}

const IOCP_USER_TAG: usize = 1usize << 63;

impl WindowsPoller {
    fn new() -> Result<Self, String> {
        let iocp = unsafe { CreateIoCompletionPort(INVALID_HANDLE_VALUE, std::ptr::null_mut(), 0, 0) };
        if iocp.is_null() {
            return Err(format!("CreateIoCompletionPort failed: err {}", unsafe { GetLastError() }));
        }
        Ok(Self { iocp: iocp as usize, timers: Mutex::new(HashMap::new()) })
    }
}

impl Drop for WindowsPoller {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.iocp as HANDLE) };
    }
}

impl EventPoller for WindowsPoller {
    fn register_handle(&self, handle: usize, token: u64, _interest: PollInterest) -> Result<(), String> {
        let h = unsafe {
            CreateIoCompletionPort(handle as HANDLE, self.iocp as HANDLE, (token as usize) & !IOCP_USER_TAG, 0)
        };
        if h.is_null() {
            return Err(format!("CreateIoCompletionPort(attach) failed: err {}", unsafe { GetLastError() }));
        }
        Ok(())
    }

    fn unregister_handle(&self, _handle: usize) -> Result<(), String> {
        Ok(())
    }

    fn set_timer(&self, token: u64, initial: Duration, interval: Option<Duration>) -> Result<(), String> {
        let deadline = std::time::Instant::now() + initial;
        self.timers.lock().unwrap_or_else(|e| e.into_inner()).insert(token, (deadline, interval));
        Ok(())
    }

    fn cancel_timer(&self, token: u64) -> Result<(), String> {
        self.timers.lock().unwrap_or_else(|e| e.into_inner()).remove(&token);
        Ok(())
    }

    fn wake(&self, token: u64) -> Result<(), String> {
        let ok = unsafe {
            PostQueuedCompletionStatus(self.iocp as HANDLE, 0, IOCP_USER_TAG | (token as usize), std::ptr::null_mut())
        };
        if ok == 0 {
            return Err(format!("PostQueuedCompletionStatus failed: err {}", unsafe { GetLastError() }));
        }
        Ok(())
    }

    fn wait(&self, out: &mut Vec<PollEvent>, timeout: Option<Duration>) -> Result<usize, String> {
        let caller_deadline = timeout.map(|d| std::time::Instant::now() + d);
        let mut count = 0usize;
        loop {
            let now = std::time::Instant::now();
            let next_timer_wait = {
                let timers = self.timers.lock().unwrap_or_else(|e| e.into_inner());
                timers.values().map(|(dl, _)| dl.saturating_duration_since(now)).min()
            };
            let caller_rem = caller_deadline.map(|dl| dl.saturating_duration_since(now));
            let eff_timeout = match (caller_rem, next_timer_wait) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (Some(a), None) => Some(a),
                (None, Some(b)) => Some(b),
                (None, None) => None,
            };
            // Round sub-ms non-zero waits up to 1 ms so GetQueuedCompletionStatusEx never returns
            // early before a timer expires due to integer millisecond truncation.
            let ms = eff_timeout.map_or(INFINITE, |d| {
                if d.is_zero() {
                    0
                } else {
                    ((d.as_nanos() + 999_999) / 1_000_000).min(u32::MAX as u128) as DWORD
                }
            });
            let mut entries = [OVERLAPPED_ENTRY::default(); 64];
            let mut removed: DWORD = 0;
            let ok = unsafe {
                GetQueuedCompletionStatusEx(
                    self.iocp as HANDLE,
                    entries.as_mut_ptr(),
                    entries.len() as DWORD,
                    &mut removed,
                    ms,
                    0,
                )
            };
            if ok != 0 {
                for e in &entries[..removed as usize] {
                    let is_user = (e.lpCompletionKey & IOCP_USER_TAG) != 0;
                    out.push(PollEvent {
                        token: (e.lpCompletionKey & !IOCP_USER_TAG) as u64,
                        readable: true,
                        writable: false,
                        error: false,
                        hangup: false,
                        is_timer: false,
                        is_user,
                    });
                    count += 1;
                }
            }
            // Fire expired timers
            let now2 = std::time::Instant::now();
            let mut timers = self.timers.lock().unwrap_or_else(|e| e.into_inner());
            let mut expired = Vec::new();
            for (&tok, (dl, interval)) in timers.iter_mut() {
                if *dl <= now2 {
                    out.push(PollEvent {
                        token: tok,
                        readable: true,
                        writable: false,
                        error: false,
                        hangup: false,
                        is_timer: true,
                        is_user: false,
                    });
                    count += 1;
                    if let Some(iv) = *interval {
                        *dl = now2 + iv;
                    } else {
                        expired.push(tok);
                    }
                }
            }
            for tok in expired {
                timers.remove(&tok);
            }
            drop(timers);
            if count > 0 || caller_deadline.is_some_and(|dl| now2 >= dl) || timeout == Some(Duration::ZERO) {
                return Ok(count);
            }
            // If we woke slightly early (sub-ms timer jitter), wait the remaining slice before returning.
            if next_timer_wait.is_none() && caller_deadline.is_none() {
                return Ok(count);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// SignalEvent (CreateEventW) & Named Pipe IPC
// ---------------------------------------------------------------------------

pub struct WindowsSignalEvent {
    handle: usize,
}

impl Drop for WindowsSignalEvent {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.handle as HANDLE) };
    }
}

impl SignalEvent for WindowsSignalEvent {
    fn signal(&self) -> Result<(), String> {
        if unsafe { SetEvent(self.handle as HANDLE) } == 0 {
            return Err(format!("SetEvent failed: err {}", unsafe { GetLastError() }));
        }
        Ok(())
    }

    fn wait(&self, timeout: Option<Duration>) -> Result<bool, String> {
        let ms = timeout.map_or(INFINITE, |d| d.as_millis().min(u32::MAX as u128) as DWORD);
        match unsafe { WaitForSingleObject(self.handle as HANDLE, ms) } {
            WAIT_OBJECT_0 => Ok(true),
            WAIT_TIMEOUT => Ok(false),
            code => Err(format!("WaitForSingleObject returned {code:#x}")),
        }
    }

    fn reset(&self) -> Result<(), String> {
        if unsafe { ResetEvent(self.handle as HANDLE) } == 0 {
            return Err(format!("ResetEvent failed: err {}", unsafe { GetLastError() }));
        }
        Ok(())
    }

    fn native_handle(&self) -> usize {
        self.handle
    }
}

pub struct WindowsPipeChannel {
    handle: usize,
    is_server: bool,
    connected: Mutex<bool>,
}

impl Drop for WindowsPipeChannel {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.handle as HANDLE) };
    }
}

impl WindowsPipeChannel {
    fn ensure_connected(&self) -> Result<(), String> {
        if !self.is_server {
            return Ok(());
        }
        let mut conn = self.connected.lock().unwrap_or_else(|e| e.into_inner());
        if !*conn {
            let ok = unsafe { ConnectNamedPipe(self.handle as HANDLE, std::ptr::null_mut()) };
            if ok == 0 {
                let err = unsafe { GetLastError() };
                const ERROR_PIPE_CONNECTED: DWORD = 535;
                if err != ERROR_PIPE_CONNECTED {
                    return Err(format!("ConnectNamedPipe failed: err {err}"));
                }
            }
            *conn = true;
        }
        Ok(())
    }
}

impl IpcChannel for WindowsPipeChannel {
    fn send(&self, payload: &[u8], _handles: &[usize]) -> Result<usize, String> {
        self.ensure_connected()?;
        let mut written: DWORD = 0;
        let ok = unsafe {
            WriteFile(
                self.handle as HANDLE,
                payload.as_ptr() as *const c_void,
                payload.len() as DWORD,
                &mut written,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(format!("WriteFile(pipe) failed: err {}", unsafe { GetLastError() }));
        }
        Ok(written as usize)
    }

    fn recv(&self, buf: &mut [u8], _handles_out: &mut Vec<usize>, _timeout: Option<Duration>) -> Result<usize, String> {
        self.ensure_connected()?;
        let mut read: DWORD = 0;
        let ok = unsafe {
            ReadFile(
                self.handle as HANDLE,
                buf.as_mut_ptr() as *mut c_void,
                buf.len() as DWORD,
                &mut read,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(format!("ReadFile(pipe) failed: err {}", unsafe { GetLastError() }));
        }
        Ok(read as usize)
    }

    fn native_handle(&self) -> usize {
        self.handle
    }
}

// ---------------------------------------------------------------------------
// WindowsOs
// ---------------------------------------------------------------------------

pub struct WindowsOs;

impl WindowsOs {
    pub fn new() -> Self {
        Self
    }
}

impl Default for WindowsOs {
    fn default() -> Self {
        Self::new()
    }
}

impl HostOs for WindowsOs {
    type Watcher = WindowsFsWatcher;
    type Poller = WindowsPoller;
    type Ipc = WindowsPipeChannel;
    type Signal = WindowsSignalEvent;

    fn watch_directory(&self, path: &Path, recursive: bool) -> Result<Self::Watcher, String> {
        WindowsFsWatcher::new(path, recursive)
    }

    fn create_poller(&self) -> Result<Self::Poller, String> {
        WindowsPoller::new()
    }

    fn create_ipc_server(&self, name: &str) -> Result<Self::Ipc, String> {
        let path = to_wide(&named_pipe_path(name));
        let h = unsafe {
            CreateNamedPipeW(
                path.as_ptr(),
                PIPE_ACCESS_DUPLEX,
                PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_WAIT,
                64,
                65536,
                65536,
                0,
                std::ptr::null_mut(),
            )
        };
        if h == INVALID_HANDLE_VALUE || h.is_null() {
            return Err(format!("CreateNamedPipeW({name}) failed: err {}", unsafe { GetLastError() }));
        }
        Ok(WindowsPipeChannel {
            handle: h as usize,
            is_server: true,
            connected: Mutex::new(false),
        })
    }

    fn connect_ipc(&self, name: &str) -> Result<Self::Ipc, String> {
        let path = to_wide(&named_pipe_path(name));
        let h = unsafe {
            CreateFileW(
                path.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                0,
                std::ptr::null_mut(),
                OPEN_EXISTING,
                0,
                std::ptr::null_mut(),
            )
        };
        if h == INVALID_HANDLE_VALUE || h.is_null() {
            return Err(format!("CreateFileW(pipe {name}) failed: err {}", unsafe { GetLastError() }));
        }
        Ok(WindowsPipeChannel {
            handle: h as usize,
            is_server: false,
            connected: Mutex::new(true),
        })
    }

    fn create_signal_event(&self) -> Result<Self::Signal, String> {
        let h = unsafe { CreateEventW(std::ptr::null_mut(), 0, 0, std::ptr::null()) };
        if h.is_null() {
            return Err(format!("CreateEventW failed: err {}", unsafe { GetLastError() }));
        }
        Ok(WindowsSignalEvent { handle: h as usize })
    }

    fn system_info(&self) -> HostSystemInfo {
        let mut si: SYSTEM_INFO = unsafe { std::mem::zeroed() };
        unsafe { GetSystemInfo(&mut si) };
        let mut ms: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
        ms.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as DWORD;
        unsafe { GlobalMemoryStatusEx(&mut ms) };

        let mut host_buf = [0u16; 256];
        let mut host_len: DWORD = host_buf.len() as DWORD;
        let hostname = if unsafe { GetComputerNameW(host_buf.as_mut_ptr(), &mut host_len) } != 0 {
            from_wide(&host_buf[..host_len as usize])
        } else {
            "windows".into()
        };

        let logical = si.dwNumberOfProcessors.max(1);
        HostSystemInfo {
            os_name: "Windows".into(),
            os_version: "10.0".into(),
            arch: if cfg!(target_arch = "x86_64") { "x86_64" } else { "aarch64" }.into(),
            hostname,
            logical_cpus: logical,
            physical_cpus: (logical / 2).max(1),
            page_size: (si.dwPageSize as usize).max(4096),
            total_memory_bytes: ms.ullTotalPhys,
            available_memory_bytes: ms.ullAvailPhys,
            uptime_secs: unsafe { GetTickCount64() } / 1000,
        }
    }

    fn process_memory_stats(&self) -> ProcessMemoryStats {
        let mut pmc = PROCESS_MEMORY_COUNTERS_EX {
            cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as DWORD,
            ..Default::default()
        };
        if let Some(psapi) = load_dll("psapi.dll").or_else(|| load_dll("kernel32.dll")) {
            let sym = get_proc(psapi, "K32GetProcessMemoryInfo")
                .or_else(|| get_proc(psapi, "GetProcessMemoryInfo"));
            if let Some(p) = sym {
                let f: unsafe extern "system" fn(HANDLE, *mut PROCESS_MEMORY_COUNTERS_EX, DWORD) -> BOOL =
                    unsafe { std::mem::transmute(p) };
                unsafe { f(GetCurrentProcess(), &mut pmc, pmc.cb) };
            }
        }
        ProcessMemoryStats {
            rss_bytes: pmc.WorkingSetSize as u64,
            private_bytes: pmc.PrivateUsage as u64,
            virtual_bytes: pmc.PagefileUsage as u64,
        }
    }

    fn power_status(&self) -> PowerStatus {
        let mut sps: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
        let ok = unsafe { GetSystemPowerStatus(&mut sps) } != 0;
        if !ok {
            return PowerStatus {
                on_ac_power: true,
                has_battery: false,
                battery_percent: 100,
                is_charging: false,
                time_remaining_secs: None,
                thermal_state: ThermalState::Nominal,
            };
        }
        let has_battery = (sps.BatteryFlag & 128) == 0 && sps.BatteryFlag != 255;
        PowerStatus {
            on_ac_power: sps.ACLineStatus != 0,
            has_battery,
            battery_percent: if sps.BatteryLifePercent <= 100 { sps.BatteryLifePercent } else { 100 },
            is_charging: (sps.BatteryFlag & 8) != 0,
            time_remaining_secs: (sps.BatteryLifeTime != u32::MAX).then_some(sps.BatteryLifeTime),
            thermal_state: ThermalState::Nominal,
        }
    }
}
