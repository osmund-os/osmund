# OSmund Native App Runtimes (`runtimes/mac-aot` & `runtimes/win-aot`)

Zero-Wine native execution for macOS `.app` and Windows `.exe`/`.msi`/DirectX binaries built around `runtimes/abi-core`'s zero-cost compile-time host adapter contracts (`RuntimeHostAdapter`, `SurfaceBackend`, `AudioBackend`) — **zero `dyn` dispatch** on hot GPU, window, and audio paths.

- `runtimes/abi-core`: Zero-`dyn`, zero-unsafe compile-time contract crate (`osmund-abi-core`).
- `runtimes/win-aot`: Native Linux Windows `.exe`/`.msi`/DirectX/WASAPI execution engine (`obuntu-win-aot`, 12 focused crates, zero third-party crates, direct Wayland/Vulkan 1.3/PipeWire/OpenSSL 3 bindings).
- `runtimes/mac-aot`: Import target for native macOS `.app` AOT runtime.
