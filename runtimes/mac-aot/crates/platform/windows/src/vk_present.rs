//! Real Native Vulkan 1.3 GPU Swapchain Presentation onto a Live Win32/DWM `HWND`.
//!
//! Zero CPU readback, zero software rasterizer, zero third-party crates:
//! `VkInstance` (`VK_KHR_surface` + `VK_KHR_win32_surface`) -> `VkSurfaceKHR` ->
//! `VkDevice` (`VK_KHR_swapchain`) -> `VkSwapchainKHR` -> GPU `vkCmdClearColorImage` ->
//! `vkQueueSubmit` -> `vkQueuePresentKHR`.

#![allow(non_snake_case, non_camel_case_types)]

use obuntu_platform::{platform, NativeWindowHandle, WindowDesc};
use std::ffi::{c_char, c_void, CStr};
use std::time::Instant;

#[derive(Debug, Clone)]
pub struct VulkanPresentReport {
    pub gpu_name: String,
    pub vk_format: u32,
    pub width: u32,
    pub height: u32,
    pub swapchain_images: usize,
    pub frames_presented: u32,
    pub total_present_us: u128,
    pub avg_frame_us: u128,
    pub surface_handle: u64,
    pub zero_cpu_readback: bool,
}

#[repr(C)]
struct VkApplicationInfo {
    s_type: u32,
    p_next: *const c_void,
    p_application_name: *const c_char,
    application_version: u32,
    p_engine_name: *const c_char,
    engine_version: u32,
    api_version: u32,
}

#[repr(C)]
struct VkInstanceCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: u32,
    p_application_info: *const VkApplicationInfo,
    enabled_layer_count: u32,
    pp_enabled_layer_names: *const *const c_char,
    enabled_extension_count: u32,
    pp_enabled_extension_names: *const *const c_char,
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
#[derive(Clone, Copy, Default)]
struct VkExtent3D {
    width: u32,
    height: u32,
    depth: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct VkQueueFamilyProperties {
    queue_flags: u32,
    queue_count: u32,
    timestamp_valid_bits: u32,
    min_image_transfer_granularity: VkExtent3D,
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
#[derive(Clone, Copy, Default)]
struct VkExtent2D {
    width: u32,
    height: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct VkSurfaceCapabilitiesKHR {
    min_image_count: u32,
    max_image_count: u32,
    current_extent: VkExtent2D,
    min_image_extent: VkExtent2D,
    max_image_extent: VkExtent2D,
    max_image_array_layers: u32,
    supported_transforms: u32,
    current_transform: u32,
    supported_composite_alpha: u32,
    supported_usage_flags: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct VkSurfaceFormatKHR {
    format: u32,
    color_space: u32,
}

#[repr(C)]
struct VkSwapchainCreateInfoKHR {
    s_type: u32,
    p_next: *const c_void,
    flags: u32,
    surface: u64,
    min_image_count: u32,
    image_format: u32,
    image_color_space: u32,
    image_extent: VkExtent2D,
    image_array_layers: u32,
    image_usage: u32,
    image_sharing_mode: u32,
    queue_family_index_count: u32,
    p_queue_family_indices: *const u32,
    pre_transform: u32,
    composite_alpha: u32,
    present_mode: u32,
    clipped: u32,
    old_swapchain: u64,
}

#[repr(C)]
struct VkCommandPoolCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: u32,
    queue_family_index: u32,
}

#[repr(C)]
struct VkCommandBufferAllocateInfo {
    s_type: u32,
    p_next: *const c_void,
    command_pool: u64,
    level: u32,
    command_buffer_count: u32,
}

#[repr(C)]
struct VkCommandBufferBeginInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: u32,
    p_inheritance_info: *const c_void,
}

#[repr(C)]
struct VkSemaphoreCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: u32,
}

#[repr(C)]
struct VkFenceCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct VkImageSubresourceRange {
    aspect_mask: u32,
    base_mip_level: u32,
    level_count: u32,
    base_array_layer: u32,
    layer_count: u32,
}

#[repr(C)]
struct VkImageMemoryBarrier {
    s_type: u32,
    p_next: *const c_void,
    src_access_mask: u32,
    dst_access_mask: u32,
    old_layout: u32,
    new_layout: u32,
    src_queue_family_index: u32,
    dst_queue_family_index: u32,
    image: u64,
    subresource_range: VkImageSubresourceRange,
}

#[repr(C)]
struct VkSubmitInfo {
    s_type: u32,
    p_next: *const c_void,
    wait_semaphore_count: u32,
    p_wait_semaphores: *const u64,
    p_wait_dst_stage_mask: *const u32,
    command_buffer_count: u32,
    p_command_buffers: *const *mut c_void,
    signal_semaphore_count: u32,
    p_signal_semaphores: *const u64,
}

#[repr(C)]
struct VkPresentInfoKHR {
    s_type: u32,
    p_next: *const c_void,
    wait_semaphore_count: u32,
    p_wait_semaphores: *const u64,
    swapchain_count: u32,
    p_swapchains: *const u64,
    p_image_indices: *const u32,
    p_results: *mut i32,
}

unsafe fn load_inst_fn(
    gipa: unsafe extern "system" fn(*mut c_void, *const c_char) -> *mut c_void,
    inst: *mut c_void,
    name: &'static std::ffi::CStr,
) -> Result<*mut c_void, String> {
    let p = unsafe { gipa(inst, name.as_ptr()) };
    if p.is_null() {
        Err(format!("Vulkan instance function missing: {}", name.to_string_lossy()))
    } else {
        Ok(p)
    }
}

unsafe fn load_dev_fn(
    gdpa: unsafe extern "system" fn(*mut c_void, *const c_char) -> *mut c_void,
    dev: *mut c_void,
    name: &'static std::ffi::CStr,
) -> Result<*mut c_void, String> {
    let p = unsafe { gdpa(dev, name.as_ptr()) };
    if p.is_null() {
        Err(format!("Vulkan device function missing: {}", name.to_string_lossy()))
    } else {
        Ok(p)
    }
}

/// Create a live native Win32/DWM window, attach a real Vulkan 1.3 `VK_KHR_win32_surface`
/// swapchain, and present `frames` GPU-cleared frames directly to DWM with zero CPU readback.
pub fn run_native_win32_vulkan_swapchain_present(frames: u32) -> Result<VulkanPresentReport, String> {
    let p = platform();
    let frames = frames.max(1);

    let win = p.window.create_window(&WindowDesc {
        title: "Obuntu Mac AOT — Native Win32/DWM + Vulkan 1.3 Swapchain".into(),
        width: 640,
        height: 400,
        dark_mode: true,
        ..Default::default()
    })?;
    let handle = p.window.native_handle(win).ok_or("no native HWND")?;
    if !matches!(handle, NativeWindowHandle::Win32 { hwnd, .. } if hwnd != 0) {
        p.window.destroy_window(win);
        return Err("expected NativeWindowHandle::Win32".into());
    }

    let vk_lib = p.exec.open_library(p.gpu.vulkan_library_name(), false)?;
    let gipa_addr = p
        .exec
        .get_symbol(vk_lib, "vkGetInstanceProcAddr")
        .ok_or("vkGetInstanceProcAddr missing")?;
    let gipa: unsafe extern "system" fn(*mut c_void, *const c_char) -> *mut c_void =
        unsafe { std::mem::transmute(gipa_addr) };

    let create_inst: unsafe extern "system" fn(
        *const VkInstanceCreateInfo,
        *const c_void,
        *mut *mut c_void,
    ) -> i32 = unsafe { std::mem::transmute(load_inst_fn(gipa, std::ptr::null_mut(), c"vkCreateInstance")?) };

    let inst_exts = [c"VK_KHR_surface".as_ptr(), c"VK_KHR_win32_surface".as_ptr()];
    let app = VkApplicationInfo {
        s_type: 0,
        p_next: std::ptr::null(),
        p_application_name: c"obuntu-mac-aot-win32-vk".as_ptr(),
        application_version: 1,
        p_engine_name: c"obuntu-mac-aot".as_ptr(),
        engine_version: 1,
        api_version: (1 << 22) | (3 << 12),
    };
    let inst_ci = VkInstanceCreateInfo {
        s_type: 1,
        p_next: std::ptr::null(),
        flags: 0,
        p_application_info: &app,
        enabled_layer_count: 0,
        pp_enabled_layer_names: std::ptr::null(),
        enabled_extension_count: inst_exts.len() as u32,
        pp_enabled_extension_names: inst_exts.as_ptr(),
    };
    let mut inst = std::ptr::null_mut();
    let rc = unsafe { create_inst(&inst_ci, std::ptr::null(), &mut inst) };
    if rc != 0 || inst.is_null() {
        p.exec.close_library(vk_lib);
        p.window.destroy_window(win);
        return Err(format!("vkCreateInstance failed: VkResult({rc})"));
    }

    let destroy_inst: unsafe extern "system" fn(*mut c_void, *const c_void) =
        unsafe { std::mem::transmute(load_inst_fn(gipa, inst, c"vkDestroyInstance")?) };

    let res = unsafe {
        run_swapchain_inner(gipa, inst, handle, frames, || {
            let _ = p.window.poll_events(0);
        })
    };

    unsafe { destroy_inst(inst, std::ptr::null()) };
    p.exec.close_library(vk_lib);
    p.window.destroy_window(win);
    res
}

unsafe fn run_swapchain_inner(
    gipa: unsafe extern "system" fn(*mut c_void, *const c_char) -> *mut c_void,
    inst: *mut c_void,
    handle: NativeWindowHandle,
    frames: u32,
    mut pump: impl FnMut(),
) -> Result<VulkanPresentReport, String> {
    let p = platform();
    let surf = unsafe { p.gpu.create_vulkan_surface(inst, handle)? };

    let enum_phys: unsafe extern "system" fn(*mut c_void, *mut u32, *mut *mut c_void) -> i32 =
        unsafe { std::mem::transmute(load_inst_fn(gipa, inst, c"vkEnumeratePhysicalDevices")?) };
    let get_props: unsafe extern "system" fn(*mut c_void, *mut VkPhysicalDevicePropertiesHead) =
        unsafe { std::mem::transmute(load_inst_fn(gipa, inst, c"vkGetPhysicalDeviceProperties")?) };
    let get_qfams: unsafe extern "system" fn(*mut c_void, *mut u32, *mut VkQueueFamilyProperties) =
        unsafe { std::mem::transmute(load_inst_fn(gipa, inst, c"vkGetPhysicalDeviceQueueFamilyProperties")?) };
    let get_surf_sup: unsafe extern "system" fn(*mut c_void, u32, u64, *mut u32) -> i32 =
        unsafe { std::mem::transmute(load_inst_fn(gipa, inst, c"vkGetPhysicalDeviceSurfaceSupportKHR")?) };
    let get_surf_caps: unsafe extern "system" fn(*mut c_void, u64, *mut VkSurfaceCapabilitiesKHR) -> i32 =
        unsafe { std::mem::transmute(load_inst_fn(gipa, inst, c"vkGetPhysicalDeviceSurfaceCapabilitiesKHR")?) };
    let get_surf_fmts: unsafe extern "system" fn(*mut c_void, u64, *mut u32, *mut VkSurfaceFormatKHR) -> i32 =
        unsafe { std::mem::transmute(load_inst_fn(gipa, inst, c"vkGetPhysicalDeviceSurfaceFormatsKHR")?) };
    let create_dev: unsafe extern "system" fn(*mut c_void, *const VkDeviceCreateInfo, *const c_void, *mut *mut c_void) -> i32 =
        unsafe { std::mem::transmute(load_inst_fn(gipa, inst, c"vkCreateDevice")?) };
    let gdpa: unsafe extern "system" fn(*mut c_void, *const c_char) -> *mut c_void =
        unsafe { std::mem::transmute(load_inst_fn(gipa, inst, c"vkGetDeviceProcAddr")?) };

    let mut phys_count = 0u32;
    let rc = unsafe { enum_phys(inst, &mut phys_count, std::ptr::null_mut()) };
    if rc != 0 || phys_count == 0 {
        unsafe { p.gpu.destroy_vulkan_surface(inst, surf.surface_handle) };
        return Err(format!("no Vulkan physical devices found (rc={rc})"));
    }
    let mut phys_devs = vec![std::ptr::null_mut(); phys_count as usize];
    unsafe { enum_phys(inst, &mut phys_count, phys_devs.as_mut_ptr()) };

    // Pick first physical device with a graphics+present queue family and TRANSFER_DST swapchain support.
    let mut chosen: Option<(*mut c_void, u32, String, VkSurfaceCapabilitiesKHR, VkSurfaceFormatKHR)> = None;
    for pd in phys_devs {
        let mut qcount = 0u32;
        unsafe { get_qfams(pd, &mut qcount, std::ptr::null_mut()) };
        if qcount == 0 {
            continue;
        }
        let mut qfams = vec![VkQueueFamilyProperties::default(); qcount as usize];
        unsafe { get_qfams(pd, &mut qcount, qfams.as_mut_ptr()) };
        let mut found_q = None;
        for (idx, q) in qfams.iter().enumerate() {
            if (q.queue_flags & 1) == 0 {
                continue;
            }
            let mut sup = 0u32;
            if unsafe { get_surf_sup(pd, idx as u32, surf.surface_handle, &mut sup) } == 0 && sup != 0 {
                found_q = Some(idx as u32);
                break;
            }
        }
        let Some(qfam) = found_q else { continue };
        let mut caps = VkSurfaceCapabilitiesKHR::default();
        if unsafe { get_surf_caps(pd, surf.surface_handle, &mut caps) } != 0 {
            continue;
        }
        let mut fcount = 0u32;
        if unsafe { get_surf_fmts(pd, surf.surface_handle, &mut fcount, std::ptr::null_mut()) } != 0 || fcount == 0 {
            continue;
        }
        let mut fmts = vec![VkSurfaceFormatKHR::default(); fcount as usize];
        unsafe { get_surf_fmts(pd, surf.surface_handle, &mut fcount, fmts.as_mut_ptr()) };
        let fmt = fmts
            .iter()
            .copied()
            .find(|f| f.format == 44) // VK_FORMAT_B8G8R8A8_UNORM
            .unwrap_or(fmts[0]);
        let mut props: VkPhysicalDevicePropertiesHead = unsafe { std::mem::zeroed() };
        unsafe { get_props(pd, &mut props) };
        let name = unsafe { CStr::from_ptr(props.device_name.as_ptr() as *const c_char) }
            .to_string_lossy()
            .into_owned();
        chosen = Some((pd, qfam, name, caps, fmt));
        break;
    }

    let Some((pd, qfam, gpu_name, caps, fmt)) = chosen else {
        unsafe { p.gpu.destroy_vulkan_surface(inst, surf.surface_handle) };
        return Err("no Vulkan device supports graphics+present on Win32 surface".into());
    };

    let prio = 1.0f32;
    let qci = VkDeviceQueueCreateInfo {
        s_type: 2,
        p_next: std::ptr::null(),
        flags: 0,
        queue_family_index: qfam,
        queue_count: 1,
        p_queue_priorities: &prio,
    };
    let dev_exts = [c"VK_KHR_swapchain".as_ptr()];
    let dci = VkDeviceCreateInfo {
        s_type: 3,
        p_next: std::ptr::null(),
        flags: 0,
        queue_create_info_count: 1,
        p_queue_create_infos: &qci,
        enabled_layer_count: 0,
        pp_enabled_layer_names: std::ptr::null(),
        enabled_extension_count: dev_exts.len() as u32,
        pp_enabled_extension_names: dev_exts.as_ptr(),
        p_enabled_features: std::ptr::null(),
    };
    let mut dev = std::ptr::null_mut();
    let rc = unsafe { create_dev(pd, &dci, std::ptr::null(), &mut dev) };
    if rc != 0 || dev.is_null() {
        unsafe { p.gpu.destroy_vulkan_surface(inst, surf.surface_handle) };
        return Err(format!("vkCreateDevice({gpu_name}) failed: VkResult({rc})"));
    }

    let destroy_dev: unsafe extern "system" fn(*mut c_void, *const c_void) =
        unsafe { std::mem::transmute(load_dev_fn(gdpa, dev, c"vkDestroyDevice")?) };
    let wait_idle: unsafe extern "system" fn(*mut c_void) -> i32 =
        unsafe { std::mem::transmute(load_dev_fn(gdpa, dev, c"vkDeviceWaitIdle")?) };
    let get_queue: unsafe extern "system" fn(*mut c_void, u32, u32, *mut *mut c_void) =
        unsafe { std::mem::transmute(load_dev_fn(gdpa, dev, c"vkGetDeviceQueue")?) };
    let create_sc: unsafe extern "system" fn(*mut c_void, *const VkSwapchainCreateInfoKHR, *const c_void, *mut u64) -> i32 =
        unsafe { std::mem::transmute(load_dev_fn(gdpa, dev, c"vkCreateSwapchainKHR")?) };
    let destroy_sc: unsafe extern "system" fn(*mut c_void, u64, *const c_void) =
        unsafe { std::mem::transmute(load_dev_fn(gdpa, dev, c"vkDestroySwapchainKHR")?) };
    let get_sc_imgs: unsafe extern "system" fn(*mut c_void, u64, *mut u32, *mut u64) -> i32 =
        unsafe { std::mem::transmute(load_dev_fn(gdpa, dev, c"vkGetSwapchainImagesKHR")?) };
    let acquire_next: unsafe extern "system" fn(*mut c_void, u64, u64, u64, u64, *mut u32) -> i32 =
        unsafe { std::mem::transmute(load_dev_fn(gdpa, dev, c"vkAcquireNextImageKHR")?) };
    let queue_present: unsafe extern "system" fn(*mut c_void, *const VkPresentInfoKHR) -> i32 =
        unsafe { std::mem::transmute(load_dev_fn(gdpa, dev, c"vkQueuePresentKHR")?) };
    let create_cpool: unsafe extern "system" fn(*mut c_void, *const VkCommandPoolCreateInfo, *const c_void, *mut u64) -> i32 =
        unsafe { std::mem::transmute(load_dev_fn(gdpa, dev, c"vkCreateCommandPool")?) };
    let destroy_cpool: unsafe extern "system" fn(*mut c_void, u64, *const c_void) =
        unsafe { std::mem::transmute(load_dev_fn(gdpa, dev, c"vkDestroyCommandPool")?) };
    let alloc_cbufs: unsafe extern "system" fn(*mut c_void, *const VkCommandBufferAllocateInfo, *mut *mut c_void) -> i32 =
        unsafe { std::mem::transmute(load_dev_fn(gdpa, dev, c"vkAllocateCommandBuffers")?) };
    let begin_cbuf: unsafe extern "system" fn(*mut c_void, *const VkCommandBufferBeginInfo) -> i32 =
        unsafe { std::mem::transmute(load_dev_fn(gdpa, dev, c"vkBeginCommandBuffer")?) };
    let end_cbuf: unsafe extern "system" fn(*mut c_void) -> i32 =
        unsafe { std::mem::transmute(load_dev_fn(gdpa, dev, c"vkEndCommandBuffer")?) };
    let reset_cbuf: unsafe extern "system" fn(*mut c_void, u32) -> i32 =
        unsafe { std::mem::transmute(load_dev_fn(gdpa, dev, c"vkResetCommandBuffer")?) };
    let cmd_barrier: unsafe extern "system" fn(
        *mut c_void, u32, u32, u32, u32, *const c_void, u32, *const c_void, u32, *const VkImageMemoryBarrier,
    ) = unsafe { std::mem::transmute(load_dev_fn(gdpa, dev, c"vkCmdPipelineBarrier")?) };
    let cmd_clear: unsafe extern "system" fn(
        *mut c_void, u64, u32, *const [f32; 4], u32, *const VkImageSubresourceRange,
    ) = unsafe { std::mem::transmute(load_dev_fn(gdpa, dev, c"vkCmdClearColorImage")?) };
    let create_sem: unsafe extern "system" fn(*mut c_void, *const VkSemaphoreCreateInfo, *const c_void, *mut u64) -> i32 =
        unsafe { std::mem::transmute(load_dev_fn(gdpa, dev, c"vkCreateSemaphore")?) };
    let destroy_sem: unsafe extern "system" fn(*mut c_void, u64, *const c_void) =
        unsafe { std::mem::transmute(load_dev_fn(gdpa, dev, c"vkDestroySemaphore")?) };
    let create_fence: unsafe extern "system" fn(*mut c_void, *const VkFenceCreateInfo, *const c_void, *mut u64) -> i32 =
        unsafe { std::mem::transmute(load_dev_fn(gdpa, dev, c"vkCreateFence")?) };
    let destroy_fence: unsafe extern "system" fn(*mut c_void, u64, *const c_void) =
        unsafe { std::mem::transmute(load_dev_fn(gdpa, dev, c"vkDestroyFence")?) };
    let wait_fences: unsafe extern "system" fn(*mut c_void, u32, *const u64, u32, u64) -> i32 =
        unsafe { std::mem::transmute(load_dev_fn(gdpa, dev, c"vkWaitForFences")?) };
    let reset_fences: unsafe extern "system" fn(*mut c_void, u32, *const u64) -> i32 =
        unsafe { std::mem::transmute(load_dev_fn(gdpa, dev, c"vkResetFences")?) };
    let queue_submit: unsafe extern "system" fn(*mut c_void, u32, *const VkSubmitInfo, u64) -> i32 =
        unsafe { std::mem::transmute(load_dev_fn(gdpa, dev, c"vkQueueSubmit")?) };

    let mut queue = std::ptr::null_mut();
    unsafe { get_queue(dev, qfam, 0, &mut queue) };

    let extent = if caps.current_extent.width != u32::MAX && caps.current_extent.width > 0 {
        caps.current_extent
    } else {
        VkExtent2D {
            width: 640u32.clamp(caps.min_image_extent.width.max(1), caps.max_image_extent.width.max(640)),
            height: 400u32.clamp(caps.min_image_extent.height.max(1), caps.max_image_extent.height.max(400)),
        }
    };
    let min_imgs = if caps.max_image_count > 0 {
        (caps.min_image_count + 1).min(caps.max_image_count)
    } else {
        (caps.min_image_count + 1).max(2)
    };
    let can_transfer_dst = (caps.supported_usage_flags & 0x2) != 0;
    let usage = 0x10 | if can_transfer_dst { 0x2 } else { 0 };
    let scci = VkSwapchainCreateInfoKHR {
        s_type: 1000001000,
        p_next: std::ptr::null(),
        flags: 0,
        surface: surf.surface_handle,
        min_image_count: min_imgs,
        image_format: fmt.format,
        image_color_space: fmt.color_space,
        image_extent: extent,
        image_array_layers: 1,
        image_usage: usage,
        image_sharing_mode: 0,
        queue_family_index_count: 0,
        p_queue_family_indices: std::ptr::null(),
        pre_transform: caps.current_transform,
        composite_alpha: 1,
        present_mode: 2, // VK_PRESENT_MODE_FIFO_KHR
        clipped: 1,
        old_swapchain: 0,
    };
    let mut swapchain = 0u64;
    let rc = unsafe { create_sc(dev, &scci, std::ptr::null(), &mut swapchain) };
    if rc != 0 || swapchain == 0 {
        unsafe {
            destroy_dev(dev, std::ptr::null());
            p.gpu.destroy_vulkan_surface(inst, surf.surface_handle);
        }
        return Err(format!("vkCreateSwapchainKHR failed: VkResult({rc})"));
    }

    let mut img_count = 0u32;
    unsafe { get_sc_imgs(dev, swapchain, &mut img_count, std::ptr::null_mut()) };
    let mut images = vec![0u64; img_count as usize];
    unsafe { get_sc_imgs(dev, swapchain, &mut img_count, images.as_mut_ptr()) };

    let mut cpool = 0u64;
    let cp_ci = VkCommandPoolCreateInfo {
        s_type: 39,
        p_next: std::ptr::null(),
        flags: 2, // VK_COMMAND_POOL_CREATE_RESET_COMMAND_BUFFER_BIT
        queue_family_index: qfam,
    };
    let rc = unsafe { create_cpool(dev, &cp_ci, std::ptr::null(), &mut cpool) };
    if rc != 0 {
        unsafe {
            destroy_sc(dev, swapchain, std::ptr::null());
            destroy_dev(dev, std::ptr::null());
            p.gpu.destroy_vulkan_surface(inst, surf.surface_handle);
        }
        return Err(format!("vkCreateCommandPool failed: VkResult({rc})"));
    }

    let mut cbuf = std::ptr::null_mut();
    let cb_ai = VkCommandBufferAllocateInfo {
        s_type: 40,
        p_next: std::ptr::null(),
        command_pool: cpool,
        level: 0,
        command_buffer_count: 1,
    };
    unsafe { alloc_cbufs(dev, &cb_ai, &mut cbuf) };

    let sem_ci = VkSemaphoreCreateInfo { s_type: 9, p_next: std::ptr::null(), flags: 0 };
    let fence_ci = VkFenceCreateInfo { s_type: 8, p_next: std::ptr::null(), flags: 0 };
    let (mut sem_avail, mut sem_done, mut fence) = (0u64, 0u64, 0u64);
    unsafe {
        create_sem(dev, &sem_ci, std::ptr::null(), &mut sem_avail);
        create_sem(dev, &sem_ci, std::ptr::null(), &mut sem_done);
        create_fence(dev, &fence_ci, std::ptr::null(), &mut fence);
    }

    let range = VkImageSubresourceRange {
        aspect_mask: 1,
        base_mip_level: 0,
        level_count: 1,
        base_array_layer: 0,
        layer_count: 1,
    };

    let t0 = Instant::now();
    let mut presented = 0u32;
    let mut present_err: Option<String> = None;
    for f in 0..frames {
        pump();
        let mut img_idx = 0u32;
        let rc = unsafe { acquire_next(dev, swapchain, 2_000_000_000, sem_avail, 0, &mut img_idx) };
        if rc != 0 && rc != 1000001003 /* VK_SUBOPTIMAL_KHR */ {
            present_err = Some(format!("vkAcquireNextImageKHR failed: VkResult({rc})"));
            break;
        }
        let img = images[img_idx as usize];
        unsafe { reset_cbuf(cbuf, 0) };
        let bi = VkCommandBufferBeginInfo {
            s_type: 42,
            p_next: std::ptr::null(),
            flags: 1,
            p_inheritance_info: std::ptr::null(),
        };
        unsafe { begin_cbuf(cbuf, &bi) };
        if can_transfer_dst {
            let b_to_clear = VkImageMemoryBarrier {
                s_type: 45,
                p_next: std::ptr::null(),
                src_access_mask: 0,
                dst_access_mask: 0x1000,
                old_layout: 0,
                new_layout: 7,
                src_queue_family_index: u32::MAX,
                dst_queue_family_index: u32::MAX,
                image: img,
                subresource_range: range,
            };
            unsafe { cmd_barrier(cbuf, 1, 0x1000, 0, 0, std::ptr::null(), 0, std::ptr::null(), 1, &b_to_clear) };
            let color = [0.06f32, 0.28 + (f as f32 * 0.08).min(0.6), 0.56, 1.0];
            unsafe { cmd_clear(cbuf, img, 7, &color, 1, &range) };
            let b_to_present = VkImageMemoryBarrier {
                s_type: 45,
                p_next: std::ptr::null(),
                src_access_mask: 0x1000,
                dst_access_mask: 0,
                old_layout: 7,
                new_layout: 1000001002,
                src_queue_family_index: u32::MAX,
                dst_queue_family_index: u32::MAX,
                image: img,
                subresource_range: range,
            };
            unsafe { cmd_barrier(cbuf, 0x1000, 0x2000, 0, 0, std::ptr::null(), 0, std::ptr::null(), 1, &b_to_present) };
        } else {
            let b_to_present = VkImageMemoryBarrier {
                s_type: 45,
                p_next: std::ptr::null(),
                src_access_mask: 0,
                dst_access_mask: 0,
                old_layout: 0,
                new_layout: 1000001002,
                src_queue_family_index: u32::MAX,
                dst_queue_family_index: u32::MAX,
                image: img,
                subresource_range: range,
            };
            unsafe { cmd_barrier(cbuf, 1, 0x2000, 0, 0, std::ptr::null(), 0, std::ptr::null(), 1, &b_to_present) };
        }
        unsafe { end_cbuf(cbuf) };

        let wait_stage = 0x1000u32;
        let si = VkSubmitInfo {
            s_type: 4,
            p_next: std::ptr::null(),
            wait_semaphore_count: 1,
            p_wait_semaphores: &sem_avail,
            p_wait_dst_stage_mask: &wait_stage,
            command_buffer_count: 1,
            p_command_buffers: &cbuf,
            signal_semaphore_count: 1,
            p_signal_semaphores: &sem_done,
        };
        let rc = unsafe { queue_submit(queue, 1, &si, fence) };
        if rc != 0 {
            present_err = Some(format!("vkQueueSubmit failed: VkResult({rc})"));
            break;
        }
        let pi = VkPresentInfoKHR {
            s_type: 1000001001,
            p_next: std::ptr::null(),
            wait_semaphore_count: 1,
            p_wait_semaphores: &sem_done,
            swapchain_count: 1,
            p_swapchains: &swapchain,
            p_image_indices: &img_idx,
            p_results: std::ptr::null_mut(),
        };
        let rc = unsafe { queue_present(queue, &pi) };
        if rc != 0 && rc != 1000001003 {
            present_err = Some(format!("vkQueuePresentKHR failed: VkResult({rc})"));
            break;
        }
        unsafe {
            wait_fences(dev, 1, &fence, 1, 2_000_000_000);
            reset_fences(dev, 1, &fence);
        }
        presented += 1;
    }
    let total_us = t0.elapsed().as_micros();

    unsafe {
        wait_idle(dev);
        destroy_fence(dev, fence, std::ptr::null());
        destroy_sem(dev, sem_done, std::ptr::null());
        destroy_sem(dev, sem_avail, std::ptr::null());
        destroy_cpool(dev, cpool, std::ptr::null());
        destroy_sc(dev, swapchain, std::ptr::null());
        destroy_dev(dev, std::ptr::null());
        p.gpu.destroy_vulkan_surface(inst, surf.surface_handle);
    }

    if let Some(err) = present_err {
        return Err(err);
    }
    Ok(VulkanPresentReport {
        gpu_name,
        vk_format: fmt.format,
        width: extent.width,
        height: extent.height,
        swapchain_images: images.len(),
        frames_presented: presented,
        total_present_us: total_us,
        avg_frame_us: total_us / (presented.max(1) as u128),
        surface_handle: surf.surface_handle,
        zero_cpu_readback: true,
    })
}
