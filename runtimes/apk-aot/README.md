# OSmund `apk-aot` — Native Cross-Platform Android `.apk` Runtime

Zero-Waydroid, zero-VM native Android `.apk` runtime built in our own Rust code on top of `runtimes/abi-core` for **Mobile (Pixel 6 Pro ARM64)**, **Linux**, and **Windows**.

- **Zero third-party crate dependencies** (Rust stdlib + `osmund-abi-core` / `osmund-core`).
- **Zero `dyn` dispatch** and **`#![forbid(unsafe_code)]`** across all runtime crates.
- **Modular workspace**:
  - `crates/pkg` (`osmund-apk-pkg`): Pure-Rust ZIP + RFC 1951 DEFLATE unpacker, path-traversal guard, Android Binary XML (`AXML`) `AndroidManifest.xml` decoder, `ARSC` resource string-pool reader, and APK Signature Scheme v2/v3 block detector.
  - `crates/dex` (`osmund-apk-dex`): Real DEX (v035–v041) parser with Adler32 verification, MUTF-8/ULEB128 decoding, AOT IR lowering, and register-based Dalvik bytecode execution engine.
  - `crates/jni` (`osmund-apk-jni`): JNI 1.6 environment, class/object/string handle table, native method registration/dispatch, and built-in Android framework native bindings.
  - `crates/ui` (`osmund-apk-ui`): Android `View` / `ViewGroup` / `SurfaceView` / `Canvas` layout & rasterization engine bridged statically to `osmund-abi-core` (`SurfaceBackend`, `PresentationBackend`, `VulkanSurfaceBridge`, `InputBackend`, `AudioBackend`, `FleaDialogBackend`, `SandboxBackend`).
  - `crates/cli` (`osmund-apk-cli`): `osmund-apk-aot` CLI (`probe`, `inspect`, `run`).

## Build & Test

```bash
cd runtimes/apk-aot
RUSTFLAGS="-D warnings" cargo test --workspace --all-targets
```
