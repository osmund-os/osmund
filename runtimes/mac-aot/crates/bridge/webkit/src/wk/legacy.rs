//! Legacy WebKit (`WebView`, `WebFrame`, `WebPreferences`) and `WKContentRuleListStore` /
//! `WKContentRuleList` support.

use super::{call_block, keep_block, post_main, Obj};
use crate::objc::*;
use obuntu_abi_foundation::collections::nsarray_from_vec;
use obuntu_abi_foundation::payload::{add_class_method, add_method, alloc_with_payload, define_class, get_class, payload_init_if_null, pin_immortal};
use obuntu_abi_foundation::strings::nsstring_from_str;
use obuntu_abi_foundation::support::Held;
use obuntu_bridge_cg::CGRect;
use std::collections::HashMap;
use std::ffi::{c_char, c_void};
use std::sync::{Mutex, OnceLock};

// --- WKContentRuleList & WKContentRuleListStore ---

#[derive(Default)]
struct RuleListPayload {
    identifier: Mutex<String>,
    _rules_json: Mutex<String>,
}

fn rl_data(o: Id) -> Option<&'static RuleListPayload> {
    unsafe { payload_init_if_null::<RuleListPayload>(o) }
}

extern "C-unwind" fn rl_identifier(this: Id, _: *const c_char) -> Id {
    let id = rl_data(this).map(|p| p.identifier.lock().unwrap().clone()).unwrap_or_default();
    auto(nsstring_from_str(&id))
}

#[derive(Default)]
struct RuleStorePayload {
    lists: Mutex<HashMap<String, String>>,
}

fn rs_data(o: Id) -> Option<&'static RuleStorePayload> {
    unsafe { payload_init_if_null::<RuleStorePayload>(o) }
}

fn default_rule_store() -> Id {
    static STORE: OnceLock<usize> = OnceLock::new();
    *STORE.get_or_init(|| {
        let obj = alloc_with_payload(get_class("WKContentRuleListStore"), RuleStorePayload::default());
        pin_immortal(obj);
        obj as usize
    }) as Id
}

extern "C-unwind" fn rs_default(_: Id, _: *const c_char) -> Id {
    default_rule_store()
}

extern "C-unwind" fn rs_store_with_url(_: Id, _: *const c_char, _url: Id) -> Id {
    auto(alloc_with_payload(get_class("WKContentRuleListStore"), RuleStorePayload::default()))
}

extern "C-unwind" fn rs_compile(this: Id, _: *const c_char, ident: Id, encoded: Id, completion: Id) {
    let key = text(ident);
    let json = text(encoded);
    if let Some(p) = rs_data(this) {
        p.lists.lock().unwrap().insert(key.clone(), json.clone());
    }
    let list_obj = alloc_with_payload(
        get_class("WKContentRuleList"),
        RuleListPayload { identifier: Mutex::new(key), _rules_json: Mutex::new(json) },
    );
    let blk = Obj(keep_block(completion));
    let obj_w = Obj(list_obj);
    post_main(move || {
        let o = obj_w;
        call_block(blk, &[o.0 as u64, 0]);
    });
}

extern "C-unwind" fn rs_lookup(this: Id, _: *const c_char, ident: Id, completion: Id) {
    let key = text(ident);
    let found = rs_data(this).and_then(|p| p.lists.lock().unwrap().get(&key).cloned());
    let list_obj = found.map(|json| {
        alloc_with_payload(
            get_class("WKContentRuleList"),
            RuleListPayload { identifier: Mutex::new(key), _rules_json: Mutex::new(json) },
        )
    });
    let blk = Obj(keep_block(completion));
    let ptr = list_obj.unwrap_or(NIL) as usize;
    post_main(move || {
        call_block(blk, &[ptr as u64, 0]);
    });
}

extern "C-unwind" fn rs_remove(this: Id, _: *const c_char, ident: Id, completion: Id) {
    let key = text(ident);
    if let Some(p) = rs_data(this) {
        p.lists.lock().unwrap().remove(&key);
    }
    let blk = Obj(keep_block(completion));
    post_main(move || {
        call_block(blk, &[0]);
    });
}

extern "C-unwind" fn rs_available(this: Id, _: *const c_char, completion: Id) {
    let keys: Vec<Id> = rs_data(this)
        .map(|p| p.lists.lock().unwrap().keys().map(|k| nsstring_from_str(k)).collect())
        .unwrap_or_default();
    let arr = nsarray_from_vec(keys);
    let blk = Obj(keep_block(completion));
    let arr_w = Obj(arr);
    post_main(move || {
        let a = arr_w;
        call_block(blk, &[a.0 as u64]);
    });
}

// --- Legacy WebPreferences ---

struct WebPrefsState {
    identifier: Held,
    standard_font: Held,
    fixed_font: Held,
    default_font_size: i32,
    default_fixed_font_size: i32,
    js_enabled: bool,
    plugins_enabled: bool,
    java_enabled: bool,
    loads_images: bool,
    allows_animated_images: bool,
    tabs_to_links: bool,
    cache_model: usize,
    autosaves: bool,
}

impl Default for WebPrefsState {
    fn default() -> Self {
        Self {
            identifier: Held::default(),
            standard_font: Held::default(),
            fixed_font: Held::default(),
            default_font_size: 16,
            default_fixed_font_size: 13,
            js_enabled: true,
            plugins_enabled: false,
            java_enabled: false,
            loads_images: true,
            allows_animated_images: true,
            tabs_to_links: false,
            cache_model: 0,
            autosaves: false,
        }
    }
}

struct WebPrefsPayload(Mutex<WebPrefsState>);
impl Default for WebPrefsPayload {
    fn default() -> Self {
        Self(Mutex::new(WebPrefsState::default()))
    }
}
fn wp_data(o: Id) -> Option<&'static WebPrefsPayload> {
    unsafe { payload_init_if_null::<WebPrefsPayload>(o) }
}
fn standard_web_prefs() -> Id {
    static STD: OnceLock<usize> = OnceLock::new();
    *STD.get_or_init(|| {
        let obj = alloc_with_payload(get_class("WebPreferences"), WebPrefsPayload::default());
        pin_immortal(obj);
        obj as usize
    }) as Id
}

extern "C-unwind" fn wp_standard(_: Id, _: *const c_char) -> Id { standard_web_prefs() }
extern "C-unwind" fn wp_init_id(this: Id, _: *const c_char, ident: Id) -> Id {
    if let Some(p) = wp_data(this) { p.0.lock().unwrap().identifier = Held::new(ident); }
    this
}
extern "C-unwind" fn wp_id(this: Id, _: *const c_char) -> Id { wp_data(this).map_or(NIL, |p| p.0.lock().unwrap().identifier.get()) }
extern "C-unwind" fn wp_js(this: Id, _: *const c_char) -> bool { wp_data(this).is_some_and(|p| p.0.lock().unwrap().js_enabled) }
extern "C-unwind" fn wp_set_js(this: Id, _: *const c_char, v: bool) { if let Some(p) = wp_data(this) { p.0.lock().unwrap().js_enabled = v; } }
extern "C-unwind" fn wp_plugins(this: Id, _: *const c_char) -> bool { wp_data(this).is_some_and(|p| p.0.lock().unwrap().plugins_enabled) }
extern "C-unwind" fn wp_set_plugins(this: Id, _: *const c_char, v: bool) { if let Some(p) = wp_data(this) { p.0.lock().unwrap().plugins_enabled = v; } }
extern "C-unwind" fn wp_java(this: Id, _: *const c_char) -> bool { wp_data(this).is_some_and(|p| p.0.lock().unwrap().java_enabled) }
extern "C-unwind" fn wp_set_java(this: Id, _: *const c_char, v: bool) { if let Some(p) = wp_data(this) { p.0.lock().unwrap().java_enabled = v; } }
extern "C-unwind" fn wp_imgs(this: Id, _: *const c_char) -> bool { wp_data(this).is_some_and(|p| p.0.lock().unwrap().loads_images) }
extern "C-unwind" fn wp_set_imgs(this: Id, _: *const c_char, v: bool) { if let Some(p) = wp_data(this) { p.0.lock().unwrap().loads_images = v; } }
extern "C-unwind" fn wp_anim(this: Id, _: *const c_char) -> bool { wp_data(this).is_some_and(|p| p.0.lock().unwrap().allows_animated_images) }
extern "C-unwind" fn wp_set_anim(this: Id, _: *const c_char, v: bool) { if let Some(p) = wp_data(this) { p.0.lock().unwrap().allows_animated_images = v; } }
extern "C-unwind" fn wp_tabs(this: Id, _: *const c_char) -> bool { wp_data(this).is_some_and(|p| p.0.lock().unwrap().tabs_to_links) }
extern "C-unwind" fn wp_set_tabs(this: Id, _: *const c_char, v: bool) { if let Some(p) = wp_data(this) { p.0.lock().unwrap().tabs_to_links = v; } }
extern "C-unwind" fn wp_font_sz(this: Id, _: *const c_char) -> i32 { wp_data(this).map_or(16, |p| p.0.lock().unwrap().default_font_size) }
extern "C-unwind" fn wp_set_font_sz(this: Id, _: *const c_char, v: i32) { if let Some(p) = wp_data(this) { p.0.lock().unwrap().default_font_size = v; } }
extern "C-unwind" fn wp_fixed_sz(this: Id, _: *const c_char) -> i32 { wp_data(this).map_or(13, |p| p.0.lock().unwrap().default_fixed_font_size) }
extern "C-unwind" fn wp_set_fixed_sz(this: Id, _: *const c_char, v: i32) { if let Some(p) = wp_data(this) { p.0.lock().unwrap().default_fixed_font_size = v; } }
extern "C-unwind" fn wp_std_font(this: Id, _: *const c_char) -> Id { wp_data(this).map_or(NIL, |p| p.0.lock().unwrap().standard_font.get()) }
extern "C-unwind" fn wp_set_std_font(this: Id, _: *const c_char, v: Id) { if let Some(p) = wp_data(this) { p.0.lock().unwrap().standard_font = Held::new(v); } }
extern "C-unwind" fn wp_fix_font(this: Id, _: *const c_char) -> Id { wp_data(this).map_or(NIL, |p| p.0.lock().unwrap().fixed_font.get()) }
extern "C-unwind" fn wp_set_fix_font(this: Id, _: *const c_char, v: Id) { if let Some(p) = wp_data(this) { p.0.lock().unwrap().fixed_font = Held::new(v); } }
extern "C-unwind" fn wp_cache(this: Id, _: *const c_char) -> usize { wp_data(this).map_or(0, |p| p.0.lock().unwrap().cache_model) }
extern "C-unwind" fn wp_set_cache(this: Id, _: *const c_char, v: usize) { if let Some(p) = wp_data(this) { p.0.lock().unwrap().cache_model = v; } }
extern "C-unwind" fn wp_autosaves(this: Id, _: *const c_char) -> bool { wp_data(this).is_some_and(|p| p.0.lock().unwrap().autosaves) }
extern "C-unwind" fn wp_set_autosaves(this: Id, _: *const c_char, v: bool) { if let Some(p) = wp_data(this) { p.0.lock().unwrap().autosaves = v; } }

// --- Legacy WebFrame & WebView (backed by WKWebView) ---

#[derive(Default)]
struct WebFrameState {
    owner: Held,
    name: Held,
    html: String,
    url: Held,
}
struct WebFramePayload(Mutex<WebFrameState>);
impl Default for WebFramePayload { fn default() -> Self { Self(Mutex::new(WebFrameState::default())) } }
fn wf_data(o: Id) -> Option<&'static WebFramePayload> { unsafe { payload_init_if_null::<WebFramePayload>(o) } }

extern "C-unwind" fn wf_web_view(this: Id, _: *const c_char) -> Id { wf_data(this).map_or(NIL, |p| p.0.lock().unwrap().owner.get()) }
extern "C-unwind" fn wf_name(this: Id, _: *const c_char) -> Id { wf_data(this).map_or(NIL, |p| p.0.lock().unwrap().name.get()) }
extern "C-unwind" fn wf_load_req(this: Id, _: *const c_char, req: Id) {
    if let Some(p) = wf_data(this) {
        let u = send(req, "URL", &[]);
        p.0.lock().unwrap().url = Held::new(u);
        let owner = p.0.lock().unwrap().owner.get();
        if !owner.is_null() {
            if let Some(wv) = wv_data(owner) {
                let wk = wv.0.lock().unwrap().backing.get();
                if !wk.is_null() {
                    send(wk, "loadRequest:", &[req as usize]);
                }
            }
        }
    }
}
extern "C-unwind" fn wf_load_html(this: Id, _: *const c_char, html: Id, base: Id) {
    if let Some(p) = wf_data(this) {
        p.0.lock().unwrap().html = text(html);
        p.0.lock().unwrap().url = Held::new(base);
        let owner = p.0.lock().unwrap().owner.get();
        if !owner.is_null() {
            if let Some(wv) = wv_data(owner) {
                let wk = wv.0.lock().unwrap().backing.get();
                if !wk.is_null() {
                    send(wk, "loadHTMLString:baseURL:", &[html as usize, base as usize]);
                }
            }
        }
    }
}
extern "C-unwind" fn wf_stop(this: Id, _: *const c_char) {
    if let Some(p) = wf_data(this) {
        let owner = p.0.lock().unwrap().owner.get();
        if let Some(wv) = (!owner.is_null()).then(|| wv_data(owner)).flatten() {
            let wk = wv.0.lock().unwrap().backing.get();
            if !wk.is_null() {
                send(wk, "stopLoading", &[]);
            }
        }
    }
}

#[derive(Default)]
struct WebViewState {
    backing: Held,
    main_frame: Held,
    prefs: Held,
    ui_delegate: Held,
    frame_delegate: Held,
    policy_delegate: Held,
    resource_delegate: Held,
    download_delegate: Held,
    custom_ua: Held,
    draws_bg: bool,
}
struct WebViewPayload(Mutex<WebViewState>);
impl Default for WebViewPayload {
    fn default() -> Self {
        Self(Mutex::new(WebViewState { draws_bg: true, ..Default::default() }))
    }
}
fn wv_data(o: Id) -> Option<&'static WebViewPayload> { unsafe { payload_init_if_null::<WebViewPayload>(o) } }

extern "C-unwind" fn wv_init_frame(this: Id, _: *const c_char, frame: CGRect, frame_name: Id, _group: Id) -> Id {
    obuntu_bridge_appkit::views::set_view_frame(this, frame);
    if let Some(p) = wv_data(this) {
        let mf = alloc_with_payload(get_class("WebFrame"), WebFramePayload::default());
        if let Some(fp) = wf_data(mf) {
            let mut fg = fp.0.lock().unwrap();
            fg.owner = Held::new(this);
            fg.name = Held::new(frame_name);
        }
        let mut g = p.0.lock().unwrap();
        g.main_frame = Held::new(mf);
        g.prefs = Held::new(standard_web_prefs());
    }
    this
}
extern "C-unwind" fn wv_main_frame(this: Id, _: *const c_char) -> Id {
    if let Some(p) = wv_data(this) {
        let mut g = p.0.lock().unwrap();
        if g.main_frame.get().is_null() {
            let mf = alloc_with_payload(get_class("WebFrame"), WebFramePayload::default());
            if let Some(fp) = wf_data(mf) {
                fp.0.lock().unwrap().owner = Held::new(this);
            }
            g.main_frame = Held::new(mf);
        }
        g.main_frame.get()
    } else {
        NIL
    }
}
extern "C-unwind" fn wv_prefs(this: Id, _: *const c_char) -> Id {
    wv_data(this).map_or_else(standard_web_prefs, |p| {
        let pr = p.0.lock().unwrap().prefs.get();
        if pr.is_null() { standard_web_prefs() } else { pr }
    })
}
extern "C-unwind" fn wv_set_prefs(this: Id, _: *const c_char, v: Id) { if let Some(p) = wv_data(this) { p.0.lock().unwrap().prefs = Held::new(v); } }
extern "C-unwind" fn wv_ui_del(this: Id, _: *const c_char) -> Id { wv_data(this).map_or(NIL, |p| p.0.lock().unwrap().ui_delegate.get()) }
extern "C-unwind" fn wv_set_ui_del(this: Id, _: *const c_char, v: Id) { if let Some(p) = wv_data(this) { p.0.lock().unwrap().ui_delegate = Held::new(v); } }
extern "C-unwind" fn wv_fl_del(this: Id, _: *const c_char) -> Id { wv_data(this).map_or(NIL, |p| p.0.lock().unwrap().frame_delegate.get()) }
extern "C-unwind" fn wv_set_fl_del(this: Id, _: *const c_char, v: Id) { if let Some(p) = wv_data(this) { p.0.lock().unwrap().frame_delegate = Held::new(v); } }
extern "C-unwind" fn wv_pol_del(this: Id, _: *const c_char) -> Id { wv_data(this).map_or(NIL, |p| p.0.lock().unwrap().policy_delegate.get()) }
extern "C-unwind" fn wv_set_pol_del(this: Id, _: *const c_char, v: Id) { if let Some(p) = wv_data(this) { p.0.lock().unwrap().policy_delegate = Held::new(v); } }
extern "C-unwind" fn wv_res_del(this: Id, _: *const c_char) -> Id { wv_data(this).map_or(NIL, |p| p.0.lock().unwrap().resource_delegate.get()) }
extern "C-unwind" fn wv_set_res_del(this: Id, _: *const c_char, v: Id) { if let Some(p) = wv_data(this) { p.0.lock().unwrap().resource_delegate = Held::new(v); } }
extern "C-unwind" fn wv_dl_del(this: Id, _: *const c_char) -> Id { wv_data(this).map_or(NIL, |p| p.0.lock().unwrap().download_delegate.get()) }
extern "C-unwind" fn wv_set_dl_del(this: Id, _: *const c_char, v: Id) { if let Some(p) = wv_data(this) { p.0.lock().unwrap().download_delegate = Held::new(v); } }
extern "C-unwind" fn wv_ua(this: Id, _: *const c_char) -> Id { wv_data(this).map_or(NIL, |p| p.0.lock().unwrap().custom_ua.get()) }
extern "C-unwind" fn wv_set_ua(this: Id, _: *const c_char, v: Id) { if let Some(p) = wv_data(this) { p.0.lock().unwrap().custom_ua = Held::new(v); } }
extern "C-unwind" fn wv_draws_bg(this: Id, _: *const c_char) -> bool { wv_data(this).is_some_and(|p| p.0.lock().unwrap().draws_bg) }
extern "C-unwind" fn wv_set_draws_bg(this: Id, _: *const c_char, v: bool) { if let Some(p) = wv_data(this) { p.0.lock().unwrap().draws_bg = v; } }
extern "C-unwind" fn wv_eval_js(_this: Id, _: *const c_char, _script: Id) -> Id { auto(nsstring_from_str("")) }
extern "C-unwind" fn wv_close(this: Id, _: *const c_char) {
    if let Some(p) = wv_data(this) {
        let mut g = p.0.lock().unwrap();
        g.backing = Held::default();
        g.ui_delegate = Held::default();
        g.frame_delegate = Held::default();
    }
}
extern "C-unwind" fn wv_can_show_mime(_: Id, _: *const c_char, mime: Id) -> bool {
    let m = text(mime);
    m.starts_with("text/") || m.contains("html") || m.contains("xml") || m.contains("json") || m.starts_with("image/")
}

pub fn register() -> &'static [&'static str] {
    let ns_obj = get_class("NSObject");
    let ns_view = get_class("NSView");
    let view_super = if ns_view.is_null() { ns_obj } else { ns_view };

    let rl = define_class::<RuleListPayload>("WKContentRuleList", ns_obj);
    add_method(rl, "identifier", rl_identifier as *const c_void);

    let rs = define_class::<RuleStorePayload>("WKContentRuleListStore", ns_obj);
    add_class_method(rs, "defaultStore", rs_default as *const c_void);
    add_class_method(rs, "storeWithURL:", rs_store_with_url as *const c_void);
    add_method(rs, "compileContentRuleListForIdentifier:encodedContentRuleList:completionHandler:", rs_compile as *const c_void);
    add_method(rs, "lookUpContentRuleListForIdentifier:completionHandler:", rs_lookup as *const c_void);
    add_method(rs, "removeContentRuleListForIdentifier:completionHandler:", rs_remove as *const c_void);
    add_method(rs, "getAvailableContentRuleListIdentifiers:", rs_available as *const c_void);

    let wp = define_class::<WebPrefsPayload>("WebPreferences", ns_obj);
    add_class_method(wp, "standardPreferences", wp_standard as *const c_void);
    add_method(wp, "initWithIdentifier:", wp_init_id as *const c_void);
    add_method(wp, "identifier", wp_id as *const c_void);
    add_method(wp, "isJavaScriptEnabled", wp_js as *const c_void);
    add_method(wp, "setJavaScriptEnabled:", wp_set_js as *const c_void);
    add_method(wp, "arePlugInsEnabled", wp_plugins as *const c_void);
    add_method(wp, "setPlugInsEnabled:", wp_set_plugins as *const c_void);
    add_method(wp, "isJavaEnabled", wp_java as *const c_void);
    add_method(wp, "setJavaEnabled:", wp_set_java as *const c_void);
    add_method(wp, "loadsImagesAutomatically", wp_imgs as *const c_void);
    add_method(wp, "setLoadsImagesAutomatically:", wp_set_imgs as *const c_void);
    add_method(wp, "allowsAnimatedImages", wp_anim as *const c_void);
    add_method(wp, "setAllowsAnimatedImages:", wp_set_anim as *const c_void);
    add_method(wp, "tabsToLinks", wp_tabs as *const c_void);
    add_method(wp, "setTabsToLinks:", wp_set_tabs as *const c_void);
    add_method(wp, "defaultFontSize", wp_font_sz as *const c_void);
    add_method(wp, "setDefaultFontSize:", wp_set_font_sz as *const c_void);
    add_method(wp, "defaultFixedFontSize", wp_fixed_sz as *const c_void);
    add_method(wp, "setDefaultFixedFontSize:", wp_set_fixed_sz as *const c_void);
    add_method(wp, "standardFontFamily", wp_std_font as *const c_void);
    add_method(wp, "setStandardFontFamily:", wp_set_std_font as *const c_void);
    add_method(wp, "fixedFontFamily", wp_fix_font as *const c_void);
    add_method(wp, "setFixedFontFamily:", wp_set_fix_font as *const c_void);
    add_method(wp, "cacheModel", wp_cache as *const c_void);
    add_method(wp, "setCacheModel:", wp_set_cache as *const c_void);
    add_method(wp, "autosaves", wp_autosaves as *const c_void);
    add_method(wp, "setAutosaves:", wp_set_autosaves as *const c_void);

    let wf = define_class::<WebFramePayload>("WebFrame", ns_obj);
    add_method(wf, "webView", wf_web_view as *const c_void);
    add_method(wf, "name", wf_name as *const c_void);
    add_method(wf, "loadRequest:", wf_load_req as *const c_void);
    add_method(wf, "loadHTMLString:baseURL:", wf_load_html as *const c_void);
    add_method(wf, "stopLoading", wf_stop as *const c_void);

    let wv = define_class::<WebViewPayload>("WebView", view_super);
    add_class_method(wv, "canShowMIMEType:", wv_can_show_mime as *const c_void);
    add_method(wv, "initWithFrame:frameName:groupName:", wv_init_frame as *const c_void);
    add_method(wv, "mainFrame", wv_main_frame as *const c_void);
    add_method(wv, "preferences", wv_prefs as *const c_void);
    add_method(wv, "setPreferences:", wv_set_prefs as *const c_void);
    add_method(wv, "UIDelegate", wv_ui_del as *const c_void);
    add_method(wv, "setUIDelegate:", wv_set_ui_del as *const c_void);
    add_method(wv, "frameLoadDelegate", wv_fl_del as *const c_void);
    add_method(wv, "setFrameLoadDelegate:", wv_set_fl_del as *const c_void);
    add_method(wv, "policyDelegate", wv_pol_del as *const c_void);
    add_method(wv, "setPolicyDelegate:", wv_set_pol_del as *const c_void);
    add_method(wv, "resourceLoadDelegate", wv_res_del as *const c_void);
    add_method(wv, "setResourceLoadDelegate:", wv_set_res_del as *const c_void);
    add_method(wv, "downloadDelegate", wv_dl_del as *const c_void);
    add_method(wv, "setDownloadDelegate:", wv_set_dl_del as *const c_void);
    add_method(wv, "customUserAgent", wv_ua as *const c_void);
    add_method(wv, "setCustomUserAgent:", wv_set_ua as *const c_void);
    add_method(wv, "drawsBackground", wv_draws_bg as *const c_void);
    add_method(wv, "setDrawsBackground:", wv_set_draws_bg as *const c_void);
    add_method(wv, "stringByEvaluatingJavaScriptFromString:", wv_eval_js as *const c_void);
    add_method(wv, "close", wv_close as *const c_void);

    &["WKContentRuleList", "WKContentRuleListStore", "WebPreferences", "WebFrame", "WebView"]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_webview_prefs_and_rule_store_work() {
        let mut syms = HashMap::new();
        crate::register_symbols(&mut syms);
        assert!(syms.contains_key("_OBJC_CLASS_$_WebView"));
        assert!(syms.contains_key("_OBJC_CLASS_$_WebPreferences"));
        assert!(syms.contains_key("_OBJC_CLASS_$_WKContentRuleListStore"));

        let prefs = send(cls("WebPreferences"), "standardPreferences", &[]);
        assert!(!prefs.is_null());
        send(prefs, "setDefaultFontSize:", &[20]);
        assert_eq!(send(prefs, "defaultFontSize", &[]) as usize, 20);

        let wv = send(cls("WebView"), "alloc", &[]);
        let mf = send(wv, "mainFrame", &[]);
        assert!(!mf.is_null());
        assert_eq!(send(mf, "webView", &[]), wv);
    }
}
