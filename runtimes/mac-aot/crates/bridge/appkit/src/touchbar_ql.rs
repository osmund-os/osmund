//! TouchBar, Scrubber, QuickLook Thumbnailing/Preview, `_NSThemeWidget`, and
//! `NSWritingToolsCoordinator` AppKit / QuickLook classes & C functions.

use obuntu_abi_foundation::collections::nsarray_from_vec;
use obuntu_abi_foundation::payload::{add_class_method, add_method, alloc_with_payload, define_class, get_class, payload_init_if_null};
use obuntu_abi_foundation::support::Held;
use obuntu_abi_objc::dispatch::objc_autorelease;
use obuntu_abi_objc::runtime::{objc_alloc_init, object_getClass};
use obuntu_bridge_cg::CGSize;
use std::collections::HashMap;
use std::ffi::{c_char, c_void};
use std::sync::{Mutex, OnceLock};

// --- NSTouchBarItem & subclasses ---

#[derive(Default)]
struct TbItemState {
    identifier: Held,
    view: Held,
    view_controller: Held,
    customization_label: Held,
    visibility_priority: f32,
    group_touch_bar: Held,
    collapsed_rep: Held,
    collapsed_img: Held,
    collapsed_label: Held,
    popover_bar: Held,
    press_hold_bar: Held,
    shows_close: bool,
    delegate: Held,
    candidates: Held,
}
struct TbItemPayload(Mutex<TbItemState>);
impl Default for TbItemPayload { fn default() -> Self { Self(Mutex::new(TbItemState { shows_close: true, ..Default::default() })) } }
fn tb_data(o: *mut c_void) -> Option<&'static TbItemPayload> { unsafe { payload_init_if_null::<TbItemPayload>(o) } }

extern "C-unwind" fn tb_init_id(o: *mut c_void, _: *const c_char, ident: *mut c_void) -> *mut c_void {
    if let Some(p) = tb_data(o) { p.0.lock().unwrap().identifier = Held::new(ident); }
    o
}
extern "C-unwind" fn tb_id(o: *mut c_void, _: *const c_char) -> *mut c_void { tb_data(o).map_or(std::ptr::null_mut(), |p| p.0.lock().unwrap().identifier.get()) }
extern "C-unwind" fn tb_view(o: *mut c_void, _: *const c_char) -> *mut c_void { tb_data(o).map_or(std::ptr::null_mut(), |p| p.0.lock().unwrap().view.get()) }
extern "C-unwind" fn tb_set_view(o: *mut c_void, _: *const c_char, v: *mut c_void) { if let Some(p) = tb_data(o) { p.0.lock().unwrap().view = Held::new(v); } }
extern "C-unwind" fn tb_vc(o: *mut c_void, _: *const c_char) -> *mut c_void { tb_data(o).map_or(std::ptr::null_mut(), |p| p.0.lock().unwrap().view_controller.get()) }
extern "C-unwind" fn tb_set_vc(o: *mut c_void, _: *const c_char, v: *mut c_void) { if let Some(p) = tb_data(o) { p.0.lock().unwrap().view_controller = Held::new(v); } }
extern "C-unwind" fn tb_label(o: *mut c_void, _: *const c_char) -> *mut c_void { tb_data(o).map_or(std::ptr::null_mut(), |p| p.0.lock().unwrap().customization_label.get()) }
extern "C-unwind" fn tb_set_label(o: *mut c_void, _: *const c_char, v: *mut c_void) { if let Some(p) = tb_data(o) { p.0.lock().unwrap().customization_label = Held::new(v); } }
extern "C-unwind" fn tb_prio(o: *mut c_void, _: *const c_char) -> f32 { tb_data(o).map_or(0.0, |p| p.0.lock().unwrap().visibility_priority) }
extern "C-unwind" fn tb_set_prio(o: *mut c_void, _: *const c_char, v: f32) { if let Some(p) = tb_data(o) { p.0.lock().unwrap().visibility_priority = v; } }
extern "C-unwind" fn tb_group_bar(o: *mut c_void, _: *const c_char) -> *mut c_void { tb_data(o).map_or(std::ptr::null_mut(), |p| p.0.lock().unwrap().group_touch_bar.get()) }
extern "C-unwind" fn tb_set_group_bar(o: *mut c_void, _: *const c_char, v: *mut c_void) { if let Some(p) = tb_data(o) { p.0.lock().unwrap().group_touch_bar = Held::new(v); } }
extern "C-unwind" fn tb_group_with_items(_: *mut c_void, _: *const c_char, ident: *mut c_void, _items: *mut c_void) -> *mut c_void {
    let obj = objc_alloc_init(get_class("NSGroupTouchBarItem"));
    if let Some(p) = tb_data(obj) { p.0.lock().unwrap().identifier = Held::new(ident); }
    objc_autorelease(obj)
}
extern "C-unwind" fn tb_coll_rep(o: *mut c_void, _: *const c_char) -> *mut c_void { tb_data(o).map_or(std::ptr::null_mut(), |p| p.0.lock().unwrap().collapsed_rep.get()) }
extern "C-unwind" fn tb_set_coll_rep(o: *mut c_void, _: *const c_char, v: *mut c_void) { if let Some(p) = tb_data(o) { p.0.lock().unwrap().collapsed_rep = Held::new(v); } }
extern "C-unwind" fn tb_coll_img(o: *mut c_void, _: *const c_char) -> *mut c_void { tb_data(o).map_or(std::ptr::null_mut(), |p| p.0.lock().unwrap().collapsed_img.get()) }
extern "C-unwind" fn tb_set_coll_img(o: *mut c_void, _: *const c_char, v: *mut c_void) { if let Some(p) = tb_data(o) { p.0.lock().unwrap().collapsed_img = Held::new(v); } }
extern "C-unwind" fn tb_coll_lbl(o: *mut c_void, _: *const c_char) -> *mut c_void { tb_data(o).map_or(std::ptr::null_mut(), |p| p.0.lock().unwrap().collapsed_label.get()) }
extern "C-unwind" fn tb_set_coll_lbl(o: *mut c_void, _: *const c_char, v: *mut c_void) { if let Some(p) = tb_data(o) { p.0.lock().unwrap().collapsed_label = Held::new(v); } }
extern "C-unwind" fn tb_pop_bar(o: *mut c_void, _: *const c_char) -> *mut c_void { tb_data(o).map_or(std::ptr::null_mut(), |p| p.0.lock().unwrap().popover_bar.get()) }
extern "C-unwind" fn tb_set_pop_bar(o: *mut c_void, _: *const c_char, v: *mut c_void) { if let Some(p) = tb_data(o) { p.0.lock().unwrap().popover_bar = Held::new(v); } }
extern "C-unwind" fn tb_ph_bar(o: *mut c_void, _: *const c_char) -> *mut c_void { tb_data(o).map_or(std::ptr::null_mut(), |p| p.0.lock().unwrap().press_hold_bar.get()) }
extern "C-unwind" fn tb_set_ph_bar(o: *mut c_void, _: *const c_char, v: *mut c_void) { if let Some(p) = tb_data(o) { p.0.lock().unwrap().press_hold_bar = Held::new(v); } }
extern "C-unwind" fn tb_shows_close(o: *mut c_void, _: *const c_char) -> bool { tb_data(o).is_some_and(|p| p.0.lock().unwrap().shows_close) }
extern "C-unwind" fn tb_set_shows_close(o: *mut c_void, _: *const c_char, v: bool) { if let Some(p) = tb_data(o) { p.0.lock().unwrap().shows_close = v; } }
extern "C-unwind" fn tb_del(o: *mut c_void, _: *const c_char) -> *mut c_void { tb_data(o).map_or(std::ptr::null_mut(), |p| p.0.lock().unwrap().delegate.get()) }
extern "C-unwind" fn tb_set_del(o: *mut c_void, _: *const c_char, v: *mut c_void) { if let Some(p) = tb_data(o) { p.0.lock().unwrap().delegate = Held::new(v); } }
extern "C-unwind" fn tb_cands(o: *mut c_void, _: *const c_char) -> *mut c_void {
    let cur = tb_data(o).map_or(std::ptr::null_mut(), |p| p.0.lock().unwrap().candidates.get());
    if cur.is_null() { objc_autorelease(nsarray_from_vec(Vec::new())) } else { cur }
}
extern "C-unwind" fn tb_set_cands(o: *mut c_void, _: *const c_char, v: *mut c_void, _sel: *mut c_void, _in: *mut c_void) {
    if let Some(p) = tb_data(o) { p.0.lock().unwrap().candidates = Held::new(v); }
}

// --- NSScrubber ---

#[derive(Default)]
struct ScrubberState { ds: Held, del: Held, selected: isize, mode: isize, overlay_style: Held, bg_style: Held }
struct ScrubberPayload(Mutex<ScrubberState>);
impl Default for ScrubberPayload { fn default() -> Self { Self(Mutex::new(ScrubberState { selected: -1, ..Default::default() })) } }
fn sc_data(o: *mut c_void) -> Option<&'static ScrubberPayload> { unsafe { payload_init_if_null::<ScrubberPayload>(o) } }

extern "C-unwind" fn sc_ds(o: *mut c_void, _: *const c_char) -> *mut c_void { sc_data(o).map_or(std::ptr::null_mut(), |p| p.0.lock().unwrap().ds.get()) }
extern "C-unwind" fn sc_set_ds(o: *mut c_void, _: *const c_char, v: *mut c_void) { if let Some(p) = sc_data(o) { p.0.lock().unwrap().ds = Held::new(v); } }
extern "C-unwind" fn sc_del(o: *mut c_void, _: *const c_char) -> *mut c_void { sc_data(o).map_or(std::ptr::null_mut(), |p| p.0.lock().unwrap().del.get()) }
extern "C-unwind" fn sc_set_del(o: *mut c_void, _: *const c_char, v: *mut c_void) { if let Some(p) = sc_data(o) { p.0.lock().unwrap().del = Held::new(v); } }
extern "C-unwind" fn sc_sel(o: *mut c_void, _: *const c_char) -> isize { sc_data(o).map_or(-1, |p| p.0.lock().unwrap().selected) }
extern "C-unwind" fn sc_set_sel(o: *mut c_void, _: *const c_char, v: isize) { if let Some(p) = sc_data(o) { p.0.lock().unwrap().selected = v; } }
extern "C-unwind" fn sc_mode(o: *mut c_void, _: *const c_char) -> isize { sc_data(o).map_or(0, |p| p.0.lock().unwrap().mode) }
extern "C-unwind" fn sc_set_mode(o: *mut c_void, _: *const c_char, v: isize) { if let Some(p) = sc_data(o) { p.0.lock().unwrap().mode = v; } }
extern "C-unwind" fn sc_ov(o: *mut c_void, _: *const c_char) -> *mut c_void { sc_data(o).map_or(std::ptr::null_mut(), |p| p.0.lock().unwrap().overlay_style.get()) }
extern "C-unwind" fn sc_set_ov(o: *mut c_void, _: *const c_char, v: *mut c_void) { if let Some(p) = sc_data(o) { p.0.lock().unwrap().overlay_style = Held::new(v); } }
extern "C-unwind" fn sc_bg(o: *mut c_void, _: *const c_char) -> *mut c_void { sc_data(o).map_or(std::ptr::null_mut(), |p| p.0.lock().unwrap().bg_style.get()) }
extern "C-unwind" fn sc_set_bg(o: *mut c_void, _: *const c_char, v: *mut c_void) { if let Some(p) = sc_data(o) { p.0.lock().unwrap().bg_style = Held::new(v); } }
extern "C-unwind" fn sc_style_singleton(_: *mut c_void, _: *const c_char) -> *mut c_void {
    static STYLE: OnceLock<usize> = OnceLock::new();
    *STYLE.get_or_init(|| objc_alloc_init(get_class("NSScrubberSelectionStyle")) as usize) as *mut c_void
}
extern "C-unwind" fn sc_noop(_: *mut c_void, _: *const c_char) {}
extern "C-unwind" fn sc_noop2(_: *mut c_void, _: *const c_char, _: *mut c_void, _: *mut c_void) {}

// --- QuickLook Thumbnailing & Preview ---

#[derive(Default)]
struct QlThumbReqState { url: Held, size: CGSize, scale: f64, rep_types: usize }
struct QlThumbReqPayload(Mutex<QlThumbReqState>);
impl Default for QlThumbReqPayload { fn default() -> Self { Self(Mutex::new(QlThumbReqState { scale: 1.0, ..Default::default() })) } }
fn qtr_data(o: *mut c_void) -> Option<&'static QlThumbReqPayload> { unsafe { payload_init_if_null::<QlThumbReqPayload>(o) } }

extern "C-unwind" fn qtr_init(o: *mut c_void, _: *const c_char, url: *mut c_void, size: CGSize, scale: f64, rep: usize) -> *mut c_void {
    if let Some(p) = qtr_data(o) {
        let mut g = p.0.lock().unwrap();
        g.url = Held::new(url);
        g.size = size;
        g.scale = scale;
        g.rep_types = rep;
    }
    o
}
extern "C-unwind" fn qtr_url(o: *mut c_void, _: *const c_char) -> *mut c_void { qtr_data(o).map_or(std::ptr::null_mut(), |p| p.0.lock().unwrap().url.get()) }
extern "C-unwind" fn qtr_size(o: *mut c_void, _: *const c_char) -> CGSize { qtr_data(o).map_or(CGSize::default(), |p| p.0.lock().unwrap().size) }
extern "C-unwind" fn qtr_scale(o: *mut c_void, _: *const c_char) -> f64 { qtr_data(o).map_or(1.0, |p| p.0.lock().unwrap().scale) }

#[derive(Default)]
struct QlReplyState { size: CGSize, url: Held }
struct QlReplyPayload(Mutex<QlReplyState>);
impl Default for QlReplyPayload { fn default() -> Self { Self(Mutex::new(QlReplyState::default())) } }
fn qlr_data(o: *mut c_void) -> Option<&'static QlReplyPayload> { unsafe { payload_init_if_null::<QlReplyPayload>(o) } }
extern "C-unwind" fn qlr_with_size(_: *mut c_void, _: *const c_char, size: CGSize, _blk: *mut c_void) -> *mut c_void {
    objc_autorelease(alloc_with_payload(get_class("QLThumbnailReply"), QlReplyPayload(Mutex::new(QlReplyState { size, url: Held::default() }))))
}
extern "C-unwind" fn qlr_with_url(_: *mut c_void, _: *const c_char, url: *mut c_void) -> *mut c_void {
    objc_autorelease(alloc_with_payload(get_class("QLThumbnailReply"), QlReplyPayload(Mutex::new(QlReplyState { size: CGSize::default(), url: Held::new(url) }))))
}
extern "C-unwind" fn qlr_size(o: *mut c_void, _: *const c_char) -> CGSize { qlr_data(o).map_or(CGSize::default(), |p| p.0.lock().unwrap().size) }
extern "C-unwind" fn qlr_url(o: *mut c_void, _: *const c_char) -> *mut c_void { qlr_data(o).map_or(std::ptr::null_mut(), |p| p.0.lock().unwrap().url.get()) }
extern "C-unwind" fn qlg_shared(_: *mut c_void, _: *const c_char) -> *mut c_void {
    static GEN: OnceLock<usize> = OnceLock::new();
    *GEN.get_or_init(|| objc_alloc_init(get_class("QLThumbnailGenerator")) as usize) as *mut c_void
}
extern "C-unwind" fn qlg_gen(_: *mut c_void, _: *const c_char, _req: *mut c_void, completion: *mut c_void) {
    if !completion.is_null() {
        let blk = obuntu_abi_objc::blocks::block_copy(completion);
        let invoke = unsafe { *((blk as *const usize).add(2)) };
        if invoke >= 0x1000 {
            obuntu_abi_darwin::guest_call::call_c(invoke, &[blk as u64, 0, 0]);
        }
        obuntu_abi_objc::blocks::block_release(blk);
    }
}

pub extern "C" fn ql_preview_is_cancelled(_req: *const c_void) -> u8 { 0 }
pub extern "C" fn ql_preview_set_data(_req: *mut c_void, _data: *const c_void, _uti: *const c_void, _props: *const c_void) {}
pub extern "C" fn ql_preview_set_url(_req: *mut c_void, _url: *const c_void, _uti: *const c_void, _props: *const c_void) {}
pub extern "C" fn ql_thumb_is_cancelled(_req: *const c_void) -> u8 { 0 }
pub extern "C" fn ql_thumb_set_url(_req: *mut c_void, _url: *const c_void, _props: *const c_void) {}

// --- NSWritingToolsCoordinator ---

#[derive(Default)]
struct WtState { del: Held, behavior: isize }
struct WtPayload(Mutex<WtState>);
impl Default for WtPayload { fn default() -> Self { Self(Mutex::new(WtState::default())) } }
fn wt_data(o: *mut c_void) -> Option<&'static WtPayload> { unsafe { payload_init_if_null::<WtPayload>(o) } }
extern "C-unwind" fn wt_init_del(o: *mut c_void, _: *const c_char, del: *mut c_void) -> *mut c_void {
    if let Some(p) = wt_data(o) { p.0.lock().unwrap().del = Held::new(del); }
    o
}
extern "C-unwind" fn wt_del(o: *mut c_void, _: *const c_char) -> *mut c_void { wt_data(o).map_or(std::ptr::null_mut(), |p| p.0.lock().unwrap().del.get()) }
extern "C-unwind" fn wt_set_del(o: *mut c_void, _: *const c_char, v: *mut c_void) { if let Some(p) = wt_data(o) { p.0.lock().unwrap().del = Held::new(v); } }
extern "C-unwind" fn wt_avail(_: *mut c_void, _: *const c_char) -> bool { false }
extern "C-unwind" fn wt_beh(o: *mut c_void, _: *const c_char) -> isize { wt_data(o).map_or(0, |p| p.0.lock().unwrap().behavior) }
extern "C-unwind" fn wt_set_beh(o: *mut c_void, _: *const c_char, v: isize) { if let Some(p) = wt_data(o) { p.0.lock().unwrap().behavior = v; } }

pub fn register_classes() {
    let ns_obj = get_class("NSObject");
    let ns_view = get_class("NSView");
    let ns_btn = get_class("NSButton");

    let tbi = define_class::<TbItemPayload>("NSTouchBarItem", ns_obj);
    add_method(tbi, "initWithIdentifier:", tb_init_id as *const c_void);
    add_method(tbi, "identifier", tb_id as *const c_void);
    add_method(tbi, "view", tb_view as *const c_void);
    add_method(tbi, "viewController", tb_vc as *const c_void);
    add_method(tbi, "customizationLabel", tb_label as *const c_void);
    add_method(tbi, "visibilityPriority", tb_prio as *const c_void);
    add_method(tbi, "setVisibilityPriority:", tb_set_prio as *const c_void);

    let ctbi = define_class::<TbItemPayload>("NSCustomTouchBarItem", tbi);
    add_method(ctbi, "setView:", tb_set_view as *const c_void);
    add_method(ctbi, "setViewController:", tb_set_vc as *const c_void);
    add_method(ctbi, "setCustomizationLabel:", tb_set_label as *const c_void);

    let gtbi = define_class::<TbItemPayload>("NSGroupTouchBarItem", tbi);
    add_class_method(gtbi, "groupItemWithIdentifier:items:", tb_group_with_items as *const c_void);
    add_method(gtbi, "groupTouchBar", tb_group_bar as *const c_void);
    add_method(gtbi, "setGroupTouchBar:", tb_set_group_bar as *const c_void);
    add_method(gtbi, "setCustomizationLabel:", tb_set_label as *const c_void);

    let ptbi = define_class::<TbItemPayload>("NSPopoverTouchBarItem", tbi);
    add_method(ptbi, "collapsedRepresentation", tb_coll_rep as *const c_void);
    add_method(ptbi, "setCollapsedRepresentation:", tb_set_coll_rep as *const c_void);
    add_method(ptbi, "collapsedRepresentationImage", tb_coll_img as *const c_void);
    add_method(ptbi, "setCollapsedRepresentationImage:", tb_set_coll_img as *const c_void);
    add_method(ptbi, "collapsedRepresentationLabel", tb_coll_lbl as *const c_void);
    add_method(ptbi, "setCollapsedRepresentationLabel:", tb_set_coll_lbl as *const c_void);
    add_method(ptbi, "popoverTouchBar", tb_pop_bar as *const c_void);
    add_method(ptbi, "setPopoverTouchBar:", tb_set_pop_bar as *const c_void);
    add_method(ptbi, "pressAndHoldTouchBar", tb_ph_bar as *const c_void);
    add_method(ptbi, "setPressAndHoldTouchBar:", tb_set_ph_bar as *const c_void);
    add_method(ptbi, "showsCloseButton", tb_shows_close as *const c_void);
    add_method(ptbi, "setShowsCloseButton:", tb_set_shows_close as *const c_void);
    add_method(ptbi, "setCustomizationLabel:", tb_set_label as *const c_void);

    let cltbi = define_class::<TbItemPayload>("NSCandidateListTouchBarItem", tbi);
    add_method(cltbi, "delegate", tb_del as *const c_void);
    add_method(cltbi, "setDelegate:", tb_set_del as *const c_void);
    add_method(cltbi, "candidates", tb_cands as *const c_void);
    add_method(cltbi, "setCandidates:forSelectedRange:inString:", tb_set_cands as *const c_void);

    let sc = define_class::<ScrubberPayload>("NSScrubber", ns_view);
    add_method(sc, "dataSource", sc_ds as *const c_void);
    add_method(sc, "setDataSource:", sc_set_ds as *const c_void);
    add_method(sc, "delegate", sc_del as *const c_void);
    add_method(sc, "setDelegate:", sc_set_del as *const c_void);
    add_method(sc, "selectedIndex", sc_sel as *const c_void);
    add_method(sc, "setSelectedIndex:", sc_set_sel as *const c_void);
    add_method(sc, "mode", sc_mode as *const c_void);
    add_method(sc, "setMode:", sc_set_mode as *const c_void);
    add_method(sc, "selectionOverlayStyle", sc_ov as *const c_void);
    add_method(sc, "setSelectionOverlayStyle:", sc_set_ov as *const c_void);
    add_method(sc, "selectionBackgroundStyle", sc_bg as *const c_void);
    add_method(sc, "setSelectionBackgroundStyle:", sc_set_bg as *const c_void);
    add_method(sc, "reloadData", sc_noop as *const c_void);
    add_method(sc, "registerClass:forItemIdentifier:", sc_noop2 as *const c_void);

    let sciv = define_class::<u8>("NSScrubberItemView", ns_view);
    let _scimg = define_class::<u8>("NSScrubberImageItemView", sciv);
    let scst = define_class::<u8>("NSScrubberSelectionStyle", ns_obj);
    add_class_method(scst, "outlineOverlayStyle", sc_style_singleton as *const c_void);
    add_class_method(scst, "roundedBackgroundStyle", sc_style_singleton as *const c_void);

    let _qtp = define_class::<u8>("QLThumbnailProvider", ns_obj);
    let qtr = define_class::<QlReplyPayload>("QLThumbnailReply", ns_obj);
    add_class_method(qtr, "replyWithContextSize:drawingBlock:", qlr_with_size as *const c_void);
    add_class_method(qtr, "replyWithContextSize:currentContextDrawingBlock:", qlr_with_size as *const c_void);
    add_class_method(qtr, "replyWithImageFileURL:", qlr_with_url as *const c_void);
    add_method(qtr, "contextSize", qlr_size as *const c_void);
    add_method(qtr, "imageFileURL", qlr_url as *const c_void);
    let qreq = define_class::<QlThumbReqPayload>("QLThumbnailGenerationRequest", ns_obj);
    add_method(qreq, "initWithFileAtURL:size:scale:representationTypes:", qtr_init as *const c_void);
    add_method(qreq, "fileURL", qtr_url as *const c_void);
    add_method(qreq, "size", qtr_size as *const c_void);
    add_method(qreq, "scale", qtr_scale as *const c_void);
    let qgen = define_class::<u8>("QLThumbnailGenerator", ns_obj);
    add_class_method(qgen, "sharedGenerator", qlg_shared as *const c_void);
    add_method(qgen, "generateBestRepresentationForRequest:completionHandler:", qlg_gen as *const c_void);
    add_method(qgen, "generateRepresentationsForRequest:updateHandler:", qlg_gen as *const c_void);

    let _tw = define_class::<u8>("_NSThemeWidget", if ns_btn.is_null() { ns_view } else { ns_btn });
    let wt = define_class::<WtPayload>("NSWritingToolsCoordinator", ns_obj);
    add_class_method(wt, "isWritingToolsAvailable", wt_avail as *const c_void);
    add_method(wt, "initWithDelegate:", wt_init_del as *const c_void);
    add_method(wt, "delegate", wt_del as *const c_void);
    add_method(wt, "setDelegate:", wt_set_del as *const c_void);
    add_method(wt, "preferredBehavior", wt_beh as *const c_void);
    add_method(wt, "setPreferredBehavior:", wt_set_beh as *const c_void);
}

pub fn register_symbols(syms: &mut HashMap<&'static str, usize>) {
    for name in [
        "NSTouchBarItem",
        "NSCustomTouchBarItem",
        "NSGroupTouchBarItem",
        "NSPopoverTouchBarItem",
        "NSCandidateListTouchBarItem",
        "NSScrubber",
        "NSScrubberItemView",
        "NSScrubberImageItemView",
        "NSScrubberSelectionStyle",
        "QLThumbnailProvider",
        "QLThumbnailReply",
        "QLThumbnailGenerationRequest",
        "QLThumbnailGenerator",
        "_NSThemeWidget",
        "NSWritingToolsCoordinator",
    ] {
        let cls = get_class(name);
        if !cls.is_null() {
            let meta = object_getClass(cls as *const c_void);
            syms.insert(Box::leak(format!("_OBJC_CLASS_$_{name}").into_boxed_str()), cls as usize);
            syms.insert(Box::leak(format!("_OBJC_METACLASS_$_{name}").into_boxed_str()), meta as usize);
        }
    }
    for (name, addr) in [
        ("_QLPreviewRequestIsCancelled", ql_preview_is_cancelled as *const () as usize),
        ("_QLPreviewRequestSetDataRepresentation", ql_preview_set_data as *const () as usize),
        ("_QLPreviewRequestSetURLRepresentation", ql_preview_set_url as *const () as usize),
        ("_QLThumbnailRequestIsCancelled", ql_thumb_is_cancelled as *const () as usize),
        ("_QLThumbnailRequestSetThumbnailWithURLRepresentation", ql_thumb_set_url as *const () as usize),
    ] {
        syms.insert(name, addr);
    }
}
