//! Native Linux `HostGpu` (Vulkan 1.3 + `VK_KHR_wayland_surface`) & `HostSurface`
//! (`memfd_create` + `mmap(MAP_SHARED)` cross-process shared `IOSurface` buffers).

use crate::gpu::{
    HostGpu, HostGpuAdapter, HostSurface, SharedHandle, SharedSurfaceBuffer, VulkanSurfaceDesc,
};
use crate::window::NativeWindowHandle;
use std::ffi::{c_char, c_int, c_void, CStr, CString};

const PROT_READ_WRITE: c_int = 3;
const MAP_SHARED: c_int = 1;
const MFD_CLOEXEC: u32 = 1;
const RTLD_LAZY: c_int = 0x001;

unsafe extern "C" {
    fn memfd_create(name: *const c_char, flags: u32) -> c_int;
    fn ftruncate(fd: c_int, length: i64) -> c_int;
    fn mmap(at: *mut u8, n: usize, prot: c_int, flags: c_int, fd: c_int, from: i64) -> *mut u8;
    fn munmap(at: *mut u8, n: usize) -> c_int;
    fn dup(fd: c_int) -> c_int;
    fn close(fd: c_int) -> c_int;
    fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
}

#[repr(C)]
struct VkWaylandSurfaceCreateInfoKHR {
    s_type: u32,
    p_next: *const c_void,
    flags: u32,
    display: *mut c_void,
    surface: *mut c_void,
}

#[repr(C)]
struct VkApplicationInfo {
    s_type: u32,
    p_next: *const c_void,
    app_name: *const c_char,
    app_ver: u32,
    engine_name: *const c_char,
    engine_ver: u32,
    api_version: u32,
}

#[repr(C)]
struct VkInstanceCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: u32,
    app_info: *const VkApplicationInfo,
    layer_count: u32,
    layers: *const *const c_char,
    ext_count: u32,
    exts: *const *const c_char,
}

#[repr(C)]
struct VkPhysicalDevicePropertiesHead {
    api_version: u32,
    driver_version: u32,
    vendor_id: u32,
    device_id: u32,
    device_type: u32,
    device_name: [u8; 256],
    _rest: [u8; 768],
}

pub struct LinuxGpu;

impl LinuxGpu {
    pub fn new() -> Self {
        Self
    }
}

impl Default for LinuxGpu {
    fn default() -> Self {
        Self::new()
    }
}

impl HostGpu for LinuxGpu {
    fn vulkan_library_name(&self) -> &'static str {
        "libvulkan.so.1"
    }

    fn required_instance_extensions(&self) -> &'static [&'static str] {
        &["VK_KHR_surface", "VK_KHR_wayland_surface"]
    }

    unsafe fn create_vulkan_surface(
        &self,
        vk_instance: *mut c_void,
        window: NativeWindowHandle,
    ) -> Result<VulkanSurfaceDesc, String> {
        let (display, surface) = match window {
            NativeWindowHandle::Wayland { display, surface } if display != 0 && surface != 0 => {
                (display as *mut c_void, surface as *mut c_void)
            }
            _ => return Err("LinuxGpu requires a valid NativeWindowHandle::Wayland".into()),
        };
        let lib = unsafe { dlopen(c"libvulkan.so.1".as_ptr(), RTLD_LAZY) };
        if lib.is_null() {
            return Err("libvulkan.so.1 not available".into());
        }
        let get_proc = unsafe { dlsym(lib, c"vkGetInstanceProcAddr".as_ptr()) };
        if get_proc.is_null() {
            unsafe { dlclose(lib) };
            return Err("vkGetInstanceProcAddr missing".into());
        }
        let get_proc: unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_void =
            unsafe { std::mem::transmute(get_proc) };
        let create_fn = unsafe { get_proc(vk_instance, c"vkCreateWaylandSurfaceKHR".as_ptr()) };
        unsafe { dlclose(lib) };
        if create_fn.is_null() {
            return Err("vkCreateWaylandSurfaceKHR missing on instance".into());
        }
        let create_fn: unsafe extern "C" fn(
            *mut c_void,
            *const VkWaylandSurfaceCreateInfoKHR,
            *const c_void,
            *mut u64,
        ) -> i32 = unsafe { std::mem::transmute(create_fn) };
        let ci = VkWaylandSurfaceCreateInfoKHR {
            s_type: 1000006000, // VK_STRUCTURE_TYPE_WAYLAND_SURFACE_CREATE_INFO_KHR
            p_next: std::ptr::null(),
            flags: 0,
            display,
            surface,
        };
        let mut surf = 0u64;
        let rc = unsafe { create_fn(vk_instance, &ci, std::ptr::null(), &mut surf) };
        if rc != 0 || surf == 0 {
            return Err(format!("vkCreateWaylandSurfaceKHR failed: VkResult({rc})"));
        }
        Ok(VulkanSurfaceDesc {
            surface_handle: surf,
            supports_mailbox: true,
            supports_dma_buf_or_dxgi: true,
        })
    }

    unsafe fn destroy_vulkan_surface(&self, vk_instance: *mut c_void, surface: u64) {
        if vk_instance.is_null() || surface == 0 {
            return;
        }
        let lib = unsafe { dlopen(c"libvulkan.so.1".as_ptr(), RTLD_LAZY) };
        if lib.is_null() {
            return;
        }
        let get_proc = unsafe { dlsym(lib, c"vkGetInstanceProcAddr".as_ptr()) };
        if !get_proc.is_null() {
            let get_proc: unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_void =
                unsafe { std::mem::transmute(get_proc) };
            let destroy_fn = unsafe { get_proc(vk_instance, c"vkDestroySurfaceKHR".as_ptr()) };
            if !destroy_fn.is_null() {
                let destroy_fn: unsafe extern "C" fn(*mut c_void, u64, *const c_void) =
                    unsafe { std::mem::transmute(destroy_fn) };
                unsafe { destroy_fn(vk_instance, surface, std::ptr::null()) };
            }
        }
        unsafe { dlclose(lib) };
    }

    fn probe_gpu_adapters(&self) -> Vec<HostGpuAdapter> {
        let mut out = Vec::new();
        let lib = unsafe { dlopen(c"libvulkan.so.1".as_ptr(), RTLD_LAZY) };
        if lib.is_null() {
            return out;
        }
        unsafe {
            let create_inst = dlsym(lib, c"vkCreateInstance".as_ptr());
            let destroy_inst = dlsym(lib, c"vkDestroyInstance".as_ptr());
            let enum_devs = dlsym(lib, c"vkEnumeratePhysicalDevices".as_ptr());
            let get_props = dlsym(lib, c"vkGetPhysicalDeviceProperties".as_ptr());
            if create_inst.is_null() || destroy_inst.is_null() || enum_devs.is_null() || get_props.is_null() {
                dlclose(lib);
                return out;
            }
            let create_inst: unsafe extern "C" fn(*const VkInstanceCreateInfo, *const c_void, *mut *mut c_void) -> i32 =
                std::mem::transmute(create_inst);
            let destroy_inst: unsafe extern "C" fn(*mut c_void, *const c_void) = std::mem::transmute(destroy_inst);
            let enum_devs: unsafe extern "C" fn(*mut c_void, *mut u32, *mut *mut c_void) -> i32 =
                std::mem::transmute(enum_devs);
            let get_props: unsafe extern "C" fn(*mut c_void, *mut VkPhysicalDevicePropertiesHead) =
                std::mem::transmute(get_props);

            let app = VkApplicationInfo {
                s_type: 0,
                p_next: std::ptr::null(),
                app_name: c"obuntu-platform".as_ptr(),
                app_ver: 1,
                engine_name: c"obuntu-mac-aot".as_ptr(),
                engine_ver: 1,
                api_version: (1 << 22) | (3 << 12),
            };
            let ci = VkInstanceCreateInfo {
                s_type: 1,
                p_next: std::ptr::null(),
                flags: 0,
                app_info: &app,
                layer_count: 0,
                layers: std::ptr::null(),
                ext_count: 0,
                exts: std::ptr::null(),
            };
            let mut inst = std::ptr::null_mut();
            if create_inst(&ci, std::ptr::null(), &mut inst) == 0 && !inst.is_null() {
                let mut count = 0u32;
                if enum_devs(inst, &mut count, std::ptr::null_mut()) == 0 && count > 0 {
                    let mut devs = vec![std::ptr::null_mut(); count as usize];
                    if enum_devs(inst, &mut count, devs.as_mut_ptr()) == 0 {
                        for dev in devs.into_iter().take(count as usize) {
                            let mut props: VkPhysicalDevicePropertiesHead = std::mem::zeroed();
                            get_props(dev, &mut props);
                            let name = CStr::from_ptr(props.device_name.as_ptr() as *const c_char)
                                .to_string_lossy()
                                .into_owned();
                            out.push(HostGpuAdapter {
                                name,
                                vendor_id: props.vendor_id,
                                device_id: props.device_id,
                                dedicated_vram_bytes: 0,
                                is_discrete: props.device_type == 2,
                                api_version: props.api_version,
                            });
                        }
                    }
                }
                destroy_inst(inst, std::ptr::null());
            }
            dlclose(lib);
        }
        out
    }
}

// ---------------------------------------------------------------------------
// LinuxSurface (memfd_create + mmap(MAP_SHARED))
// ---------------------------------------------------------------------------

unsafe fn release_linux_surface(ptr: *mut u8, len: usize, handle: SharedHandle) {
    unsafe {
        munmap(ptr, len);
        if let SharedHandle::UnixFd(fd) = handle {
            if fd >= 0 {
                close(fd);
            }
        }
    }
}

pub struct LinuxSurface;

impl LinuxSurface {
    pub fn new() -> Self {
        Self
    }
}

impl Default for LinuxSurface {
    fn default() -> Self {
        Self::new()
    }
}

impl HostSurface for LinuxSurface {
    fn create_shared_buffer(&self, name: &str, size: usize) -> Result<SharedSurfaceBuffer, String> {
        if size == 0 {
            return Err("shared surface size must be > 0".into());
        }
        let cname = CString::new(name).unwrap_or_else(|_| CString::new("obuntu-iosurf").unwrap());
        let fd = unsafe { memfd_create(cname.as_ptr(), MFD_CLOEXEC) };
        if fd < 0 {
            return Err(format!("memfd_create failed: {}", std::io::Error::last_os_error()));
        }
        if unsafe { ftruncate(fd, size as i64) } != 0 {
            let err = std::io::Error::last_os_error();
            unsafe { close(fd) };
            return Err(format!("ftruncate({size}) failed: {err}"));
        }
        let ptr = unsafe { mmap(std::ptr::null_mut(), size, PROT_READ_WRITE, MAP_SHARED, fd, 0) };
        if ptr.is_null() || ptr as isize == -1 {
            let err = std::io::Error::last_os_error();
            unsafe { close(fd) };
            return Err(format!("mmap(MAP_SHARED, {size}) failed: {err}"));
        }
        Ok(unsafe {
            SharedSurfaceBuffer::from_raw(
                ptr,
                size,
                SharedHandle::UnixFd(fd),
                release_linux_surface,
            )
        })
    }

    fn import_shared_buffer(&self, handle: SharedHandle, size: usize) -> Result<SharedSurfaceBuffer, String> {
        let fd = match handle {
            SharedHandle::UnixFd(fd) if fd >= 0 => fd,
            _ => return Err("invalid UnixFd handle".into()),
        };
        let ptr = unsafe { mmap(std::ptr::null_mut(), size, PROT_READ_WRITE, MAP_SHARED, fd, 0) };
        if ptr.is_null() || ptr as isize == -1 {
            return Err(format!("import mmap failed: {}", std::io::Error::last_os_error()));
        }
        Ok(unsafe {
            SharedSurfaceBuffer::from_raw(ptr, size, handle, release_linux_surface)
        })
    }

    fn duplicate_handle(&self, handle: SharedHandle) -> Result<SharedHandle, String> {
        match handle {
            SharedHandle::UnixFd(fd) if fd >= 0 => {
                let nfd = unsafe { dup(fd) };
                if nfd < 0 {
                    Err(format!("dup({fd}) failed: {}", std::io::Error::last_os_error()))
                } else {
                    Ok(SharedHandle::UnixFd(nfd))
                }
            }
            _ => Err("cannot duplicate non-UnixFd handle on Linux".into()),
        }
    }

    fn close_handle(&self, handle: SharedHandle) {
        if let SharedHandle::UnixFd(fd) = handle {
            if fd >= 0 {
                unsafe { close(fd) };
            }
        }
    }
}
