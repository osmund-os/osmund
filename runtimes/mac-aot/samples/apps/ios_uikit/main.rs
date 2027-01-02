//! Universal (arm64 + x86_64) native iOS UIKit `.ipa` sample application for OSmund.
//!
//! Build & package on Linux, Windows 11, or OSmund Mobile (zero Apple hardware required):
//! ```bash
//! obuntu-mac-aot build samples/apps/ios_uikit/main.rs \
//!     --name OsmundIosDemo \
//!     --framework UIKit --framework Foundation --framework CoreGraphics \
//!     --arch universal --release --ipa --out dist
//! obuntu-mac-aot exec dist/OsmundIosDemo.ipa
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

#[link(name = "objc")]
extern "C" {
    fn objc_getClass(name: *const c_char) -> Id;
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
unsafe fn send_f64(obj: Id, s: &str, v: f64) -> Id {
    let f: unsafe extern "C" fn(Id, Sel, f64) -> Id = std::mem::transmute(objc_msgSend as *const ());
    f(obj, sel(s), v)
}

#[inline]
unsafe fn send_rect(obj: Id, s: &str, r: CGRect) -> Id {
    let f: unsafe extern "C" fn(Id, Sel, CGRect) -> Id =
        std::mem::transmute(objc_msgSend as *const ());
    f(obj, sel(s), r)
}

#[inline]
unsafe fn nsstr(s: &str) -> Id {
    let cs = CString::new(s).unwrap();
    send1(cls("NSString"), "stringWithUTF8String:", cs.as_ptr() as usize)
}

extern "C" fn did_finish_launching(_self: Id, _sel: Sel, _app: Id, _opts: Id) -> usize {
    unsafe {
        let win = send_rect(
            send0(cls("UIWindow"), "alloc"),
            "initWithFrame:",
            CGRect { x: 0.0, y: 0.0, w: 390.0, h: 844.0 },
        );
        let bg = send0(cls("UIColor"), "systemBackgroundColor");
        send1(win, "setBackgroundColor:", bg as usize);

        let vc = send0(send0(cls("UIViewController"), "alloc"), "init");
        let root = send0(vc, "view");
        send1(root, "setBackgroundColor:", bg as usize);

        let stack = send_rect(
            send0(cls("UIStackView"), "alloc"),
            "initWithFrame:",
            CGRect { x: 20.0, y: 40.0, w: 350.0, h: 280.0 },
        );
        send1(stack, "setAxis:", 1); // Vertical
        send_f64(stack, "setSpacing:", 12.0);
        send1(root, "addSubview:", stack as usize);

        let lbl = send0(send0(cls("UILabel"), "alloc"), "init");
        let blue = send0(cls("UIColor"), "systemBlueColor");
        let white = send0(cls("UIColor"), "whiteColor");
        let font = send_f64(cls("UIFont"), "boldSystemFontOfSize:", 20.0);
        send1(lbl, "setBackgroundColor:", blue as usize);
        send1(lbl, "setTextColor:", white as usize);
        send1(lbl, "setFont:", font as usize);
        let arch = std::env::consts::ARCH;
        send1(lbl, "setText:", nsstr(&format!("OSmund Native iOS ({arch})")) as usize);
        send1(stack, "addArrangedSubview:", lbl as usize);

        let btn = send1(cls("UIButton"), "buttonWithType:", 1);
        let green = send0(cls("UIColor"), "systemGreenColor");
        send1(btn, "setBackgroundColor:", green as usize);
        send2(btn, "setTitle:forState:", nsstr("Interactive UIButton") as usize, 0);
        send1(stack, "addArrangedSubview:", btn as usize);

        let sw = send0(send0(cls("UISwitch"), "alloc"), "init");
        send1(sw, "setOn:", 1);
        send1(stack, "addArrangedSubview:", sw as usize);

        let slider = send0(send0(cls("UISlider"), "alloc"), "init");
        send_f64(slider, "setValue:", 0.65);
        send1(stack, "addArrangedSubview:", slider as usize);

        let tf = send0(send0(cls("UITextField"), "alloc"), "init");
        send1(tf, "setPlaceholder:", nsstr("Type on OSmund Mobile...") as usize);
        send1(stack, "addArrangedSubview:", tf as usize);

        send1(win, "setRootViewController:", vc as usize);
        send0(win, "makeKeyAndVisible");

        eprintln!("[OsmundIosDemo] launched native interactive iOS .ipa arch={arch}");
    }
    1
}

fn main() {
    unsafe {
        let name = CString::new("OsmundIosDemoDelegate").unwrap();
        let del_cls = objc_allocateClassPair(cls("NSObject"), name.as_ptr(), 0);
        class_addMethod(
            del_cls,
            sel("application:didFinishLaunchingWithOptions:"),
            did_finish_launching as *const c_void,
            c"B@:@@".as_ptr(),
        );
        objc_registerClassPair(del_cls);
        let rc = UIApplicationMain(0, std::ptr::null(), std::ptr::null_mut(), nsstr("OsmundIosDemoDelegate"));
        std::process::exit(rc);
    }
}
