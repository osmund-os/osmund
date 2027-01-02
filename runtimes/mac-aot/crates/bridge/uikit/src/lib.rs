//! Cross-platform native iOS **UIKit** bridge for OSmund (`runtimes/mac-aot/`).
//!
//! Shares 100% of `obuntu-abi-objc`, `obuntu-abi-foundation`, `obuntu-bridge-cg`,
//! `obuntu-bridge-gpu` (Metal -> SPIR-V -> Vulkan 1.3 `CAMetalLayer`), and
//! `obuntu-bridge-appkit` (native Linux Wayland, Windows 11 Win32, and OSmund Mobile
//! window presentation) with zero third-party crates and zero `dyn` wrappers.

#![allow(non_snake_case, non_camel_case_types)]

use obuntu_abi_foundation::strings::{nsstring_from_str, nsstring_to_string};
use obuntu_abi_objc::dispatch::{msg_fp_args, msg_rect_arg, objc_msgSend, set_app_msg_fp_and_rect};
use obuntu_abi_objc::runtime::{
    class_addMethod, class_createInstance, class_getName, class_getSuperclass, object_getClass,
    objc_allocateClassPair, objc_getClass, objc_registerClassPair, ObjcClass,
};
use obuntu_abi_objc::selector::intern_sel;
use obuntu_bridge_cg::{CGColor, CGContext, CGImage, CGPoint, CGRect, CGSize};
use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::sync::{Mutex, OnceLock};

type Id = *mut c_void;
type Sel = *const c_char;
type Imp = *const c_void;

#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct UIEdgeInsets {
    pub top: f64,
    pub left: f64,
    pub bottom: f64,
    pub right: f64,
}

#[derive(Debug, Clone, Copy)]
struct Rgba {
    r: f64,
    g: f64,
    b: f64,
    a: f64,
}

#[derive(Debug, Clone)]
struct UIViewState {
    frame: CGRect,
    bounds: CGRect,
    alpha: f64,
    hidden: bool,
    clips_to_bounds: bool,
    user_interaction_enabled: bool,
    tag: isize,
    content_scale_factor: f64,
    background_color: usize,
    layer: usize,
    superview: usize,
    subviews: Vec<usize>,
    needs_display: bool,
    needs_layout: bool,
    // Control / label / image fields
    text: String,
    font: usize,
    text_color: usize,
    text_alignment: isize,
    number_of_lines: isize,
    image: usize,
    button_titles: HashMap<usize, String>,
    button_title_colors: HashMap<usize, usize>,
    targets: Vec<(usize, usize, usize)>, // (target, sel_ptr, events_mask)
    slider_value: f64,
    slider_min: f64,
    slider_max: f64,
    switch_on: bool,
    // UITextField
    placeholder: String,
    border_style: isize,
    // UIScrollView
    content_size: CGSize,
    content_offset: CGPoint,
    scroll_enabled: bool,
    // UIStackView
    stack_axis: isize,
    stack_spacing: f64,
    stack_distribution: isize,
    arranged_subviews: Vec<usize>,
    // UIGestureRecognizer attachments
    gesture_recognizers: Vec<usize>,
    // UITableView & UITableViewCell
    table_data_source: usize,
    table_delegate: usize,
    table_row_height: f64,
    table_registered_classes: HashMap<String, usize>,
    table_cells: Vec<(isize, isize, usize)>, // (section, row, cell_ptr)
    cell_reuse_id: String,
    cell_text_label: usize,
    cell_detail_label: usize,
    cell_image_view: usize,
    cell_accessory_type: isize,
    // UICollectionView & UICollectionViewCell
    collection_layout: usize,
    collection_data_source: usize,
    collection_delegate: usize,
    collection_registered_classes: HashMap<String, usize>,
    collection_cells: Vec<(isize, isize, usize)>, // (section, item, cell_ptr)
    cell_selected: bool,
    // UIProgressView, UIActivityIndicatorView, UISegmentedControl
    progress: f32,
    animating: bool,
    segments: Vec<String>,
    selected_segment: isize,
    // Backing NSWindow for UIWindow instances
    ns_window: usize,
    root_vc: usize,
}

impl Default for UIViewState {
    fn default() -> Self {
        Self {
            frame: CGRect::new(0.0, 0.0, 390.0, 844.0),
            bounds: CGRect::new(0.0, 0.0, 390.0, 844.0),
            alpha: 1.0,
            hidden: false,
            clips_to_bounds: false,
            user_interaction_enabled: true,
            tag: 0,
            content_scale_factor: 2.0,
            background_color: 0,
            layer: 0,
            superview: 0,
            subviews: Vec::new(),
            needs_display: true,
            needs_layout: true,
            text: String::new(),
            font: 0,
            text_color: 0,
            text_alignment: 0,
            number_of_lines: 1,
            image: 0,
            button_titles: HashMap::new(),
            button_title_colors: HashMap::new(),
            targets: Vec::new(),
            slider_value: 0.0,
            slider_min: 0.0,
            slider_max: 1.0,
            switch_on: false,
            placeholder: String::new(),
            border_style: 3, // UITextBorderStyleRoundedRect
            content_size: CGSize { width: 0.0, height: 0.0 },
            content_offset: CGPoint { x: 0.0, y: 0.0 },
            scroll_enabled: true,
            stack_axis: 0, // UILayoutConstraintAxisHorizontal
            stack_spacing: 0.0,
            stack_distribution: 0,
            arranged_subviews: Vec::new(),
            gesture_recognizers: Vec::new(),
            table_data_source: 0,
            table_delegate: 0,
            table_row_height: 44.0,
            table_registered_classes: HashMap::new(),
            table_cells: Vec::new(),
            cell_reuse_id: String::new(),
            cell_text_label: 0,
            cell_detail_label: 0,
            cell_image_view: 0,
            cell_accessory_type: 0,
            collection_layout: 0,
            collection_data_source: 0,
            collection_delegate: 0,
            collection_registered_classes: HashMap::new(),
            collection_cells: Vec::new(),
            cell_selected: false,
            progress: 0.0,
            animating: false,
            segments: Vec::new(),
            selected_segment: 0,
            ns_window: 0,
            root_vc: 0,
        }
    }
}

#[derive(Debug, Clone, Default)]
struct UIAlertState {
    title: String,
    message: String,
    preferred_style: isize,
    actions: Vec<usize>,
}

#[derive(Debug, Clone, Default)]
struct UIAlertActionState {
    title: String,
    style: isize,
    handler: usize,
    enabled: bool,
}

#[derive(Debug, Clone, Default)]
struct UIGestureState {
    targets: Vec<(usize, usize)>, // (target, sel_ptr)
    view: usize,
    state: isize,
    enabled: bool,
    location: CGPoint,
}

#[derive(Debug, Clone, Default)]
struct UIViewControllerState {
    view: usize,
    view_loaded: bool,
    title: String,
    navigation_controller: usize,
    tab_bar_controller: usize,
    children: Vec<usize>,
    presented: usize,
    presenting: usize,
    // Navigation / tab stacks
    stack: Vec<usize>,
    selected_index: usize,
    // UIHostingController (SwiftUI rootView)
    hosting_root_view: usize,
    hosting_sizing_options: usize,
}

#[derive(Debug, Clone)]
struct UIFontState {
    name: String,
    family: String,
    point_size: f64,
}

#[derive(Debug, Clone)]
struct UIImageState {
    cg_image: usize,
    width: f64,
    height: f64,
    scale: f64,
}

#[derive(Debug, Clone, Default)]
struct UITouchState {
    location: CGPoint,
    prev_location: CGPoint,
    tap_count: usize,
    phase: isize,
    timestamp: f64,
    view: usize,
    window: usize,
}

#[derive(Debug, Clone, Default)]
struct UIEventState {
    touches: Vec<usize>,
    timestamp: f64,
}

#[derive(Debug, Clone, Default)]
struct UISceneState {
    delegate: usize,
    session: usize,
    windows: Vec<usize>,
    activation_state: isize,
}

#[derive(Debug, Clone, Default)]
struct UISceneSessionState {
    role: String,
    configuration: usize,
    scene: usize,
}

#[derive(Debug, Clone, Default)]
struct UISceneConfigState {
    name: String,
    role: String,
    delegate_class: usize,
}

#[derive(Debug, Clone)]
struct UICollectionFlowLayoutState {
    item_size: CGSize,
    min_line_spacing: f64,
    min_interitem_spacing: f64,
    scroll_direction: isize,
}

impl Default for UICollectionFlowLayoutState {
    fn default() -> Self {
        Self {
            item_size: CGSize { width: 100.0, height: 100.0 },
            min_line_spacing: 10.0,
            min_interitem_spacing: 10.0,
            scroll_direction: 0, // vertical
        }
    }
}

#[derive(Default)]
struct UIKitStore {
    shared_app: usize,
    app_delegate: usize,
    main_screen: usize,
    current_device: usize,
    key_window: usize,
    windows: Vec<usize>,
    idle_timer_disabled: bool,
    views: HashMap<usize, UIViewState>,
    controllers: HashMap<usize, UIViewControllerState>,
    colors: HashMap<usize, Rgba>,
    fonts: HashMap<usize, UIFontState>,
    images: HashMap<usize, UIImageState>,
    touches: HashMap<usize, UITouchState>,
    events: HashMap<usize, UIEventState>,
    gestures: HashMap<usize, UIGestureState>,
    alerts: HashMap<usize, UIAlertState>,
    alert_actions: HashMap<usize, UIAlertActionState>,
    scenes: HashMap<usize, UISceneState>,
    scene_sessions: HashMap<usize, UISceneSessionState>,
    scene_configs: HashMap<usize, UISceneConfigState>,
    flow_layouts: HashMap<usize, UICollectionFlowLayoutState>,
}

thread_local! {
    static GRAPHICS_STACK: std::cell::RefCell<Vec<usize>> = const { std::cell::RefCell::new(Vec::new()) };
    static IMAGE_CTX_STACK: std::cell::RefCell<Vec<(usize, u32, u32, f64)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

fn store() -> &'static Mutex<UIKitStore> {
    static STORE: OnceLock<Mutex<UIKitStore>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(UIKitStore::default()))
}

#[inline]
fn take_app_msg_fp_and_rect() -> ([f64; 4], [f64; 4]) {
    (msg_fp_args(), msg_rect_arg())
}

#[inline]
fn add_m(cls: *mut ObjcClass, sel: &str, imp: Imp) {
    class_addMethod(cls, intern_sel(sel), imp, c"@@:".as_ptr());
}

#[inline]
fn add_cm(cls: *mut ObjcClass, sel: &str, imp: Imp) {
    let meta = object_getClass(cls as Id) as *mut ObjcClass;
    if !meta.is_null() {
        class_addMethod(meta, intern_sel(sel), imp, c"@@:".as_ptr());
    }
}

#[inline]
fn send(obj: Id, sel: &str, a0: usize, a1: usize, a2: usize, a3: usize) -> Id {
    if obj.is_null() {
        return std::ptr::null_mut();
    }
    objc_msgSend(obj, intern_sel(sel), a0, a1, a2, a3)
}

fn cls_by_name(name: &str) -> *mut ObjcClass {
    let c = CString::new(name).unwrap_or_default();
    objc_getClass(c.as_ptr()) as *mut ObjcClass
}

fn new_instance(name: &str) -> Id {
    let cls = cls_by_name(name);
    if cls.is_null() {
        return std::ptr::null_mut();
    }
    class_createInstance(cls, 0)
}

fn register_class(name: &str, super_name: &str) -> *mut ObjcClass {
    let existing = cls_by_name(name);
    if !existing.is_null() {
        return existing;
    }
    let sup = cls_by_name(super_name);
    let c = CString::new(name).unwrap();
    let cls = objc_allocateClassPair(sup, c.as_ptr(), 0);
    if !cls.is_null() {
        objc_registerClassPair(cls);
    }
    cls
}

// ---------------------------------------------------------------------------
// UIApplication, UIScreen, UIDevice
// ---------------------------------------------------------------------------

extern "C-unwind" fn ui_app_shared(_cls: Id, _sel: Sel) -> Id {
    let mut st = store().lock().unwrap();
    if st.shared_app == 0 {
        let app = new_instance("UIApplication");
        st.shared_app = app as usize;
    }
    st.shared_app as Id
}

extern "C-unwind" fn ui_app_delegate(_obj: Id, _sel: Sel) -> Id {
    store().lock().unwrap().app_delegate as Id
}

extern "C-unwind" fn ui_app_set_delegate(_obj: Id, _sel: Sel, del: Id) {
    store().lock().unwrap().app_delegate = del as usize;
}

extern "C-unwind" fn ui_app_key_window(_obj: Id, _sel: Sel) -> Id {
    store().lock().unwrap().key_window as Id
}

extern "C-unwind" fn ui_app_windows(_obj: Id, _sel: Sel) -> Id {
    let wins = store().lock().unwrap().windows.clone();
    let arr_cls = cls_by_name("NSMutableArray") as Id;
    let arr = send(arr_cls, "array", 0, 0, 0, 0);
    for w in wins {
        send(arr, "addObject:", w, 0, 0, 0);
    }
    arr
}

extern "C-unwind" fn ui_app_is_idle_timer_disabled(_obj: Id, _sel: Sel) -> usize {
    usize::from(store().lock().unwrap().idle_timer_disabled)
}

extern "C-unwind" fn ui_app_set_idle_timer_disabled(_obj: Id, _sel: Sel, flag: usize) {
    store().lock().unwrap().idle_timer_disabled = flag != 0;
}

extern "C-unwind" fn ui_app_status_bar_orientation(_obj: Id, _sel: Sel) -> isize {
    1 // UIInterfaceOrientationPortrait
}

extern "C-unwind" fn ui_screen_main(_cls: Id, _sel: Sel) -> Id {
    let mut st = store().lock().unwrap();
    if st.main_screen == 0 {
        st.main_screen = new_instance("UIScreen") as usize;
    }
    st.main_screen as Id
}

extern "C-unwind" fn ui_screen_bounds(_obj: Id, _sel: Sel) -> CGRect {
    CGRect::new(0.0, 0.0, 390.0, 844.0)
}

extern "C-unwind" fn ui_screen_native_bounds(_obj: Id, _sel: Sel) -> CGRect {
    CGRect::new(0.0, 0.0, 780.0, 1688.0)
}

extern "C-unwind" fn ui_screen_scale(_obj: Id, _sel: Sel) -> f64 {
    2.0
}

extern "C-unwind" fn ui_screen_max_fps(_obj: Id, _sel: Sel) -> isize {
    60
}

extern "C-unwind" fn ui_device_current(_cls: Id, _sel: Sel) -> Id {
    let mut st = store().lock().unwrap();
    if st.current_device == 0 {
        st.current_device = new_instance("UIDevice") as usize;
    }
    st.current_device as Id
}

extern "C-unwind" fn ui_device_name(_obj: Id, _sel: Sel) -> Id {
    nsstring_from_str("OSmund")
}

extern "C-unwind" fn ui_device_model(_obj: Id, _sel: Sel) -> Id {
    nsstring_from_str("iPhone")
}

extern "C-unwind" fn ui_device_system_name(_obj: Id, _sel: Sel) -> Id {
    nsstring_from_str("iOS")
}

extern "C-unwind" fn ui_device_system_version(_obj: Id, _sel: Sel) -> Id {
    nsstring_from_str("18.0")
}

extern "C-unwind" fn ui_device_idiom(_obj: Id, _sel: Sel) -> isize {
    0 // UIUserInterfaceIdiomPhone
}

extern "C-unwind" fn ui_device_battery_level(_obj: Id, _sel: Sel) -> f32 {
    1.0
}

// ---------------------------------------------------------------------------
// UIColor & UIFont & UIImage
// ---------------------------------------------------------------------------

fn make_uicolor(r: f64, g: f64, b: f64, a: f64) -> Id {
    let obj = new_instance("UIColor");
    if !obj.is_null() {
        store().lock().unwrap().colors.insert(obj as usize, Rgba { r, g, b, a });
    }
    obj
}

extern "C-unwind" fn ui_color_rgba(_cls: Id, _sel: Sel) -> Id {
    let (fp, _) = take_app_msg_fp_and_rect();
    make_uicolor(fp[0], fp[1], fp[2], fp[3])
}

extern "C-unwind" fn ui_color_white_alpha(_cls: Id, _sel: Sel) -> Id {
    let (fp, _) = take_app_msg_fp_and_rect();
    make_uicolor(fp[0], fp[0], fp[0], fp[1])
}

extern "C-unwind" fn ui_color_white(_c: Id, _s: Sel) -> Id { make_uicolor(1.0, 1.0, 1.0, 1.0) }
extern "C-unwind" fn ui_color_black(_c: Id, _s: Sel) -> Id { make_uicolor(0.0, 0.0, 0.0, 1.0) }
extern "C-unwind" fn ui_color_clear(_c: Id, _s: Sel) -> Id { make_uicolor(0.0, 0.0, 0.0, 0.0) }
extern "C-unwind" fn ui_color_red(_c: Id, _s: Sel) -> Id { make_uicolor(1.0, 0.23, 0.19, 1.0) }
extern "C-unwind" fn ui_color_green(_c: Id, _s: Sel) -> Id { make_uicolor(0.20, 0.78, 0.35, 1.0) }
extern "C-unwind" fn ui_color_blue(_c: Id, _s: Sel) -> Id { make_uicolor(0.0, 0.48, 1.0, 1.0) }
extern "C-unwind" fn ui_color_gray(_c: Id, _s: Sel) -> Id { make_uicolor(0.56, 0.56, 0.58, 1.0) }
extern "C-unwind" fn ui_color_sys_bg(_c: Id, _s: Sel) -> Id { make_uicolor(0.07, 0.08, 0.11, 1.0) }
extern "C-unwind" fn ui_color_sec_bg(_c: Id, _s: Sel) -> Id { make_uicolor(0.11, 0.13, 0.18, 1.0) }
extern "C-unwind" fn ui_color_label(_c: Id, _s: Sel) -> Id { make_uicolor(0.96, 0.97, 0.99, 1.0) }
extern "C-unwind" fn ui_color_sec_label(_c: Id, _s: Sel) -> Id { make_uicolor(0.68, 0.72, 0.80, 1.0) }

extern "C-unwind" fn ui_color_cgcolor(obj: Id, _sel: Sel) -> Id {
    let rgba = store()
        .lock()
        .unwrap()
        .colors
        .get(&(obj as usize))
        .copied()
        .unwrap_or(Rgba { r: 0.0, g: 0.0, b: 0.0, a: 1.0 });
    let c = Box::new(CGColor {
        r: rgba.r as f32,
        g: rgba.g as f32,
        b: rgba.b as f32,
        a: rgba.a as f32,
    });
    Box::into_raw(c) as Id
}

fn make_uifont(name: &str, family: &str, size: f64) -> Id {
    let obj = new_instance("UIFont");
    if !obj.is_null() {
        store().lock().unwrap().fonts.insert(
            obj as usize,
            UIFontState {
                name: name.to_string(),
                family: family.to_string(),
                point_size: if size > 0.0 { size } else { 17.0 },
            },
        );
    }
    obj
}

extern "C-unwind" fn ui_font_system(_cls: Id, _sel: Sel) -> Id {
    let (fp, _) = take_app_msg_fp_and_rect();
    make_uifont(".SFUI-Regular", "System Font", fp[0])
}

extern "C-unwind" fn ui_font_bold_system(_cls: Id, _sel: Sel) -> Id {
    let (fp, _) = take_app_msg_fp_and_rect();
    make_uifont(".SFUI-Bold", "System Font", fp[0])
}

extern "C-unwind" fn ui_font_italic_system(_cls: Id, _sel: Sel) -> Id {
    let (fp, _) = take_app_msg_fp_and_rect();
    make_uifont(".SFUI-Italic", "System Font", fp[0])
}

extern "C-unwind" fn ui_font_with_name(_cls: Id, _sel: Sel, name: Id) -> Id {
    let (fp, _) = take_app_msg_fp_and_rect();
    let n = nsstring_to_string(name).unwrap_or_else(|| ".SFUI-Regular".to_string());
    make_uifont(&n, &n, fp[0])
}

extern "C-unwind" fn ui_font_point_size(obj: Id, _sel: Sel) -> f64 {
    store()
        .lock()
        .unwrap()
        .fonts
        .get(&(obj as usize))
        .map(|f| f.point_size)
        .unwrap_or(17.0)
}

extern "C-unwind" fn ui_font_name(obj: Id, _sel: Sel) -> Id {
    let s = store()
        .lock()
        .unwrap()
        .fonts
        .get(&(obj as usize))
        .map(|f| f.name.clone())
        .unwrap_or_else(|| ".SFUI-Regular".to_string());
    nsstring_from_str(&s)
}

extern "C-unwind" fn ui_font_family(obj: Id, _sel: Sel) -> Id {
    let s = store()
        .lock()
        .unwrap()
        .fonts
        .get(&(obj as usize))
        .map(|f| f.family.clone())
        .unwrap_or_else(|| "System Font".to_string());
    nsstring_from_str(&s)
}

fn make_uiimage(cg_image: usize, width: f64, height: f64, scale: f64) -> Id {
    let obj = new_instance("UIImage");
    if !obj.is_null() {
        store().lock().unwrap().images.insert(
            obj as usize,
            UIImageState { cg_image, width, height, scale },
        );
    }
    obj
}

extern "C-unwind" fn ui_image_with_cgimage(_cls: Id, _sel: Sel, cg_img: Id) -> Id {
    make_uiimage(cg_img as usize, 64.0, 64.0, 2.0)
}

extern "C-unwind" fn ui_image_named(_cls: Id, _sel: Sel, name: Id) -> Id {
    let Some(n) = nsstring_to_string(name).filter(|s| !s.is_empty()) else {
        return std::ptr::null_mut();
    };
    let bundle_cls = cls_by_name("NSBundle") as Id;
    let bundle = send(bundle_cls, "mainBundle", 0, 0, 0, 0);
    let mut path = send(
        bundle,
        "pathForResource:ofType:",
        nsstring_from_str(&n) as usize,
        0,
        0,
        0,
    );
    if path.is_null() {
        let stem = n.strip_suffix(".png").unwrap_or(&n);
        path = send(
            bundle,
            "pathForResource:ofType:",
            nsstring_from_str(stem) as usize,
            nsstring_from_str("png") as usize,
            0,
            0,
        );
    }
    let Some(p) = nsstring_to_string(path).filter(|s| !s.is_empty()) else {
        return std::ptr::null_mut();
    };
    let Ok(bytes) = std::fs::read(&p) else {
        return std::ptr::null_mut();
    };
    let Some(decoded) = obuntu_bridge_cg::image_decode::decode_image(&bytes) else {
        return std::ptr::null_mut();
    };
    let (w, h) = (decoded.width, decoded.height);
    let cg = CGImage { width: w, height: h, rgba: decoded.rgba };
    let cg_ptr = Box::into_raw(Box::new(cg)) as usize;
    make_uiimage(cg_ptr, w as f64, h as f64, 1.0)
}

extern "C-unwind" fn ui_image_cgimage(obj: Id, _sel: Sel) -> Id {
    store()
        .lock()
        .unwrap()
        .images
        .get(&(obj as usize))
        .map(|i| i.cg_image as Id)
        .unwrap_or(std::ptr::null_mut())
}

extern "C-unwind" fn ui_image_size(obj: Id, _sel: Sel) -> CGSize {
    store()
        .lock()
        .unwrap()
        .images
        .get(&(obj as usize))
        .map(|i| CGSize { width: i.width, height: i.height })
        .unwrap_or(CGSize { width: 0.0, height: 0.0 })
}

extern "C-unwind" fn ui_image_scale(obj: Id, _sel: Sel) -> f64 {
    store()
        .lock()
        .unwrap()
        .images
        .get(&(obj as usize))
        .map(|i| i.scale)
        .unwrap_or(1.0)
}

// ---------------------------------------------------------------------------
// UIView & UIWindow
// ---------------------------------------------------------------------------

fn ensure_view_state(st: &mut UIKitStore, ptr: usize) -> &mut UIViewState {
    st.views.entry(ptr).or_default()
}

extern "C-unwind" fn ui_view_init(obj: Id, _sel: Sel) -> Id {
    if !obj.is_null() {
        let mut st = store().lock().unwrap();
        ensure_view_state(&mut st, obj as usize);
    }
    obj
}

extern "C-unwind" fn ui_view_init_with_frame(obj: Id, _sel: Sel) -> Id {
    if !obj.is_null() {
        let (_, r) = take_app_msg_fp_and_rect();
        let frame = CGRect::new(r[0], r[1], r[2], r[3]);
        let mut st = store().lock().unwrap();
        let v = ensure_view_state(&mut st, obj as usize);
        v.frame = frame;
        v.bounds = CGRect::new(0.0, 0.0, frame.size.width, frame.size.height);
    }
    obj
}

extern "C-unwind" fn ui_view_layer_class(_cls: Id, _sel: Sel) -> Id {
    cls_by_name("CALayer") as Id
}

extern "C-unwind" fn ui_view_layer(obj: Id, _sel: Sel) -> Id {
    let existing = store()
        .lock()
        .unwrap()
        .views
        .get(&(obj as usize))
        .map(|v| v.layer)
        .unwrap_or(0);
    if existing != 0 {
        return existing as Id;
    }
    let cls = object_getClass(obj) as Id;
    let layer_cls = send(cls, "layerClass", 0, 0, 0, 0);
    let layer = if !layer_cls.is_null() {
        let inst = class_createInstance(layer_cls as *const ObjcClass, 0);
        send(inst, "init", 0, 0, 0, 0)
    } else {
        new_instance("CALayer")
    };
    let mut st = store().lock().unwrap();
    ensure_view_state(&mut st, obj as usize).layer = layer as usize;
    layer
}

extern "C-unwind" fn ui_view_frame(obj: Id, _sel: Sel) -> CGRect {
    store()
        .lock()
        .unwrap()
        .views
        .get(&(obj as usize))
        .map(|v| v.frame)
        .unwrap_or_else(|| CGRect::new(0.0, 0.0, 390.0, 844.0))
}

extern "C-unwind" fn ui_view_set_frame(obj: Id, _sel: Sel) {
    let (_, r) = take_app_msg_fp_and_rect();
    let frame = CGRect::new(r[0], r[1], r[2], r[3]);
    let mut st = store().lock().unwrap();
    let v = ensure_view_state(&mut st, obj as usize);
    v.frame = frame;
    v.bounds.size = frame.size;
    v.needs_layout = true;
}

extern "C-unwind" fn ui_view_bounds(obj: Id, _sel: Sel) -> CGRect {
    store()
        .lock()
        .unwrap()
        .views
        .get(&(obj as usize))
        .map(|v| v.bounds)
        .unwrap_or_else(|| CGRect::new(0.0, 0.0, 390.0, 844.0))
}

extern "C-unwind" fn ui_view_set_bounds(obj: Id, _sel: Sel) {
    let (_, r) = take_app_msg_fp_and_rect();
    let mut st = store().lock().unwrap();
    ensure_view_state(&mut st, obj as usize).bounds = CGRect::new(r[0], r[1], r[2], r[3]);
}

extern "C-unwind" fn ui_view_center(obj: Id, _sel: Sel) -> CGPoint {
    store()
        .lock()
        .unwrap()
        .views
        .get(&(obj as usize))
        .map(|v| CGPoint {
            x: v.frame.origin.x + v.frame.size.width * 0.5,
            y: v.frame.origin.y + v.frame.size.height * 0.5,
        })
        .unwrap_or(CGPoint { x: 195.0, y: 422.0 })
}

extern "C-unwind" fn ui_view_safe_area_insets(_obj: Id, _sel: Sel) -> UIEdgeInsets {
    UIEdgeInsets { top: 44.0, left: 0.0, bottom: 34.0, right: 0.0 }
}

extern "C-unwind" fn ui_view_background_color(obj: Id, _sel: Sel) -> Id {
    store()
        .lock()
        .unwrap()
        .views
        .get(&(obj as usize))
        .map(|v| v.background_color as Id)
        .unwrap_or(std::ptr::null_mut())
}

extern "C-unwind" fn ui_view_set_background_color(obj: Id, _sel: Sel, color: Id) {
    let mut st = store().lock().unwrap();
    ensure_view_state(&mut st, obj as usize).background_color = color as usize;
}

extern "C-unwind" fn ui_view_alpha(obj: Id, _sel: Sel) -> f64 {
    store().lock().unwrap().views.get(&(obj as usize)).map(|v| v.alpha).unwrap_or(1.0)
}

extern "C-unwind" fn ui_view_set_alpha(obj: Id, _sel: Sel) {
    let (fp, _) = take_app_msg_fp_and_rect();
    let mut st = store().lock().unwrap();
    ensure_view_state(&mut st, obj as usize).alpha = fp[0];
}

extern "C-unwind" fn ui_view_is_hidden(obj: Id, _sel: Sel) -> usize {
    usize::from(store().lock().unwrap().views.get(&(obj as usize)).map(|v| v.hidden).unwrap_or(false))
}

extern "C-unwind" fn ui_view_set_hidden(obj: Id, _sel: Sel, h: usize) {
    let mut st = store().lock().unwrap();
    ensure_view_state(&mut st, obj as usize).hidden = h != 0;
}

extern "C-unwind" fn ui_view_tag(obj: Id, _sel: Sel) -> isize {
    store().lock().unwrap().views.get(&(obj as usize)).map(|v| v.tag).unwrap_or(0)
}

extern "C-unwind" fn ui_view_set_tag(obj: Id, _sel: Sel, tag: isize) {
    let mut st = store().lock().unwrap();
    ensure_view_state(&mut st, obj as usize).tag = tag;
}

extern "C-unwind" fn ui_view_clips_to_bounds(obj: Id, _sel: Sel) -> usize {
    usize::from(store().lock().unwrap().views.get(&(obj as usize)).map(|v| v.clips_to_bounds).unwrap_or(false))
}

extern "C-unwind" fn ui_view_set_clips_to_bounds(obj: Id, _sel: Sel, flag: usize) {
    let mut st = store().lock().unwrap();
    ensure_view_state(&mut st, obj as usize).clips_to_bounds = flag != 0;
}

extern "C-unwind" fn ui_view_user_interaction(obj: Id, _sel: Sel) -> usize {
    usize::from(
        store()
            .lock()
            .unwrap()
            .views
            .get(&(obj as usize))
            .map(|v| v.user_interaction_enabled)
            .unwrap_or(true),
    )
}

extern "C-unwind" fn ui_view_set_user_interaction(obj: Id, _sel: Sel, flag: usize) {
    let mut st = store().lock().unwrap();
    ensure_view_state(&mut st, obj as usize).user_interaction_enabled = flag != 0;
}

extern "C-unwind" fn ui_view_content_scale(obj: Id, _sel: Sel) -> f64 {
    store()
        .lock()
        .unwrap()
        .views
        .get(&(obj as usize))
        .map(|v| v.content_scale_factor)
        .unwrap_or(2.0)
}

extern "C-unwind" fn ui_view_set_content_scale(obj: Id, _sel: Sel) {
    let (fp, _) = take_app_msg_fp_and_rect();
    let mut st = store().lock().unwrap();
    ensure_view_state(&mut st, obj as usize).content_scale_factor = fp[0];
}

extern "C-unwind" fn ui_view_add_subview(obj: Id, _sel: Sel, sub: Id) {
    if obj.is_null() || sub.is_null() || obj == sub {
        return;
    }
    let mut st = store().lock().unwrap();
    let prev = st.views.get(&(sub as usize)).map(|v| v.superview).unwrap_or(0);
    if prev != 0 {
        if let Some(p) = st.views.get_mut(&prev) {
            p.subviews.retain(|&x| x != sub as usize);
        }
    }
    ensure_view_state(&mut st, sub as usize).superview = obj as usize;
    let parent = ensure_view_state(&mut st, obj as usize);
    if !parent.subviews.contains(&(sub as usize)) {
        parent.subviews.push(sub as usize);
    }
}

extern "C-unwind" fn ui_view_remove_from_superview(obj: Id, _sel: Sel) {
    if obj.is_null() {
        return;
    }
    let mut st = store().lock().unwrap();
    let prev = st.views.get(&(obj as usize)).map(|v| v.superview).unwrap_or(0);
    if prev != 0 {
        if let Some(p) = st.views.get_mut(&prev) {
            p.subviews.retain(|&x| x != obj as usize);
        }
    }
    if let Some(v) = st.views.get_mut(&(obj as usize)) {
        v.superview = 0;
    }
}

extern "C-unwind" fn ui_view_superview(obj: Id, _sel: Sel) -> Id {
    store()
        .lock()
        .unwrap()
        .views
        .get(&(obj as usize))
        .map(|v| v.superview as Id)
        .unwrap_or(std::ptr::null_mut())
}

extern "C-unwind" fn ui_view_subviews(obj: Id, _sel: Sel) -> Id {
    let subs = store()
        .lock()
        .unwrap()
        .views
        .get(&(obj as usize))
        .map(|v| v.subviews.clone())
        .unwrap_or_default();
    let arr_cls = cls_by_name("NSMutableArray") as Id;
    let arr = send(arr_cls, "array", 0, 0, 0, 0);
    for s in subs {
        send(arr, "addObject:", s, 0, 0, 0);
    }
    arr
}

extern "C-unwind" fn ui_view_set_needs_display(obj: Id, _sel: Sel) {
    let mut st = store().lock().unwrap();
    ensure_view_state(&mut st, obj as usize).needs_display = true;
}

extern "C-unwind" fn ui_view_set_needs_layout(obj: Id, _sel: Sel) {
    let mut st = store().lock().unwrap();
    ensure_view_state(&mut st, obj as usize).needs_layout = true;
}

extern "C-unwind" fn ui_view_layout_subviews(_obj: Id, _sel: Sel) {}
extern "C-unwind" fn ui_view_draw_rect(_obj: Id, _sel: Sel) {}

extern "C-unwind" fn ui_window_root_vc(obj: Id, _sel: Sel) -> Id {
    store()
        .lock()
        .unwrap()
        .views
        .get(&(obj as usize))
        .map(|v| v.root_vc as Id)
        .unwrap_or(std::ptr::null_mut())
}

extern "C-unwind" fn ui_window_set_root_vc(obj: Id, _sel: Sel, vc: Id) {
    {
        let mut st = store().lock().unwrap();
        ensure_view_state(&mut st, obj as usize).root_vc = vc as usize;
    }
    if !vc.is_null() {
        let root_view = send(vc, "view", 0, 0, 0, 0);
        if !root_view.is_null() {
            send(obj, "addSubview:", root_view as usize, 0, 0, 0);
        }
        send(vc, "viewWillAppear:", 0, 0, 0, 0);
        send(vc, "viewDidAppear:", 0, 0, 0, 0);
    }
}

fn is_kind_of(obj: Id, target_name: &str) -> bool {
    if obj.is_null() {
        return false;
    }
    let mut cls = object_getClass(obj);
    let mut depth = 0;
    while !cls.is_null() && depth < 32 {
        let name_ptr = class_getName(cls);
        if !name_ptr.is_null() {
            if let Ok(name) = unsafe { CStr::from_ptr(name_ptr) }.to_str() {
                if name == target_name {
                    return true;
                }
            }
        }
        cls = class_getSuperclass(cls);
        depth += 1;
    }
    false
}

fn host_view_ui_window(ns_view: Id) -> usize {
    let st = store().lock().unwrap();
    st.views
        .iter()
        .find(|(_, v)| v.ns_window != 0 && send(v.ns_window as Id, "contentView", 0, 0, 0, 0) == ns_view)
        .map(|(&k, _)| k)
        .unwrap_or(st.key_window)
}

extern "C-unwind" fn uikit_host_view_is_flipped(_ns_view: Id, _sel: Sel) -> usize {
    1
}

extern "C-unwind" fn uikit_host_view_mouse_down(ns_view: Id, _sel: Sel, ns_event: Id) {
    let ui_win = host_view_ui_window(ns_view);
    if ui_win == 0 {
        return;
    }
    let (x, y) = extract_ns_event_location(ns_view, ns_event);
    let _ = dispatch_touch_point(ui_win as Id, x, y, 0);
}

extern "C-unwind" fn uikit_host_view_mouse_dragged(ns_view: Id, _sel: Sel, ns_event: Id) {
    let ui_win = host_view_ui_window(ns_view);
    if ui_win == 0 {
        return;
    }
    let (x, y) = extract_ns_event_location(ns_view, ns_event);
    let _ = dispatch_touch_point(ui_win as Id, x, y, 1);
}

extern "C-unwind" fn uikit_host_view_mouse_up(ns_view: Id, _sel: Sel, ns_event: Id) {
    let ui_win = host_view_ui_window(ns_view);
    if ui_win == 0 {
        return;
    }
    let (x, y) = extract_ns_event_location(ns_view, ns_event);
    let _ = dispatch_touch_point(ui_win as Id, x, y, 3);
}

fn extract_ns_event_location(_ns_view: Id, ns_event: Id) -> (f64, f64) {
    if ns_event.is_null() {
        return (0.0, 0.0);
    }
    let f: extern "C-unwind" fn(Id, Sel) -> CGPoint =
        unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    let pt = f(ns_event, intern_sel("locationInWindow"));
    (pt.x, pt.y)
}

extern "C-unwind" fn uikit_host_view_draw_rect(ns_view: Id, _sel: Sel) {
    let ui_win = host_view_ui_window(ns_view);
    if ui_win == 0 {
        return;
    }
    let ns_gc_cls = cls_by_name("NSGraphicsContext") as Id;
    let ns_gc = send(ns_gc_cls, "currentContext", 0, 0, 0, 0);
    let cg_ctx = send(ns_gc, "CGContext", 0, 0, 0, 0);
    if cg_ctx.is_null() {
        return;
    }
    render_uiview_tree(ui_win, cg_ctx, 0.0, 0.0);
}

fn render_uiview_tree(view_ptr: usize, cg_ctx: Id, origin_x: f64, origin_y: f64) {
    let snap = {
        let st = store().lock().unwrap();
        let Some(v) = st.views.get(&view_ptr) else { return };
        if v.hidden || v.alpha <= 0.0 {
            return;
        }
        let bg = st.colors.get(&v.background_color).copied();
        let fg = st
            .colors
            .get(&v.text_color)
            .copied()
            .unwrap_or(Rgba { r: 0.96, g: 0.97, b: 0.99, a: 1.0 });
        let (font_family, font_size) = st
            .fonts
            .get(&v.font)
            .map(|f| (f.family.clone(), f.point_size))
            .unwrap_or_else(|| ("Sans".to_string(), 17.0));
        let btn_title = v.button_titles.get(&0).cloned().unwrap_or_default();
        let cg_image = st
            .images
            .get(&v.image)
            .map(|img| img.cg_image)
            .unwrap_or(0);
        let layer_ptr = v.layer;
        (
            v.frame,
            v.alpha,
            bg,
            fg,
            font_family,
            font_size,
            v.text.clone(),
            v.placeholder.clone(),
            v.border_style,
            btn_title,
            cg_image,
            layer_ptr,
            v.switch_on,
            v.slider_value,
            v.slider_min,
            v.slider_max,
            v.progress,
            v.animating,
            v.segments.clone(),
            v.selected_segment,
            v.content_offset,
            v.subviews.clone(),
        )
    };
    let (
        frame,
        alpha,
        bg,
        fg,
        font_family,
        font_size,
        text,
        placeholder,
        border_style,
        btn_title,
        cg_image,
        layer_ptr,
        switch_on,
        slider_value,
        slider_min,
        slider_max,
        progress,
        animating,
        segments,
        selected_segment,
        content_offset,
        subviews,
    ) = snap;
    let x = origin_x + frame.origin.x;
    let y = origin_y + frame.origin.y;
    let rect = CGRect::new(x, y, frame.size.width, frame.size.height);
    let obj = view_ptr as Id;

    if let Some(c) = bg {
        if c.a > 0.0 {
            let ctx = unsafe { &mut *(cg_ctx as *mut CGContext) };
            ctx.set_rgb_fill_color(c.r as f32, c.g as f32, c.b as f32, (c.a * alpha) as f32);
            ctx.fill_rect(rect);
        }
    } else if layer_ptr != 0 {
        let layer_bg = send(layer_ptr as Id, "backgroundColor", 0, 0, 0, 0);
        if !layer_bg.is_null() {
            let cg = unsafe { &*(layer_bg as *const CGColor) };
            if cg.a > 0.0 {
                let ctx = unsafe { &mut *(cg_ctx as *mut CGContext) };
                ctx.set_rgb_fill_color(cg.r, cg.g, cg.b, cg.a * (alpha as f32));
                ctx.fill_rect(rect);
            }
        }
    }

    // Native Metal -> SPIR-V -> Vulkan 1.3 CAMetalLayer compositing inside UIView
    if layer_ptr != 0 {
        if let Some((pw, ph, rgba)) = obuntu_bridge_gpu::metal::latest_presented_frame(layer_ptr) {
            if pw > 0 && ph > 0 && rgba.len() >= (pw as usize) * (ph as usize) * 4 {
                let ctx = unsafe { &mut *(cg_ctx as *mut CGContext) };
                let gpu_img = CGImage { width: pw, height: ph, rgba };
                ctx.draw_image(rect, &gpu_img);
            }
        }
        // CALayer borderWidth + borderColor rendering
        let get_f64: extern "C-unwind" fn(Id, Sel) -> f64 =
            unsafe { std::mem::transmute(objc_msgSend as *const ()) };
        let bw = get_f64(layer_ptr as Id, intern_sel("borderWidth"));
        if bw > 0.0 && bw.is_finite() {
            let bc = send(layer_ptr as Id, "borderColor", 0, 0, 0, 0);
            let ctx = unsafe { &mut *(cg_ctx as *mut CGContext) };
            if !bc.is_null() {
                let cg = unsafe { &*(bc as *const CGColor) };
                ctx.set_rgb_stroke_color(cg.r, cg.g, cg.b, cg.a * (alpha as f32));
            } else {
                ctx.set_rgb_stroke_color(0.0, 0.0, 0.0, alpha as f32);
            }
            ctx.set_line_width(bw);
            ctx.stroke_rect(rect);
        }
    }

    // Native CoreGraphics UIImageView blitting
    if cg_image != 0 {
        let ctx = unsafe { &mut *(cg_ctx as *mut CGContext) };
        let img = unsafe { &*(cg_image as *const CGImage) };
        ctx.draw_image(rect, img);
    }

    // Native CoreGraphics rendering for UISwitch, UISlider, and UITextField
    if is_kind_of(obj, "UISwitch") {
        let ctx = unsafe { &mut *(cg_ctx as *mut CGContext) };
        let w = frame.size.width.max(51.0);
        let h = frame.size.height.max(31.0);
        if switch_on {
            ctx.set_rgb_fill_color(0.20, 0.78, 0.35, alpha as f32); // iOS systemGreen
        } else {
            ctx.set_rgb_fill_color(0.39, 0.39, 0.40, alpha as f32); // iOS inactive gray
        }
        ctx.fill_rect(CGRect::new(x, y, w, h));
        let pad = 2.0;
        let thumb_d = (h - pad * 2.0).max(8.0);
        let thumb_x = if switch_on { x + w - thumb_d - pad } else { x + pad };
        ctx.set_rgb_fill_color(1.0, 1.0, 1.0, alpha as f32);
        ctx.fill_ellipse_in_rect(CGRect::new(thumb_x, y + pad, thumb_d, thumb_d));
    } else if is_kind_of(obj, "UISlider") {
        let ctx = unsafe { &mut *(cg_ctx as *mut CGContext) };
        let w = frame.size.width.max(40.0);
        let h = frame.size.height.max(24.0);
        let span = (slider_max - slider_min).max(1e-6);
        let norm = ((slider_value - slider_min) / span).clamp(0.0, 1.0);
        let track_h = 4.0;
        let track_y = y + (h - track_h) * 0.5;
        ctx.set_rgb_fill_color(0.45, 0.45, 0.48, alpha as f32);
        ctx.fill_rect(CGRect::new(x, track_y, w, track_h));
        ctx.set_rgb_fill_color(0.04, 0.52, 1.0, alpha as f32); // iOS systemBlue
        ctx.fill_rect(CGRect::new(x, track_y, w * norm, track_h));
        let thumb_d = (h * 0.75).clamp(12.0, 26.0);
        let thumb_x = (x + w * norm - thumb_d * 0.5).clamp(x, x + w - thumb_d);
        let thumb_y = y + (h - thumb_d) * 0.5;
        ctx.set_rgb_fill_color(1.0, 1.0, 1.0, alpha as f32);
        ctx.fill_ellipse_in_rect(CGRect::new(thumb_x, thumb_y, thumb_d, thumb_d));
    } else if is_kind_of(obj, "UITextField") && border_style != 0 {
        let ctx = unsafe { &mut *(cg_ctx as *mut CGContext) };
        if bg.is_none() {
            ctx.set_rgb_fill_color(0.14, 0.16, 0.21, alpha as f32);
            ctx.fill_rect(rect);
        }
        ctx.set_rgb_stroke_color(0.45, 0.50, 0.60, alpha as f32);
        ctx.set_line_width(1.5);
        ctx.stroke_rect(rect);
    } else if is_kind_of(obj, "UIProgressView") {
        let ctx = unsafe { &mut *(cg_ctx as *mut CGContext) };
        let w = frame.size.width.max(20.0);
        let h = frame.size.height.clamp(4.0, 12.0);
        let py = y + (frame.size.height - h) * 0.5;
        ctx.set_rgb_fill_color(0.32, 0.34, 0.38, alpha as f32);
        ctx.fill_rect(CGRect::new(x, py, w, h));
        ctx.set_rgb_fill_color(0.04, 0.52, 1.0, alpha as f32);
        ctx.fill_rect(CGRect::new(x, py, w * (progress.clamp(0.0, 1.0) as f64), h));
    } else if is_kind_of(obj, "UIActivityIndicatorView") && animating {
        let ctx = unsafe { &mut *(cg_ctx as *mut CGContext) };
        let d = frame.size.width.min(frame.size.height).clamp(14.0, 36.0);
        let cx = x + (frame.size.width - d) * 0.5;
        let cy = y + (frame.size.height - d) * 0.5;
        ctx.set_rgb_stroke_color(fg.r as f32, fg.g as f32, fg.b as f32, (fg.a * alpha) as f32);
        ctx.set_line_width(2.5);
        ctx.stroke_rect(CGRect::new(cx, cy, d, d));
    } else if is_kind_of(obj, "UISegmentedControl") && !segments.is_empty() {
        let ctx = unsafe { &mut *(cg_ctx as *mut CGContext) };
        ctx.set_rgb_fill_color(0.16, 0.18, 0.23, alpha as f32);
        ctx.fill_rect(rect);
        let seg_w = frame.size.width / (segments.len() as f64);
        for (i, seg_title) in segments.iter().enumerate() {
            let sx = x + (i as f64) * seg_w;
            if i as isize == selected_segment {
                ctx.set_rgb_fill_color(0.04, 0.52, 1.0, alpha as f32);
                ctx.fill_rect(CGRect::new(sx + 2.0, y + 2.0, (seg_w - 4.0).max(2.0), (frame.size.height - 4.0).max(2.0)));
            }
            if !seg_title.is_empty() {
                let baseline_y = y + ((frame.size.height + 14.0) * 0.5).min(frame.size.height - 4.0);
                obuntu_bridge_cg::draw_text_in_context(
                    ctx,
                    seg_title,
                    &font_family,
                    14.0,
                    [0.96, 0.97, 0.99, alpha as f32],
                    sx + 8.0,
                    baseline_y,
                );
            }
        }
    }

    // Push CGContext onto the UIKit UIGraphics stack and invoke guest `drawRect:`!
    ui_graphics_push_context(cg_ctx);
    set_app_msg_fp_and_rect(
        [0.0, 0.0, frame.size.width, frame.size.height],
        [0.0, 0.0, frame.size.width, frame.size.height],
    );
    send(obj, "drawRect:", 0, 0, 0, 0);
    ui_graphics_pop_context();

    // Render UILabel / UIButton / UITextField text (or dimmed placeholder)
    let (display_text, text_rgba) = if !text.is_empty() {
        (text.as_str(), [fg.r as f32, fg.g as f32, fg.b as f32, (fg.a * alpha) as f32])
    } else if !btn_title.is_empty() {
        (btn_title.as_str(), [fg.r as f32, fg.g as f32, fg.b as f32, (fg.a * alpha) as f32])
    } else if !placeholder.is_empty() {
        (placeholder.as_str(), [0.60, 0.64, 0.72, (0.85 * alpha) as f32])
    } else {
        ("", [0.0; 4])
    };
    if !display_text.is_empty() {
        let ctx = unsafe { &mut *(cg_ctx as *mut CGContext) };
        let baseline_y = y + ((frame.size.height + font_size) * 0.5).min(frame.size.height - 4.0);
        obuntu_bridge_cg::draw_text_in_context(
            ctx,
            display_text,
            &font_family,
            font_size,
            text_rgba,
            x + 12.0,
            baseline_y,
        );
    }

    let child_ox = x - content_offset.x;
    let child_oy = y - content_offset.y;
    for sub in subviews {
        render_uiview_tree(sub, cg_ctx, child_ox, child_oy);
    }
}

extern "C-unwind" fn ui_window_make_key_and_visible(obj: Id, _sel: Sel) {
    let (frame, existing_ns_win) = {
        let mut st = store().lock().unwrap();
        st.key_window = obj as usize;
        if !st.windows.contains(&(obj as usize)) {
            st.windows.push(obj as usize);
        }
        let v = ensure_view_state(&mut st, obj as usize);
        v.hidden = false;
        (v.frame, v.ns_window)
    };
    // Back the UIWindow with a real native NSWindow + OsmundUIKitHostView (Linux Wayland / Windows Win32 / Mobile)
    if existing_ns_win == 0 {
        let ns_win_cls = cls_by_name("NSWindow") as Id;
        if !ns_win_cls.is_null() {
            let w = frame.size.width.max(320.0);
            let h = frame.size.height.max(480.0);
            let alloc = send(ns_win_cls, "alloc", 0, 0, 0, 0);
            obuntu_abi_objc::dispatch::set_app_msg_fp_and_rect([0.0, 0.0, w, h], [0.0, 0.0, w, h]);
            let ns_win = send(alloc, "initWithContentRect:styleMask:backing:defer:", 3, 2, 0, 0);
            if !ns_win.is_null() {
                let host_view = new_instance("OsmundUIKitHostView");
                if !host_view.is_null() {
                    obuntu_abi_objc::dispatch::set_app_msg_fp_and_rect([0.0, 0.0, w, h], [0.0, 0.0, w, h]);
                    let host_view = send(host_view, "initWithFrame:", 0, 0, 0, 0);
                    send(ns_win, "setContentView:", host_view as usize, 0, 0, 0);
                }
                send(ns_win, "setTitle:", nsstring_from_str("OSmund iOS App") as usize, 0, 0, 0);
                send(ns_win, "makeKeyAndOrderFront:", 0, 0, 0, 0);
                let mut st = store().lock().unwrap();
                ensure_view_state(&mut st, obj as usize).ns_window = ns_win as usize;
            }
        }
    }
}

// ---------------------------------------------------------------------------
// UIViewController, UINavigationController, UITabBarController
// ---------------------------------------------------------------------------

fn ensure_vc_state(st: &mut UIKitStore, ptr: usize) -> &mut UIViewControllerState {
    st.controllers.entry(ptr).or_default()
}

extern "C-unwind" fn ui_vc_view(obj: Id, _sel: Sel) -> Id {
    let (loaded, existing) = {
        let st = store().lock().unwrap();
        st.controllers
            .get(&(obj as usize))
            .map(|c| (c.view_loaded, c.view))
            .unwrap_or((false, 0))
    };
    if loaded && existing != 0 {
        return existing as Id;
    }
    send(obj, "loadView", 0, 0, 0, 0);
    let view = {
        let mut st = store().lock().unwrap();
        let c = ensure_vc_state(&mut st, obj as usize);
        if c.view == 0 {
            let v = new_instance("UIView");
            c.view = v as usize;
        }
        c.view_loaded = true;
        c.view as Id
    };
    send(obj, "viewDidLoad", 0, 0, 0, 0);
    view
}

extern "C-unwind" fn ui_vc_set_view(obj: Id, _sel: Sel, view: Id) {
    let mut st = store().lock().unwrap();
    let c = ensure_vc_state(&mut st, obj as usize);
    c.view = view as usize;
    c.view_loaded = !view.is_null();
}

extern "C-unwind" fn ui_vc_load_view(obj: Id, _sel: Sel) {
    let mut st = store().lock().unwrap();
    let c = ensure_vc_state(&mut st, obj as usize);
    if c.view == 0 {
        c.view = new_instance("UIView") as usize;
    }
}

extern "C-unwind" fn ui_vc_noop(_obj: Id, _sel: Sel) {}

extern "C-unwind" fn ui_vc_title(obj: Id, _sel: Sel) -> Id {
    let s = store()
        .lock()
        .unwrap()
        .controllers
        .get(&(obj as usize))
        .map(|c| c.title.clone())
        .unwrap_or_default();
    nsstring_from_str(&s)
}

extern "C-unwind" fn ui_vc_set_title(obj: Id, _sel: Sel, title: Id) {
    let s = nsstring_to_string(title).unwrap_or_default();
    let mut st = store().lock().unwrap();
    ensure_vc_state(&mut st, obj as usize).title = s;
}

extern "C-unwind" fn ui_vc_nav(obj: Id, _sel: Sel) -> Id {
    store()
        .lock()
        .unwrap()
        .controllers
        .get(&(obj as usize))
        .map(|c| c.navigation_controller as Id)
        .unwrap_or(std::ptr::null_mut())
}

extern "C-unwind" fn ui_vc_tab_bar(obj: Id, _sel: Sel) -> Id {
    store()
        .lock()
        .unwrap()
        .controllers
        .get(&(obj as usize))
        .map(|c| c.tab_bar_controller as Id)
        .unwrap_or(std::ptr::null_mut())
}

extern "C-unwind" fn ui_vc_presented(obj: Id, _sel: Sel) -> Id {
    store()
        .lock()
        .unwrap()
        .controllers
        .get(&(obj as usize))
        .map(|c| c.presented as Id)
        .unwrap_or(std::ptr::null_mut())
}

extern "C-unwind" fn ui_vc_presenting(obj: Id, _sel: Sel) -> Id {
    store()
        .lock()
        .unwrap()
        .controllers
        .get(&(obj as usize))
        .map(|c| c.presenting as Id)
        .unwrap_or(std::ptr::null_mut())
}

extern "C-unwind" fn ui_vc_present(obj: Id, _sel: Sel, vc: Id, _animated: usize, _completion: Id) {
    if obj.is_null() || vc.is_null() {
        return;
    }
    {
        let mut st = store().lock().unwrap();
        ensure_vc_state(&mut st, obj as usize).presented = vc as usize;
        ensure_vc_state(&mut st, vc as usize).presenting = obj as usize;
    }
    let _ = send(vc, "view", 0, 0, 0, 0);
    send(vc, "viewWillAppear:", 0, 0, 0, 0);
    send(vc, "viewDidAppear:", 0, 0, 0, 0);
}

extern "C-unwind" fn ui_vc_dismiss(obj: Id, _sel: Sel, _animated: usize, _completion: Id) {
    let mut st = store().lock().unwrap();
    let presented = st.controllers.get(&(obj as usize)).map(|c| c.presented).unwrap_or(0);
    if presented != 0 {
        if let Some(p) = st.controllers.get_mut(&presented) {
            p.presenting = 0;
        }
        if let Some(c) = st.controllers.get_mut(&(obj as usize)) {
            c.presented = 0;
        }
    }
}

extern "C-unwind" fn ui_vc_add_child(obj: Id, _sel: Sel, child: Id) {
    if obj.is_null() || child.is_null() {
        return;
    }
    let mut st = store().lock().unwrap();
    let c = ensure_vc_state(&mut st, obj as usize);
    if !c.children.contains(&(child as usize)) {
        c.children.push(child as usize);
    }
}

fn sync_nav_visible_view(nav_ptr: usize) {
    let top_vc = store()
        .lock()
        .unwrap()
        .controllers
        .get(&nav_ptr)
        .and_then(|c| c.stack.last().copied())
        .unwrap_or(0);
    if top_vc == 0 {
        return;
    }
    let nav_view = send(nav_ptr as Id, "view", 0, 0, 0, 0);
    let top_view = send(top_vc as Id, "view", 0, 0, 0, 0);
    if nav_view.is_null() || top_view.is_null() {
        return;
    }
    // Detach previous children from nav_view and mount the active top VC's view below a 44px nav bar
    let old_subs = store()
        .lock()
        .unwrap()
        .views
        .get(&(nav_view as usize))
        .map(|v| v.subviews.clone())
        .unwrap_or_default();
    for s in old_subs {
        send(s as Id, "removeFromSuperview", 0, 0, 0, 0);
    }
    let nav_frame = store()
        .lock()
        .unwrap()
        .views
        .get(&(nav_view as usize))
        .map(|v| v.frame)
        .unwrap_or_else(|| CGRect::new(0.0, 0.0, 390.0, 844.0));
    let bar = new_instance("UILabel");
    let title = store()
        .lock()
        .unwrap()
        .controllers
        .get(&top_vc)
        .map(|c| c.title.clone())
        .unwrap_or_default();
    {
        let mut st = store().lock().unwrap();
        let bs = ensure_view_state(&mut st, bar as usize);
        bs.frame = CGRect::new(0.0, 0.0, nav_frame.size.width, 44.0);
        bs.bounds = CGRect::new(0.0, 0.0, nav_frame.size.width, 44.0);
        bs.text = title;
        let tv = ensure_view_state(&mut st, top_view as usize);
        tv.frame = CGRect::new(0.0, 44.0, nav_frame.size.width, (nav_frame.size.height - 44.0).max(0.0));
        tv.bounds = CGRect::new(0.0, 0.0, nav_frame.size.width, (nav_frame.size.height - 44.0).max(0.0));
    }
    let bar_bg = send(cls_by_name("UIColor") as Id, "secondarySystemBackgroundColor", 0, 0, 0, 0);
    send(bar, "setBackgroundColor:", bar_bg as usize, 0, 0, 0);
    send(nav_view, "addSubview:", bar as usize, 0, 0, 0);
    send(nav_view, "addSubview:", top_view as usize, 0, 0, 0);
}

extern "C-unwind" fn ui_nav_init_root(obj: Id, _sel: Sel, root: Id) -> Id {
    if !obj.is_null() && !root.is_null() {
        {
            let mut st = store().lock().unwrap();
            ensure_vc_state(&mut st, root as usize).navigation_controller = obj as usize;
            let nav = ensure_vc_state(&mut st, obj as usize);
            nav.stack.clear();
            nav.stack.push(root as usize);
        }
        sync_nav_visible_view(obj as usize);
    }
    obj
}

extern "C-unwind" fn ui_nav_push(obj: Id, _sel: Sel, vc: Id, _animated: usize) {
    if obj.is_null() || vc.is_null() {
        return;
    }
    {
        let mut st = store().lock().unwrap();
        ensure_vc_state(&mut st, vc as usize).navigation_controller = obj as usize;
        ensure_vc_state(&mut st, obj as usize).stack.push(vc as usize);
    }
    sync_nav_visible_view(obj as usize);
    send(vc, "viewWillAppear:", 0, 0, 0, 0);
    send(vc, "viewDidAppear:", 0, 0, 0, 0);
}

extern "C-unwind" fn ui_nav_pop(obj: Id, _sel: Sel, _animated: usize) -> Id {
    let popped = {
        let mut st = store().lock().unwrap();
        let nav = ensure_vc_state(&mut st, obj as usize);
        if nav.stack.len() > 1 {
            nav.stack.pop().unwrap_or(0) as Id
        } else {
            std::ptr::null_mut()
        }
    };
    if !popped.is_null() {
        sync_nav_visible_view(obj as usize);
    }
    popped
}

extern "C-unwind" fn ui_nav_top(obj: Id, _sel: Sel) -> Id {
    store()
        .lock()
        .unwrap()
        .controllers
        .get(&(obj as usize))
        .and_then(|c| c.stack.last().copied())
        .unwrap_or(0) as Id
}

fn sync_tab_visible_view(tab_ptr: usize) {
    let active_vc = store()
        .lock()
        .unwrap()
        .controllers
        .get(&tab_ptr)
        .and_then(|c| c.children.get(c.selected_index).copied())
        .unwrap_or(0);
    if active_vc == 0 {
        return;
    }
    let tab_view = send(tab_ptr as Id, "view", 0, 0, 0, 0);
    let child_view = send(active_vc as Id, "view", 0, 0, 0, 0);
    if tab_view.is_null() || child_view.is_null() {
        return;
    }
    let old_subs = store()
        .lock()
        .unwrap()
        .views
        .get(&(tab_view as usize))
        .map(|v| v.subviews.clone())
        .unwrap_or_default();
    for s in old_subs {
        send(s as Id, "removeFromSuperview", 0, 0, 0, 0);
    }
    send(tab_view, "addSubview:", child_view as usize, 0, 0, 0);
}

extern "C-unwind" fn ui_tab_selected_index(obj: Id, _sel: Sel) -> usize {
    store()
        .lock()
        .unwrap()
        .controllers
        .get(&(obj as usize))
        .map(|c| c.selected_index)
        .unwrap_or(0)
}

extern "C-unwind" fn ui_tab_set_selected_index(obj: Id, _sel: Sel, idx: usize) {
    {
        let mut st = store().lock().unwrap();
        let tab = ensure_vc_state(&mut st, obj as usize);
        if tab.children.is_empty() || idx < tab.children.len() {
            tab.selected_index = idx;
        }
    }
    sync_tab_visible_view(obj as usize);
}

extern "C-unwind" fn ui_tab_view_controllers(obj: Id, _sel: Sel) -> Id {
    let vcs = store()
        .lock()
        .unwrap()
        .controllers
        .get(&(obj as usize))
        .map(|c| c.children.clone())
        .unwrap_or_default();
    let arr_cls = cls_by_name("NSMutableArray") as Id;
    let arr = send(arr_cls, "array", 0, 0, 0, 0);
    for vc in vcs {
        send(arr, "addObject:", vc, 0, 0, 0);
    }
    arr
}

extern "C-unwind" fn ui_tab_set_view_controllers(obj: Id, _sel: Sel, ns_arr: Id) {
    let mut vcs = Vec::new();
    if !ns_arr.is_null() {
        let count = send(ns_arr, "count", 0, 0, 0, 0) as usize;
        for i in 0..count {
            let vc = send(ns_arr, "objectAtIndex:", i, 0, 0, 0);
            if !vc.is_null() {
                vcs.push(vc as usize);
            }
        }
    }
    {
        let mut st = store().lock().unwrap();
        for &vc in &vcs {
            ensure_vc_state(&mut st, vc).tab_bar_controller = obj as usize;
        }
        let tab = ensure_vc_state(&mut st, obj as usize);
        tab.children = vcs;
        if tab.selected_index >= tab.children.len() {
            tab.selected_index = 0;
        }
    }
    sync_tab_visible_view(obj as usize);
}

extern "C-unwind" fn ui_tab_selected_vc(obj: Id, _sel: Sel) -> Id {
    store()
        .lock()
        .unwrap()
        .controllers
        .get(&(obj as usize))
        .and_then(|c| c.children.get(c.selected_index).copied())
        .unwrap_or(0) as Id
}

// ---------------------------------------------------------------------------
// UIScene, UIWindowScene, UISceneSession & UISceneConfiguration (iOS 13+)
// ---------------------------------------------------------------------------

extern "C-unwind" fn ui_scene_config_create(_cls: Id, _sel: Sel, name: Id, role: Id) -> Id {
    let cfg = new_instance("UISceneConfiguration");
    if !cfg.is_null() {
        let name_s = nsstring_to_string(name).unwrap_or_else(|| "Default Configuration".to_string());
        let role_s = nsstring_to_string(role)
            .unwrap_or_else(|| "UIWindowSceneSessionRoleApplication".to_string());
        store().lock().unwrap().scene_configs.insert(
            cfg as usize,
            UISceneConfigState {
                name: name_s,
                role: role_s,
                delegate_class: 0,
            },
        );
    }
    cfg
}

extern "C-unwind" fn ui_scene_config_name(obj: Id, _sel: Sel) -> Id {
    let s = store()
        .lock()
        .unwrap()
        .scene_configs
        .get(&(obj as usize))
        .map(|c| c.name.clone())
        .unwrap_or_default();
    nsstring_from_str(&s)
}

extern "C-unwind" fn ui_scene_config_role(obj: Id, _sel: Sel) -> Id {
    let s = store()
        .lock()
        .unwrap()
        .scene_configs
        .get(&(obj as usize))
        .map(|c| c.role.clone())
        .unwrap_or_default();
    nsstring_from_str(&s)
}

extern "C-unwind" fn ui_scene_config_delegate_cls(obj: Id, _sel: Sel) -> Id {
    store()
        .lock()
        .unwrap()
        .scene_configs
        .get(&(obj as usize))
        .map(|c| c.delegate_class as Id)
        .unwrap_or(std::ptr::null_mut())
}

extern "C-unwind" fn ui_scene_config_set_delegate_cls(obj: Id, _sel: Sel, cls: Id) {
    let mut st = store().lock().unwrap();
    st.scene_configs.entry(obj as usize).or_default().delegate_class = cls as usize;
}

extern "C-unwind" fn ui_scene_session_role(obj: Id, _sel: Sel) -> Id {
    let s = store()
        .lock()
        .unwrap()
        .scene_sessions
        .get(&(obj as usize))
        .map(|s| s.role.clone())
        .unwrap_or_else(|| "UIWindowSceneSessionRoleApplication".to_string());
    nsstring_from_str(&s)
}

extern "C-unwind" fn ui_scene_session_config(obj: Id, _sel: Sel) -> Id {
    store()
        .lock()
        .unwrap()
        .scene_sessions
        .get(&(obj as usize))
        .map(|s| s.configuration as Id)
        .unwrap_or(std::ptr::null_mut())
}

extern "C-unwind" fn ui_scene_session_scene(obj: Id, _sel: Sel) -> Id {
    store()
        .lock()
        .unwrap()
        .scene_sessions
        .get(&(obj as usize))
        .map(|s| s.scene as Id)
        .unwrap_or(std::ptr::null_mut())
}

extern "C-unwind" fn ui_scene_delegate(obj: Id, _sel: Sel) -> Id {
    store()
        .lock()
        .unwrap()
        .scenes
        .get(&(obj as usize))
        .map(|s| s.delegate as Id)
        .unwrap_or(std::ptr::null_mut())
}

extern "C-unwind" fn ui_scene_set_delegate(obj: Id, _sel: Sel, del: Id) {
    let mut st = store().lock().unwrap();
    st.scenes.entry(obj as usize).or_default().delegate = del as usize;
}

extern "C-unwind" fn ui_scene_session(obj: Id, _sel: Sel) -> Id {
    store()
        .lock()
        .unwrap()
        .scenes
        .get(&(obj as usize))
        .map(|s| s.session as Id)
        .unwrap_or(std::ptr::null_mut())
}

extern "C-unwind" fn ui_scene_activation_state(obj: Id, _sel: Sel) -> isize {
    store()
        .lock()
        .unwrap()
        .scenes
        .get(&(obj as usize))
        .map(|s| s.activation_state)
        .unwrap_or(0) // UISceneActivationStateForegroundActive
}

extern "C-unwind" fn ui_window_scene_screen(_obj: Id, _sel: Sel) -> Id {
    ui_screen_main(std::ptr::null_mut(), std::ptr::null())
}

extern "C-unwind" fn ui_window_scene_windows(obj: Id, _sel: Sel) -> Id {
    let wins = store()
        .lock()
        .unwrap()
        .scenes
        .get(&(obj as usize))
        .map(|s| s.windows.clone())
        .unwrap_or_default();
    let arr_cls = cls_by_name("NSMutableArray") as Id;
    let arr = send(arr_cls, "array", 0, 0, 0, 0);
    for w in wins {
        send(arr, "addObject:", w, 0, 0, 0);
    }
    arr
}

extern "C-unwind" fn ui_window_init_with_scene(obj: Id, _sel: Sel, scene: Id) -> Id {
    if !obj.is_null() {
        let mut st = store().lock().unwrap();
        let v = ensure_view_state(&mut st, obj as usize);
        v.frame = CGRect::new(0.0, 0.0, 390.0, 844.0);
        v.bounds = CGRect::new(0.0, 0.0, 390.0, 844.0);
        if !scene.is_null() {
            let sc = st.scenes.entry(scene as usize).or_default();
            if !sc.windows.contains(&(obj as usize)) {
                sc.windows.push(obj as usize);
            }
        }
    }
    obj
}

// ---------------------------------------------------------------------------
// UILabel, UIButton, UIImageView, UISwitch, UISlider
// ---------------------------------------------------------------------------

extern "C-unwind" fn ui_label_text(obj: Id, _sel: Sel) -> Id {
    let s = store()
        .lock()
        .unwrap()
        .views
        .get(&(obj as usize))
        .map(|v| v.text.clone())
        .unwrap_or_default();
    nsstring_from_str(&s)
}

extern "C-unwind" fn ui_label_set_text(obj: Id, _sel: Sel, txt: Id) {
    let s = nsstring_to_string(txt).unwrap_or_default();
    let mut st = store().lock().unwrap();
    ensure_view_state(&mut st, obj as usize).text = s;
}

extern "C-unwind" fn ui_label_font(obj: Id, _sel: Sel) -> Id {
    store()
        .lock()
        .unwrap()
        .views
        .get(&(obj as usize))
        .map(|v| v.font as Id)
        .unwrap_or(std::ptr::null_mut())
}

extern "C-unwind" fn ui_label_set_font(obj: Id, _sel: Sel, font: Id) {
    let mut st = store().lock().unwrap();
    ensure_view_state(&mut st, obj as usize).font = font as usize;
}

extern "C-unwind" fn ui_label_text_color(obj: Id, _sel: Sel) -> Id {
    store()
        .lock()
        .unwrap()
        .views
        .get(&(obj as usize))
        .map(|v| v.text_color as Id)
        .unwrap_or(std::ptr::null_mut())
}

extern "C-unwind" fn ui_label_set_text_color(obj: Id, _sel: Sel, color: Id) {
    let mut st = store().lock().unwrap();
    ensure_view_state(&mut st, obj as usize).text_color = color as usize;
}

extern "C-unwind" fn ui_label_set_alignment(obj: Id, _sel: Sel, align: isize) {
    let mut st = store().lock().unwrap();
    ensure_view_state(&mut st, obj as usize).text_alignment = align;
}

extern "C-unwind" fn ui_label_set_lines(obj: Id, _sel: Sel, n: isize) {
    let mut st = store().lock().unwrap();
    ensure_view_state(&mut st, obj as usize).number_of_lines = n;
}

extern "C-unwind" fn ui_button_with_type(_cls: Id, _sel: Sel, _kind: isize) -> Id {
    new_instance("UIButton")
}

extern "C-unwind" fn ui_button_set_title(obj: Id, _sel: Sel, title: Id, state: usize) {
    let s = nsstring_to_string(title).unwrap_or_default();
    let mut st = store().lock().unwrap();
    ensure_view_state(&mut st, obj as usize).button_titles.insert(state, s);
}

extern "C-unwind" fn ui_button_title_for_state(obj: Id, _sel: Sel, state: usize) -> Id {
    let s = store()
        .lock()
        .unwrap()
        .views
        .get(&(obj as usize))
        .and_then(|v| v.button_titles.get(&state).or_else(|| v.button_titles.get(&0)).cloned())
        .unwrap_or_default();
    nsstring_from_str(&s)
}

extern "C-unwind" fn ui_button_set_title_color(obj: Id, _sel: Sel, color: Id, state: usize) {
    let mut st = store().lock().unwrap();
    ensure_view_state(&mut st, obj as usize)
        .button_title_colors
        .insert(state, color as usize);
}

extern "C-unwind" fn ui_control_add_target(obj: Id, _sel: Sel, target: Id, action: Sel, events: usize) {
    let mut st = store().lock().unwrap();
    ensure_view_state(&mut st, obj as usize)
        .targets
        .push((target as usize, action as usize, events));
}

extern "C-unwind" fn ui_control_send_actions(obj: Id, _sel: Sel, events: usize) {
    let targets = store()
        .lock()
        .unwrap()
        .views
        .get(&(obj as usize))
        .map(|v| v.targets.clone())
        .unwrap_or_default();
    for (target, sel_ptr, mask) in targets {
        if target != 0 && sel_ptr != 0 && (mask & events) != 0 {
            objc_msgSend(target as Id, sel_ptr as Sel, obj as usize, 0, 0, 0);
        }
    }
}

extern "C-unwind" fn ui_imageview_image(obj: Id, _sel: Sel) -> Id {
    store()
        .lock()
        .unwrap()
        .views
        .get(&(obj as usize))
        .map(|v| v.image as Id)
        .unwrap_or(std::ptr::null_mut())
}

extern "C-unwind" fn ui_imageview_set_image(obj: Id, _sel: Sel, img: Id) {
    let mut st = store().lock().unwrap();
    ensure_view_state(&mut st, obj as usize).image = img as usize;
}

extern "C-unwind" fn ui_switch_is_on(obj: Id, _sel: Sel) -> usize {
    usize::from(store().lock().unwrap().views.get(&(obj as usize)).map(|v| v.switch_on).unwrap_or(false))
}

extern "C-unwind" fn ui_switch_set_on(obj: Id, _sel: Sel, on: usize) {
    let mut st = store().lock().unwrap();
    ensure_view_state(&mut st, obj as usize).switch_on = on != 0;
}

extern "C-unwind" fn ui_slider_value(obj: Id, _sel: Sel) -> f32 {
    store()
        .lock()
        .unwrap()
        .views
        .get(&(obj as usize))
        .map(|v| v.slider_value as f32)
        .unwrap_or(0.0)
}

extern "C-unwind" fn ui_slider_set_value(obj: Id, _sel: Sel) {
    let (fp, _) = take_app_msg_fp_and_rect();
    let mut st = store().lock().unwrap();
    let v = ensure_view_state(&mut st, obj as usize);
    v.slider_value = fp[0].clamp(v.slider_min, v.slider_max);
}

extern "C-unwind" fn ui_slider_min_value(obj: Id, _sel: Sel) -> f32 {
    store().lock().unwrap().views.get(&(obj as usize)).map(|v| v.slider_min as f32).unwrap_or(0.0)
}

extern "C-unwind" fn ui_slider_set_min_value(obj: Id, _sel: Sel) {
    let (fp, _) = take_app_msg_fp_and_rect();
    let mut st = store().lock().unwrap();
    ensure_view_state(&mut st, obj as usize).slider_min = fp[0];
}

extern "C-unwind" fn ui_slider_max_value(obj: Id, _sel: Sel) -> f32 {
    store().lock().unwrap().views.get(&(obj as usize)).map(|v| v.slider_max as f32).unwrap_or(1.0)
}

extern "C-unwind" fn ui_slider_set_max_value(obj: Id, _sel: Sel) {
    let (fp, _) = take_app_msg_fp_and_rect();
    let mut st = store().lock().unwrap();
    ensure_view_state(&mut st, obj as usize).slider_max = fp[0];
}

// ---------------------------------------------------------------------------
// UITextField, UIScrollView, UIStackView, UIGestureRecognizer & Hit-Testing
// ---------------------------------------------------------------------------

extern "C-unwind" fn ui_textfield_placeholder(obj: Id, _sel: Sel) -> Id {
    let s = store()
        .lock()
        .unwrap()
        .views
        .get(&(obj as usize))
        .map(|v| v.placeholder.clone())
        .unwrap_or_default();
    nsstring_from_str(&s)
}

extern "C-unwind" fn ui_textfield_set_placeholder(obj: Id, _sel: Sel, txt: Id) {
    let s = nsstring_to_string(txt).unwrap_or_default();
    let mut st = store().lock().unwrap();
    ensure_view_state(&mut st, obj as usize).placeholder = s;
}

extern "C-unwind" fn ui_textfield_border_style(obj: Id, _sel: Sel) -> isize {
    store().lock().unwrap().views.get(&(obj as usize)).map(|v| v.border_style).unwrap_or(3)
}

extern "C-unwind" fn ui_textfield_set_border_style(obj: Id, _sel: Sel, style: isize) {
    let mut st = store().lock().unwrap();
    ensure_view_state(&mut st, obj as usize).border_style = style;
}

extern "C-unwind" fn ui_scroll_content_size(obj: Id, _sel: Sel) -> CGSize {
    store()
        .lock()
        .unwrap()
        .views
        .get(&(obj as usize))
        .map(|v| v.content_size)
        .unwrap_or(CGSize { width: 0.0, height: 0.0 })
}

extern "C-unwind" fn ui_scroll_set_content_size(obj: Id, _sel: Sel) {
    let (fp, _) = take_app_msg_fp_and_rect();
    let mut st = store().lock().unwrap();
    ensure_view_state(&mut st, obj as usize).content_size = CGSize { width: fp[0], height: fp[1] };
}

extern "C-unwind" fn ui_scroll_content_offset(obj: Id, _sel: Sel) -> CGPoint {
    store()
        .lock()
        .unwrap()
        .views
        .get(&(obj as usize))
        .map(|v| v.content_offset)
        .unwrap_or(CGPoint { x: 0.0, y: 0.0 })
}

extern "C-unwind" fn ui_scroll_set_content_offset(obj: Id, _sel: Sel) {
    let (fp, _) = take_app_msg_fp_and_rect();
    let mut st = store().lock().unwrap();
    ensure_view_state(&mut st, obj as usize).content_offset = CGPoint { x: fp[0], y: fp[1] };
}

extern "C-unwind" fn ui_scroll_is_enabled(obj: Id, _sel: Sel) -> usize {
    usize::from(store().lock().unwrap().views.get(&(obj as usize)).map(|v| v.scroll_enabled).unwrap_or(true))
}

extern "C-unwind" fn ui_scroll_set_enabled(obj: Id, _sel: Sel, enabled: usize) {
    let mut st = store().lock().unwrap();
    ensure_view_state(&mut st, obj as usize).scroll_enabled = enabled != 0;
}

fn layout_stack_view(stack_ptr: usize) {
    let mut st = store().lock().unwrap();
    let Some(sv) = st.views.get(&stack_ptr).cloned() else { return };
    if sv.arranged_subviews.is_empty() {
        return;
    }
    let count = sv.arranged_subviews.len() as f64;
    let total_spacing = sv.stack_spacing * (count - 1.0).max(0.0);
    if sv.stack_axis == 1 {
        // Vertical stack
        let item_h = ((sv.frame.size.height - total_spacing) / count).max(0.0);
        let mut cur_y = 0.0;
        for sub in sv.arranged_subviews {
            let child = ensure_view_state(&mut st, sub);
            child.frame = CGRect::new(0.0, cur_y, sv.frame.size.width, item_h);
            child.bounds = CGRect::new(0.0, 0.0, sv.frame.size.width, item_h);
            cur_y += item_h + sv.stack_spacing;
        }
    } else {
        // Horizontal stack
        let item_w = ((sv.frame.size.width - total_spacing) / count).max(0.0);
        let mut cur_x = 0.0;
        for sub in sv.arranged_subviews {
            let child = ensure_view_state(&mut st, sub);
            child.frame = CGRect::new(cur_x, 0.0, item_w, sv.frame.size.height);
            child.bounds = CGRect::new(0.0, 0.0, item_w, sv.frame.size.height);
            cur_x += item_w + sv.stack_spacing;
        }
    }
}

extern "C-unwind" fn ui_stack_add_arranged(obj: Id, _sel: Sel, sub: Id) {
    if obj.is_null() || sub.is_null() {
        return;
    }
    ui_view_add_subview(obj, _sel, sub);
    {
        let mut st = store().lock().unwrap();
        let sv = ensure_view_state(&mut st, obj as usize);
        if !sv.arranged_subviews.contains(&(sub as usize)) {
            sv.arranged_subviews.push(sub as usize);
        }
    }
    layout_stack_view(obj as usize);
}

extern "C-unwind" fn ui_stack_remove_arranged(obj: Id, _sel: Sel, sub: Id) {
    if obj.is_null() || sub.is_null() {
        return;
    }
    {
        let mut st = store().lock().unwrap();
        if let Some(sv) = st.views.get_mut(&(obj as usize)) {
            sv.arranged_subviews.retain(|&x| x != sub as usize);
        }
    }
    layout_stack_view(obj as usize);
}

extern "C-unwind" fn ui_stack_arranged_subviews(obj: Id, _sel: Sel) -> Id {
    let subs = store()
        .lock()
        .unwrap()
        .views
        .get(&(obj as usize))
        .map(|v| v.arranged_subviews.clone())
        .unwrap_or_default();
    let arr_cls = cls_by_name("NSMutableArray") as Id;
    let arr = send(arr_cls, "array", 0, 0, 0, 0);
    for s in subs {
        send(arr, "addObject:", s, 0, 0, 0);
    }
    arr
}

extern "C-unwind" fn ui_stack_axis(obj: Id, _sel: Sel) -> isize {
    store().lock().unwrap().views.get(&(obj as usize)).map(|v| v.stack_axis).unwrap_or(0)
}

extern "C-unwind" fn ui_stack_set_axis(obj: Id, _sel: Sel, axis: isize) {
    {
        let mut st = store().lock().unwrap();
        ensure_view_state(&mut st, obj as usize).stack_axis = axis;
    }
    layout_stack_view(obj as usize);
}

extern "C-unwind" fn ui_stack_spacing(obj: Id, _sel: Sel) -> f64 {
    store().lock().unwrap().views.get(&(obj as usize)).map(|v| v.stack_spacing).unwrap_or(0.0)
}

extern "C-unwind" fn ui_stack_set_spacing(obj: Id, _sel: Sel) {
    let (fp, _) = take_app_msg_fp_and_rect();
    {
        let mut st = store().lock().unwrap();
        ensure_view_state(&mut st, obj as usize).stack_spacing = fp[0];
    }
    layout_stack_view(obj as usize);
}

extern "C-unwind" fn ui_stack_distribution(obj: Id, _sel: Sel) -> isize {
    store().lock().unwrap().views.get(&(obj as usize)).map(|v| v.stack_distribution).unwrap_or(0)
}

extern "C-unwind" fn ui_stack_set_distribution(obj: Id, _sel: Sel, dist: isize) {
    {
        let mut st = store().lock().unwrap();
        ensure_view_state(&mut st, obj as usize).stack_distribution = dist;
    }
    layout_stack_view(obj as usize);
}

extern "C-unwind" fn ui_stack_layout_subviews(obj: Id, _sel: Sel) {
    layout_stack_view(obj as usize);
}

extern "C-unwind" fn ui_gesture_init_with_target(obj: Id, _sel: Sel, target: Id, action: Sel) -> Id {
    let mut st = store().lock().unwrap();
    let g = st.gestures.entry(obj as usize).or_insert_with(|| UIGestureState {
        enabled: true,
        ..UIGestureState::default()
    });
    if !target.is_null() && !action.is_null() {
        g.targets.push((target as usize, action as usize));
    }
    obj
}

extern "C-unwind" fn ui_gesture_add_target(obj: Id, _sel: Sel, target: Id, action: Sel) {
    let _ = ui_gesture_init_with_target(obj, _sel, target, action);
}

extern "C-unwind" fn ui_gesture_view(obj: Id, _sel: Sel) -> Id {
    store()
        .lock()
        .unwrap()
        .gestures
        .get(&(obj as usize))
        .map(|g| g.view as Id)
        .unwrap_or(std::ptr::null_mut())
}

extern "C-unwind" fn ui_gesture_state(obj: Id, _sel: Sel) -> isize {
    store().lock().unwrap().gestures.get(&(obj as usize)).map(|g| g.state).unwrap_or(0)
}

extern "C-unwind" fn ui_gesture_location(obj: Id, _sel: Sel, _view: Id) -> CGPoint {
    store()
        .lock()
        .unwrap()
        .gestures
        .get(&(obj as usize))
        .map(|g| g.location)
        .unwrap_or(CGPoint { x: 0.0, y: 0.0 })
}

extern "C-unwind" fn ui_gesture_is_enabled(obj: Id, _sel: Sel) -> usize {
    usize::from(store().lock().unwrap().gestures.get(&(obj as usize)).map(|g| g.enabled).unwrap_or(true))
}

extern "C-unwind" fn ui_gesture_set_enabled(obj: Id, _sel: Sel, enabled: usize) {
    let mut st = store().lock().unwrap();
    st.gestures.entry(obj as usize).or_default().enabled = enabled != 0;
}

extern "C-unwind" fn ui_view_add_gesture_recognizer(obj: Id, _sel: Sel, gr: Id) {
    if obj.is_null() || gr.is_null() {
        return;
    }
    let mut st = store().lock().unwrap();
    let v = ensure_view_state(&mut st, obj as usize);
    if !v.gesture_recognizers.contains(&(gr as usize)) {
        v.gesture_recognizers.push(gr as usize);
    }
    let g = st.gestures.entry(gr as usize).or_insert_with(|| UIGestureState {
        enabled: true,
        ..UIGestureState::default()
    });
    g.view = obj as usize;
}

extern "C-unwind" fn ui_view_remove_gesture_recognizer(obj: Id, _sel: Sel, gr: Id) {
    if obj.is_null() || gr.is_null() {
        return;
    }
    let mut st = store().lock().unwrap();
    if let Some(v) = st.views.get_mut(&(obj as usize)) {
        v.gesture_recognizers.retain(|&x| x != gr as usize);
    }
    if let Some(g) = st.gestures.get_mut(&(gr as usize)) {
        if g.view == obj as usize {
            g.view = 0;
        }
    }
}

extern "C-unwind" fn ui_view_gesture_recognizers(obj: Id, _sel: Sel) -> Id {
    let grs = store()
        .lock()
        .unwrap()
        .views
        .get(&(obj as usize))
        .map(|v| v.gesture_recognizers.clone())
        .unwrap_or_default();
    let arr_cls = cls_by_name("NSMutableArray") as Id;
    let arr = send(arr_cls, "array", 0, 0, 0, 0);
    for g in grs {
        send(arr, "addObject:", g, 0, 0, 0);
    }
    arr
}

fn hit_test_recursive(st: &UIKitStore, view_ptr: usize, local_x: f64, local_y: f64) -> Option<(usize, f64, f64)> {
    let v = st.views.get(&view_ptr)?;
    if v.hidden || v.alpha <= 0.01 || !v.user_interaction_enabled {
        return None;
    }
    if local_x < 0.0 || local_y < 0.0 || local_x > v.frame.size.width || local_y > v.frame.size.height {
        return None;
    }
    // Check top-most subviews first (reverse insertion order), translating by UIScrollView contentOffset.
    for &sub in v.subviews.iter().rev() {
        if let Some(sv) = st.views.get(&sub) {
            let sub_x = local_x + v.content_offset.x - sv.frame.origin.x;
            let sub_y = local_y + v.content_offset.y - sv.frame.origin.y;
            if let Some(hit) = hit_test_recursive(st, sub, sub_x, sub_y) {
                return Some(hit);
            }
        }
    }
    Some((view_ptr, local_x, local_y))
}

/// Hit-tests the UIKit view hierarchy rooted at `root` at point `(x, y)` (in `root`'s local
/// top-left coordinates), returning the deepest visible interactive `UIView` or null.
pub fn hit_test_view(root: Id, x: f64, y: f64) -> Id {
    if root.is_null() {
        return std::ptr::null_mut();
    }
    let st = store().lock().unwrap();
    hit_test_recursive(&st, root as usize, x, y)
        .map(|(v, _, _)| v as Id)
        .unwrap_or(std::ptr::null_mut())
}

extern "C-unwind" fn ui_view_hit_test(obj: Id, _sel: Sel, _event: Id) -> Id {
    let (fp, _) = take_app_msg_fp_and_rect();
    hit_test_view(obj, fp[0], fp[1])
}

/// Delivers a touch/pointer event at `(x, y)` in `window`'s top-left coordinates (`phase`:
/// `0`=Began, `1`=Moved, `3`=Ended, `4`=Cancelled) into the UIKit responder chain,
/// firing `UIControl` target-actions (`UIButton` TouchUpInside, `UISwitch` toggle + ValueChanged,
/// `UISlider` scrub + ValueChanged) and `UITapGestureRecognizer` targets. Returns the hit view.
pub fn dispatch_touch_point(window: Id, x: f64, y: f64, phase: isize) -> Id {
    init_uikit_classes();
    let hit_info = {
        let st = store().lock().unwrap();
        hit_test_recursive(&st, window as usize, x, y)
    };
    let Some((hit_ptr, local_x, local_y)) = hit_info else {
        return std::ptr::null_mut();
    };
    let hit_view = hit_ptr as Id;
    let touch = create_touch(local_x, local_y, phase, 1, hit_view, window);
    let event = create_touch_event(&[touch], 0.0);
    let touches_set = send(event, "allTouches", 0, 0, 0, 0);

    let sel_name = match phase {
        0 => "touchesBegan:withEvent:",
        1 => "touchesMoved:withEvent:",
        3 => "touchesEnded:withEvent:",
        _ => "touchesCancelled:withEvent:",
    };
    send(hit_view, sel_name, touches_set as usize, event as usize, 0, 0);

    // Interactive UISlider scrubbing on Began/Moved/Ended
    if is_kind_of(hit_view, "UISlider") && (phase == 0 || phase == 1 || phase == 3) {
        let changed = {
            let mut st = store().lock().unwrap();
            if let Some(v) = st.views.get_mut(&hit_ptr) {
                let w = v.frame.size.width.max(1.0);
                let norm = (local_x / w).clamp(0.0, 1.0);
                v.slider_value = v.slider_min + norm * (v.slider_max - v.slider_min);
                true
            } else {
                false
            }
        };
        if changed {
            send(hit_view, "sendActionsForControlEvents:", 1 << 12, 0, 0, 0); // UIControlEventValueChanged
        }
    }

    if phase == 3 {
        if is_kind_of(hit_view, "UISwitch") {
            {
                let mut st = store().lock().unwrap();
                if let Some(v) = st.views.get_mut(&hit_ptr) {
                    v.switch_on = !v.switch_on;
                }
            }
            send(hit_view, "sendActionsForControlEvents:", 1 << 12, 0, 0, 0); // UIControlEventValueChanged
        }
        if is_kind_of(hit_view, "UISegmentedControl") {
            let changed = {
                let mut st = store().lock().unwrap();
                if let Some(v) = st.views.get_mut(&hit_ptr) {
                    if !v.segments.is_empty() && v.frame.size.width > 0.0 {
                        let idx = ((local_x / v.frame.size.width) * (v.segments.len() as f64))
                            .floor()
                            .clamp(0.0, (v.segments.len() - 1) as f64) as isize;
                        v.selected_segment = idx;
                        true
                    } else {
                        false
                    }
                } else {
                    false
                }
            };
            if changed {
                send(hit_view, "sendActionsForControlEvents:", 1 << 12, 0, 0, 0); // UIControlEventValueChanged
            }
        }
        if is_kind_of(hit_view, "UIControl") {
            send(hit_view, "sendActionsForControlEvents:", 1 << 6, 0, 0, 0); // UIControlEventTouchUpInside
        }

        // Fire UITapGestureRecognizer targets walking up the view ancestry
        let mut cur = hit_ptr;
        let mut to_fire: Vec<(usize, usize, usize)> = Vec::new();
        {
            let mut st = store().lock().unwrap();
            let mut depth = 0;
            while cur != 0 && depth < 64 {
                let (grs, parent) = st
                    .views
                    .get(&cur)
                    .map(|v| (v.gesture_recognizers.clone(), v.superview))
                    .unwrap_or((Vec::new(), 0));
                for gr in grs {
                    if let Some(g) = st.gestures.get_mut(&gr) {
                        if g.enabled {
                            g.state = 3; // UIGestureRecognizerStateEnded
                            g.location = CGPoint { x: local_x, y: local_y };
                            for &(target, sel_ptr) in &g.targets {
                                to_fire.push((gr, target, sel_ptr));
                            }
                        }
                    }
                }
                cur = parent;
                depth += 1;
            }
        }
        for (gr, target, sel_ptr) in to_fire {
            if target != 0 && sel_ptr != 0 {
                objc_msgSend(target as Id, sel_ptr as Sel, gr, 0, 0, 0);
            }
        }

        // If the tapped view is a UITableViewCell (or subview of one), notify UITableView.delegate
        let table_selection = {
            let st = store().lock().unwrap();
            let mut cur_ptr = hit_ptr;
            let mut cell_ptr = 0usize;
            let mut table_ptr = 0usize;
            let mut depth = 0;
            while cur_ptr != 0 && depth < 32 {
                if cell_ptr == 0 && is_kind_of(cur_ptr as Id, "UITableViewCell") {
                    cell_ptr = cur_ptr;
                }
                if is_kind_of(cur_ptr as Id, "UITableView") {
                    table_ptr = cur_ptr;
                    break;
                }
                cur_ptr = st.views.get(&cur_ptr).map(|v| v.superview).unwrap_or(0);
                depth += 1;
            }
            if table_ptr != 0 && cell_ptr != 0 {
                st.views.get(&table_ptr).and_then(|tv| {
                    if tv.table_delegate == 0 {
                        return None;
                    }
                    tv.table_cells
                        .iter()
                        .find(|&&(_, _, c)| c == cell_ptr)
                        .map(|&(sec, row, _)| (table_ptr, tv.table_delegate, sec, row))
                })
            } else {
                None
            }
        };
        if let Some((table_ptr, delegate_ptr, sec, row)) = table_selection {
            let ip = create_index_path(row, sec);
            send(
                delegate_ptr as Id,
                "tableView:didSelectRowAtIndexPath:",
                table_ptr,
                ip as usize,
                0,
                0,
            );
        }

        // If the tapped view is a UICollectionViewCell (or subview of one), notify UICollectionView.delegate
        let collection_selection = {
            let st = store().lock().unwrap();
            let mut cur_ptr = hit_ptr;
            let mut cell_ptr = 0usize;
            let mut cv_ptr = 0usize;
            let mut depth = 0;
            while cur_ptr != 0 && depth < 32 {
                if cell_ptr == 0 && is_kind_of(cur_ptr as Id, "UICollectionViewCell") {
                    cell_ptr = cur_ptr;
                }
                if is_kind_of(cur_ptr as Id, "UICollectionView") {
                    cv_ptr = cur_ptr;
                    break;
                }
                cur_ptr = st.views.get(&cur_ptr).map(|v| v.superview).unwrap_or(0);
                depth += 1;
            }
            if cv_ptr != 0 && cell_ptr != 0 {
                st.views.get(&cv_ptr).and_then(|cv| {
                    if cv.collection_delegate == 0 {
                        return None;
                    }
                    cv.collection_cells
                        .iter()
                        .find(|&&(_, _, c)| c == cell_ptr)
                        .map(|&(sec, item, _)| (cv_ptr, cv.collection_delegate, cell_ptr, sec, item))
                })
            } else {
                None
            }
        };
        if let Some((cv_ptr, delegate_ptr, cell_ptr, sec, item)) = collection_selection {
            {
                let mut st = store().lock().unwrap();
                if let Some(c) = st.views.get_mut(&cell_ptr) {
                    c.cell_selected = true;
                }
            }
            let ip = create_index_path(item, sec);
            send(
                delegate_ptr as Id,
                "collectionView:didSelectItemAtIndexPath:",
                cv_ptr,
                ip as usize,
                0,
                0,
            );
        }
    }

    hit_view
}

// ---------------------------------------------------------------------------
// UICollectionView, UICollectionViewCell & UICollectionViewFlowLayout
// ---------------------------------------------------------------------------

extern "C-unwind" fn ui_flow_item_size(obj: Id, _sel: Sel) -> CGSize {
    store()
        .lock()
        .unwrap()
        .flow_layouts
        .get(&(obj as usize))
        .map(|l| l.item_size)
        .unwrap_or(CGSize { width: 100.0, height: 100.0 })
}

extern "C-unwind" fn ui_flow_set_item_size(obj: Id, _sel: Sel) {
    let (fp, _) = take_app_msg_fp_and_rect();
    let mut st = store().lock().unwrap();
    st.flow_layouts.entry(obj as usize).or_default().item_size = CGSize {
        width: fp[0].max(1.0),
        height: fp[1].max(1.0),
    };
}

extern "C-unwind" fn ui_flow_min_line_spacing(obj: Id, _sel: Sel) -> f64 {
    store()
        .lock()
        .unwrap()
        .flow_layouts
        .get(&(obj as usize))
        .map(|l| l.min_line_spacing)
        .unwrap_or(10.0)
}

extern "C-unwind" fn ui_flow_set_min_line_spacing(obj: Id, _sel: Sel) {
    let (fp, _) = take_app_msg_fp_and_rect();
    let mut st = store().lock().unwrap();
    st.flow_layouts.entry(obj as usize).or_default().min_line_spacing = fp[0].max(0.0);
}

extern "C-unwind" fn ui_flow_min_interitem_spacing(obj: Id, _sel: Sel) -> f64 {
    store()
        .lock()
        .unwrap()
        .flow_layouts
        .get(&(obj as usize))
        .map(|l| l.min_interitem_spacing)
        .unwrap_or(10.0)
}

extern "C-unwind" fn ui_flow_set_min_interitem_spacing(obj: Id, _sel: Sel) {
    let (fp, _) = take_app_msg_fp_and_rect();
    let mut st = store().lock().unwrap();
    st.flow_layouts.entry(obj as usize).or_default().min_interitem_spacing = fp[0].max(0.0);
}

extern "C-unwind" fn ui_flow_scroll_direction(obj: Id, _sel: Sel) -> isize {
    store()
        .lock()
        .unwrap()
        .flow_layouts
        .get(&(obj as usize))
        .map(|l| l.scroll_direction)
        .unwrap_or(0)
}

extern "C-unwind" fn ui_flow_set_scroll_direction(obj: Id, _sel: Sel, dir: isize) {
    let mut st = store().lock().unwrap();
    st.flow_layouts.entry(obj as usize).or_default().scroll_direction = dir;
}

extern "C-unwind" fn ui_cv_cell_selected(obj: Id, _sel: Sel) -> usize {
    usize::from(store().lock().unwrap().views.get(&(obj as usize)).map(|v| v.cell_selected).unwrap_or(false))
}

extern "C-unwind" fn ui_cv_cell_set_selected(obj: Id, _sel: Sel, sel: usize) {
    let mut st = store().lock().unwrap();
    ensure_view_state(&mut st, obj as usize).cell_selected = sel != 0;
}

extern "C-unwind" fn ui_cv_init_with_layout(obj: Id, _sel: Sel, layout: Id) -> Id {
    if !obj.is_null() {
        let (_, r) = take_app_msg_fp_and_rect();
        let frame = CGRect::new(r[0], r[1], r[2], r[3]);
        let mut st = store().lock().unwrap();
        let v = ensure_view_state(&mut st, obj as usize);
        if frame.size.width > 0.0 && frame.size.height > 0.0 {
            v.frame = frame;
            v.bounds = CGRect::new(0.0, 0.0, frame.size.width, frame.size.height);
        }
        v.collection_layout = layout as usize;
    }
    obj
}

extern "C-unwind" fn ui_cv_data_source(obj: Id, _sel: Sel) -> Id {
    store()
        .lock()
        .unwrap()
        .views
        .get(&(obj as usize))
        .map(|v| v.collection_data_source as Id)
        .unwrap_or(std::ptr::null_mut())
}

extern "C-unwind" fn ui_cv_set_data_source(obj: Id, _sel: Sel, ds: Id) {
    let mut st = store().lock().unwrap();
    ensure_view_state(&mut st, obj as usize).collection_data_source = ds as usize;
}

extern "C-unwind" fn ui_cv_delegate(obj: Id, _sel: Sel) -> Id {
    store()
        .lock()
        .unwrap()
        .views
        .get(&(obj as usize))
        .map(|v| v.collection_delegate as Id)
        .unwrap_or(std::ptr::null_mut())
}

extern "C-unwind" fn ui_cv_set_delegate(obj: Id, _sel: Sel, del: Id) {
    let mut st = store().lock().unwrap();
    ensure_view_state(&mut st, obj as usize).collection_delegate = del as usize;
}

extern "C-unwind" fn ui_cv_register_class(obj: Id, _sel: Sel, cell_cls: Id, reuse_id: Id) {
    let id_str = nsstring_to_string(reuse_id).unwrap_or_default();
    let mut st = store().lock().unwrap();
    ensure_view_state(&mut st, obj as usize)
        .collection_registered_classes
        .insert(id_str, cell_cls as usize);
}

extern "C-unwind" fn ui_cv_dequeue_cell(obj: Id, _sel: Sel, reuse_id: Id, _ip: Id) -> Id {
    let id_str = nsstring_to_string(reuse_id).unwrap_or_default();
    let registered_cls = store()
        .lock()
        .unwrap()
        .views
        .get(&(obj as usize))
        .and_then(|v| v.collection_registered_classes.get(&id_str).copied())
        .unwrap_or(0);
    let cell = if registered_cls != 0 {
        class_createInstance(registered_cls as *mut ObjcClass, 0)
    } else {
        new_instance("UICollectionViewCell")
    };
    if !cell.is_null() {
        let mut st = store().lock().unwrap();
        ensure_view_state(&mut st, cell as usize).cell_reuse_id = id_str;
    }
    cell
}

extern "C-unwind" fn ui_cv_reload_data(obj: Id, _sel: Sel) {
    let (ds, width, layout_cfg, old_cells) = {
        let mut st = store().lock().unwrap();
        let layout_ptr = st.views.get(&(obj as usize)).map(|v| v.collection_layout).unwrap_or(0);
        let cfg = st.flow_layouts.get(&layout_ptr).cloned().unwrap_or_default();
        let cv = ensure_view_state(&mut st, obj as usize);
        let old = std::mem::take(&mut cv.collection_cells);
        (cv.collection_data_source, cv.frame.size.width.max(1.0), cfg, old)
    };
    for (_, _, old_cell) in old_cells {
        send(old_cell as Id, "removeFromSuperview", 0, 0, 0, 0);
    }
    if ds == 0 {
        return;
    }
    let sections = {
        let r = send(ds as Id, "numberOfSectionsInCollectionView:", obj as usize, 0, 0, 0) as isize;
        if r > 0 { r } else { 1 }
    };
    let iw = layout_cfg.item_size.width.max(1.0);
    let ih = layout_cfg.item_size.height.max(1.0);
    let gap_x = layout_cfg.min_interitem_spacing;
    let gap_y = layout_cfg.min_line_spacing;
    let cols = (((width + gap_x) / (iw + gap_x)).floor() as usize).max(1);

    let mut cur_y = 0.0;
    let mut new_cells: Vec<(isize, isize, usize)> = Vec::new();
    for sec in 0..sections {
        let items = send(
            ds as Id,
            "collectionView:numberOfItemsInSection:",
            obj as usize,
            sec as usize,
            0,
            0,
        ) as isize;
        let mut col = 0usize;
        for item in 0..items.max(0) {
            let ip = create_index_path(item, sec);
            let cell = send(
                ds as Id,
                "collectionView:cellForItemAtIndexPath:",
                obj as usize,
                ip as usize,
                0,
                0,
            );
            let x = (col as f64) * (iw + gap_x);
            if !cell.is_null() {
                {
                    let mut st = store().lock().unwrap();
                    let cs = ensure_view_state(&mut st, cell as usize);
                    cs.frame = CGRect::new(x, cur_y, iw, ih);
                    cs.bounds = CGRect::new(0.0, 0.0, iw, ih);
                }
                send(obj, "addSubview:", cell as usize, 0, 0, 0);
                new_cells.push((sec, item, cell as usize));
            }
            col += 1;
            if col >= cols {
                col = 0;
                cur_y += ih + gap_y;
            }
        }
        if col > 0 {
            cur_y += ih + gap_y;
        }
    }
    let mut st = store().lock().unwrap();
    let cv = ensure_view_state(&mut st, obj as usize);
    cv.collection_cells = new_cells;
    cv.content_size = CGSize { width, height: cur_y };
}

// ---------------------------------------------------------------------------
// NSIndexPath (UIKit category), UITableView, UITableViewCell, UIAlertController
// ---------------------------------------------------------------------------

fn create_index_path(row: isize, section: isize) -> Id {
    let cls = cls_by_name("NSIndexPath") as Id;
    if cls.is_null() {
        return std::ptr::null_mut();
    }
    send(cls, "indexPathForRow:inSection:", row as usize, section as usize, 0, 0)
}

extern "C-unwind" fn ui_cell_init_with_style(obj: Id, _sel: Sel, _style: isize, reuse_id: Id) -> Id {
    let id_str = nsstring_to_string(reuse_id).unwrap_or_default();
    let mut st = store().lock().unwrap();
    ensure_view_state(&mut st, obj as usize).cell_reuse_id = id_str;
    obj
}

extern "C-unwind" fn ui_cell_reuse_id(obj: Id, _sel: Sel) -> Id {
    let s = store()
        .lock()
        .unwrap()
        .views
        .get(&(obj as usize))
        .map(|v| v.cell_reuse_id.clone())
        .unwrap_or_default();
    nsstring_from_str(&s)
}

extern "C-unwind" fn ui_cell_content_view(obj: Id, _sel: Sel) -> Id {
    obj
}

extern "C-unwind" fn ui_cell_text_label(obj: Id, _sel: Sel) -> Id {
    let existing = store()
        .lock()
        .unwrap()
        .views
        .get(&(obj as usize))
        .map(|v| v.cell_text_label)
        .unwrap_or(0);
    if existing != 0 {
        return existing as Id;
    }
    let lbl = new_instance("UILabel");
    let w = store()
        .lock()
        .unwrap()
        .views
        .get(&(obj as usize))
        .map(|v| v.frame.size.width)
        .unwrap_or(320.0);
    {
        let mut st = store().lock().unwrap();
        ensure_view_state(&mut st, obj as usize).cell_text_label = lbl as usize;
        let ls = ensure_view_state(&mut st, lbl as usize);
        ls.frame = CGRect::new(16.0, 4.0, (w - 32.0).max(40.0), 24.0);
        ls.bounds = CGRect::new(0.0, 0.0, (w - 32.0).max(40.0), 24.0);
    }
    send(obj, "addSubview:", lbl as usize, 0, 0, 0);
    lbl
}

extern "C-unwind" fn ui_cell_detail_label(obj: Id, _sel: Sel) -> Id {
    let existing = store()
        .lock()
        .unwrap()
        .views
        .get(&(obj as usize))
        .map(|v| v.cell_detail_label)
        .unwrap_or(0);
    if existing != 0 {
        return existing as Id;
    }
    let lbl = new_instance("UILabel");
    let w = store()
        .lock()
        .unwrap()
        .views
        .get(&(obj as usize))
        .map(|v| v.frame.size.width)
        .unwrap_or(320.0);
    {
        let mut st = store().lock().unwrap();
        ensure_view_state(&mut st, obj as usize).cell_detail_label = lbl as usize;
        let ls = ensure_view_state(&mut st, lbl as usize);
        ls.frame = CGRect::new(16.0, 24.0, (w - 32.0).max(40.0), 18.0);
        ls.bounds = CGRect::new(0.0, 0.0, (w - 32.0).max(40.0), 18.0);
    }
    send(obj, "addSubview:", lbl as usize, 0, 0, 0);
    lbl
}

extern "C-unwind" fn ui_cell_image_view(obj: Id, _sel: Sel) -> Id {
    let existing = store()
        .lock()
        .unwrap()
        .views
        .get(&(obj as usize))
        .map(|v| v.cell_image_view)
        .unwrap_or(0);
    if existing != 0 {
        return existing as Id;
    }
    let iv = new_instance("UIImageView");
    {
        let mut st = store().lock().unwrap();
        ensure_view_state(&mut st, obj as usize).cell_image_view = iv as usize;
        let ivs = ensure_view_state(&mut st, iv as usize);
        ivs.frame = CGRect::new(8.0, 6.0, 32.0, 32.0);
        ivs.bounds = CGRect::new(0.0, 0.0, 32.0, 32.0);
    }
    send(obj, "addSubview:", iv as usize, 0, 0, 0);
    iv
}

extern "C-unwind" fn ui_cell_accessory_type(obj: Id, _sel: Sel) -> isize {
    store().lock().unwrap().views.get(&(obj as usize)).map(|v| v.cell_accessory_type).unwrap_or(0)
}

extern "C-unwind" fn ui_cell_set_accessory_type(obj: Id, _sel: Sel, acc: isize) {
    let mut st = store().lock().unwrap();
    ensure_view_state(&mut st, obj as usize).cell_accessory_type = acc;
}

extern "C-unwind" fn ui_table_data_source(obj: Id, _sel: Sel) -> Id {
    store()
        .lock()
        .unwrap()
        .views
        .get(&(obj as usize))
        .map(|v| v.table_data_source as Id)
        .unwrap_or(std::ptr::null_mut())
}

extern "C-unwind" fn ui_table_set_data_source(obj: Id, _sel: Sel, ds: Id) {
    let mut st = store().lock().unwrap();
    ensure_view_state(&mut st, obj as usize).table_data_source = ds as usize;
}

extern "C-unwind" fn ui_table_delegate(obj: Id, _sel: Sel) -> Id {
    store()
        .lock()
        .unwrap()
        .views
        .get(&(obj as usize))
        .map(|v| v.table_delegate as Id)
        .unwrap_or(std::ptr::null_mut())
}

extern "C-unwind" fn ui_table_set_delegate(obj: Id, _sel: Sel, del: Id) {
    let mut st = store().lock().unwrap();
    ensure_view_state(&mut st, obj as usize).table_delegate = del as usize;
}

extern "C-unwind" fn ui_table_row_height(obj: Id, _sel: Sel) -> f64 {
    store().lock().unwrap().views.get(&(obj as usize)).map(|v| v.table_row_height).unwrap_or(44.0)
}

extern "C-unwind" fn ui_table_set_row_height(obj: Id, _sel: Sel) {
    let (fp, _) = take_app_msg_fp_and_rect();
    let mut st = store().lock().unwrap();
    ensure_view_state(&mut st, obj as usize).table_row_height = fp[0].max(1.0);
}

extern "C-unwind" fn ui_table_register_class(obj: Id, _sel: Sel, cell_cls: Id, reuse_id: Id) {
    let id_str = nsstring_to_string(reuse_id).unwrap_or_default();
    let mut st = store().lock().unwrap();
    ensure_view_state(&mut st, obj as usize)
        .table_registered_classes
        .insert(id_str, cell_cls as usize);
}

extern "C-unwind" fn ui_table_dequeue_cell(obj: Id, _sel: Sel, reuse_id: Id) -> Id {
    let id_str = nsstring_to_string(reuse_id).unwrap_or_default();
    let registered_cls = store()
        .lock()
        .unwrap()
        .views
        .get(&(obj as usize))
        .and_then(|v| v.table_registered_classes.get(&id_str).copied())
        .unwrap_or(0);
    let cell = if registered_cls != 0 {
        class_createInstance(registered_cls as *mut ObjcClass, 0)
    } else {
        new_instance("UITableViewCell")
    };
    if !cell.is_null() {
        let mut st = store().lock().unwrap();
        ensure_view_state(&mut st, cell as usize).cell_reuse_id = id_str;
    }
    cell
}

extern "C-unwind" fn ui_table_dequeue_cell_for_ip(obj: Id, sel: Sel, reuse_id: Id, _ip: Id) -> Id {
    ui_table_dequeue_cell(obj, sel, reuse_id)
}

extern "C-unwind" fn ui_table_reload_data(obj: Id, _sel: Sel) {
    let (ds, width, row_h, old_cells) = {
        let mut st = store().lock().unwrap();
        let tv = ensure_view_state(&mut st, obj as usize);
        let old = std::mem::take(&mut tv.table_cells);
        (tv.table_data_source, tv.frame.size.width, tv.table_row_height.max(1.0), old)
    };
    for (_, _, old_cell) in old_cells {
        send(old_cell as Id, "removeFromSuperview", 0, 0, 0, 0);
    }
    if ds == 0 {
        return;
    }
    let sections = {
        let r = send(ds as Id, "numberOfSectionsInTableView:", obj as usize, 0, 0, 0) as isize;
        if r > 0 { r } else { 1 }
    };
    let mut cur_y = 0.0;
    let mut new_cells: Vec<(isize, isize, usize)> = Vec::new();
    for sec in 0..sections {
        let rows = send(
            ds as Id,
            "tableView:numberOfRowsInSection:",
            obj as usize,
            sec as usize,
            0,
            0,
        ) as isize;
        for row in 0..rows.max(0) {
            let ip = create_index_path(row, sec);
            let cell = send(
                ds as Id,
                "tableView:cellForRowAtIndexPath:",
                obj as usize,
                ip as usize,
                0,
                0,
            );
            if !cell.is_null() {
                {
                    let mut st = store().lock().unwrap();
                    let cs = ensure_view_state(&mut st, cell as usize);
                    cs.frame = CGRect::new(0.0, cur_y, width, row_h);
                    cs.bounds = CGRect::new(0.0, 0.0, width, row_h);
                }
                send(obj, "addSubview:", cell as usize, 0, 0, 0);
                new_cells.push((sec, row, cell as usize));
            }
            cur_y += row_h;
        }
    }
    let mut st = store().lock().unwrap();
    let tv = ensure_view_state(&mut st, obj as usize);
    tv.table_cells = new_cells;
    tv.content_size = CGSize { width, height: cur_y };
}

extern "C-unwind" fn ui_alert_action_create(_cls: Id, _sel: Sel, title: Id, style: isize, handler: Id) -> Id {
    let act = new_instance("UIAlertAction");
    if !act.is_null() {
        let title_str = nsstring_to_string(title).unwrap_or_default();
        store().lock().unwrap().alert_actions.insert(
            act as usize,
            UIAlertActionState {
                title: title_str,
                style,
                handler: handler as usize,
                enabled: true,
            },
        );
    }
    act
}

extern "C-unwind" fn ui_alert_action_title(obj: Id, _sel: Sel) -> Id {
    let s = store()
        .lock()
        .unwrap()
        .alert_actions
        .get(&(obj as usize))
        .map(|a| a.title.clone())
        .unwrap_or_default();
    nsstring_from_str(&s)
}

extern "C-unwind" fn ui_alert_action_style(obj: Id, _sel: Sel) -> isize {
    store().lock().unwrap().alert_actions.get(&(obj as usize)).map(|a| a.style).unwrap_or(0)
}

extern "C-unwind" fn ui_alert_action_handler(obj: Id, _sel: Sel) -> Id {
    store()
        .lock()
        .unwrap()
        .alert_actions
        .get(&(obj as usize))
        .map(|a| a.handler as Id)
        .unwrap_or(std::ptr::null_mut())
}

extern "C-unwind" fn ui_alert_action_is_enabled(obj: Id, _sel: Sel) -> usize {
    usize::from(store().lock().unwrap().alert_actions.get(&(obj as usize)).map(|a| a.enabled).unwrap_or(true))
}

extern "C-unwind" fn ui_alert_action_set_enabled(obj: Id, _sel: Sel, enabled: usize) {
    let mut st = store().lock().unwrap();
    st.alert_actions.entry(obj as usize).or_default().enabled = enabled != 0;
}

extern "C-unwind" fn ui_alert_create(_cls: Id, _sel: Sel, title: Id, message: Id, style: isize) -> Id {
    let ctrl = new_instance("UIAlertController");
    if !ctrl.is_null() {
        let title_str = nsstring_to_string(title).unwrap_or_default();
        let msg_str = nsstring_to_string(message).unwrap_or_default();
        store().lock().unwrap().alerts.insert(
            ctrl as usize,
            UIAlertState {
                title: title_str,
                message: msg_str,
                preferred_style: style,
                actions: Vec::new(),
            },
        );
    }
    ctrl
}

extern "C-unwind" fn ui_alert_title(obj: Id, _sel: Sel) -> Id {
    let s = store()
        .lock()
        .unwrap()
        .alerts
        .get(&(obj as usize))
        .map(|a| a.title.clone())
        .unwrap_or_default();
    nsstring_from_str(&s)
}

extern "C-unwind" fn ui_alert_message(obj: Id, _sel: Sel) -> Id {
    let s = store()
        .lock()
        .unwrap()
        .alerts
        .get(&(obj as usize))
        .map(|a| a.message.clone())
        .unwrap_or_default();
    nsstring_from_str(&s)
}

extern "C-unwind" fn ui_alert_style(obj: Id, _sel: Sel) -> isize {
    store().lock().unwrap().alerts.get(&(obj as usize)).map(|a| a.preferred_style).unwrap_or(1)
}

extern "C-unwind" fn ui_alert_add_action(obj: Id, _sel: Sel, action: Id) {
    if obj.is_null() || action.is_null() {
        return;
    }
    let mut st = store().lock().unwrap();
    st.alerts.entry(obj as usize).or_default().actions.push(action as usize);
}

extern "C-unwind" fn ui_alert_actions(obj: Id, _sel: Sel) -> Id {
    let acts = store()
        .lock()
        .unwrap()
        .alerts
        .get(&(obj as usize))
        .map(|a| a.actions.clone())
        .unwrap_or_default();
    let arr_cls = cls_by_name("NSMutableArray") as Id;
    let arr = send(arr_cls, "array", 0, 0, 0, 0);
    for a in acts {
        send(arr, "addObject:", a, 0, 0, 0);
    }
    arr
}

// ---------------------------------------------------------------------------
// UITouch & UIEvent
// ---------------------------------------------------------------------------

/// Create a `UITouch` object for multi-touch dispatch from Wayland/Win32/Mobile input.
pub fn create_touch(x: f64, y: f64, phase: isize, tap_count: usize, view: Id, window: Id) -> Id {
    init_uikit_classes();
    let obj = new_instance("UITouch");
    if !obj.is_null() {
        store().lock().unwrap().touches.insert(
            obj as usize,
            UITouchState {
                location: CGPoint { x, y },
                prev_location: CGPoint { x, y },
                tap_count,
                phase,
                timestamp: 0.0,
                view: view as usize,
                window: window as usize,
            },
        );
    }
    obj
}

/// Create a `UIEvent` wrapping one or more `UITouch` objects.
pub fn create_touch_event(touches: &[Id], timestamp: f64) -> Id {
    init_uikit_classes();
    let obj = new_instance("UIEvent");
    if !obj.is_null() {
        store().lock().unwrap().events.insert(
            obj as usize,
            UIEventState {
                touches: touches.iter().map(|&t| t as usize).collect(),
                timestamp,
            },
        );
    }
    obj
}

extern "C-unwind" fn ui_touch_location(obj: Id, _sel: Sel, _view: Id) -> CGPoint {
    store()
        .lock()
        .unwrap()
        .touches
        .get(&(obj as usize))
        .map(|t| t.location)
        .unwrap_or(CGPoint { x: 0.0, y: 0.0 })
}

extern "C-unwind" fn ui_touch_prev_location(obj: Id, _sel: Sel, _view: Id) -> CGPoint {
    store()
        .lock()
        .unwrap()
        .touches
        .get(&(obj as usize))
        .map(|t| t.prev_location)
        .unwrap_or(CGPoint { x: 0.0, y: 0.0 })
}

extern "C-unwind" fn ui_touch_tap_count(obj: Id, _sel: Sel) -> usize {
    store().lock().unwrap().touches.get(&(obj as usize)).map(|t| t.tap_count).unwrap_or(1)
}

extern "C-unwind" fn ui_touch_phase(obj: Id, _sel: Sel) -> isize {
    store().lock().unwrap().touches.get(&(obj as usize)).map(|t| t.phase).unwrap_or(0)
}

extern "C-unwind" fn ui_touch_view(obj: Id, _sel: Sel) -> Id {
    store()
        .lock()
        .unwrap()
        .touches
        .get(&(obj as usize))
        .map(|t| t.view as Id)
        .unwrap_or(std::ptr::null_mut())
}

extern "C-unwind" fn ui_touch_window(obj: Id, _sel: Sel) -> Id {
    store()
        .lock()
        .unwrap()
        .touches
        .get(&(obj as usize))
        .map(|t| t.window as Id)
        .unwrap_or(std::ptr::null_mut())
}

extern "C-unwind" fn ui_touch_timestamp(obj: Id, _sel: Sel) -> f64 {
    store().lock().unwrap().touches.get(&(obj as usize)).map(|t| t.timestamp).unwrap_or(0.0)
}

extern "C-unwind" fn ui_event_all_touches(obj: Id, _sel: Sel) -> Id {
    let touches = store()
        .lock()
        .unwrap()
        .events
        .get(&(obj as usize))
        .map(|e| e.touches.clone())
        .unwrap_or_default();
    let set_cls = cls_by_name("NSMutableSet") as Id;
    let set = send(set_cls, "set", 0, 0, 0, 0);
    for t in touches {
        send(set, "addObject:", t, 0, 0, 0);
    }
    set
}

extern "C-unwind" fn ui_event_timestamp(obj: Id, _sel: Sel) -> f64 {
    store().lock().unwrap().events.get(&(obj as usize)).map(|e| e.timestamp).unwrap_or(0.0)
}

// ---------------------------------------------------------------------------
// C Functions: UIApplicationMain & UIGraphics Context Stack
// ---------------------------------------------------------------------------

/// Native iOS `UIApplicationMain(argc, argv, principalClassName, delegateClassName)`.
/// Instantiates the `UIApplication` singleton and `UIApplicationDelegate`, delivers
/// `application:didFinishLaunchingWithOptions:`, drives the native AppKit/Wayland/Win32
/// event loop, and delivers `applicationWillTerminate:` cleanly on exit.
pub extern "C-unwind" fn ui_application_main(
    _argc: c_int,
    _argv: *const *const c_char,
    principal_class_name: Id,
    delegate_class_name: Id,
) -> c_int {
    init_uikit_classes();

    let app_cls_name = nsstring_to_string(principal_class_name)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "UIApplication".to_string());
    let app = {
        let mut st = store().lock().unwrap();
        if st.shared_app == 0 {
            let inst = new_instance(&app_cls_name);
            st.shared_app = if inst.is_null() {
                new_instance("UIApplication") as usize
            } else {
                inst as usize
            };
        }
        st.shared_app as Id
    };

    let del = if let Some(del_name) = nsstring_to_string(delegate_class_name).filter(|s| !s.is_empty()) {
        let d = new_instance(&del_name);
        if !d.is_null() {
            let d = send(d, "init", 0, 0, 0, 0);
            store().lock().unwrap().app_delegate = d as usize;
            d
        } else {
            std::ptr::null_mut()
        }
    } else {
        std::ptr::null_mut()
    };

    if !del.is_null() {
        send(del, "application:didFinishLaunchingWithOptions:", app as usize, 0, 0, 0);

        // iOS 13+ UIScene / UIWindowScene / UISceneDelegate connection lifecycle
        let session = new_instance("UISceneSession");
        let conn_opts = new_instance("UISceneConnectionOptions");
        let cfg = send(
            del,
            "application:configurationForConnectingSceneSession:options:",
            app as usize,
            session as usize,
            conn_opts as usize,
            0,
        );
        if !cfg.is_null() {
            let scene = new_instance("UIWindowScene");
            let scene_del_cls = send(cfg, "delegateClass", 0, 0, 0, 0);
            let scene_del = if !scene_del_cls.is_null() {
                let d = class_createInstance(scene_del_cls as *const ObjcClass, 0);
                send(d, "init", 0, 0, 0, 0)
            } else {
                std::ptr::null_mut()
            };
            {
                let mut st = store().lock().unwrap();
                st.scene_sessions.insert(
                    session as usize,
                    UISceneSessionState {
                        role: "UIWindowSceneSessionRoleApplication".to_string(),
                        configuration: cfg as usize,
                        scene: scene as usize,
                    },
                );
                st.scenes.insert(
                    scene as usize,
                    UISceneState {
                        delegate: scene_del as usize,
                        session: session as usize,
                        windows: Vec::new(),
                        activation_state: 0,
                    },
                );
            }
            if !scene_del.is_null() {
                send(
                    scene_del,
                    "scene:willConnectToSession:options:",
                    scene as usize,
                    session as usize,
                    conn_opts as usize,
                    0,
                );
                send(scene_del, "sceneDidBecomeActive:", scene as usize, 0, 0, 0);
            }
        }

        send(del, "applicationDidBecomeActive:", app as usize, 0, 0, 0);
    }

    // Drive native event loop via shared AppKit runner when a window was presented
    let has_window = !store().lock().unwrap().windows.is_empty();
    if has_window {
        let ns_app_cls = cls_by_name("NSApplication") as Id;
        if !ns_app_cls.is_null() {
            let ns_app = send(ns_app_cls, "sharedApplication", 0, 0, 0, 0);
            send(ns_app, "run", 0, 0, 0, 0);
        }
    }

    if !del.is_null() {
        send(del, "applicationWillResignActive:", app as usize, 0, 0, 0);
        send(del, "applicationWillTerminate:", app as usize, 0, 0, 0);
    }
    0
}

pub extern "C" fn ui_graphics_get_current_context() -> Id {
    GRAPHICS_STACK.with(|s| s.borrow().last().copied().unwrap_or(0)) as Id
}

pub extern "C" fn ui_graphics_push_context(ctx: Id) {
    if !ctx.is_null() {
        GRAPHICS_STACK.with(|s| s.borrow_mut().push(ctx as usize));
    }
}

pub extern "C" fn ui_graphics_pop_context() {
    GRAPHICS_STACK.with(|s| {
        s.borrow_mut().pop();
    });
}

pub extern "C" fn ui_graphics_begin_image_context_with_options(size: CGSize, _opaque: bool, scale: f64) {
    let eff_scale = if scale > 0.0 { scale } else { 2.0 };
    let w = ((size.width * eff_scale).round() as u32).max(1);
    let h = ((size.height * eff_scale).round() as u32).max(1);
    let ctx = Box::new(CGContext::new(w, h));
    let ptr = Box::into_raw(ctx) as usize;
    GRAPHICS_STACK.with(|s| s.borrow_mut().push(ptr));
    IMAGE_CTX_STACK.with(|s| s.borrow_mut().push((ptr, w, h, eff_scale)));
}

pub extern "C" fn ui_graphics_begin_image_context(size: CGSize) {
    ui_graphics_begin_image_context_with_options(size, false, 1.0);
}

pub extern "C" fn ui_graphics_get_image_from_current_image_context() -> Id {
    let info = IMAGE_CTX_STACK.with(|s| s.borrow().last().copied());
    let Some((ptr, w, h, scale)) = info else {
        return std::ptr::null_mut();
    };
    let cg_img = unsafe { (*(ptr as *const CGContext)).to_image() };
    let cg_ptr = Box::into_raw(Box::new(cg_img)) as usize;
    make_uiimage(cg_ptr, (w as f64) / scale, (h as f64) / scale, scale)
}

pub extern "C" fn ui_graphics_end_image_context() {
    let popped = IMAGE_CTX_STACK.with(|s| s.borrow_mut().pop());
    if let Some((ptr, _, _, _)) = popped {
        GRAPHICS_STACK.with(|s| {
            let mut st = s.borrow_mut();
            if st.last().copied() == Some(ptr) {
                st.pop();
            }
        });
        unsafe { drop(Box::from_raw(ptr as *mut CGContext)) };
    }
}

pub extern "C" fn ns_string_from_cgrect(r: CGRect) -> Id {
    nsstring_from_str(&format!(
        "{{{{{}, {}}}, {{{}, {}}}}}",
        r.origin.x, r.origin.y, r.size.width, r.size.height
    ))
}

pub extern "C" fn ns_string_from_cgsize(s: CGSize) -> Id {
    nsstring_from_str(&format!("{{{}, {}}}", s.width, s.height))
}

pub extern "C" fn ns_string_from_cgpoint(p: CGPoint) -> Id {
    nsstring_from_str(&format!("{{{}, {}}}", p.x, p.y))
}

pub extern "C" fn ns_string_from_edge_insets(e: UIEdgeInsets) -> Id {
    nsstring_from_str(&format!("{{{}, {}, {}, {}}}", e.top, e.left, e.bottom, e.right))
}

// ---------------------------------------------------------------------------
// Notification Constants & Class Registration
// ---------------------------------------------------------------------------

static UI_NOTIF_DID_FINISH_LAUNCHING: OnceLock<usize> = OnceLock::new();
static UI_NOTIF_DID_BECOME_ACTIVE: OnceLock<usize> = OnceLock::new();
static UI_NOTIF_WILL_RESIGN_ACTIVE: OnceLock<usize> = OnceLock::new();
static UI_NOTIF_DID_ENTER_BG: OnceLock<usize> = OnceLock::new();
static UI_NOTIF_WILL_ENTER_FG: OnceLock<usize> = OnceLock::new();
static UI_NOTIF_WILL_TERMINATE: OnceLock<usize> = OnceLock::new();
static UI_NOTIF_SCENE_WILL_CONNECT: OnceLock<usize> = OnceLock::new();
static UI_NOTIF_KB_WILL_SHOW: OnceLock<usize> = OnceLock::new();
static UI_NOTIF_KB_WILL_HIDE: OnceLock<usize> = OnceLock::new();

fn notif_addr(slot: &'static OnceLock<usize>, name: &str) -> usize {
    let val = *slot.get_or_init(|| nsstring_from_str(name) as usize);
    // Return pointer to a stable static pointer cell (matches Darwin `NSString * const` global ABI)
    let _ = val;
    slot.get().unwrap() as *const usize as usize
}

// ---------------------------------------------------------------------------
// UIHostingController, UIProgressView, UIActivityIndicatorView, UISegmentedControl
// ---------------------------------------------------------------------------

extern "C-unwind" fn ui_hosting_init_with_root(obj: Id, _sel: Sel, root_view: Id) -> Id {
    if !obj.is_null() {
        let mut st = store().lock().unwrap();
        ensure_vc_state(&mut st, obj as usize).hosting_root_view = root_view as usize;
    }
    obj
}

extern "C-unwind" fn ui_hosting_root_view(obj: Id, _sel: Sel) -> Id {
    store()
        .lock()
        .unwrap()
        .controllers
        .get(&(obj as usize))
        .map(|c| c.hosting_root_view as Id)
        .unwrap_or(std::ptr::null_mut())
}

extern "C-unwind" fn ui_hosting_set_root_view(obj: Id, _sel: Sel, root_view: Id) {
    let mut st = store().lock().unwrap();
    ensure_vc_state(&mut st, obj as usize).hosting_root_view = root_view as usize;
}

extern "C-unwind" fn ui_hosting_sizing_options(obj: Id, _sel: Sel) -> usize {
    store()
        .lock()
        .unwrap()
        .controllers
        .get(&(obj as usize))
        .map(|c| c.hosting_sizing_options)
        .unwrap_or(0)
}

extern "C-unwind" fn ui_hosting_set_sizing_options(obj: Id, _sel: Sel, opts: usize) {
    let mut st = store().lock().unwrap();
    ensure_vc_state(&mut st, obj as usize).hosting_sizing_options = opts;
}

extern "C-unwind" fn ui_progress_get(obj: Id, _sel: Sel) -> f32 {
    store().lock().unwrap().views.get(&(obj as usize)).map(|v| v.progress).unwrap_or(0.0)
}

extern "C-unwind" fn ui_progress_set(obj: Id, _sel: Sel) {
    let (fp, _) = take_app_msg_fp_and_rect();
    let mut st = store().lock().unwrap();
    ensure_view_state(&mut st, obj as usize).progress = (fp[0] as f32).clamp(0.0, 1.0);
}

extern "C-unwind" fn ui_activity_start(obj: Id, _sel: Sel) {
    let mut st = store().lock().unwrap();
    ensure_view_state(&mut st, obj as usize).animating = true;
}

extern "C-unwind" fn ui_activity_stop(obj: Id, _sel: Sel) {
    let mut st = store().lock().unwrap();
    ensure_view_state(&mut st, obj as usize).animating = false;
}

extern "C-unwind" fn ui_activity_is_animating(obj: Id, _sel: Sel) -> usize {
    usize::from(store().lock().unwrap().views.get(&(obj as usize)).map(|v| v.animating).unwrap_or(false))
}

extern "C-unwind" fn ui_segmented_init_with_items(obj: Id, _sel: Sel, items: Id) -> Id {
    if !obj.is_null() && !items.is_null() {
        let count = send(items, "count", 0, 0, 0, 0) as usize;
        let mut titles = Vec::with_capacity(count);
        for i in 0..count {
            let item = send(items, "objectAtIndex:", i, 0, 0, 0);
            titles.push(nsstring_to_string(item).unwrap_or_default());
        }
        let mut st = store().lock().unwrap();
        let v = ensure_view_state(&mut st, obj as usize);
        v.segments = titles;
        v.selected_segment = if v.segments.is_empty() { -1 } else { 0 };
    }
    obj
}

extern "C-unwind" fn ui_segmented_count(obj: Id, _sel: Sel) -> usize {
    store().lock().unwrap().views.get(&(obj as usize)).map(|v| v.segments.len()).unwrap_or(0)
}

extern "C-unwind" fn ui_segmented_selected(obj: Id, _sel: Sel) -> isize {
    store().lock().unwrap().views.get(&(obj as usize)).map(|v| v.selected_segment).unwrap_or(-1)
}

extern "C-unwind" fn ui_segmented_set_selected(obj: Id, _sel: Sel, idx: isize) {
    let mut st = store().lock().unwrap();
    ensure_view_state(&mut st, obj as usize).selected_segment = idx;
}

extern "C-unwind" fn ui_segmented_title_at(obj: Id, _sel: Sel, idx: usize) -> Id {
    let s = store()
        .lock()
        .unwrap()
        .views
        .get(&(obj as usize))
        .and_then(|v| v.segments.get(idx).cloned())
        .unwrap_or_default();
    nsstring_from_str(&s)
}

/// All registered UIKit Objective-C class names.
pub const UIKIT_CLASS_NAMES: &[&str] = &[
    "UIResponder",
    "UIApplication",
    "UIScene",
    "UIWindowScene",
    "UISceneSession",
    "UISceneConfiguration",
    "UISceneConnectionOptions",
    "UIScreen",
    "UIDevice",
    "UIView",
    "UIWindow",
    "UIViewController",
    "UIHostingController",
    "UINavigationController",
    "UITabBarController",
    "UILabel",
    "UIControl",
    "UIButton",
    "UIImage",
    "UIImageView",
    "UIScrollView",
    "UITableView",
    "UITableViewCell",
    "UICollectionView",
    "UICollectionViewCell",
    "UICollectionViewLayout",
    "UICollectionViewFlowLayout",
    "UITextField",
    "UISwitch",
    "UISlider",
    "UIProgressView",
    "UIActivityIndicatorView",
    "UISegmentedControl",
    "UIStackView",
    "UIAlertController",
    "UIAlertAction",
    "UIColor",
    "UIFont",
    "UIBezierPath",
    "UITouch",
    "UIEvent",
    "UIGestureRecognizer",
    "UITapGestureRecognizer",
    "UIPanGestureRecognizer",
    "UIPinchGestureRecognizer",
];

/// Register all UIKit Objective-C classes and methods (idempotent).
pub fn init_uikit_classes() {
    static INIT: OnceLock<()> = OnceLock::new();
    INIT.get_or_init(|| {
        obuntu_abi_foundation::init_foundation_classes();
        obuntu_bridge_appkit::init_appkit_classes();
        let _ = obuntu_bridge_gpu::objc_metal::init_metal_objc_classes();

        let _responder = register_class("UIResponder", "NSObject");
        let host_view_cls = register_class("OsmundUIKitHostView", "NSView");
        add_m(host_view_cls, "isFlipped", uikit_host_view_is_flipped as Imp);
        add_m(host_view_cls, "drawRect:", uikit_host_view_draw_rect as Imp);
        add_m(host_view_cls, "mouseDown:", uikit_host_view_mouse_down as Imp);
        add_m(host_view_cls, "mouseDragged:", uikit_host_view_mouse_dragged as Imp);
        add_m(host_view_cls, "mouseUp:", uikit_host_view_mouse_up as Imp);

        let app = register_class("UIApplication", "UIResponder");
        add_cm(app, "sharedApplication", ui_app_shared as Imp);
        add_m(app, "delegate", ui_app_delegate as Imp);
        add_m(app, "setDelegate:", ui_app_set_delegate as Imp);
        add_m(app, "keyWindow", ui_app_key_window as Imp);
        add_m(app, "windows", ui_app_windows as Imp);
        add_m(app, "isIdleTimerDisabled", ui_app_is_idle_timer_disabled as Imp);
        add_m(app, "setIdleTimerDisabled:", ui_app_set_idle_timer_disabled as Imp);
        add_m(app, "statusBarOrientation", ui_app_status_bar_orientation as Imp);

        let scene = register_class("UIScene", "UIResponder");
        add_m(scene, "delegate", ui_scene_delegate as Imp);
        add_m(scene, "setDelegate:", ui_scene_set_delegate as Imp);
        add_m(scene, "session", ui_scene_session as Imp);
        add_m(scene, "activationState", ui_scene_activation_state as Imp);

        let win_scene = register_class("UIWindowScene", "UIScene");
        add_m(win_scene, "screen", ui_window_scene_screen as Imp);
        add_m(win_scene, "windows", ui_window_scene_windows as Imp);

        let scene_sess = register_class("UISceneSession", "NSObject");
        add_m(scene_sess, "role", ui_scene_session_role as Imp);
        add_m(scene_sess, "configuration", ui_scene_session_config as Imp);
        add_m(scene_sess, "scene", ui_scene_session_scene as Imp);

        let scene_cfg = register_class("UISceneConfiguration", "NSObject");
        add_cm(scene_cfg, "configurationWithName:sessionRole:", ui_scene_config_create as Imp);
        add_m(scene_cfg, "name", ui_scene_config_name as Imp);
        add_m(scene_cfg, "role", ui_scene_config_role as Imp);
        add_m(scene_cfg, "delegateClass", ui_scene_config_delegate_cls as Imp);
        add_m(scene_cfg, "setDelegateClass:", ui_scene_config_set_delegate_cls as Imp);

        let _scene_opts = register_class("UISceneConnectionOptions", "NSObject");

        let screen = register_class("UIScreen", "NSObject");
        add_cm(screen, "mainScreen", ui_screen_main as Imp);
        add_m(screen, "bounds", ui_screen_bounds as Imp);
        add_m(screen, "nativeBounds", ui_screen_native_bounds as Imp);
        add_m(screen, "scale", ui_screen_scale as Imp);
        add_m(screen, "nativeScale", ui_screen_scale as Imp);
        add_m(screen, "maximumFramesPerSecond", ui_screen_max_fps as Imp);

        let dev = register_class("UIDevice", "NSObject");
        add_cm(dev, "currentDevice", ui_device_current as Imp);
        add_m(dev, "name", ui_device_name as Imp);
        add_m(dev, "model", ui_device_model as Imp);
        add_m(dev, "systemName", ui_device_system_name as Imp);
        add_m(dev, "systemVersion", ui_device_system_version as Imp);
        add_m(dev, "userInterfaceIdiom", ui_device_idiom as Imp);
        add_m(dev, "batteryLevel", ui_device_battery_level as Imp);

        let view = register_class("UIView", "UIResponder");
        add_cm(view, "layerClass", ui_view_layer_class as Imp);
        add_m(view, "init", ui_view_init as Imp);
        add_m(view, "initWithFrame:", ui_view_init_with_frame as Imp);
        add_m(view, "layer", ui_view_layer as Imp);
        add_m(view, "frame", ui_view_frame as Imp);
        add_m(view, "setFrame:", ui_view_set_frame as Imp);
        add_m(view, "bounds", ui_view_bounds as Imp);
        add_m(view, "setBounds:", ui_view_set_bounds as Imp);
        add_m(view, "center", ui_view_center as Imp);
        add_m(view, "safeAreaInsets", ui_view_safe_area_insets as Imp);
        add_m(view, "backgroundColor", ui_view_background_color as Imp);
        add_m(view, "setBackgroundColor:", ui_view_set_background_color as Imp);
        add_m(view, "alpha", ui_view_alpha as Imp);
        add_m(view, "setAlpha:", ui_view_set_alpha as Imp);
        add_m(view, "isHidden", ui_view_is_hidden as Imp);
        add_m(view, "setHidden:", ui_view_set_hidden as Imp);
        add_m(view, "tag", ui_view_tag as Imp);
        add_m(view, "setTag:", ui_view_set_tag as Imp);
        add_m(view, "clipsToBounds", ui_view_clips_to_bounds as Imp);
        add_m(view, "setClipsToBounds:", ui_view_set_clips_to_bounds as Imp);
        add_m(view, "isUserInteractionEnabled", ui_view_user_interaction as Imp);
        add_m(view, "setUserInteractionEnabled:", ui_view_set_user_interaction as Imp);
        add_m(view, "contentScaleFactor", ui_view_content_scale as Imp);
        add_m(view, "setContentScaleFactor:", ui_view_set_content_scale as Imp);
        add_m(view, "addSubview:", ui_view_add_subview as Imp);
        add_m(view, "removeFromSuperview", ui_view_remove_from_superview as Imp);
        add_m(view, "superview", ui_view_superview as Imp);
        add_m(view, "subviews", ui_view_subviews as Imp);
        add_m(view, "setNeedsDisplay", ui_view_set_needs_display as Imp);
        add_m(view, "setNeedsLayout", ui_view_set_needs_layout as Imp);
        add_m(view, "layoutSubviews", ui_view_layout_subviews as Imp);
        add_m(view, "drawRect:", ui_view_draw_rect as Imp);
        add_m(view, "addGestureRecognizer:", ui_view_add_gesture_recognizer as Imp);
        add_m(view, "removeGestureRecognizer:", ui_view_remove_gesture_recognizer as Imp);
        add_m(view, "gestureRecognizers", ui_view_gesture_recognizers as Imp);
        add_m(view, "hitTest:withEvent:", ui_view_hit_test as Imp);

        let win = register_class("UIWindow", "UIView");
        add_m(win, "initWithWindowScene:", ui_window_init_with_scene as Imp);
        add_m(win, "rootViewController", ui_window_root_vc as Imp);
        add_m(win, "setRootViewController:", ui_window_set_root_vc as Imp);
        add_m(win, "makeKeyAndVisible", ui_window_make_key_and_visible as Imp);

        let vc = register_class("UIViewController", "UIResponder");
        add_m(vc, "view", ui_vc_view as Imp);
        add_m(vc, "setView:", ui_vc_set_view as Imp);
        add_m(vc, "loadView", ui_vc_load_view as Imp);
        add_m(vc, "viewDidLoad", ui_vc_noop as Imp);
        add_m(vc, "viewWillAppear:", ui_vc_noop as Imp);
        add_m(vc, "viewDidAppear:", ui_vc_noop as Imp);
        add_m(vc, "viewWillDisappear:", ui_vc_noop as Imp);
        add_m(vc, "viewDidDisappear:", ui_vc_noop as Imp);
        add_m(vc, "title", ui_vc_title as Imp);
        add_m(vc, "setTitle:", ui_vc_set_title as Imp);
        add_m(vc, "navigationController", ui_vc_nav as Imp);
        add_m(vc, "tabBarController", ui_vc_tab_bar as Imp);
        add_m(vc, "presentedViewController", ui_vc_presented as Imp);
        add_m(vc, "presentingViewController", ui_vc_presenting as Imp);
        add_m(vc, "presentViewController:animated:completion:", ui_vc_present as Imp);
        add_m(vc, "dismissViewControllerAnimated:completion:", ui_vc_dismiss as Imp);
        add_m(vc, "addChildViewController:", ui_vc_add_child as Imp);

        let hosting = register_class("UIHostingController", "UIViewController");
        add_m(hosting, "initWithRootView:", ui_hosting_init_with_root as Imp);
        add_m(hosting, "rootView", ui_hosting_root_view as Imp);
        add_m(hosting, "setRootView:", ui_hosting_set_root_view as Imp);
        add_m(hosting, "sizingOptions", ui_hosting_sizing_options as Imp);
        add_m(hosting, "setSizingOptions:", ui_hosting_set_sizing_options as Imp);

        let nav = register_class("UINavigationController", "UIViewController");
        add_m(nav, "initWithRootViewController:", ui_nav_init_root as Imp);
        add_m(nav, "pushViewController:animated:", ui_nav_push as Imp);
        add_m(nav, "popViewControllerAnimated:", ui_nav_pop as Imp);
        add_m(nav, "topViewController", ui_nav_top as Imp);

        let tab = register_class("UITabBarController", "UIViewController");
        add_m(tab, "selectedIndex", ui_tab_selected_index as Imp);
        add_m(tab, "setSelectedIndex:", ui_tab_set_selected_index as Imp);
        add_m(tab, "viewControllers", ui_tab_view_controllers as Imp);
        add_m(tab, "setViewControllers:", ui_tab_set_view_controllers as Imp);
        add_m(tab, "selectedViewController", ui_tab_selected_vc as Imp);

        let label = register_class("UILabel", "UIView");
        add_m(label, "text", ui_label_text as Imp);
        add_m(label, "setText:", ui_label_set_text as Imp);
        add_m(label, "font", ui_label_font as Imp);
        add_m(label, "setFont:", ui_label_set_font as Imp);
        add_m(label, "textColor", ui_label_text_color as Imp);
        add_m(label, "setTextColor:", ui_label_set_text_color as Imp);
        add_m(label, "setTextAlignment:", ui_label_set_alignment as Imp);
        add_m(label, "setNumberOfLines:", ui_label_set_lines as Imp);

        let control = register_class("UIControl", "UIView");
        add_m(control, "addTarget:action:forControlEvents:", ui_control_add_target as Imp);
        add_m(control, "sendActionsForControlEvents:", ui_control_send_actions as Imp);

        let btn = register_class("UIButton", "UIControl");
        add_cm(btn, "buttonWithType:", ui_button_with_type as Imp);
        add_m(btn, "setTitle:forState:", ui_button_set_title as Imp);
        add_m(btn, "titleForState:", ui_button_title_for_state as Imp);
        add_m(btn, "setTitleColor:forState:", ui_button_set_title_color as Imp);

        let img = register_class("UIImage", "NSObject");
        add_cm(img, "imageWithCGImage:", ui_image_with_cgimage as Imp);
        add_cm(img, "imageNamed:", ui_image_named as Imp);
        add_m(img, "CGImage", ui_image_cgimage as Imp);
        add_m(img, "size", ui_image_size as Imp);
        add_m(img, "scale", ui_image_scale as Imp);

        let imgv = register_class("UIImageView", "UIView");
        add_m(imgv, "image", ui_imageview_image as Imp);
        add_m(imgv, "setImage:", ui_imageview_set_image as Imp);

        let scroll = register_class("UIScrollView", "UIView");
        add_m(scroll, "contentSize", ui_scroll_content_size as Imp);
        add_m(scroll, "setContentSize:", ui_scroll_set_content_size as Imp);
        add_m(scroll, "contentOffset", ui_scroll_content_offset as Imp);
        add_m(scroll, "setContentOffset:", ui_scroll_set_content_offset as Imp);
        add_m(scroll, "setContentOffset:animated:", ui_scroll_set_content_offset as Imp);
        add_m(scroll, "isScrollEnabled", ui_scroll_is_enabled as Imp);
        add_m(scroll, "setScrollEnabled:", ui_scroll_set_enabled as Imp);

        let table = register_class("UITableView", "UIScrollView");
        add_m(table, "dataSource", ui_table_data_source as Imp);
        add_m(table, "setDataSource:", ui_table_set_data_source as Imp);
        add_m(table, "delegate", ui_table_delegate as Imp);
        add_m(table, "setDelegate:", ui_table_set_delegate as Imp);
        add_m(table, "rowHeight", ui_table_row_height as Imp);
        add_m(table, "setRowHeight:", ui_table_set_row_height as Imp);
        add_m(table, "registerClass:forCellReuseIdentifier:", ui_table_register_class as Imp);
        add_m(table, "dequeueReusableCellWithIdentifier:", ui_table_dequeue_cell as Imp);
        add_m(table, "dequeueReusableCellWithIdentifier:forIndexPath:", ui_table_dequeue_cell_for_ip as Imp);
        add_m(table, "reloadData", ui_table_reload_data as Imp);

        let cell = register_class("UITableViewCell", "UIView");
        add_m(cell, "initWithStyle:reuseIdentifier:", ui_cell_init_with_style as Imp);
        add_m(cell, "reuseIdentifier", ui_cell_reuse_id as Imp);
        add_m(cell, "contentView", ui_cell_content_view as Imp);
        add_m(cell, "textLabel", ui_cell_text_label as Imp);
        add_m(cell, "detailTextLabel", ui_cell_detail_label as Imp);
        add_m(cell, "imageView", ui_cell_image_view as Imp);
        add_m(cell, "accessoryType", ui_cell_accessory_type as Imp);
        add_m(cell, "setAccessoryType:", ui_cell_set_accessory_type as Imp);

        let _cv_layout = register_class("UICollectionViewLayout", "NSObject");
        let flow = register_class("UICollectionViewFlowLayout", "UICollectionViewLayout");
        add_m(flow, "itemSize", ui_flow_item_size as Imp);
        add_m(flow, "setItemSize:", ui_flow_set_item_size as Imp);
        add_m(flow, "minimumLineSpacing", ui_flow_min_line_spacing as Imp);
        add_m(flow, "setMinimumLineSpacing:", ui_flow_set_min_line_spacing as Imp);
        add_m(flow, "minimumInteritemSpacing", ui_flow_min_interitem_spacing as Imp);
        add_m(flow, "setMinimumInteritemSpacing:", ui_flow_set_min_interitem_spacing as Imp);
        add_m(flow, "scrollDirection", ui_flow_scroll_direction as Imp);
        add_m(flow, "setScrollDirection:", ui_flow_set_scroll_direction as Imp);

        let cv = register_class("UICollectionView", "UIScrollView");
        add_m(cv, "initWithFrame:collectionViewLayout:", ui_cv_init_with_layout as Imp);
        add_m(cv, "dataSource", ui_cv_data_source as Imp);
        add_m(cv, "setDataSource:", ui_cv_set_data_source as Imp);
        add_m(cv, "delegate", ui_cv_delegate as Imp);
        add_m(cv, "setDelegate:", ui_cv_set_delegate as Imp);
        add_m(cv, "registerClass:forCellWithReuseIdentifier:", ui_cv_register_class as Imp);
        add_m(cv, "dequeueReusableCellWithReuseIdentifier:forIndexPath:", ui_cv_dequeue_cell as Imp);
        add_m(cv, "reloadData", ui_cv_reload_data as Imp);

        let cv_cell = register_class("UICollectionViewCell", "UIView");
        add_m(cv_cell, "contentView", ui_cell_content_view as Imp);
        add_m(cv_cell, "isSelected", ui_cv_cell_selected as Imp);
        add_m(cv_cell, "setSelected:", ui_cv_cell_set_selected as Imp);

        let alert_act = register_class("UIAlertAction", "NSObject");
        add_cm(alert_act, "actionWithTitle:style:handler:", ui_alert_action_create as Imp);
        add_m(alert_act, "title", ui_alert_action_title as Imp);
        add_m(alert_act, "style", ui_alert_action_style as Imp);
        add_m(alert_act, "handler", ui_alert_action_handler as Imp);
        add_m(alert_act, "isEnabled", ui_alert_action_is_enabled as Imp);
        add_m(alert_act, "setEnabled:", ui_alert_action_set_enabled as Imp);

        let alert = register_class("UIAlertController", "UIViewController");
        add_cm(alert, "alertControllerWithTitle:message:preferredStyle:", ui_alert_create as Imp);
        add_m(alert, "title", ui_alert_title as Imp);
        add_m(alert, "message", ui_alert_message as Imp);
        add_m(alert, "preferredStyle", ui_alert_style as Imp);
        add_m(alert, "addAction:", ui_alert_add_action as Imp);
        add_m(alert, "actions", ui_alert_actions as Imp);

        let tf = register_class("UITextField", "UIControl");
        add_m(tf, "text", ui_label_text as Imp);
        add_m(tf, "setText:", ui_label_set_text as Imp);
        add_m(tf, "placeholder", ui_textfield_placeholder as Imp);
        add_m(tf, "setPlaceholder:", ui_textfield_set_placeholder as Imp);
        add_m(tf, "font", ui_label_font as Imp);
        add_m(tf, "setFont:", ui_label_set_font as Imp);
        add_m(tf, "textColor", ui_label_text_color as Imp);
        add_m(tf, "setTextColor:", ui_label_set_text_color as Imp);
        add_m(tf, "borderStyle", ui_textfield_border_style as Imp);
        add_m(tf, "setBorderStyle:", ui_textfield_set_border_style as Imp);

        let stack = register_class("UIStackView", "UIView");
        add_m(stack, "addArrangedSubview:", ui_stack_add_arranged as Imp);
        add_m(stack, "removeArrangedSubview:", ui_stack_remove_arranged as Imp);
        add_m(stack, "arrangedSubviews", ui_stack_arranged_subviews as Imp);
        add_m(stack, "axis", ui_stack_axis as Imp);
        add_m(stack, "setAxis:", ui_stack_set_axis as Imp);
        add_m(stack, "spacing", ui_stack_spacing as Imp);
        add_m(stack, "setSpacing:", ui_stack_set_spacing as Imp);
        add_m(stack, "distribution", ui_stack_distribution as Imp);
        add_m(stack, "setDistribution:", ui_stack_set_distribution as Imp);
        add_m(stack, "layoutSubviews", ui_stack_layout_subviews as Imp);

        let sw = register_class("UISwitch", "UIControl");
        add_m(sw, "isOn", ui_switch_is_on as Imp);
        add_m(sw, "setOn:", ui_switch_set_on as Imp);

        let slider = register_class("UISlider", "UIControl");
        add_m(slider, "value", ui_slider_value as Imp);
        add_m(slider, "setValue:", ui_slider_set_value as Imp);
        add_m(slider, "minimumValue", ui_slider_min_value as Imp);
        add_m(slider, "setMinimumValue:", ui_slider_set_min_value as Imp);
        add_m(slider, "maximumValue", ui_slider_max_value as Imp);
        add_m(slider, "setMaximumValue:", ui_slider_set_max_value as Imp);

        let prog = register_class("UIProgressView", "UIView");
        add_m(prog, "progress", ui_progress_get as Imp);
        add_m(prog, "setProgress:", ui_progress_set as Imp);
        add_m(prog, "setProgress:animated:", ui_progress_set as Imp);

        let act = register_class("UIActivityIndicatorView", "UIView");
        add_m(act, "startAnimating", ui_activity_start as Imp);
        add_m(act, "stopAnimating", ui_activity_stop as Imp);
        add_m(act, "isAnimating", ui_activity_is_animating as Imp);
        add_m(act, "color", ui_label_text_color as Imp);
        add_m(act, "setColor:", ui_label_set_text_color as Imp);

        let seg = register_class("UISegmentedControl", "UIControl");
        add_m(seg, "initWithItems:", ui_segmented_init_with_items as Imp);
        add_m(seg, "numberOfSegments", ui_segmented_count as Imp);
        add_m(seg, "selectedSegmentIndex", ui_segmented_selected as Imp);
        add_m(seg, "setSelectedSegmentIndex:", ui_segmented_set_selected as Imp);
        add_m(seg, "titleForSegmentAtIndex:", ui_segmented_title_at as Imp);

        let color = register_class("UIColor", "NSObject");
        add_cm(color, "colorWithRed:green:blue:alpha:", ui_color_rgba as Imp);
        add_cm(color, "colorWithWhite:alpha:", ui_color_white_alpha as Imp);
        add_cm(color, "whiteColor", ui_color_white as Imp);
        add_cm(color, "blackColor", ui_color_black as Imp);
        add_cm(color, "clearColor", ui_color_clear as Imp);
        add_cm(color, "redColor", ui_color_red as Imp);
        add_cm(color, "greenColor", ui_color_green as Imp);
        add_cm(color, "blueColor", ui_color_blue as Imp);
        add_cm(color, "grayColor", ui_color_gray as Imp);
        add_cm(color, "systemBackgroundColor", ui_color_sys_bg as Imp);
        add_cm(color, "secondarySystemBackgroundColor", ui_color_sec_bg as Imp);
        add_cm(color, "labelColor", ui_color_label as Imp);
        add_cm(color, "secondaryLabelColor", ui_color_sec_label as Imp);
        add_cm(color, "systemBlueColor", ui_color_blue as Imp);
        add_cm(color, "systemRedColor", ui_color_red as Imp);
        add_cm(color, "systemGreenColor", ui_color_green as Imp);
        add_m(color, "CGColor", ui_color_cgcolor as Imp);

        let font = register_class("UIFont", "NSObject");
        add_cm(font, "systemFontOfSize:", ui_font_system as Imp);
        add_cm(font, "boldSystemFontOfSize:", ui_font_bold_system as Imp);
        add_cm(font, "italicSystemFontOfSize:", ui_font_italic_system as Imp);
        add_cm(font, "fontWithName:size:", ui_font_with_name as Imp);
        add_m(font, "pointSize", ui_font_point_size as Imp);
        add_m(font, "fontName", ui_font_name as Imp);
        add_m(font, "familyName", ui_font_family as Imp);

        let _bp = register_class("UIBezierPath", "NSObject");

        let touch = register_class("UITouch", "NSObject");
        add_m(touch, "locationInView:", ui_touch_location as Imp);
        add_m(touch, "previousLocationInView:", ui_touch_prev_location as Imp);
        add_m(touch, "tapCount", ui_touch_tap_count as Imp);
        add_m(touch, "phase", ui_touch_phase as Imp);
        add_m(touch, "view", ui_touch_view as Imp);
        add_m(touch, "window", ui_touch_window as Imp);
        add_m(touch, "timestamp", ui_touch_timestamp as Imp);

        let ev = register_class("UIEvent", "NSObject");
        add_m(ev, "allTouches", ui_event_all_touches as Imp);
        add_m(ev, "timestamp", ui_event_timestamp as Imp);

        let gr = register_class("UIGestureRecognizer", "NSObject");
        add_m(gr, "initWithTarget:action:", ui_gesture_init_with_target as Imp);
        add_m(gr, "addTarget:action:", ui_gesture_add_target as Imp);
        add_m(gr, "view", ui_gesture_view as Imp);
        add_m(gr, "state", ui_gesture_state as Imp);
        add_m(gr, "locationInView:", ui_gesture_location as Imp);
        add_m(gr, "isEnabled", ui_gesture_is_enabled as Imp);
        add_m(gr, "setEnabled:", ui_gesture_set_enabled as Imp);
        let _tap = register_class("UITapGestureRecognizer", "UIGestureRecognizer");
        let _pan = register_class("UIPanGestureRecognizer", "UIGestureRecognizer");
        let _pinch = register_class("UIPinchGestureRecognizer", "UIGestureRecognizer");
    });
}

/// Register all UIKit C symbols, notification constants, and `_OBJC_CLASS_$_UI*` symbols
/// into the unified OSmund Apple ABI table.
pub fn register_symbols(syms: &mut HashMap<&'static str, usize>) {
    init_uikit_classes();

    let fns: &[(&'static str, usize)] = &[
        ("_UIApplicationMain", ui_application_main as *const () as usize),
        ("_UIGraphicsGetCurrentContext", ui_graphics_get_current_context as *const () as usize),
        ("_UIGraphicsPushContext", ui_graphics_push_context as *const () as usize),
        ("_UIGraphicsPopContext", ui_graphics_pop_context as *const () as usize),
        ("_UIGraphicsBeginImageContext", ui_graphics_begin_image_context as *const () as usize),
        (
            "_UIGraphicsBeginImageContextWithOptions",
            ui_graphics_begin_image_context_with_options as *const () as usize,
        ),
        (
            "_UIGraphicsGetImageFromCurrentImageContext",
            ui_graphics_get_image_from_current_image_context as *const () as usize,
        ),
        ("_UIGraphicsEndImageContext", ui_graphics_end_image_context as *const () as usize),
        ("_NSStringFromCGRect", ns_string_from_cgrect as *const () as usize),
        ("_NSStringFromCGSize", ns_string_from_cgsize as *const () as usize),
        ("_NSStringFromCGPoint", ns_string_from_cgpoint as *const () as usize),
        ("_NSStringFromUIEdgeInsets", ns_string_from_edge_insets as *const () as usize),
        (
            "_UIApplicationDidFinishLaunchingNotification",
            notif_addr(&UI_NOTIF_DID_FINISH_LAUNCHING, "UIApplicationDidFinishLaunchingNotification"),
        ),
        (
            "_UIApplicationDidBecomeActiveNotification",
            notif_addr(&UI_NOTIF_DID_BECOME_ACTIVE, "UIApplicationDidBecomeActiveNotification"),
        ),
        (
            "_UIApplicationWillResignActiveNotification",
            notif_addr(&UI_NOTIF_WILL_RESIGN_ACTIVE, "UIApplicationWillResignActiveNotification"),
        ),
        (
            "_UIApplicationDidEnterBackgroundNotification",
            notif_addr(&UI_NOTIF_DID_ENTER_BG, "UIApplicationDidEnterBackgroundNotification"),
        ),
        (
            "_UIApplicationWillEnterForegroundNotification",
            notif_addr(&UI_NOTIF_WILL_ENTER_FG, "UIApplicationWillEnterForegroundNotification"),
        ),
        (
            "_UIApplicationWillTerminateNotification",
            notif_addr(&UI_NOTIF_WILL_TERMINATE, "UIApplicationWillTerminateNotification"),
        ),
        (
            "_UISceneWillConnectNotification",
            notif_addr(&UI_NOTIF_SCENE_WILL_CONNECT, "UISceneWillConnectNotification"),
        ),
        (
            "_UIKeyboardWillShowNotification",
            notif_addr(&UI_NOTIF_KB_WILL_SHOW, "UIKeyboardWillShowNotification"),
        ),
        (
            "_UIKeyboardWillHideNotification",
            notif_addr(&UI_NOTIF_KB_WILL_HIDE, "UIKeyboardWillHideNotification"),
        ),
    ];
    for &(k, v) in fns {
        syms.insert(k, v);
    }

    const CLASS_SYMS: &[(&str, &str, &str)] = &[
        ("UIResponder", "_OBJC_CLASS_$_UIResponder", "_OBJC_METACLASS_$_UIResponder"),
        ("UIApplication", "_OBJC_CLASS_$_UIApplication", "_OBJC_METACLASS_$_UIApplication"),
        ("UIScene", "_OBJC_CLASS_$_UIScene", "_OBJC_METACLASS_$_UIScene"),
        ("UIWindowScene", "_OBJC_CLASS_$_UIWindowScene", "_OBJC_METACLASS_$_UIWindowScene"),
        ("UIScreen", "_OBJC_CLASS_$_UIScreen", "_OBJC_METACLASS_$_UIScreen"),
        ("UIDevice", "_OBJC_CLASS_$_UIDevice", "_OBJC_METACLASS_$_UIDevice"),
        ("UIView", "_OBJC_CLASS_$_UIView", "_OBJC_METACLASS_$_UIView"),
        ("UIWindow", "_OBJC_CLASS_$_UIWindow", "_OBJC_METACLASS_$_UIWindow"),
        ("UIViewController", "_OBJC_CLASS_$_UIViewController", "_OBJC_METACLASS_$_UIViewController"),
        ("UINavigationController", "_OBJC_CLASS_$_UINavigationController", "_OBJC_METACLASS_$_UINavigationController"),
        ("UITabBarController", "_OBJC_CLASS_$_UITabBarController", "_OBJC_METACLASS_$_UITabBarController"),
        ("UILabel", "_OBJC_CLASS_$_UILabel", "_OBJC_METACLASS_$_UILabel"),
        ("UIControl", "_OBJC_CLASS_$_UIControl", "_OBJC_METACLASS_$_UIControl"),
        ("UIButton", "_OBJC_CLASS_$_UIButton", "_OBJC_METACLASS_$_UIButton"),
        ("UIImage", "_OBJC_CLASS_$_UIImage", "_OBJC_METACLASS_$_UIImage"),
        ("UIImageView", "_OBJC_CLASS_$_UIImageView", "_OBJC_METACLASS_$_UIImageView"),
        ("UIScrollView", "_OBJC_CLASS_$_UIScrollView", "_OBJC_METACLASS_$_UIScrollView"),
        ("UITableView", "_OBJC_CLASS_$_UITableView", "_OBJC_METACLASS_$_UITableView"),
        ("UITextField", "_OBJC_CLASS_$_UITextField", "_OBJC_METACLASS_$_UITextField"),
        ("UISwitch", "_OBJC_CLASS_$_UISwitch", "_OBJC_METACLASS_$_UISwitch"),
        ("UISlider", "_OBJC_CLASS_$_UISlider", "_OBJC_METACLASS_$_UISlider"),
        ("UIStackView", "_OBJC_CLASS_$_UIStackView", "_OBJC_METACLASS_$_UIStackView"),
        ("UIColor", "_OBJC_CLASS_$_UIColor", "_OBJC_METACLASS_$_UIColor"),
        ("UIFont", "_OBJC_CLASS_$_UIFont", "_OBJC_METACLASS_$_UIFont"),
        ("UIBezierPath", "_OBJC_CLASS_$_UIBezierPath", "_OBJC_METACLASS_$_UIBezierPath"),
        ("UITouch", "_OBJC_CLASS_$_UITouch", "_OBJC_METACLASS_$_UITouch"),
        ("UIEvent", "_OBJC_CLASS_$_UIEvent", "_OBJC_METACLASS_$_UIEvent"),
        ("UIGestureRecognizer", "_OBJC_CLASS_$_UIGestureRecognizer", "_OBJC_METACLASS_$_UIGestureRecognizer"),
        ("UITapGestureRecognizer", "_OBJC_CLASS_$_UITapGestureRecognizer", "_OBJC_METACLASS_$_UITapGestureRecognizer"),
        ("UIPanGestureRecognizer", "_OBJC_CLASS_$_UIPanGestureRecognizer", "_OBJC_METACLASS_$_UIPanGestureRecognizer"),
        ("UIPinchGestureRecognizer", "_OBJC_CLASS_$_UIPinchGestureRecognizer", "_OBJC_METACLASS_$_UIPinchGestureRecognizer"),
    ];
    for &(name, cls_sym, meta_sym) in CLASS_SYMS {
        let cls = cls_by_name(name);
        if !cls.is_null() {
            syms.insert(cls_sym, cls as usize);
            let meta = object_getClass(cls as Id);
            if !meta.is_null() {
                syms.insert(meta_sym, meta as usize);
            }
        }
    }
}

/// Helper to read a C string safely (exported for diagnostics).
pub unsafe fn cstr_to_string(ptr: *const c_char) -> Option<String> {
    if ptr.is_null() {
        return None;
    }
    Some(unsafe { CStr::from_ptr(ptr) }.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn uikit_registers_all_classes_and_symbols() {
        let mut syms = HashMap::new();
        register_symbols(&mut syms);
        assert!(syms.contains_key("_UIApplicationMain"));
        assert!(syms.contains_key("_UIGraphicsGetCurrentContext"));
        assert!(syms.contains_key("_UIGraphicsBeginImageContextWithOptions"));
        assert!(syms.contains_key("_OBJC_CLASS_$_UIApplication"));
        assert!(syms.contains_key("_OBJC_CLASS_$_UIWindow"));
        assert!(syms.contains_key("_OBJC_CLASS_$_UIViewController"));
        assert!(syms.contains_key("_OBJC_CLASS_$_UINavigationController"));
        assert!(syms.contains_key("_OBJC_CLASS_$_UILabel"));
        assert!(syms.contains_key("_OBJC_CLASS_$_UIButton"));
        assert!(syms.contains_key("_OBJC_CLASS_$_UITouch"));
    }

    #[test]
    fn uiview_hierarchy_and_uiviewcontroller_lifecycle() {
        init_uikit_classes();
        let vc = new_instance("UIViewController");
        send(vc, "setTitle:", nsstring_from_str("Home") as usize, 0, 0, 0);
        assert_eq!(nsstring_to_string(send(vc, "title", 0, 0, 0, 0)).as_deref(), Some("Home"));

        let root_view = send(vc, "view", 0, 0, 0, 0);
        assert!(!root_view.is_null());

        let label = new_instance("UILabel");
        send(label, "setText:", nsstring_from_str("Hello iOS on OSmund") as usize, 0, 0, 0);
        assert_eq!(
            nsstring_to_string(send(label, "text", 0, 0, 0, 0)).as_deref(),
            Some("Hello iOS on OSmund")
        );
        send(root_view, "addSubview:", label as usize, 0, 0, 0);
        assert_eq!(send(label, "superview", 0, 0, 0, 0), root_view);

        // Navigation stack push/pop
        let detail = new_instance("UIViewController");
        let nav = send(new_instance("UINavigationController"), "initWithRootViewController:", vc as usize, 0, 0, 0);
        assert_eq!(send(nav, "topViewController", 0, 0, 0, 0), vc);
        send(nav, "pushViewController:animated:", detail as usize, 1, 0, 0);
        assert_eq!(send(nav, "topViewController", 0, 0, 0, 0), detail);
        assert_eq!(send(detail, "navigationController", 0, 0, 0, 0), nav);
        let popped = send(nav, "popViewControllerAnimated:", 1, 0, 0, 0);
        assert_eq!(popped, detail);
        assert_eq!(send(nav, "topViewController", 0, 0, 0, 0), vc);
    }

    #[test]
    fn uibutton_target_action_and_touch_event() {
        static TAPS: AtomicUsize = AtomicUsize::new(0);
        extern "C-unwind" fn on_tap(_self: Id, _sel: Sel, _sender: Id) {
            TAPS.fetch_add(1, Ordering::SeqCst);
        }

        init_uikit_classes();
        let target_cls = register_class("OsmundTestTapTarget", "NSObject");
        add_m(target_cls, "handleTap:", on_tap as Imp);
        let target = new_instance("OsmundTestTapTarget");

        let btn = send(cls_by_name("UIButton") as Id, "buttonWithType:", 1, 0, 0, 0);
        send(btn, "setTitle:forState:", nsstring_from_str("Tap Me") as usize, 0, 0, 0);
        assert_eq!(
            nsstring_to_string(send(btn, "titleForState:", 0, 0, 0, 0)).as_deref(),
            Some("Tap Me")
        );
        send(
            btn,
            "addTarget:action:forControlEvents:",
            target as usize,
            intern_sel("handleTap:") as usize,
            1 << 6, // UIControlEventTouchUpInside
            0,
        );
        send(btn, "sendActionsForControlEvents:", 1 << 6, 0, 0, 0);
        assert_eq!(TAPS.load(Ordering::SeqCst), 1);

        let touch = create_touch(120.5, 240.25, 0, 1, btn, std::ptr::null_mut());
        let event = create_touch_event(&[touch], 42.5);
        assert_eq!(send(touch, "tapCount", 0, 0, 0, 0) as usize, 1);
        assert_eq!(send(touch, "view", 0, 0, 0, 0), btn);
        assert!(!send(event, "allTouches", 0, 0, 0, 0).is_null());
    }

    #[test]
    fn uigraphics_image_context_renders_cgimage() {
        init_uikit_classes();
        ui_graphics_begin_image_context_with_options(CGSize { width: 32.0, height: 32.0 }, true, 2.0);
        let ctx = ui_graphics_get_current_context();
        assert!(!ctx.is_null());
        let img = ui_graphics_get_image_from_current_image_context();
        assert!(!img.is_null());
        assert!(!send(img, "CGImage", 0, 0, 0, 0).is_null());
        ui_graphics_end_image_context();
        assert!(ui_graphics_get_current_context().is_null());
    }

    #[test]
    fn ui_application_main_runs_delegate_lifecycle() {
        static LAUNCHED: AtomicUsize = AtomicUsize::new(0);
        static TERMINATED: AtomicUsize = AtomicUsize::new(0);

        extern "C-unwind" fn did_launch(_self: Id, _sel: Sel, _app: Id, _opts: Id) -> usize {
            LAUNCHED.fetch_add(1, Ordering::SeqCst);
            1
        }
        extern "C-unwind" fn will_term(_self: Id, _sel: Sel, _app: Id) {
            TERMINATED.fetch_add(1, Ordering::SeqCst);
        }

        init_uikit_classes();
        let del_cls = register_class("OsmundTestIosAppDelegate", "NSObject");
        add_m(del_cls, "application:didFinishLaunchingWithOptions:", did_launch as Imp);
        add_m(del_cls, "applicationWillTerminate:", will_term as Imp);

        let rc = ui_application_main(
            0,
            std::ptr::null(),
            std::ptr::null_mut(),
            nsstring_from_str("OsmundTestIosAppDelegate"),
        );
        assert_eq!(rc, 0);
        assert_eq!(LAUNCHED.load(Ordering::SeqCst), 1);
        assert_eq!(TERMINATED.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn uikit_renders_flipped_y_and_colored_label_pixels() {
        init_uikit_classes();
        let win = new_instance("UIWindow");
        set_app_msg_fp_and_rect([0.0, 0.0, 200.0, 200.0], [0.0, 0.0, 200.0, 200.0]);
        send(win, "initWithFrame:", 0, 0, 0, 0);

        let lbl = new_instance("UILabel");
        // Top-left UIKit rect: y=10..50 (must land in the TOP half of the 200px image, NOT bottom!)
        set_app_msg_fp_and_rect([10.0, 10.0, 180.0, 40.0], [10.0, 10.0, 180.0, 40.0]);
        send(lbl, "initWithFrame:", 0, 0, 0, 0);
        let red = send(cls_by_name("UIColor") as Id, "redColor", 0, 0, 0, 0);
        let white = send(cls_by_name("UIColor") as Id, "whiteColor", 0, 0, 0, 0);
        send(lbl, "setBackgroundColor:", red as usize, 0, 0, 0);
        send(lbl, "setTextColor:", white as usize, 0, 0, 0);
        send(lbl, "setText:", nsstring_from_str("OSmund") as usize, 0, 0, 0);
        send(win, "addSubview:", lbl as usize, 0, 0, 0);

        let mut ctx = CGContext::new(200, 200);
        render_uiview_tree(win as usize, &mut ctx as *mut CGContext as Id, 0.0, 0.0);
        let px = ctx.pixels();
        // Top row y=25, x=20 must have non-zero red fill; bottom row y=175, x=20 must remain transparent/0!
        let top_idx = (25 * 200 + 20) * 4;
        let bot_idx = (175 * 200 + 20) * 4;
        assert!(px[top_idx + 3] > 200, "expected flipped-Y UIKit view to paint in top half");
        assert_eq!(px[bot_idx + 3], 0, "expected bottom half outside UIKit rect to stay unpainted");
    }

    #[test]
    fn uikit_interactive_controls_stack_scroll_gestures_and_rendering() {
        static BTN_CLICKS: AtomicUsize = AtomicUsize::new(0);
        static SW_CHANGES: AtomicUsize = AtomicUsize::new(0);
        static SLIDER_CHANGES: AtomicUsize = AtomicUsize::new(0);
        static TAP_GESTURES: AtomicUsize = AtomicUsize::new(0);

        extern "C-unwind" fn on_btn(_self: Id, _sel: Sel, _sender: Id) {
            BTN_CLICKS.fetch_add(1, Ordering::SeqCst);
        }
        extern "C-unwind" fn on_sw(_self: Id, _sel: Sel, _sender: Id) {
            SW_CHANGES.fetch_add(1, Ordering::SeqCst);
        }
        extern "C-unwind" fn on_slider(_self: Id, _sel: Sel, _sender: Id) {
            SLIDER_CHANGES.fetch_add(1, Ordering::SeqCst);
        }
        extern "C-unwind" fn on_tap_gr(_self: Id, _sel: Sel, _gr: Id) {
            TAP_GESTURES.fetch_add(1, Ordering::SeqCst);
        }

        init_uikit_classes();
        let target_cls = register_class("OsmundInteractiveTestTarget", "NSObject");
        add_m(target_cls, "onBtn:", on_btn as Imp);
        add_m(target_cls, "onSw:", on_sw as Imp);
        add_m(target_cls, "onSlider:", on_slider as Imp);
        add_m(target_cls, "onTapGr:", on_tap_gr as Imp);
        let target = new_instance("OsmundInteractiveTestTarget");

        let win = new_instance("UIWindow");
        set_app_msg_fp_and_rect([0.0, 0.0, 390.0, 400.0], [0.0, 0.0, 390.0, 400.0]);
        send(win, "initWithFrame:", 0, 0, 0, 0);

        // Vertical UIStackView with 3 controls: UIButton, UISwitch, UISlider
        let stack = new_instance("UIStackView");
        set_app_msg_fp_and_rect([20.0, 20.0, 300.0, 170.0], [20.0, 20.0, 300.0, 170.0]);
        send(stack, "initWithFrame:", 0, 0, 0, 0);
        send(stack, "setAxis:", 1, 0, 0, 0); // Vertical
        set_app_msg_fp_and_rect([10.0, 0.0, 0.0, 0.0], [0.0; 4]);
        send(stack, "setSpacing:", 0, 0, 0, 0);
        send(win, "addSubview:", stack as usize, 0, 0, 0);

        let btn = send(cls_by_name("UIButton") as Id, "buttonWithType:", 1, 0, 0, 0);
        send(btn, "setTitle:forState:", nsstring_from_str("Go") as usize, 0, 0, 0);
        send(btn, "addTarget:action:forControlEvents:", target as usize, intern_sel("onBtn:") as usize, 1 << 6, 0);
        send(stack, "addArrangedSubview:", btn as usize, 0, 0, 0);

        let sw = new_instance("UISwitch");
        send(sw, "addTarget:action:forControlEvents:", target as usize, intern_sel("onSw:") as usize, 1 << 12, 0);
        send(stack, "addArrangedSubview:", sw as usize, 0, 0, 0);

        let slider = new_instance("UISlider");
        send(slider, "addTarget:action:forControlEvents:", target as usize, intern_sel("onSlider:") as usize, 1 << 12, 0);
        send(stack, "addArrangedSubview:", slider as usize, 0, 0, 0);

        // UITextField with placeholder + UITapGestureRecognizer
        let tf = new_instance("UITextField");
        set_app_msg_fp_and_rect([20.0, 210.0, 300.0, 40.0], [20.0, 210.0, 300.0, 40.0]);
        send(tf, "initWithFrame:", 0, 0, 0, 0);
        send(tf, "setPlaceholder:", nsstring_from_str("Enter name") as usize, 0, 0, 0);
        let tap_gr = send(
            new_instance("UITapGestureRecognizer"),
            "initWithTarget:action:",
            target as usize,
            intern_sel("onTapGr:") as usize,
            0,
            0,
        );
        send(tf, "addGestureRecognizer:", tap_gr as usize, 0, 0, 0);
        send(win, "addSubview:", tf as usize, 0, 0, 0);

        // Stack items are each (170 - 20) / 3 = 50px tall:
        //   btn: y=20..70, sw: y=80..130, slider: y=140..190
        assert_eq!(dispatch_touch_point(win, 50.0, 45.0, 3), btn);
        assert_eq!(BTN_CLICKS.load(Ordering::SeqCst), 1);

        assert_eq!(send(sw, "isOn", 0, 0, 0, 0) as usize, 0);
        assert_eq!(dispatch_touch_point(win, 50.0, 105.0, 3), sw);
        assert_eq!(send(sw, "isOn", 0, 0, 0, 0) as usize, 1);
        assert_eq!(SW_CHANGES.load(Ordering::SeqCst), 1);

        // Tap slider at midpoint (x = 20 + 150 = 170) -> value ~= 0.5
        assert_eq!(dispatch_touch_point(win, 170.0, 165.0, 3), slider);
        assert_eq!(SLIDER_CHANGES.load(Ordering::SeqCst), 1);
        let slider_val = store().lock().unwrap().views.get(&(slider as usize)).unwrap().slider_value;
        assert!((slider_val - 0.5).abs() < 0.05, "expected slider_val ~0.5, got {slider_val}");

        // Tap UITextField -> triggers UITapGestureRecognizer
        assert_eq!(dispatch_touch_point(win, 60.0, 230.0, 3), tf);
        assert_eq!(TAP_GESTURES.load(Ordering::SeqCst), 1);

        // Render full interactive tree into CGContext and verify non-zero switch/slider/textfield pixels
        let mut ctx = CGContext::new(390, 400);
        render_uiview_tree(win as usize, &mut ctx as *mut CGContext as Id, 0.0, 0.0);
        let px = ctx.pixels();
        let sw_idx = (95 * 390 + 30) * 4; // inside UISwitch (20..71, 80..111)
        assert!(px[sw_idx + 3] > 200, "expected UISwitch to render visible pixels");
        let tf_idx = (225 * 390 + 30) * 4; // inside UITextField (20..320, 210..250)
        assert!(px[tf_idx + 3] > 200, "expected UITextField to render visible pixels");
    }

    #[test]
    fn uikit_imageview_blits_cgimage_pixels() {
        init_uikit_classes();
        ui_graphics_begin_image_context_with_options(CGSize { width: 24.0, height: 24.0 }, true, 1.0);
        let img_ctx = ui_graphics_get_current_context();
        {
            let c = unsafe { &mut *(img_ctx as *mut CGContext) };
            c.set_rgb_fill_color(0.1, 0.9, 0.3, 1.0);
            c.fill_rect(CGRect::new(0.0, 0.0, 24.0, 24.0));
        }
        let ui_img = ui_graphics_get_image_from_current_image_context();
        ui_graphics_end_image_context();

        let iv = new_instance("UIImageView");
        set_app_msg_fp_and_rect([10.0, 12.0, 24.0, 24.0], [10.0, 12.0, 24.0, 24.0]);
        send(iv, "initWithFrame:", 0, 0, 0, 0);
        send(iv, "setImage:", ui_img as usize, 0, 0, 0);

        let mut out_ctx = CGContext::new(64, 64);
        render_uiview_tree(iv as usize, &mut out_ctx as *mut CGContext as Id, 0.0, 0.0);
        let px = out_ctx.pixels();
        let inside = (20 * 64 + 20) * 4;
        let outside = (2 * 64 + 2) * 4;
        assert!(px[inside + 3] > 200, "expected UIImageView to blit CGImage pixels");
        assert!(px[inside + 1] > 180, "expected green channel from blitted CGImage");
        assert_eq!(px[outside + 3], 0, "expected area outside UIImageView to remain empty");
    }

    #[test]
    fn uikit_tableview_datasource_reload_select_and_alert_controller() {
        static SELECTED_ROW: AtomicUsize = AtomicUsize::new(999);

        extern "C-unwind" fn ds_rows(_self: Id, _sel: Sel, _tv: Id, _sec: isize) -> isize {
            3
        }
        extern "C-unwind" fn ds_cell(_self: Id, _sel: Sel, tv: Id, ip: Id) -> Id {
            let cell = send(tv, "dequeueReusableCellWithIdentifier:", nsstring_from_str("row") as usize, 0, 0, 0);
            let row = send(ip, "row", 0, 0, 0, 0) as isize;
            let lbl = send(cell, "textLabel", 0, 0, 0, 0);
            send(lbl, "setText:", nsstring_from_str(&format!("Row {row}")) as usize, 0, 0, 0);
            cell
        }
        extern "C-unwind" fn del_select(_self: Id, _sel: Sel, _tv: Id, ip: Id) {
            let row = send(ip, "row", 0, 0, 0, 0) as usize;
            SELECTED_ROW.store(row, Ordering::SeqCst);
        }

        init_uikit_classes();
        let ds_cls = register_class("OsmundTestTableDS", "NSObject");
        add_m(ds_cls, "tableView:numberOfRowsInSection:", ds_rows as Imp);
        add_m(ds_cls, "tableView:cellForRowAtIndexPath:", ds_cell as Imp);
        add_m(ds_cls, "tableView:didSelectRowAtIndexPath:", del_select as Imp);
        let ds = new_instance("OsmundTestTableDS");

        let win = new_instance("UIWindow");
        set_app_msg_fp_and_rect([0.0, 0.0, 320.0, 300.0], [0.0, 0.0, 320.0, 300.0]);
        send(win, "initWithFrame:", 0, 0, 0, 0);

        let tv = new_instance("UITableView");
        set_app_msg_fp_and_rect([0.0, 0.0, 320.0, 300.0], [0.0, 0.0, 320.0, 300.0]);
        send(tv, "initWithFrame:", 0, 0, 0, 0);
        send(tv, "setDataSource:", ds as usize, 0, 0, 0);
        send(tv, "setDelegate:", ds as usize, 0, 0, 0);
        send(win, "addSubview:", tv as usize, 0, 0, 0);
        send(tv, "reloadData", 0, 0, 0, 0);

        // 3 rows * 44px = 132px contentSize; row 1 sits at y=44..88
        let content_h = store().lock().unwrap().views.get(&(tv as usize)).unwrap().content_size.height;
        assert!((content_h - 132.0).abs() < 0.01);
        let _ = dispatch_touch_point(win, 80.0, 60.0, 3);
        assert_eq!(SELECTED_ROW.load(Ordering::SeqCst), 1);

        // UIAlertController + UIAlertAction
        let alert = send(
            cls_by_name("UIAlertController") as Id,
            "alertControllerWithTitle:message:preferredStyle:",
            nsstring_from_str("Confirm") as usize,
            nsstring_from_str("Proceed?") as usize,
            1,
            0,
        );
        let ok_act = send(
            cls_by_name("UIAlertAction") as Id,
            "actionWithTitle:style:handler:",
            nsstring_from_str("OK") as usize,
            0,
            0,
            0,
        );
        send(alert, "addAction:", ok_act as usize, 0, 0, 0);
        assert_eq!(nsstring_to_string(send(alert, "title", 0, 0, 0, 0)).as_deref(), Some("Confirm"));
        assert_eq!(nsstring_to_string(send(alert, "message", 0, 0, 0, 0)).as_deref(), Some("Proceed?"));
        assert_eq!(nsstring_to_string(send(ok_act, "title", 0, 0, 0, 0)).as_deref(), Some("OK"));
    }

    #[test]
    fn uikit_scene_delegate_lifecycle_connects_window_scene() {
        static SCENE_CONNECTED: AtomicUsize = AtomicUsize::new(0);

        extern "C-unwind" fn app_scene_cfg(_self: Id, _sel: Sel, _app: Id, sess: Id, _opts: Id) -> Id {
            let role = send(sess, "role", 0, 0, 0, 0);
            let cfg = send(
                cls_by_name("UISceneConfiguration") as Id,
                "configurationWithName:sessionRole:",
                nsstring_from_str("Main") as usize,
                role as usize,
                0,
                0,
            );
            let del_cls = cls_by_name("OsmundTestSceneDelegate") as Id;
            send(cfg, "setDelegateClass:", del_cls as usize, 0, 0, 0);
            cfg
        }
        extern "C-unwind" fn scene_will_connect(_self: Id, _sel: Sel, scene: Id, _sess: Id, _opts: Id) {
            let win = send(new_instance("UIWindow"), "initWithWindowScene:", scene as usize, 0, 0, 0);
            assert!(!win.is_null());
            let wins = send(scene, "windows", 0, 0, 0, 0);
            assert_eq!(send(wins, "count", 0, 0, 0, 0) as usize, 1);
            SCENE_CONNECTED.fetch_add(1, Ordering::SeqCst);
        }

        init_uikit_classes();
        let sdel_cls = register_class("OsmundTestSceneDelegate", "NSObject");
        add_m(sdel_cls, "scene:willConnectToSession:options:", scene_will_connect as Imp);

        let adel_cls = register_class("OsmundTestSceneAppDelegate", "NSObject");
        add_m(
            adel_cls,
            "application:configurationForConnectingSceneSession:options:",
            app_scene_cfg as Imp,
        );

        let rc = ui_application_main(
            0,
            std::ptr::null(),
            std::ptr::null_mut(),
            nsstring_from_str("OsmundTestSceneAppDelegate"),
        );
        assert_eq!(rc, 0);
        assert_eq!(SCENE_CONNECTED.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn uikit_cametallayer_composites_gpu_frame_into_uiview() {
        extern "C-unwind" fn metal_layer_class(_cls: Id, _sel: Sel) -> Id {
            cls_by_name("CAMetalLayer") as Id
        }

        init_uikit_classes();
        let mv_cls = register_class("OsmundTestMetalUIView", "UIView");
        add_cm(mv_cls, "layerClass", metal_layer_class as Imp);

        let mv = new_instance("OsmundTestMetalUIView");
        set_app_msg_fp_and_rect([8.0, 8.0, 32.0, 32.0], [8.0, 8.0, 32.0, 32.0]);
        send(mv, "initWithFrame:", 0, 0, 0, 0);
        let layer = send(mv, "layer", 0, 0, 0, 0);
        assert!(!layer.is_null());
        assert!(is_kind_of(layer, "CAMetalLayer"));

        // Publish a solid cyan GPU frame on this CAMetalLayer and composite through render_uiview_tree
        let mut gpu_rgba = vec![0u8; 16 * 16 * 4];
        for px in gpu_rgba.chunks_exact_mut(4) {
            px.copy_from_slice(&[0, 220, 255, 255]);
        }
        obuntu_bridge_gpu::metal::publish_presented_frame(layer as usize, 16, 16, gpu_rgba);

        let mut ctx = CGContext::new(64, 64);
        render_uiview_tree(mv as usize, &mut ctx as *mut CGContext as Id, 0.0, 0.0);
        let px = ctx.pixels();
        let inside = (20 * 64 + 20) * 4;
        assert!(px[inside + 1] > 200 && px[inside + 2] > 240 && px[inside + 3] > 240);
    }

    #[test]
    fn uikit_nav_and_tab_controllers_mount_active_views() {
        init_uikit_classes();
        let vc1 = new_instance("UIViewController");
        send(vc1, "setTitle:", nsstring_from_str("Root") as usize, 0, 0, 0);
        let vc2 = new_instance("UIViewController");
        send(vc2, "setTitle:", nsstring_from_str("Detail") as usize, 0, 0, 0);

        let nav = send(
            new_instance("UINavigationController"),
            "initWithRootViewController:",
            vc1 as usize,
            0,
            0,
            0,
        );
        let nav_view = send(nav, "view", 0, 0, 0, 0);
        assert_eq!(send(send(vc1, "view", 0, 0, 0, 0), "superview", 0, 0, 0, 0), nav_view);

        send(nav, "pushViewController:animated:", vc2 as usize, 1, 0, 0);
        assert_eq!(send(send(vc2, "view", 0, 0, 0, 0), "superview", 0, 0, 0, 0), nav_view);
        assert!(send(send(vc1, "view", 0, 0, 0, 0), "superview", 0, 0, 0, 0).is_null());

        let _ = send(nav, "popViewControllerAnimated:", 1, 0, 0, 0);
        assert_eq!(send(send(vc1, "view", 0, 0, 0, 0), "superview", 0, 0, 0, 0), nav_view);

        // UITabBarController switching
        let t1 = new_instance("UIViewController");
        let t2 = new_instance("UIViewController");
        let arr = send(cls_by_name("NSMutableArray") as Id, "array", 0, 0, 0, 0);
        send(arr, "addObject:", t1 as usize, 0, 0, 0);
        send(arr, "addObject:", t2 as usize, 0, 0, 0);
        let tab = new_instance("UITabBarController");
        send(tab, "setViewControllers:", arr as usize, 0, 0, 0);
        let tab_view = send(tab, "view", 0, 0, 0, 0);
        assert_eq!(send(tab, "selectedViewController", 0, 0, 0, 0), t1);
        assert_eq!(send(send(t1, "view", 0, 0, 0, 0), "superview", 0, 0, 0, 0), tab_view);

        send(tab, "setSelectedIndex:", 1, 0, 0, 0);
        assert_eq!(send(tab, "selectedViewController", 0, 0, 0, 0), t2);
        assert_eq!(send(send(t2, "view", 0, 0, 0, 0), "superview", 0, 0, 0, 0), tab_view);
    }

    #[test]
    fn uikit_collection_view_flow_grid_layout_and_selection() {
        static SELECTED_ITEM: AtomicUsize = AtomicUsize::new(999);

        extern "C-unwind" fn cv_items(_self: Id, _sel: Sel, _cv: Id, _sec: isize) -> isize {
            4
        }
        extern "C-unwind" fn cv_cell(_self: Id, _sel: Sel, cv: Id, ip: Id) -> Id {
            send(
                cv,
                "dequeueReusableCellWithReuseIdentifier:forIndexPath:",
                nsstring_from_str("tile") as usize,
                ip as usize,
                0,
                0,
            )
        }
        extern "C-unwind" fn cv_select(_self: Id, _sel: Sel, _cv: Id, ip: Id) {
            let item = send(ip, "row", 0, 0, 0, 0) as usize;
            SELECTED_ITEM.store(item, Ordering::SeqCst);
        }

        init_uikit_classes();
        let ds_cls = register_class("OsmundTestCollectionDS", "NSObject");
        add_m(ds_cls, "collectionView:numberOfItemsInSection:", cv_items as Imp);
        add_m(ds_cls, "collectionView:cellForItemAtIndexPath:", cv_cell as Imp);
        add_m(ds_cls, "collectionView:didSelectItemAtIndexPath:", cv_select as Imp);
        let ds = new_instance("OsmundTestCollectionDS");

        let layout = new_instance("UICollectionViewFlowLayout");
        set_app_msg_fp_and_rect([100.0, 80.0, 0.0, 0.0], [0.0; 4]);
        send(layout, "setItemSize:", 0, 0, 0, 0);
        set_app_msg_fp_and_rect([10.0, 0.0, 0.0, 0.0], [0.0; 4]);
        send(layout, "setMinimumInteritemSpacing:", 0, 0, 0, 0);
        set_app_msg_fp_and_rect([10.0, 0.0, 0.0, 0.0], [0.0; 4]);
        send(layout, "setMinimumLineSpacing:", 0, 0, 0, 0);

        let win = new_instance("UIWindow");
        set_app_msg_fp_and_rect([0.0, 0.0, 220.0, 220.0], [0.0, 0.0, 220.0, 220.0]);
        send(win, "initWithFrame:", 0, 0, 0, 0);

        let cv = new_instance("UICollectionView");
        set_app_msg_fp_and_rect([0.0, 0.0, 220.0, 220.0], [0.0, 0.0, 220.0, 220.0]);
        send(cv, "initWithFrame:collectionViewLayout:", layout as usize, 0, 0, 0);
        send(cv, "setDataSource:", ds as usize, 0, 0, 0);
        send(cv, "setDelegate:", ds as usize, 0, 0, 0);
        send(win, "addSubview:", cv as usize, 0, 0, 0);
        send(cv, "reloadData", 0, 0, 0, 0);

        // 220px wide with 100px items + 10px gap => 2 columns x 2 rows:
        // item 0: (0, 0), item 1: (110, 0), item 2: (0, 90), item 3: (110, 90)
        let _ = dispatch_touch_point(win, 140.0, 120.0, 3);
        assert_eq!(SELECTED_ITEM.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn uikit_hosting_calayer_border_progress_activity_and_segmented_control() {
        static SEG_EVENTS: AtomicUsize = AtomicUsize::new(0);
        extern "C-unwind" fn on_seg(_self: Id, _sel: Sel, _sender: Id) {
            SEG_EVENTS.fetch_add(1, Ordering::SeqCst);
        }

        init_uikit_classes();
        let target_cls = register_class("OsmundTestSegTarget", "NSObject");
        add_m(target_cls, "onSeg:", on_seg as Imp);
        let target = new_instance("OsmundTestSegTarget");

        // UIHostingController
        let root_obj = new_instance("UIView");
        let hc = send(new_instance("UIHostingController"), "initWithRootView:", root_obj as usize, 0, 0, 0);
        assert_eq!(send(hc, "rootView", 0, 0, 0, 0), root_obj);

        let win = new_instance("UIWindow");
        set_app_msg_fp_and_rect([0.0, 0.0, 300.0, 260.0], [0.0, 0.0, 300.0, 260.0]);
        send(win, "initWithFrame:", 0, 0, 0, 0);

        // CALayer borderWidth + borderColor on UIView
        let card = new_instance("UIView");
        set_app_msg_fp_and_rect([10.0, 10.0, 120.0, 50.0], [10.0, 10.0, 120.0, 50.0]);
        send(card, "initWithFrame:", 0, 0, 0, 0);
        let layer = send(card, "layer", 0, 0, 0, 0);
        let green = send(cls_by_name("UIColor") as Id, "greenColor", 0, 0, 0, 0);
        let green_cg = send(green, "CGColor", 0, 0, 0, 0);
        send(layer, "setBackgroundColor:", green_cg as usize, 0, 0, 0);
        send(win, "addSubview:", card as usize, 0, 0, 0);

        // UIProgressView + UIActivityIndicatorView + UISegmentedControl
        let prog = new_instance("UIProgressView");
        set_app_msg_fp_and_rect([10.0, 80.0, 200.0, 10.0], [10.0, 80.0, 200.0, 10.0]);
        send(prog, "initWithFrame:", 0, 0, 0, 0);
        set_app_msg_fp_and_rect([0.75, 0.0, 0.0, 0.0], [0.0; 4]);
        send(prog, "setProgress:", 0, 0, 0, 0);
        send(win, "addSubview:", prog as usize, 0, 0, 0);

        let act = new_instance("UIActivityIndicatorView");
        set_app_msg_fp_and_rect([220.0, 70.0, 30.0, 30.0], [220.0, 70.0, 30.0, 30.0]);
        send(act, "initWithFrame:", 0, 0, 0, 0);
        send(act, "startAnimating", 0, 0, 0, 0);
        assert_eq!(send(act, "isAnimating", 0, 0, 0, 0) as usize, 1);
        send(win, "addSubview:", act as usize, 0, 0, 0);

        let items = send(cls_by_name("NSMutableArray") as Id, "array", 0, 0, 0, 0);
        send(items, "addObject:", nsstring_from_str("One") as usize, 0, 0, 0);
        send(items, "addObject:", nsstring_from_str("Two") as usize, 0, 0, 0);
        send(items, "addObject:", nsstring_from_str("Three") as usize, 0, 0, 0);
        let seg = send(new_instance("UISegmentedControl"), "initWithItems:", items as usize, 0, 0, 0);
        set_app_msg_fp_and_rect([10.0, 120.0, 240.0, 36.0], [10.0, 120.0, 240.0, 36.0]);
        send(seg, "setFrame:", 0, 0, 0, 0);
        send(seg, "addTarget:action:forControlEvents:", target as usize, intern_sel("onSeg:") as usize, 1 << 12, 0);
        send(win, "addSubview:", seg as usize, 0, 0, 0);

        assert_eq!(send(seg, "numberOfSegments", 0, 0, 0, 0) as usize, 3);
        assert_eq!(send(seg, "selectedSegmentIndex", 0, 0, 0, 0) as isize, 0);
        // Tap 3rd segment (x = 10 + 200 = 210)
        assert_eq!(dispatch_touch_point(win, 210.0, 138.0, 3), seg);
        assert_eq!(send(seg, "selectedSegmentIndex", 0, 0, 0, 0) as isize, 2);
        assert_eq!(SEG_EVENTS.load(Ordering::SeqCst), 1);

        let mut ctx = CGContext::new(300, 260);
        render_uiview_tree(win as usize, &mut ctx as *mut CGContext as Id, 0.0, 0.0);
        let px = ctx.pixels();
        let card_px = (30 * 300 + 50) * 4;
        let prog_px = (85 * 300 + 50) * 4;
        assert!(px[card_px + 1] > 180 && px[card_px + 3] > 200, "CALayer backgroundColor must paint");
        assert!(px[prog_px + 2] > 200 && px[prog_px + 3] > 200, "UIProgressView blue bar must paint");
    }
}
