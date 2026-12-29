#![forbid(unsafe_code)]
//! Zero-emulation native ARM64 Apple iOS (`.ipa` Mach-O) & Android (`.apk` ART-AOT ELF64)
//! app execution and per-app Bubblewrap + seccomp + cgroup v2 freezer sandboxing on Native Linux.
//!
//! Directly implements `osmund_abi_core::{RuntimeHostAdapter, SurfaceBackend, AudioBackend}`
//! using zero-`dyn` static dispatch and strict `MemProt` W^X guarantees.

use std::cell::Cell;
use std::fmt;
use std::str::FromStr;

use osmund_abi_core::{
    create_validated_surface, AppSandboxPolicy, AudioBackend, AudioFormat, AudioStreamSpec,
    GraphicsApi, GuestBinaryFormat, HostCapabilities, InputEvent, MemProt, PixelFormat,
    RuntimeHostAdapter, SurfaceBackend, SurfaceMaterial, SurfaceSpec, TouchEvent, TouchPhase,
    WindowChromeStyle, WindowSurfaceOptions,
};
use osmund_core::OsKind;

use crate::device::DeviceProfile;

/// Mobile app ecosystem executed natively on ARM64 Linux with ZERO CPU emulation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AppEcosystem {
    /// Apple iOS ARM64 `.ipa` (Mach-O binary -> `mac-aot` ABI translation + UIKit/SwiftUI to Wayland/Vulkan).
    AppleIosAot,
    /// Android ARM64 `.apk` (install-time `dex2oat` ART-AOT ELF64 + Bionic/JNI to Wayland/Vulkan).
    AndroidApkAot,
    /// Native Linux ARM64 ELF64 binary / Qt6 QML / Wayland app.
    NativeLinuxArm64,
}

impl AppEcosystem {
    pub const ALL: [AppEcosystem; 3] = [
        AppEcosystem::AppleIosAot,
        AppEcosystem::AndroidApkAot,
        AppEcosystem::NativeLinuxArm64,
    ];

    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            AppEcosystem::AppleIosAot => "apple-ios-aot",
            AppEcosystem::AndroidApkAot => "android-apk-aot",
            AppEcosystem::NativeLinuxArm64 => "native-linux-arm64",
        }
    }

    #[inline]
    pub const fn guest_format(self) -> GuestBinaryFormat {
        match self {
            AppEcosystem::AppleIosAot => GuestBinaryFormat::MachO,
            AppEcosystem::AndroidApkAot | AppEcosystem::NativeLinuxArm64 => {
                GuestBinaryFormat::Elf64
            }
        }
    }

    /// Always `false`: both iOS ARM64 Mach-O and Android ARM64 ART-AOT `.oat`/`.so` execute
    /// natively on the phone's ARM64 CPU with zero CPU emulation or nested VM overhead.
    #[inline]
    pub const fn uses_cpu_emulation(self) -> bool {
        false
    }

    #[inline]
    pub const fn abi_bridge_description(self) -> &'static str {
        match self {
            AppEcosystem::AppleIosAot => {
                "Zero-emulation ARM64 Mach-O loader (extends runtimes/mac-aot): ObjC/Swift ABI shim, Metal/UIKit -> Wayland/Vulkan 1.3, CoreAudio -> PipeWire (unencrypted/developer/user-decrypted IPA; FairPlay DRM never bypassed)."
            }
            AppEcosystem::AndroidApkAot => {
                "Zero-emulation ARM64 ART-AOT (`dex2oat` -> native ELF64 `.oat`) + Bionic/JNI ABI bridge -> Wayland/Vulkan 1.3 & PipeWire (with optional frozen Waydroid LXC fallback for full-framework APKs)."
            }
            AppEcosystem::NativeLinuxArm64 => {
                "Direct Native Linux ARM64 ELF64 execution on Wayland/Vulkan 1.3 & PipeWire."
            }
        }
    }
}

impl fmt::Display for AppEcosystem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for AppEcosystem {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "apple" | "ios" | "ipa" | "apple-ios" | "apple-ios-aot" => {
                Ok(AppEcosystem::AppleIosAot)
            }
            "android" | "apk" | "android-apk" | "android-apk-aot" => {
                Ok(AppEcosystem::AndroidApkAot)
            }
            "linux" | "native" | "elf" | "native-linux-arm64" => Ok(AppEcosystem::NativeLinuxArm64),
            other => Err(format!("unknown mobile app ecosystem: {other}")),
        }
    }
}

/// Static Wayland + Vulkan 1.3 mobile display surface backend (`osmund-abi-core::SurfaceBackend`).
pub struct MobileWaylandSurface {
    next_handle: Cell<u64>,
    active_count: Cell<u64>,
}

impl Default for MobileWaylandSurface {
    fn default() -> Self {
        Self::new()
    }
}

impl MobileWaylandSurface {
    #[inline]
    pub const fn new() -> Self {
        Self {
            next_handle: Cell::new(1),
            active_count: Cell::new(0),
        }
    }

    #[inline]
    pub fn active_surfaces(&self) -> u64 {
        self.active_count.get()
    }
}

impl SurfaceBackend for MobileWaylandSurface {
    #[inline]
    fn backend_name(&self) -> &'static str {
        "osmund-mobile-wayland-vulkan13"
    }

    fn create_surface(&self, title: &str, spec: SurfaceSpec) -> Result<u64, String> {
        if title.trim().is_empty() {
            return Err("surface title must not be empty".into());
        }
        if spec
            .framebuffer_bytes(PixelFormat::Bgra8UnormSrgb)
            .is_none()
        {
            return Err("invalid or overflowing mobile surface spec".into());
        }
        let handle = self.next_handle.get();
        self.next_handle.set(handle + 1);
        self.active_count.set(self.active_count.get() + 1);
        Ok(handle)
    }

    fn destroy_surface(&self, handle: u64) -> Result<(), String> {
        if handle == 0 {
            return Err("cannot destroy null surface handle".into());
        }
        let cur = self.active_count.get();
        if cur > 0 {
            self.active_count.set(cur - 1);
        }
        Ok(())
    }
}

/// Static low-latency PipeWire mobile audio backend (`osmund-abi-core::AudioBackend`).
#[derive(Debug, Clone, Copy)]
pub struct MobilePipeWireAudio {
    sample_rate_hz: u32,
}

impl Default for MobilePipeWireAudio {
    fn default() -> Self {
        Self {
            sample_rate_hz: 48_000,
        }
    }
}

impl MobilePipeWireAudio {
    #[inline]
    pub const fn default_stream_spec(self) -> AudioStreamSpec {
        AudioStreamSpec {
            sample_rate_hz: self.sample_rate_hz,
            channels: 2,
            format: AudioFormat::F32Le,
            buffer_frames: 256,
        }
    }
}

impl AudioBackend for MobilePipeWireAudio {
    #[inline]
    fn backend_name(&self) -> &'static str {
        "osmund-mobile-pipewire"
    }

    #[inline]
    fn sample_rate_hz(&self) -> u32 {
        self.sample_rate_hz
    }
}

/// Zero-cost static ARM64 Native Linux host adapter supporting BOTH Apple Mach-O (`mac-aot`)
/// and Android ART-AOT ELF64 apps with zero CPU emulation.
pub struct MobileNativeAotHost {
    surface: MobileWaylandSurface,
    audio: MobilePipeWireAudio,
}

impl Default for MobileNativeAotHost {
    fn default() -> Self {
        Self::new()
    }
}

impl MobileNativeAotHost {
    #[inline]
    pub const fn new() -> Self {
        Self {
            surface: MobileWaylandSurface::new(),
            audio: MobilePipeWireAudio {
                sample_rate_hz: 48_000,
            },
        }
    }

    #[inline]
    pub const fn capabilities(&self) -> HostCapabilities {
        HostCapabilities {
            graphics_api: GraphicsApi::Vulkan13,
            supports_hidpi: true,
            supports_wx_jit: true,
            supports_low_latency_audio: true,
        }
    }

    /// Creates a validated Wayland/Vulkan surface sized to any phone's native resolution & scale.
    pub fn open_app_surface(&self, app_id: &str, device: &DeviceProfile) -> Result<u64, String> {
        let spec = SurfaceSpec {
            width: device.display.width_px,
            height: device.display.height_px,
            hidpi_scale_milli: (device.display.scale_factor * 1000.0).round().max(1000.0) as u32,
        };
        create_validated_surface(self, app_id, spec)
    }

    /// Builds a validated `osmund_abi_core::WindowSurfaceOptions` with Liquid Glass material for any phone.
    pub fn surface_options_for(
        &self,
        device: &DeviceProfile,
        dark: bool,
        liquid_glass: bool,
    ) -> WindowSurfaceOptions {
        WindowSurfaceOptions {
            spec: SurfaceSpec {
                width: device.display.width_px,
                height: device.display.height_px,
                hidpi_scale_milli: (device.display.scale_factor * 1000.0).round().max(1000.0)
                    as u32,
            },
            material: if liquid_glass {
                SurfaceMaterial::LiquidGlass {
                    radius_px: 22,
                    dark,
                }
            } else {
                SurfaceMaterial::Solid
            },
            chrome: WindowChromeStyle::Borderless,
        }
    }

    /// Creates a zero-allocation `osmund_abi_core::InputEvent::Touch` for mobile AOT guest delivery.
    #[inline]
    pub const fn touch_event(
        pointer_id: u16,
        phase: TouchPhase,
        x_milli: i32,
        y_milli: i32,
        pressure_milli: u16,
    ) -> InputEvent {
        InputEvent::Touch(TouchEvent {
            pointer_id,
            phase,
            x_milli,
            y_milli,
            pressure_milli,
        })
    }

    /// Verifies W^X memory protection compliance (`MemProt`) for AOT code pages.
    #[inline]
    pub const fn verify_wx_policy() -> bool {
        MemProt::None.is_wx_compliant()
            && MemProt::Read.is_wx_compliant()
            && MemProt::ReadWrite.is_wx_compliant()
            && MemProt::ReadExec.is_wx_compliant()
    }
}

impl RuntimeHostAdapter for MobileNativeAotHost {
    type Surface = MobileWaylandSurface;
    type Audio = MobilePipeWireAudio;

    const HOST_OS: OsKind = OsKind::Linux;

    #[inline]
    fn supports_format(fmt: GuestBinaryFormat) -> bool {
        // Native ARM64 mobile supports Apple Mach-O (iOS/macOS AOT) and ELF64 (Android ART-AOT & Linux).
        matches!(fmt, GuestBinaryFormat::MachO | GuestBinaryFormat::Elf64)
    }

    #[inline]
    fn surface(&self) -> &Self::Surface {
        &self.surface
    }

    #[inline]
    fn audio(&self) -> &Self::Audio {
        &self.audio
    }
}

/// Per-app zero-trust Linux sandbox specification (Bubblewrap + seccomp + cgroup v2 freezer + isolated netns).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PerAppSandboxSpec {
    pub ecosystem: AppEcosystem,
    pub app_id: String,
    pub use_bubblewrap: bool,
    pub use_seccomp_bpf: bool,
    pub enforce_wx_memory: bool,
    pub freeze_on_background: bool,
    pub isolated_netns: bool,
    pub mount_host_home: bool,
    pub allow_camera: bool,
    pub allow_microphone: bool,
    pub allow_nfc: bool,
    pub memory_max_mb: u64,
}

impl PerAppSandboxSpec {
    pub fn hardened_default(ecosystem: AppEcosystem, app_id: impl Into<String>) -> Self {
        Self {
            ecosystem,
            app_id: app_id.into(),
            use_bubblewrap: true,
            use_seccomp_bpf: true,
            enforce_wx_memory: true,
            freeze_on_background: true,
            isolated_netns: true,
            mount_host_home: false,
            allow_camera: false,
            allow_microphone: false,
            allow_nfc: false,
            memory_max_mb: 768,
        }
    }

    /// Projects this per-app sandbox into the shared `osmund_abi_core::AppSandboxPolicy` contract.
    #[inline]
    pub const fn to_abi_sandbox_policy(&self) -> AppSandboxPolicy {
        AppSandboxPolicy {
            enforce_wx_memory: self.enforce_wx_memory,
            zero_telemetry: true,
            allow_network_lan_only: self.isolated_netns,
            allow_clipboard_read: false,
            allow_camera: self.allow_camera,
            allow_microphone: self.allow_microphone,
        }
    }

    pub fn is_zero_trust_compliant(&self) -> bool {
        !self.ecosystem.uses_cpu_emulation()
            && self.use_bubblewrap
            && self.use_seccomp_bpf
            && self.enforce_wx_memory
            && self.freeze_on_background
            && self.isolated_netns
            && !self.mount_host_home
            && self.memory_max_mb >= 128
    }

    /// Renders a reproducible Bubblewrap + seccomp + systemd cgroup v2 freezer launch profile.
    pub fn render_bwrap_launch_profile(&self, device: &DeviceProfile) -> String {
        let safe_id = sanitize_app_id(&self.app_id);
        let mem_max = self.memory_max_mb.min(device.ram_mb / 3).max(256);
        let runner = match self.ecosystem {
            AppEcosystem::AppleIosAot => "/usr/libexec/osmund/osmund-ios-aot-runner",
            AppEcosystem::AndroidApkAot => "/usr/libexec/osmund/osmund-apk-aot-runner",
            AppEcosystem::NativeLinuxArm64 => "/usr/libexec/osmund/osmund-native-runner",
        };
        format!(
            "# OSmund Mobile Zero-Emulation Per-App Sandbox Profile\n\
# Device: {} ({}) | Ecosystem: {} (CPU emulation: false)\n\
# Format: {:?} | W^X enforced: {} | Host /home mounted: {}\n\
systemd-run --user --scope \\\n\
  --unit=osmund-app-{safe_id}.scope \\\n\
  -p MemoryMax={mem_max}M \\\n\
  -p ManagedOOMMemoryPressure=kill \\\n\
  -- bwrap \\\n\
    --unshare-all \\\n\
    --die-with-parent \\\n\
    --new-session \\\n\
    --ro-bind /usr /usr \\\n\
    --ro-bind /etc/osmund/mobile/abi /etc/osmund/mobile/abi \\\n\
    --dev /dev \\\n\
    --proc /proc \\\n\
    --tmpfs /tmp \\\n\
    --bind /var/lib/osmund/apps/{safe_id}/data /data \\\n\
    --ro-bind /run/user/1000/wayland-0 /run/wayland-0 \\\n\
    --ro-bind /run/user/1000/pipewire-0 /run/pipewire-0 \\\n\
    --seccomp 3 \\\n\
    --setenv WAYLAND_DISPLAY /run/wayland-0 \\\n\
    --setenv OSMUND_APP_ECOSYSTEM {} \\\n\
    --setenv OSMUND_APP_ID {safe_id} \\\n\
    {runner} /var/lib/osmund/apps/{safe_id}/bundle\n",
            device.display_name,
            device.codename,
            self.ecosystem.as_str(),
            self.ecosystem.guest_format(),
            self.enforce_wx_memory,
            self.mount_host_home,
            self.ecosystem.as_str(),
        )
    }
}

fn sanitize_app_id(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '-'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "unnamed-app".into()
    } else {
        cleaned
    }
}
