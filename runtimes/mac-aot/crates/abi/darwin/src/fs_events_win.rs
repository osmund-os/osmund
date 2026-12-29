//! Cross-platform (non-Unix / Windows) `FSEvents` backed directly by `obuntu-platform`
//! `HostOs::watch_directory` (`ReadDirectoryChangesW` on Windows).

use crate::cf::*;
use crate::cf_extra::{cf_string_to_rust, new_cf_string_from_str, K_CF_TYPE_ARRAY_CALLBACKS};
use crate::guest_call::call_c;
use crate::sysctl::cf_release;
use obuntu_platform::{try_platform, FsEventKind};
use std::collections::HashMap;
use std::ffi::{c_char, c_void, CString};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

const MAGIC: u64 = 0x4f42_4653_4556_5431;
const CREATED: u32 = 0x100;
const REMOVED: u32 = 0x200;
const METADATA: u32 = 0x400;
const RENAMED: u32 = 0x800;
const MODIFIED: u32 = 0x1000;
const IS_FILE: u32 = 0x1_0000;
const IS_FOLDER: u32 = 0x2_0000;

fn next_id() -> u64 {
    static LAST: AtomicU64 = AtomicU64::new(1);
    LAST.fetch_add(1, Ordering::AcqRel)
}

struct Stream {
    magic: u64,
    callback: usize,
    info: usize,
    drop_info: usize,
    asked: Vec<PathBuf>,
    queue: AtomicUsize,
    running: AtomicBool,
    over: AtomicBool,
    latest: AtomicU64,
}

impl Drop for Stream {
    fn drop(&mut self) {
        if self.drop_info != 0 {
            call_c(self.drop_info, &[self.info as u64]);
        }
    }
}

fn stream<'a>(s: *const c_void) -> Option<&'a Stream> {
    unsafe { s.cast::<Stream>().as_ref() }.filter(|s| s.magic == MAGIC)
}

extern "C" fn create(
    _: *const c_void,
    callback: *const c_void,
    context: *const [usize; 5],
    paths: *const c_void,
    _since: u64,
    _latency: f64,
    _flags: u32,
) -> *mut c_void {
    let n = cf_array_get_count(paths);
    let asked: Vec<PathBuf> = (0..n)
        .filter_map(|i| cf_string_to_rust(cf_array_get_value_at_index(paths, i)))
        .map(PathBuf::from)
        .collect();
    if callback.is_null() || asked.is_empty() {
        return std::ptr::null_mut();
    }
    let ctx = unsafe { context.as_ref() }.copied().unwrap_or_default();
    let info = if ctx[2] != 0 { call_c(ctx[2], &[ctx[1] as u64]) as usize } else { ctx[1] };
    Arc::into_raw(Arc::new(Stream {
        magic: MAGIC,
        callback: callback as usize,
        info,
        drop_info: ctx[3],
        asked,
        queue: AtomicUsize::new(0),
        running: AtomicBool::new(false),
        over: AtomicBool::new(false),
        latest: AtomicU64::new(next_id()),
    })) as *mut c_void
}

extern "C" fn schedule(_s: *mut c_void, _rl: *mut c_void, _mode: *const c_void) {}
extern "C" fn unschedule(_s: *mut c_void, _rl: *mut c_void, _mode: *const c_void) {}
extern "C" fn set_queue(s: *mut c_void, q: *mut c_void) {
    if let Some(st) = stream(s) {
        st.queue.store(q as usize, Ordering::Release);
    }
}

extern "C" fn start(s: *mut c_void) -> u8 {
    let Some(st) = stream(s) else { return 0 };
    if st.over.load(Ordering::Acquire) || st.running.swap(true, Ordering::AcqRel) {
        return 1;
    }
    let raw = s as usize;
    unsafe { Arc::increment_strong_count(s.cast::<Stream>()) };
    let arc = unsafe { Arc::from_raw(s.cast::<Stream>()) };
    let _ = crate::gs_tls::spawn_named("fsevents-win", move || {
        let watchers: Vec<_> = try_platform()
            .map(|p| {
                arc.asked
                    .iter()
                    .filter_map(|dir| p.os.watch_directory(dir, true).ok())
                    .collect()
            })
            .unwrap_or_default();
        while arc.running.load(Ordering::Acquire) && !arc.over.load(Ordering::Acquire) {
            let mut batch = Vec::new();
            for w in &watchers {
                if let Ok(evs) = w.poll_events(Duration::from_millis(50)) {
                    batch.extend(evs);
                }
            }
            if batch.is_empty() {
                if watchers.is_empty() {
                    std::thread::sleep(Duration::from_millis(50));
                }
                continue;
            }
            let cpaths: Vec<CString> = batch
                .iter()
                .filter_map(|e| CString::new(e.path.to_string_lossy().as_ref()).ok())
                .collect();
            let ptrs: Vec<*const c_char> = cpaths.iter().map(|c| c.as_ptr()).collect();
            let flags: Vec<u32> = batch
                .iter()
                .map(|e| {
                    let k = match e.kind {
                        FsEventKind::Created => CREATED,
                        FsEventKind::Removed => REMOVED,
                        FsEventKind::Renamed => RENAMED,
                        FsEventKind::Modified => MODIFIED,
                        FsEventKind::Metadata => METADATA,
                        FsEventKind::Overflow => 4, // kFSEventStreamEventFlagKernelDropped
                    };
                    k | if e.is_dir { IS_FOLDER } else { IS_FILE }
                })
                .collect();
            let ids: Vec<u64> = (0..ptrs.len()).map(|_| next_id()).collect();
            if let Some(&last) = ids.last() {
                arc.latest.store(last, Ordering::Release);
            }
            if !ptrs.is_empty() {
                call_c(
                    arc.callback,
                    &[
                        raw as u64,
                        arc.info as u64,
                        ptrs.len() as u64,
                        ptrs.as_ptr() as u64,
                        flags.as_ptr() as u64,
                        ids.as_ptr() as u64,
                    ],
                );
            }
        }
    });
    1
}

extern "C" fn stop(s: *mut c_void) {
    if let Some(st) = stream(s) {
        st.running.store(false, Ordering::Release);
    }
}

extern "C" fn invalidate(s: *mut c_void) {
    if let Some(st) = stream(s) {
        st.running.store(false, Ordering::Release);
        st.over.store(true, Ordering::Release);
    }
}

extern "C" fn retain(s: *mut c_void) {
    if stream(s).is_some() {
        unsafe { Arc::increment_strong_count(s.cast::<Stream>()) };
    }
}

extern "C" fn release(s: *mut c_void) {
    if stream(s).is_some() {
        unsafe { Arc::decrement_strong_count(s.cast::<Stream>()) };
    }
}

extern "C" fn flush(_s: *mut c_void) {}
extern "C" fn flush_async(s: *mut c_void) -> u64 { latest(s) }
extern "C" fn latest(s: *const c_void) -> u64 {
    stream(s).map_or(0, |st| st.latest.load(Ordering::Acquire))
}
extern "C" fn current() -> u64 { next_id() }
extern "C" fn copy_paths(s: *const c_void) -> *mut c_void {
    let Some(st) = stream(s) else { return std::ptr::null_mut() };
    let items: Vec<*const c_void> = st
        .asked
        .iter()
        .map(|p| new_cf_string_from_str(&p.to_string_lossy()) as *const c_void)
        .collect();
    let arr = cf_array_create(std::ptr::null(), items.as_ptr(), items.len() as isize, (&raw const K_CF_TYPE_ARRAY_CALLBACKS).cast());
    for it in items {
        cf_release(it as *mut c_void);
    }
    arr
}
extern "C" fn record_of(_dev: i32) -> *mut c_void { std::ptr::null_mut() }

pub fn register(syms: &mut HashMap<&'static str, usize>) {
    type P = *const c_void;
    let all: [(&'static str, P); 15] = [
        ("_FSEventStreamCreate", create as P),
        ("_FSEventStreamScheduleWithRunLoop", schedule as P),
        ("_FSEventStreamUnscheduleFromRunLoop", unschedule as P),
        ("_FSEventStreamSetDispatchQueue", set_queue as P),
        ("_FSEventStreamStart", start as P),
        ("_FSEventStreamStop", stop as P),
        ("_FSEventStreamInvalidate", invalidate as P),
        ("_FSEventStreamRetain", retain as P),
        ("_FSEventStreamRelease", release as P),
        ("_FSEventStreamFlushSync", flush as P),
        ("_FSEventStreamFlushAsync", flush_async as P),
        ("_FSEventStreamGetLatestEventId", latest as P),
        ("_FSEventStreamCopyPathsBeingWatched", copy_paths as P),
        ("_FSEventsGetCurrentEventId", current as P),
        ("_FSEventsCopyUUIDForDevice", record_of as P),
    ];
    syms.extend(all.map(|(n, f)| (n, f as usize)));
}
