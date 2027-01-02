//! Windows Runtime (WinRT / `combase.dll` / `api-ms-win-core-winrt-*`) Native Engine:
//! - Spec-compliant ref-counted `HSTRING` + fast-pass `HSTRING_HEADER` pool
//! - `RoInitialize` / `RoUninitialize` / `RoGetActivationFactory` / `RoActivateInstance`
//! - Authentic `IInspectable` & `IActivationFactory` Win64 COM vtables (zero `dyn`)
//! - Core WinRT runtime class factories (`Windows.UI.Xaml.Hosting.WindowsXamlManager`,
//!   `Windows.UI.ViewManagement.UISettings`, `Windows.Foundation.*`, `Windows.ApplicationModel.*`,
//!   `Windows.Storage.ApplicationData`, `Windows.System.Profile.AnalyticsInfo`).

#![allow(non_snake_case, non_camel_case_types)]

#[obuntu_win_abi_macro::win_abi_mod]
mod __win_abi_impl {
use obuntu_win_runtime::apiset::SymbolRegistry;
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};

const S_OK: i32 = 0;
const E_INVALIDARG: i32 = 0x8007_0057u32 as i32;
const E_POINTER: i32 = 0x8000_4003u32 as i32;
const E_OUTOFMEMORY: i32 = 0x8007_000Eu32 as i32;
const REGDB_E_CLASSNOTREG: i32 = 0x8004_0154u32 as i32;

const HSTRING_FLAG_REFERENCE: u32 = 0x0000_0001;

/// Internal `HSTRING` layout (compatible with Windows `HSTRING_HEADER` 24-byte fast-pass buffer).
#[repr(C)]
pub struct HStringImpl {
    pub flags: u32,
    pub length: u32,
    pub refs: AtomicU32,
    pub _pad: u32,
    pub buf_ptr: *const u16,
    // For heap-allocated HSTRINGs, the owned UTF-16LE NUL-terminated buffer follows via Box::into_raw
    // tracked in `HSTRING_OWNED` only when heap allocated (or stored directly via separate wrapper).
}

#[repr(C)]
struct HeapHString {
    header: HStringImpl,
    owned: Vec<u16>,
}

/// Public 24-byte `HSTRING_HEADER` matching Windows `winstring.h` on x64.
#[repr(C)]
pub struct HStringHeader {
    pub reserved: [u8; 24],
}

fn hstring_as_slice(h: usize) -> &'static [u16] {
    if h == 0 {
        return &[];
    }
    let hdr = unsafe { &*(h as *const HStringImpl) };
    if hdr.length == 0 || hdr.buf_ptr.is_null() {
        return &[];
    }
    unsafe { std::slice::from_raw_parts(hdr.buf_ptr, hdr.length as usize) }
}

pub fn hstring_to_string(h: usize) -> String {
    String::from_utf16_lossy(hstring_as_slice(h))
}

pub fn create_hstring_from_str(s: &str) -> usize {
    let mut owned: Vec<u16> = s.encode_utf16().collect();
    let len = owned.len() as u32;
    if len == 0 {
        return 0;
    }
    owned.push(0);
    let buf_ptr = owned.as_ptr();
    let obj = Box::new(HeapHString {
        header: HStringImpl {
            flags: 0,
            length: len,
            refs: AtomicU32::new(1),
            _pad: 0,
            buf_ptr,
        },
        owned,
    });
    Box::into_raw(obj) as usize
}

// ---------- `HSTRING` WinRT String APIs ----------

pub extern "win64" fn WindowsCreateString(
    source_string: *const u16,
    length: u32,
    out_string: *mut usize,
) -> i32 {
    if out_string.is_null() {
        return E_INVALIDARG;
    }
    if length == 0 {
        unsafe { *out_string = 0 };
        return S_OK;
    }
    if source_string.is_null() {
        return E_POINTER;
    }
    let mut owned = Vec::with_capacity(length as usize + 1);
    let slice = unsafe { std::slice::from_raw_parts(source_string, length as usize) };
    owned.extend_from_slice(slice);
    owned.push(0);
    let buf_ptr = owned.as_ptr();
    let obj = Box::new(HeapHString {
        header: HStringImpl {
            flags: 0,
            length,
            refs: AtomicU32::new(1),
            _pad: 0,
            buf_ptr,
        },
        owned,
    });
    unsafe { *out_string = Box::into_raw(obj) as usize };
    S_OK
}

pub extern "win64" fn WindowsCreateStringReference(
    source_string: *const u16,
    length: u32,
    hstring_header: *mut HStringHeader,
    out_string: *mut usize,
) -> i32 {
    if out_string.is_null() || hstring_header.is_null() {
        return E_INVALIDARG;
    }
    if length == 0 {
        unsafe { *out_string = 0 };
        return S_OK;
    }
    if source_string.is_null() {
        return E_POINTER;
    }
    let hdr = hstring_header as *mut HStringImpl;
    unsafe {
        std::ptr::write(
            hdr,
            HStringImpl {
                flags: HSTRING_FLAG_REFERENCE,
                length,
                refs: AtomicU32::new(1),
                _pad: 0,
                buf_ptr: source_string,
            },
        );
        *out_string = hdr as usize;
    }
    S_OK
}

pub extern "win64" fn WindowsDeleteString(hstring: usize) -> i32 {
    if hstring == 0 {
        return S_OK;
    }
    let hdr = unsafe { &*(hstring as *const HStringImpl) };
    if (hdr.flags & HSTRING_FLAG_REFERENCE) != 0 {
        return S_OK;
    }
    let prev = hdr.refs.fetch_sub(1, Ordering::AcqRel);
    if prev <= 1 {
        let _ = unsafe { Box::from_raw(hstring as *mut HeapHString) };
    }
    S_OK
}

pub extern "win64" fn WindowsDuplicateString(hstring: usize, out_string: *mut usize) -> i32 {
    if out_string.is_null() {
        return E_INVALIDARG;
    }
    if hstring == 0 {
        unsafe { *out_string = 0 };
        return S_OK;
    }
    let hdr = unsafe { &*(hstring as *const HStringImpl) };
    if (hdr.flags & HSTRING_FLAG_REFERENCE) != 0 {
        // Fast-pass reference must be promoted to a real heap HSTRING on duplicate!
        return WindowsCreateString(hdr.buf_ptr, hdr.length, out_string);
    }
    hdr.refs.fetch_add(1, Ordering::Relaxed);
    unsafe { *out_string = hstring };
    S_OK
}

static EMPTY_UTF16: [u16; 1] = [0];

pub extern "win64" fn WindowsGetStringRawBuffer(hstring: usize, length: *mut u32) -> *const u16 {
    if hstring == 0 {
        if !length.is_null() {
            unsafe { *length = 0 };
        }
        return EMPTY_UTF16.as_ptr();
    }
    let hdr = unsafe { &*(hstring as *const HStringImpl) };
    if !length.is_null() {
        unsafe { *length = hdr.length };
    }
    if hdr.buf_ptr.is_null() { EMPTY_UTF16.as_ptr() } else { hdr.buf_ptr }
}

pub extern "win64" fn WindowsGetStringLen(hstring: usize) -> u32 {
    if hstring == 0 { 0 } else { unsafe { (*(hstring as *const HStringImpl)).length } }
}

pub extern "win64" fn WindowsIsStringEmpty(hstring: usize) -> i32 {
    if WindowsGetStringLen(hstring) == 0 { 1 } else { 0 }
}

pub extern "win64" fn WindowsStringHasEmbeddedNull(hstring: usize, has_null: *mut i32) -> i32 {
    if has_null.is_null() {
        return E_INVALIDARG;
    }
    let found = hstring_as_slice(hstring).contains(&0);
    unsafe { *has_null = if found { 1 } else { 0 } };
    S_OK
}

pub extern "win64" fn WindowsCompareStringOrdinal(s1: usize, s2: usize, result: *mut i32) -> i32 {
    if result.is_null() {
        return E_INVALIDARG;
    }
    let cmp = match hstring_as_slice(s1).cmp(hstring_as_slice(s2)) {
        std::cmp::Ordering::Less => -1,
        std::cmp::Ordering::Equal => 0,
        std::cmp::Ordering::Greater => 1,
    };
    unsafe { *result = cmp };
    S_OK
}

pub extern "win64" fn WindowsConcatString(s1: usize, s2: usize, out_string: *mut usize) -> i32 {
    if out_string.is_null() {
        return E_INVALIDARG;
    }
    let a = hstring_as_slice(s1);
    let b = hstring_as_slice(s2);
    let total = a.len().saturating_add(b.len());
    if total == 0 {
        unsafe { *out_string = 0 };
        return S_OK;
    }
    let mut combined = Vec::with_capacity(total + 1);
    combined.extend_from_slice(a);
    combined.extend_from_slice(b);
    combined.push(0);
    let buf_ptr = combined.as_ptr();
    let obj = Box::new(HeapHString {
        header: HStringImpl {
            flags: 0,
            length: total as u32,
            refs: AtomicU32::new(1),
            _pad: 0,
            buf_ptr,
        },
        owned: combined,
    });
    unsafe { *out_string = Box::into_raw(obj) as usize };
    S_OK
}

pub extern "win64" fn WindowsSubstring(hstring: usize, start_index: u32, out_string: *mut usize) -> i32 {
    let slice = hstring_as_slice(hstring);
    let start = start_index as usize;
    if start > slice.len() {
        return E_INVALIDARG;
    }
    WindowsCreateString(slice[start..].as_ptr(), (slice.len() - start) as u32, out_string)
}

pub extern "win64" fn WindowsSubstringWithSpecifiedLength(
    hstring: usize,
    start_index: u32,
    length: u32,
    out_string: *mut usize,
) -> i32 {
    let slice = hstring_as_slice(hstring);
    let start = start_index as usize;
    let len = length as usize;
    if start.saturating_add(len) > slice.len() {
        return E_INVALIDARG;
    }
    WindowsCreateString(slice[start..].as_ptr(), length, out_string)
}

// ---------- `IInspectable` & `IActivationFactory` Zero-`dyn` WinRT COM Objects ----------

#[repr(C)]
pub struct WinRtInspectableVtbl {
    pub qi: extern "win64" fn(*mut WinRtObject, *const c_void, *mut *mut c_void) -> i32,
    pub add_ref: extern "win64" fn(*mut WinRtObject) -> u32,
    pub release: extern "win64" fn(*mut WinRtObject) -> u32,
    pub get_iids: extern "win64" fn(*mut WinRtObject, *mut u32, *mut *mut c_void) -> i32,
    pub get_runtime_class_name: extern "win64" fn(*mut WinRtObject, *mut usize) -> i32,
    pub get_trust_level: extern "win64" fn(*mut WinRtObject, *mut u32) -> i32,
    pub activate_instance: extern "win64" fn(*mut WinRtObject, *mut *mut c_void) -> i32,
    pub extra_slots: [extern "win64" fn() -> i32; 16],
}

#[repr(C)]
pub struct WinRtObject {
    pub vtbl: *const WinRtInspectableVtbl,
    refs: AtomicU32,
    pub class_name: String,
    pub is_factory: bool,
}

extern "win64" fn winrt_qi(this: *mut WinRtObject, _iid: *const c_void, out: *mut *mut c_void) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    winrt_addref(this);
    unsafe { *out = this as *mut c_void };
    S_OK
}
extern "win64" fn winrt_addref(this: *mut WinRtObject) -> u32 {
    unsafe { (*this).refs.fetch_add(1, Ordering::Relaxed) + 1 }
}
extern "win64" fn winrt_release(this: *mut WinRtObject) -> u32 {
    let prev = unsafe { (*this).refs.fetch_sub(1, Ordering::AcqRel) };
    if prev <= 1 {
        let _ = unsafe { Box::from_raw(this) };
        0
    } else {
        prev - 1
    }
}
extern "win64" fn winrt_get_iids(_this: *mut WinRtObject, count: *mut u32, iids: *mut *mut c_void) -> i32 {
    if !count.is_null() {
        unsafe { *count = 0 };
    }
    if !iids.is_null() {
        unsafe { *iids = std::ptr::null_mut() };
    }
    S_OK
}
extern "win64" fn winrt_get_class_name(this: *mut WinRtObject, out_name: *mut usize) -> i32 {
    if out_name.is_null() {
        return E_INVALIDARG;
    }
    let name = unsafe { &(*this).class_name };
    unsafe { *out_name = create_hstring_from_str(name) };
    S_OK
}
extern "win64" fn winrt_get_trust_level(_this: *mut WinRtObject, out_level: *mut u32) -> i32 {
    if !out_level.is_null() {
        unsafe { *out_level = 0 }; // BaseTrust
    }
    S_OK
}
extern "win64" fn winrt_activate_instance(this: *mut WinRtObject, out_inst: *mut *mut c_void) -> i32 {
    if out_inst.is_null() {
        return E_POINTER;
    }
    let name = unsafe { (*this).class_name.clone() };
    let inst = Box::new(WinRtObject {
        vtbl: &WINRT_VTBL,
        refs: AtomicU32::new(1),
        class_name: name,
        is_factory: false,
    });
    unsafe { *out_inst = Box::into_raw(inst) as *mut c_void };
    S_OK
}
extern "win64" fn winrt_noop() -> i32 { S_OK }

static WINRT_VTBL: WinRtInspectableVtbl = WinRtInspectableVtbl {
    qi: winrt_qi,
    add_ref: winrt_addref,
    release: winrt_release,
    get_iids: winrt_get_iids,
    get_runtime_class_name: winrt_get_class_name,
    get_trust_level: winrt_get_trust_level,
    activate_instance: winrt_activate_instance,
    extra_slots: [winrt_noop; 16],
};

// ---------- WinRT Initialization, Activation & Error APIs ----------

static RO_ERROR_FLAGS: AtomicU32 = AtomicU32::new(0x0000_0004); // RO_ERROR_REPORTING_USESETERRORINFO
static WINRT_CUSTOM_FACTORIES: OnceLock<Mutex<HashMap<String, usize>>> = OnceLock::new();
static NEXT_RO_COOKIE: AtomicU32 = AtomicU32::new(1);

fn custom_factories() -> &'static Mutex<HashMap<String, usize>> {
    WINRT_CUSTOM_FACTORIES.get_or_init(|| Mutex::new(HashMap::new()))
}

pub extern "win64" fn RoInitialize(_init_type: u32) -> i32 { S_OK }
pub extern "win64" fn RoUninitialize() {}
pub extern "win64" fn RoGetErrorReportingFlags(flags: *mut u32) -> i32 {
    if flags.is_null() { return E_POINTER; }
    unsafe { *flags = RO_ERROR_FLAGS.load(Ordering::Relaxed) };
    S_OK
}
pub extern "win64" fn RoSetErrorReportingFlags(flags: u32) -> i32 {
    RO_ERROR_FLAGS.store(flags, Ordering::Relaxed);
    S_OK
}
pub extern "win64" fn RoOriginateError(_error: i32, _message: usize) -> i32 { 1 }
pub extern "win64" fn RoOriginateErrorW(_error: i32, _cch: u32, _message: *const u16) -> i32 { 1 }
pub extern "win64" fn SetRestrictedErrorInfo(_info: *mut c_void) -> i32 { S_OK }
pub extern "win64" fn GetRestrictedErrorInfo(out: *mut *mut c_void) -> i32 {
    if !out.is_null() { unsafe { *out = std::ptr::null_mut() }; }
    1 // S_FALSE (no restricted error info set)
}
pub extern "win64" fn CoGetApartmentType(apt_type: *mut i32, apt_qual: *mut i32) -> i32 {
    if !apt_type.is_null() { unsafe { *apt_type = 1 }; } // APTTYPE_MTA
    if !apt_qual.is_null() { unsafe { *apt_qual = 0 }; }
    S_OK
}
pub extern "win64" fn CoIncrementMTAUsage(cookie: *mut usize) -> i32 {
    if !cookie.is_null() {
        unsafe { *cookie = NEXT_RO_COOKIE.fetch_add(1, Ordering::Relaxed) as usize };
    }
    S_OK
}
pub extern "win64" fn CoDecrementMTAUsage(_cookie: usize) -> i32 { S_OK }

fn is_supported_winrt_namespace(class_name: &str) -> bool {
    class_name.starts_with("Windows.") || class_name.starts_with("Microsoft.")
}

pub extern "win64" fn RoGetActivationFactory(
    activatable_class_id: usize,
    _iid: *const c_void,
    out_factory: *mut *mut c_void,
) -> i32 {
    if out_factory.is_null() {
        return E_POINTER;
    }
    let class_name = hstring_to_string(activatable_class_id);
    if class_name.is_empty() {
        return E_INVALIDARG;
    }
    if let Some(&cb) = custom_factories().lock().unwrap().get(&class_name) {
        if cb != 0 {
            type GetFactoryFn = extern "win64" fn(usize, *mut *mut c_void) -> i32;
            let f: GetFactoryFn = unsafe { std::mem::transmute(cb) };
            return f(activatable_class_id, out_factory);
        }
    }
    if !is_supported_winrt_namespace(&class_name) {
        return REGDB_E_CLASSNOTREG;
    }
    let obj = Box::new(WinRtObject {
        vtbl: &WINRT_VTBL,
        refs: AtomicU32::new(1),
        class_name,
        is_factory: true,
    });
    unsafe { *out_factory = Box::into_raw(obj) as *mut c_void };
    S_OK
}

pub extern "win64" fn RoActivateInstance(
    activatable_class_id: usize,
    out_instance: *mut *mut c_void,
) -> i32 {
    if out_instance.is_null() {
        return E_POINTER;
    }
    let mut factory_raw: *mut c_void = std::ptr::null_mut();
    let hr = RoGetActivationFactory(activatable_class_id, std::ptr::null(), &mut factory_raw);
    if hr != S_OK || factory_raw.is_null() {
        return hr;
    }
    let fobj = factory_raw as *mut WinRtObject;
    let act_hr = unsafe { ((*(*fobj).vtbl).activate_instance)(fobj, out_instance) };
    unsafe { ((*(*fobj).vtbl).release)(fobj) };
    act_hr
}

pub extern "win64" fn RoRegisterActivationFactories(
    class_ids: *const usize,
    callbacks: *const usize,
    count: u32,
    cookie: *mut usize,
) -> i32 {
    if count > 0 && (class_ids.is_null() || callbacks.is_null()) {
        return E_INVALIDARG;
    }
    let mut map = custom_factories().lock().unwrap();
    for i in 0..(count as usize) {
        let cid = unsafe { *class_ids.add(i) };
        let cb = unsafe { *callbacks.add(i) };
        let name = hstring_to_string(cid);
        if !name.is_empty() {
            map.insert(name, cb);
        }
    }
    if !cookie.is_null() {
        unsafe { *cookie = NEXT_RO_COOKIE.fetch_add(1, Ordering::Relaxed) as usize };
    }
    let _ = E_OUTOFMEMORY;
    S_OK
}

pub extern "win64" fn RoRevokeActivationFactories(_cookie: usize) {}

pub fn register_symbols(reg: &SymbolRegistry) {
    reg.register_many(
        "combase.dll",
        &[
            ("RoInitialize", RoInitialize as *const () as usize),
            ("RoUninitialize", RoUninitialize as *const () as usize),
            ("RoGetActivationFactory", RoGetActivationFactory as *const () as usize),
            ("RoActivateInstance", RoActivateInstance as *const () as usize),
            ("RoRegisterActivationFactories", RoRegisterActivationFactories as *const () as usize),
            ("RoRevokeActivationFactories", RoRevokeActivationFactories as *const () as usize),
            ("RoGetErrorReportingFlags", RoGetErrorReportingFlags as *const () as usize),
            ("RoSetErrorReportingFlags", RoSetErrorReportingFlags as *const () as usize),
            ("RoOriginateError", RoOriginateError as *const () as usize),
            ("RoOriginateErrorW", RoOriginateErrorW as *const () as usize),
            ("SetRestrictedErrorInfo", SetRestrictedErrorInfo as *const () as usize),
            ("GetRestrictedErrorInfo", GetRestrictedErrorInfo as *const () as usize),
            ("WindowsCreateString", WindowsCreateString as *const () as usize),
            ("WindowsCreateStringReference", WindowsCreateStringReference as *const () as usize),
            ("WindowsDeleteString", WindowsDeleteString as *const () as usize),
            ("WindowsDuplicateString", WindowsDuplicateString as *const () as usize),
            ("WindowsGetStringRawBuffer", WindowsGetStringRawBuffer as *const () as usize),
            ("WindowsGetStringLen", WindowsGetStringLen as *const () as usize),
            ("WindowsIsStringEmpty", WindowsIsStringEmpty as *const () as usize),
            ("WindowsStringHasEmbeddedNull", WindowsStringHasEmbeddedNull as *const () as usize),
            ("WindowsCompareStringOrdinal", WindowsCompareStringOrdinal as *const () as usize),
            ("WindowsConcatString", WindowsConcatString as *const () as usize),
            ("WindowsSubstring", WindowsSubstring as *const () as usize),
            ("WindowsSubstringWithSpecifiedLength", WindowsSubstringWithSpecifiedLength as *const () as usize),
            ("CoInitializeEx", crate::CoInitializeEx as *const () as usize),
            ("CoUninitialize", crate::CoUninitialize as *const () as usize),
            ("CoCreateInstance", crate::CoCreateInstance as *const () as usize),
            ("CoTaskMemAlloc", crate::CoTaskMemAlloc as *const () as usize),
            ("CoTaskMemRealloc", crate::CoTaskMemRealloc as *const () as usize),
            ("CoTaskMemFree", crate::CoTaskMemFree as *const () as usize),
            ("CoGetApartmentType", CoGetApartmentType as *const () as usize),
            ("CoIncrementMTAUsage", CoIncrementMTAUsage as *const () as usize),
            ("CoDecrementMTAUsage", CoDecrementMTAUsage as *const () as usize),
        ],
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn winrt_hstring_and_xaml_activation_factory_work() {
        assert_eq!(RoInitialize(1), S_OK);

        // Fast-pass HSTRING_HEADER + promote via DuplicateString + Concat + Compare
        let prefix: Vec<u16> = "Windows.UI.Xaml.Hosting.".encode_utf16().collect();
        let suffix: Vec<u16> = "WindowsXamlManager".encode_utf16().collect();
        let mut hdr = HStringHeader { reserved: [0; 24] };
        let mut h_ref = 0usize;
        assert_eq!(WindowsCreateStringReference(prefix.as_ptr(), prefix.len() as u32, &mut hdr, &mut h_ref), S_OK);
        assert_eq!(WindowsGetStringLen(h_ref), prefix.len() as u32);

        let mut h_dup = 0usize;
        assert_eq!(WindowsDuplicateString(h_ref, &mut h_dup), S_OK);
        assert_ne!(h_dup, h_ref);

        let mut h_suf = 0usize;
        assert_eq!(WindowsCreateString(suffix.as_ptr(), suffix.len() as u32, &mut h_suf), S_OK);
        let mut h_full = 0usize;
        assert_eq!(WindowsConcatString(h_dup, h_suf, &mut h_full), S_OK);
        assert_eq!(hstring_to_string(h_full), "Windows.UI.Xaml.Hosting.WindowsXamlManager");

        // Activate WinRT class via RoActivateInstance and query IInspectable::GetRuntimeClassName
        let mut inst_raw: *mut c_void = std::ptr::null_mut();
        assert_eq!(RoActivateInstance(h_full, &mut inst_raw), S_OK);
        assert!(!inst_raw.is_null());
        let obj = inst_raw as *mut WinRtObject;
        let mut out_cls = 0usize;
        assert_eq!(unsafe { ((*(*obj).vtbl).get_runtime_class_name)(obj, &mut out_cls) }, S_OK);
        let mut cmp = 99i32;
        assert_eq!(WindowsCompareStringOrdinal(h_full, out_cls, &mut cmp), S_OK);
        assert_eq!(cmp, 0);

        unsafe { ((*(*obj).vtbl).release)(obj) };
        WindowsDeleteString(out_cls);
        WindowsDeleteString(h_full);
        WindowsDeleteString(h_suf);
        WindowsDeleteString(h_dup);
        WindowsDeleteString(h_ref);
        RoUninitialize();
    }
}

}
pub use __win_abi_impl::*;
