//! `HostOs`: filesystem watchers, async event demultiplexing, cross-process IPC transport,
//! and host hardware/memory/power probes.

use std::path::{Path, PathBuf};
use std::time::Duration;

/// Normalized filesystem change event (`inotify` on Linux, `ReadDirectoryChangesW` on Windows).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FsEventKind {
    Created,
    Modified,
    Removed,
    Renamed,
    Metadata,
    Overflow,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FsEvent {
    pub path: PathBuf,
    pub kind: FsEventKind,
    pub is_dir: bool,
}

/// Active directory watcher handle.
pub trait FsWatcher: Send + Sync {
    /// Block up to `timeout` waiting for filesystem events (returns empty vec on timeout).
    fn poll_events(&self, timeout: Duration) -> Result<Vec<FsEvent>, String>;
    /// Wake a blocked `poll_events` call immediately.
    fn wake(&self);
}

/// Interest flags for `EventPoller`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PollInterest {
    pub readable: bool,
    pub writable: bool,
    pub edge_triggered: bool,
}

impl PollInterest {
    pub const READ: Self = Self { readable: true, writable: false, edge_triggered: false };
    pub const READ_WRITE: Self = Self { readable: true, writable: true, edge_triggered: false };
}

/// Readiness or timer/user wakeup event returned by `EventPoller::wait`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PollEvent {
    pub token: u64,
    pub readable: bool,
    pub writable: bool,
    pub error: bool,
    pub hangup: bool,
    pub is_timer: bool,
    pub is_user: bool,
}

/// Cross-platform async event demultiplexer (`epoll`+`timerfd`+`eventfd` vs IOCP+WaitableTimer).
pub trait EventPoller: Send + Sync {
    /// Register a native OS descriptor/handle (fd on Linux, HANDLE/SOCKET on Windows).
    fn register_handle(&self, handle: usize, token: u64, interest: PollInterest) -> Result<(), String>;
    /// Remove a previously registered OS descriptor/handle.
    fn unregister_handle(&self, handle: usize) -> Result<(), String>;
    /// Arm or re-arm a timer identified by `token`.
    fn set_timer(&self, token: u64, initial: Duration, interval: Option<Duration>) -> Result<(), String>;
    /// Cancel a timer identified by `token`.
    fn cancel_timer(&self, token: u64) -> Result<(), String>;
    /// Trigger an immediate user wakeup event with the given `token`.
    fn wake(&self, token: u64) -> Result<(), String>;
    /// Wait up to `timeout` (or indefinitely if `None`) for ready events.
    fn wait(&self, out: &mut Vec<PollEvent>, timeout: Option<Duration>) -> Result<usize, String>;
}

/// Cross-process message channel (`AF_UNIX` socketpair/named socket on Linux,
/// Windows Named Pipes on Windows) backing Mach IPC / `bootstrapd`.
pub trait IpcChannel: Send + Sync {
    fn send(&self, payload: &[u8], handles: &[usize]) -> Result<usize, String>;
    fn recv(&self, buf: &mut [u8], handles_out: &mut Vec<usize>, timeout: Option<Duration>) -> Result<usize, String>;
    fn native_handle(&self) -> usize;
}

/// Lightweight cross-thread / cross-process wakeup event (`eventfd` vs `CreateEventW`).
pub trait SignalEvent: Send + Sync {
    fn signal(&self) -> Result<(), String>;
    fn wait(&self, timeout: Option<Duration>) -> Result<bool, String>;
    fn reset(&self) -> Result<(), String>;
    fn native_handle(&self) -> usize;
}

/// Host hardware & OS summary (`sysctl` / `NSProcessInfo` / `uname` backend).
#[derive(Debug, Clone)]
pub struct HostSystemInfo {
    pub os_name: String,
    pub os_version: String,
    pub arch: String,
    pub hostname: String,
    pub logical_cpus: u32,
    pub physical_cpus: u32,
    pub page_size: usize,
    pub total_memory_bytes: u64,
    pub available_memory_bytes: u64,
    pub uptime_secs: u64,
}

/// Current process memory accounting (`obuntu-telemetry` & `task_info` backend).
#[derive(Debug, Clone, Copy, Default)]
pub struct ProcessMemoryStats {
    pub rss_bytes: u64,
    pub private_bytes: u64,
    pub virtual_bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThermalState {
    Nominal,
    Fair,
    Serious,
    Critical,
}

/// Host battery / AC / thermal probe (`IOPSCopyPowerSourcesInfo` / `NSProcessInfo.thermalState`).
#[derive(Debug, Clone, Copy)]
pub struct PowerStatus {
    pub on_ac_power: bool,
    pub has_battery: bool,
    pub battery_percent: u8,
    pub is_charging: bool,
    pub time_remaining_secs: Option<u32>,
    pub thermal_state: ThermalState,
}

/// Narrow Host OS delegate: FS watchers, event demux, IPC transport, and system probes — zero-cost static associated types.
pub trait HostOs: Send + Sync + 'static {
    type Watcher: FsWatcher;
    type Poller: EventPoller;
    type Ipc: IpcChannel;
    type Signal: SignalEvent;

    fn watch_directory(&self, path: &Path, recursive: bool) -> Result<Self::Watcher, String>;
    fn create_poller(&self) -> Result<Self::Poller, String>;
    fn create_ipc_server(&self, name: &str) -> Result<Self::Ipc, String>;
    fn connect_ipc(&self, name: &str) -> Result<Self::Ipc, String>;
    fn create_signal_event(&self) -> Result<Self::Signal, String>;
    fn system_info(&self) -> HostSystemInfo;
    fn process_memory_stats(&self) -> ProcessMemoryStats;
    fn power_status(&self) -> PowerStatus;
}
