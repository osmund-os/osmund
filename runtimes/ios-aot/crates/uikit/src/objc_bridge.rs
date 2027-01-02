#![forbid(unsafe_code)]
//! Live bridge connecting `osmund-ios-uikit` and `osmund-abi-core` directly to
//! `runtimes/mac-aot`'s `obuntu-bridge-uikit` + `obuntu-abi-objc` Objective-C runtime.
//!
//! Zero `dyn`, zero unsafe, zero C shims, zero third-party crates.

use std::collections::HashMap;
use std::ffi::{c_void, CString};

use obuntu_abi_objc::runtime::objc_getClass;
use obuntu_bridge_uikit::{create_touch, create_touch_event, init_uikit_classes, register_symbols};
use osmund_abi_core::{TouchEvent, TouchPhase};

/// Opaque Objective-C object pointer matching `obuntu-bridge-uikit`.
pub type ObjcId = *mut c_void;

/// Initializes the shared `mac-aot` UIKit Objective-C class hierarchy and returns
/// the registered C-ABI UIKit symbol table (`UIApplicationMain`, `UIGraphics*`, etc.).
pub fn bootstrap_uikit_objc_runtime() -> HashMap<&'static str, usize> {
    init_uikit_classes();
    let mut syms = HashMap::new();
    register_symbols(&mut syms);
    syms
}

/// Verifies that core UIKit & CoreAnimation Objective-C classes are registered in `obuntu-abi-objc`.
pub fn core_uikit_classes_registered() -> bool {
    const REQUIRED: &[&str] = &[
        "UIApplication",
        "UIWindow",
        "UIView",
        "UIViewController",
        "UINavigationController",
        "UITabBarController",
        "UILabel",
        "UIButton",
        "UITouch",
        "UIEvent",
    ];
    REQUIRED.iter().all(|name| {
        let Ok(cstr) = CString::new(*name) else {
            return false;
        };
        !objc_getClass(cstr.as_ptr()).is_null()
    })
}

/// Maps an `osmund-abi-core::TouchPhase` to UIKit's `UITouchPhase` integer enum.
#[inline(always)]
pub const fn to_uikit_touch_phase(phase: TouchPhase) -> isize {
    match phase {
        TouchPhase::Began => 0,     // UITouchPhaseBegan
        TouchPhase::Moved => 1,     // UITouchPhaseMoved
        TouchPhase::Ended => 3,     // UITouchPhaseEnded
        TouchPhase::Cancelled => 4, // UITouchPhaseCancelled
    }
}

/// Materializes an `osmund-abi-core::TouchEvent` as real ObjC `(UITouch, UIEvent)` objects
/// inside `obuntu-bridge-uikit`.
pub fn materialize_uikit_touch_event(
    touch: TouchEvent,
    timestamp_secs: f64,
    view: ObjcId,
    window: ObjcId,
) -> (ObjcId, ObjcId) {
    init_uikit_classes();
    let x = (touch.x_milli as f64) / 1000.0;
    let y = (touch.y_milli as f64) / 1000.0;
    let phase = to_uikit_touch_phase(touch.phase);
    let ui_touch = create_touch(x, y, phase, 1, view, window);
    let ui_event = create_touch_event(&[ui_touch], timestamp_secs);
    (ui_touch, ui_event)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ptr;

    #[test]
    fn bootstraps_real_mac_aot_uikit_objc_classes_symbols_and_touch_events() {
        let syms = bootstrap_uikit_objc_runtime();
        assert!(core_uikit_classes_registered());
        assert!(syms.contains_key("_UIApplicationMain"));
        assert!(syms.contains_key("_UIGraphicsGetCurrentContext"));

        let (ui_touch, ui_event) = materialize_uikit_touch_event(
            TouchEvent {
                pointer_id: 1,
                phase: TouchPhase::Began,
                x_milli: 120_500,
                y_milli: 240_250,
                pressure_milli: 500,
            },
            1.25,
            ptr::null_mut(),
            ptr::null_mut(),
        );
        assert!(!ui_touch.is_null());
        assert!(!ui_event.is_null());
    }
}
