//! Universal Host OS Platform Adapter & Delegate Layer for `obuntu-mac-aot`.
//!
//! Separates the host-OS-independent Apple ABI & AOT core from native OS backends
//! (Linux/Obuntu/Hyprland/Wayland and Windows/Win32/DirectComposition/Vulkan/WASAPI/CNG/WebView2)
//! behind 8 narrow, zero-third-party-crate delegate traits.

pub mod abi_core_bridge;
pub mod audio;
pub mod desktop;
pub mod exec;
pub mod gpu;
pub mod media;
pub mod os;
pub mod registry;
pub mod security;
pub mod spec;
pub mod window;

#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(target_os = "windows")]
pub mod windows;

pub use abi_core_bridge::{
    from_flea_request, path_to_file_uri, surface_material_for_vibrancy, to_flea_request,
    window_surface_options, MacAotSandbox,
};
pub use osmund_abi_core;
pub use audio::{
    AudioDeviceDesc, AudioDirection, AudioRenderCallback, AudioStream, AudioStreamConfig,
    AudioTransport, HostAudio,
};
pub use desktop::{
    FileDialogDesc, HostDesktop, HostWeb, HostWebView, NotificationDesc, NowPlayingInfo,
    PlaybackState, TrayItemDesc, WebViewCapabilities, WebViewConfig,
};
pub use exec::{
    AltStackGuard, FaultAction, FaultHandler, FaultInfo, FileMapping, HostAbi, HostExec, LibHandle,
    MemProt,
};
pub use gpu::{
    HostGpu, HostGpuAdapter, HostSurface, SharedHandle, SharedSurfaceBuffer, VulkanSurfaceDesc,
};
pub use media::{
    DecodedVideoFrame, HardwareVideoDecoder, HostMedia, MediaCapabilities, VideoCodec,
    VideoDecoderConfig,
};
pub use os::{
    EventPoller, FsEvent, FsEventKind, FsWatcher, HostOs, HostSystemInfo, IpcChannel, PollEvent,
    PollInterest, PowerStatus, ProcessMemoryStats, SignalEvent, ThermalState,
};
pub use registry::{platform, register_platform, try_platform, Platform};
pub use security::{HashAlg, HostSecurity, KeychainItem, KeychainQuery, SecuritySessionInfo};
pub use window::{
    CursorShape, HostDisplay, HostWindow, ImeRect, KeyModifiers, MouseButton, NativeWindowHandle,
    WindowDesc, WindowEvent, WindowHandle,
};
