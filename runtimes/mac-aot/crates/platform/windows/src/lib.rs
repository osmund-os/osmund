//! Native Windows Host Backend & Mach-O Runner for `obuntu-mac-aot`.
//!
//! Re-exports the zero-`dyn` static Windows backend modules from `obuntu_platform::windows`
//! alongside the Windows Vulkan 1.3 `VK_KHR_win32_surface` presenter (`vk_present`) and direct
//! Mach-O executable runner (`macho_exec`).

pub use obuntu_platform::spec;

#[cfg(target_os = "windows")]
pub use obuntu_platform::windows::{
    audio, desktop, exec, gpu, media, os, security, win32_ffi, window,
};

#[cfg(target_os = "windows")]
pub mod vk_present;
#[cfg(target_os = "windows")]
pub mod macho_exec;
#[cfg(all(test, target_os = "windows"))]
mod tests;

/// Construct the static native Windows `Platform` bundle (zero `dyn`).
#[cfg(target_os = "windows")]
#[inline(always)]
pub fn native_platform() -> obuntu_platform::Platform {
    obuntu_platform::windows::native_platform()
}

/// Ensure the static native Windows `Platform` singleton is initialized.
#[cfg(target_os = "windows")]
#[inline(always)]
pub fn register() -> Result<&'static obuntu_platform::Platform, &'static str> {
    Ok(obuntu_platform::platform())
}
