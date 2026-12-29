//! CoreSpotlight (`CSSearchableIndex`, `CSSearchableItem`, `CSSearchableItemAttributeSet`),
//! CoreLocation / MapKit (`CLLocation`, `CLPlacemark`, `CLGeocoder`, `MKMapItem`,
//! `_MKCoordinateRegionMakeWithDistance`), LinkPresentation (`LPLinkMetadata`,
//! `LPMetadataProvider`), and AuthenticationServices (`ASAuthorizationAppleIDProvider`,
//! `ASAuthorizationAppleIDCredential`, `ASAuthorizationSingleSignOnProvider`,
//! `ASAuthorizationSingleSignOnCredential`, `ASWebAuthenticationSessionWebBrowserSessionManager`).

use obuntu_abi_foundation::collections::{nsarray_from_vec, nsarray_to_vec};
use obuntu_abi_foundation::payload::{add_class_method, add_method, alloc_with_payload, define_class, get_class, payload_init_if_null, payload_ref};
use obuntu_abi_foundation::strings::nsstring_to_string;
use obuntu_abi_foundation::support::{send, Held};
use obuntu_abi_objc::blocks::{block_copy, block_release};
use obuntu_abi_objc::dispatch::objc_autorelease;
use obuntu_abi_objc::runtime::objc_alloc_init;
use std::collections::HashMap;
use std::ffi::{c_char, c_void};
use std::sync::{Mutex, OnceLock};

fn invoke_block(blk: *mut c_void, args: &[u64]) {
    if blk.is_null() { return; }
    let copy = block_copy(blk);
    let invoke = unsafe { *((copy as *const usize).add(2)) };
    if invoke >= 0x1000 {
        let mut all = Vec::with_capacity(args.len() + 1);
        all.push(copy as u64);
        all.extend_from_slice(args);
        obuntu_abi_darwin::guest_call::call_c(invoke, &all);
    }
    block_release(copy);
}

// --- CoreSpotlight ---

#[derive(Default)]
struct CsAttrState { title: Held, desc: Held, content_type: Held, keywords: Held, thumb: Held }
struct CsAttrPayload(Mutex<CsAttrState>);
impl Default for CsAttrPayload { fn default() -> Self { Self(Mutex::new(CsAttrState::default())) } }
fn csa_data(o: *mut c_void) -> Option<&'static CsAttrPayload> { unsafe { payload_init_if_null::<CsAttrPayload>(o) } }
extern "C-unwind" fn csa_init_type(o: *mut c_void, _: *const c_char, t: *mut c_void) -> *mut c_void {
    if let Some(p) = csa_data(o) { p.0.lock().unwrap().content_type = Held::new(t); }
    o
}
extern "C-unwind" fn csa_title(o: *mut c_void, _: *const c_char) -> *mut c_void { csa_data(o).map_or(std::ptr::null_mut(), |p| p.0.lock().unwrap().title.get()) }
extern "C-unwind" fn csa_set_title(o: *mut c_void, _: *const c_char, v: *mut c_void) { if let Some(p) = csa_data(o) { p.0.lock().unwrap().title = Held::new(v); } }
extern "C-unwind" fn csa_desc(o: *mut c_void, _: *const c_char) -> *mut c_void { csa_data(o).map_or(std::ptr::null_mut(), |p| p.0.lock().unwrap().desc.get()) }
extern "C-unwind" fn csa_set_desc(o: *mut c_void, _: *const c_char, v: *mut c_void) { if let Some(p) = csa_data(o) { p.0.lock().unwrap().desc = Held::new(v); } }
extern "C-unwind" fn csa_kw(o: *mut c_void, _: *const c_char) -> *mut c_void { csa_data(o).map_or(std::ptr::null_mut(), |p| p.0.lock().unwrap().keywords.get()) }
extern "C-unwind" fn csa_set_kw(o: *mut c_void, _: *const c_char, v: *mut c_void) { if let Some(p) = csa_data(o) { p.0.lock().unwrap().keywords = Held::new(v); } }
extern "C-unwind" fn csa_thumb(o: *mut c_void, _: *const c_char) -> *mut c_void { csa_data(o).map_or(std::ptr::null_mut(), |p| p.0.lock().unwrap().thumb.get()) }
extern "C-unwind" fn csa_set_thumb(o: *mut c_void, _: *const c_char, v: *mut c_void) { if let Some(p) = csa_data(o) { p.0.lock().unwrap().thumb = Held::new(v); } }

#[derive(Default)]
struct CsItemState { uid: Held, domain: Held, attrs: Held }
struct CsItemPayload(Mutex<CsItemState>);
impl Default for CsItemPayload { fn default() -> Self { Self(Mutex::new(CsItemState::default())) } }
fn csi_data(o: *mut c_void) -> Option<&'static CsItemPayload> { unsafe { payload_init_if_null::<CsItemPayload>(o) } }
extern "C-unwind" fn csi_init(o: *mut c_void, _: *const c_char, uid: *mut c_void, dom: *mut c_void, attrs: *mut c_void) -> *mut c_void {
    if let Some(p) = csi_data(o) {
        let mut g = p.0.lock().unwrap();
        g.uid = Held::new(uid); g.domain = Held::new(dom); g.attrs = Held::new(attrs);
    }
    o
}
extern "C-unwind" fn csi_uid(o: *mut c_void, _: *const c_char) -> *mut c_void { csi_data(o).map_or(std::ptr::null_mut(), |p| p.0.lock().unwrap().uid.get()) }
extern "C-unwind" fn csi_dom(o: *mut c_void, _: *const c_char) -> *mut c_void { csi_data(o).map_or(std::ptr::null_mut(), |p| p.0.lock().unwrap().domain.get()) }
extern "C-unwind" fn csi_attrs(o: *mut c_void, _: *const c_char) -> *mut c_void { csi_data(o).map_or(std::ptr::null_mut(), |p| p.0.lock().unwrap().attrs.get()) }

#[derive(Default)]
struct CsIdxPayload(Mutex<HashMap<String, Held>>);
fn csidx_data(o: *mut c_void) -> Option<&'static CsIdxPayload> { unsafe { payload_init_if_null::<CsIdxPayload>(o) } }
extern "C-unwind" fn csidx_default(_: *mut c_void, _: *const c_char) -> *mut c_void {
    static IDX: OnceLock<usize> = OnceLock::new();
    *IDX.get_or_init(|| objc_alloc_init(get_class("CSSearchableIndex")) as usize) as *mut c_void
}
extern "C-unwind" fn csidx_avail(_: *mut c_void, _: *const c_char) -> bool { true }
extern "C-unwind" fn csidx_index(o: *mut c_void, _: *const c_char, items: *mut c_void, completion: *mut c_void) {
    if let Some(p) = csidx_data(o) {
        let mut map = p.0.lock().unwrap();
        for item in nsarray_to_vec(items).unwrap_or_default() {
            let uid = nsstring_to_string(send(item, "uniqueIdentifier", &[])).unwrap_or_default();
            if !uid.is_empty() { map.insert(uid, Held::new(item)); }
        }
    }
    invoke_block(completion, &[0]);
}
extern "C-unwind" fn csidx_del_ids(o: *mut c_void, _: *const c_char, ids: *mut c_void, completion: *mut c_void) {
    if let Some(p) = csidx_data(o) {
        let mut map = p.0.lock().unwrap();
        for id in nsarray_to_vec(ids).unwrap_or_default() {
            if let Some(s) = nsstring_to_string(id) { map.remove(&s); }
        }
    }
    invoke_block(completion, &[0]);
}
extern "C-unwind" fn csidx_del_all(o: *mut c_void, _: *const c_char, completion: *mut c_void) {
    if let Some(p) = csidx_data(o) { p.0.lock().unwrap().clear(); }
    invoke_block(completion, &[0]);
}

// --- CoreLocation & MapKit ---

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct CLLocationCoordinate2D { pub latitude: f64, pub longitude: f64 }

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct MKCoordinateSpan { pub latitude_delta: f64, pub longitude_delta: f64 }

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct MKCoordinateRegion { pub center: CLLocationCoordinate2D, pub span: MKCoordinateSpan }

pub extern "C" fn mk_coordinate_region_make_with_distance(
    center: CLLocationCoordinate2D,
    lat_meters: f64,
    lon_meters: f64,
) -> MKCoordinateRegion {
    let lat_delta = lat_meters / 111_000.0;
    let cos_lat = center.latitude.to_radians().cos().abs().max(0.01);
    let lon_delta = lon_meters / (111_000.0 * cos_lat);
    MKCoordinateRegion { center, span: MKCoordinateSpan { latitude_delta: lat_delta, longitude_delta: lon_delta } }
}

#[derive(Clone, Copy, Default)]
struct LocationState { lat: f64, lon: f64, alt: f64 }
extern "C-unwind" fn loc_init_ll(_o: *mut c_void, _: *const c_char, lat: f64, lon: f64) -> *mut c_void {
    alloc_with_payload(get_class("CLLocation"), LocationState { lat, lon, alt: 0.0 })
}
extern "C-unwind" fn loc_coord(o: *mut c_void, _: *const c_char) -> CLLocationCoordinate2D {
    unsafe { payload_ref::<LocationState>(o) }.map_or(CLLocationCoordinate2D::default(), |s| CLLocationCoordinate2D { latitude: s.lat, longitude: s.lon })
}
extern "C-unwind" fn loc_alt(o: *mut c_void, _: *const c_char) -> f64 { unsafe { payload_ref::<LocationState>(o) }.map_or(0.0, |s| s.alt) }
extern "C-unwind" fn loc_dist(o: *mut c_void, _: *const c_char, other: *mut c_void) -> f64 {
    let Some(a) = (unsafe { payload_ref::<LocationState>(o) }) else { return 0.0 };
    let Some(b) = (unsafe { payload_ref::<LocationState>(other) }) else { return 0.0 };
    let r = 6_371_000.0f64;
    let dlat = (b.lat - a.lat).to_radians();
    let dlon = (b.lon - a.lon).to_radians();
    let h = (dlat * 0.5).sin().powi(2) + a.lat.to_radians().cos() * b.lat.to_radians().cos() * (dlon * 0.5).sin().powi(2);
    2.0 * r * h.sqrt().min(1.0).asin()
}
extern "C-unwind" fn geo_complete(_: *mut c_void, _: *const c_char, _arg: *mut c_void, completion: *mut c_void) {
    let empty = objc_autorelease(nsarray_from_vec(Vec::new()));
    invoke_block(completion, &[empty as u64, 0]);
}

// --- LinkPresentation ---

#[derive(Default)]
struct LpMetaState { url: Held, orig_url: Held, title: Held }
struct LpMetaPayload(Mutex<LpMetaState>);
impl Default for LpMetaPayload { fn default() -> Self { Self(Mutex::new(LpMetaState::default())) } }
fn lp_data(o: *mut c_void) -> Option<&'static LpMetaPayload> { unsafe { payload_init_if_null::<LpMetaPayload>(o) } }
extern "C-unwind" fn lp_url(o: *mut c_void, _: *const c_char) -> *mut c_void { lp_data(o).map_or(std::ptr::null_mut(), |p| p.0.lock().unwrap().url.get()) }
extern "C-unwind" fn lp_set_url(o: *mut c_void, _: *const c_char, v: *mut c_void) { if let Some(p) = lp_data(o) { p.0.lock().unwrap().url = Held::new(v); } }
extern "C-unwind" fn lp_orig(o: *mut c_void, _: *const c_char) -> *mut c_void { lp_data(o).map_or(std::ptr::null_mut(), |p| p.0.lock().unwrap().orig_url.get()) }
extern "C-unwind" fn lp_set_orig(o: *mut c_void, _: *const c_char, v: *mut c_void) { if let Some(p) = lp_data(o) { p.0.lock().unwrap().orig_url = Held::new(v); } }
extern "C-unwind" fn lp_title(o: *mut c_void, _: *const c_char) -> *mut c_void { lp_data(o).map_or(std::ptr::null_mut(), |p| p.0.lock().unwrap().title.get()) }
extern "C-unwind" fn lp_set_title(o: *mut c_void, _: *const c_char, v: *mut c_void) { if let Some(p) = lp_data(o) { p.0.lock().unwrap().title = Held::new(v); } }
extern "C-unwind" fn lp_start_fetch(_: *mut c_void, _: *const c_char, url: *mut c_void, completion: *mut c_void) {
    let m = objc_alloc_init(get_class("LPLinkMetadata"));
    if let Some(p) = lp_data(m) {
        let mut g = p.0.lock().unwrap();
        g.url = Held::new(url); g.orig_url = Held::new(url);
    }
    invoke_block(completion, &[m as u64, 0]);
}

// --- AuthenticationServices ---

extern "C-unwind" fn as_shared_mgr(_: *mut c_void, _: *const c_char) -> *mut c_void {
    static MGR: OnceLock<usize> = OnceLock::new();
    *MGR.get_or_init(|| objc_alloc_init(get_class("ASWebAuthenticationSessionWebBrowserSessionManager")) as usize) as *mut c_void
}
extern "C-unwind" fn as_can_sso(_: *mut c_void, _: *const c_char) -> bool { false }

pub fn register(syms: &mut HashMap<&'static str, usize>) {
    let ns_obj = get_class("NSObject");

    let csa = define_class::<CsAttrPayload>("CSSearchableItemAttributeSet", ns_obj);
    add_method(csa, "initWithContentType:", csa_init_type as *const c_void);
    add_method(csa, "initWithItemContentType:", csa_init_type as *const c_void);
    add_method(csa, "title", csa_title as *const c_void);
    add_method(csa, "setTitle:", csa_set_title as *const c_void);
    add_method(csa, "contentDescription", csa_desc as *const c_void);
    add_method(csa, "setContentDescription:", csa_set_desc as *const c_void);
    add_method(csa, "keywords", csa_kw as *const c_void);
    add_method(csa, "setKeywords:", csa_set_kw as *const c_void);
    add_method(csa, "thumbnailData", csa_thumb as *const c_void);
    add_method(csa, "setThumbnailData:", csa_set_thumb as *const c_void);

    let csi = define_class::<CsItemPayload>("CSSearchableItem", ns_obj);
    add_method(csi, "initWithUniqueIdentifier:domainIdentifier:attributeSet:", csi_init as *const c_void);
    add_method(csi, "uniqueIdentifier", csi_uid as *const c_void);
    add_method(csi, "domainIdentifier", csi_dom as *const c_void);
    add_method(csi, "attributeSet", csi_attrs as *const c_void);

    let csidx = define_class::<CsIdxPayload>("CSSearchableIndex", ns_obj);
    add_class_method(csidx, "defaultSearchableIndex", csidx_default as *const c_void);
    add_class_method(csidx, "isIndexingAvailable", csidx_avail as *const c_void);
    add_method(csidx, "indexSearchableItems:completionHandler:", csidx_index as *const c_void);
    add_method(csidx, "deleteSearchableItemsWithIdentifiers:completionHandler:", csidx_del_ids as *const c_void);
    add_method(csidx, "deleteAllSearchableItemsWithCompletionHandler:", csidx_del_all as *const c_void);

    let loc = define_class::<LocationState>("CLLocation", ns_obj);
    add_method(loc, "initWithLatitude:longitude:", loc_init_ll as *const c_void);
    add_method(loc, "coordinate", loc_coord as *const c_void);
    add_method(loc, "altitude", loc_alt as *const c_void);
    add_method(loc, "distanceFromLocation:", loc_dist as *const c_void);

    let _pm = define_class::<u8>("CLPlacemark", ns_obj);
    let geo = define_class::<u8>("CLGeocoder", ns_obj);
    add_method(geo, "reverseGeocodeLocation:completionHandler:", geo_complete as *const c_void);
    add_method(geo, "geocodeAddressString:completionHandler:", geo_complete as *const c_void);
    let _mk = define_class::<u8>("MKMapItem", ns_obj);

    let lpm = define_class::<LpMetaPayload>("LPLinkMetadata", ns_obj);
    add_method(lpm, "URL", lp_url as *const c_void);
    add_method(lpm, "setURL:", lp_set_url as *const c_void);
    add_method(lpm, "originalURL", lp_orig as *const c_void);
    add_method(lpm, "setOriginalURL:", lp_set_orig as *const c_void);
    add_method(lpm, "title", lp_title as *const c_void);
    add_method(lpm, "setTitle:", lp_set_title as *const c_void);

    let lpp = define_class::<u8>("LPMetadataProvider", ns_obj);
    add_method(lpp, "startFetchingMetadataForURL:completionHandler:", lp_start_fetch as *const c_void);

    let _as1 = define_class::<u8>("ASAuthorizationAppleIDProvider", ns_obj);
    let _as2 = define_class::<u8>("ASAuthorizationAppleIDCredential", ns_obj);
    let sso = define_class::<u8>("ASAuthorizationSingleSignOnProvider", ns_obj);
    add_method(sso, "canPerformAuthorization", as_can_sso as *const c_void);
    let _as4 = define_class::<u8>("ASAuthorizationSingleSignOnCredential", ns_obj);
    let mgr = define_class::<u8>("ASWebAuthenticationSessionWebBrowserSessionManager", ns_obj);
    add_class_method(mgr, "sharedManager", as_shared_mgr as *const c_void);

    crate::publish(
        syms,
        &[
            "CSSearchableItemAttributeSet",
            "CSSearchableItem",
            "CSSearchableIndex",
            "CLLocation",
            "CLPlacemark",
            "CLGeocoder",
            "MKMapItem",
            "LPLinkMetadata",
            "LPMetadataProvider",
            "ASAuthorizationAppleIDProvider",
            "ASAuthorizationAppleIDCredential",
            "ASAuthorizationSingleSignOnProvider",
            "ASAuthorizationSingleSignOnCredential",
            "ASWebAuthenticationSessionWebBrowserSessionManager",
        ],
    );
    syms.insert("_MKCoordinateRegionMakeWithDistance", mk_coordinate_region_make_with_distance as *const () as usize);
}
