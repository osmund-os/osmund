//! Universal (arm64 + x86_64) iOS 13+ `UISceneDelegate` + `UINavigationController` +
//! Metal GPU (`CAMetalLayer` -> SPIR-V -> Vulkan 1.3) `.ipa` sample application for OSmund.
//!
//! Build & run natively on Linux, Windows 11, or OSmund Mobile:
//! ```bash
//! obuntu-mac-aot build samples/apps/ios_metal/main.rs \
//!     --name OsmundIosMetal \
//!     --framework UIKit --framework Foundation --framework CoreGraphics \
//!     --framework QuartzCore --framework Metal \
//!     --arch universal --release --ipa --out dist
//! obuntu-mac-aot exec dist/OsmundIosMetal.ipa
//! ```

use std::ffi::{c_char, c_int, c_void, CString};

type Id = *mut c_void;
type Sel = *const c_char;

#[repr(C)]
#[derive(Clone, Copy)]
struct CGRect {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CGSize {
    w: f64,
    h: f64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct MTLClearColor {
    r: f64,
    g: f64,
    b: f64,
    a: f64,
}

#[link(name = "objc")]
extern "C" {
    fn objc_getClass(name: *const c_char) -> Id;
    fn object_getClass(obj: Id) -> Id;
    fn sel_registerName(name: *const c_char) -> Sel;
    fn objc_allocateClassPair(supercls: Id, name: *const c_char, extra: usize) -> Id;
    fn class_addMethod(cls: Id, sel: Sel, imp: *const c_void, types: *const c_char) -> i8;
    fn objc_registerClassPair(cls: Id);
    fn objc_msgSend();
}

#[link(name = "UIKit", kind = "framework")]
extern "C" {
    fn UIApplicationMain(argc: c_int, argv: *const *const c_char, principal: Id, delegate: Id) -> c_int;
}

#[link(name = "Metal", kind = "framework")]
extern "C" {
    fn MTLCreateSystemDefaultDevice() -> Id;
}

const MSL_SHADER: &str = r#"
#include <metal_stdlib>
using namespace metal;

struct VOut {
    float4 pos [[position]];
    float4 col;
};

vertex VOut vs_main(uint vid [[vertex_id]]) {
    float2 pts[3] = {
        float2( 0.0,  0.75),
        float2(-0.75, -0.65),
        float2( 0.75, -0.65)
    };
    float4 cols[3] = {
        float4(0.10, 0.85, 1.00, 1.0),
        float4(0.95, 0.25, 0.55, 1.0),
        float4(1.00, 0.80, 0.15, 1.0)
    };
    VOut o;
    o.pos = float4(pts[vid], 0.0, 1.0);
    o.col = cols[vid];
    return o;
}

fragment float4 fs_main(VOut in [[stage_in]]) {
    return in.col;
}
"#;

#[inline]
unsafe fn cls(name: &str) -> Id {
    let cs = CString::new(name).unwrap();
    objc_getClass(cs.as_ptr())
}

#[inline]
unsafe fn sel(name: &str) -> Sel {
    let cs = CString::new(name).unwrap();
    sel_registerName(cs.as_ptr())
}

#[inline]
unsafe fn send0(obj: Id, s: &str) -> Id {
    let f: unsafe extern "C" fn(Id, Sel) -> Id = std::mem::transmute(objc_msgSend as *const ());
    f(obj, sel(s))
}

#[inline]
unsafe fn send1(obj: Id, s: &str, a0: usize) -> Id {
    let f: unsafe extern "C" fn(Id, Sel, usize) -> Id = std::mem::transmute(objc_msgSend as *const ());
    f(obj, sel(s), a0)
}

#[inline]
unsafe fn send2(obj: Id, s: &str, a0: usize, a1: usize) -> Id {
    let f: unsafe extern "C" fn(Id, Sel, usize, usize) -> Id =
        std::mem::transmute(objc_msgSend as *const ());
    f(obj, sel(s), a0, a1)
}

#[inline]
unsafe fn send3(obj: Id, s: &str, a0: usize, a1: usize, a2: usize) -> Id {
    let f: unsafe extern "C" fn(Id, Sel, usize, usize, usize) -> Id =
        std::mem::transmute(objc_msgSend as *const ());
    f(obj, sel(s), a0, a1, a2)
}

#[inline]
unsafe fn send_rect(obj: Id, s: &str, r: CGRect) -> Id {
    let f: unsafe extern "C" fn(Id, Sel, CGRect) -> Id =
        std::mem::transmute(objc_msgSend as *const ());
    f(obj, sel(s), r)
}

#[inline]
unsafe fn send_size(obj: Id, s: &str, sz: CGSize) -> Id {
    let f: unsafe extern "C" fn(Id, Sel, CGSize) -> Id =
        std::mem::transmute(objc_msgSend as *const ());
    f(obj, sel(s), sz)
}

#[inline]
unsafe fn send_clear_color(obj: Id, s: &str, c: MTLClearColor) -> Id {
    let f: unsafe extern "C" fn(Id, Sel, MTLClearColor) -> Id =
        std::mem::transmute(objc_msgSend as *const ());
    f(obj, sel(s), c)
}

#[inline]
unsafe fn nsstr(s: &str) -> Id {
    let cs = CString::new(s).unwrap();
    send1(cls("NSString"), "stringWithUTF8String:", cs.as_ptr() as usize)
}

extern "C" fn metal_view_layer_class(_cls: Id, _sel: Sel) -> Id {
    unsafe { cls("CAMetalLayer") }
}

extern "C" fn app_scene_config(_self: Id, _sel: Sel, _app: Id, session: Id, _opts: Id) -> Id {
    unsafe {
        let role = send0(session, "role");
        let cfg = send2(
            cls("UISceneConfiguration"),
            "configurationWithName:sessionRole:",
            nsstr("Default") as usize,
            role as usize,
        );
        send1(cfg, "setDelegateClass:", cls("OsmundIosMetalSceneDelegate") as usize);
        cfg
    }
}

extern "C" fn scene_will_connect(_self: Id, _sel: Sel, scene: Id, _session: Id, _opts: Id) {
    unsafe {
        let win = send1(send0(cls("UIWindow"), "alloc"), "initWithWindowScene:", scene as usize);
        let bg = send0(cls("UIColor"), "systemBackgroundColor");
        send1(win, "setBackgroundColor:", bg as usize);

        let vc = send0(send0(cls("UIViewController"), "alloc"), "init");
        let arch = std::env::consts::ARCH;
        send1(vc, "setTitle:", nsstr(&format!("OSmund iOS Metal ({arch})")) as usize);
        let root = send0(vc, "view");
        send1(root, "setBackgroundColor:", bg as usize);

        let metal_view = send_rect(
            send0(cls("OsmundMetalCanvasView"), "alloc"),
            "initWithFrame:",
            CGRect { x: 20.0, y: 20.0, w: 350.0, h: 480.0 },
        );
        send1(root, "addSubview:", metal_view as usize);

        // Render a live Metal -> SPIR-V -> Vulkan 1.3 triangle into the UIView's CAMetalLayer!
        let layer = send0(metal_view, "layer");
        let device = MTLCreateSystemDefaultDevice();
        if !device.is_null() && !layer.is_null() {
            send1(layer, "setDevice:", device as usize);
            send1(layer, "setPixelFormat:", 80); // MTLPixelFormatBGRA8Unorm
            send_size(layer, "setDrawableSize:", CGSize { w: 350.0, h: 480.0 });

            let mut err: Id = std::ptr::null_mut();
            let lib = send3(
                device,
                "newLibraryWithSource:options:error:",
                nsstr(MSL_SHADER) as usize,
                0,
                &mut err as *mut Id as usize,
            );
            let vs = send1(lib, "newFunctionWithName:", nsstr("vs_main") as usize);
            let fs = send1(lib, "newFunctionWithName:", nsstr("fs_main") as usize);

            let pdesc = send0(send0(cls("MTLRenderPipelineDescriptor"), "alloc"), "init");
            send1(pdesc, "setVertexFunction:", vs as usize);
            send1(pdesc, "setFragmentFunction:", fs as usize);
            let ca_arr = send0(pdesc, "colorAttachments");
            let ca0 = send1(ca_arr, "objectAtIndexedSubscript:", 0);
            send1(ca0, "setPixelFormat:", 80);
            let pso = send2(
                device,
                "newRenderPipelineStateWithDescriptor:error:",
                pdesc as usize,
                &mut err as *mut Id as usize,
            );

            let queue = send0(device, "newCommandQueue");
            let drawable = send0(layer, "nextDrawable");
            if !drawable.is_null() && !pso.is_null() && !queue.is_null() {
                let tex = send0(drawable, "texture");
                let rpd = send0(cls("MTLRenderPassDescriptor"), "renderPassDescriptor");
                let rca_arr = send0(rpd, "colorAttachments");
                let rca0 = send1(rca_arr, "objectAtIndexedSubscript:", 0);
                send1(rca0, "setTexture:", tex as usize);
                send1(rca0, "setLoadAction:", 2); // Clear
                send1(rca0, "setStoreAction:", 1); // Store
                send_clear_color(
                    rca0,
                    "setClearColor:",
                    MTLClearColor { r: 0.05, g: 0.07, b: 0.16, a: 1.0 },
                );

                let cb = send0(queue, "commandBuffer");
                let enc = send1(cb, "renderCommandEncoderWithDescriptor:", rpd as usize);
                send1(enc, "setRenderPipelineState:", pso as usize);
                send3(enc, "drawPrimitives:vertexStart:vertexCount:", 3, 0, 3);
                send0(enc, "endEncoding");
                send1(cb, "presentDrawable:", drawable as usize);
                send0(cb, "commit");
                send0(cb, "waitUntilCompleted");
                eprintln!("[OsmundIosMetal] rendered live Metal->Vulkan frame in UIWindowScene arch={arch}");
            }
        }

        let nav = send1(
            send0(cls("UINavigationController"), "alloc"),
            "initWithRootViewController:",
            vc as usize,
        );
        send1(win, "setRootViewController:", nav as usize);
        send0(win, "makeKeyAndVisible");
    }
}

fn main() {
    unsafe {
        // Register OsmundMetalCanvasView : UIView with +layerClass -> CAMetalLayer
        let mv_name = CString::new("OsmundMetalCanvasView").unwrap();
        let mv_cls = objc_allocateClassPair(cls("UIView"), mv_name.as_ptr(), 0);
        let mv_meta = object_getClass(mv_cls);
        class_addMethod(mv_meta, sel("layerClass"), metal_view_layer_class as *const c_void, c"#@:".as_ptr());
        objc_registerClassPair(mv_cls);

        // Register OsmundIosMetalSceneDelegate : NSObject
        let sdel_name = CString::new("OsmundIosMetalSceneDelegate").unwrap();
        let sdel_cls = objc_allocateClassPair(cls("NSObject"), sdel_name.as_ptr(), 0);
        class_addMethod(
            sdel_cls,
            sel("scene:willConnectToSession:options:"),
            scene_will_connect as *const c_void,
            c"v@:@@@".as_ptr(),
        );
        objc_registerClassPair(sdel_cls);

        // Register OsmundIosMetalAppDelegate : NSObject
        let adel_name = CString::new("OsmundIosMetalAppDelegate").unwrap();
        let adel_cls = objc_allocateClassPair(cls("NSObject"), adel_name.as_ptr(), 0);
        class_addMethod(
            adel_cls,
            sel("application:configurationForConnectingSceneSession:options:"),
            app_scene_config as *const c_void,
            c"@@:@@@".as_ptr(),
        );
        objc_registerClassPair(adel_cls);

        let rc = UIApplicationMain(
            0,
            std::ptr::null(),
            std::ptr::null_mut(),
            nsstr("OsmundIosMetalAppDelegate"),
        );
        std::process::exit(rc);
    }
}
