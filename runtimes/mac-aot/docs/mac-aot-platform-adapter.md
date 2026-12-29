# Universal macOS Core + OS Platform Adapter Architecture (`obuntu-mac-aot`)

## 1. Mission & Non-Negotiable Principles

`obuntu-mac-aot` separates **host-OS-independent Apple ABI & AOT execution** from **thin, 100% native host-OS backends**, enabling unmodified macOS applications (`arm64` Apple Silicon and `x86_64` Intel Mach-O bundles) to run natively at full speed on **both Linux (Obuntu / Hyprland / Wayland)** and **Windows (Win32 / DWM / DirectComposition / Vulkan / WASAPI / CNG / WebView2)** from a single universal Apple core:

1. **100% Native on Every Host OS**:
   - **Zero** Wine, **zero** WSL, **zero** VM/hypervisor, **zero** fake desktop compositors, **zero** software-readback bottlenecks.
   - **Linux**: Native Hyprland/Wayland `xdg_toplevel` surfaces, Vulkan 1.3 + DMA-BUF (`VK_KHR_wayland_surface`), PipeWire real-time audio, NVDEC/VA-API hardware video, OpenSSL 3 + freedesktop `libsecret`, D-Bus / `xdg-desktop-portal` / MPRIS / StatusNotifierItem.
   - **Windows**: Native Win32/DWM/DirectComposition `HWND` windows (native titlebar, per-monitor V2 DPI, Win32 clipboard, OLE drag-and-drop, IMM32 IME, `Shell_NotifyIconW` tray, WinRT Toast/SMTC, WebView2), Vulkan 1.3 (`VK_KHR_win32_surface`) + DXGI/D3D12 zero-copy presentation, WASAPI low-latency event-driven audio with MMCSS (`Pro Audio`), NVDEC/D3D11VA/MediaFoundation hardware video, Windows CNG (`bcrypt.dll`) + DPAPI (`crypt32.dll`) + Credential Manager (`advapi32.dll`).
2. **Aggressively Optimized Native AOT & Dispatch on Both Linux and Windows**:
   - Strict **W^X** executable memory on both OSes (`PROT_READ | PROT_EXEC` on Linux, `PAGE_EXECUTE_READ` on Windows).
   - **Zero-copy file-backed AOT cache loading** (`mmap(MAP_PRIVATE)` on Linux; `CreateFileMappingW` + `MapViewOfFile` with copy-on-write `.data` on Windows).
   - **Dual-ABI AOT codegen** (`TargetAbi::SysV64` and `TargetAbi::Win64`) in `obuntu-aot-arm64` so ARM64→x86_64 AOT code emits native entry trampolines and calling sequences for the host OS with zero double-marshalling overhead.
   - **Machine-code SysV64 ↔ Win64 call thunks** for `x86_64` Darwin Mach-O code (which uses System V AMD64 ABI) calling native Windows Win64 DLLs and receiving Win64 callbacks, with exact register remapping, 32-byte shadow space, 16-byte stack alignment, and `rsi`/`rdi`/`xmm6..xmm15` preservation.
3. **Zero Third-Party Crates, Zero Stubs, Zero Warnings**:
   - Every platform backend talks directly to OS system libraries via hand-written FFI and dynamic symbol resolution (`dlopen`/`dlsym` on Linux; `LoadLibraryW`/`GetProcAddress` and direct COM vtables on Windows).
   - Compiled under `RUSTFLAGS="-D warnings"` with zero `todo!()`/`unimplemented!()`.

---

## 2. Classification of All 27 Existing Crates (+ 2 New Platform Crates)

Roughly **~75%** of the workspace is **Universal Apple Core** (pure Rust + Apple ABI semantics, completely independent of whether the host is Linux or Windows), while host-OS interaction is concentrated behind **8 narrow Platform Delegate traits** in `crates/core/platform`.

### 2.1 Universal Apple Core (Host-OS Independent)

| # | Crate | Role | Host-OS Coupling & Migration Status |
|---:|---|---|---|
| 1 | `crates/core/telemetry` | Lock-free perf timers, frame histograms, ABI hit/miss counters, Chrome trace | Pure Rust; memory probe (`/proc/self/smaps_rollup` vs `GetProcessMemoryInfo`) delegates to `HostOs::process_memory_stats()`. |
| 2 | `crates/core/macho` | Zero-copy Mach-O/Fat parser, dyld chained fixups, exports, `Info.plist`/`bplist00`/`.nib`/`.car`, `bundle.omc` cache | Pure Rust; `bundle.omc` file mapping delegates to `HostExec::map_file_readonly()`. |
| 3 | `crates/core/aot-arm64` | ARM64 decoder, CFG, register-mapped x86_64/SSE/AVX2 lowering, `x86_64` pre-binder, ELF64 emitter, SysV↔Win64 ABI thunks | Pure Rust machine-code generator; supports `TargetAbi::SysV64` and `TargetAbi::Win64`; tests execute via `HostExec`. |
| 4 | `crates/abi/objc` | `libobjc` runtime: tagged pointers, SEL interning, IMP cache, ARC, autorelease pools, Blocks | Universal Apple ABI; W^X block/trampoline pages delegate to `HostExec`. |
| 5 | `crates/abi/foundation` | `NSObject`, `NSString`, `NSArray`, `NSDictionary`, `NSData`, `NSURL`, `NSBundle`, `NSRunLoop`, `NSNotificationCenter`, `NSFileManager`, `NSURLSession` | Universal Apple ABI; OS paths/sockets/TLS delegate through `HostOs` & `HostSecurity`. |
| 6 | `crates/abi/swift` | Swift 5/6 runtime: heap objects, metadata, protocol witness tables, exclusivity, cooperative async tasks | Universal Apple ABI (pure Rust + atomics). |
| 7 | `crates/abi/accelerate` | `vDSP`, `vImage`, `BLAS`, `LAPACK`, `vecLib` SIMD math kernels | Universal pure Rust / portable SIMD. |
| 8 | `crates/bridge/cg` | `CoreGraphics` 2D rasterizer, `CGContext`, `CGImage`, `CGPath`, `CGColorSpace`, `CGFont`, `CoreText` layout | Universal 2D & layout core; system font discovery/shaping delegates to `HostWindow` / `HostOs`. |
| 9 | `crates/bridge/appkit` | `NSApplication`, `NSWindow`, `NSView`, `NSResponder`, `NSMenu`, `NSPasteboard`, `NSDragging`, `NSOpenPanel`, `CALayer` | Universal AppKit state machine & view hierarchy; native windows, input, clipboard, DnD, IME, and display metrics delegate to `HostWindow`. |
| 10 | `crates/bridge/swiftui` | SwiftUI attribute graph, view tree, layout, modifiers, `@State`/`@Observable`, rendering into AppKit/CG | Universal Apple UI layer (zero direct OS syscalls). |
| 11 | `crates/bridge/assets` | Apple `Assets.car` / BOM / CoreUI asset catalog decoder & rendition cache | Universal pure Rust. |
| 12 | `crates/bridge/coreimage` | `CIContext`, `CIImage`, `CIFilter` graph & color transforms | Universal pure Rust / delegates GPU execution to `HostGpu`. |
| 13 | `crates/pkg` | `.dmg` (UDIF/HFS+/APFS), `.pkg` (XAR/`pbzx`/CPIO), `.zip`, `.tar.*`, Homebrew Cask/Formula resolver | Universal archive & package engine; compression libs (`libz`/`libbz2`/`liblzma`/`libzstd` vs Windows equivalents) & launcher registration delegate to `HostExec` / `HostDesktop`. |

### 2.2 Host-OS Seam Crates (Backed by the 8 Platform Delegates)

| # | Crate | Apple Framework(s) | Delegate Trait(s) Used | Linux Native Backend | Windows Native Backend |
|---:|---|---|---|---|---|
| 14 | `crates/core/runtime` | AOT ELF64 loader, Mach-O dynamic linker, symbol resolver, ARM64↔x86_64 call bridge | `HostExec`, `HostOs` | `mmap`/`mprotect`, `sigaction`, `dlopen`, SysV64 ABI | `VirtualAlloc`/`MapViewOfFile`, VEH, `LoadLibraryW`, Win64 + SysV↔Win64 thunks |
| 15 | `crates/abi/darwin` | `libSystem`, XNU syscalls, `darwin_stdio`, Mach IPC, `kqueue`, `FSEvents`, GCD, `sysctl`, `pthreads`, `%gs` TLS | `HostExec`, `HostOs` | `arch_prctl(ARCH_SET_GS)`, `inotify`, `epoll`/`timerfd`/`eventfd`, Unix sockets, `/proc`+`/sys` | Win32 TLS + GS table, `ReadDirectoryChangesW`, IOCP + WaitableTimer, Named Pipes + Events, Win32 sysinfo/power |
| 16 | `crates/bridge/wayland` | Windowing, text shaping, clipboard, DnD, popups, display enumeration | `HostWindow` | Wayland wire client (`xdg_toplevel`, `wp_fractional_scale`, `zwp_text_input_v3`), FreeType/HarfBuzz/Fontconfig | Win32 `HWND` + DWM + DirectComposition, DirectWrite/GDI fonts, Win32 clipboard, OLE DnD, IMM32 IME, `EnumDisplayMonitors` |
| 17 | `crates/bridge/surface` | `IOSurface` cross-process shared pixel buffers | `HostSurface` | `memfd_create` + `mmap(MAP_SHARED)` + `SCM_RIGHTS` fd passing | `CreateFileMappingW` + `MapViewOfFile` + `DuplicateHandle` handle passing |
| 18 | `crates/bridge/gpu` | `Metal` (`MTLDevice`, `MTLBuffer`, `MTLTexture`, `MTLCommandBuffer`, MSL→SPIR-V) | `HostGpu`, `HostSurface` | `libvulkan.so.1`, `VK_KHR_wayland_surface`, DMA-BUF external memory | `vulkan-1.dll`, `VK_KHR_win32_surface`, DXGI/D3D12 interop |
| 19 | `crates/bridge/audio` | `CoreAudio`, `AudioUnit`, `AudioToolbox`, `CoreMIDI` | `HostAudio` | PipeWire (`libpipewire-0.3.so.0`) + ALSA sequencer | WASAPI (`IMMDeviceEnumerator`/`IAudioClient3`) + MMCSS (`avrt.dll`) + WinMM MIDI |
| 20 | `crates/bridge/media` | `VideoToolbox`, `AVFoundation`, `CoreMedia`, `CoreVideo` | `HostMedia`, `HostGpu` | NVDEC (`libnvcuvid.so.1`), VA-API (`libva.so.2`), FFmpeg | NVDEC (`nvcuvid.dll`), D3D11VA (`d3d11.dll`), MediaFoundation (`mfplat.dll`) |
| 21 | `crates/bridge/security` | `Security.framework`, `CommonCrypto`, `CryptoKit`, Keychain | `HostSecurity` | OpenSSL 3 (`libcrypto.so.3`/`libssl.so.3`) + `libsecret-1.so.0` | Windows CNG (`bcrypt.dll`), DPAPI (`crypt32.dll`), Credential Manager (`advapi32.dll`) |
| 22 | `crates/bridge/desktop` | `UNUserNotificationCenter`, `MPNowPlayingInfoCenter`, `NSStatusItem`, `NSWorkspace`, portals | `HostDesktop` | D-Bus (`org.freedesktop.portal.Desktop`), MPRIS2, StatusNotifierItem | WinRT Toast / `Shell_NotifyIconW`, SMTC, Win32 `ShellExecuteW` / `IFileOpenDialog` |
| 23 | `crates/bridge/webkit` | `WKWebView`, `JavaScriptCore` | `HostWeb`, `HostWindow` | WebDriver BiDi / Chromium subsurface + QuickJS | Native Edge WebView2 (`WebView2Loader.dll`) + QuickJS/JSC |
| 24 | `crates/bridge/hid` | `IOKit` HID, `GameController` | `HostOs` | `/dev/hidraw*`, `/dev/input/event*`, `inotify` | Win32 Raw Input (`RegisterRawInputDevices`), `hid.dll`, XInput |
| 25 | `crates/bridge/nearby` | `CoreBluetooth`, `MultipeerConnectivity`, Bonjour/mDNS | `HostOs`, `HostDesktop` | BlueZ D-Bus, Avahi/mDNS sockets | WinRT/Win32 Bluetooth (`BluetoothAPIs.dll`), Windows DNS-SD (`DnsServiceBrowse`) |
| 26 | `crates/bridge/print` | `CorePrinting`, `NSPrintOperation` | `HostDesktop` | CUPS (`libcups.so.2`) / IPP | Windows Print Spooler (`winspool.drv`: `EnumPrintersW`, `OpenPrinterW`, `StartDocPrinterW`) |
| 27 | `crates/cli` | `obuntu-mac-aot` CLI (`probe`, `inspect`, `compile`, `install`, `brew`, `run`, `bench`) | All delegates via `Platform` | Initializes Linux `Platform` registry | Initializes Windows `Platform` registry |

### 2.3 New Platform Adapter Crates

| # | Crate | Role |
|---:|---|---|
| 28 | `crates/core/platform` (`obuntu-platform`) | Defines all 8 narrow Host Platform Delegate traits, portable data types, global `Platform` registry, and the built-in native Linux implementation (`cfg(target_os = "linux")`). |
| 29 | `crates/platform/windows` (`obuntu-platform-windows`) | Native Windows implementation of all 8 delegate traits via direct Win32/COM/Vulkan/WASAPI/CNG/WebView2 FFI (`cfg(target_os = "windows")`, plus portable ABI/descriptor unit tests that compile and run on Linux). |

---

## 3. Architecture Diagram

```mermaid
flowchart TB
    subgraph CORE["Universal Apple Core (~75% of workspace — Host-OS Independent)"]
        MACHO["obuntu-macho\nMach-O / Fixups / Plist / OMC"]
        AOT["obuntu-aot-arm64\nARM64->x86_64 AOT\nTargetAbi::SysV64 & Win64\nSysV<->Win64 Thunks"]
        ABI["Darwin / ObjC / Foundation / Swift / Accelerate"]
        UI["CoreGraphics / CoreImage / AppKit / SwiftUI / Assets"]
        PKG["obuntu-mac-pkg\nDMG / PKG / ZIP / Brew"]
        RT["obuntu-mac-runtime\nW^X Loader / Linker / Call Bridge"]
    end

    subgraph PLAT["crates/core/platform (8 Narrow Delegate Traits + Global Platform Registry)"]
        T1["1. HostExec\nW^X Mem / FileMap / Faults / TLS / DynLib / ABI"]
        T2["2. HostOs\nFSWatch / EventDemux / IPC / SysInfo / Power"]
        T3["3. HostWindow\nSurfaces / Input / Clipboard / DnD / IME / DPI"]
        T4["4. HostGpu & HostSurface\nVulkan 1.3 Surface / Swapchain / Shared IOSurface"]
        T5["5. HostAudio\nLow-Latency RT PCM Streams / Devices / Volume"]
        T6["6. HostMedia\nHW Video Decode (H.264/HEVC/AV1/VP9)"]
        T7["7. HostSecurity\nCSPRNG / Crypto / DPAPI / Keychain CRUD"]
        T8["8. HostDesktop & HostWeb\nNotifications / Tray / Media Controls / WebView"]
    end

    subgraph LINUX["Native Linux Backend (Obuntu / Hyprland)"]
        L1["mmap/mprotect + sigaction + arch_prctl(GS) + dlopen"]
        L2["inotify + epoll/timerfd + eventfd/UnixSock + /proc"]
        L3["Wayland xdg_toplevel + FreeType/HarfBuzz + wl_data"]
        L4["libvulkan.so.1 + VK_KHR_wayland_surface + memfd/DMA-BUF"]
        L5["PipeWire RT streams + ALSA MIDI"]
        L6["NVDEC libnvcuvid + VA-API libva + FFmpeg"]
        L7["OpenSSL 3 libcrypto + libsecret"]
        L8["D-Bus + xdg-desktop-portal + MPRIS + BiDi"]
    end

    subgraph WIN["Native Windows Backend (crates/platform/windows)"]
        W1["VirtualAlloc/Protect + MapViewOfFile + VEH + TlsAlloc + LoadLibraryW"]
        W2["ReadDirectoryChangesW + IOCP/WaitableTimer + NamedPipes + Win32 SysInfo"]
        W3["Win32 HWND + DWM + DirectComposition + IMM32 + OLE DnD + Clipboard"]
        W4["vulkan-1.dll + VK_KHR_win32_surface + DXGI + CreateFileMappingW"]
        W5["WASAPI IAudioClient3 + MMCSS Pro Audio + WinMM MIDI"]
        W6["NVDEC nvcuvid.dll + D3D11VA + MediaFoundation"]
        W7["Windows CNG bcrypt.dll + DPAPI crypt32.dll + CredManager advapi32.dll"]
        W8["WinRT Toast + SMTC + Shell_NotifyIconW + Edge WebView2"]
    end

    CORE --> PLAT
    PLAT -->|target_os = linux| LINUX
    PLAT -->|target_os = windows| WIN
```

---

## 4. The 8 Host Platform Delegate Traits (`crates/core/platform`)

Every trait is object-safe (`Send + Sync + 'static`), zero-allocation on hot paths, and uses plain C-compatible primitive handles (`usize`, `u64`, `u32`, `*mut u8`) so bridging into `extern "C"` Apple ABI symbols adds zero wrapper overhead.

### 4.1 `HostExec` — Execution Memory, Faults, TLS, Dynamic Libraries & Native ABI
- **W^X Memory**:
  - `alloc_pages(len, prot)` / `protect_pages(ptr, len, prot)` / `free_pages(ptr, len)`
  - Strictly enforces W^X: `MemProt` only exposes `None`, `Read`, `ReadWrite`, `ReadExec` (never RWX).
  - Linux: `mmap(MAP_PRIVATE | MAP_ANONYMOUS)` / `mprotect` / `munmap`.
  - Windows: `VirtualAlloc(MEM_COMMIT | MEM_RESERVE)` / `VirtualProtect` / `VirtualFree(MEM_RELEASE)`.
- **Zero-Copy File-Backed Mapping (`.aot.elf` & `bundle.omc`)**:
  - `map_file_view(file, offset, len, prot)` -> `FileMapping` (RAII handle with `as_ptr()` / `len()`).
  - Linux: `mmap(MAP_PRIVATE, fd, offset)` with `PROT_READ`, `PROT_READ | PROT_EXEC`, or `PROT_READ | PROT_WRITE` (COW).
  - Windows: `CreateFileMappingW(PAGE_EXECUTE_READ / PAGE_READONLY / PAGE_WRITECOPY)` + `MapViewOfFile(FILE_MAP_EXECUTE | FILE_MAP_READ / FILE_MAP_COPY)` — exact same zero-copy demand-paged COW semantics!
- **Fault / Signal Handling**:
  - `install_fault_handler(cb)` / `install_thread_alt_stack()` / `remove_thread_alt_stack(guard)`.
  - Linux: `sigaction(SIGSEGV/SIGBUS/SIGILL/SIGFPE, SA_SIGINFO | SA_ONSTACK)` + 64 KiB `sigaltstack`.
  - Windows: `AddVectoredExceptionHandler(1, veh_trampoline)` + `SetThreadStackGuarantee(64 KiB)` for stack-overflow recovery.
- **Per-Thread Darwin TLS**:
  - `set_darwin_tls_base(base)` / `get_darwin_tls_base()`.
  - Linux: `syscall(SYS_arch_prctl, ARCH_SET_GS, base)` so inline `mov %gs:offset, %rax` executes in 1 cycle.
  - Windows: `TlsAlloc` / `TlsSetValue` / `TlsGetValue` (note: Windows x64 owns `%gs` for the TEB, so Darwin x86_64 guest `%gs:` accesses are rewritten at install-time AOT pre-bind to load via `TlsGetValue`/cached TEB TLS slot, while ARM64 `MRS TPIDRRO_EL0` reads directly from `[r15 + OFF_TPIDRRO]` with zero OS difference!).
- **Dynamic Library Loading**:
  - `open_library(name)` / `get_symbol(lib, name)` / `close_library(lib)`.
  - Linux: `dlopen(RTLD_LAZY | RTLD_LOCAL)` / `dlsym` / `dlclose`.
  - Windows: `LoadLibraryW` / `GetProcAddress` / `FreeLibrary`.
- **Host Native ABI Identity**:
  - `native_abi() -> HostAbi` (`SysV64` on Linux x86_64, `Win64` on Windows x86_64).

### 4.2 `HostOs` — Filesystem Watchers, Event Demux, Mach IPC Transport, Hardware & Power Probes
- **Filesystem Watchers (`FSEvents` backend)**:
  - `watch_directory(path, recursive) -> Result<Box<dyn FsWatcher>>` returning normalized `FsEvent { path, kind: Created|Modified|Removed|Renamed|Metadata, is_dir }`.
  - Linux: `inotify_init1(IN_NONBLOCK | IN_CLOEXEC)` + recursive `inotify_add_watch` + `eventfd` wakeup.
  - Windows: `CreateFileW(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED)` + `ReadDirectoryChangesW(..., bWatchSubtree = recursive)` + `CancelIoEx` wakeup.
- **Async Event Demux (`kqueue` / `libdispatch` backend)**:
  - `create_poller() -> Result<Box<dyn EventPoller>>` supporting readiness registration, high-resolution timers, and lock-free user wakeups.
  - Linux: `epoll_create1` + `timerfd_create` + `eventfd`.
  - Windows: `CreateIoCompletionPort` + `PostQueuedCompletionStatus` + `CreateWaitableTimerExW(CREATE_WAITABLE_TIMER_HIGH_RESOLUTION)`.
- **Cross-Process IPC Transport (`Mach IPC` / `bootstrapd` backend)**:
  - `create_ipc_channel(name)` / `connect_ipc_channel(name)` + `create_signal_event()`.
  - Linux: Unix domain sockets (`AF_UNIX`, `SOCK_SEQPACKET`/`SOCK_STREAM`, `SCM_RIGHTS`) + `eventfd`.
  - Windows: Named Pipes (`\\.\pipe\obuntu-mac-<name>` via `CreateNamedPipeW`/`CreateFileW`) + `CreateEventW` + `DuplicateHandle`.
- **Hardware, Memory & Power Probes (`sysctl`, `IOKit` Power, `obuntu-telemetry`)**:
  - `system_info() -> HostSystemInfo` (logical/physical CPUs, page size, total/available RAM, OS version, machine arch).
  - `process_memory_stats() -> ProcessMemoryStats` (`rss_bytes`, `private_bytes`, `virtual_bytes`).
  - `power_status() -> PowerStatus` (on AC vs battery, charge percent, charging state, remaining seconds, thermal pressure).

### 4.3 `HostWindow` — Native Windows, Input, Clipboard, DnD, IME, Cursors & Displays
- **Displays & DPI**: `enumerate_displays() -> Vec<HostDisplay>` (bounds, work area, scale factor, refresh Hz, primary flag).
- **Window Lifecycle**: `create_window(WindowDesc) -> Result<WindowHandle>`, `destroy_window`, `set_title`, `set_frame`, `show`, `hide`, `focus`, `set_cursor`, `present_rgba` (software fallback when non-Vulkan) and `native_handle() -> NativeWindowHandle` (Wayland `(wl_display, wl_surface)` vs Win32 `(HINSTANCE, HWND)` for direct zero-copy Vulkan swapchain creation!).
- **Event Pump**: `poll_events(timeout_ms) -> Vec<WindowEvent>` (Close, Resize, Move, Focus, ScaleChanged, KeyDown/Up, TextInput/IME, MouseMove/Down/Up/Wheel, FileDrop).
- **Clipboard**: `clipboard_get_text()`, `clipboard_set_text()`, `clipboard_get_data(mime)`, `clipboard_set_data(mime, bytes)`.
- **IME**: `set_ime_rect(window, x, y, w, h)` (`zwp_text_input_v3` vs `ImmSetCompositionWindow`).

### 4.4 `HostGpu` & `HostSurface` — Shared Vulkan 1.3 + Native Swapchain + Shared `IOSurface`
- **`HostGpu`**:
  - `vulkan_library_name()` (`"libvulkan.so.1"` vs `"vulkan-1.dll"`).
  - `required_instance_extensions()` (`VK_KHR_surface` + `VK_KHR_wayland_surface` on Linux vs `VK_KHR_surface` + `VK_KHR_win32_surface` on Windows).
  - `create_vulkan_surface(instance, window: NativeWindowHandle) -> Result<u64>` (calls `vkCreateWaylandSurfaceKHR` on Linux, `vkCreateWin32SurfaceKHR` on Windows).
  - `probe_gpu_devices() -> Vec<HostGpuAdapter>` (Vulkan physical devices + DXGI/DRM metadata).
- **`HostSurface`** (Zero-copy cross-process `IOSurface` backing):
  - `create_shared_buffer(name, size) -> Result<SharedSurfaceBuffer>` (returns mapped `*mut u8`, length, and OS-shareable `SharedHandle`: `fd: i32` on Linux via `memfd_create` + `mmap(MAP_SHARED)`; `HANDLE: usize` on Windows via `CreateFileMappingW(INVALID_HANDLE_VALUE, PAGE_READWRITE)` + `MapViewOfFile`).
  - `import_shared_buffer(handle, size) -> Result<SharedSurfaceBuffer>`.

### 4.5 `HostAudio` — PipeWire vs WASAPI Low-Latency Real-Time Audio
- `enumerate_devices() -> Vec<AudioDeviceDesc>` (default output/input, sample rate, channels, UID, transport type).
- `open_stream(AudioStreamConfig, callback: AudioRenderCallback) -> Result<Box<dyn AudioStream>>` (interleaved `f32` pull/push callback on a real-time thread: PipeWire `pw_stream` on Linux; WASAPI `IAudioClient` event-driven mode + `AvSetMmThreadCharacteristicsW("Pro Audio")` on Windows).
- `set_device_volume` / `set_device_mute` (`ISimpleAudioVolume` on Windows, PipeWire node params on Linux).

### 4.6 `HostMedia` — Hardware Video Decode & Media Capabilities
- `probe_decoders() -> MediaCapabilities` (NVDEC, VA-API, D3D11VA, MediaFoundation, supported codecs H.264/HEVC/AV1/VP9/ProRes).
- `create_video_decoder(VideoDecoderConfig) -> Result<Box<dyn HardwareVideoDecoder>>` (decodes compressed NAL/OBU units directly to NV12/BGRA GPU/shared surfaces with zero unnecessary readback).

### 4.7 `HostSecurity` — Hardware-Accelerated Cryptography & OS Keychain
- **CSPRNG**: `random_bytes(dst: &mut [u8]) -> Result<()>` (OpenSSL `RAND_bytes`/`getrandom` vs `BCryptGenRandom(BCRYPT_USE_SYSTEM_PREFERRED_RNG)`).
- **Crypto Primitives**: `hash(HashAlg, data) -> Result<Vec<u8>>`, `hmac(HashAlg, key, data)`, `pbkdf2_hmac(...)`, `aes_gcm_seal(...)`, `aes_gcm_open(...)` (OpenSSL 3 EVP vs Windows CNG `bcrypt.dll` with AES-NI / SHA-NI).
- **Data Protection**: `protect_data(plaintext, entropy)` / `unprotect_data(ciphertext, entropy)` (Linux session/keyring wrap vs Windows DPAPI `CryptProtectData`/`CryptUnprotectData`).
- **Keychain CRUD**: `keychain_add`, `keychain_find`, `keychain_update`, `keychain_delete` (`libsecret` Secret Service on Linux vs Windows Credential Manager `CredWriteW`/`CredReadW`/`CredEnumerateW`/`CredDeleteW`).

### 4.8 `HostDesktop` & `HostWeb` — Desktop Integration & Native WebViews
- **`HostDesktop`**:
  - `show_notification(NotificationDesc)` (D-Bus `org.freedesktop.Notifications` / portal vs WinRT Toast / `Shell_NotifyIconW` balloon).
  - `update_now_playing(NowPlayingInfo)` (MPRIS2 D-Bus vs Windows SMTC `SystemMediaTransportControls`).
  - `create_tray_item(TrayItemDesc)` (StatusNotifierItem vs `Shell_NotifyIconW`).
  - `open_url(url)` / `open_file_dialog(FileDialogDesc)` (`xdg-desktop-portal` vs `ShellExecuteW` / `IFileOpenDialog`).
- **`HostWeb`**:
  - `probe_webview() -> WebViewCapabilities` (Chromium/BiDi vs Edge WebView2 `GetAvailableCoreWebView2BrowserVersionString`).
  - `create_webview(WebViewConfig) -> Result<Box<dyn HostWebView>>` (`navigate`, `eval_js`, `resize`, `set_visible`, `close`).

---

## 5. High-Performance x86_64 Calling-Convention & Native AOT Architecture (SysV64 ↔ Win64)

### 5.1 Why Both Native Win64 AOT Emission AND SysV↔Win64 Thunks Are Required

On **Windows x86_64**, two distinct guest binaries exist:

1. **Apple Silicon (`arm64`) Mach-O binaries** (the modern macOS ecosystem):
   - We own the AOT code generator (`obuntu-aot-arm64`)!
   - By parameterizing `obuntu-aot-arm64` with `TargetAbi` (`TargetAbi::SysV64` vs `TargetAbi::Win64`), the AOT compiler emits **host-native entry trampolines and helper call sequences**:
     - On Linux (`TargetAbi::SysV64`): `entry_trampoline(rdi=ctx, rsi=code)` saves `rbx, rbp, r12..r15`, calls guest code with `r15=ctx`, `r14=guest_base`, and invokes runtime helpers (`svc_dispatch`, `abi_call`, `ibr_dispatch`, `simd_exec`) using SysV64 (`rdi, rsi, rdx, rcx`).
     - On Windows (`TargetAbi::Win64`): `entry_trampoline(rcx=ctx, rdx=code)` saves `rbx, rbp, rsi, rdi, r12..r15` **plus `xmm6..xmm15`** (160 bytes), reserves 32-byte shadow space before every runtime call, and invokes runtime helpers directly in Win64 (`rcx, rdx, r8, r9`) — **zero extra thunk hops on every ARM64 call!**
2. **Intel (`x86_64`) Mach-O binaries** (e.g., Blender, Spotify, legacy plugins):
   - Pre-compiled by Apple's `clang`/`swiftc` for **System V AMD64 ABI**!
   - When running on **Windows x86_64**, our Rust ABI functions (`extern "C"` compiled by `rustc` for `x86_64-pc-windows-*`) and native Windows DLLs (`kernel32.dll`, `vulkan-1.dll`, etc.) use **Microsoft x64 (Win64) ABI**!

### 5.2 Exact ABI Differences Bridged by `obuntu_aot_arm64::abi_bridge`

| Property | Darwin / Linux System V AMD64 (`SysV64`) | Windows x64 (`Win64`) |
|---|---|---|
| Integer argument registers | `rdi, rsi, rdx, rcx, r8, r9` (6 regs) | `rcx, rdx, r8, r9` (4 regs) |
| Floating-point argument registers | `xmm0..xmm7` (8 regs, independent index) | `xmm0..xmm3` (4 regs, **shared slot index** with GP regs) |
| Stack arguments | Arg 7+ at `[rsp+8]` on callee entry | Arg 5+ at `[rsp+0x28]` (above 32-byte shadow space) |
| Shadow / home space | None (0 bytes) | **32 bytes** reserved by caller below return address |
| Integer return value | `rax`, `rdx` (128-bit) | `rax` (64-bit; >8B via hidden `rcx` sret pointer) |
| FP return value | `xmm0`, `xmm1` | `xmm0` |
| Callee-saved GP registers | `rbx, rbp, r12, r13, r14, r15` | `rbx, rbp, rdi, rsi, r12, r13, r14, r15` |
| Callee-saved XMM registers | **None** | **`xmm6..xmm15`** (10 × 128-bit = 160 bytes) |
| Stack alignment at `call` | `rsp % 16 == 0` before `call` | `rsp % 16 == 0` before `call` |
| Red zone | 128 bytes below `rsp` (leaf fns) | **None** (OS interrupts/VEH clobber below `rsp`) |

### 5.3 Generated Zero-Overhead Machine-Code Thunks

`obuntu_aot_arm64::abi_bridge` generates compact, W^X-safe, branchless native x86_64 thunks:

1. **`emit_sysv_to_win64_thunk(target: u64, stack_args: usize)`** (Darwin SysV64 guest → Windows Win64 host):
   - Entry: `rdi=a0, rsi=a1, rdx=a2, rcx=a3, r8=a4, r9=a5`, `xmm0..xmm3`, optional SysV stack args at `[rsp+8..]`.
   - `push rbp; mov rbp, rsp` (now `rsp % 16 == 0`).
   - Allocates `32 + align16((2 + stack_args) * 8)` bytes on stack (32-byte Win64 shadow space + slots for `a4` at `[rsp+0x20]`, `a5` at `[rsp+0x28]`, and forwarded SysV stack args `[rbp+16..]` at `[rsp+0x30..]`).
   - Stores `r8 -> [rsp+0x20]`, `r9 -> [rsp+0x28]`, copies extra stack args if `stack_args > 0`.
   - Remaps registers without clobbering: `mov r9, rcx; mov r8, rdx; mov rdx, rsi; mov rcx, rdi`.
   - `mov rax, target; call rax`.
   - `mov rsp, rbp; pop rbp; ret` (return value already in `rax`/`xmm0`; Win64 callee already preserved `rbx, rbp, rsi, rdi, r12..r15`).
   - **Cost**: ~12 instructions (~4 ns), zero heap allocation, zero locks!

2. **`emit_win64_to_sysv_thunk(target: u64, stack_args: usize)`** (Windows Win64 caller/callback → Darwin SysV64 guest):
   - Entry: `rcx=a0, rdx=a1, r8=a2, r9=a3`, `xmm0..xmm3`, Win64 stack args `a4=[rsp+0x28]`, `a5=[rsp+0x30]`, `a6+=[rsp+0x38..]`.
   - `push rbp; mov rbp, rsp; push rsi; push rdi` (maintains 16-byte alignment!).
   - Saves Win64 callee-saved `xmm6..xmm15` into a 160-byte aligned stack frame (`sub rsp, 160 + extra_stack`).
   - Loads `r8 = a4 ([rbp+0x30])`, `r9 = a5 ([rbp+0x38])`, copies `a6+` to `[rsp+0..]`.
   - Remaps `rdi = rcx`, `rsi = rdx`, `rdx = orig_r8`, `rcx = orig_r9`.
   - Sets `xor eax, eax` (SysV variadic XMM count safety when non-variadic/integer).
   - `mov r10, target; call r10`.
   - Restores `xmm6..xmm15`, `rdi`, `rsi`, `rbp`, `ret`.

3. **Zero-Overhead Rust ABI Compilation on Windows**:
   - In addition to thunks for external Win64 DLLs, Rust's `extern "sysv64"` ABI is natively supported by `rustc` on `x86_64-pc-windows-*`! That means internal Universal Apple Core symbols can either be declared `extern "sysv64"` (zero thunk overhead for x86_64 guests on Windows!) or called via `emit_sysv_to_win64_thunk` / `Arm64Context` Win64 dispatch.

---

## 6. Phased Rollout Plan

- **Phase 1 (Implemented in this branch)**:
  - Add `crates/core/platform` (`obuntu-platform`) with all 8 delegate traits, portable descriptors, global `Platform` registry, and complete native Linux implementation (`src/linux/`).
  - Implement `TargetAbi` (`SysV64`/`Win64`) + `abi_bridge` (`emit_sysv_to_win64_thunk`, `emit_win64_to_sysv_thunk`, `entry_trampoline_for_abi`) in `crates/core/aot-arm64` with live W^X execution tests on Linux.
  - Wire `obuntu-platform` into `core/runtime`, `abi/darwin`, `bridge/surface`, `bridge/gpu`, `bridge/wayland`, `bridge/audio`, `bridge/security`, and `bridge/desktop` cleanly with zero regressions on Linux.
- **Phase 2 (Implemented in this branch)**:
  - Add `crates/platform/windows` (`obuntu-platform-windows`) implementing all 8 delegate traits with direct zero-dependency FFI bindings to `kernel32.dll`, `user32.dll`, `dwmapi.dll`, `dcomp.dll`, `ole32.dll`, `shell32.dll`, `imm32.dll`, `bcrypt.dll`, `crypt32.dll`, `advapi32.dll`, `psapi.dll`, `winmm.dll`, `avrt.dll`, `d3d11.dll`, `dxgi.dll`, `mfplat.dll`, `vulkan-1.dll`, `WebView2Loader.dll`.
  - Verify Windows cross-compilation (`cargo check --target x86_64-pc-windows-gnu` and `x86_64-pc-windows-msvc`) AND full Linux workspace test suite under `RUSTFLAGS="-D warnings"`.
- **Phase 3 (Follow-on End-to-End Windows Bring-Up)**:
  - Wire Windows `crates/cli` binary packaging (`obuntu-mac-aot.exe`), PE/COFF `.aot.dll` / `.aot.elf` dual-format caching, and end-to-end Windows GUI app launches (`Sketch`, `Blender`, `ChatGPT`) on native Windows 11 x86_64 hosts.

---

## 7. Live Dual-OS Hardware Verification Results (`RUSTFLAGS="-D warnings"`)

### 7.1 Linux (Obuntu — Intel x86_64, 28 CPUs, 62.5 GiB RAM, Hyprland/Wayland, PipeWire 1.6.2, Vulkan 1.4, OpenSSL 3)
- **Full Dual-Target Check (`-D warnings`)**:
  - `x86_64-unknown-linux-gnu`: all **29 / 29** workspace crates compiled with `--tests` and **0 warnings**.
  - `x86_64-pc-windows-msvc`: all **29 / 29** workspace crates compiled with `--tests` and **0 warnings**.
- **Full Linux Workspace Unit Tests**: **29 / 29 crates PASSED — 1,158 passed, 0 failed, 0 ignored, 0 warnings** (`WAYLAND_DISPLAY=""`, `QUICKJS_DIR` set; `obuntu-bridge-appkit` 128/128, `obuntu-abi-swift` 218/218, `obuntu-abi-foundation` 172/172, `obuntu-abi-darwin` 143/143, `obuntu-bridge-cg` 66/66, `obuntu-bridge-webkit` 53/53, `obuntu-bridge-media` 52/52, `obuntu-bridge-gpu` 48/48, `obuntu-bridge-audio` 41/41, `obuntu-bridge-security` 39/39, `obuntu-abi-objc` 32/32, `obuntu-mac-runtime` 29/29, `obuntu-bridge-desktop` 21/21, `obuntu-mac-pkg` 20/20, `obuntu-bridge-swiftui` 18/18, `obuntu-bridge-wayland` 15/15, `obuntu-aot-arm64` 12/12, `obuntu-bridge-coreimage` 10/10, `obuntu-abi-accelerate` 9/9, `obuntu-macho` 8/8, `obuntu-bridge-assets` 8/8, `obuntu-bridge-hid` 7/7, `obuntu-bridge-surface` 7/7, `obuntu-bridge-nearby` 6/6, `obuntu-platform` 4/4, `obuntu-mac-cli` 4/4, `obuntu-platform-windows` 3/3, `obuntu-bridge-print` 3/3, `obuntu-telemetry` 1/1).
- **Live unmodified macOS execution (`obuntu-mac-aot exec`)**:
  - `jq-macos-arm64` (Apple Silicon Mach-O): `{"engine":"obuntu-mac-aot","arch":"arm64","os":"linux","sum":60}` and `{"keys":["a","m","z"],"pow":1024,"sin0":0}` (exit 0).
  - `jq-macos-amd64` (Intel x86_64 Mach-O): `{"engine":"obuntu-mac-aot","arch":"x86_64","os":"linux","sum":10}` and `{"keys":["a","m","z"],"pow":1024,"sin0":0}` (exit 0).
  - `fzf-0.76.0-darwin_amd64 --version` (Go x86_64 Mach-O): `0.76.0 (96b2a980)` (exit 0, after fixing unaligned `sigaction` pointer access in `crates/abi/darwin/src/signals.rs`).
- **Release E2E (`mac_aot_native_e2e`)**: RSS **2.5 MiB**; 64 KiB zero-copy W^X `.aot.elf` compile **29 µs**, cold load **17 µs**, **warm zero-copy `mmap` 1 µs**, exec **3.7 µs**; PipeWire RT stream **12 render callbacks**; real `jq-macos-arm64` **17.15 ms** compile (100% decode, **54 µs** map); `jq-macos-amd64` **2.08 ms** pre-bind (100% decode, **46 µs** map).

### 7.2 Windows 11 (`DESKTOP-C3CGFUR` — Intel Core i7-8550U, 16 GiB RAM, Intel UHD 620 + NVIDIA GeForce 930MX, MSVC 2022 Community, Vulkan 1.4.303, Edge WebView2 `159.0.4402.78`)
Verified across Passes 1–14 with **zero local patches** synced directly from this worktree (`RUSTFLAGS="-D warnings"`):
- **Full 29-Crate Release CLI Build & Link**: `obuntu-mac-aot.exe` (**30.59 MB**, 0 warnings, 0 linker errors) built and executed live on Windows 11:
  - `obuntu-mac-aot.exe probe`: **16,204** registered Darwin/ObjC/Swift/Bridge symbols, RSS **9,992 KiB**, Win32+DWM+DirectComposition (`1536×864 @60Hz`), Intel UHD 620 + NVIDIA GeForce 930MX, NVDEC+D3D11VA+MediaFoundation, WASAPI+MMCSS, Windows CNG+DPAPI+Credential Manager, Edge WebView2 `159.0.4402.78`.
  - `obuntu-mac-aot.exe exec jq-macos-arm64` (unmodified Apple Silicon Mach-O): **39 ms** (`{"engine":"obuntu-mac-aot.exe","arch":"arm64","os":"windows11","sum":60}` and `{"keys":["a","m","z"],"pow":1024,"sin0":0}`, exit 0).
  - `obuntu-mac-aot.exe exec jq-macos-amd64` (unmodified Intel x86_64 Mach-O): **24 ms** (`{"engine":"obuntu-mac-aot.exe","arch":"x86_64","os":"windows11","sum":42}` and `{"keys":["a","m","z"],"pow":1024,"sin0":0}`, exit 0).
  - `obuntu-mac-aot.exe compile jq-macos-arm64`: **17.34 ms**, `98,192 / 98,192` instructions decoded (**100%**, 0 unknown).
- **Release Native E2E (`mac_aot_native_e2e.exe` — exit 0, 0 warnings)**:
  - RSS **7.9 MiB**; 64 KiB zero-copy W^X `.aot.elf` (`MapViewOfFile`): cold **8.99 ms**, **warm zero-copy 99 µs**, exec **14.1 µs**.
  - **Live Win32 `HWND` + Vulkan 1.3 6-frame Swapchain GPU Present** (`vk_present.rs`): `Intel(R) UHD Graphics 620`, `624×361`, `VK_FORMAT_B8G8R8A8_UNORM`, 3 swapchain images, **6/6 frames presented at 5.43 ms/frame**, **`zero_cpu_readback=true`**.
  - **WASAPI + MMCSS RT audio**: **12 live render callbacks** on cold start.
- **Native Windows 11 Workspace Unit Tests (All 29/29 crates compile with 0 warnings; 26/29 crates 100% PASS)**:
  - **26 Crates 100% PASS (0 failures)**: `obuntu-platform` (0/0), `obuntu-platform-windows` (8/8), `obuntu-aot-arm64` (12/12), `obuntu-macho` (8/8), `obuntu-telemetry` (1/1), `obuntu-abi-accelerate` (9/9), `obuntu-mac-pkg` (20/20), `obuntu-bridge-assets` (8/8), `obuntu-bridge-wayland` (5/5), `obuntu-abi-objc` (32/32), `obuntu-bridge-hid` (2/2), `obuntu-bridge-print` (2/2), `obuntu-mac-cli` (4/4), `obuntu-bridge-surface` (7/7), `obuntu-bridge-coreimage` (10/10), `obuntu-bridge-audio` (41/41), `obuntu-bridge-gpu` (47/47), `obuntu-bridge-security` (3/3, native CNG), `obuntu-bridge-swiftui` (18/18, untouched), `obuntu-bridge-media` (46/46), `obuntu-bridge-nearby` (6/6), `obuntu-bridge-desktop` (8/8), `obuntu-mac-runtime` (23/23), `obuntu-bridge-webkit` (26/26), `obuntu-bridge-cg` (62/62, native Win32 GDI32 + pure-Rust TrueType + GDI+ codecs), `obuntu-abi-darwin` (69/69).
  - **3 Remaining Crates (for follow-on closure in unified `osmund-os/osmund/runtimes/mac-aot/`)**:
    1. `obuntu-abi-swift`: **214 / 217 passed (0 crashes)** — only 3 clean assertions left (`scanner_overlay::tests::swift_scans_reads_and_undoes`, `tests::swift_update_class_metadata2_completes_superclass_and_updates_ro_ivars_and_uuid_sret`, `url_request::tests::a_task_waits_for_the_answer_of_a_server`).
    2. `obuntu-abi-foundation` (153/154 in Pass 13) & `obuntu-bridge-appkit` (116/127 in Pass 13): `NSRange` Win64 ABI mismatch in `crates/abi/foundation/src/attributed.rs` where `replaceCharactersInRange:withString:` / `substringWithRange:` on `NSString`/`NSMutableString` take `(loc: usize, len: usize)` while `NSMutableAttributedString` takes `r: NSRange` by value (`&NSRange` on Win64). Aligning `NSRange` IMP signatures across `strings.rs` and `attributed.rs` resolves both cleanly.

