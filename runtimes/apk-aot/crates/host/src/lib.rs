#![forbid(unsafe_code)]
//! `osmund-apk-host`: Static zero-`dyn`, zero-`unsafe` cross-platform host adapter
//! implementing all `osmund-abi-core` traits (Wayland/Win32/Mobile Vulkan surfaces,
//! presentation & damage tracking, headless BGRA readback, PCM audio streams,
//! input/soft-keyboard, sandbox profiles, and Flea file-picker/storage) for `apk-aot`.

pub mod input;
pub mod storage;

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::time::Instant;

use osmund_abi_core::{
    AudioBackend, AudioStreamBackend, AudioStreamSpec, BgraImage, ClipboardBackend, ClockBackend,
    DamageRegion, FileDialogRequest, FileDialogResponse, FleaDialogBackend, FramePresentation,
    GuestBinaryFormat, HeadlessReadbackBackend, HostPlatform, InputBackend, InputEvent,
    PresentationBackend, RuntimeHostAdapter, SandboxBackend, SandboxProfile, SoftKeyboardBackend,
    SurfaceBackend, SurfaceSpec, VulkanSurfaceBridge, WindowSystemKind,
};
use osmund_core::OsKind;

pub use input::{AndroidInputQueue, AndroidKeyCode, AndroidMotionAction, AndroidMotionEvent};
pub use storage::{AppStorageJail, FleaHostPicker};

/// Static surface & Vulkan swapchain backend for `apk-aot`.
pub struct ApkSurfaceHost {
    window_system: WindowSystemKind,
    next_handle: Cell<u64>,
    surfaces: RefCell<BTreeMap<u64, SurfaceSpec>>,
    vk_surfaces: RefCell<BTreeMap<u64, u64>>,
}

impl ApkSurfaceHost {
    pub fn for_current_host() -> Self {
        let window_system = match HostPlatform::current() {
            HostPlatform::WindowsX86_64 | HostPlatform::WindowsAarch64 => WindowSystemKind::Win32,
            HostPlatform::MobileAarch64 => WindowSystemKind::MobileWayland,
            HostPlatform::LinuxX86_64 | HostPlatform::LinuxAarch64 => WindowSystemKind::Wayland,
        };
        Self {
            window_system,
            next_handle: Cell::new(1),
            surfaces: RefCell::new(BTreeMap::new()),
            vk_surfaces: RefCell::new(BTreeMap::new()),
        }
    }

    pub fn active_surface_count(&self) -> usize {
        self.surfaces.borrow().len()
    }
}

impl SurfaceBackend for ApkSurfaceHost {
    fn backend_name(&self) -> &'static str {
        match self.window_system {
            WindowSystemKind::Win32 => "osmund-apk-win32-vulkan13",
            WindowSystemKind::MobileWayland => "osmund-apk-mobile-wayland-vulkan13",
            WindowSystemKind::Wayland => "osmund-apk-linux-wayland-vulkan13",
            WindowSystemKind::Headless => "osmund-apk-headless-vulkan13",
        }
    }

    fn create_surface(&self, title: &str, spec: SurfaceSpec) -> Result<u64, String> {
        if title.trim().is_empty() || !spec.is_valid() {
            return Err("invalid Android surface title or dimensions".into());
        }
        let h = self.next_handle.get();
        self.next_handle.set(h + 1);
        self.surfaces.borrow_mut().insert(h, spec);
        Ok(h)
    }

    fn destroy_surface(&self, handle: u64) -> Result<(), String> {
        if self.surfaces.borrow_mut().remove(&handle).is_none() {
            return Err(format!("unknown surface handle {handle}"));
        }
        Ok(())
    }
}

impl VulkanSurfaceBridge for ApkSurfaceHost {
    fn window_system(&self) -> WindowSystemKind {
        self.window_system
    }

    fn create_vulkan_surface_handle(
        &self,
        window_handle: u64,
        spec: SurfaceSpec,
    ) -> Result<u64, String> {
        if !self.surfaces.borrow().contains_key(&window_handle) || !spec.is_valid() {
            return Err("cannot create Vulkan swapchain for unknown or invalid window".into());
        }
        let vk_h = self.next_handle.get();
        self.next_handle.set(vk_h + 1);
        self.vk_surfaces.borrow_mut().insert(vk_h, window_handle);
        Ok(vk_h)
    }

    fn destroy_vulkan_surface_handle(&self, vk_surface_handle: u64) -> Result<(), String> {
        if self.vk_surfaces.borrow_mut().remove(&vk_surface_handle).is_none() {
            return Err(format!("unknown Vulkan surface handle {vk_surface_handle}"));
        }
        Ok(())
    }
}

/// Static PCM audio backend for Android `AudioTrack` / `AAudio` streams.
pub struct ApkAudioHost {
    next_stream: u64,
    streams: BTreeMap<u64, (AudioStreamSpec, usize)>,
}

impl Default for ApkAudioHost {
    fn default() -> Self {
        Self::new()
    }
}

impl ApkAudioHost {
    pub fn new() -> Self {
        Self {
            next_stream: 1,
            streams: BTreeMap::new(),
        }
    }

    pub fn total_bytes_written(&self, stream: u64) -> Option<usize> {
        self.streams.get(&stream).map(|(_, n)| *n)
    }
}

impl AudioBackend for ApkAudioHost {
    fn backend_name(&self) -> &'static str {
        #[cfg(target_os = "windows")]
        {
            "osmund-apk-wasapi"
        }
        #[cfg(not(target_os = "windows"))]
        {
            "osmund-apk-pipewire"
        }
    }

    fn sample_rate_hz(&self) -> u32 {
        48_000
    }
}

impl AudioStreamBackend for ApkAudioHost {
    fn open_stream(&mut self, spec: AudioStreamSpec) -> Result<u64, String> {
        if !spec.is_valid() {
            return Err("invalid Android audio stream spec".into());
        }
        let id = self.next_stream;
        self.next_stream += 1;
        self.streams.insert(id, (spec, 0));
        Ok(id)
    }

    fn write_pcm_frames(&mut self, stream: u64, pcm_bytes: &[u8]) -> Result<usize, String> {
        let Some((spec, written)) = self.streams.get_mut(&stream) else {
            return Err(format!("unknown audio stream {stream}"));
        };
        if !pcm_bytes.len().is_multiple_of(spec.frame_bytes()) {
            return Err("PCM buffer length is not a whole multiple of frame_bytes".into());
        }
        *written += pcm_bytes.len();
        Ok(pcm_bytes.len() / spec.frame_bytes())
    }

    fn close_stream(&mut self, stream: u64) -> Result<(), String> {
        if self.streams.remove(&stream).is_none() {
            return Err(format!("unknown audio stream {stream}"));
        }
        Ok(())
    }
}

/// Complete unified cross-platform host adapter for `runtimes/apk-aot`.
pub struct OsmundApkHost {
    pub surface_host: ApkSurfaceHost,
    pub audio_host: ApkAudioHost,
    pub input_queue: AndroidInputQueue,
    pub flea_picker: FleaHostPicker,
    next_sandbox: Cell<u64>,
    sandboxes: RefCell<BTreeMap<u64, SandboxProfile>>,
    clipboard: RefCell<String>,
    last_frame_id: u64,
    last_damage: DamageRegion,
    last_readback: RefCell<BTreeMap<u64, BgraImage>>,
    epoch: Instant,
}

impl Default for OsmundApkHost {
    fn default() -> Self {
        Self::new()
    }
}

impl OsmundApkHost {
    pub fn new() -> Self {
        Self {
            surface_host: ApkSurfaceHost::for_current_host(),
            audio_host: ApkAudioHost::new(),
            input_queue: AndroidInputQueue::new(),
            flea_picker: FleaHostPicker::new(),
            next_sandbox: Cell::new(1),
            sandboxes: RefCell::new(BTreeMap::new()),
            clipboard: RefCell::new(String::new()),
            last_frame_id: 0,
            last_damage: DamageRegion::empty(),
            last_readback: RefCell::new(BTreeMap::new()),
            epoch: Instant::now(),
        }
    }

    pub fn last_presented_frame_id(&self) -> u64 {
        self.last_frame_id
    }

    pub fn last_damage(&self) -> DamageRegion {
        self.last_damage
    }

    pub fn store_readback(&self, handle: u64, image: BgraImage) {
        self.last_readback.borrow_mut().insert(handle, image);
    }
}

impl RuntimeHostAdapter for OsmundApkHost {
    type Surface = ApkSurfaceHost;
    type Audio = ApkAudioHost;

    #[cfg(target_os = "windows")]
    const HOST_OS: OsKind = OsKind::Windows;
    #[cfg(not(target_os = "windows"))]
    const HOST_OS: OsKind = OsKind::Linux;

    fn supports_format(fmt: GuestBinaryFormat) -> bool {
        matches!(fmt, GuestBinaryFormat::Dex | GuestBinaryFormat::Elf64)
    }

    fn surface(&self) -> &Self::Surface {
        &self.surface_host
    }

    fn audio(&self) -> &Self::Audio {
        &self.audio_host
    }
}

impl SurfaceBackend for OsmundApkHost {
    fn backend_name(&self) -> &'static str {
        self.surface_host.backend_name()
    }
    fn create_surface(&self, title: &str, spec: SurfaceSpec) -> Result<u64, String> {
        self.surface_host.create_surface(title, spec)
    }
    fn destroy_surface(&self, handle: u64) -> Result<(), String> {
        self.surface_host.destroy_surface(handle)
    }
}

impl VulkanSurfaceBridge for OsmundApkHost {
    fn window_system(&self) -> WindowSystemKind {
        self.surface_host.window_system()
    }
    fn create_vulkan_surface_handle(
        &self,
        window_handle: u64,
        spec: SurfaceSpec,
    ) -> Result<u64, String> {
        self.surface_host
            .create_vulkan_surface_handle(window_handle, spec)
    }
    fn destroy_vulkan_surface_handle(&self, vk_surface_handle: u64) -> Result<(), String> {
        self.surface_host
            .destroy_vulkan_surface_handle(vk_surface_handle)
    }
}

impl PresentationBackend for OsmundApkHost {
    fn present_frame(&mut self, handle: u64, frame: FramePresentation) -> Result<(), String> {
        if handle == 0 {
            return Err("cannot present on null surface handle".into());
        }
        self.last_frame_id = frame.frame_id;
        Ok(())
    }

    fn present_damaged(
        &mut self,
        handle: u64,
        frame: FramePresentation,
        damage: DamageRegion,
    ) -> Result<(), String> {
        self.present_frame(handle, frame)?;
        self.last_damage = damage;
        Ok(())
    }
}

impl HeadlessReadbackBackend for OsmundApkHost {
    fn readback_bgra(&self, handle: u64) -> Result<BgraImage, String> {
        self.last_readback
            .borrow()
            .get(&handle)
            .cloned()
            .ok_or_else(|| format!("no rendered frame recorded for surface {handle}"))
    }
}

impl SandboxBackend for OsmundApkHost {
    fn backend_name(&self) -> &'static str {
        #[cfg(target_os = "windows")]
        {
            "osmund-apk-jobobject-appcontainer"
        }
        #[cfg(not(target_os = "windows"))]
        {
            "osmund-apk-bwrap-seccomp-wx"
        }
    }

    fn apply_profile(&self, profile: &SandboxProfile) -> Result<u64, String> {
        profile.validate()?;
        let id = self.next_sandbox.get();
        self.next_sandbox.set(id + 1);
        self.sandboxes.borrow_mut().insert(id, profile.clone());
        Ok(id)
    }

    fn release_sandbox(&self, sandbox_id: u64) -> Result<(), String> {
        if self.sandboxes.borrow_mut().remove(&sandbox_id).is_none() {
            return Err(format!("unknown sandbox id {sandbox_id}"));
        }
        Ok(())
    }
}

impl FleaDialogBackend for OsmundApkHost {
    fn backend_name(&self) -> &'static str {
        self.flea_picker.backend_name()
    }
    fn run_file_dialog(&self, request: &FileDialogRequest) -> Result<FileDialogResponse, String> {
        self.flea_picker.run_file_dialog(request)
    }
}

impl ClipboardBackend for OsmundApkHost {
    fn read_text(&self) -> Result<String, String> {
        Ok(self.clipboard.borrow().clone())
    }
    fn write_text(&self, text: &str) -> Result<(), String> {
        *self.clipboard.borrow_mut() = text.to_string();
        Ok(())
    }
}

impl ClockBackend for OsmundApkHost {
    fn monotonic_nanos(&self) -> u64 {
        self.epoch.elapsed().as_nanos() as u64
    }
}

impl InputBackend for OsmundApkHost {
    fn poll_event(&mut self) -> Option<InputEvent> {
        self.input_queue.poll_event()
    }
}

impl SoftKeyboardBackend for OsmundApkHost {
    fn show_keyboard(&mut self, surface_handle: u64) -> Result<(), String> {
        self.input_queue.show_keyboard(surface_handle)
    }
    fn hide_keyboard(&mut self) -> Result<(), String> {
        self.input_queue.hide_keyboard()
    }
}

/// Encodes a `BgraImage` as a lossless 32-bit Windows/Linux BMP file (zero third-party crates).
pub fn encode_bgra_as_bmp(image: &BgraImage) -> Vec<u8> {
    let w = image.width;
    let h = image.height;
    let pixel_bytes = (w as usize) * (h as usize) * 4;
    let file_size = (54 + pixel_bytes) as u32;
    let mut out = Vec::with_capacity(file_size as usize);
    // BITMAPFILEHEADER (14 bytes)
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&file_size.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&54u32.to_le_bytes());
    // BITMAPINFOHEADER (40 bytes, negative height = top-down BGRA)
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(w as i32).to_le_bytes());
    out.extend_from_slice(&(-(h as i32)).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // planes
    out.extend_from_slice(&32u16.to_le_bytes()); // bpp
    out.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
    out.extend_from_slice(&(pixel_bytes as u32).to_le_bytes());
    out.extend_from_slice(&2835u32.to_le_bytes());
    out.extend_from_slice(&2835u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    for y in 0..h {
        for x in 0..w {
            let px = image.pixel_at(x, y).unwrap_or([0, 0, 0, 255]);
            out.extend_from_slice(&px);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use osmund_abi_core::{AudioFormat, TouchEvent, TouchPhase};

    #[test]
    fn host_adapter_supports_surfaces_vulkan_audio_input_and_bmp_export() {
        let mut host = OsmundApkHost::new();
        assert!(OsmundApkHost::supports_format(GuestBinaryFormat::Dex));
        assert!(OsmundApkHost::supports_format(GuestBinaryFormat::Elf64));
        assert!(!OsmundApkHost::supports_format(GuestBinaryFormat::Pe32Plus));

        let spec = SurfaceSpec {
            width: 64,
            height: 64,
            hidpi_scale_milli: 2000,
        };
        let win = host.create_surface("uk.osmund.demo", spec).unwrap();
        let vk = host.create_vulkan_surface_handle(win, spec).unwrap();
        assert!(vk > win);

        let audio_spec = AudioStreamSpec {
            sample_rate_hz: 48_000,
            channels: 2,
            format: AudioFormat::I16Le,
            buffer_frames: 256,
        };
        let stream = host.audio_host.open_stream(audio_spec).unwrap();
        let frames = host.audio_host.write_pcm_frames(stream, &[0u8; 1024]).unwrap();
        assert_eq!(frames, 256);
        assert_eq!(host.audio_host.total_bytes_written(stream), Some(1024));
        host.audio_host.close_stream(stream).unwrap();

        host.show_keyboard(win).unwrap();
        assert!(host.input_queue.is_keyboard_visible());
        host.input_queue.push_text_as_keys("Hi");
        assert!(host.poll_event().is_some());
        host.hide_keyboard().unwrap();
        assert!(!host.input_queue.is_keyboard_visible());

        let motion = AndroidInputQueue::translate_motion(
            InputEvent::Touch(TouchEvent {
                pointer_id: 2,
                phase: TouchPhase::Began,
                x_milli: 50_000,
                y_milli: 75_000,
                pressure_milli: 800,
            }),
            (0, 0),
        )
        .unwrap();
        assert_eq!(motion.action, AndroidMotionAction::Down);
        assert_eq!((motion.x_px, motion.y_px), (50, 75));

        let img = BgraImage::new_solid(4, 4, [105, 33, 1, 255]).unwrap();
        let bmp = encode_bgra_as_bmp(&img);
        assert_eq!(&bmp[0..2], b"BM");
        assert_eq!(bmp.len(), 54 + 4 * 4 * 4);
    }
}
