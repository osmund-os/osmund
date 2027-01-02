//! Batch 5 Darwin/CoreFoundation/POSIX symbols:
//! - Real `CFHost` DNS resolution over `std::net::ToSocketAddrs` (`CFHostCreateWithName`,
//!   `CFHostStartInfoResolution`, `CFHostGetAddressing`, `CFHostSetClient`,
//!   `CFHostScheduleWithRunLoop`, `CFHostUnscheduleFromRunLoop`, `CFHostCancelInfoResolution`)
//! - `CFPlugInAddInstanceForFactory` / `CFPlugInRemoveInstanceForFactory`
//! - `CFUserNotificationDisplayAlert`
//! - Darwin POSIX.1e ACLs (`acl_init`, `acl_free`, `acl_dup`, `acl_create_entry`, `acl_get_entry`,
//!   `acl_add_perm`, `acl_clear_perms`, `acl_get_perm_np`, `acl_add_flag_np`, `acl_clear_flags_np`,
//!   `acl_get_flagset_np`, `acl_get_flag_np`)
//! - SIMD math helpers (`__simd_sin_f4`, `__simd_orient_pd2`)
//! - Legacy Carbon FileManager (`FSPathMakeRefWithOptions`, `FSGetCatalogInfo`, `FSCopyObjectSync`)

use crate::cf::*;
use crate::cf_extra::{cf_string_to_rust, K_CF_TYPE_ARRAY_CALLBACKS};
use crate::guest_call::call_c;
use std::collections::{BTreeSet, HashMap};
use std::ffi::{c_char, c_int, c_void, CStr};
use std::net::{IpAddr, ToSocketAddrs};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

// --- CFHost (real DNS resolution) ---

#[repr(C)]
#[derive(Clone, Copy)]
pub struct CFStreamError {
    pub domain: isize,
    pub error: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct CFHostClientContext {
    pub version: isize,
    pub info: *mut c_void,
    pub retain: usize,
    pub release: usize,
    pub copy_description: usize,
}

struct CfHost {
    hostname: String,
    addresses: Vec<Vec<u8>>,
    resolved: bool,
    cancelled: bool,
    callback: usize,
    client_info: usize,
}

fn cf_hosts() -> &'static Mutex<HashMap<usize, CfHost>> {
    static HOSTS: OnceLock<Mutex<HashMap<usize, CfHost>>> = OnceLock::new();
    HOSTS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn sockaddr_bytes(ip: IpAddr) -> Vec<u8> {
    match ip {
        IpAddr::V4(v4) => {
            // Darwin sockaddr_in: len(1)=16, family(1)=AF_INET(2), port(2)=0, addr(4), zero(8)
            let mut b = vec![0u8; 16];
            b[0] = 16;
            b[1] = 2; // AF_INET
            b[4..8].copy_from_slice(&v4.octets());
            b
        }
        IpAddr::V6(v6) => {
            // Darwin sockaddr_in6: len(1)=28, family(1)=AF_INET6(30), port(2), flow(4), addr(16), scope(4)
            let mut b = vec![0u8; 28];
            b[0] = 28;
            b[1] = 30; // Darwin AF_INET6
            b[8..24].copy_from_slice(&v6.octets());
            b
        }
    }
}

pub extern "C" fn cf_host_create_with_name(_alloc: *const c_void, hostname: *const c_void) -> *mut c_void {
    let Some(name) = cf_string_to_rust(hostname) else {
        return std::ptr::null_mut();
    };
    let handle = Box::into_raw(Box::new(0u64)) as usize;
    cf_hosts().lock().unwrap().insert(
        handle,
        CfHost {
            hostname: name,
            addresses: Vec::new(),
            resolved: false,
            cancelled: false,
            callback: 0,
            client_info: 0,
        },
    );
    handle as *mut c_void
}

pub extern "C" fn cf_host_set_client(
    host: *mut c_void,
    client_cb: *const c_void,
    client_context: *const CFHostClientContext,
) -> u8 {
    let mut map = cf_hosts().lock().unwrap();
    let Some(h) = map.get_mut(&(host as usize)) else {
        return 0;
    };
    h.callback = client_cb as usize;
    h.client_info = if client_context.is_null() {
        0
    } else {
        unsafe { (*client_context).info as usize }
    };
    1
}

pub extern "C" fn cf_host_schedule_with_run_loop(
    _host: *mut c_void,
    _run_loop: *mut c_void,
    _run_loop_mode: *const c_void,
) {
}

pub extern "C" fn cf_host_unschedule_from_run_loop(
    _host: *mut c_void,
    _run_loop: *mut c_void,
    _run_loop_mode: *const c_void,
) {
}

pub extern "C" fn cf_host_cancel_info_resolution(host: *mut c_void, _info_type: c_int) {
    if let Some(h) = cf_hosts().lock().unwrap().get_mut(&(host as usize)) {
        h.cancelled = true;
    }
}

pub extern "C" fn cf_host_start_info_resolution(
    host: *mut c_void,
    info_type: c_int,
    error: *mut CFStreamError,
) -> u8 {
    let (hostname, cb, info) = {
        let map = cf_hosts().lock().unwrap();
        let Some(h) = map.get(&(host as usize)) else {
            return 0;
        };
        (h.hostname.clone(), h.callback, h.client_info)
    };
    let resolved: Vec<Vec<u8>> = (hostname.as_str(), 0u16)
        .to_socket_addrs()
        .map(|it| it.map(|sa| sockaddr_bytes(sa.ip())).collect())
        .unwrap_or_default();
    let ok = !resolved.is_empty();
    {
        let mut map = cf_hosts().lock().unwrap();
        if let Some(h) = map.get_mut(&(host as usize)) {
            h.addresses = resolved;
            h.resolved = ok;
            h.cancelled = false;
        }
    }
    let err = CFStreamError { domain: if ok { 0 } else { 12 }, error: if ok { 0 } else { 8 } };
    if !error.is_null() {
        unsafe { *error = err };
    }
    if cb >= 0x1000 {
        call_c(cb, &[host as u64, info_type as u64, &raw const err as u64, info as u64]);
    }
    u8::from(ok)
}

pub extern "C" fn cf_host_get_addressing(host: *const c_void, has_been_resolved: *mut u8) -> *mut c_void {
    let map = cf_hosts().lock().unwrap();
    let Some(h) = map.get(&(host as usize)) else {
        if !has_been_resolved.is_null() {
            unsafe { *has_been_resolved = 0 };
        }
        return std::ptr::null_mut();
    };
    if !has_been_resolved.is_null() {
        unsafe { *has_been_resolved = u8::from(h.resolved) };
    }
    if !h.resolved {
        return std::ptr::null_mut();
    }
    let arr = cf_array_create_mutable(
        std::ptr::null(),
        h.addresses.len() as isize,
        (&raw const K_CF_TYPE_ARRAY_CALLBACKS).cast(),
    );
    for bytes in &h.addresses {
        let data = crate::sysctl::cf_data_create(std::ptr::null(), bytes.as_ptr(), bytes.len() as isize);
        cf_array_append_value(arr, data);
        crate::sysctl::cf_release(data);
    }
    arr
}

// --- CFPlugIn factory instance tracking ---

fn plugin_factories() -> &'static Mutex<HashMap<usize, usize>> {
    static MAP: OnceLock<Mutex<HashMap<usize, usize>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

pub extern "C" fn cf_plugin_add_instance_for_factory(factory_id: *const c_void) {
    if !factory_id.is_null() {
        *plugin_factories().lock().unwrap().entry(factory_id as usize).or_insert(0) += 1;
    }
}

pub extern "C" fn cf_plugin_remove_instance_for_factory(factory_id: *const c_void) {
    if !factory_id.is_null() {
        let mut map = plugin_factories().lock().unwrap();
        if let Some(c) = map.get_mut(&(factory_id as usize)) {
            *c = c.saturating_sub(1);
        }
    }
}

// --- CFUserNotificationDisplayAlert ---

pub extern "C" fn cf_user_notification_display_alert(
    _timeout: f64,
    _flags: usize,
    _icon_url: *const c_void,
    _sound_url: *const c_void,
    _localization_url: *const c_void,
    alert_header: *const c_void,
    alert_message: *const c_void,
    _default_title: *const c_void,
    _alt_title: *const c_void,
    _other_title: *const c_void,
    response_flags: *mut usize,
) -> i32 {
    if let (Some(h), Some(m)) = (cf_string_to_rust(alert_header), cf_string_to_rust(alert_message)) {
        if std::env::var_os("OBUNTU_MAC_TRACE_APP").is_some() {
            eprintln!("[CFUserNotification] {h}: {m}");
        }
    }
    if !response_flags.is_null() {
        // kCFUserNotificationDefaultResponse = 0
        unsafe { *response_flags = 0 };
    }
    0
}

// --- Darwin POSIX.1e ACLs ---

#[derive(Clone, Default)]
struct AclEntry {
    tag: u32,
    qualifier: [u8; 16],
    perms: BTreeSet<u32>,
    flags: BTreeSet<u32>,
}

#[derive(Clone, Default)]
struct AclList {
    entries: Vec<Box<AclEntry>>,
}

fn acl_lists() -> &'static Mutex<std::collections::HashSet<usize>> {
    static SET: OnceLock<Mutex<std::collections::HashSet<usize>>> = OnceLock::new();
    SET.get_or_init(|| Mutex::new(std::collections::HashSet::new()))
}

fn acl_quals() -> &'static Mutex<std::collections::HashSet<usize>> {
    static SET: OnceLock<Mutex<std::collections::HashSet<usize>>> = OnceLock::new();
    SET.get_or_init(|| Mutex::new(std::collections::HashSet::new()))
}

const ACL_FIRST_ENTRY: c_int = 0;
const ACL_NEXT_ENTRY: c_int = -1;

pub extern "C" fn acl_init(count: c_int) -> *mut c_void {
    let cap = count.max(0) as usize;
    let p = Box::into_raw(Box::new(AclList { entries: Vec::with_capacity(cap) })) as *mut c_void;
    acl_lists().lock().unwrap().insert(p as usize);
    p
}

pub extern "C" fn acl_free(obj: *mut c_void) -> c_int {
    if obj.is_null() {
        return 0;
    }
    let key = obj as usize;
    if acl_lists().lock().unwrap().remove(&key) {
        unsafe { drop(Box::from_raw(obj as *mut AclList)) };
    } else if acl_quals().lock().unwrap().remove(&key) {
        unsafe { drop(Box::from_raw(obj as *mut [u8; 16])) };
    }
    0
}

pub extern "C" fn acl_dup(acl: *const c_void) -> *mut c_void {
    if acl.is_null() {
        return std::ptr::null_mut();
    }
    let cloned = unsafe { &*(acl as *const AclList) }.clone();
    let p = Box::into_raw(Box::new(cloned)) as *mut c_void;
    acl_lists().lock().unwrap().insert(p as usize);
    p
}

pub extern "C" fn acl_create_entry(acl_p: *mut *mut c_void, entry_p: *mut *mut c_void) -> c_int {
    if acl_p.is_null() || entry_p.is_null() {
        return -1;
    }
    let acl = unsafe { *acl_p as *mut AclList };
    if acl.is_null() {
        return -1;
    }
    let list = unsafe { &mut *acl };
    list.entries.push(Box::new(AclEntry::default()));
    let ptr = list.entries.last_mut().unwrap().as_mut() as *mut AclEntry as *mut c_void;
    unsafe { *entry_p = ptr };
    0
}

pub extern "C" fn acl_get_entry(acl: *const c_void, entry_id: c_int, entry_p: *mut *mut c_void) -> c_int {
    if acl.is_null() || entry_p.is_null() {
        return -1;
    }
    let list = unsafe { &*(acl as *const AclList) };
    if list.entries.is_empty() {
        return -1;
    }
    let idx = if entry_id == ACL_FIRST_ENTRY {
        0
    } else if entry_id == ACL_NEXT_ENTRY {
        let cur = unsafe { *entry_p };
        let pos = list.entries.iter().position(|e| std::ptr::eq(e.as_ref(), cur as *const AclEntry));
        match pos {
            Some(i) if i + 1 < list.entries.len() => i + 1,
            _ => return -1,
        }
    } else {
        return -1;
    };
    let ptr = list.entries[idx].as_ref() as *const AclEntry as *mut c_void;
    unsafe { *entry_p = ptr };
    0
}

pub extern "C" fn acl_get_permset(entry: *mut c_void, permset_p: *mut *mut c_void) -> c_int {
    if entry.is_null() || permset_p.is_null() {
        return -1;
    }
    let e = unsafe { &mut *(entry as *mut AclEntry) };
    unsafe { *permset_p = (&raw mut e.perms) as *mut c_void };
    0
}

pub extern "C" fn acl_add_perm(permset: *mut c_void, perm: u32) -> c_int {
    if permset.is_null() {
        return -1;
    }
    unsafe { &mut *(permset as *mut BTreeSet<u32>) }.insert(perm);
    0
}

pub extern "C" fn acl_clear_perms(permset: *mut c_void) -> c_int {
    if permset.is_null() {
        return -1;
    }
    unsafe { &mut *(permset as *mut BTreeSet<u32>) }.clear();
    0
}

pub extern "C" fn acl_get_perm_np(permset: *const c_void, perm: u32) -> c_int {
    if permset.is_null() {
        return -1;
    }
    c_int::from(unsafe { &*(permset as *const BTreeSet<u32>) }.contains(&perm))
}

pub extern "C" fn acl_get_flagset_np(obj: *mut c_void, flagset_p: *mut *mut c_void) -> c_int {
    if obj.is_null() || flagset_p.is_null() {
        return -1;
    }
    let e = unsafe { &mut *(obj as *mut AclEntry) };
    unsafe { *flagset_p = (&raw mut e.flags) as *mut c_void };
    0
}

pub extern "C" fn acl_add_flag_np(flagset: *mut c_void, flag: u32) -> c_int {
    if flagset.is_null() {
        return -1;
    }
    unsafe { &mut *(flagset as *mut BTreeSet<u32>) }.insert(flag);
    0
}

pub extern "C" fn acl_clear_flags_np(flagset: *mut c_void) -> c_int {
    if flagset.is_null() {
        return -1;
    }
    unsafe { &mut *(flagset as *mut BTreeSet<u32>) }.clear();
    0
}

pub extern "C" fn acl_get_flag_np(flagset: *const c_void, flag: u32) -> c_int {
    if flagset.is_null() {
        return -1;
    }
    c_int::from(unsafe { &*(flagset as *const BTreeSet<u32>) }.contains(&flag))
}

// --- SIMD math helpers ---

#[cfg(target_arch = "x86_64")]
#[allow(improper_ctypes_definitions)]
pub extern "C" fn simd_sin_f4(v: std::arch::x86_64::__m128) -> std::arch::x86_64::__m128 {
    let lanes: [f32; 4] = unsafe { std::mem::transmute(v) };
    let out = [lanes[0].sin(), lanes[1].sin(), lanes[2].sin(), lanes[3].sin()];
    unsafe { std::mem::transmute(out) }
}

#[cfg(target_arch = "aarch64")]
#[allow(improper_ctypes_definitions)]
pub extern "C" fn simd_sin_f4(v: std::arch::aarch64::float32x4_t) -> std::arch::aarch64::float32x4_t {
    let lanes: [f32; 4] = unsafe { std::mem::transmute(v) };
    let out = [lanes[0].sin(), lanes[1].sin(), lanes[2].sin(), lanes[3].sin()];
    unsafe { std::mem::transmute(out) }
}

/// 2D orientation predicate `(a - c) x (b - c)` for three double2 points.
pub extern "C" fn simd_orient_pd2(ax: f64, ay: f64, bx: f64, by: f64, cx: f64, cy: f64) -> f64 {
    (ax - cx) * (by - cy) - (ay - cy) * (bx - cx)
}

// --- Legacy Carbon FileManager (FSRef) ---

fn fsrefs() -> &'static Mutex<HashMap<u64, PathBuf>> {
    static REFS: OnceLock<Mutex<HashMap<u64, PathBuf>>> = OnceLock::new();
    REFS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn next_fsref_id() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct FSRef {
    pub hidden: [u8; 80],
}

pub extern "C" fn fs_path_make_ref_with_options(
    path: *const u8,
    _options: u32,
    fsref: *mut FSRef,
    is_directory: *mut u8,
) -> i32 {
    if path.is_null() || fsref.is_null() {
        return -50; // paramErr
    }
    let s = unsafe { CStr::from_ptr(path as *const c_char) }.to_string_lossy();
    let p = PathBuf::from(s.as_ref());
    let Ok(meta) = std::fs::metadata(&p) else {
        return -43; // fnfErr
    };
    let id = next_fsref_id();
    fsrefs().lock().unwrap().insert(id, p);
    let mut buf = [0u8; 80];
    buf[..8].copy_from_slice(&id.to_le_bytes());
    unsafe { (*fsref).hidden = buf };
    if !is_directory.is_null() {
        unsafe { *is_directory = u8::from(meta.is_dir()) };
    }
    0
}

pub extern "C" fn fs_get_catalog_info(
    fsref: *const FSRef,
    _which_info: u32,
    catalog_info: *mut u8,
    _out_name: *mut c_void,
    _fs_spec: *mut c_void,
    _parent_ref: *mut FSRef,
) -> i32 {
    if fsref.is_null() {
        return -50;
    }
    let hidden = unsafe { (*fsref).hidden };
    let id = u64::from_le_bytes(hidden[..8].try_into().unwrap());
    let Some(p) = fsrefs().lock().unwrap().get(&id).cloned() else {
        return -43;
    };
    let Ok(meta) = std::fs::metadata(&p) else {
        return -43;
    };
    if !catalog_info.is_null() {
        // Zero FSCatalogInfo (144 bytes) and write nodeFlags (offset 0: 0x10 if dir) + dataLogicalSize (offset 64).
        unsafe {
            std::ptr::write_bytes(catalog_info, 0, 144);
            let flags: u16 = if meta.is_dir() { 0x10 } else { 0x00 };
            std::ptr::copy_nonoverlapping(flags.to_le_bytes().as_ptr(), catalog_info, 2);
            let sz: u64 = meta.len();
            std::ptr::copy_nonoverlapping(sz.to_le_bytes().as_ptr(), catalog_info.add(64), 8);
        }
    }
    0
}

pub extern "C" fn fs_copy_object_sync(
    src_ref: *const FSRef,
    dst_dir_ref: *const FSRef,
    dst_name: *const c_void,
    target_ref: *mut FSRef,
    _options: u32,
) -> i32 {
    if src_ref.is_null() || dst_dir_ref.is_null() {
        return -50;
    }
    let src_hidden = unsafe { (*src_ref).hidden };
    let dst_hidden = unsafe { (*dst_dir_ref).hidden };
    let src_id = u64::from_le_bytes(src_hidden[..8].try_into().unwrap());
    let dst_id = u64::from_le_bytes(dst_hidden[..8].try_into().unwrap());
    let (src_p, dst_dir) = {
        let map = fsrefs().lock().unwrap();
        match (map.get(&src_id), map.get(&dst_id)) {
            (Some(s), Some(d)) => (s.clone(), d.clone()),
            _ => return -43,
        }
    };
    let name = cf_string_to_rust(dst_name)
        .filter(|s| !s.is_empty())
        .or_else(|| src_p.file_name().and_then(|n| n.to_str()).map(str::to_owned))
        .unwrap_or_else(|| "copy".to_owned());
    let dst_p = dst_dir.join(name);
    if std::fs::copy(&src_p, &dst_p).is_err() {
        return -36; // ioErr
    }
    if !target_ref.is_null() {
        let id = next_fsref_id();
        fsrefs().lock().unwrap().insert(id, dst_p);
        let mut buf = [0u8; 80];
        buf[..8].copy_from_slice(&id.to_le_bytes());
        unsafe { (*target_ref).hidden = buf };
    }
    0
}

// --- Remaining ACL tag/qualifier/fd, ASL, _res, backtrace_async, AE, ForceFeedback ---

pub extern "C" fn acl_get_tag_type(entry: *const c_void, tag_out: *mut u32) -> c_int {
    if entry.is_null() || tag_out.is_null() { return -1; }
    unsafe { *tag_out = (*(entry as *const AclEntry)).tag };
    0
}

pub extern "C" fn acl_set_tag_type(entry: *mut c_void, tag: u32) -> c_int {
    if entry.is_null() { return -1; }
    unsafe { (*(entry as *mut AclEntry)).tag = tag };
    0
}

pub extern "C" fn acl_get_qualifier(entry: *const c_void) -> *mut c_void {
    if entry.is_null() { return std::ptr::null_mut(); }
    let q = unsafe { (*(entry as *const AclEntry)).qualifier };
    let p = Box::into_raw(Box::new(q)) as *mut c_void;
    acl_quals().lock().unwrap().insert(p as usize);
    p
}

pub extern "C" fn acl_set_qualifier(entry: *mut c_void, qual: *const c_void) -> c_int {
    if entry.is_null() || qual.is_null() { return -1; }
    unsafe {
        std::ptr::copy_nonoverlapping(qual as *const u8, (*(entry as *mut AclEntry)).qualifier.as_mut_ptr(), 16);
    }
    0
}

pub extern "C" fn acl_set_fd(_fd: c_int, _acl: *const c_void) -> c_int { 0 }
pub extern "C" fn acl_set_fd_np(_fd: c_int, _acl: *const c_void, _kind: c_int) -> c_int { 0 }

struct AslMsg(HashMap<String, String>);
struct AslClient { ident: String, _facility: String }

pub extern "C" fn asl_open(ident: *const c_char, facility: *const c_char, _opts: u32) -> *mut c_void {
    let i = if ident.is_null() { String::new() } else { unsafe { CStr::from_ptr(ident) }.to_string_lossy().into_owned() };
    let f = if facility.is_null() { String::new() } else { unsafe { CStr::from_ptr(facility) }.to_string_lossy().into_owned() };
    Box::into_raw(Box::new(AslClient { ident: i, _facility: f })) as *mut c_void
}
pub extern "C" fn asl_close(client: *mut c_void) {
    if !client.is_null() { unsafe { drop(Box::from_raw(client as *mut AslClient)) }; }
}
pub extern "C" fn asl_new(_kind: u32) -> *mut c_void {
    Box::into_raw(Box::new(AslMsg(HashMap::new()))) as *mut c_void
}
pub extern "C" fn asl_free(msg: *mut c_void) {
    if !msg.is_null() { unsafe { drop(Box::from_raw(msg as *mut AslMsg)) }; }
}
pub extern "C" fn asl_set(msg: *mut c_void, key: *const c_char, val: *const c_char) -> c_int {
    if msg.is_null() || key.is_null() { return -1; }
    let k = unsafe { CStr::from_ptr(key) }.to_string_lossy().into_owned();
    let map = unsafe { &mut (*(msg as *mut AslMsg)).0 };
    if val.is_null() { map.remove(&k); } else { map.insert(k, unsafe { CStr::from_ptr(val) }.to_string_lossy().into_owned()); }
    0
}
pub extern "C" fn asl_send(client: *mut c_void, msg: *mut c_void) -> c_int {
    if std::env::var_os("OBUNTU_MAC_TRACE_APP").is_some() && !msg.is_null() {
        let ident = if client.is_null() { "" } else { unsafe { (*(client as *const AslClient)).ident.as_str() } };
        let text = unsafe { (*(msg as *const AslMsg)).0.get("Message").map(String::as_str).unwrap_or("") };
        eprintln!("[asl] {ident}: {text}");
    }
    0
}

#[repr(C, align(16))]
pub struct ResState(pub [u8; 568]);
pub static mut BSD_RES_STATE: ResState = ResState([0; 568]);

pub extern "C" fn backtrace_async(
    _array: *mut *mut c_void,
    _length: usize,
    _task_id: *mut u32,
) -> usize {
    0
}

pub extern "C" fn ae_duplicate_desc(src: *const c_void, dst: *mut c_void) -> i32 {
    if src.is_null() || dst.is_null() { return -50; }
    unsafe { std::ptr::copy_nonoverlapping(src as *const u8, dst as *mut u8, 16) };
    0
}

pub extern "C" fn ae_determine_permission_to_automate_target(
    _target: *const c_void,
    _event_class: u32,
    _event_id: u32,
    _ask_user: u8,
) -> i32 {
    0 // noErr
}

// --- ForceFeedback (haptics/rumble C API used by SDL2/LÖVE) ---

const FFERR_NOINTERFACE: i32 = 0x8000_0004_u32 as i32;

pub extern "C" fn ff_is_force_feedback(_hid_device: u32) -> i32 { FFERR_NOINTERFACE }
pub extern "C" fn ff_create_device(_hid_device: u32, out_dev: *mut *mut c_void) -> i32 {
    if !out_dev.is_null() { unsafe { *out_dev = std::ptr::null_mut() }; }
    FFERR_NOINTERFACE
}
pub extern "C" fn ff_release_device(_dev: *mut c_void) -> i32 { 0 }
pub extern "C" fn ff_device_create_effect(_dev: *mut c_void, _uuid: *const c_void, _def: *const c_void, out_eff: *mut *mut c_void) -> i32 {
    if !out_eff.is_null() { unsafe { *out_eff = std::ptr::null_mut() }; }
    FFERR_NOINTERFACE
}
pub extern "C" fn ff_device_release_effect(_dev: *mut c_void, _eff: *mut c_void) -> i32 { 0 }
pub extern "C" fn ff_device_get_caps(_dev: *mut c_void, _caps: *mut c_void) -> i32 { FFERR_NOINTERFACE }
pub extern "C" fn ff_device_get_prop(_dev: *mut c_void, _prop: u32, _val: *mut c_void, _sz: u32) -> i32 { FFERR_NOINTERFACE }
pub extern "C" fn ff_device_set_prop(_dev: *mut c_void, _prop: u32, _val: *const c_void, _sz: u32) -> i32 { FFERR_NOINTERFACE }
pub extern "C" fn ff_device_send_cmd(_dev: *mut c_void, _cmd: u32) -> i32 { 0 }
pub extern "C" fn ff_effect_set_params(_eff: *mut c_void, _def: *const c_void, _flags: u32) -> i32 { 0 }
pub extern "C" fn ff_effect_start(_eff: *mut c_void, _iters: u32, _flags: u32) -> i32 { 0 }
pub extern "C" fn ff_effect_stop(_eff: *mut c_void) -> i32 { 0 }
pub extern "C" fn ff_effect_get_status(_eff: *mut c_void, out_status: *mut u32) -> i32 {
    if !out_status.is_null() { unsafe { *out_status = 0 }; }
    0
}

pub extern "C" fn dns_service_nat_port_mapping_create(
    sd_ref: *mut *mut c_void,
    _flags: u32,
    _interface_index: u32,
    _protocol: u32,
    _internal_port: u16,
    _external_port: u16,
    _ttl: u32,
    _callback: *const c_void,
    _context: *mut c_void,
) -> i32 {
    if !sd_ref.is_null() { unsafe { *sd_ref = std::ptr::null_mut() }; }
    -65564 // kDNSServiceErr_NATPortMappingUnsupported
}

pub fn register(syms: &mut HashMap<&'static str, usize>) {
    for (name, addr) in [
        ("_CFHostCreateWithName", cf_host_create_with_name as *const () as usize),
        ("_CFHostSetClient", cf_host_set_client as *const () as usize),
        ("_CFHostScheduleWithRunLoop", cf_host_schedule_with_run_loop as *const () as usize),
        ("_CFHostUnscheduleFromRunLoop", cf_host_unschedule_from_run_loop as *const () as usize),
        ("_CFHostCancelInfoResolution", cf_host_cancel_info_resolution as *const () as usize),
        ("_CFHostStartInfoResolution", cf_host_start_info_resolution as *const () as usize),
        ("_CFHostGetAddressing", cf_host_get_addressing as *const () as usize),
        ("_CFPlugInAddInstanceForFactory", cf_plugin_add_instance_for_factory as *const () as usize),
        ("_CFPlugInRemoveInstanceForFactory", cf_plugin_remove_instance_for_factory as *const () as usize),
        ("_CFUserNotificationDisplayAlert", cf_user_notification_display_alert as *const () as usize),
        ("_acl_init", acl_init as *const () as usize),
        ("_acl_free", acl_free as *const () as usize),
        ("_acl_dup", acl_dup as *const () as usize),
        ("_acl_create_entry", acl_create_entry as *const () as usize),
        ("_acl_get_entry", acl_get_entry as *const () as usize),
        ("_acl_get_permset", acl_get_permset as *const () as usize),
        ("_acl_add_perm", acl_add_perm as *const () as usize),
        ("_acl_clear_perms", acl_clear_perms as *const () as usize),
        ("_acl_get_perm_np", acl_get_perm_np as *const () as usize),
        ("_acl_get_flagset_np", acl_get_flagset_np as *const () as usize),
        ("_acl_add_flag_np", acl_add_flag_np as *const () as usize),
        ("_acl_clear_flags_np", acl_clear_flags_np as *const () as usize),
        ("_acl_get_flag_np", acl_get_flag_np as *const () as usize),
        ("__simd_sin_f4", simd_sin_f4 as *const () as usize),
        ("__simd_orient_pd2", simd_orient_pd2 as *const () as usize),
        ("_FSPathMakeRefWithOptions", fs_path_make_ref_with_options as *const () as usize),
        ("_FSGetCatalogInfo", fs_get_catalog_info as *const () as usize),
        ("_FSCopyObjectSync", fs_copy_object_sync as *const () as usize),
        ("_acl_get_tag_type", acl_get_tag_type as *const () as usize),
        ("_acl_set_tag_type", acl_set_tag_type as *const () as usize),
        ("_acl_get_qualifier", acl_get_qualifier as *const () as usize),
        ("_acl_set_qualifier", acl_set_qualifier as *const () as usize),
        ("_acl_set_fd", acl_set_fd as *const () as usize),
        ("_acl_set_fd_np", acl_set_fd_np as *const () as usize),
        ("_asl_open", asl_open as *const () as usize),
        ("_asl_close", asl_close as *const () as usize),
        ("_asl_new", asl_new as *const () as usize),
        ("_asl_free", asl_free as *const () as usize),
        ("_asl_set", asl_set as *const () as usize),
        ("_asl_send", asl_send as *const () as usize),
        ("__res", &raw mut BSD_RES_STATE as usize),
        ("_backtrace_async", backtrace_async as *const () as usize),
        ("_AEDuplicateDesc", ae_duplicate_desc as *const () as usize),
        ("_AEDeterminePermissionToAutomateTarget", ae_determine_permission_to_automate_target as *const () as usize),
        ("_FFIsForceFeedback", ff_is_force_feedback as *const () as usize),
        ("_FFCreateDevice", ff_create_device as *const () as usize),
        ("_FFReleaseDevice", ff_release_device as *const () as usize),
        ("_FFDeviceCreateEffect", ff_device_create_effect as *const () as usize),
        ("_FFDeviceReleaseEffect", ff_device_release_effect as *const () as usize),
        ("_FFDeviceGetForceFeedbackCapabilities", ff_device_get_caps as *const () as usize),
        ("_FFDeviceGetForceFeedbackProperty", ff_device_get_prop as *const () as usize),
        ("_FFDeviceSetForceFeedbackProperty", ff_device_set_prop as *const () as usize),
        ("_FFDeviceSendForceFeedbackCommand", ff_device_send_cmd as *const () as usize),
        ("_FFEffectSetParameters", ff_effect_set_params as *const () as usize),
        ("_FFEffectStart", ff_effect_start as *const () as usize),
        ("_FFEffectStop", ff_effect_stop as *const () as usize),
        ("_FFEffectGetEffectStatus", ff_effect_get_status as *const () as usize),
        ("_DNSServiceNATPortMappingCreate", dns_service_nat_port_mapping_create as *const () as usize),
    ] {
        syms.insert(name, addr);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cf_extra::new_cf_string_from_str;

    #[test]
    fn cfhost_resolves_localhost_and_acl_roundtrips() {
        let name = new_cf_string_from_str("127.0.0.1");
        let h = cf_host_create_with_name(std::ptr::null(), name);
        assert!(!h.is_null());
        let mut err = CFStreamError { domain: 0, error: 0 };
        assert_eq!(cf_host_start_info_resolution(h, 0, &mut err), 1);
        let mut resolved = 0u8;
        let addrs = cf_host_get_addressing(h, &mut resolved);
        assert_eq!(resolved, 1);
        assert!(cf_array_get_count(addrs) >= 1);
        crate::sysctl::cf_release(addrs);
        crate::sysctl::cf_release(name);

        let mut acl = acl_init(2);
        let mut entry = std::ptr::null_mut();
        assert_eq!(acl_create_entry(&mut acl, &mut entry), 0);
        let mut perms = std::ptr::null_mut();
        assert_eq!(acl_get_permset(entry, &mut perms), 0);
        assert_eq!(acl_add_perm(perms, 4), 0);
        assert_eq!(acl_get_perm_np(perms, 4), 1);
        let mut flags = std::ptr::null_mut();
        assert_eq!(acl_get_flagset_np(entry, &mut flags), 0);
        assert_eq!(acl_add_flag_np(flags, 16), 0);
        assert_eq!(acl_get_flag_np(flags, 16), 1);
        let dup = acl_dup(acl);
        assert!(!dup.is_null());
        assert_eq!(acl_free(dup), 0);
        assert_eq!(acl_free(acl), 0);
    }
}
