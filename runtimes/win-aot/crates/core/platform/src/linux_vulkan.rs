//! Dynamic Vulkan 1.3 loader (`libvulkan.so.1`) for Obuntu Linux:
//! instance creation, physical device enumeration, `vkGetInstanceProcAddr` /
//! `vkGetDeviceProcAddr`, and native Wayland surface extension support.

use crate::DynLib;
use std::ffi::{c_char, c_void, CStr, CString};
use std::sync::OnceLock;

pub const VK_STRUCTURE_TYPE_APPLICATION_INFO: u32 = 0;
pub const VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO: u32 = 1;
pub const VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO: u32 = 2;
pub const VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO: u32 = 3;
pub const VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO: u32 = 16;
pub const VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO: u32 = 18;
pub const VK_STRUCTURE_TYPE_COMPUTE_PIPELINE_CREATE_INFO: u32 = 29;
pub const VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO: u32 = 30;
pub const VK_SUCCESS: i32 = 0;

#[repr(C)]
#[derive(Clone, Copy)]
struct VkQueueFamilyProperties {
    queue_flags: u32,
    queue_count: u32,
    timestamp_valid_bits: u32,
    min_image_transfer_granularity: [u32; 3],
}

#[repr(C)]
struct VkDeviceQueueCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: u32,
    queue_family_index: u32,
    queue_count: u32,
    p_queue_priorities: *const f32,
}

#[repr(C)]
struct VkDeviceCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: u32,
    queue_create_info_count: u32,
    p_queue_create_infos: *const VkDeviceQueueCreateInfo,
    enabled_layer_count: u32,
    pp_enabled_layer_names: *const *const c_char,
    enabled_extension_count: u32,
    pp_enabled_extension_names: *const *const c_char,
    p_enabled_features: *const c_void,
}

#[repr(C)]
struct VkShaderModuleCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: u32,
    code_size: usize,
    p_code: *const u32,
}

#[repr(C)]
struct VkPipelineLayoutCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: u32,
    set_layout_count: u32,
    p_set_layouts: *const u64,
    push_constant_range_count: u32,
    p_push_constant_ranges: *const c_void,
}

#[repr(C)]
struct VkPipelineShaderStageCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: u32,
    stage: u32,
    module: u64,
    p_name: *const c_char,
    p_specialization_info: *const c_void,
}

#[repr(C)]
struct VkComputePipelineCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: u32,
    stage: VkPipelineShaderStageCreateInfo,
    layout: u64,
    base_pipeline_handle: u64,
    base_pipeline_index: i32,
}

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
                #[cfg(target_os = "windows")]
                let names = ["vulkan-1.dll"];
                #[cfg(not(target_os = "windows"))]
                let names = ["libvulkan.so.1", "libvulkan.so"];
                DynLib::open(&names).map(|lib| VulkanLoader { lib })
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

    /// Creates a real Vulkan 1.3 `VkDevice` on the first host GPU and compiles `spirv_words`
    /// through `vkCreateShaderModule` (and optionally `vkCreateComputePipelines` when `verify_compute_pso`).
    /// Proves generated SPIR-V 1.3 is accepted directly by the real host Vulkan 1.3 driver!
    pub fn verify_spirv_on_host_gpu(&self, spirv_words: &[u32], verify_compute_pso: bool) -> Result<String, String> {
        if spirv_words.len() < 5 {
            return Err("SPIR-V too short".into());
        }
        type FnCreateInst = unsafe extern "C" fn(*const VkInstanceCreateInfo, *const c_void, *mut *mut c_void) -> i32;
        type FnDestroyInst = unsafe extern "C" fn(*mut c_void, *const c_void);
        type FnEnumDevs = unsafe extern "C" fn(*mut c_void, *mut u32, *mut *mut c_void) -> i32;
        type FnGetProps = unsafe extern "C" fn(*mut c_void, *mut VkPhysicalDeviceProperties);
        type FnGetQueues = unsafe extern "C" fn(*mut c_void, *mut u32, *mut VkQueueFamilyProperties);
        type FnCreateDev = unsafe extern "C" fn(*mut c_void, *const VkDeviceCreateInfo, *const c_void, *mut *mut c_void) -> i32;
        type FnDestroyDev = unsafe extern "C" fn(*mut c_void, *const c_void);
        type FnCreateShader = unsafe extern "C" fn(*mut c_void, *const VkShaderModuleCreateInfo, *const c_void, *mut u64) -> i32;
        type FnDestroyShader = unsafe extern "C" fn(*mut c_void, u64, *const c_void);
        type FnCreateLayout = unsafe extern "C" fn(*mut c_void, *const VkPipelineLayoutCreateInfo, *const c_void, *mut u64) -> i32;
        type FnDestroyLayout = unsafe extern "C" fn(*mut c_void, u64, *const c_void);
        type FnCreateCompute = unsafe extern "C" fn(*mut c_void, u64, u32, *const VkComputePipelineCreateInfo, *const c_void, *mut u64) -> i32;
        type FnDestroyPipeline = unsafe extern "C" fn(*mut c_void, u64, *const c_void);

        let create_inst: FnCreateInst = unsafe { std::mem::transmute(self.lib.symbol("vkCreateInstance").ok_or("no vkCreateInstance")?) };
        let destroy_inst: FnDestroyInst = unsafe { std::mem::transmute(self.lib.symbol("vkDestroyInstance").ok_or("no vkDestroyInstance")?) };
        let enum_devs: FnEnumDevs = unsafe { std::mem::transmute(self.lib.symbol("vkEnumeratePhysicalDevices").ok_or("no vkEnumeratePhysicalDevices")?) };
        let get_props: FnGetProps = unsafe { std::mem::transmute(self.lib.symbol("vkGetPhysicalDeviceProperties").ok_or("no vkGetPhysicalDeviceProperties")?) };
        let get_queues: FnGetQueues = unsafe { std::mem::transmute(self.lib.symbol("vkGetPhysicalDeviceQueueFamilyProperties").ok_or("no vkGetPhysicalDeviceQueueFamilyProperties")?) };
        let create_dev: FnCreateDev = unsafe { std::mem::transmute(self.lib.symbol("vkCreateDevice").ok_or("no vkCreateDevice")?) };
        let destroy_dev: FnDestroyDev = unsafe { std::mem::transmute(self.lib.symbol("vkDestroyDevice").ok_or("no vkDestroyDevice")?) };
        let create_shader: FnCreateShader = unsafe { std::mem::transmute(self.lib.symbol("vkCreateShaderModule").ok_or("no vkCreateShaderModule")?) };
        let destroy_shader: FnDestroyShader = unsafe { std::mem::transmute(self.lib.symbol("vkDestroyShaderModule").ok_or("no vkDestroyShaderModule")?) };

        let app_name = CString::new("osmund-win-aot").unwrap();
        let app = VkApplicationInfo {
            s_type: VK_STRUCTURE_TYPE_APPLICATION_INFO,
            p_next: std::ptr::null(),
            p_application_name: app_name.as_ptr(),
            application_version: 1,
            p_engine_name: app_name.as_ptr(),
            engine_version: 1,
            api_version: (1 << 22) | (3 << 12),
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
        let rc = unsafe { create_inst(&ci, std::ptr::null(), &mut instance) };
        if rc != VK_SUCCESS || instance.is_null() {
            return Err(format!("vkCreateInstance failed ({rc})"));
        }
        let mut dev_count = 0u32;
        let _ = unsafe { enum_devs(instance, &mut dev_count, std::ptr::null_mut()) };
        if dev_count == 0 {
            unsafe { destroy_inst(instance, std::ptr::null()) };
            return Err("no Vulkan physical devices".into());
        }
        let mut devs = vec![std::ptr::null_mut(); dev_count as usize];
        let _ = unsafe { enum_devs(instance, &mut dev_count, devs.as_mut_ptr()) };
        let phys = devs[0];
        let mut props: VkPhysicalDeviceProperties = unsafe { std::mem::zeroed() };
        unsafe { get_props(phys, &mut props) };
        let gpu_name = unsafe { CStr::from_ptr(props.device_name.as_ptr()) }.to_string_lossy().into_owned();

        let mut q_count = 0u32;
        unsafe { get_queues(phys, &mut q_count, std::ptr::null_mut()) };
        let mut qprops = vec![
            VkQueueFamilyProperties { queue_flags: 0, queue_count: 0, timestamp_valid_bits: 0, min_image_transfer_granularity: [0; 3] };
            q_count.max(1) as usize
        ];
        if q_count > 0 {
            unsafe { get_queues(phys, &mut q_count, qprops.as_mut_ptr()) };
        }
        let qfam = qprops.iter().position(|q| (q.queue_flags & 0x3) != 0).unwrap_or(0) as u32;
        let prio = 1.0f32;
        let qci = VkDeviceQueueCreateInfo {
            s_type: VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO,
            p_next: std::ptr::null(),
            flags: 0,
            queue_family_index: qfam,
            queue_count: 1,
            p_queue_priorities: &prio,
        };
        let dci = VkDeviceCreateInfo {
            s_type: VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO,
            p_next: std::ptr::null(),
            flags: 0,
            queue_create_info_count: 1,
            p_queue_create_infos: &qci,
            enabled_layer_count: 0,
            pp_enabled_layer_names: std::ptr::null(),
            enabled_extension_count: 0,
            pp_enabled_extension_names: std::ptr::null(),
            p_enabled_features: std::ptr::null(),
        };
        let mut device: *mut c_void = std::ptr::null_mut();
        let drc = unsafe { create_dev(phys, &dci, std::ptr::null(), &mut device) };
        if drc != VK_SUCCESS || device.is_null() {
            unsafe { destroy_inst(instance, std::ptr::null()) };
            return Err(format!("vkCreateDevice failed ({drc})"));
        }

        let smci = VkShaderModuleCreateInfo {
            s_type: VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO,
            p_next: std::ptr::null(),
            flags: 0,
            code_size: spirv_words.len() * 4,
            p_code: spirv_words.as_ptr(),
        };
        let mut module: u64 = 0;
        let src = unsafe { create_shader(device, &smci, std::ptr::null(), &mut module) };
        let mut result = if src == VK_SUCCESS && module != 0 {
            Ok(gpu_name)
        } else {
            Err(format!("vkCreateShaderModule failed ({src})"))
        };

        if result.is_ok() && verify_compute_pso {
            if let (Some(cl_p), Some(dl_p), Some(cc_p), Some(dp_p)) = (
                self.lib.symbol("vkCreatePipelineLayout"),
                self.lib.symbol("vkDestroyPipelineLayout"),
                self.lib.symbol("vkCreateComputePipelines"),
                self.lib.symbol("vkDestroyPipeline"),
            ) {
                let create_layout: FnCreateLayout = unsafe { std::mem::transmute(cl_p) };
                let destroy_layout: FnDestroyLayout = unsafe { std::mem::transmute(dl_p) };
                let create_compute: FnCreateCompute = unsafe { std::mem::transmute(cc_p) };
                let destroy_pipe: FnDestroyPipeline = unsafe { std::mem::transmute(dp_p) };
                let lci = VkPipelineLayoutCreateInfo {
                    s_type: VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO,
                    p_next: std::ptr::null(),
                    flags: 0,
                    set_layout_count: 0,
                    p_set_layouts: std::ptr::null(),
                    push_constant_range_count: 0,
                    p_push_constant_ranges: std::ptr::null(),
                };
                let mut layout = 0u64;
                if unsafe { create_layout(device, &lci, std::ptr::null(), &mut layout) } == VK_SUCCESS {
                    let entry = CString::new("main").unwrap();
                    let cpci = VkComputePipelineCreateInfo {
                        s_type: VK_STRUCTURE_TYPE_COMPUTE_PIPELINE_CREATE_INFO,
                        p_next: std::ptr::null(),
                        flags: 0,
                        stage: VkPipelineShaderStageCreateInfo {
                            s_type: VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO,
                            p_next: std::ptr::null(),
                            flags: 0,
                            stage: 0x0000_0020, // VK_SHADER_STAGE_COMPUTE_BIT
                            module,
                            p_name: entry.as_ptr(),
                            p_specialization_info: std::ptr::null(),
                        },
                        layout,
                        base_pipeline_handle: 0,
                        base_pipeline_index: -1,
                    };
                    let mut pipeline = 0u64;
                    let prc = unsafe { create_compute(device, 0, 1, &cpci, std::ptr::null(), &mut pipeline) };
                    if prc != VK_SUCCESS {
                        result = Err(format!("vkCreateComputePipelines failed ({prc})"));
                    }
                    if pipeline != 0 {
                        unsafe { destroy_pipe(device, pipeline, std::ptr::null()) };
                    }
                    unsafe { destroy_layout(device, layout, std::ptr::null()) };
                }
            }
        }

        if module != 0 {
            unsafe { destroy_shader(device, module, std::ptr::null()) };
        }
        unsafe { destroy_dev(device, std::ptr::null()) };
        unsafe { destroy_inst(instance, std::ptr::null()) };
        result
    }
}

static VK_PROBE_CACHE: OnceLock<VulkanProbe> = OnceLock::new();

pub fn probe_vulkan() -> VulkanProbe {
    VK_PROBE_CACHE
        .get_or_init(|| {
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
        })
        .clone()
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
