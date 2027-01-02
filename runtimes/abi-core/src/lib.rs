#![forbid(unsafe_code)]
//! `osmund-abi-core`: ZERO-COST compile-time contract ONLY (zero `dyn`, zero vtables,
//! zero heap allocations on hot paths, zero runtime wrapper overhead).
//!
//! `mac-aot` and `win-aot` call Vulkan/Wayland/PipeWire/Win32/DX12 directly via static
//! monomorphised associated types (`#[inline(always)]`) so LLVM emits identical machine
//! code to hand-written OS calls.

pub mod damage;
pub mod flea;
pub mod headless;
pub mod loader;

use osmund_core::{redact_pii, GlassSpec, OsKind, OSMUND_LIQUID_GLASS_DARK, OSMUND_LIQUID_GLASS_LIGHT};

pub use damage::{BackdropBlurSpec, BlurAlgorithm, DamageRect, DamageRegion, MAX_DAMAGE_RECTS};
pub use flea::{
    request_validated_file_dialog, FileDialogMode, FileDialogRequest, FileDialogResponse,
    FileFilter, FleaDialogBackend,
};
pub use headless::{
    present_and_verify_headless, BgraImage, HeadlessFrameVerification, HeadlessReadbackBackend,
    ImageDiffReport, MotionEasing, MotionSpec, SceneSnapshot, SceneSnapshotBackend, SemanticBounds,
    SemanticNodeSnapshot, SemanticRole, MOTION_FAST, MOTION_NORMAL, MOTION_PULSE, MOTION_SLOW,
};
pub use loader::{
    detect_binary_format, AppPackageKind, BinaryLoaderBackend, GuestArch, HostPlatform,
    LoadedImageSummary, SandboxBackend, SandboxProfile, SegmentMapping,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GuestBinaryFormat {
    MachO,
    Pe32Plus,
    Elf64,
    Dex,
}

/// Strict W^X memory protection flags (deliberately excludes `ReadWriteExec`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MemProt {
    None,
    Read,
    ReadWrite,
    ReadExec,
}

impl MemProt {
    #[inline(always)]
    pub const fn is_writable(self) -> bool {
        matches!(self, MemProt::ReadWrite)
    }

    #[inline(always)]
    pub const fn is_executable(self) -> bool {
        matches!(self, MemProt::ReadExec)
    }

    /// Always `true` by type construction: no W+X combination is representable.
    #[inline(always)]
    pub const fn is_wx_compliant(self) -> bool {
        !(self.is_writable() && self.is_executable())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GraphicsApi {
    Vulkan13,
    Direct3D12,
    Metal,
    SoftwareFallback,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PixelFormat {
    Bgra8UnormSrgb,
    Rgba8UnormSrgb,
    Rgba16Float,
}

impl PixelFormat {
    #[inline(always)]
    pub const fn bytes_per_pixel(self) -> usize {
        match self {
            PixelFormat::Bgra8UnormSrgb | PixelFormat::Rgba8UnormSrgb => 4,
            PixelFormat::Rgba16Float => 8,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SurfaceSpec {
    pub width: u32,
    pub height: u32,
    pub hidpi_scale_milli: u32,
}

impl SurfaceSpec {
    #[inline(always)]
    pub const fn is_valid(self) -> bool {
        self.width > 0 && self.height > 0 && self.hidpi_scale_milli > 0
    }

    /// Computes exact framebuffer byte size using overflow-checked arithmetic.
    #[inline(always)]
    pub const fn framebuffer_bytes(self, format: PixelFormat) -> Option<usize> {
        if !self.is_valid() {
            return None;
        }
        let Some(pixels) = (self.width as usize).checked_mul(self.height as usize) else {
            return None;
        };
        pixels.checked_mul(format.bytes_per_pixel())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AudioFormat {
    F32Le,
    I16Le,
}

impl AudioFormat {
    #[inline(always)]
    pub const fn bytes_per_sample(self) -> usize {
        match self {
            AudioFormat::F32Le => 4,
            AudioFormat::I16Le => 2,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AudioStreamSpec {
    pub sample_rate_hz: u32,
    pub channels: u16,
    pub format: AudioFormat,
    pub buffer_frames: u32,
}

impl AudioStreamSpec {
    #[inline(always)]
    pub const fn is_valid(self) -> bool {
        self.sample_rate_hz >= 8_000
            && self.sample_rate_hz <= 384_000
            && self.channels >= 1
            && self.channels <= 8
            && self.buffer_frames >= 32
    }

    #[inline(always)]
    pub const fn frame_bytes(self) -> usize {
        (self.channels as usize) * self.format.bytes_per_sample()
    }

    #[inline(always)]
    pub const fn buffer_bytes(self) -> Option<usize> {
        if !self.is_valid() {
            return None;
        }
        (self.buffer_frames as usize).checked_mul(self.frame_bytes())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KeyState {
    Pressed,
    Released,
    Repeat,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PointerButton {
    Left,
    Right,
    Middle,
    Back,
    Forward,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TouchPhase {
    Began,
    Moved,
    Ended,
    Cancelled,
}

/// Sub-pixel multi-touch event shared across `osmund-mobile`, `mac-aot`, and `win-aot`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TouchEvent {
    pub pointer_id: u16,
    pub phase: TouchPhase,
    pub x_milli: i32,
    pub y_milli: i32,
    pub pressure_milli: u16,
}

/// Zero-allocation `Copy` input event delivered by OS window backends to guest AOT runtimes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InputEvent {
    Key { scancode: u32, state: KeyState },
    PointerMove { x_px: i32, y_px: i32 },
    PointerButton { button: PointerButton, pressed: bool },
    Scroll { dx_milli: i32, dy_milli: i32 },
    Touch(TouchEvent),
    Resize { width: u32, height: u32 },
    CloseRequested,
}

/// Native window backdrop material requested by `mac-aot` (NSVisualEffectView / Liquid Glass),
/// `win-aot` (DWM Acrylic / Mica / Liquid Glass), `osmund-shell`, `osmund-wm`, and `osmund-mobile`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SurfaceMaterial {
    Solid,
    LiquidGlass { radius_px: u16, dark: bool },
    /// Unified MorphGlass liquid-fusion shell (frosted Dual-Kawase glass rim + metaball bridge).
    MorphGlass {
        radius_px: u16,
        metaball_tension_milli: u16,
        dark: bool,
    },
}

impl SurfaceMaterial {
    /// Builds a `LiquidGlass` material directly from a canonical `osmund_core::GlassSpec`.
    #[inline(always)]
    pub const fn liquid_glass_from_spec(glass: &GlassSpec, dark: bool) -> Self {
        Self::LiquidGlass {
            radius_px: glass.radius,
            dark,
        }
    }

    /// Builds a `MorphGlass` material directly from a canonical `osmund_core::GlassSpec`.
    #[inline(always)]
    pub const fn morph_glass_from_spec(
        glass: &GlassSpec,
        metaball_tension_milli: u16,
        dark: bool,
    ) -> Self {
        Self::MorphGlass {
            radius_px: glass.radius,
            metaball_tension_milli,
            dark,
        }
    }

    /// Returns the canonical Dual-Kawase backdrop blur contract for Liquid Glass / MorphGlass
    /// surfaces, or `None` for solid surfaces (zero blur GPU cost).
    #[inline]
    pub fn backdrop_blur(self) -> Option<BackdropBlurSpec> {
        match self {
            Self::Solid => None,
            Self::LiquidGlass { dark: true, .. } | Self::MorphGlass { dark: true, .. } => {
                Some(BackdropBlurSpec::from_glass_spec(&OSMUND_LIQUID_GLASS_DARK))
            }
            Self::LiquidGlass { dark: false, .. } | Self::MorphGlass { dark: false, .. } => {
                Some(BackdropBlurSpec::from_glass_spec(&OSMUND_LIQUID_GLASS_LIGHT))
            }
        }
    }
}

/// Native window chrome hint for unified desktop/mobile presentation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WindowChromeStyle {
    Standard,
    UnifiedTitlebar,
    Borderless,
}

/// Extended surface creation options for native AOT apps and sandboxed shells.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct WindowSurfaceOptions {
    pub spec: SurfaceSpec,
    pub material: SurfaceMaterial,
    pub chrome: WindowChromeStyle,
}

impl WindowSurfaceOptions {
    #[inline(always)]
    pub const fn is_valid(self) -> bool {
        let radius_ok = match self.material {
            SurfaceMaterial::Solid => true,
            SurfaceMaterial::LiquidGlass { radius_px, .. } => radius_px <= 48,
            SurfaceMaterial::MorphGlass {
                radius_px,
                metaball_tension_milli,
                ..
            } => radius_px <= 48 && metaball_tension_milli >= 100 && metaball_tension_milli <= 1000,
        };
        self.spec.is_valid() && radius_ok
    }
}

/// Frame presentation metadata for zero-copy swapchain / Wayland surface commits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FramePresentation {
    pub frame_id: u64,
    pub pts_nanos: u64,
    pub vsync_interval_nanos: u32,
    pub dirty_rects: u16,
}

/// Zero-trust guest app sandbox policy shared by `mac-aot`, `win-aot`, and `osmund-mobile`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AppSandboxPolicy {
    pub enforce_wx_memory: bool,
    pub zero_telemetry: bool,
    pub allow_network_lan_only: bool,
    pub allow_clipboard_read: bool,
    pub allow_camera: bool,
    pub allow_microphone: bool,
}

impl AppSandboxPolicy {
    #[inline(always)]
    pub const fn strict_default() -> Self {
        Self {
            enforce_wx_memory: true,
            zero_telemetry: true,
            allow_network_lan_only: true,
            allow_clipboard_read: false,
            allow_camera: false,
            allow_microphone: false,
        }
    }

    #[inline(always)]
    pub const fn is_ce_plus_compliant(self) -> bool {
        self.enforce_wx_memory && self.zero_telemetry
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct HostCapabilities {
    pub graphics_api: GraphicsApi,
    pub supports_hidpi: bool,
    pub supports_wx_jit: bool,
    pub supports_low_latency_audio: bool,
}

pub trait SurfaceBackend {
    fn backend_name(&self) -> &'static str;
    fn create_surface(&self, title: &str, spec: SurfaceSpec) -> Result<u64, String>;
    fn destroy_surface(&self, handle: u64) -> Result<(), String>;
}

/// Zero-`dyn` swapchain / compositor frame presenter implemented statically per host OS.
pub trait PresentationBackend {
    fn present_frame(&mut self, handle: u64, frame: FramePresentation) -> Result<(), String>;

    /// Presents a frame with up to 8 partial-damage rects for Dual-Kawase backdrop blur
    /// and lock-free atlas updates (`osmund-wm`, `osmund-shell`, Flea).
    #[inline]
    fn present_damaged(
        &mut self,
        handle: u64,
        frame: FramePresentation,
        _damage: DamageRegion,
    ) -> Result<(), String> {
        self.present_frame(handle, frame)
    }
}

/// Zero-`dyn` host clipboard bridge for guest AOT apps.
pub trait ClipboardBackend {
    fn read_text(&self) -> Result<String, String>;
    fn write_text(&self, text: &str) -> Result<(), String>;
}

/// Reads clipboard text with mandatory `osmund-core` PII/secret redaction for sandboxed callers.
#[inline]
pub fn read_redacted_clipboard<C: ClipboardBackend>(clipboard: &C) -> Result<String, String> {
    clipboard.read_text().map(|raw| redact_pii(&raw))
}

pub trait AudioBackend {
    fn backend_name(&self) -> &'static str;
    fn sample_rate_hz(&self) -> u32;
}

/// Zero-`dyn` PCM audio stream transport for guest apps across PipeWire, WASAPI, and Mobile audio.
pub trait AudioStreamBackend {
    fn open_stream(&mut self, spec: AudioStreamSpec) -> Result<u64, String>;
    fn write_pcm_frames(&mut self, stream: u64, pcm_bytes: &[u8]) -> Result<usize, String>;
    fn close_stream(&mut self, stream: u64) -> Result<(), String>;
}

/// Host windowing system targeted by the shared Vulkan/surface bridge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WindowSystemKind {
    Wayland,
    Win32,
    MobileWayland,
    Headless,
}

/// Zero-`dyn` graphics surface bridge connecting Wayland/Win32/Mobile windows to Vulkan swapchains.
pub trait VulkanSurfaceBridge {
    fn window_system(&self) -> WindowSystemKind;
    fn create_vulkan_surface_handle(
        &self,
        window_handle: u64,
        spec: SurfaceSpec,
    ) -> Result<u64, String>;
    fn destroy_vulkan_surface_handle(&self, vk_surface_handle: u64) -> Result<(), String>;
}

/// Zero-`dyn` soft-keyboard controller for touch-first `.apk` and `.ipa` apps on Mobile and desktop.
pub trait SoftKeyboardBackend {
    fn show_keyboard(&mut self, surface_handle: u64) -> Result<(), String>;
    fn hide_keyboard(&mut self) -> Result<(), String>;
}

/// Zero-allocation input event source implemented statically per host OS.
pub trait InputBackend {
    fn poll_event(&mut self) -> Option<InputEvent>;
}

/// Monotonic high-resolution clock implemented statically per host OS.
pub trait ClockBackend {
    fn monotonic_nanos(&self) -> u64;
}

/// Zero-cost static host adapter (associated types -> full monomorphisation & LLVM inlining).
pub trait RuntimeHostAdapter {
    type Surface: SurfaceBackend;
    type Audio: AudioBackend;

    const HOST_OS: OsKind;

    fn supports_format(fmt: GuestBinaryFormat) -> bool;
    fn surface(&self) -> &Self::Surface;
    fn audio(&self) -> &Self::Audio;
}

/// Zero-`dyn` helper that validates `spec` and creates a surface via static dispatch.
#[inline(always)]
pub fn create_validated_surface<H: RuntimeHostAdapter>(
    host: &H,
    title: &str,
    spec: SurfaceSpec,
) -> Result<u64, String> {
    if !spec.is_valid() {
        return Err("invalid surface spec: dimensions and hidpi scale must be non-zero".into());
    }
    host.surface().create_surface(title, spec)
}

/// Drains up to `max_events` pending input events via zero-`dyn` static dispatch.
#[inline]
pub fn drain_input_events<I: InputBackend, F: FnMut(InputEvent)>(
    input: &mut I,
    max_events: usize,
    mut on_event: F,
) -> usize {
    let mut count = 0;
    while count < max_events {
        let Some(ev) = input.poll_event() else {
            break;
        };
        on_event(ev);
        count += 1;
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    struct MockSurface {
        next_handle: Cell<u64>,
        destroyed: Cell<u64>,
    }
    impl SurfaceBackend for MockSurface {
        fn backend_name(&self) -> &'static str {
            "wayland-vulkan"
        }
        fn create_surface(&self, _title: &str, _spec: SurfaceSpec) -> Result<u64, String> {
            let h = self.next_handle.get();
            self.next_handle.set(h + 1);
            Ok(h)
        }
        fn destroy_surface(&self, handle: u64) -> Result<(), String> {
            self.destroyed.set(handle);
            Ok(())
        }
    }

    struct MockAudio;
    impl AudioBackend for MockAudio {
        fn backend_name(&self) -> &'static str {
            "pipewire"
        }
        fn sample_rate_hz(&self) -> u32 {
            48_000
        }
    }

    struct LinuxHost {
        surface: MockSurface,
        audio: MockAudio,
    }
    impl RuntimeHostAdapter for LinuxHost {
        type Surface = MockSurface;
        type Audio = MockAudio;
        const HOST_OS: OsKind = OsKind::Linux;

        fn supports_format(fmt: GuestBinaryFormat) -> bool {
            matches!(fmt, GuestBinaryFormat::MachO | GuestBinaryFormat::Pe32Plus)
        }
        fn surface(&self) -> &Self::Surface {
            &self.surface
        }
        fn audio(&self) -> &Self::Audio {
            &self.audio
        }
    }

    #[test]
    fn guest_formats_and_wx_memory_protections_hold() {
        assert_ne!(GuestBinaryFormat::MachO, GuestBinaryFormat::Pe32Plus);
        assert_ne!(GuestBinaryFormat::Pe32Plus, GuestBinaryFormat::Elf64);

        for prot in [
            MemProt::None,
            MemProt::Read,
            MemProt::ReadWrite,
            MemProt::ReadExec,
        ] {
            assert!(prot.is_wx_compliant());
        }
        assert!(MemProt::ReadWrite.is_writable() && !MemProt::ReadWrite.is_executable());
        assert!(MemProt::ReadExec.is_executable() && !MemProt::ReadExec.is_writable());
    }

    #[test]
    fn surface_and_audio_specs_validate_and_compute_checked_sizes() {
        let hd = SurfaceSpec {
            width: 1920,
            height: 1080,
            hidpi_scale_milli: 1000,
        };
        assert_eq!(
            hd.framebuffer_bytes(PixelFormat::Bgra8UnormSrgb),
            Some(1920 * 1080 * 4)
        );
        assert_eq!(
            hd.framebuffer_bytes(PixelFormat::Rgba16Float),
            Some(1920 * 1080 * 8)
        );

        let zero = SurfaceSpec {
            width: 0,
            height: 1080,
            hidpi_scale_milli: 1000,
        };
        assert_eq!(zero.framebuffer_bytes(PixelFormat::Rgba8UnormSrgb), None);

        let audio = AudioStreamSpec {
            sample_rate_hz: 48_000,
            channels: 2,
            format: AudioFormat::F32Le,
            buffer_frames: 256,
        };
        assert!(audio.is_valid());
        assert_eq!(audio.frame_bytes(), 8);
        assert_eq!(audio.buffer_bytes(), Some(2048));

        let invalid_audio = AudioStreamSpec {
            sample_rate_hz: 0,
            channels: 2,
            format: AudioFormat::I16Le,
            buffer_frames: 256,
        };
        assert_eq!(invalid_audio.buffer_bytes(), None);
    }

    #[test]
    fn static_host_adapter_and_input_drain_work_without_dyn() {
        let host = LinuxHost {
            surface: MockSurface {
                next_handle: Cell::new(1),
                destroyed: Cell::new(0),
            },
            audio: MockAudio,
        };
        assert_eq!(LinuxHost::HOST_OS, OsKind::Linux);
        assert!(LinuxHost::supports_format(GuestBinaryFormat::MachO));
        assert!(LinuxHost::supports_format(GuestBinaryFormat::Pe32Plus));
        assert!(!LinuxHost::supports_format(GuestBinaryFormat::Elf64));
        assert_eq!(host.audio().sample_rate_hz(), 48_000);

        let invalid = SurfaceSpec {
            width: 0,
            height: 720,
            hidpi_scale_milli: 1000,
        };
        assert!(create_validated_surface(&host, "bad", invalid).is_err());

        let valid = SurfaceSpec {
            width: 1280,
            height: 720,
            hidpi_scale_milli: 2000,
        };
        let handle = create_validated_surface(&host, "OSmund App", valid).unwrap();
        assert_eq!(handle, 1);
        host.surface().destroy_surface(handle).unwrap();
        assert_eq!(host.surface().destroyed.get(), 1);

        struct MockInput {
            queue: [InputEvent; 3],
            idx: usize,
        }
        impl InputBackend for MockInput {
            fn poll_event(&mut self) -> Option<InputEvent> {
                if self.idx < self.queue.len() {
                    let ev = self.queue[self.idx];
                    self.idx += 1;
                    Some(ev)
                } else {
                    None
                }
            }
        }

        let mut input = MockInput {
            queue: [
                InputEvent::PointerMove { x_px: 100, y_px: 200 },
                InputEvent::PointerButton {
                    button: PointerButton::Left,
                    pressed: true,
                },
                InputEvent::CloseRequested,
            ],
            idx: 0,
        };
        let mut seen = Vec::new();
        let drained = drain_input_events(&mut input, 8, |ev| seen.push(ev));
        assert_eq!(drained, 3);
        assert_eq!(seen.len(), 3);

        let caps = HostCapabilities {
            graphics_api: GraphicsApi::Vulkan13,
            supports_hidpi: true,
            supports_wx_jit: true,
            supports_low_latency_audio: true,
        };
        assert_eq!(caps.graphics_api, GraphicsApi::Vulkan13);

        let glass_opts = WindowSurfaceOptions {
            spec: valid,
            material: SurfaceMaterial::LiquidGlass {
                radius_px: 22,
                dark: true,
            },
            chrome: WindowChromeStyle::UnifiedTitlebar,
        };
        assert!(glass_opts.is_valid());
        assert!(AppSandboxPolicy::strict_default().is_ce_plus_compliant());

        struct MockClipboard;
        impl ClipboardBackend for MockClipboard {
            fn read_text(&self) -> Result<String, String> {
                Ok("Authorization: Bearer supersecret_token_123456".into())
            }
            fn write_text(&self, _text: &str) -> Result<(), String> {
                Ok(())
            }
        }
        let safe_clip = read_redacted_clipboard(&MockClipboard).unwrap();
        assert!(!safe_clip.contains("supersecret_token_123456"));
        assert!(safe_clip.contains("<REDACTED_SECRET>"));
    }
}
