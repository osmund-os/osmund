//! Windows Kernel Handle Table (`Event`, `Mutex`, `Semaphore`, `Thread`, `Process`,
//! `File`, `Section`/FileMapping, `IOCP`, `FindFile`, `Console`) with real Condvar-backed
//! waitable signaling (`WaitForSingleObject` / `WaitForMultipleObjects`).

use std::collections::{HashMap, VecDeque};
use std::fs::File;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

static MULTI_WAIT_CV: OnceLock<(Mutex<u64>, Condvar)> = OnceLock::new();

#[inline]
fn multi_wait_sync() -> &'static (Mutex<u64>, Condvar) {
    MULTI_WAIT_CV.get_or_init(|| (Mutex::new(0), Condvar::new()))
}

#[inline]
fn notify_multi_waiters() {
    let (m, cv) = multi_wait_sync();
    if let Ok(mut gen) = m.lock() {
        *gen = gen.wrapping_add(1);
        cv.notify_all();
    }
}

pub const INVALID_HANDLE_VALUE: usize = usize::MAX;
pub const WAIT_OBJECT_0: u32 = 0;
pub const WAIT_TIMEOUT: u32 = 0x0000_0102;
pub const WAIT_FAILED: u32 = 0xFFFF_FFFF;
pub const INFINITE: u32 = 0xFFFF_FFFF;

pub struct WaitableSignal {
    lock: Mutex<SignalState>,
    cv: Condvar,
}

enum SignalState {
    Event { manual_reset: bool, signaled: bool },
    Mutex { owner_tid: Option<u32>, recursion: u32 },
    Semaphore { count: i32, max_count: i32 },
    Thread { exited: bool, exit_code: u32 },
}

impl WaitableSignal {
    pub fn new_event(manual_reset: bool, initial_state: bool) -> Arc<Self> {
        Arc::new(Self {
            lock: Mutex::new(SignalState::Event {
                manual_reset,
                signaled: initial_state,
            }),
            cv: Condvar::new(),
        })
    }

    pub fn new_mutex(initial_owner_tid: Option<u32>) -> Arc<Self> {
        Arc::new(Self {
            lock: Mutex::new(SignalState::Mutex {
                owner_tid: initial_owner_tid,
                recursion: if initial_owner_tid.is_some() { 1 } else { 0 },
            }),
            cv: Condvar::new(),
        })
    }

    pub fn new_semaphore(initial: i32, max_count: i32) -> Arc<Self> {
        Arc::new(Self {
            lock: Mutex::new(SignalState::Semaphore {
                count: initial,
                max_count: max_count.max(1),
            }),
            cv: Condvar::new(),
        })
    }

    pub fn new_thread() -> Arc<Self> {
        Arc::new(Self {
            lock: Mutex::new(SignalState::Thread {
                exited: false,
                exit_code: 259, // STILL_ACTIVE
            }),
            cv: Condvar::new(),
        })
    }

    pub fn set_event(&self) -> bool {
        let mut st = self.lock.lock().unwrap();
        if let SignalState::Event { manual_reset, signaled } = &mut *st {
            *signaled = true;
            if *manual_reset {
                self.cv.notify_all();
            } else {
                self.cv.notify_one();
            }
            drop(st);
            notify_multi_waiters();
            true
        } else {
            false
        }
    }

    pub fn reset_event(&self) -> bool {
        let mut st = self.lock.lock().unwrap();
        if let SignalState::Event { signaled, .. } = &mut *st {
            *signaled = false;
            true
        } else {
            false
        }
    }

    pub fn release_mutex(&self, tid: u32) -> bool {
        let mut st = self.lock.lock().unwrap();
        if let SignalState::Mutex { owner_tid, recursion } = &mut *st {
            if *owner_tid == Some(tid) {
                if *recursion > 1 {
                    *recursion -= 1;
                } else {
                    *owner_tid = None;
                    *recursion = 0;
                    self.cv.notify_one();
                }
                drop(st);
                notify_multi_waiters();
                return true;
            }
        }
        false
    }

    pub fn release_semaphore(&self, release_count: i32) -> Option<i32> {
        let mut st = self.lock.lock().unwrap();
        if let SignalState::Semaphore { count, max_count } = &mut *st {
            let prev = *count;
            if release_count <= 0 || prev + release_count > *max_count {
                return None;
            }
            *count += release_count;
            self.cv.notify_all();
            drop(st);
            notify_multi_waiters();
            Some(prev)
        } else {
            None
        }
    }

    pub fn complete_thread(&self, exit_code: u32) {
        let mut st = self.lock.lock().unwrap();
        if let SignalState::Thread { exited, exit_code: ec } = &mut *st {
            *exited = true;
            *ec = exit_code;
            self.cv.notify_all();
            drop(st);
            notify_multi_waiters();
        }
    }

    pub fn thread_exit_code(&self) -> Option<u32> {
        let st = self.lock.lock().unwrap();
        if let SignalState::Thread { exit_code, .. } = *st {
            Some(exit_code)
        } else {
            None
        }
    }

    pub fn wait(&self, caller_tid: u32, timeout_ms: u32) -> u32 {
        let deadline = if timeout_ms == INFINITE {
            None
        } else {
            Some(Instant::now() + Duration::from_millis(timeout_ms as u64))
        };
        let mut st = self.lock.lock().unwrap();
        loop {
            let ready = match &mut *st {
                SignalState::Event { manual_reset, signaled } => {
                    if *signaled {
                        if !*manual_reset {
                            *signaled = false;
                        }
                        true
                    } else {
                        false
                    }
                }
                SignalState::Mutex { owner_tid, recursion } => match *owner_tid {
                    None => {
                        *owner_tid = Some(caller_tid);
                        *recursion = 1;
                        true
                    }
                    Some(o) if o == caller_tid => {
                        *recursion += 1;
                        true
                    }
                    _ => false,
                },
                SignalState::Semaphore { count, .. } => {
                    if *count > 0 {
                        *count -= 1;
                        true
                    } else {
                        false
                    }
                }
                SignalState::Thread { exited, .. } => *exited,
            };
            if ready {
                return WAIT_OBJECT_0;
            }
            match deadline {
                None => {
                    st = self.cv.wait(st).unwrap();
                }
                Some(dl) => {
                    let now = Instant::now();
                    if now >= dl {
                        return WAIT_TIMEOUT;
                    }
                    let (guard, res) = self.cv.wait_timeout(st, dl - now).unwrap();
                    st = guard;
                    if res.timed_out() {
                        // Loop once more to check condition before returning timeout
                        if Instant::now() >= dl {
                            return WAIT_TIMEOUT;
                        }
                    }
                }
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct IocpPacket {
    pub bytes_transferred: u32,
    pub completion_key: usize,
    pub overlapped: usize,
}

pub struct IocpQueue {
    queue: Mutex<VecDeque<IocpPacket>>,
    cv: Condvar,
}

impl IocpQueue {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            queue: Mutex::new(VecDeque::new()),
            cv: Condvar::new(),
        })
    }

    pub fn post(&self, pkt: IocpPacket) {
        self.queue.lock().unwrap().push_back(pkt);
        self.cv.notify_one();
    }

    pub fn dequeue(&self, timeout_ms: u32) -> Option<IocpPacket> {
        let mut q = self.queue.lock().unwrap();
        if let Some(p) = q.pop_front() {
            return Some(p);
        }
        if timeout_ms == 0 {
            return None;
        }
        if timeout_ms == INFINITE {
            while q.is_empty() {
                q = self.cv.wait(q).unwrap();
            }
            q.pop_front()
        } else {
            let (mut guard, _) = self
                .cv
                .wait_timeout(q, Duration::from_millis(timeout_ms as u64))
                .unwrap();
            guard.pop_front()
        }
    }
}

pub struct FileHandleData {
    pub file: Mutex<File>,
    pub host_path: PathBuf,
    pub writable: bool,
    pub executable: bool,
}

pub struct SectionHandleData {
    /// Zero-copy kernel page-cache file descriptor (for file-backed sections).
    pub file: Option<File>,
    /// Anonymous memory backing (only allocated when `file` is `None`).
    pub backing: Mutex<Vec<u8>>,
    pub size: usize,
}

pub struct FindHandleData {
    pub entries: Vec<(String, bool, u64)>,
    pub cursor: usize,
}

#[derive(Clone)]
pub enum KernelObject {
    ConsoleIn,
    ConsoleOut,
    ConsoleErr,
    File(Arc<FileHandleData>),
    Signal(Arc<WaitableSignal>),
    Section(Arc<SectionHandleData>),
    Iocp(Arc<IocpQueue>),
    Find(Arc<Mutex<FindHandleData>>),
}

type FastHandleMap = HashMap<usize, KernelObject, std::hash::BuildHasherDefault<crate::apiset::FastFnvHasher>>;

pub struct HandleTable {
    entries: RwLock<FastHandleMap>,
    next_handle: AtomicUsize,
}

impl HandleTable {
    pub fn new() -> Self {
        let mut entries = FastHandleMap::with_capacity_and_hasher(64, Default::default());
        entries.insert(0x10, KernelObject::ConsoleIn);
        entries.insert(0x14, KernelObject::ConsoleOut);
        entries.insert(0x18, KernelObject::ConsoleErr);
        Self {
            entries: RwLock::new(entries),
            next_handle: AtomicUsize::new(0x100),
        }
    }

    #[inline]
    pub fn insert(&self, obj: KernelObject) -> usize {
        let h = self.next_handle.fetch_add(4, Ordering::Relaxed);
        self.entries.write().unwrap().insert(h, obj);
        h
    }

    #[inline]
    pub fn get(&self, handle: usize) -> Option<KernelObject> {
        self.entries.read().unwrap().get(&handle).cloned()
    }

    #[inline]
    pub fn close(&self, handle: usize) -> bool {
        if handle == 0x10 || handle == 0x14 || handle == 0x18 {
            return true;
        }
        self.entries.write().unwrap().remove(&handle).is_some()
    }

    pub fn wait_single(&self, handle: usize, tid: u32, timeout_ms: u32) -> u32 {
        match self.get(handle) {
            Some(KernelObject::Signal(sig)) => sig.wait(tid, timeout_ms),
            Some(_) => WAIT_OBJECT_0,
            None => WAIT_FAILED,
        }
    }

    pub fn wait_multiple(&self, handles: &[usize], wait_all: bool, tid: u32, timeout_ms: u32) -> u32 {
        if handles.is_empty() {
            return WAIT_FAILED;
        }
        if wait_all {
            for &h in handles {
                let rc = self.wait_single(h, tid, timeout_ms);
                if rc != WAIT_OBJECT_0 {
                    return rc;
                }
            }
            return WAIT_OBJECT_0;
        }
        if handles.len() == 1 {
            return self.wait_single(handles[0], tid, timeout_ms);
        }
        let deadline = if timeout_ms == INFINITE {
            None
        } else {
            Some(Instant::now() + Duration::from_millis(timeout_ms as u64))
        };
        let (m, cv) = multi_wait_sync();
        loop {
            let gen_before = *m.lock().unwrap();
            for (idx, &h) in handles.iter().enumerate() {
                if self.wait_single(h, tid, 0) == WAIT_OBJECT_0 {
                    return WAIT_OBJECT_0 + (idx as u32);
                }
            }
            let guard = m.lock().unwrap();
            if *guard != gen_before {
                continue;
            }
            match deadline {
                None => {
                    let _g = cv.wait(guard).unwrap();
                }
                Some(dl) => {
                    let now = Instant::now();
                    if now >= dl {
                        return WAIT_TIMEOUT;
                    }
                    let (_g, _) = cv.wait_timeout(guard, dl - now).unwrap();
                }
            }
        }
    }
}

impl Default for HandleTable {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kernel_event_semaphore_and_iocp_work() {
        let tbl = HandleTable::new();
        let ev = WaitableSignal::new_event(false, false);
        let h_ev = tbl.insert(KernelObject::Signal(ev.clone()));
        assert_eq!(tbl.wait_single(h_ev, 1, 5), WAIT_TIMEOUT);
        assert!(ev.set_event());
        assert_eq!(tbl.wait_single(h_ev, 1, 50), WAIT_OBJECT_0);
        // Auto-reset cleared it
        assert_eq!(tbl.wait_single(h_ev, 1, 1), WAIT_TIMEOUT);

        let iocp = IocpQueue::new();
        iocp.post(IocpPacket {
            bytes_transferred: 64,
            completion_key: 7,
            overlapped: 0x1234,
        });
        let pkt = iocp.dequeue(10).expect("IOCP packet");
        assert_eq!(pkt.bytes_transferred, 64);
        assert_eq!(pkt.completion_key, 7);
    }
}
