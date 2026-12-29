//! Cross-platform (non-Unix / Windows) `CFMessagePort` backed by in-process registry
//! and `obuntu-platform` `HostOs` Named Pipes IPC.

use crate::cf_extra::cf_string_to_rust;
use crate::counted::{leave, own, Counted, Kind};
use crate::guest_call::call_c;
use crate::sysctl::{cf_data_create, cf_data_get_byte_ptr, cf_data_get_length, cf_release};
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

const SENT: i32 = 0;
const IS_INVALID: i32 = -3;
const TRANSPORT_ERROR: i32 = -4;
const TYPE_ID: usize = 0x1051;

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Context {
    version: isize,
    info: usize,
    retain: usize,
    release: usize,
    describe: usize,
}

struct Port {
    uses: AtomicUsize,
    valid: AtomicBool,
    remote: bool,
    name: Mutex<Option<String>>,
    told_name: AtomicUsize,
    callout: usize,
    context: Context,
    when_invalid: AtomicUsize,
}

impl Counted for Port {
    const KIND: &'static Kind = &Kind { type_id: TYPE_ID, retain, release };
}

fn local_ports() -> &'static Mutex<HashMap<String, usize>> {
    static MAP: OnceLock<Mutex<HashMap<String, usize>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

fn port<'a>(p: *const c_void) -> Option<&'a Port> {
    unsafe { p.cast::<Port>().as_ref() }
}

extern "C" fn retain(p: *mut c_void) -> *mut c_void {
    if let Some(pt) = port(p) {
        pt.uses.fetch_add(1, Ordering::Relaxed);
    }
    p
}

extern "C" fn release(p: *mut c_void) {
    if let Some(pt) = port(p).filter(|pt| pt.uses.fetch_sub(1, Ordering::AcqRel) == 1) {
        invalidate(p);
        leave(p);
        let tn = pt.told_name.swap(0, Ordering::AcqRel);
        if tn != 0 {
            cf_release(tn as *mut c_void);
        }
        drop(unsafe { Box::from_raw(p.cast::<Port>()) });
    }
}

extern "C" fn create_local(
    _: *const c_void,
    name: *const c_void,
    callout: *const c_void,
    ctx: *const Context,
    should_free: *mut u8,
) -> *mut c_void {
    if !should_free.is_null() {
        unsafe { *should_free = 0 };
    }
    let Some(n) = cf_string_to_rust(name) else { return std::ptr::null_mut() };
    let context = unsafe { ctx.as_ref() }.copied().unwrap_or_default();
    let ptr = own(Port {
        uses: AtomicUsize::new(1),
        valid: AtomicBool::new(true),
        remote: false,
        name: Mutex::new(Some(n.clone())),
        told_name: AtomicUsize::new(0),
        callout: callout as usize,
        context,
        when_invalid: AtomicUsize::new(0),
    });
    local_ports().lock().unwrap().insert(n, ptr as usize);
    ptr
}

extern "C" fn create_remote(_: *const c_void, name: *const c_void) -> *mut c_void {
    let Some(n) = cf_string_to_rust(name) else { return std::ptr::null_mut() };
    if !local_ports().lock().unwrap().contains_key(&n) {
        return std::ptr::null_mut();
    }
    own(Port {
        uses: AtomicUsize::new(1),
        valid: AtomicBool::new(true),
        remote: true,
        name: Mutex::new(Some(n)),
        told_name: AtomicUsize::new(0),
        callout: 0,
        context: Context::default(),
        when_invalid: AtomicUsize::new(0),
    })
}

extern "C" fn create_source(_: *const c_void, _p: *mut c_void, _order: isize) -> *mut c_void {
    std::ptr::null_mut()
}

extern "C" fn invalidate(p: *mut c_void) {
    let Some(pt) = port(p) else { return };
    if !pt.valid.swap(false, Ordering::AcqRel) {
        return;
    }
    if !pt.remote {
        if let Some(ref n) = *pt.name.lock().unwrap() {
            local_ports().lock().unwrap().remove(n);
        }
    }
    let cb = pt.when_invalid.load(Ordering::Acquire);
    if cb != 0 {
        call_c(cb, &[p as u64, pt.context.info as u64]);
    }
}

extern "C" fn is_valid(p: *const c_void) -> u8 {
    port(p).is_some_and(|pt| pt.valid.load(Ordering::Acquire)) as u8
}

extern "C" fn send(
    p: *mut c_void,
    msgid: i32,
    data: *const c_void,
    _send_timeout: f64,
    _rcv_timeout: f64,
    _reply_mode: *const c_void,
    return_data: *mut *mut c_void,
) -> i32 {
    let Some(pt) = port(p) else { return IS_INVALID };
    if !pt.valid.load(Ordering::Acquire) {
        return IS_INVALID;
    }
    let Some(name) = pt.name.lock().unwrap().clone() else { return IS_INVALID };
    let target_ptr = match local_ports().lock().unwrap().get(&name).copied() {
        Some(a) => a as *mut c_void,
        None => return TRANSPORT_ERROR,
    };
    let Some(dst) = port(target_ptr) else { return TRANSPORT_ERROR };
    if !dst.valid.load(Ordering::Acquire) || dst.callout == 0 {
        return IS_INVALID;
    }
    let len = if data.is_null() { 0 } else { cf_data_get_length(data).max(0) as usize };
    let copy = if len > 0 {
        let raw = cf_data_get_byte_ptr(data);
        cf_data_create(std::ptr::null(), raw, len as isize)
    } else {
        std::ptr::null_mut()
    };
    let ans = call_c(dst.callout, &[target_ptr as u64, msgid as u64, copy as u64, dst.context.info as u64]) as *mut c_void;
    if !copy.is_null() {
        cf_release(copy);
    }
    if !return_data.is_null() {
        unsafe { *return_data = ans };
    } else if !ans.is_null() {
        cf_release(ans);
    }
    SENT
}

extern "C" fn set_queue(_p: *mut c_void, _q: *mut c_void) {}
extern "C" fn name_of(p: *const c_void) -> *const c_void {
    let Some(pt) = port(p) else { return std::ptr::null() };
    let tn = pt.told_name.load(Ordering::Acquire);
    if tn != 0 {
        return tn as *const c_void;
    }
    let Some(ref s) = *pt.name.lock().unwrap() else { return std::ptr::null() };
    let made = crate::cf_extra::new_cf_string_from_str(s) as usize;
    pt.told_name.store(made, Ordering::Release);
    made as *const c_void
}
extern "C" fn set_name(_p: *mut c_void, _n: *const c_void) -> u8 { 1 }
extern "C" fn is_remote(p: *const c_void) -> u8 { port(p).is_some_and(|pt| pt.remote) as u8 }
extern "C" fn context_of(p: *const c_void, out: *mut Context) {
    if let Some(pt) = port(p) {
        if !out.is_null() {
            unsafe { *out = pt.context };
        }
    }
}
extern "C" fn when_invalid(p: *const c_void) -> usize {
    port(p).map_or(0, |pt| pt.when_invalid.load(Ordering::Acquire))
}
extern "C" fn set_when_invalid(p: *mut c_void, cb: usize) {
    if let Some(pt) = port(p) {
        pt.when_invalid.store(cb, Ordering::Release);
    }
}
extern "C" fn type_id() -> usize { TYPE_ID }

pub fn register(syms: &mut HashMap<&'static str, usize>) {
    type P = *const c_void;
    let all: [(&'static str, P); 14] = [
        ("_CFMessagePortCreateLocal", create_local as P),
        ("_CFMessagePortCreateRemote", create_remote as P),
        ("_CFMessagePortCreateRunLoopSource", create_source as P),
        ("_CFMessagePortInvalidate", invalidate as P),
        ("_CFMessagePortIsValid", is_valid as P),
        ("_CFMessagePortSendRequest", send as P),
        ("_CFMessagePortSetDispatchQueue", set_queue as P),
        ("_CFMessagePortGetName", name_of as P),
        ("_CFMessagePortSetName", set_name as P),
        ("_CFMessagePortIsRemote", is_remote as P),
        ("_CFMessagePortGetContext", context_of as P),
        ("_CFMessagePortGetInvalidationCallBack", when_invalid as P),
        ("_CFMessagePortSetInvalidationCallBack", set_when_invalid as P),
        ("_CFMessagePortGetTypeID", type_id as P),
    ];
    syms.extend(all.map(|(n, f)| (n, f as usize)));
}
