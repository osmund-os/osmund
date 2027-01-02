# OSmund Native App Runtimes (`abi-core`, `win-aot`, `mac-aot`, `apk-aot`, `ios-aot`)

Cross-platform native execution for Windows `.exe`/`.msi`, macOS `.app`, Android `.apk`, and iOS `.ipa` binaries across **Linux**, **Windows**, and **Mobile (ARM64)** built in our own Rust code around `runtimes/abi-core`'s zero-cost compile-time host adapter contracts (**zero `dyn` dispatch**, **zero third-party crates**).

- `runtimes/abi-core`: Zero-`dyn`, zero-unsafe compile-time contract crate (`osmund-abi-core`) unifying binary/bytecode loading (`BinaryLoaderBackend`), sandboxing (`SandboxBackend`, `SandboxProfile`, `AppSandboxPolicy`), graphics surfaces (`SurfaceBackend`, `PresentationBackend`, `VulkanSurfaceBridge`, `HeadlessReadbackBackend`), audio (`AudioBackend`, `AudioStreamBackend`), touch/pointer/keyboard input (`InputBackend`, `SoftKeyboardBackend`), and Flea file-dialog hooks (`FleaDialogBackend`).
- `runtimes/win-aot`: Native Windows `.exe`/`.msi`/DirectX/WASAPI execution engine (`obuntu-win-aot`).
- `runtimes/mac-aot`: Native macOS `.app` Mach-O / ObjC / Foundation / Metal AOT engine and Apple-free cross-builder (`obuntu-mac-aot`).
- `runtimes/apk-aot`: Native Android `.apk` runtime (`osmund-apk-aot`) with pure-Rust ZIP/DEFLATE unpacker, AXML manifest & ARSC resource loader, DEX v035–v041 parser & AOT execution engine, JNI 1.6 bridge, and Android View/Surface/Vulkan UI runtime.
- `runtimes/ios-aot`: Native iOS `.ipa` runtime (`osmund-ios-aot`) powered by `mac-aot`'s `obuntu-macho` core, with UIKit, CoreAnimation (`CALayer`), SwiftUI declarative lowering, and Flea `UIDocumentPickerViewController` integration.
