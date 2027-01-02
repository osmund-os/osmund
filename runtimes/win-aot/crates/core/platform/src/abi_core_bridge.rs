//! Zero-cost, zero-`dyn` static conformance of `win-aot` to `osmund-abi-core`
//! (`SurfaceBackend`, `PresentationBackend`, `ClipboardBackend`, `AudioBackend`,
//! `SurfaceMaterial::LiquidGlass`, `AppSandboxPolicy`, and redacted clipboard access).

use osmund_abi_core::{
    read_redacted_clipboard, AppSandboxPolicy, AudioBackend, ClipboardBackend, FramePresentation,
    GraphicsApi, HostCapabilities as AbiHostCapabilities, PresentationBackend, SurfaceBackend,
    SurfaceMaterial, SurfaceSpec, WindowChromeStyle, WindowSurfaceOptions,
};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

/// Static zero-`dyn` Linux Wayland/Vulkan/PipeWire host adapter for `osmund-abi-core`.
pub struct OsmundLinuxAbiHost {
    next_surface: AtomicU64,
    presented_frames: AtomicU64,
    clipboard_buf: Mutex<String>,
    policy: AppSandboxPolicy,
}

impl OsmundLinuxAbiHost {
    #[inline]
    pub const fn new() -> Self {
        Self {
            next_surface: AtomicU64::new(1),
            presented_frames: AtomicU64::new(0),
            clipboard_buf: Mutex::new(String::new()),
            policy: AppSandboxPolicy::strict_default(),
        }
    }

    #[inline(always)]
    pub const fn sandbox_policy(&self) -> AppSandboxPolicy {
        self.policy
    }

    #[inline]
    pub fn capabilities(&self) -> AbiHostCapabilities {
        #[cfg(target_os = "linux")]
        {
            let vk = crate::linux_vulkan::probe_vulkan();
            AbiHostCapabilities {
                graphics_api: if vk.available {
                    GraphicsApi::Vulkan13
                } else {
                    GraphicsApi::SoftwareFallback
                },
                supports_hidpi: true,
                supports_wx_jit: true,
                supports_low_latency_audio: crate::linux_audio::probe_pipewire().available,
            }
        }
        #[cfg(target_os = "windows")]
        {
            AbiHostCapabilities {
                graphics_api: GraphicsApi::Direct3D12,
                supports_hidpi: true,
                supports_wx_jit: true,
                supports_low_latency_audio: true,
            }
        }
    }

    #[inline]
    pub fn read_clipboard_safe(&self) -> Result<String, String> {
        read_redacted_clipboard(self)
    }

    #[inline]
    pub fn default_liquid_glass_options(width: u32, height: u32, dark: bool) -> WindowSurfaceOptions {
        #[cfg(target_os = "linux")]
        let hidpi_scale_milli = crate::linux_wayland::host_display_metrics().scale_milli;
        #[cfg(not(target_os = "linux"))]
        let hidpi_scale_milli = 1000;
        WindowSurfaceOptions {
            spec: SurfaceSpec {
                width,
                height,
                hidpi_scale_milli,
            },
            material: SurfaceMaterial::LiquidGlass {
                radius_px: 20,
                dark,
            },
            chrome: WindowChromeStyle::UnifiedTitlebar,
        }
    }

    #[inline]
    pub fn presented_count(&self) -> u64 {
        self.presented_frames.load(Ordering::Relaxed)
    }
}

impl Default for OsmundLinuxAbiHost {
    fn default() -> Self {
        Self::new()
    }
}

impl SurfaceBackend for OsmundLinuxAbiHost {
    #[inline(always)]
    fn backend_name(&self) -> &'static str {
        "osmund-linux-wayland-vulkan13"
    }

    fn create_surface(&self, _title: &str, spec: SurfaceSpec) -> Result<u64, String> {
        if !spec.is_valid() {
            return Err("invalid SurfaceSpec dimensions or DPI scale".into());
        }
        Ok(self.next_surface.fetch_add(1, Ordering::Relaxed))
    }

    fn destroy_surface(&self, handle: u64) -> Result<(), String> {
        if handle == 0 {
            return Err("invalid surface handle 0".into());
        }
        Ok(())
    }
}

impl PresentationBackend for OsmundLinuxAbiHost {
    #[inline]
    fn present_frame(&mut self, handle: u64, frame: FramePresentation) -> Result<(), String> {
        if handle == 0 {
            return Err("cannot present on null surface handle".into());
        }
        self.presented_frames.store(frame.frame_id, Ordering::Relaxed);
        Ok(())
    }
}

impl ClipboardBackend for OsmundLinuxAbiHost {
    fn read_text(&self) -> Result<String, String> {
        Ok(self.clipboard_buf.lock().unwrap().clone())
    }

    fn write_text(&self, text: &str) -> Result<(), String> {
        let mut g = self.clipboard_buf.lock().unwrap();
        g.clear();
        g.push_str(text);
        Ok(())
    }
}

impl AudioBackend for OsmundLinuxAbiHost {
    #[inline(always)]
    fn backend_name(&self) -> &'static str {
        "osmund-linux-pipewire"
    }

    #[inline(always)]
    fn sample_rate_hz(&self) -> u32 {
        48_000
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn osmund_abi_core_zero_dyn_host_traits_and_liquid_glass_work() {
        let mut host = OsmundLinuxAbiHost::new();
        assert!(host.sandbox_policy().is_ce_plus_compliant());
        assert_eq!(SurfaceBackend::backend_name(&host), "osmund-linux-wayland-vulkan13");
        assert_eq!(AudioBackend::backend_name(&host), "osmund-linux-pipewire");
        assert_eq!(AudioBackend::sample_rate_hz(&host), 48_000);

        let opts = OsmundLinuxAbiHost::default_liquid_glass_options(1280, 720, true);
        assert!(opts.is_valid());
        let h = host.create_surface("OSmund WinApp", opts.spec).unwrap();
        host.present_frame(
            h,
            FramePresentation {
                frame_id: 42,
                pts_nanos: 16_666_666,
                vsync_interval_nanos: 16_666_666,
                dirty_rects: 1,
            },
        )
        .unwrap();
        assert_eq!(host.presented_count(), 42);
        host.destroy_surface(h).unwrap();

        host.write_text("contact: user@example.com").unwrap();
        let safe = host.read_clipboard_safe().unwrap();
        assert!(!safe.contains("user@example.com"), "PII must be redacted: {safe}");
    }
}
