# `obuntu-bridge-uikit`

Cross-platform native iOS **UIKit** bridge for OSmund (`runtimes/mac-aot/`), sharing the exact same Mach-O ARM64 AOT, Objective-C runtime (`obuntu-abi-objc`), Foundation (`obuntu-abi-foundation`), CoreGraphics (`obuntu-bridge-cg`), Metal → SPIR-V → Vulkan 1.3 (`obuntu-bridge-gpu`), and native Wayland/Win32/Mobile window presentation (`obuntu-bridge-appkit`) stack with zero third-party crates and zero `dyn` wrappers.

## Covered UIKit Surface
- **App Lifecycle & Scenes:** `UIApplicationMain`, `UIApplication`, `UIResponder`, `UIScene`, `UIWindowScene`, `UIScreen`, `UIDevice`
- **Views, Windows & Controllers:** `UIWindow` (backed by native Wayland/Win32/Mobile `NSWindow`), `UIView` + `CALayer`/`CAMetalLayer`, `UIViewController`, `UINavigationController`, `UITabBarController`
- **Controls & Content:** `UILabel`, `UIControl`, `UIButton`, `UIImage`, `UIImageView`, `UIScrollView`, `UITableView`, `UITextField`, `UISwitch`, `UISlider`, `UIStackView`
- **Drawing & Typography:** `UIColor`, `UIFont`, `UIBezierPath`, `UIGraphicsGetCurrentContext`, `UIGraphicsPushContext`, `UIGraphicsPopContext`, `UIGraphicsBeginImageContextWithOptions`, `UIGraphicsGetImageFromCurrentImageContext`, `UIGraphicsEndImageContext`
- **Touch & Gestures:** `UITouch`, `UIEvent`, `UIGestureRecognizer`, `UITapGestureRecognizer`, `UIPanGestureRecognizer`, `UIPinchGestureRecognizer`
