# OSmund `ios-aot` — Native Cross-Platform iOS `.ipa` Runtime

Native iOS `.ipa` runtime built directly in Rust on top of `runtimes/mac-aot`'s Mach-O ARM64 core (`obuntu-macho`) and `runtimes/abi-core` for **Mobile (Pixel 6 Pro ARM64)**, **Linux**, and **Windows**.

- **Zero third-party crate dependencies** (Rust stdlib + `osmund-abi-core`, `obuntu-macho`, `osmund-apk-pkg`).
- **Zero `dyn` dispatch** and **`#![forbid(unsafe_code)]`** across all `ios-aot` crates.
- **Modular workspace**:
  - `crates/ipa` (`osmund-ios-ipa`): `.ipa` archive unpacker (`Payload/*.app/`), XML & binary `bplist00` `Info.plist` parser (via `obuntu-macho`), Mach-O ARM64 executable parser & FairPlay DRM check (via `obuntu-macho`), framework/asset inventory, and `osmund-abi-core::BinaryLoaderBackend` conformance.
  - `crates/uikit` (`osmund-ios-uikit`): UIKit (`UIWindow`, `UIView`, `UILabel`, `UIButton`, `UINavigationController`), CoreAnimation (`CALayer` tree with opacity/compositing), SwiftUI declarative lowering (`VStack`, `HStack`, `Text`, `Button`), BGRA8 / Vulkan surface presentation, touch/pointer responder chain, and `UIDocumentPickerViewController` bridged to `osmund-abi-core::flea`.
  - `crates/cli` (`osmund-ios-cli`): `osmund-ios-aot` CLI (`probe`, `inspect`, `self-test`).

## Build & Test

```bash
cd runtimes/ios-aot
RUSTFLAGS="-D warnings" cargo test --workspace --all-targets
```
