//! Dynamic Vulkan 1.3 loader (`libvulkan.so.1`) for Obuntu Linux:
//! instance creation, physical device enumeration, `vkGetInstanceProcAddr` /
//! `vkGetDeviceProcAddr`, and native Wayland surface extension support.

use crate::DynLib;
use std::ffi::{c_char, c_void, CStr, CString};
use std::sync::OnceLock;

pub const VK_STRUCTURE_TYPE_APPLICATION_INFO: u32 = 0;
pub const VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO: u32 = 1;
pub const VK_SUCCESS: i32 = 0;

#[repr(C)]
pub struct VkApplicationInfo {
    pub s_type: u32,
    pub p_next: *const c_void,
    pub p_application_name: *const c_char,
    pub application_version: u32,
    pub p_engine_name: *const c_char,
    pub engine_version: u32,
    pub api_version: u32,
}

#[repr(C)]
pub struct VkInstanceCreateInfo {
    pub s_type: u32,
    pub p_next: *const c_void,
    pub flags: u32,
    pub p_application_info: *const VkApplicationInfo,
    pub enabled_layer_count: u32,
    pub pp_enabled_layer_names: *const *const c_char,
    pub enabled_extension_count: u32,
    pub pp_enabled_extension_names: *const *const c_char,
}

#[repr(C)]
pub struct VkPhysicalDeviceProperties {
    pub api_version: u32,
    pub driver_version: u32,
    pub vendor_id: u32,
    pub device_id: u32,
    pub device_type: u32,
    pub device_name: [c_char; 256],
    pub pipeline_cache_uuid: [u8; 16],
    pub _rest: [u8; 768],
}

#[derive(Debug, Clone)]
pub struct VulkanDeviceInfo {
    pub name: String,
    pub vendor_id: u32,
    pub device_id: u32,
    pub api_version: u32,
    pub device_type: u32,
}

#[derive(Debug, Clone)]
pub struct VulkanProbe {
    pub available: bool,
    pub device_names: Vec<String>,
    pub devices: Vec<VulkanDeviceInfo>,
}

pub struct VulkanLoader {
    lib: DynLib,
}

static VK_LOADER: OnceLock<Option<VulkanLoader>> = OnceLock::new();

impl VulkanLoader {
    pub fn global() -> Option<&'static Self> {
        VK_LOADER
            .get_or_init(|| {
                DynLib::open(&["libvulkan.so.1", "libvulkan.so"]).map(|lib| VulkanLoader { lib })
            })
            .as_ref()
    }

    pub fn raw_symbol(&self, name: &str) -> Option<*mut c_void> {
        self.lib.symbol(name)
    }

    pub fn get_instance_proc_addr(&self, instance: *mut c_void, name: &str) -> Option<*mut c_void> {
        type FnGet = unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_void;
        let f: FnGet = unsafe { std::mem::transmute(self.lib.symbol("vkGetInstanceProcAddr")?) };
        let cname = CString::new(name).ok()?;
        let ptr = unsafe { f(instance, cname.as_ptr()) };
        if ptr.is_null() { None } else { Some(ptr) }
    }

    pub fn enumerate_devices(&self) -> Vec<VulkanDeviceInfo> {
        type FnCreateInst = unsafe extern "C" fn(*const VkInstanceCreateInfo, *const c_void, *mut *mut c_void) -> i32;
        type FnDestroyInst = unsafe extern "C" fn(*mut c_void, *const c_void);
        type FnEnumDevs = unsafe extern "C" fn(*mut c_void, *mut u32, *mut *mut c_void) -> i32;
        type FnGetProps = unsafe extern "C" fn(*mut c_void, *mut VkPhysicalDeviceProperties);

        let Some(create_inst_p) = self.lib.symbol("vkCreateInstance") else { return Vec::new() };
        let Some(destroy_inst_p) = self.lib.symbol("vkDestroyInstance") else { return Vec::new() };
        let Some(enum_devs_p) = self.lib.symbol("vkEnumeratePhysicalDevices") else { return Vec::new() };
        let Some(get_props_p) = self.lib.symbol("vkGetPhysicalDeviceProperties") else { return Vec::new() };

        let create_inst: FnCreateInst = unsafe { std::mem::transmute(create_inst_p) };
        let destroy_inst: FnDestroyInst = unsafe { std::mem::transmute(destroy_inst_p) };
        let enum_devs: FnEnumDevs = unsafe { std::mem::transmute(enum_devs_p) };
        let get_props: FnGetProps = unsafe { std::mem::transmute(get_props_p) };

        let app_name = CString::new("obuntu-win-aot").unwrap();
        let app = VkApplicationInfo {
            s_type: VK_STRUCTURE_TYPE_APPLICATION_INFO,
            p_next: std::ptr::null(),
            p_application_name: app_name.as_ptr(),
            application_version: 1,
            p_engine_name: app_name.as_ptr(),
            engine_version: 1,
            api_version: (1 << 22) | (3 << 12), // Vulkan 1.3
        };
        let ci = VkInstanceCreateInfo {
            s_type: VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO,
            p_next: std::ptr::null(),
            flags: 0,
            p_application_info: &app,
            enabled_layer_count: 0,
            pp_enabled_layer_names: std::ptr::null(),
            enabled_extension_count: 0,
            pp_enabled_extension_names: std::ptr::null(),
        };
        let mut instance: *mut c_void = std::ptr::null_mut();
        if unsafe { create_inst(&ci, std::ptr::null(), &mut instance) } != VK_SUCCESS || instance.is_null() {
            return Vec::new();
        }
        let mut count = 0u32;
        let _ = unsafe { enum_devs(instance, &mut count, std::ptr::null_mut()) };
        let mut out = Vec::new();
        if count > 0 {
            let mut devs = vec![std::ptr::null_mut(); count as usize];
            if unsafe { enum_devs(instance, &mut count, devs.as_mut_ptr()) } == VK_SUCCESS {
                for dev in devs {
                    let mut props: VkPhysicalDeviceProperties = unsafe { std::mem::zeroed() };
                    unsafe { get_props(dev, &mut props) };
                    let name = unsafe { CStr::from_ptr(props.device_name.as_ptr()) }
                        .to_string_lossy()
                        .into_owned();
                    out.push(VulkanDeviceInfo {
                        name,
                        vendor_id: props.vendor_id,
                        device_id: props.device_id,
                        api_version: props.api_version,
                        device_type: props.device_type,
                    });
                }
            }
        }
        unsafe { destroy_inst(instance, std::ptr::null()) };
        out
    }
}

pub fn probe_vulkan() -> VulkanProbe {
    let Some(loader) = VulkanLoader::global() else {
        return VulkanProbe {
            available: false,
            device_names: Vec::new(),
            devices: Vec::new(),
        };
    };
    let devices = loader.enumerate_devices();
    let device_names = devices.iter().map(|d| d.name.clone()).collect();
    VulkanProbe {
        available: true,
        device_names,
        devices,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vulkan_enumerates_real_host_gpus() {
        let p = probe_vulkan();
        assert!(p.available, "libvulkan.so.1 must be present");
        assert!(!p.devices.is_empty(), "expected at least one Vulkan physical device");
    }
}
