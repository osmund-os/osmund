# OSmund `mac-aot` Runtime (`runtimes/mac-aot/`)

Zero-Wine install-time Mach-O AOT (`arm64` → native `x86_64` ELF64 & `x86_64` pre-binding) and thin OS-native Apple ABI runtime for running unmodified macOS `.app` bundles on Linux & Windows.

- **Standalone Cargo workspace**: 27 modular crates, 0 third-party crate dependencies, `0` `todo!()`/`unimplemented!()`, warning-free under `RUSTFLAGS="-D warnings"`.
- **Zero-bloat static architecture**: No `dyn` backend wrapper overhead on hot GPU, window, or audio paths — platform backends bind directly and statically (matching `runtimes/abi-core`).
- **Architecture reference**: See [docs/mac-aot-architecture.md](./docs/mac-aot-architecture.md).

## Build & Test

```bash
cd runtimes/mac-aot
RUSTFLAGS="-D warnings" cargo test --workspace --all-targets
```
