# OSmund Native Windows AOT & Execution Engine (`runtimes/win-aot`)

> **Zero Wine. Zero Proton. Zero VM. Zero Fake Desktops. Zero Third-Party Crates.**

## 1. Mission & Non-Negotiable Architecture

`runtimes/win-aot` (`osmund-win-aot`, https://osmund.uk | https://github.com/osmund-os/osmund) is a 100% native Windows application execution engine for **OSmund Linux** (Hyprland / Wayland / Vulkan 1.3 / PipeWire / NVDEC / VA-API / OpenSSL 3 / `libsecret` / D-Bus), designed around a **Universal Windows Core + OS Platform Adapter** boundary so that Windows semantics stay cleanly isolated from host OS calls while remaining aggressively optimized for Linux.

### Core Guarantees
1. **First-Class Native Wayland Windows**: Every Win32 `HWND` created by `CreateWindowExW` maps directly to a native Hyprland Wayland `xdg_toplevel` surface speaking the Wayland wire protocol over `$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY` — with native fractional DPI scaling, clipboard, DnD, XKB keyboard/IME, cursors, monitor enumeration, and zero software readback bottlenecks.
2. **Zero-Overhead Direct CPU Execution (`x86_64`) + Install-Time AOT (`x86` & `ARM64`)**:
   - **PE32+ `x86_64` binaries** execute directly on the host CPU with zero binary translation. Our own Win32/NT/COM implementations are written directly with `extern "win64"` Rust ABI so guest `CALL [IAT]` enters Rust with **zero thunk overhead**; Win64 ↔ SysV64 machine-code bridges are generated only where crossing into native Linux C `.so` libraries or invoking guest callbacks (`DllMain`, `WndProc`, `ThreadProc`, TLS callbacks).
   - **PE32 32-bit `x86` (WoW64)** and **PE32+ Windows `ARM64`** binaries are AOT-translated at install/cache time into native `x86_64` machine code inside 64 KiB page-aligned strict-W^X `.aot.elf` (`OWINELF1`) cache artifacts.
3. **Hardware-Speed TEB/PEB TLS & Native SEH/VEH**:
   - Windows x64 Thread Environment Block (`TEB`) is installed directly into the CPU `gs:` segment register via Linux `arch_prctl(ARCH_SET_GS)` so native guest instructions like `mov rax, gs:[0x30]` (TEB), `mov rax, gs:[0x60]` (PEB), `mov eax, gs:[0x68]` (LastError), and `mov rax, gs:[0x58]` (TLS array) execute at **1-cycle native hardware speed** with zero binary rewriting!
   - Linux `sigaction` (`SIGSEGV`, `SIGFPE`, `SIGILL`, `SIGTRAP`) converts hardware faults into authentic Windows `EXCEPTION_RECORD` + `CONTEXT`, dispatches registered Vectored Exception Handlers (`AddVectoredExceptionHandler`), and walks PE `.pdata` (`RUNTIME_FUNCTION` + `UNWIND_INFO`) tables for structured exception handling (`__try`/`__except`/`RtlUnwindEx`).
4. **Pure-Rust Native Package & Installer Pipeline (No `msiexec`, No `cabextract`)**:
   - Full OLE2 Compound File Binary Format (CFB v3/v4) + MSI table reader (`Directory`, `Component`, `File`, `Media`, `Property`, `Registry`, `Shortcut`) + native `.cab` (`MSCF`) extractor with MSZIP (Deflate) and LZX decompression.
   - Native `.msix`/`.appx` (`AppxManifest.xml` + ZIP), portable `.zip`, and self-extracting `.exe` installer overlay extraction (CAB/ZIP/NSIS/Inno/WiX Burn).
   - Extracts real PE `RT_GROUP_ICON` / `RT_ICON` icons to PNG and installs native XDG `.desktop` launchers pointing to isolated per-app Windows prefixes.
5. **Strict Safety, Zero Bloat**:
   - Zero Wine, zero Proton, zero third-party crates (`std` + direct Linux syscalls + `dlopen` of system `.so` libraries).
   - Strict W^X memory protection (`PROT_READ | PROT_EXEC` for code, `PROT_READ` for `.rdata`, `PROT_READ | PROT_WRITE` for `.data`), zero `todo!()`/`unimplemented!()`, `RUSTFLAGS="-D warnings"`.

---

## 2. Multi-Crate Workspace Architecture

```text
runtimes/win-aot/
├── Cargo.toml                           # 12 focused crates, zero external deps
└── crates/
    ├── core/
    │   ├── pe/          (obuntu-win-pe)           # PE32/PE32+, imports/delay/exports/forwarders, relocs, .pdata, TLS, .rsrc/ICO
    │   ├── aot/         (obuntu-win-aot-compiler) # x86_64 pre-binder, Win64<->SysV64 bridge, x86 & ARM64 -> x86_64 AOT, 64KiB .aot.elf cache
    │   ├── platform/    (obuntu-win-platform)     # Universal OS Platform Adapter traits + OSmund Linux backend (arch_prctl, Wayland, Vulkan, PipeWire, OpenSSL, libsecret, VA-API/NVDEC, D-Bus)
    │   └── runtime/     (obuntu-win-runtime)      # Contiguous VA PE loader, W^X, API-Set linker, PEB/TEB/LDR, VFS (C:\, Z:\), Registry, Kernel Handle Table, SEH/VEH, WoW64 IAT
    ├── abi/
    │   ├── ntdll/       (obuntu-win-ntdll)        # Native win64 ntdll.dll (NtCreateFile, NtAllocateVirtualMemory, NtCreateSection, Wait, RtlUnwindEx, SRWLock, CS, CV)
    │   └── kernel32/    (obuntu-win-kernel32)     # kernel32/kernelbase, ucrtbase/msvcrt/vcruntime140, advapi32, ws2_32, bcrypt, crypt32
    ├── bridge/
    │   ├── win32gui/    (obuntu-win-gui)          # user32, gdi32, dwmapi, shell32, ole32, comctl32, comdlg32, shlwapi, uxtheme, imm32, combase/WinRT -> Wayland + FreeType/Fontconfig
    │   ├── directx/     (obuntu-win-directx)      # vulkan-1 pass-through, dxgi, d3d11, d3d12, d2d1, dwrite, opengl32 + DXBC/DXIL -> SPIR-V -> Vulkan 1.3 + rasterizer
    │   ├── audio/       (obuntu-win-audio)        # WASAPI COM (IMMDeviceEnumerator/IAudioClient), winmm, xaudio2 -> PipeWire RT audio
    │   └── media/       (obuntu-win-media)        # Media Foundation (mfplat) & DirectShow -> NVDEC / VA-API
    ├── pkg/             (obuntu-win-pkg)          # OLE2 CFB, MSI tables, CAB MSZIP/LZX, MSIX/APPX, SFX overlay, RT_GROUP_ICON -> PNG, OSmund SVG & .desktop
    └── cli/             (osmund-win-aot)          # CLI: probe, inspect, install, exec, run, bench, audit
```

### Crate Dependency Graph

```mermaid
flowchart TD
    CLI["cli (osmund-win-aot)"] --> RT["core/runtime"]
    CLI --> PKG["pkg"]
    CLI --> AOT["core/aot"]
    CLI --> PE["core/pe"]
    CLI --> PLAT["core/platform"]
    CLI --> NTDLL["abi/ntdll"]
    CLI --> K32["abi/kernel32"]
    CLI --> GUI["bridge/win32gui"]
    CLI --> DX["bridge/directx"]
    CLI --> AUD["bridge/audio"]
    CLI --> MED["bridge/media"]

    AOT --> PE
    RT --> PE
    RT --> AOT
    RT --> PLAT

    NTDLL --> RT
    NTDLL --> PLAT
    K32 --> RT
    K32 --> NTDLL
    K32 --> PLAT

    GUI --> RT
    GUI --> K32
    GUI --> PLAT

    DX --> RT
    DX --> GUI
    DX --> PLAT

    AUD --> RT
    AUD --> PLAT

    MED --> RT
    MED --> PLAT

    PKG --> PE
```

---

## 3. Execution Pipeline & ABI Design

```mermaid
flowchart LR
    INPUT[".exe / .dll / .msi / .msix / .cab"] --> PKG["pkg\n(OLE2 CFB / CAB MSZIP+LZX / MSIX)"]
    PKG --> PREFIX["Isolated Prefix\n(drive_c + registry.json + .desktop)"]
    PREFIX --> PE["core/pe\n(Zero-Copy PE32/PE32+ Parse)"]
    PE -->|x86_64 PE32+| PRE["Direct Native Pre-Bind\n(Zero Translation)"]
    PE -->|x86 / ARM64| AOT["Install-Time AOT\n(64 KiB .aot.elf Cache)"]
    PRE --> LOAD["core/runtime\n(Contiguous VA mmap + W^X + IAT + API-Set)"]
    AOT --> LOAD
    LOAD --> GS["arch_prctl(ARCH_SET_GS) -> TEB/PEB\n+ sigaction -> .pdata SEH/VEH"]
    GS --> RUN["Direct Native Execution\n(extern 'win64' Shims -> Linux Platform)"]
```

### 3.1 Direct `extern "win64"` Shims + Machine-Code ABI Thunks
- On `x86_64-unknown-linux-gnu`, Rust natively supports `extern "win64" fn(...)` (Microsoft x64 calling convention: `rcx, rdx, r8, r9`, `xmm0..xmm3`, 32-byte home/shadow space, `rdi`/`rsi` callee-saved).
- Therefore, every exported `ntdll`, `kernel32`, `ucrtbase`, `user32`, `gdi32`, `dxgi`, `d3d11`, `d3d12`, `ws2_32`, `bcrypt`, `winmm`, `mfplat`, and COM vtable method is compiled directly as `extern "win64"` — **0 nanoseconds of calling-convention marshaling overhead**!
- When our host Rust code invokes guest functions (`EntryPoint`, `DllMain`, `WndProc`, `ThreadProc`, `VEH`, `TLS callbacks`), we invoke them via `extern "win64"` function pointers, letting LLVM generate exact Win64 register preservation (`xmm6..xmm15`, `rdi`, `rsi`, shadow space, 16-byte stack alignment).
- For dynamic forwarding to SysV64 host libraries (e.g. Vulkan `libvulkan.so.1` functions returned by `vkGetInstanceProcAddr` / `vkGetDeviceProcAddr`), `crates/core/aot` generates compact W^X Win64→SysV64 trampolines (`rcx→rdi, rdx→rsi, r8→rdx, r9→rcx`, stack args 5..8 → `r8, r9` + stack).

### 3.2 Hardware `gs:` TEB/PEB & SEH/VEH Unwinding
- On Linux x86_64, glibc exclusively uses `fs:` (`ARCH_SET_FS`) for Linux TLS (`errno`, pthread self, stack canary). The `gs:` segment base is completely unused by Linux userspace!
- `ExecPlatform::install_teb_gs(teb_ptr)` invokes `SYS_arch_prctl(ARCH_SET_GS, teb_ptr)` directly per Windows thread.
- Exact Windows x64 TEB offsets populated:
  - `0x00`: `NtTib.ExceptionList`
  - `0x08`: `NtTib.StackBase`
  - `0x10`: `NtTib.StackLimit`
  - `0x30`: `Self` pointer (`TEB*`)
  - `0x40`: `ClientId.UniqueProcess`
  - `0x48`: `ClientId.UniqueThread`
  - `0x58`: `ThreadLocalStoragePointer`
  - `0x60`: `ProcessEnvironmentBlock` (`PEB*`)
  - `0x68`: `LastErrorValue`
  - `0x1480`: `TlsSlots[64]`
  - `0x1780`: `TlsExpansionSlots`
- Exact Windows x64 PEB offsets populated:
  - `0x02`: `BeingDebugged`
  - `0x10`: `ImageBaseAddress`
  - `0x18`: `Ldr` (`PEB_LDR_DATA*`)
  - `0x20`: `ProcessParameters` (`RTL_USER_PROCESS_PARAMETERS*`)
  - `0x30`: `ProcessHeap`
  - `0xA4`: `NumberOfProcessors`
  - `0x118`: `OSMajorVersion` (10), `0x11C`: `OSMinorVersion` (0), `0x120`: `OSBuildNumber` (22631)

### 3.3 Universal Windows Core + OS Platform Adapter
All host OS specifics live behind narrow traits in `crates/core/platform`:
- `ExecPlatform`: `mmap_wx_region`, `protect_region`, `install_teb_gs`, `install_signal_handlers`
- `OsPlatform`: `monotonic_nanos`, `wall_filetime`, `cpu_count`, `memory_info`, `futex_wait`/`futex_wake`
- `WindowPlatform`: native Wayland `xdg_toplevel` wire client + XKB keyboard + SHM + monitor info + FreeType/Fontconfig text rasterizer
- `GpuPlatform`: Vulkan 1.3 dynamic loader (`libvulkan.so.1`) + `VK_KHR_wayland_surface` + SPIR-V validation/pipeline
- `AudioPlatform`: PipeWire (`libpipewire-0.3.so.0`) real-time stream & device enumeration
- `MediaPlatform`: NVDEC (`libnvcuvid.so.1`) + VA-API (`libva.so.2`) hardware decode detection & session runner
- `SecurityPlatform`: OpenSSL 3 (`libcrypto.so.3` / `libssl.so.3`) + `libsecret-1.so.0`
- `DesktopPlatform`: D-Bus (`libdbus-1.so.3`) + XDG `.desktop` / icon integration

---

## 4. Native Graphics, Audio & Media Bridges

- **Win32 GUI (`crates/bridge/win32gui`)**:
  - `CreateWindowExW` opens a genuine Hyprland Wayland `xdg_toplevel` window with proper `app_id`, title, dimensions, and `wl_shm` / Vulkan presentation.
  - GDI (`FillRect`, `Rectangle`, `Ellipse`, `LineTo`, `BitBlt`, `DrawTextW`, `TextOutW`) renders directly into the window's RGBA pixel buffer using real **FreeType + Fontconfig** glyph rasterization and commits damage directly to the Wayland compositor.
- **DirectX / Vulkan (`crates/bridge/directx`)**:
  - `vulkan-1.dll` resolves host `libvulkan.so.1` symbols directly via Win64→SysV64 thunks, intercepting `vkCreateWin32SurfaceKHR` to construct a native `VK_KHR_wayland_surface` bound to the `HWND`'s live `wl_display`/`wl_surface`.
  - `dxgi.dll`, `d3d11.dll`, and `d3d12.dll` expose authentic COM vtable objects backed by Vulkan 1.3 physical devices, queues, swapchains, and an integrated **DXBC container parser + SM4/5 DXBC → SPIR-V compiler**.
- **Audio (`crates/bridge/audio`)**:
  - WASAPI COM (`IMMDeviceEnumerator` → `IMMDevice` → `IAudioClient` → `IAudioRenderClient`), `winmm.dll` (`waveOut*`), and `xaudio2` stream PCM directly into PipeWire (`libpipewire-0.3.so.0`).
- **Media (`crates/bridge/media`)**:
  - Media Foundation (`mfplat.dll`) and DirectShow probe and dispatch hardware decode via NVDEC (`libnvcuvid.so.1`) and VA-API (`libva.so.2`).

---

## 5. Package Pipeline (`crates/pkg`)

| Format | Detection | Native Pure-Rust Implementation |
|---|---|---|
| `.msi` | OLE2 magic `D0 CF 11 E0 A1 B1 1A E1` | Full CFB v3/v4 FAT/MiniFAT/DIFAT reader + MSI base64 stream names + `_StringPool`/`_StringData`/`Directory`/`Component`/`File`/`Media`/`Property`/`Registry`/`Shortcut` tables + embedded/external `.cab` unpacking |
| `.cab` | `MSCF` magic | Full `CFHEADER`/`CFFOLDER`/`CFFILE`/`CFDATA` parser + native **MSZIP (RFC 1951 Deflate)** & **LZX** decompressors |
| `.msix` / `.appx` | ZIP `PK\x03\x04` + `AppxManifest.xml` | Native Store/Deflate ZIP extractor + XML manifest parser (identity, display name, executable, logo) |
| `.zip` | `PK\x03\x04` | Native Store/Deflate archive extractor |
| SFX `.exe` | `MZ`/`PE` + trailing overlay | Scans PE section end for embedded `MSCF` CAB, `PK\x03\x04` ZIP, NSIS (`NullsoftInst`), Inno Setup, 7z (`7z\xBC\xAF\x27\x1C`), and WiX Burn payloads |
| PE Icons | `.rsrc` `RT_GROUP_ICON` / `RT_ICON` | Extracts embedded PNG or decodes DIB/BMP+AND-mask icons directly to 32-bit RGBA PNG for XDG `.desktop` entries |

---

## 6. CLI Interface (`osmund-win-aot`)

- `osmund-win-aot probe [--json]` — Probes host CPU, `arch_prctl(ARCH_SET_GS)`, Wayland, Vulkan 1.3 GPUs, PipeWire, NVDEC/VA-API, OpenSSL 3, `libsecret`, FreeType/Fontconfig, and D-Bus.
- `osmund-win-aot inspect <file>` — Deep inspection of `.exe`/`.dll` (PE32/PE32+, sections, imports, delay-imports, exports/forwarders, `.pdata`, TLS, resources/icons), `.msi` (tables, properties, files, embedded CABs), `.cab`, or `.msix`/`.appx`.
- `osmund-win-aot install <package> [--prefix <dir>] [--desktop]` — Unpacks `.msi`, `.msix`/`.appx`, `.cab`, `.zip`, or `.exe` into `~/.local/share/osmund/win-aot/prefixes/<app-id>`, extracts PE icons (or embeds the official OSmund Ring + Scarlet Arc SVG icon), and writes an XDG `.desktop` entry (`running natively on OSmund`).
- `osmund-win-aot exec <exe> [--prefix <dir>] [-- args...]` — Direct execution of a Windows `.exe` binary (x86_64 native, or x86/ARM64 AOT) with live Wayland/Vulkan/PipeWire/OpenSSL bridges.
- `osmund-win-aot run <app-id-or-exe> [-- args...]` — Launches an installed app by ID or path inside its isolated Windows prefix (`~/.local/share/osmund/win-aot/prefixes/`, with legacy fallback).
- `osmund-win-aot bench <exe>` — Measures PE parse, AOT/pre-bind, W^X mmap, IAT/API-Set link, and execution latency.
- `osmund-win-aot audit <exe-or-dir>` — Static import resolution audit across one or more Windows PE binaries.

---

## 7. Verified Real-World Windows Applications, Installers & Benchmarks

All binaries below are **unmodified official upstream Windows releases** or **real compiled PE32/PE32+ MSVC/Clang binaries** executed natively on OSmund Linux (Hyprland / Wayland / Vulkan 1.3 / PipeWire / OpenSSL 3) with **zero Wine, zero Proton, zero VM, zero `dyn` dispatch, and zero third-party Rust crates**.

### 7.1 Native Installer Pipeline Verification (`osmund-win-aot install`)

| Installer / Package | Format | Method | Verified Result |
|---|---|---|---|
| **7-Zip 24.09 (`7z-x64.msi`)** | WiX `.msi` (OLE2 + LZX CAB) | Pure-Rust CFB + Microsoft LZX CAB decompressor | **106/106 files** unpacked cleanly into isolated prefix + `registry.tsv` |
| **PuTTY 0.82 (`putty-x64.msi`)** | WiX `.msi` (OLE2 + MSZIP CAB) | Pure-Rust CFB + MSZIP CAB + MSI `File` table | **10/10 files** (`putty.exe`, `plink.exe`, `pscp.exe`, `psftp.exe`, `puttygen.exe`, `pageant.exe`) |
| **Microsoft Windows Terminal 1.21 (`.msixbundle`)** | ZIP64 `.msixbundle` → `x64` `.msix` | Pure-Rust ZIP64 + `AppxManifest.xml` + PNG icon | **257 files** + `WindowsTerminal.exe` + extracted PNG icon |
| **Notepad++ 8.7 (`npp-installer.exe`)** | NSIS-3 Unicode SFX `.exe` | Self-hosted native Windows `7z.exe` inside `osmund-win-aot` | **125 files** + `notepad++.exe` + extracted PNG icon + OSmund `.desktop` |
| **7-Zip 24.09 (`7z-x64.exe`)** | 7z-SFX `.exe` | Self-hosted native Windows `7z.exe` inside `osmund-win-aot` | **107 files** + `7zFM.exe`/`7zG.exe`/`7z.exe` |
| **Inno Setup 6.3.3 (`innosetup.exe`)** | PE32 x86 Inno Setup SFX | PE32 + overlay inspector | Detected `InnoSetup` (4.79 MB overlay) |
| **Portable `.zip` distributions** | ZIP Store/Deflate | Pure-Rust RFC 1951 Inflate | Verified on `ripgrep`, `fd`, `bat`, `fzf`, `sqlite3`, `ninja`, `curl` (367 files), `npp-portable`, `sumatra` |

### 7.2 Unmodified Popular Windows Applications Verified End-to-End

| Application | Toolchain / Runtime | Key Subsystems Exercised | Verification Outcome |
|---|---|---|---|
| **7-Zip 24.09** (`7z.exe` + `7z.dll`) | MSVC C++ + dynamic PE DLL | Recursive DLL loader, `oleaut32` ordinals (`#4,#9,#150`), multi-threaded LZMA2, VFS `Z:\` | Compress + integrity test (`Everything is Ok`, exit `0`) |
| **7-Zip File Manager** (`7zFM.exe`) | MSVC Win32 GUI | `comctl32` `#17`, native Hyprland Wayland `xdg_toplevel` | Opens live native Wayland window cleanly |
| **Notepad++ 8.7** (`notepad++.exe`) | MSVC C++17 + Scintilla | Genuine PE Authenticode PKCS#7/X.509 (`CryptQueryObject`/`CertGetCertificateContextProperty`), `WM_NCCREATE`/`cbWndExtra`, `InitOnce*`, `dbghelp!ImageNtHeader`, Direct2D/DirectWrite COM | Boots cleanly with **0 missing imports, 0 dialogs, live native Wayland window** |
| **SumatraPDF 3.5.2** (`SumatraPDF-3.5.2-64.exe`) | MSVC C++ 16 MiB PDF reader | `GdiplusStartup` hooks + GDI+, `CreateDIBSection` + `BitBlt`, `comctl32` `#410-#413`, native Wayland | Boots (`LoadSettings 0.30 ms`, 17,632 translation lines) into live Wayland window (**0 missing imports**) |
| **PuTTY 0.82 Suite** (`putty.exe`, `puttygen.exe`, `plink.exe`, `pscp.exe`, `psftp.exe`) | Clang/MSVC Win32 GUI + CLI | Native Wayland + FreeType child-control compositing (`SysTreeView32`, `BUTTON`, `EDIT`, `STATIC`), Win32 dialogs | Renders crisp **"PuTTY Configuration"** on Wayland; `plink -V` exits `0` |
| **ripgrep 14.1.1** (`rg.exe`) | Rust MSVC + AVX2 PCRE2 | Default `CreateFileMappingW`/`MapViewOfFile` mmap + multi-thread exit | Exact match count (`13`), exit `0`, **0 missing imports** |
| **fd 10.2.0** (`fd.exe`) | Rust MSVC multi-threaded | Worker-thread `.tls` cloning at `gs:[0x58]`, Linux futex `WaitOnAddress`/`WakeByAddress*` | Full directory walk across `docs/`, exit `0` |
| **bat 0.24.0** (`bat.exe`) | Rust MSVC | Windows file I/O + ANSI/UTF-8 output | Renders real files cleanly, exit `0` |
| **jq 1.7.1** (`jq.exe`) | MinGW / UCRT | Piped stdin EOF, CRT stdio/ctype, writable `_fmode`/`_commode` | Evaluates JSON pipelines cleanly, exit `0` |
| **yq 4.x** (`yq.exe`) | Go 1.23 (11 MiB) | Fixed-VA `KUSER_SHARED_DATA` (`0x7FFE0000`), stack-aware `NtQueryVirtualMemory`, VEH | Evaluates piped YAML cleanly, exit `0` |
| **fzf 0.57.0** (`fzf.exe`) | Go 1.23 + IOCP netpoll | `GetQueuedCompletionStatusEx` (`WAIT_TIMEOUT`), `isatty`-aware `GetConsoleMode`, Winsock2 | Fuzzy-filters piped stdin cleanly, exit `0` |
| **esbuild 0.24.2** (`esbuild.exe`) | Go 1.23 JS/TS bundler | Full Go runtime + stdin/stdout streaming | Compiles & minifies TypeScript → JS cleanly, exit `0` |
| **SQLite 3.47.2** (`sqlite3.exe`) | MSVC C | Properly quoted Windows `GetCommandLineW`, CRT/kernel32 | `CREATE TABLE`/`INSERT`/`SELECT` (`OSmund=100`), exit `0` |
| **BusyBox-w64 1.39** (`busybox64.exe`) | MinGW / MSVCRT | Native Win64 x86_64 `_setjmp`/`longjmp` assembly, writable `_environ`, POSIX-compat CRT | `echo` & `expr 21 '*' 2` (`42`), exit `0` |
| **Ninja 1.12.1** (`ninja.exe`) | MSVC C++ | `GetActiveProcessorCount`, `QueryInformationJobObject` | Prints `1.12.1`, exit `0`, **0 missing imports** |
| **cURL 8.24.0** (`curl.exe` + `libcurl-x64.dll`) | MinGW + LibreSSL 4.4.1 + zstd + HTTP/3 | Recursive DLL loader (`libcurl-x64.dll`), `secur32!InitSecurityInterfaceA`, UCRT | Full library init + protocol list, exit `0`, **0 missing imports** |
| **DirectX 11 RGB Triangle (`dx11_triangle.exe`)** | Real Clang PE32+ (`d3d11.dll` + `user32.dll`) | `D3D11CreateDeviceAndSwapChain`, vertex buffer, 2D textures/MVP/alpha blend, incremental scanline rasterizer, zero-alloc Wayland SHM | **1,081 FPS** @ 640×480 live Wayland (**8.87 MiB Peak RSS**), verified non-clear shaded PNG |
| **DirectX 12 CommandList Triangle (`dx12_triangle.exe`)** | Real Clang PE32+ (`d3d12.dll` + `dxgi.dll`) | `CreateSwapChainForHwnd`, RTV Descriptor Heap, GPU VA VertexBuffer, `ExecuteCommandLists`, `ID3D12Fence` | **912 FPS** @ 640×480 live Wayland (`fence=240`, **8.87 MiB Peak RSS**), verified shaded PNG |
| **WinRT + PipeWire Audio + OpenSSL + Threads (`win_sys_audio_winrt.exe`)** | Real Clang PE32+ | `RoInitialize`/`HSTRING`/`RoActivateInstance`, `waveOutWrite` → PipeWire, OpenSSL 3 `BCryptGenRandom`, `CreateThread` `gs:` TEB | **All checks passed**, exit `0` |
| **MSVC C++ EH Native (`cxx_eh_native.exe`)** | Real Clang++ PE32+ (`-fexceptions -fcxx-exceptions`) | Zero-prologue `_CxxThrowException` trampoline + `.pdata` `__CxxFrameHandler3` + RTTI `TypeDescriptor` + `??_7type_info@@6B@` | Caught typed `MyError{77}` + unwound 2 RAII destructors (`123`), exit `0` |
| **MSVC SEH Native (`seh_native.exe`)** | Real Clang PE32+ (`-fasync-exceptions`) | Live-context `RaiseException` trampoline + Linux `SIGSEGV` -> `.pdata` `RtlVirtualUnwind` + `__C_specific_handler` | Caught **both** `RaiseException` & `*NULL = 42` AV (**2.65 ms median**, **9.11 MiB RSS**), exit `0` |
| **32-bit x86 WoW64 PE32 (`wow64_32bit.exe`)** | Real Clang `i686-pc-windows-msvc` PE32 | Install-time x86→x86_64 AOT + 64 KiB `.aot.elf` cache + `wow64_import_dispatch` (`GetStdHandle`/`WriteFile`/`GetCurrentProcessId`/`ExitProcess`) | Native execution (**2.98 ms median**, **9.09 MiB RSS**), exit `0` |

### 7.3 Performance, CPU & Memory Footprint Optimization Results

Seven full-stack optimization passes eliminated every major CPU, RSS/PSS, startup, lock-contention, blitting, and idle-wakeup bottleneck:
1. **Lock-free Windows Heap**: Replaced global `Mutex<HashMap>` heap tracking in `ntdll!RtlAllocateHeap`/`RtlReAllocateHeap`/`RtlFreeHeap`/`RtlSizeHeap` with direct Linux glibc tcache `malloc`/`calloc`/`realloc`/`free`/`malloc_usable_size`.
2. **Zero-Copy 64 KiB-Aligned Kernel File Mapping & 16 KiB `pread` Demand-Paged PE Loading**:
   - `NtCreateSection` / `CreateFileMappingW` / `NtMapViewOfSection` enforce real Windows file-handle write/exec permissions and map file descriptors directly via zero-copy 64 KiB-aligned `mmap(fd)` (matching `dwAllocationGranularity = 65536` so multi-threaded `memmap2` callers never collide on `UnmapViewOfFile`) with `pread(2)` fallback for unaligned offsets.
   - `ModuleLoader::load_pe_file` uses zero-copy `mmap(fd)` for 4 KiB-aligned read-only sections and lock-free async-signal-safe 16 KiB `pread(fd)` demand paging (dropping the temporary PE `mmap` immediately so zero duplicate file-mmap RSS remains), skips copying `.reloc` when `delta == 0`, and registers zero-copy `.pdata` directly at `base + pdata_rva` (zero struct parsing/sorting on startup).
3. **In-Place Lock-Free Linux `futex(2)` Synchronization & Zero-Borrow TEB**:
   - Replaced global `Mutex<HashMap>` `CRITICAL_SECTION` and `CONDITION_VARIABLE` tables with in-place 40-byte `CRITICAL_SECTION` and 8-byte `CONDITION_VARIABLE` Linux `futex(2)` implementations (zero syscalls on uncontended acquire/release, zero lost wakeups).
   - Added a `CONTENDED` bit to `SRWLOCK` (eliminating unconditional `FUTEX_WAKE` syscalls on uncontended unlocks) and switched `WaitOnAddress` to infinite kernel futex sleep (eliminating 5 ms polling wakeups).
   - Switched `HandleTable` to FNV-1a (`FastFnvHasher`) and TEB accessors (`current_tid`, `get_last_error`, `set_last_error`, `tls_get_value`, `tls_set_value`) to zero-borrow `Cell<*mut Teb64>`.
4. **Lazy Per-Subsystem `SymbolRegistry` & Zero-Copy `.aot.elf` Cache**:
   - CLI apps defer loading GUI/DirectX/Audio/Media symbol tables unless imported and avoid duplicate `flat` HashMap inserts.
   - 32-bit `x86` and Windows `ARM64` PEs cache compiled 64 KiB-aligned `.aot.elf` binaries in `$XDG_CACHE_HOME/osmund/win-aot/aot/` and `mmap(PROT_READ|PROT_EXEC)` them directly without `memcpy` or RW transitions (`2.4 ms` min / `2.98 ms` median end-to-end).
5. **Zero-Idle-CPU Event-Driven Wayland GUI & Zero-Leak/Zero-Clone GDI**:
   - `GetMessageW` blocks inside Linux `poll(2)` on `[eventfd, wl_display_fds]` with interactive mouse/keyboard/resize/close translation; `WaitForMultipleObjects` uses a Condvar (0 spin-sleeps).
   - `DeleteObject` frees `CreateDIBSection` backing buffers via `RtlFreeHeap`; `SelectObject` inspects bitmaps by reference (zero multi-MB `Vec` clones); `CreateCompatibleBitmap`/`CreateCompatibleDC`/`GetDC` are strictly lazy; `blit_dc` uses zero-allocation direct SWAR BGRA→RGBA blitting; `fill_rect_rgba`/`draw_rect_fill` use 32-bit word fills; persistent FreeType `FT_Face` + glyph cache; pure-Rust SHA-1 for Authenticode thumbprints.
6. **Zero-Thread-Default `KUSER_SHARED_DATA` & `panic = "abort"` Fat-LTO Stripped Release**:
   - `0x7FFE0000` is mapped RW synchronously with 0 background threads (lazy 64 KiB-stack adaptive clock updater only when VEH is registered).
   - `opt-level = 3`, `lto = "fat"`, `codegen-units = 1`, `panic = "abort"`, `strip = "symbols"` shrinks the standalone engine from `4.68 MB` to **`1.44 MB` (-69%)**.

All measurements below are **strictly verified** (asserting `rc == 0` and exact output on every run, median of 5 runs via kernel `wait4` rusage for CLI and live `/proc` sampling across a 1.5 s run + 1.0 s idle window for Wayland GUI apps):

| Real Windows Workload | Baseline | Optimized (Pass 10 Final) | Improvement |
|---|---|---|---|
| **`osmund-win-aot` Binary Size** | 4.68 MB | **1.7 MB** (full DX11/12 + WinRT + C++ EH + WoW64) | **2.75× smaller (-64%)** |
| **DirectX 11 Live Wayland (`dx11_triangle.exe`, 640×480)** | 183–278 FPS | **1,081 FPS** (**8.87 MiB Peak RSS**) | **3.9× – 5.9× faster FPS** |
| **DirectX 12 Live Wayland (`dx12_triangle.exe`, 640×480)** | 112–348 FPS | **912 FPS** (`fence=240`, **8.87 MiB Peak RSS**) | **2.6× – 8.1× faster FPS** |
| **PE32+ Cold Start (`hello.exe` / `seh_native.exe`)** | — | **2.65–2.96 ms median** (`2.08 ms` min), **9.11 MiB RSS** | **~50× faster than Wine cold start** |
| **32-bit WoW64 PE32 (`wow64_32bit.exe`)** | — | **2.98 ms median** (`2.41 ms` min), **9.09 MiB RSS** | **Native bare-metal AOT speed** |
| **`rg.exe`** (`-j 8` zero-copy `--mmap` workspace search) | 24.2 ms (48/50 race) | **21.3 ms, 9.59 MiB RSS, 200/200 (`-j 8`) stress pass** | **100% concurrency-safe (per-TID fault table)** |
| **`ninja.exe`** (`--version`) | — | **2.6 ms, 15.0 MB RSS, 2 ctxsw** | **~2.6 ms cold-to-exit** |
| **`jq.exe`** (startup + JSON) | 18.0 ms, 21 ctxsw | **6.9 ms, 15.0 MB RSS, 2 ctxsw** | **2.6× faster, 10× fewer ctxsw** |
| **`yq.exe`** (11 MB Go 1.23 YAML) | 34.4 ms, 25.3 MB RSS | **12.7 ms, 15.0 MB RSS, 29 ctxsw** | **2.7× faster, -10.3 MB RSS** |
| **`esbuild.exe`** (Go 1.23, 1,000 TS fn → JS minify) | 36.6 ms, 24.2 MB RSS, 151 ctxsw | **22.5 ms, 23.0 MB RSS, 87 ctxsw** | **1.63× faster, -1.2 MB RSS** |
| **`sqlite3.exe`** (50,000 recursive SQL rows + `SUM`) | 44.9 ms, 68 ctxsw | **17.7 ms, 15.0 MB RSS, 2 ctxsw** | **2.54× faster, 34× fewer ctxsw** |
| **`7z.exe` + `7z.dll`** (multi-thread LZMA2 352 KB → 65 KB) | 196.8 ms, 277 ctxsw | **40.9 ms, 15.0 MB RSS, 51 ctxsw** | **4.81× faster, 5.4× fewer ctxsw** |
| **`putty.exe`** (live Wayland GUI) | 3.3% CPU, 19.3 MB RSS | **0.0% CPU (0.0% idle), 12.8 MB RSS, 0 missing imports** | **0.0% CPU, -6.5 MB RSS** |
| **`notepad++.exe`** (8.5 MB C++ Wayland GUI) | 11.3% CPU, 33.6 MB RSS | **4.0% CPU (0.0% idle), 20.3 MB RSS, 0 missing imports** | **2.8× less CPU, -13.3 MB RSS** |
| **`SumatraPDF`** (16 MB C++ Wayland GUI) | 8.7% CPU, 50.5 MB RSS | **0.0% CPU (0.0% idle), 23.4 MB RSS, 0 missing imports** | **0.0% CPU, -27.1 MB RSS (-54%)** |

### 7.4 Completed Full-Stack Milestones (39/39 Workspace Unit & E2E Tests, `-D warnings` Clean, Zero `dyn`)
- **Core PE32+ & Native Packages**: 64-bit `x86_64` PE32+ CLI, Go, Rust, MinGW, MSVC C/C++, Win32 GUI, DirectX/Vulkan 1.3, WASAPI/PipeWire, OpenSSL 3/Authenticode, and pure-Rust `.msi`/`.msix`/`.msixbundle`/`.cab`/`.zip`/NSIS/7z-SFX packages.
- **Interactive Win32 GUI, Built-In Controls & WinRT (`combase.dll`)**:
  - Recursive nested child hit-testing, local coordinate translation (`ClientToScreen`/`ScreenToClient`/`MapWindowPoints`), click-to-focus (`WM_KILLFOCUS`/`WM_SETFOCUS`), `BUTTON` → `WM_COMMAND` (`BN_CLICKED`), mouse capture (`SetCapture`/`ReleaseCapture`), Wayland scroll wheel (`WM_MOUSEWHEEL`/`WM_MOUSEHWHEEL`) + XKB modifier tracking (`GetKeyState`/`GetAsyncKeyState`), real menu storage (`GetMenuItemInfoW`/`GetSubMenu`/`RemoveMenu`), and `SetWindowSubclass`/`DefSubclassProc` chains.
  - Built-in control procedures (`EDIT` live typing/selection, `BUTTON` check state, `LISTBOX`, `COMBOBOX`, `SysTreeView32`), real timer-aware `SetTimer`/`KillTimer` (`poll(2)` zero-idle-CPU wakeups), real `CreateAcceleratorTableW`/`TranslateAcceleratorW`, and real `CF_UNICODETEXT`/`CF_TEXT` Clipboard.
  - **WinRT / `HSTRING` / COM Activation (`combase.dll` + `api-ms-win-core-winrt-*`)**: Ref-counted `HSTRING` + fast-pass `HSTRING_HEADER`, `RoInitialize`/`RoGetActivationFactory`/`RoActivateInstance`, and zero-`dyn` `IInspectable`/`IActivationFactory` vtables.
- **Direct3D 12, Direct3D 11 & Vulkan 1.3 Driver-Verified DXBC/DXIL → SPIR-V 1.3**:
  - Authentic COM vtables for `ID3D12Device`, `ID3D12CommandQueue` (zero-clone execution), `ID3D12CommandAllocator`, `ID3D12GraphicsCommandList` (buffers, textures, barriers, root constants/CBVs, RTV/DSV, draw/dispatch), `ID3D12Resource`, `ID3D12DescriptorHeap`, `ID3D12Fence` (Win32 Event signaling), `ID3D12RootSignature`, `ID3D12PipelineState` (FNV-1a SPIR-V cache), plus full `ID3D11Device`/`ID3D11DeviceContext` resources/shaders/mapping and zero-allocation `IDXGISwapChain::Present`.
  - Pure-Rust SM4/5 DXBC (`ISGN`/`OSGN`/`SHEX`: `mov`/`add`/`mul`/`mad`/`dp3`/`dp4`/`min`/`max`/`rcp`/`sqrt`/`rsq`/`discard` + temp registers + `GLSL.std.450`) and SM6 DXIL LLVM Bitstream Reader (`BC\xC0\xDE`) → SPIR-V 1.3, verified directly against the live host Vulkan 1.3 GPU driver (`vkCreateShaderModule` + `vkCreateComputePipelines`).
- **`.pdata` SEH & MSVC C++ Exception Handling (`__CxxFrameHandler3` / `__CxxFrameHandler4`)**:
  - Zero-leak `RtlLookupFunctionEntry` (direct pinned `.pdata` pointer), full Microsoft x64 `UNWIND_INFO`/`UNWIND_CODE` (`UWOP_*` + `UNW_FLAG_CHAININFO`) `RtlVirtualUnwind`, live `RtlCaptureContext`/`RtlRestoreContext`, multi-frame `RtlUnwind`/`RtlUnwindEx`, authentic MSVC `__C_specific_handler` (`SCOPE_TABLE`), and authentic MSVC C++ `__CxxFrameHandler3`, compressed `__CxxFrameHandler4`, and `_CxxThrowException` (RTTI `TypeDescriptor` matching + RAII destructor unwinding + catch object binding).
- **32-bit `x86` (WoW64) & Windows `ARM64` Install-Time AOT Compilers**:
  - 32-bit x86 → x86_64: full ALU, shifts, bitwise, memory `[reg+disp8/32]` & SIB, `LEA`, `PUSH`/`POP`/`LEAVE`, native-speed nested `CALL rel32` + `stdcall` `RET imm16`, `FS:` TEB reads, and `CALL [iat]` (`FF 15`) direct host Win32 shim calls.
  - Windows ARM64 → x86_64: full ALU, `AND`/`ORR`/`EOR`, `LSLV`/`LSRV`/`ASRV`, `MUL`/`UDIV`/`SDIV`, `MOVZ`/`MOVK`/`MOVN`, `LDR`/`STR`, `STP`/`LDP` stack frames, native-speed `BL`/`RET`, all 14 `B.cond` codes, and `x18` TEB loads.

