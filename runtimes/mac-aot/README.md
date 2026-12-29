# OSmund `mac-aot` Runtime & Apple-Free Cross-Builder (`runtimes/mac-aot/`)

Zero-Wine install-time Mach-O AOT (`arm64` → native `x86_64` ELF64 & `x86_64` pre-binding), thin OS-native Apple ABI runtime, and Apple-free macOS cross-build/signing/packaging toolchain for building and running unmodified macOS `.app` bundles natively on Linux & Windows ([osmund.uk](https://osmund.uk) · [osmund-os/osmund](https://github.com/osmund-os/osmund)).

- **Standalone Cargo workspace**: 30 modular crates, `0` third-party crate dependencies, `0` `todo!()`/`unimplemented!()`, warning-free under `RUSTFLAGS="-D warnings"` on both Linux and Windows MSVC.
- **Zero-bloat static architecture**: Zero `dyn` backend wrapper overhead on hot GPU, window, surface, or audio paths — platform backends bind directly and statically (`obuntu-platform` static concrete OS facades, matching `runtimes/abi-core`).
- **Apple-free macOS cross-build toolchain (`crates/builder/`)**: Clean-room macOS 14.0 SDK generator, parallel C/C++17/ObjC/ObjC++/Rust/Cargo Universal cross-compiler driver, pure-Rust Fat `lipo`, Apple Store/Gatekeeper code signing + RFC 3161 timestamps, UDIF `UDZO` `.dmg`, flat `.pkg`, Store validator, Notary API v2 + stapler, and 5 Universal sample `.app` apps under `samples/apps/`.
- **Docs**:
  - [docs/mac-aot-architecture.md](./docs/mac-aot-architecture.md)
  - [docs/mac-aot-platform-adapter.md](./docs/mac-aot-platform-adapter.md)
  - [docs/mac-aot-apple-free-builder.md](./docs/mac-aot-apple-free-builder.md)

## Build & Test

```bash
cd runtimes/mac-aot
RUSTFLAGS="-D warnings" cargo test --workspace --all-targets
```
