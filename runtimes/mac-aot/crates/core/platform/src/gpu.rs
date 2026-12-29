//! `HostGpu` & `HostSurface`: shared Vulkan 1.3 backend with OS-specific presentation
//! surfaces (`VK_KHR_wayland_surface` vs `VK_KHR_win32_surface`/DXGI) and zero-copy
//! cross-process shared `IOSurface` buffers (`memfd` vs `CreateFileMappingW`).

use crate::window::NativeWindowHandle;
use std::ffi::c_void;

#[derive(Debug, Clone)]
pub struct HostGpuAdapter {
    pub name: String,
    pub vendor_id: u32,
    pub device_id: u32,
    pub dedicated_vram_bytes: u64,
    pub is_discrete: bool,
    pub api_version: u32,
}

#[derive(Debug, Clone, Copy)]
pub struct VulkanSurfaceDesc {
    pub surface_handle: u64,
    pub supports_mailbox: bool,
    pub supports_dma_buf_or_dxgi: bool,
}

/// Narrow Host GPU delegate pairing the shared Vulkan 1.3 renderer with OS swapchains.
pub trait HostGpu: Send + Sync + 'static {
    /// Dynamic library name for the Vulkan loader (`libvulkan.so.1` vs `vulkan-1.dll`).
    fn vulkan_library_name(&self) -> &'static str;

    /// Required Vulkan instance extensions for native zero-copy presentation on this OS.
    fn required_instance_extensions(&self) -> &'static [&'static str];

    /// Create a native `VkSurfaceKHR` bound directly to a `NativeWindowHandle`.
    ///
    /// # Safety
    /// `vk_instance` must be a valid `VkInstance` handle created with `required_instance_extensions()`.
    unsafe fn create_vulkan_surface(
        &self,
        vk_instance: *mut c_void,
        window: NativeWindowHandle,
    ) -> Result<VulkanSurfaceDesc, String>;

    /// Destroy a `VkSurfaceKHR` created by `create_vulkan_surface`.
    ///
    /// # Safety
    /// `vk_instance` and `surface` must be valid and not currently in use by any swapchain.
    unsafe fn destroy_vulkan_surface(&self, vk_instance: *mut c_void, surface: u64);

    /// Enumerate available host GPU adapters.
    fn probe_gpu_adapters(&self) -> Vec<HostGpuAdapter>;
}

/// OS-shareable handle for zero-copy cross-process `IOSurface` pixel buffers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SharedHandle {
    /// Linux `memfd` / DMA-BUF file descriptor (`SCM_RIGHTS` transferable).
    UnixFd(i32),
    /// Windows section `HANDLE` (`CreateFileMappingW`, `DuplicateHandle` transferable).
    WinHandle(usize),
}

impl SharedHandle {
    pub fn raw(self) -> usize {
        match self {
            Self::UnixFd(fd) => fd as usize,
            Self::WinHandle(h) => h,
        }
    }
}

/// RAII mapped cross-process shared memory buffer backing `IOSurface`.
pub struct SharedSurfaceBuffer {
    ptr: *mut u8,
    len: usize,
    handle: SharedHandle,
    release: unsafe fn(*mut u8, usize, SharedHandle),
}

unsafe impl Send for SharedSurfaceBuffer {}
unsafe impl Sync for SharedSurfaceBuffer {}

impl SharedSurfaceBuffer {
    /// Construct from raw OS shared mapping pointers and release callback.
    ///
    /// # Safety
    /// `ptr` must remain valid for `len` bytes until `release(ptr, len, handle)` runs.
    pub unsafe fn from_raw(
        ptr: *mut u8,
        len: usize,
        handle: SharedHandle,
        release: unsafe fn(*mut u8, usize, SharedHandle),
    ) -> Self {
        Self { ptr, len, handle, release }
    }

    #[inline]
    pub fn as_ptr(&self) -> *mut u8 {
        self.ptr
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.len
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    #[inline]
    pub fn handle(&self) -> SharedHandle {
        self.handle
    }

    /// Relinquish RAII cleanup (used when transferring ownership into an ObjC `IOSurface` object).
    pub fn into_raw(mut self) -> (*mut u8, usize, SharedHandle) {
        let out = (self.ptr, self.len, self.handle);
        self.ptr = std::ptr::null_mut();
        self.len = 0;
        out
    }
}

impl Drop for SharedSurfaceBuffer {
    fn drop(&mut self) {
        if !self.ptr.is_null() && self.len > 0 {
            unsafe { (self.release)(self.ptr, self.len, self.handle) };
        }
        self.ptr = std::ptr::null_mut();
        self.len = 0;
    }
}

/// Narrow Host Surface delegate for zero-copy cross-process `IOSurface` backing memory.
pub trait HostSurface: Send + Sync + 'static {
    fn create_shared_buffer(&self, name: &str, size: usize) -> Result<SharedSurfaceBuffer, String>;
    fn import_shared_buffer(&self, handle: SharedHandle, size: usize) -> Result<SharedSurfaceBuffer, String>;
    fn duplicate_handle(&self, handle: SharedHandle) -> Result<SharedHandle, String>;
    fn close_handle(&self, handle: SharedHandle);
}
