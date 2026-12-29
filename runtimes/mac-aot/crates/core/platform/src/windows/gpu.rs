//! Native Windows `HostGpu` (`vulkan-1.dll` + `VK_KHR_win32_surface` + DXGI adapter probe)
//! & `HostSurface` (zero-copy cross-process `IOSurface` via `CreateFileMappingW` + `MapViewOfFile`).

#![allow(non_snake_case, non_camel_case_types)]

use crate::spec::{from_wide, to_wide, IID_IDXGIFACTORY1, WINDOWS_VULKAN_EXTENSIONS};
use super::win32_ffi::{
    get_proc, load_dll, CloseHandle, DuplicateHandle, FreeLibrary, GetCurrentProcess,
    GetLastError, BOOL, DWORD, HANDLE, HRESULT, INVALID_HANDLE_VALUE,
};
use crate::{
    HostGpu, HostGpuAdapter, HostSurface, NativeWindowHandle, SharedHandle, SharedSurfaceBuffer,
    VulkanSurfaceDesc,
};
use std::ffi::{c_char, c_void, CStr};

const PAGE_READWRITE: DWORD = 0x04;
const FILE_MAP_ALL_ACCESS: DWORD = 0x000F_001F;
const DUPLICATE_SAME_ACCESS: DWORD = 0x0000_0002;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateFileMappingW(
        hFile: HANDLE,
        lpFileMappingAttributes: *mut c_void,
        flProtect: DWORD,
        dwMaximumSizeHigh: DWORD,
        dwMaximumSizeLow: DWORD,
        lpName: *const u16,
    ) -> HANDLE;
    fn MapViewOfFile(
        hFileMappingObject: HANDLE,
        dwDesiredAccess: DWORD,
        dwFileOffsetHigh: DWORD,
        dwFileOffsetLow: DWORD,
        dwNumberOfBytesToMap: usize,
    ) -> *mut c_void;
    fn UnmapViewOfFile(lpBaseAddress: *const c_void) -> BOOL;
}

#[repr(C)]
struct VkWin32SurfaceCreateInfoKHR {
    s_type: u32,
    p_next: *const c_void,
    flags: u32,
    hinstance: *mut c_void,
    hwnd: *mut c_void,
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

#[repr(C)]
struct VkMemoryType {
    property_flags: u32,
    heap_index: u32,
}

#[repr(C)]
struct VkMemoryHeap {
    size: u64,
    flags: u32,
    _pad: u32,
}

#[repr(C)]
struct VkPhysicalDeviceMemoryProperties {
    memory_type_count: u32,
    memory_types: [VkMemoryType; 32],
    memory_heap_count: u32,
    memory_heaps: [VkMemoryHeap; 16],
}

#[repr(C)]
struct DXGI_ADAPTER_DESC1 {
    Description: [u16; 128],
    VendorId: u32,
    DeviceId: u32,
    SubSysId: u32,
    Revision: u32,
    DedicatedVideoMemory: usize,
    DedicatedSystemMemory: usize,
    SharedSystemMemory: usize,
    AdapterLuid: [u32; 2],
    Flags: u32,
}

pub struct WindowsGpu;

impl WindowsGpu {
    pub fn new() -> Self {
        Self
    }

    /// Fallback DXGI 1.1 adapter enumeration via `dxgi.dll` `CreateDXGIFactory1` COM vtable.
    fn probe_dxgi_adapters() -> Vec<HostGpuAdapter> {
        let mut out = Vec::new();
        let Some(dxgi) = load_dll("dxgi.dll") else { return out };
        let Some(p) = get_proc(dxgi, "CreateDXGIFactory1") else { return out };
        let create: unsafe extern "system" fn(*const crate::spec::Guid, *mut *mut c_void) -> HRESULT =
            unsafe { std::mem::transmute(p) };
        let mut factory: *mut c_void = std::ptr::null_mut();
        if unsafe { create(&IID_IDXGIFACTORY1, &mut factory) } != 0 || factory.is_null() {
            return out;
        }
        unsafe {
            // IDXGIFactory1 vtable: 0=QI, 1=AddRef, 2=Release, ..., 12=EnumAdapters1
            let vtbl = *(factory as *const *const usize);
            let enum_adapters1: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> HRESULT =
                std::mem::transmute(*vtbl.add(12));
            let release_factory: unsafe extern "system" fn(*mut c_void) -> u32 =
                std::mem::transmute(*vtbl.add(2));

            let mut idx = 0u32;
            loop {
                let mut adapter: *mut c_void = std::ptr::null_mut();
                if enum_adapters1(factory, idx, &mut adapter) != 0 || adapter.is_null() {
                    break;
                }
                let avtbl = *(adapter as *const *const usize);
                // IDXGIAdapter1 vtable: 2=Release, 10=GetDesc1
                let get_desc1: unsafe extern "system" fn(*mut c_void, *mut DXGI_ADAPTER_DESC1) -> HRESULT =
                    std::mem::transmute(*avtbl.add(10));
                let release_adapter: unsafe extern "system" fn(*mut c_void) -> u32 =
                    std::mem::transmute(*avtbl.add(2));
                let mut desc: DXGI_ADAPTER_DESC1 = std::mem::zeroed();
                if get_desc1(adapter, &mut desc) == 0 {
                    out.push(HostGpuAdapter {
                        name: from_wide(&desc.Description),
                        vendor_id: desc.VendorId,
                        device_id: desc.DeviceId,
                        dedicated_vram_bytes: desc.DedicatedVideoMemory as u64,
                        is_discrete: desc.DedicatedVideoMemory >= 256 * 1024 * 1024 && (desc.Flags & 2) == 0,
                        api_version: (1 << 22) | (3 << 12),
                    });
                }
                release_adapter(adapter);
                idx += 1;
            }
            release_factory(factory);
        }
        out
    }
}

impl Default for WindowsGpu {
    fn default() -> Self {
        Self::new()
    }
}

impl HostGpu for WindowsGpu {
    fn vulkan_library_name(&self) -> &'static str {
        "vulkan-1.dll"
    }

    fn required_instance_extensions(&self) -> &'static [&'static str] {
        WINDOWS_VULKAN_EXTENSIONS
    }

    unsafe fn create_vulkan_surface(
        &self,
        vk_instance: *mut c_void,
        window: NativeWindowHandle,
    ) -> Result<VulkanSurfaceDesc, String> {
        let (hinstance, hwnd) = match window {
            NativeWindowHandle::Win32 { hinstance, hwnd } if hwnd != 0 => {
                (hinstance as *mut c_void, hwnd as *mut c_void)
            }
            _ => return Err("WindowsGpu requires a valid NativeWindowHandle::Win32".into()),
        };
        let lib = load_dll("vulkan-1.dll").ok_or_else(|| "vulkan-1.dll not available".to_string())?;
        let get_proc_ptr = get_proc(lib, "vkGetInstanceProcAddr")
            .ok_or_else(|| "vkGetInstanceProcAddr missing in vulkan-1.dll".to_string())?;
        let get_proc_fn: unsafe extern "system" fn(*mut c_void, *const c_char) -> *mut c_void =
            unsafe { std::mem::transmute(get_proc_ptr) };
        let create_ptr = unsafe { get_proc_fn(vk_instance, c"vkCreateWin32SurfaceKHR".as_ptr()) };
        unsafe { FreeLibrary(lib) };
        if create_ptr.is_null() {
            return Err("vkCreateWin32SurfaceKHR missing on Vulkan instance".into());
        }
        let create_fn: unsafe extern "system" fn(
            *mut c_void,
            *const VkWin32SurfaceCreateInfoKHR,
            *const c_void,
            *mut u64,
        ) -> i32 = unsafe { std::mem::transmute(create_ptr) };
        let ci = VkWin32SurfaceCreateInfoKHR {
            s_type: 1000009000, // VK_STRUCTURE_TYPE_WIN32_SURFACE_CREATE_INFO_KHR
            p_next: std::ptr::null(),
            flags: 0,
            hinstance,
            hwnd,
        };
        let mut surface = 0u64;
        let rc = unsafe { create_fn(vk_instance, &ci, std::ptr::null(), &mut surface) };
        if rc != 0 || surface == 0 {
            return Err(format!("vkCreateWin32SurfaceKHR failed: VkResult({rc})"));
        }
        Ok(VulkanSurfaceDesc {
            surface_handle: surface,
            supports_mailbox: true,
            supports_dma_buf_or_dxgi: true,
        })
    }

    unsafe fn destroy_vulkan_surface(&self, vk_instance: *mut c_void, surface: u64) {
        if vk_instance.is_null() || surface == 0 {
            return;
        }
        let Some(lib) = load_dll("vulkan-1.dll") else { return };
        if let Some(p) = get_proc(lib, "vkGetInstanceProcAddr") {
            let get_proc_fn: unsafe extern "system" fn(*mut c_void, *const c_char) -> *mut c_void =
                unsafe { std::mem::transmute(p) };
            let destroy_ptr = unsafe { get_proc_fn(vk_instance, c"vkDestroySurfaceKHR".as_ptr()) };
            if !destroy_ptr.is_null() {
                let destroy_fn: unsafe extern "system" fn(*mut c_void, u64, *const c_void) =
                    unsafe { std::mem::transmute(destroy_ptr) };
                unsafe { destroy_fn(vk_instance, surface, std::ptr::null()) };
            }
        }
        unsafe { FreeLibrary(lib) };
    }

    fn probe_gpu_adapters(&self) -> Vec<HostGpuAdapter> {
        let mut out = Vec::new();
        if let Some(lib) = load_dll("vulkan-1.dll") {
            if let (Some(c), Some(d), Some(e), Some(g)) = (
                get_proc(lib, "vkCreateInstance"),
                get_proc(lib, "vkDestroyInstance"),
                get_proc(lib, "vkEnumeratePhysicalDevices"),
                get_proc(lib, "vkGetPhysicalDeviceProperties"),
            ) {
                let get_mem_props: Option<
                    unsafe extern "system" fn(*mut c_void, *mut VkPhysicalDeviceMemoryProperties),
                > = get_proc(lib, "vkGetPhysicalDeviceMemoryProperties")
                    .map(|p| unsafe { std::mem::transmute(p) });
                unsafe {
                    let create_inst: unsafe extern "system" fn(*const VkInstanceCreateInfo, *const c_void, *mut *mut c_void) -> i32 =
                        std::mem::transmute(c);
                    let destroy_inst: unsafe extern "system" fn(*mut c_void, *const c_void) =
                        std::mem::transmute(d);
                    let enum_devs: unsafe extern "system" fn(*mut c_void, *mut u32, *mut *mut c_void) -> i32 =
                        std::mem::transmute(e);
                    let get_props: unsafe extern "system" fn(*mut c_void, *mut VkPhysicalDevicePropertiesHead) =
                        std::mem::transmute(g);

                    let app = VkApplicationInfo {
                        s_type: 0,
                        p_next: std::ptr::null(),
                        app_name: c"obuntu-platform-windows".as_ptr(),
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
                                    let dedicated_vram_bytes = if let Some(gmp) = get_mem_props {
                                        let mut mp: VkPhysicalDeviceMemoryProperties = std::mem::zeroed();
                                        gmp(dev, &mut mp);
                                        let heaps = (mp.memory_heap_count as usize).min(mp.memory_heaps.len());
                                        mp.memory_heaps[..heaps]
                                            .iter()
                                            .filter(|h| (h.flags & 1) != 0) // VK_MEMORY_HEAP_DEVICE_LOCAL_BIT
                                            .map(|h| h.size)
                                            .sum()
                                    } else {
                                        0
                                    };
                                    out.push(HostGpuAdapter {
                                        name,
                                        vendor_id: props.vendor_id,
                                        device_id: props.device_id,
                                        dedicated_vram_bytes,
                                        is_discrete: props.device_type == 2,
                                        api_version: props.api_version,
                                    });
                                }
                            }
                        }
                        destroy_inst(inst, std::ptr::null());
                    }
                }
            }
            unsafe { FreeLibrary(lib) };
        }
        if out.is_empty() {
            return Self::probe_dxgi_adapters();
        }
        out
    }
}

// ---------------------------------------------------------------------------
// WindowsSurface (CreateFileMappingW + MapViewOfFile cross-process IOSurface)
// ---------------------------------------------------------------------------

unsafe fn release_win_surface(ptr: *mut u8, _len: usize, handle: SharedHandle) {
    unsafe {
        if !ptr.is_null() {
            UnmapViewOfFile(ptr as *const c_void);
        }
        if let SharedHandle::WinHandle(h) = handle {
            if h != 0 {
                CloseHandle(h as HANDLE);
            }
        }
    }
}

pub struct WindowsSurface;

impl WindowsSurface {
    pub fn new() -> Self {
        Self
    }
}

impl Default for WindowsSurface {
    fn default() -> Self {
        Self::new()
    }
}

impl HostSurface for WindowsSurface {
    fn create_shared_buffer(&self, name: &str, size: usize) -> Result<SharedSurfaceBuffer, String> {
        if size == 0 {
            return Err("shared surface size must be > 0".into());
        }
        let _wide = to_wide(name);
        let h = unsafe {
            CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                std::ptr::null_mut(),
                PAGE_READWRITE,
                ((size as u64) >> 32) as DWORD,
                (size as u64 & 0xFFFF_FFFF) as DWORD,
                std::ptr::null(),
            )
        };
        if h.is_null() {
            return Err(format!("CreateFileMappingW({size}) failed: err {}", unsafe { GetLastError() }));
        }
        let ptr = unsafe { MapViewOfFile(h, FILE_MAP_ALL_ACCESS, 0, 0, size) };
        if ptr.is_null() {
            let err = unsafe { GetLastError() };
            unsafe { CloseHandle(h) };
            return Err(format!("MapViewOfFile({size}) failed: err {err}"));
        }
        Ok(unsafe {
            SharedSurfaceBuffer::from_raw(
                ptr as *mut u8,
                size,
                SharedHandle::WinHandle(h as usize),
                release_win_surface,
            )
        })
    }

    fn import_shared_buffer(&self, handle: SharedHandle, size: usize) -> Result<SharedSurfaceBuffer, String> {
        let h = match handle {
            SharedHandle::WinHandle(h) if h != 0 => h as HANDLE,
            _ => return Err("invalid WinHandle for import_shared_buffer".into()),
        };
        let ptr = unsafe { MapViewOfFile(h, FILE_MAP_ALL_ACCESS, 0, 0, size) };
        if ptr.is_null() {
            return Err(format!("import MapViewOfFile({size}) failed: err {}", unsafe { GetLastError() }));
        }
        Ok(unsafe {
            SharedSurfaceBuffer::from_raw(ptr as *mut u8, size, handle, release_win_surface)
        })
    }

    fn duplicate_handle(&self, handle: SharedHandle) -> Result<SharedHandle, String> {
        let src = match handle {
            SharedHandle::WinHandle(h) if h != 0 => h as HANDLE,
            _ => return Err("invalid WinHandle for duplicate_handle".into()),
        };
        let mut dst: HANDLE = std::ptr::null_mut();
        let proc_h = unsafe { GetCurrentProcess() };
        let ok = unsafe {
            DuplicateHandle(proc_h, src, proc_h, &mut dst, 0, 0, DUPLICATE_SAME_ACCESS)
        };
        if ok == 0 || dst.is_null() {
            return Err(format!("DuplicateHandle failed: err {}", unsafe { GetLastError() }));
        }
        Ok(SharedHandle::WinHandle(dst as usize))
    }

    fn close_handle(&self, handle: SharedHandle) {
        if let SharedHandle::WinHandle(h) = handle {
            if h != 0 {
                unsafe { CloseHandle(h as HANDLE) };
            }
        }
    }
}
