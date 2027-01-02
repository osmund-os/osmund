//! Universal OS Platform Adapter traits + aggressive cross-platform implementations:
//! - OSmund Linux (x86_64 & Mobile ARM64): `arch_prctl` GS TEB / `x18` TEB slot, strict W^X `mmap`/`mprotect`,
//!   `osmund-wm` / Hyprland Wayland wire client + `wp_viewporter`, FreeType/Fontconfig, Vulkan 1.3,
//!   PipeWire, NVDEC/VA-API, OpenSSL 3, libsecret, D-Bus.
//! - OSmund Windows: native `VirtualAlloc`/`VirtualProtect`, `LoadLibraryA`/`GetProcAddress`,
//!   `QueryPerformanceCounter`, direct Win32/DXGI host pass-through.
//! Zero third-party crates, zero `dyn` dispatch.

pub mod abi_core_bridge;
#[cfg(target_os = "linux")]
pub mod linux_audio;
#[cfg(target_os = "linux")]
pub mod linux_exec;
#[cfg(target_os = "linux")]
pub mod linux_media;
#[cfg(target_os = "linux")]
pub mod linux_security;
pub mod linux_vulkan;
#[cfg(target_os = "linux")]
pub mod linux_wayland;
#[cfg(target_os = "windows")]
pub mod win_host;

pub use osmund_abi_core;

#[cfg(target_os = "linux")]
pub use linux_audio as host_audio;
#[cfg(target_os = "windows")]
pub use win_host::win_audio as host_audio;

#[cfg(target_os = "linux")]
pub use linux_security as host_security;
#[cfg(target_os = "windows")]
pub use win_host::win_security as host_security;

#[cfg(target_os = "linux")]
pub use linux_wayland as host_window;
#[cfg(target_os = "windows")]
pub use win_host::win_window as host_window;

pub use linux_vulkan as host_vulkan;

#[cfg(target_os = "windows")]
pub use win_host::DynLib;

#[cfg(target_os = "linux")]
pub type HostPlatform = linux_exec::LinuxPlatform;
#[cfg(target_os = "linux")]
pub const HOST_PLATFORM: HostPlatform = linux_exec::LinuxPlatform;

#[cfg(target_os = "windows")]
pub type HostPlatform = win_host::WindowsHostPlatform;
#[cfg(target_os = "windows")]
pub const HOST_PLATFORM: HostPlatform = win_host::WindowsHostPlatform;

#[cfg(unix)]
use std::ffi::{c_char, c_void, CString};

/// Shared dynamic library loader handle (zero external crates).
#[cfg(unix)]
pub struct DynLib {
    handle: *mut c_void,
}

#[cfg(unix)]
unsafe impl Send for DynLib {}
#[cfg(unix)]
unsafe impl Sync for DynLib {}

#[cfg(unix)]
extern "C" {
    fn dlopen(filename: *const c_char, flags: i32) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> i32;
}

#[cfg(unix)]
const RTLD_NOW: i32 = 2;
#[cfg(unix)]
const RTLD_LOCAL: i32 = 0;

#[cfg(unix)]
impl DynLib {
    pub fn open(names: &[&str]) -> Option<Self> {
        for name in names {
            let Ok(c) = CString::new(*name) else { continue };
            let h = unsafe { dlopen(c.as_ptr(), RTLD_NOW | RTLD_LOCAL) };
            if !h.is_null() {
                return Some(Self { handle: h });
            }
        }
        None
    }

    pub fn symbol(&self, name: &str) -> Option<*mut c_void> {
        let c = CString::new(name).ok()?;
        let p = unsafe { dlsym(self.handle, c.as_ptr()) };
        if p.is_null() { None } else { Some(p) }
    }
}

#[cfg(unix)]
impl Drop for DynLib {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe {
                dlclose(self.handle);
            }
        }
    }
}

/// Memory protection flags (strict W^X friendly).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemProt {
    None,
    Read,
    ReadWrite,
    ReadExec,
}

/// Narrow execution & memory platform delegate.
pub trait ExecPlatform: Send + Sync {
    fn map_memory(&self, hint: usize, len: usize, prot: MemProt) -> Result<*mut u8, String>;
    fn protect_memory(&self, addr: *mut u8, len: usize, prot: MemProt) -> Result<(), String>;
    fn unmap_memory(&self, addr: *mut u8, len: usize) -> Result<(), String>;
    fn install_teb_gs(&self, teb_addr: usize) -> Result<(), String>;
    fn get_teb_gs(&self) -> Result<usize, String>;
}

/// Narrow OS kernel/clock/sync platform delegate.
pub trait OsPlatform: Send + Sync {
    fn monotonic_nanos(&self) -> u64;
    fn wall_windows_filetime(&self) -> u64;
    fn cpu_count(&self) -> u32;
    fn page_size(&self) -> usize;
    fn futex_wait(&self, addr: *const u32, expected: u32, timeout_ms: Option<u32>) -> i32;
    fn futex_wake(&self, addr: *const u32, count: u32) -> i32;
}

/// Narrow desktop/security/audio/media/gpu probe summary.
#[derive(Debug, Clone)]
pub struct HostCapabilities {
    pub os_name: String,
    pub arch: String,
    pub cpu_count: u32,
    pub gs_teb_supported: bool,
    pub wayland_display: Option<String>,
    pub has_wayland_socket: bool,
    pub has_freetype: bool,
    pub has_fontconfig: bool,
    pub has_vulkan: bool,
    pub vulkan_devices: Vec<String>,
    pub has_pipewire: bool,
    pub has_nvdec: bool,
    pub has_vaapi: bool,
    pub has_openssl3: bool,
    pub has_libsecret: bool,
    pub has_dbus: bool,
}

pub fn probe_host() -> HostCapabilities {
    #[cfg(target_os = "linux")]
    {
        let gs_ok = linux_exec::probe_arch_prctl_gs();
        let wl = linux_wayland::probe_wayland();
        let vk = linux_vulkan::probe_vulkan();
        let pw = linux_audio::probe_pipewire();
        let med = linux_media::probe_media();
        let sec = linux_security::probe_security();
        HostCapabilities {
            os_name: if cfg!(target_arch = "aarch64") {
                "OSmund Mobile Linux (ARM64)".to_string()
            } else {
                "OSmund Linux".to_string()
            },
            arch: std::env::consts::ARCH.to_string(),
            cpu_count: linux_exec::LinuxPlatform.cpu_count(),
            gs_teb_supported: gs_ok,
            wayland_display: wl.display_name,
            has_wayland_socket: wl.socket_reachable,
            has_freetype: wl.has_freetype,
            has_fontconfig: wl.has_fontconfig,
            has_vulkan: vk.available,
            vulkan_devices: vk.device_names,
            has_pipewire: pw.available,
            has_nvdec: med.has_nvdec,
            has_vaapi: med.has_vaapi,
            has_openssl3: sec.has_openssl3,
            has_libsecret: sec.has_libsecret,
            has_dbus: sec.has_dbus,
        }
    }
    #[cfg(target_os = "windows")]
    {
        HostCapabilities {
            os_name: "OSmund Windows".to_string(),
            arch: std::env::consts::ARCH.to_string(),
            cpu_count: win_host::WindowsHostPlatform.cpu_count(),
            gs_teb_supported: true,
            wayland_display: None,
            has_wayland_socket: false,
            has_freetype: false,
            has_fontconfig: false,
            has_vulkan: DynLib::open(&["vulkan-1.dll"]).is_some(),
            vulkan_devices: Vec::new(),
            has_pipewire: false,
            has_nvdec: false,
            has_vaapi: false,
            has_openssl3: false,
            has_libsecret: false,
            has_dbus: false,
        }
    }
}

#[cfg(all(test, target_os = "linux", target_arch = "x86_64"))]
mod tests {
    use super::*;

    #[test]
    fn host_platform_probe_detects_obuntu_subsystems() {
        let caps = probe_host();
        assert!(caps.cpu_count >= 1);
        assert!(caps.gs_teb_supported, "arch_prctl(ARCH_SET_GS) must work on Linux x86_64");
        assert!(caps.has_openssl3, "OpenSSL 3 libcrypto.so.3 must be present");
        assert!(caps.has_freetype, "FreeType must be present");
        assert!(caps.has_fontconfig, "Fontconfig must be present");
        assert!(caps.has_vulkan, "Vulkan 1.3 libvulkan.so.1 must be present");
        assert!(caps.has_pipewire, "PipeWire libpipewire-0.3.so.0 must be present");
    }
}
