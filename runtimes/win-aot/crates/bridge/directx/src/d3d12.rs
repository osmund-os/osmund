//! Direct3D 12 (`d3d12.dll`) COM Object Model, Command List Recorder/Executor,
//! Descriptor Heaps, Committed Resources, Fence Synchronization, and Pipeline Compilation
//! (zero external crates, zero `dyn` dispatch).

#![allow(non_snake_case, non_camel_case_types)]

#[obuntu_win_abi_macro::win_abi_mod]
mod __win_abi_impl {
use crate::raster::{RasterViewport, ScissorRect, TOPOLOGY_TRIANGLELIST};
use crate::shader::{compile_shader_to_spirv, CompiledSpirv, ShaderStage};
use crate::SwapChainObj;
use obuntu_win_runtime::handles::KernelObject;
use obuntu_win_runtime::WinRuntime;
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

const S_OK: i32 = 0;
const E_INVALIDARG: i32 = 0x8007_0057u32 as i32;

// ---------- D3D12 ABI Descriptors ----------

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D3d12CommandQueueDesc {
    pub ty: u32,
    pub priority: i32,
    pub flags: u32,
    pub node_mask: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D3d12DescriptorHeapDesc {
    pub ty: u32,
    pub num_descriptors: u32,
    pub flags: u32,
    pub node_mask: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D3d12ResourceDesc {
    pub dimension: u32,
    pub alignment: u64,
    pub width: u64,
    pub height: u32,
    pub depth_or_array_size: u16,
    pub mip_levels: u16,
    pub format: u32,
    pub sample_count: u32,
    pub sample_quality: u32,
    pub layout: u32,
    pub flags: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D3d12ShaderBytecode {
    pub p_shader_bytecode: *const u8,
    pub bytecode_length: usize,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct D3d12GraphicsPsoDesc {
    pub p_root_signature: *mut c_void,
    pub vs: D3d12ShaderBytecode,
    pub ps: D3d12ShaderBytecode,
    pub ds: D3d12ShaderBytecode,
    pub hs: D3d12ShaderBytecode,
    pub gs: D3d12ShaderBytecode,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct D3d12ComputePsoDesc {
    pub p_root_signature: *mut c_void,
    pub cs: D3d12ShaderBytecode,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D3d12CpuDescriptorHandle {
    pub ptr: usize,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D3d12GpuDescriptorHandle {
    pub ptr: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D3d12Viewport {
    pub top_left_x: f32,
    pub top_left_y: f32,
    pub width: f32,
    pub height: f32,
    pub min_depth: f32,
    pub max_depth: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D3d12Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D3d12VertexBufferView {
    pub buffer_location: u64,
    pub size_in_bytes: u32,
    pub stride_in_bytes: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D3d12IndexBufferView {
    pub buffer_location: u64,
    pub size_in_bytes: u32,
    pub format: u32,
}

// ---------- Recorded D3D12 Command Stream ----------

#[derive(Clone)]
pub enum D3d12Command {
    SetPipelineState(usize),
    SetGraphicsRootSignature(usize),
    SetComputeRootSignature(usize),
    SetPrimitiveTopology(u32),
    SetViewport(D3d12Viewport),
    SetScissor(D3d12Rect),
    ResourceBarrier { count: u32 },
    ClearRenderTargetView { rtv_cpu_handle: usize, color: [f32; 4] },
    ClearDepthStencilView { dsv_cpu_handle: usize, depth: f32, stencil: u8 },
    CopyBufferRegion { dst: usize, dst_off: u64, src: usize, src_off: u64, bytes: u64 },
    CopyTextureRegion { dst_res: usize, src_res: usize },
    CopyResource { dst: usize, src: usize },
    SetDescriptorHeaps { count: u32 },
    SetRoot32BitConstants { root_idx: u32, num_values: u32, first_val: u32 },
    SetRootCbv { root_idx: u32, gpu_va: u64 },
    SetVertexBuffers { start_slot: u32, num_views: u32, gpu_va: u64, size_bytes: u32, stride_bytes: u32 },
    SetIndexBuffer { gpu_va: u64, size_bytes: u32, is_u32: bool },
    SetRenderTargets { num_rtvs: u32, first_rtv: usize },
    DrawInstanced { vertex_count: u32, instance_count: u32, start_vertex: u32, start_instance: u32 },
    DrawIndexedInstanced { index_count: u32, instance_count: u32, start_index: u32, base_vertex: i32, start_instance: u32 },
    Dispatch { x: u32, y: u32, z: u32 },
}

// Global RTV descriptor binding table (CPU descriptor address -> target SwapChain/Resource pointer)
static RTV_BINDINGS: OnceLock<Mutex<HashMap<usize, usize>>> = OnceLock::new();

fn rtv_bindings() -> &'static Mutex<HashMap<usize, usize>> {
    RTV_BINDINGS.get_or_init(|| Mutex::new(HashMap::new()))
}

// Global GPU Virtual Address -> (D3d12ResourceObj pointer, byte_size) table for real vertex/index fetches
static GPU_VA_REGISTRY: OnceLock<Mutex<Vec<(u64, u64, usize)>>> = OnceLock::new();

fn gpu_va_registry() -> &'static Mutex<Vec<(u64, u64, usize)>> {
    GPU_VA_REGISTRY.get_or_init(|| Mutex::new(Vec::new()))
}

fn lookup_gpu_va_resource(gpu_va: u64) -> Option<(usize, usize)> {
    if gpu_va == 0 { return None; }
    let g = gpu_va_registry().lock().unwrap();
    for &(base, len, ptr) in g.iter() {
        if gpu_va >= base && gpu_va < base + len {
            return Some((ptr, (gpu_va - base) as usize));
        }
    }
    None
}

// ---------- ID3DBlob (for D3D12SerializeRootSignature) ----------

#[repr(C)]
struct D3dBlobVtbl {
    qi: extern "win64" fn(*mut D3dBlobObj, *const c_void, *mut *mut c_void) -> i32,
    add_ref: extern "win64" fn(*mut D3dBlobObj) -> u32,
    release: extern "win64" fn(*mut D3dBlobObj) -> u32,
    get_buffer_pointer: extern "win64" fn(*mut D3dBlobObj) -> *mut c_void,
    get_buffer_size: extern "win64" fn(*mut D3dBlobObj) -> usize,
}

#[repr(C)]
pub struct D3dBlobObj {
    vtbl: *const D3dBlobVtbl,
    refs: AtomicU32,
    data: Vec<u8>,
}

extern "win64" fn blob_qi(this: *mut D3dBlobObj, _: *const c_void, out: *mut *mut c_void) -> i32 {
    if out.is_null() { return E_INVALIDARG; }
    blob_addref(this);
    unsafe { *out = this as *mut c_void };
    S_OK
}
extern "win64" fn blob_addref(this: *mut D3dBlobObj) -> u32 {
    unsafe { (*this).refs.fetch_add(1, Ordering::Relaxed) + 1 }
}
extern "win64" fn blob_release(this: *mut D3dBlobObj) -> u32 {
    let prev = unsafe { (*this).refs.fetch_sub(1, Ordering::AcqRel) };
    if prev <= 1 { let _ = unsafe { Box::from_raw(this) }; 0 } else { prev - 1 }
}
extern "win64" fn blob_ptr(this: *mut D3dBlobObj) -> *mut c_void {
    unsafe { (*this).data.as_mut_ptr() as *mut c_void }
}
extern "win64" fn blob_size(this: *mut D3dBlobObj) -> usize {
    unsafe { (*this).data.len() }
}

static BLOB_VTBL: D3dBlobVtbl = D3dBlobVtbl {
    qi: blob_qi,
    add_ref: blob_addref,
    release: blob_release,
    get_buffer_pointer: blob_ptr,
    get_buffer_size: blob_size,
};

// ---------- ID3D12Fence ----------

#[repr(C)]
pub struct D3d12FenceVtbl {
    pub qi: extern "win64" fn(*mut D3d12FenceObj, *const c_void, *mut *mut c_void) -> i32,
    pub add_ref: extern "win64" fn(*mut D3d12FenceObj) -> u32,
    pub release: extern "win64" fn(*mut D3d12FenceObj) -> u32,
    pub _pad_obj: [extern "win64" fn() -> i32; 5], // GetPrivateData..GetDevice (slots 3..7)
    pub get_completed_value: extern "win64" fn(*mut D3d12FenceObj) -> u64, // slot 8
    pub set_event_on_completion: extern "win64" fn(*mut D3d12FenceObj, u64, usize) -> i32, // slot 9
    pub signal: extern "win64" fn(*mut D3d12FenceObj, u64) -> i32, // slot 10
}

#[repr(C)]
pub struct D3d12FenceObj {
    pub vtbl: *const D3d12FenceVtbl,
    refs: AtomicU32,
    completed: AtomicU64,
    waiters: Mutex<Vec<(u64, usize)>>,
}

extern "win64" fn fence_qi(this: *mut D3d12FenceObj, _: *const c_void, out: *mut *mut c_void) -> i32 {
    if out.is_null() { return E_INVALIDARG; }
    fence_addref(this);
    unsafe { *out = this as *mut c_void };
    S_OK
}
extern "win64" fn fence_addref(this: *mut D3d12FenceObj) -> u32 {
    unsafe { (*this).refs.fetch_add(1, Ordering::Relaxed) + 1 }
}
extern "win64" fn fence_release(this: *mut D3d12FenceObj) -> u32 {
    let prev = unsafe { (*this).refs.fetch_sub(1, Ordering::AcqRel) };
    if prev <= 1 { let _ = unsafe { Box::from_raw(this) }; 0 } else { prev - 1 }
}
extern "win64" fn fence_noop() -> i32 { S_OK }
extern "win64" fn fence_get_completed(this: *mut D3d12FenceObj) -> u64 {
    unsafe { (*this).completed.load(Ordering::Acquire) }
}
fn signal_win32_event(handle: usize) {
    if handle == 0 { return; }
    if let Some(KernelObject::Signal(sig)) = WinRuntime::global().handles.get(handle) {
        sig.set_event();
    }
}
extern "win64" fn fence_set_event(this: *mut D3d12FenceObj, value: u64, h_event: usize) -> i32 {
    let f = unsafe { &*this };
    if f.completed.load(Ordering::Acquire) >= value {
        signal_win32_event(h_event);
    } else if h_event != 0 {
        f.waiters.lock().unwrap().push((value, h_event));
    }
    S_OK
}
extern "win64" fn fence_signal(this: *mut D3d12FenceObj, value: u64) -> i32 {
    let f = unsafe { &*this };
    f.completed.fetch_max(value, Ordering::AcqRel);
    let ready: Vec<usize> = {
        let mut g = f.waiters.lock().unwrap();
        let mut out = Vec::new();
        g.retain(|&(v, h)| {
            if value >= v {
                out.push(h);
                false
            } else {
                true
            }
        });
        out
    };
    for h in ready {
        signal_win32_event(h);
    }
    S_OK
}

static FENCE_VTBL: D3d12FenceVtbl = D3d12FenceVtbl {
    qi: fence_qi,
    add_ref: fence_addref,
    release: fence_release,
    _pad_obj: [fence_noop; 5],
    get_completed_value: fence_get_completed,
    set_event_on_completion: fence_set_event,
    signal: fence_signal,
};

// ---------- ID3D12Resource ----------

static NEXT_GPU_VA: AtomicU64 = AtomicU64::new(0x0000_0010_0000_0000);

#[repr(C)]
pub struct D3d12ResourceVtbl {
    pub qi: extern "win64" fn(*mut D3d12ResourceObj, *const c_void, *mut *mut c_void) -> i32,
    pub add_ref: extern "win64" fn(*mut D3d12ResourceObj) -> u32,
    pub release: extern "win64" fn(*mut D3d12ResourceObj) -> u32,
    pub _pad_obj: [extern "win64" fn() -> i32; 5], // slots 3..7
    pub map: extern "win64" fn(*mut D3d12ResourceObj, u32, *const c_void, *mut *mut c_void) -> i32, // slot 8
    pub unmap: extern "win64" fn(*mut D3d12ResourceObj, u32, *const c_void), // slot 9
    pub get_desc: extern "win64" fn(*mut D3d12ResourceObj, *mut D3d12ResourceDesc) -> *mut D3d12ResourceDesc, // slot 10
    pub get_gpu_va: extern "win64" fn(*mut D3d12ResourceObj) -> u64, // slot 11
}

#[repr(C)]
pub struct D3d12ResourceObj {
    pub vtbl: *const D3d12ResourceVtbl,
    refs: AtomicU32,
    pub desc: D3d12ResourceDesc,
    pub gpu_va: u64,
    pub backing: Mutex<Vec<u8>>,
}

extern "win64" fn res_qi(this: *mut D3d12ResourceObj, _: *const c_void, out: *mut *mut c_void) -> i32 {
    if out.is_null() { return E_INVALIDARG; }
    res_addref(this);
    unsafe { *out = this as *mut c_void };
    S_OK
}
extern "win64" fn res_addref(this: *mut D3d12ResourceObj) -> u32 {
    unsafe { (*this).refs.fetch_add(1, Ordering::Relaxed) + 1 }
}
extern "win64" fn res_release(this: *mut D3d12ResourceObj) -> u32 {
    let prev = unsafe { (*this).refs.fetch_sub(1, Ordering::AcqRel) };
    if prev <= 1 {
        let va = unsafe { (*this).gpu_va };
        gpu_va_registry().lock().unwrap().retain(|&(b, _, _)| b != va);
        let _ = unsafe { Box::from_raw(this) };
        0
    } else {
        prev - 1
    }
}
extern "win64" fn res_map(this: *mut D3d12ResourceObj, _subres: u32, _range: *const c_void, out_data: *mut *mut c_void) -> i32 {
    let r = unsafe { &*this };
    if !out_data.is_null() {
        let mut g = r.backing.lock().unwrap();
        unsafe { *out_data = g.as_mut_ptr() as *mut c_void };
    }
    S_OK
}
extern "win64" fn res_unmap(_this: *mut D3d12ResourceObj, _subres: u32, _range: *const c_void) {}
extern "win64" fn res_get_desc(this: *mut D3d12ResourceObj, out: *mut D3d12ResourceDesc) -> *mut D3d12ResourceDesc {
    if !out.is_null() {
        unsafe { *out = (*this).desc };
    }
    out
}
extern "win64" fn res_get_gpu_va(this: *mut D3d12ResourceObj) -> u64 {
    unsafe { (*this).gpu_va }
}

static RESOURCE_VTBL: D3d12ResourceVtbl = D3d12ResourceVtbl {
    qi: res_qi,
    add_ref: res_addref,
    release: res_release,
    _pad_obj: [fence_noop; 5],
    map: res_map,
    unmap: res_unmap,
    get_desc: res_get_desc,
    get_gpu_va: res_get_gpu_va,
};

// ---------- ID3D12DescriptorHeap ----------

static NEXT_HEAP_CPU_BASE: AtomicU64 = AtomicU64::new(0x0000_0020_0000_0000);

#[repr(C)]
pub struct D3d12DescHeapVtbl {
    pub qi: extern "win64" fn(*mut D3d12DescHeapObj, *const c_void, *mut *mut c_void) -> i32,
    pub add_ref: extern "win64" fn(*mut D3d12DescHeapObj) -> u32,
    pub release: extern "win64" fn(*mut D3d12DescHeapObj) -> u32,
    pub _pad_obj: [extern "win64" fn() -> i32; 5], // slots 3..7
    pub get_desc: extern "win64" fn(*mut D3d12DescHeapObj, *mut D3d12DescriptorHeapDesc) -> *mut D3d12DescriptorHeapDesc, // slot 8
    pub get_cpu_start: extern "win64" fn(*mut D3d12DescHeapObj, *mut D3d12CpuDescriptorHandle) -> *mut D3d12CpuDescriptorHandle, // slot 9
    pub get_gpu_start: extern "win64" fn(*mut D3d12DescHeapObj, *mut D3d12GpuDescriptorHandle) -> *mut D3d12GpuDescriptorHandle, // slot 10
}

#[repr(C)]
pub struct D3d12DescHeapObj {
    pub vtbl: *const D3d12DescHeapVtbl,
    refs: AtomicU32,
    pub desc: D3d12DescriptorHeapDesc,
    pub cpu_start: usize,
    pub gpu_start: u64,
}

extern "win64" fn dh_qi(this: *mut D3d12DescHeapObj, _: *const c_void, out: *mut *mut c_void) -> i32 {
    if out.is_null() { return E_INVALIDARG; }
    dh_addref(this);
    unsafe { *out = this as *mut c_void };
    S_OK
}
extern "win64" fn dh_addref(this: *mut D3d12DescHeapObj) -> u32 {
    unsafe { (*this).refs.fetch_add(1, Ordering::Relaxed) + 1 }
}
extern "win64" fn dh_release(this: *mut D3d12DescHeapObj) -> u32 {
    let prev = unsafe { (*this).refs.fetch_sub(1, Ordering::AcqRel) };
    if prev <= 1 { let _ = unsafe { Box::from_raw(this) }; 0 } else { prev - 1 }
}
extern "win64" fn dh_get_desc(this: *mut D3d12DescHeapObj, out: *mut D3d12DescriptorHeapDesc) -> *mut D3d12DescriptorHeapDesc {
    if !out.is_null() { unsafe { *out = (*this).desc }; }
    out
}
extern "win64" fn dh_cpu_start(this: *mut D3d12DescHeapObj, out: *mut D3d12CpuDescriptorHandle) -> *mut D3d12CpuDescriptorHandle {
    if !out.is_null() { unsafe { (*out).ptr = (*this).cpu_start }; }
    out
}
extern "win64" fn dh_gpu_start(this: *mut D3d12DescHeapObj, out: *mut D3d12GpuDescriptorHandle) -> *mut D3d12GpuDescriptorHandle {
    if !out.is_null() { unsafe { (*out).ptr = (*this).gpu_start }; }
    out
}

static DESC_HEAP_VTBL: D3d12DescHeapVtbl = D3d12DescHeapVtbl {
    qi: dh_qi,
    add_ref: dh_addref,
    release: dh_release,
    _pad_obj: [fence_noop; 5],
    get_desc: dh_get_desc,
    get_cpu_start: dh_cpu_start,
    get_gpu_start: dh_gpu_start,
};

// ---------- ID3D12RootSignature & ID3D12PipelineState ----------

#[repr(C)]
pub struct D3d12SimpleObjVtbl {
    pub qi: extern "win64" fn(*mut D3d12SimpleObj, *const c_void, *mut *mut c_void) -> i32,
    pub add_ref: extern "win64" fn(*mut D3d12SimpleObj) -> u32,
    pub release: extern "win64" fn(*mut D3d12SimpleObj) -> u32,
    pub _pad: [extern "win64" fn() -> i32; 8],
}

#[repr(C)]
pub struct D3d12SimpleObj {
    pub vtbl: *const D3d12SimpleObjVtbl,
    refs: AtomicU32,
    pub compiled_vs: Option<CompiledSpirv>,
    pub compiled_ps: Option<CompiledSpirv>,
    pub compiled_cs: Option<CompiledSpirv>,
}

extern "win64" fn simple_qi(this: *mut D3d12SimpleObj, _: *const c_void, out: *mut *mut c_void) -> i32 {
    if out.is_null() { return E_INVALIDARG; }
    simple_addref(this);
    unsafe { *out = this as *mut c_void };
    S_OK
}
extern "win64" fn simple_addref(this: *mut D3d12SimpleObj) -> u32 {
    unsafe { (*this).refs.fetch_add(1, Ordering::Relaxed) + 1 }
}
extern "win64" fn simple_release(this: *mut D3d12SimpleObj) -> u32 {
    let prev = unsafe { (*this).refs.fetch_sub(1, Ordering::AcqRel) };
    if prev <= 1 { let _ = unsafe { Box::from_raw(this) }; 0 } else { prev - 1 }
}

static SIMPLE_OBJ_VTBL: D3d12SimpleObjVtbl = D3d12SimpleObjVtbl {
    qi: simple_qi,
    add_ref: simple_addref,
    release: simple_release,
    _pad: [fence_noop; 8],
};

// ---------- ID3D12CommandAllocator ----------

#[repr(C)]
pub struct D3d12CmdAllocVtbl {
    pub qi: extern "win64" fn(*mut D3d12CmdAllocObj, *const c_void, *mut *mut c_void) -> i32,
    pub add_ref: extern "win64" fn(*mut D3d12CmdAllocObj) -> u32,
    pub release: extern "win64" fn(*mut D3d12CmdAllocObj) -> u32,
    pub _pad_obj: [extern "win64" fn() -> i32; 5],
    pub reset: extern "win64" fn(*mut D3d12CmdAllocObj) -> i32, // slot 8
}

#[repr(C)]
pub struct D3d12CmdAllocObj {
    pub vtbl: *const D3d12CmdAllocVtbl,
    refs: AtomicU32,
    pub list_type: u32,
}

extern "win64" fn ca_qi(this: *mut D3d12CmdAllocObj, _: *const c_void, out: *mut *mut c_void) -> i32 {
    if out.is_null() { return E_INVALIDARG; }
    ca_addref(this);
    unsafe { *out = this as *mut c_void };
    S_OK
}
extern "win64" fn ca_addref(this: *mut D3d12CmdAllocObj) -> u32 {
    unsafe { (*this).refs.fetch_add(1, Ordering::Relaxed) + 1 }
}
extern "win64" fn ca_release(this: *mut D3d12CmdAllocObj) -> u32 {
    let prev = unsafe { (*this).refs.fetch_sub(1, Ordering::AcqRel) };
    if prev <= 1 { let _ = unsafe { Box::from_raw(this) }; 0 } else { prev - 1 }
}
extern "win64" fn ca_reset(_this: *mut D3d12CmdAllocObj) -> i32 { S_OK }

static CMD_ALLOC_VTBL: D3d12CmdAllocVtbl = D3d12CmdAllocVtbl {
    qi: ca_qi,
    add_ref: ca_addref,
    release: ca_release,
    _pad_obj: [fence_noop; 5],
    reset: ca_reset,
};

// ---------- ID3D12GraphicsCommandList ----------

#[repr(C)]
pub struct D3d12CmdListVtbl {
    pub slots: [usize; 64],
}

#[repr(C)]
pub struct D3d12CmdListObj {
    pub vtbl: *const D3d12CmdListVtbl,
    refs: AtomicU32,
    pub list_type: u32,
    pub closed: bool,
    pub commands: Mutex<Vec<D3d12Command>>,
}

extern "win64" fn cl_qi(this: *mut D3d12CmdListObj, _: *const c_void, out: *mut *mut c_void) -> i32 {
    if out.is_null() { return E_INVALIDARG; }
    cl_addref(this);
    unsafe { *out = this as *mut c_void };
    S_OK
}
extern "win64" fn cl_addref(this: *mut D3d12CmdListObj) -> u32 {
    unsafe { (*this).refs.fetch_add(1, Ordering::Relaxed) + 1 }
}
extern "win64" fn cl_release(this: *mut D3d12CmdListObj) -> u32 {
    let prev = unsafe { (*this).refs.fetch_sub(1, Ordering::AcqRel) };
    if prev <= 1 { let _ = unsafe { Box::from_raw(this) }; 0 } else { prev - 1 }
}
extern "win64" fn cl_get_type(this: *mut D3d12CmdListObj) -> u32 {
    unsafe { (*this).list_type }
}
extern "win64" fn cl_close(this: *mut D3d12CmdListObj) -> i32 {
    unsafe { (*this).closed = true };
    S_OK
}
extern "win64" fn cl_reset(this: *mut D3d12CmdListObj, _alloc: *mut c_void, pso: *mut c_void) -> i32 {
    let cl = unsafe { &mut *this };
    cl.closed = false;
    let mut g = cl.commands.lock().unwrap();
    g.clear();
    if !pso.is_null() {
        g.push(D3d12Command::SetPipelineState(pso as usize));
    }
    S_OK
}
extern "win64" fn cl_clear_state(this: *mut D3d12CmdListObj, pso: *mut c_void) {
    let cl = unsafe { &*this };
    if !pso.is_null() {
        cl.commands.lock().unwrap().push(D3d12Command::SetPipelineState(pso as usize));
    }
}
extern "win64" fn cl_draw_instanced(
    this: *mut D3d12CmdListObj,
    vertex_count: u32,
    instance_count: u32,
    start_vertex: u32,
    start_instance: u32,
) {
    unsafe { &*this }.commands.lock().unwrap().push(D3d12Command::DrawInstanced {
        vertex_count,
        instance_count,
        start_vertex,
        start_instance,
    });
}
extern "win64" fn cl_draw_indexed_instanced(
    this: *mut D3d12CmdListObj,
    index_count: u32,
    instance_count: u32,
    start_index: u32,
    base_vertex: i32,
    start_instance: u32,
) {
    unsafe { &*this }.commands.lock().unwrap().push(D3d12Command::DrawIndexedInstanced {
        index_count,
        instance_count,
        start_index,
        base_vertex,
        start_instance,
    });
}
extern "win64" fn cl_dispatch(this: *mut D3d12CmdListObj, x: u32, y: u32, z: u32) {
    unsafe { &*this }.commands.lock().unwrap().push(D3d12Command::Dispatch { x, y, z });
}
extern "win64" fn cl_copy_buffer_region(
    this: *mut D3d12CmdListObj,
    dst: *mut c_void,
    dst_off: u64,
    src: *mut c_void,
    src_off: u64,
    bytes: u64,
) {
    unsafe { &*this }.commands.lock().unwrap().push(D3d12Command::CopyBufferRegion {
        dst: dst as usize,
        dst_off,
        src: src as usize,
        src_off,
        bytes,
    });
}
extern "win64" fn cl_copy_texture_region(
    this: *mut D3d12CmdListObj,
    dst_loc: *const usize,
    _dx: u32,
    _dy: u32,
    _dz: u32,
    src_loc: *const usize,
    _src_box: *const c_void,
) {
    let dst_res = if dst_loc.is_null() { 0 } else { unsafe { *dst_loc } };
    let src_res = if src_loc.is_null() { 0 } else { unsafe { *src_loc } };
    unsafe { &*this }.commands.lock().unwrap().push(D3d12Command::CopyTextureRegion { dst_res, src_res });
}
extern "win64" fn cl_set_descriptor_heaps(this: *mut D3d12CmdListObj, count: u32, _heaps: *const *mut c_void) {
    unsafe { &*this }.commands.lock().unwrap().push(D3d12Command::SetDescriptorHeaps { count });
}
extern "win64" fn cl_set_root_32bit_const(this: *mut D3d12CmdListObj, root_idx: u32, val: u32, _dest_off: u32) {
    unsafe { &*this }.commands.lock().unwrap().push(D3d12Command::SetRoot32BitConstants { root_idx, num_values: 1, first_val: val });
}
extern "win64" fn cl_set_root_32bit_consts(this: *mut D3d12CmdListObj, root_idx: u32, num: u32, src: *const u32, _dest_off: u32) {
    let first = if num > 0 && !src.is_null() { unsafe { *src } } else { 0 };
    unsafe { &*this }.commands.lock().unwrap().push(D3d12Command::SetRoot32BitConstants { root_idx, num_values: num, first_val: first });
}
extern "win64" fn cl_set_root_cbv(this: *mut D3d12CmdListObj, root_idx: u32, gpu_va: u64) {
    unsafe { &*this }.commands.lock().unwrap().push(D3d12Command::SetRootCbv { root_idx, gpu_va });
}
extern "win64" fn cl_ia_set_index_buffer(this: *mut D3d12CmdListObj, view: *const D3d12IndexBufferView) {
    let (va, sz, is_u32) = if view.is_null() {
        (0, 0, false)
    } else {
        let v = unsafe { *view };
        (v.buffer_location, v.size_in_bytes, v.format == 42)
    };
    unsafe { &*this }.commands.lock().unwrap().push(D3d12Command::SetIndexBuffer {
        gpu_va: va,
        size_bytes: sz,
        is_u32,
    });
}
extern "win64" fn cl_ia_set_vertex_buffers(
    this: *mut D3d12CmdListObj,
    start_slot: u32,
    num_views: u32,
    views: *const D3d12VertexBufferView,
) {
    let (gpu_va, size_bytes, stride_bytes) = if num_views > 0 && !views.is_null() {
        let v = unsafe { *views };
        (v.buffer_location, v.size_in_bytes, v.stride_in_bytes)
    } else {
        (0, 0, 28)
    };
    unsafe { &*this }.commands.lock().unwrap().push(D3d12Command::SetVertexBuffers {
        start_slot,
        num_views,
        gpu_va,
        size_bytes,
        stride_bytes,
    });
}
extern "win64" fn cl_om_set_render_targets(
    this: *mut D3d12CmdListObj,
    num_rtvs: u32,
    rtvs: *const D3d12CpuDescriptorHandle,
    _single_range: i32,
    _dsv: *const D3d12CpuDescriptorHandle,
) {
    let first_rtv = if num_rtvs > 0 && !rtvs.is_null() { unsafe { (*rtvs).ptr } } else { 0 };
    unsafe { &*this }.commands.lock().unwrap().push(D3d12Command::SetRenderTargets { num_rtvs, first_rtv });
}
extern "win64" fn cl_copy_resource(this: *mut D3d12CmdListObj, dst: *mut c_void, src: *mut c_void) {
    unsafe { &*this }.commands.lock().unwrap().push(D3d12Command::CopyResource {
        dst: dst as usize,
        src: src as usize,
    });
}
extern "win64" fn cl_ia_set_topology(this: *mut D3d12CmdListObj, topo: u32) {
    unsafe { &*this }.commands.lock().unwrap().push(D3d12Command::SetPrimitiveTopology(topo));
}
extern "win64" fn cl_rs_set_viewports(this: *mut D3d12CmdListObj, count: u32, vps: *const D3d12Viewport) {
    if count > 0 && !vps.is_null() {
        let vp = unsafe { *vps };
        unsafe { &*this }.commands.lock().unwrap().push(D3d12Command::SetViewport(vp));
    }
}
extern "win64" fn cl_rs_set_scissors(this: *mut D3d12CmdListObj, count: u32, rects: *const D3d12Rect) {
    if count > 0 && !rects.is_null() {
        let r = unsafe { *rects };
        unsafe { &*this }.commands.lock().unwrap().push(D3d12Command::SetScissor(r));
    }
}
extern "win64" fn cl_set_pso(this: *mut D3d12CmdListObj, pso: *mut c_void) {
    unsafe { &*this }.commands.lock().unwrap().push(D3d12Command::SetPipelineState(pso as usize));
}
extern "win64" fn cl_resource_barrier(this: *mut D3d12CmdListObj, count: u32, _barriers: *const c_void) {
    unsafe { &*this }.commands.lock().unwrap().push(D3d12Command::ResourceBarrier { count });
}
extern "win64" fn cl_set_compute_root_sig(this: *mut D3d12CmdListObj, rs: *mut c_void) {
    unsafe { &*this }.commands.lock().unwrap().push(D3d12Command::SetComputeRootSignature(rs as usize));
}
extern "win64" fn cl_set_graphics_root_sig(this: *mut D3d12CmdListObj, rs: *mut c_void) {
    unsafe { &*this }.commands.lock().unwrap().push(D3d12Command::SetGraphicsRootSignature(rs as usize));
}
extern "win64" fn cl_clear_dsv(
    this: *mut D3d12CmdListObj,
    dsv: D3d12CpuDescriptorHandle,
    _flags: u32,
    depth: f32,
    stencil: u8,
    _num_rects: u32,
    _rects: *const D3d12Rect,
) {
    unsafe { &*this }.commands.lock().unwrap().push(D3d12Command::ClearDepthStencilView {
        dsv_cpu_handle: dsv.ptr,
        depth,
        stencil,
    });
}
extern "win64" fn cl_clear_rtv(
    this: *mut D3d12CmdListObj,
    rtv: D3d12CpuDescriptorHandle,
    color: *const [f32; 4],
    _num_rects: u32,
    _rects: *const D3d12Rect,
) {
    let c = if color.is_null() { [0.0; 4] } else { unsafe { *color } };
    unsafe { &*this }.commands.lock().unwrap().push(D3d12Command::ClearRenderTargetView {
        rtv_cpu_handle: rtv.ptr,
        color: c,
    });
}

fn cmd_list_vtbl() -> &'static D3d12CmdListVtbl {
    static VTBL: OnceLock<D3d12CmdListVtbl> = OnceLock::new();
    VTBL.get_or_init(|| {
        let mut s = [fence_noop as *const () as usize; 64];
        s[0] = cl_qi as *const () as usize;
        s[1] = cl_addref as *const () as usize;
        s[2] = cl_release as *const () as usize;
        s[8] = cl_get_type as *const () as usize;
        s[9] = cl_close as *const () as usize;
        s[10] = cl_reset as *const () as usize;
        s[11] = cl_clear_state as *const () as usize;
        s[12] = cl_draw_instanced as *const () as usize;
        s[13] = cl_draw_indexed_instanced as *const () as usize;
        s[14] = cl_dispatch as *const () as usize;
        s[15] = cl_copy_buffer_region as *const () as usize;
        s[16] = cl_copy_texture_region as *const () as usize;
        s[17] = cl_copy_resource as *const () as usize;
        s[20] = cl_ia_set_topology as *const () as usize;
        s[21] = cl_rs_set_viewports as *const () as usize;
        s[22] = cl_rs_set_scissors as *const () as usize;
        s[25] = cl_set_pso as *const () as usize;
        s[26] = cl_resource_barrier as *const () as usize;
        s[28] = cl_set_descriptor_heaps as *const () as usize;
        s[29] = cl_set_compute_root_sig as *const () as usize;
        s[30] = cl_set_graphics_root_sig as *const () as usize;
        s[33] = cl_set_root_32bit_const as *const () as usize;
        s[34] = cl_set_root_32bit_const as *const () as usize;
        s[35] = cl_set_root_32bit_consts as *const () as usize;
        s[36] = cl_set_root_32bit_consts as *const () as usize;
        s[37] = cl_set_root_cbv as *const () as usize;
        s[38] = cl_set_root_cbv as *const () as usize;
        s[43] = cl_ia_set_index_buffer as *const () as usize;
        s[44] = cl_ia_set_vertex_buffers as *const () as usize;
        s[46] = cl_om_set_render_targets as *const () as usize;
        s[47] = cl_clear_dsv as *const () as usize;
        s[48] = cl_clear_rtv as *const () as usize;
        D3d12CmdListVtbl { slots: s }
    })
}

// ---------- ID3D12CommandQueue ----------

#[repr(C)]
pub struct D3d12CmdQueueVtbl {
    pub slots: [usize; 20],
}

#[repr(C)]
pub struct D3d12CmdQueueObj {
    pub vtbl: *const D3d12CmdQueueVtbl,
    refs: AtomicU32,
    pub desc: D3d12CommandQueueDesc,
    pub submitted_lists: AtomicU64,
    pub executed_draws: AtomicU64,
    pub executed_dispatches: AtomicU64,
    pub executed_copies: AtomicU64,
}

extern "win64" fn cq_qi(this: *mut D3d12CmdQueueObj, _: *const c_void, out: *mut *mut c_void) -> i32 {
    if out.is_null() { return E_INVALIDARG; }
    cq_addref(this);
    unsafe { *out = this as *mut c_void };
    S_OK
}
extern "win64" fn cq_addref(this: *mut D3d12CmdQueueObj) -> u32 {
    unsafe { (*this).refs.fetch_add(1, Ordering::Relaxed) + 1 }
}
extern "win64" fn cq_release(this: *mut D3d12CmdQueueObj) -> u32 {
    let prev = unsafe { (*this).refs.fetch_sub(1, Ordering::AcqRel) };
    if prev <= 1 { let _ = unsafe { Box::from_raw(this) }; 0 } else { prev - 1 }
}
fn copy_resource_bytes_zero_alloc(dst: usize, dst_off: usize, src: usize, src_off: usize, max_bytes: usize) {
    if dst == 0 || src == 0 || max_bytes == 0 {
        return;
    }
    if dst == src {
        let obj = unsafe { &*(dst as *const D3d12ResourceObj) };
        let mut g = obj.backing.lock().unwrap();
        let avail_s = g.len().saturating_sub(src_off);
        let avail_d = g.len().saturating_sub(dst_off);
        let n = max_bytes.min(avail_s).min(avail_d);
        if n > 0 {
            g.copy_within(src_off..src_off + n, dst_off);
        }
        return;
    }
    let d_obj = unsafe { &*(dst as *const D3d12ResourceObj) };
    let s_obj = unsafe { &*(src as *const D3d12ResourceObj) };
    // Lock in deterministic address order to guarantee zero deadlocks and zero heap clones!
    if dst < src {
        let mut dg = d_obj.backing.lock().unwrap();
        let sg = s_obj.backing.lock().unwrap();
        let n = max_bytes
            .min(sg.len().saturating_sub(src_off))
            .min(dg.len().saturating_sub(dst_off));
        if n > 0 {
            dg[dst_off..dst_off + n].copy_from_slice(&sg[src_off..src_off + n]);
        }
    } else {
        let sg = s_obj.backing.lock().unwrap();
        let mut dg = d_obj.backing.lock().unwrap();
        let n = max_bytes
            .min(sg.len().saturating_sub(src_off))
            .min(dg.len().saturating_sub(dst_off));
        if n > 0 {
            dg[dst_off..dst_off + n].copy_from_slice(&sg[src_off..src_off + n]);
        }
    }
}

extern "win64" fn cq_execute_command_lists(
    this: *mut D3d12CmdQueueObj,
    num_lists: u32,
    lists: *const *mut D3d12CmdListObj,
) {
    if num_lists == 0 || lists.is_null() {
        return;
    }
    let q = unsafe { &*this };
    for i in 0..(num_lists as usize) {
        let cl_ptr = unsafe { *lists.add(i) };
        if cl_ptr.is_null() { continue; }
        let cl = unsafe { &*cl_ptr };
        let cmds = cl.commands.lock().unwrap();
        q.submitted_lists.fetch_add(1, Ordering::Relaxed);
        let mut bound_rtv_handle: usize = 0;
        let mut bound_vb: (u64, u32) = (0, 28);
        let mut bound_ib: (u64, bool) = (0, false);
        let mut bound_topology: u32 = TOPOLOGY_TRIANGLELIST;
        let mut bound_vp: Option<RasterViewport> = None;
        let mut bound_sc: Option<ScissorRect> = None;

        for cmd in cmds.iter() {
            match *cmd {
                D3d12Command::SetPrimitiveTopology(t) => {
                    bound_topology = if t == 0 { TOPOLOGY_TRIANGLELIST } else { t };
                }
                D3d12Command::SetViewport(vp) => {
                    bound_vp = Some(RasterViewport {
                        x: vp.top_left_x,
                        y: vp.top_left_y,
                        width: vp.width,
                        height: vp.height,
                        min_depth: vp.min_depth,
                        max_depth: vp.max_depth,
                    });
                }
                D3d12Command::SetScissor(r) => {
                    bound_sc = Some(ScissorRect {
                        left: r.left,
                        top: r.top,
                        right: r.right,
                        bottom: r.bottom,
                    });
                }
                D3d12Command::SetVertexBuffers { start_slot, num_views, gpu_va, stride_bytes, .. } => {
                    if start_slot == 0 && num_views > 0 {
                        bound_vb = (gpu_va, stride_bytes);
                    }
                }
                D3d12Command::SetIndexBuffer { gpu_va, is_u32, .. } => {
                    bound_ib = (gpu_va, is_u32);
                }
                D3d12Command::SetRenderTargets { num_rtvs, first_rtv } => {
                    bound_rtv_handle = if num_rtvs > 0 { first_rtv } else { 0 };
                }
                D3d12Command::CopyBufferRegion { dst, dst_off, src, src_off, bytes } => {
                    if dst != 0 && src != 0 && bytes > 0 {
                        copy_resource_bytes_zero_alloc(dst, dst_off as usize, src, src_off as usize, bytes as usize);
                        q.executed_copies.fetch_add(1, Ordering::Relaxed);
                    }
                }
                D3d12Command::CopyResource { dst, src }
                | D3d12Command::CopyTextureRegion { dst_res: dst, src_res: src } => {
                    if dst != 0 && src != 0 {
                        copy_resource_bytes_zero_alloc(dst, 0, src, 0, usize::MAX);
                        q.executed_copies.fetch_add(1, Ordering::Relaxed);
                    }
                }
                D3d12Command::ClearRenderTargetView { rtv_cpu_handle, color } => {
                    let target = rtv_bindings().lock().unwrap().get(&rtv_cpu_handle).copied().unwrap_or(0);
                    if target != 0 {
                        let rgba = [
                            (color[0].clamp(0.0, 1.0) * 255.0) as u8,
                            (color[1].clamp(0.0, 1.0) * 255.0) as u8,
                            (color[2].clamp(0.0, 1.0) * 255.0) as u8,
                            (color[3].clamp(0.0, 1.0) * 255.0) as u8,
                        ];
                        let sc = unsafe { &mut *(target as *mut SwapChainObj) };
                        sc.clear_rgba = rgba;
                        sc.surface.ensure_size(sc.width, sc.height);
                        sc.surface.clear_color(rgba);
                        sc.surface.clear_depth(1.0);
                    }
                }
                D3d12Command::ClearDepthStencilView { depth, .. } => {
                    let target = rtv_bindings().lock().unwrap().get(&bound_rtv_handle).copied().unwrap_or(0);
                    if target != 0 {
                        let sc = unsafe { &mut *(target as *mut SwapChainObj) };
                        sc.surface.clear_depth(depth);
                    }
                }
                D3d12Command::DrawInstanced { vertex_count, start_vertex, .. } => {
                    q.executed_draws.fetch_add(1, Ordering::Relaxed);
                    let target = rtv_bindings().lock().unwrap().get(&bound_rtv_handle).copied().unwrap_or(0);
                    if target != 0 {
                        if let Some((vb_ptr, vb_off)) = lookup_gpu_va_resource(bound_vb.0) {
                            let sc = unsafe { &mut *(target as *mut SwapChainObj) };
                            let vb_obj = unsafe { &*(vb_ptr as *const D3d12ResourceObj) };
                            let vb = vb_obj.backing.lock().unwrap();
                            sc.surface.ensure_size(sc.width, sc.height);
                            sc.surface.draw_non_indexed(
                                &vb,
                                vb_off,
                                bound_vb.1 as usize,
                                None,
                                bound_topology,
                                vertex_count,
                                start_vertex,
                                bound_vp,
                                bound_sc,
                            );
                        }
                    }
                }
                D3d12Command::DrawIndexedInstanced { index_count, start_index, base_vertex, .. } => {
                    q.executed_draws.fetch_add(1, Ordering::Relaxed);
                    let target = rtv_bindings().lock().unwrap().get(&bound_rtv_handle).copied().unwrap_or(0);
                    if target != 0 {
                        if let (Some((vb_ptr, vb_off)), Some((ib_ptr, ib_off))) =
                            (lookup_gpu_va_resource(bound_vb.0), lookup_gpu_va_resource(bound_ib.0))
                        {
                            let sc = unsafe { &mut *(target as *mut SwapChainObj) };
                            let vb_obj = unsafe { &*(vb_ptr as *const D3d12ResourceObj) };
                            let ib_obj = unsafe { &*(ib_ptr as *const D3d12ResourceObj) };
                            let vb = vb_obj.backing.lock().unwrap();
                            let ib = ib_obj.backing.lock().unwrap();
                            sc.surface.ensure_size(sc.width, sc.height);
                            sc.surface.draw_indexed(
                                &vb,
                                vb_off,
                                bound_vb.1 as usize,
                                &ib,
                                ib_off,
                                bound_ib.1,
                                None,
                                bound_topology,
                                index_count,
                                start_index,
                                base_vertex,
                                bound_vp,
                                bound_sc,
                            );
                        }
                    }
                }
                D3d12Command::Dispatch { .. } => {
                    q.executed_dispatches.fetch_add(1, Ordering::Relaxed);
                }
                _ => {}
            }
        }
    }
}
extern "win64" fn cq_signal(_this: *mut D3d12CmdQueueObj, fence: *mut D3d12FenceObj, value: u64) -> i32 {
    if fence.is_null() {
        return E_INVALIDARG;
    }
    fence_signal(fence, value)
}
extern "win64" fn cq_get_desc(this: *mut D3d12CmdQueueObj, out: *mut D3d12CommandQueueDesc) -> *mut D3d12CommandQueueDesc {
    if !out.is_null() { unsafe { *out = (*this).desc }; }
    out
}

fn cmd_queue_vtbl() -> &'static D3d12CmdQueueVtbl {
    static VTBL: OnceLock<D3d12CmdQueueVtbl> = OnceLock::new();
    VTBL.get_or_init(|| {
        let mut s = [fence_noop as *const () as usize; 20];
        s[0] = cq_qi as *const () as usize;
        s[1] = cq_addref as *const () as usize;
        s[2] = cq_release as *const () as usize;
        s[10] = cq_execute_command_lists as *const () as usize;
        s[14] = cq_signal as *const () as usize;
        s[19] = cq_get_desc as *const () as usize;
        D3d12CmdQueueVtbl { slots: s }
    })
}

// ---------- ID3D12Device ----------

#[repr(C)]
pub struct D3d12DeviceVtbl {
    pub slots: [usize; 48],
}

#[repr(C)]
pub struct D3d12DeviceObj {
    pub vtbl: *const D3d12DeviceVtbl,
    refs: AtomicU32,
}

extern "win64" fn dev_qi(this: *mut D3d12DeviceObj, _: *const c_void, out: *mut *mut c_void) -> i32 {
    if out.is_null() { return E_INVALIDARG; }
    dev_addref(this);
    unsafe { *out = this as *mut c_void };
    S_OK
}
extern "win64" fn dev_addref(this: *mut D3d12DeviceObj) -> u32 {
    unsafe { (*this).refs.fetch_add(1, Ordering::Relaxed) + 1 }
}
extern "win64" fn dev_release(this: *mut D3d12DeviceObj) -> u32 {
    let prev = unsafe { (*this).refs.fetch_sub(1, Ordering::AcqRel) };
    if prev <= 1 { let _ = unsafe { Box::from_raw(this) }; 0 } else { prev - 1 }
}
extern "win64" fn dev_get_node_count(_this: *mut D3d12DeviceObj) -> u32 { 1 }
extern "win64" fn dev_create_cmd_queue(
    _this: *mut D3d12DeviceObj,
    desc: *const D3d12CommandQueueDesc,
    _riid: *const c_void,
    out: *mut *mut c_void,
) -> i32 {
    if out.is_null() { return E_INVALIDARG; }
    let d = if desc.is_null() { D3d12CommandQueueDesc::default() } else { unsafe { *desc } };
    let q = Box::new(D3d12CmdQueueObj {
        vtbl: cmd_queue_vtbl(),
        refs: AtomicU32::new(1),
        desc: d,
        submitted_lists: AtomicU64::new(0),
        executed_draws: AtomicU64::new(0),
        executed_dispatches: AtomicU64::new(0),
        executed_copies: AtomicU64::new(0),
    });
    unsafe { *out = Box::into_raw(q) as *mut c_void };
    S_OK
}
extern "win64" fn dev_create_cmd_alloc(
    _this: *mut D3d12DeviceObj,
    list_type: u32,
    _riid: *const c_void,
    out: *mut *mut c_void,
) -> i32 {
    if out.is_null() { return E_INVALIDARG; }
    let obj = Box::new(D3d12CmdAllocObj {
        vtbl: &CMD_ALLOC_VTBL,
        refs: AtomicU32::new(1),
        list_type,
    });
    unsafe { *out = Box::into_raw(obj) as *mut c_void };
    S_OK
}
fn fnv1a_shader_key(stage: ShaderStage, bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325 ^ (stage as u64);
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

static SHADER_SPIRV_CACHE: OnceLock<Mutex<HashMap<u64, CompiledSpirv>>> = OnceLock::new();

fn compile_bytecode_opt(bc: D3d12ShaderBytecode, stage: ShaderStage) -> Option<CompiledSpirv> {
    if bc.p_shader_bytecode.is_null() || bc.bytecode_length == 0 {
        return None;
    }
    let slice = unsafe { std::slice::from_raw_parts(bc.p_shader_bytecode, bc.bytecode_length) };
    let key = fnv1a_shader_key(stage, slice);
    let cache = SHADER_SPIRV_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(hit) = cache.lock().unwrap().get(&key) {
        return Some(hit.clone());
    }
    let compiled = compile_shader_to_spirv(slice, stage);
    cache.lock().unwrap().insert(key, compiled.clone());
    Some(compiled)
}
extern "win64" fn dev_create_graphics_pso(
    _this: *mut D3d12DeviceObj,
    desc: *const D3d12GraphicsPsoDesc,
    _riid: *const c_void,
    out: *mut *mut c_void,
) -> i32 {
    if out.is_null() { return E_INVALIDARG; }
    let (vs, ps) = if !desc.is_null() {
        let d = unsafe { &*desc };
        (
            compile_bytecode_opt(d.vs, ShaderStage::Vertex),
            compile_bytecode_opt(d.ps, ShaderStage::Pixel),
        )
    } else {
        (None, None)
    };
    let obj = Box::new(D3d12SimpleObj {
        vtbl: &SIMPLE_OBJ_VTBL,
        refs: AtomicU32::new(1),
        compiled_vs: vs,
        compiled_ps: ps,
        compiled_cs: None,
    });
    unsafe { *out = Box::into_raw(obj) as *mut c_void };
    S_OK
}
extern "win64" fn dev_create_compute_pso(
    _this: *mut D3d12DeviceObj,
    desc: *const D3d12ComputePsoDesc,
    _riid: *const c_void,
    out: *mut *mut c_void,
) -> i32 {
    if out.is_null() { return E_INVALIDARG; }
    let cs = if !desc.is_null() {
        let d = unsafe { &*desc };
        compile_bytecode_opt(d.cs, ShaderStage::Compute)
    } else {
        None
    };
    let obj = Box::new(D3d12SimpleObj {
        vtbl: &SIMPLE_OBJ_VTBL,
        refs: AtomicU32::new(1),
        compiled_vs: None,
        compiled_ps: None,
        compiled_cs: cs,
    });
    unsafe { *out = Box::into_raw(obj) as *mut c_void };
    S_OK
}
extern "win64" fn dev_create_cmd_list(
    _this: *mut D3d12DeviceObj,
    _node_mask: u32,
    list_type: u32,
    _alloc: *mut c_void,
    initial_pso: *mut c_void,
    _riid: *const c_void,
    out: *mut *mut c_void,
) -> i32 {
    if out.is_null() { return E_INVALIDARG; }
    let mut cmds = Vec::new();
    if !initial_pso.is_null() {
        cmds.push(D3d12Command::SetPipelineState(initial_pso as usize));
    }
    let obj = Box::new(D3d12CmdListObj {
        vtbl: cmd_list_vtbl(),
        refs: AtomicU32::new(1),
        list_type,
        closed: false,
        commands: Mutex::new(cmds),
    });
    unsafe { *out = Box::into_raw(obj) as *mut c_void };
    S_OK
}
extern "win64" fn dev_create_desc_heap(
    _this: *mut D3d12DeviceObj,
    desc: *const D3d12DescriptorHeapDesc,
    _riid: *const c_void,
    out: *mut *mut c_void,
) -> i32 {
    if out.is_null() { return E_INVALIDARG; }
    let d = if desc.is_null() { D3d12DescriptorHeapDesc::default() } else { unsafe { *desc } };
    let span = (d.num_descriptors.max(1) as u64) * 32;
    let base = NEXT_HEAP_CPU_BASE.fetch_add(span.next_power_of_two().max(4096), Ordering::Relaxed);
    let obj = Box::new(D3d12DescHeapObj {
        vtbl: &DESC_HEAP_VTBL,
        refs: AtomicU32::new(1),
        desc: d,
        cpu_start: base as usize,
        gpu_start: base,
    });
    unsafe { *out = Box::into_raw(obj) as *mut c_void };
    S_OK
}
extern "win64" fn dev_get_desc_inc_size(_this: *mut D3d12DeviceObj, _ty: u32) -> u32 { 32 }
extern "win64" fn dev_create_root_sig(
    _this: *mut D3d12DeviceObj,
    _node_mask: u32,
    _blob: *const c_void,
    _blob_len: usize,
    _riid: *const c_void,
    out: *mut *mut c_void,
) -> i32 {
    if out.is_null() { return E_INVALIDARG; }
    let obj = Box::new(D3d12SimpleObj {
        vtbl: &SIMPLE_OBJ_VTBL,
        refs: AtomicU32::new(1),
        compiled_vs: None,
        compiled_ps: None,
        compiled_cs: None,
    });
    unsafe { *out = Box::into_raw(obj) as *mut c_void };
    S_OK
}
extern "win64" fn dev_create_rtv(
    _this: *mut D3d12DeviceObj,
    res: *mut c_void,
    _desc: *const c_void,
    dest_descriptor: D3d12CpuDescriptorHandle,
) {
    if !res.is_null() && dest_descriptor.ptr != 0 {
        rtv_bindings().lock().unwrap().insert(dest_descriptor.ptr, res as usize);
    }
}
extern "win64" fn dev_create_committed_resource(
    _this: *mut D3d12DeviceObj,
    _heap_props: *const c_void,
    _heap_flags: u32,
    desc: *const D3d12ResourceDesc,
    _initial_state: u32,
    _clear_val: *const c_void,
    _riid: *const c_void,
    out: *mut *mut c_void,
) -> i32 {
    if out.is_null() { return E_INVALIDARG; }
    let d = if desc.is_null() {
        D3d12ResourceDesc { width: 4096, height: 1, ..Default::default() }
    } else {
        unsafe { *desc }
    };
    let byte_size = if d.dimension <= 1 {
        (d.width as usize).clamp(64, 64 * 1024 * 1024)
    } else {
        ((d.width as usize).max(1) * (d.height as usize).max(1) * 4).clamp(64, 64 * 1024 * 1024)
    };
    let va_span = (byte_size as u64).next_multiple_of(65536);
    let gpu_va = NEXT_GPU_VA.fetch_add(va_span, Ordering::Relaxed);
    let obj = Box::new(D3d12ResourceObj {
        vtbl: &RESOURCE_VTBL,
        refs: AtomicU32::new(1),
        desc: d,
        gpu_va,
        backing: Mutex::new(vec![0u8; byte_size]),
    });
    let raw = Box::into_raw(obj);
    gpu_va_registry().lock().unwrap().push((gpu_va, byte_size as u64, raw as usize));
    unsafe { *out = raw as *mut c_void };
    S_OK
}
extern "win64" fn dev_create_fence(
    _this: *mut D3d12DeviceObj,
    initial_value: u64,
    _flags: u32,
    _riid: *const c_void,
    out: *mut *mut c_void,
) -> i32 {
    if out.is_null() { return E_INVALIDARG; }
    let obj = Box::new(D3d12FenceObj {
        vtbl: &FENCE_VTBL,
        refs: AtomicU32::new(1),
        completed: AtomicU64::new(initial_value),
        waiters: Mutex::new(Vec::new()),
    });
    unsafe { *out = Box::into_raw(obj) as *mut c_void };
    S_OK
}

fn device_vtbl() -> &'static D3d12DeviceVtbl {
    static VTBL: OnceLock<D3d12DeviceVtbl> = OnceLock::new();
    VTBL.get_or_init(|| {
        let mut s = [fence_noop as *const () as usize; 48];
        s[0] = dev_qi as *const () as usize;
        s[1] = dev_addref as *const () as usize;
        s[2] = dev_release as *const () as usize;
        s[7] = dev_get_node_count as *const () as usize;
        s[8] = dev_create_cmd_queue as *const () as usize;
        s[9] = dev_create_cmd_alloc as *const () as usize;
        s[10] = dev_create_graphics_pso as *const () as usize;
        s[11] = dev_create_compute_pso as *const () as usize;
        s[12] = dev_create_cmd_list as *const () as usize;
        s[14] = dev_create_desc_heap as *const () as usize;
        s[15] = dev_get_desc_inc_size as *const () as usize;
        s[16] = dev_create_root_sig as *const () as usize;
        s[20] = dev_create_rtv as *const () as usize;
        s[27] = dev_create_committed_resource as *const () as usize;
        s[36] = dev_create_fence as *const () as usize;
        D3d12DeviceVtbl { slots: s }
    })
}

// ---------- Exported `d3d12.dll` Entry Points ----------

pub extern "win64" fn D3D12CreateDevice(
    _adapter: *mut c_void,
    _min_level: u32,
    _riid: *const c_void,
    out_dev: *mut *mut c_void,
) -> i32 {
    if !out_dev.is_null() {
        let dev = Box::new(D3d12DeviceObj {
            vtbl: device_vtbl(),
            refs: AtomicU32::new(1),
        });
        unsafe { *out_dev = Box::into_raw(dev) as *mut c_void };
    }
    S_OK
}

pub extern "win64" fn D3D12SerializeRootSignature(
    _desc: *const c_void,
    _version: u32,
    out_blob: *mut *mut c_void,
    out_err: *mut *mut c_void,
) -> i32 {
    if !out_err.is_null() {
        unsafe { *out_err = std::ptr::null_mut() };
    }
    if out_blob.is_null() {
        return E_INVALIDARG;
    }
    let blob = Box::new(D3dBlobObj {
        vtbl: &BLOB_VTBL,
        refs: AtomicU32::new(1),
        data: b"DXBC\0\0\0\0RTS0".to_vec(),
    });
    unsafe { *out_blob = Box::into_raw(blob) as *mut c_void };
    S_OK
}

pub extern "win64" fn D3D12SerializeVersionedRootSignature(
    desc: *const c_void,
    out_blob: *mut *mut c_void,
    out_err: *mut *mut c_void,
) -> i32 {
    D3D12SerializeRootSignature(desc, 1, out_blob, out_err)
}

pub extern "win64" fn D3D12GetDebugInterface(_riid: *const c_void, out: *mut *mut c_void) -> i32 {
    if !out.is_null() {
        let obj = Box::new(D3d12SimpleObj {
            vtbl: &SIMPLE_OBJ_VTBL,
            refs: AtomicU32::new(1),
            compiled_vs: None,
            compiled_ps: None,
            compiled_cs: None,
        });
        unsafe { *out = Box::into_raw(obj) as *mut c_void };
    }
    S_OK
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shader::{build_dxbc_container, validate_spirv_module};

    #[test]
    fn d3d12_full_command_list_buffer_copy_pso_and_fence_execution() {
        let mut dev_raw: *mut c_void = std::ptr::null_mut();
        assert_eq!(D3D12CreateDevice(std::ptr::null_mut(), 0xB000, std::ptr::null(), &mut dev_raw), S_OK);
        let dev = dev_raw as *mut D3d12DeviceObj;
        let dv = unsafe { &*(*dev).vtbl };

        // Create CommandQueue (slot 8)
        let qdesc = D3d12CommandQueueDesc { ty: 0, priority: 0, flags: 0, node_mask: 0 };
        let mut q_raw: *mut c_void = std::ptr::null_mut();
        let create_q: extern "win64" fn(*mut D3d12DeviceObj, *const D3d12CommandQueueDesc, *const c_void, *mut *mut c_void) -> i32 =
            unsafe { std::mem::transmute(dv.slots[8]) };
        assert_eq!(create_q(dev, &qdesc, std::ptr::null(), &mut q_raw), S_OK);
        let queue = q_raw as *mut D3d12CmdQueueObj;

        // Create CommandAllocator (slot 9)
        let mut alloc_raw: *mut c_void = std::ptr::null_mut();
        let create_alloc: extern "win64" fn(*mut D3d12DeviceObj, u32, *const c_void, *mut *mut c_void) -> i32 =
            unsafe { std::mem::transmute(dv.slots[9]) };
        assert_eq!(create_alloc(dev, 0, std::ptr::null(), &mut alloc_raw), S_OK);

        // Create Graphics PSO (slot 10) with real DXBC shader bytes
        let dxbc = build_dxbc_container(&[]);
        let pso_desc = D3d12GraphicsPsoDesc {
            p_root_signature: std::ptr::null_mut(),
            vs: D3d12ShaderBytecode { p_shader_bytecode: dxbc.as_ptr(), bytecode_length: dxbc.len() },
            ps: D3d12ShaderBytecode { p_shader_bytecode: dxbc.as_ptr(), bytecode_length: dxbc.len() },
            ds: D3d12ShaderBytecode { p_shader_bytecode: std::ptr::null(), bytecode_length: 0 },
            hs: D3d12ShaderBytecode { p_shader_bytecode: std::ptr::null(), bytecode_length: 0 },
            gs: D3d12ShaderBytecode { p_shader_bytecode: std::ptr::null(), bytecode_length: 0 },
        };
        let mut pso_raw: *mut c_void = std::ptr::null_mut();
        let create_pso: extern "win64" fn(*mut D3d12DeviceObj, *const D3d12GraphicsPsoDesc, *const c_void, *mut *mut c_void) -> i32 =
            unsafe { std::mem::transmute(dv.slots[10]) };
        assert_eq!(create_pso(dev, &pso_desc, std::ptr::null(), &mut pso_raw), S_OK);
        let pso = pso_raw as *mut D3d12SimpleObj;
        unsafe {
            validate_spirv_module(&(*pso).compiled_vs.as_ref().unwrap().words).unwrap();
            validate_spirv_module(&(*pso).compiled_ps.as_ref().unwrap().words).unwrap();
        }

        // Create 2 Committed Buffer Resources (slot 27): upload & default
        let rdesc = D3d12ResourceDesc { dimension: 1, width: 256, height: 1, ..Default::default() };
        let create_res: extern "win64" fn(*mut D3d12DeviceObj, *const c_void, u32, *const D3d12ResourceDesc, u32, *const c_void, *const c_void, *mut *mut c_void) -> i32 =
            unsafe { std::mem::transmute(dv.slots[27]) };
        let mut src_raw: *mut c_void = std::ptr::null_mut();
        let mut dst_raw: *mut c_void = std::ptr::null_mut();
        assert_eq!(create_res(dev, std::ptr::null(), 0, &rdesc, 0, std::ptr::null(), std::ptr::null(), &mut src_raw), S_OK);
        assert_eq!(create_res(dev, std::ptr::null(), 0, &rdesc, 0, std::ptr::null(), std::ptr::null(), &mut dst_raw), S_OK);
        let src = src_raw as *mut D3d12ResourceObj;
        let dst = dst_raw as *mut D3d12ResourceObj;
        assert_ne!(unsafe { ((*(*src).vtbl).get_gpu_va)(src) }, 0);

        // Map upload buffer and write payload
        let mut mapped: *mut c_void = std::ptr::null_mut();
        assert_eq!(unsafe { ((*(*src).vtbl).map)(src, 0, std::ptr::null(), &mut mapped) }, S_OK);
        unsafe { std::ptr::copy_nonoverlapping(b"OSmund-D3D12-OK!".as_ptr(), mapped as *mut u8, 16) };
        unsafe { ((*(*src).vtbl).unmap)(src, 0, std::ptr::null()) };

        // Create CommandList (slot 12), record CopyBufferRegion + DrawInstanced + Close
        let mut cl_raw: *mut c_void = std::ptr::null_mut();
        let create_cl: extern "win64" fn(*mut D3d12DeviceObj, u32, u32, *mut c_void, *mut c_void, *const c_void, *mut *mut c_void) -> i32 =
            unsafe { std::mem::transmute(dv.slots[12]) };
        assert_eq!(create_cl(dev, 0, 0, alloc_raw, pso_raw, std::ptr::null(), &mut cl_raw), S_OK);
        let cl = cl_raw as *mut D3d12CmdListObj;
        let clv = unsafe { &*(*cl).vtbl };
        let copy_buf: extern "win64" fn(*mut D3d12CmdListObj, *mut c_void, u64, *mut c_void, u64, u64) =
            unsafe { std::mem::transmute(clv.slots[15]) };
        let draw: extern "win64" fn(*mut D3d12CmdListObj, u32, u32, u32, u32) =
            unsafe { std::mem::transmute(clv.slots[12]) };
        let close_cl: extern "win64" fn(*mut D3d12CmdListObj) -> i32 =
            unsafe { std::mem::transmute(clv.slots[9]) };
        copy_buf(cl, dst_raw, 0, src_raw, 0, 16);
        draw(cl, 3, 1, 0, 0);
        assert_eq!(close_cl(cl), S_OK);

        // Execute on queue + signal Fence (slot 36)
        let mut fence_raw: *mut c_void = std::ptr::null_mut();
        let create_fence: extern "win64" fn(*mut D3d12DeviceObj, u64, u32, *const c_void, *mut *mut c_void) -> i32 =
            unsafe { std::mem::transmute(dv.slots[36]) };
        assert_eq!(create_fence(dev, 0, 0, std::ptr::null(), &mut fence_raw), S_OK);
        let fence = fence_raw as *mut D3d12FenceObj;

        let qv = unsafe { &*(*queue).vtbl };
        let exec: extern "win64" fn(*mut D3d12CmdQueueObj, u32, *const *mut D3d12CmdListObj) =
            unsafe { std::mem::transmute(qv.slots[10]) };
        let sig: extern "win64" fn(*mut D3d12CmdQueueObj, *mut D3d12FenceObj, u64) -> i32 =
            unsafe { std::mem::transmute(qv.slots[14]) };
        let list_arr = [cl];
        exec(queue, 1, list_arr.as_ptr());
        assert_eq!(sig(queue, fence, 7), S_OK);

        // Verify GPU copy executed, draw counted, and fence reached 7
        assert_eq!(&unsafe { &*dst }.backing.lock().unwrap()[..16], b"OSmund-D3D12-OK!");
        assert_eq!(unsafe { &*queue }.executed_draws.load(Ordering::Relaxed), 1);
        assert_eq!(unsafe { ((*(*fence).vtbl).get_completed_value)(fence) }, 7);

        // Also test full D3D12 triangle rasterization onto a SwapChain via RTV descriptor + GPU VA VB!
        let mut fac_raw: *mut c_void = std::ptr::null_mut();
        assert_eq!(crate::CreateDXGIFactory2(0, std::ptr::null(), &mut fac_raw), S_OK);
        let sc_desc1 = crate::DxgiSwapChainDesc1 {
            width: 160,
            height: 120,
            format: 28,
            stereo: 0,
            sample_count: 1,
            sample_quality: 0,
            buffer_usage: 0x20,
            buffer_count: 2,
            scaling: 0,
            swap_effect: 4,
            alpha_mode: 0,
            flags: 0,
        };
        let mut sc_raw: *mut c_void = std::ptr::null_mut();
        let fac = fac_raw as *mut crate::DxgiFactoryObj;
        assert_eq!(
            unsafe {
                ((*(*fac).vtbl).create_swap_chain_for_hwnd)(
                    fac,
                    q_raw,
                    0,
                    &sc_desc1,
                    std::ptr::null(),
                    std::ptr::null_mut(),
                    &mut sc_raw,
                )
            },
            S_OK
        );
        let sc = sc_raw as *mut SwapChainObj;
        let sv = unsafe { &*(*sc).vtbl };
        let get_bb_idx: extern "win64" fn(*mut SwapChainObj) -> u32 = unsafe { std::mem::transmute(sv.slots[36]) };
        assert_eq!(get_bb_idx(sc), 0);

        // Create RTV descriptor heap + bind swapchain to cpu_start
        let dh_desc = D3d12DescriptorHeapDesc { ty: 2, num_descriptors: 2, flags: 0, node_mask: 0 };
        let mut dh_raw: *mut c_void = std::ptr::null_mut();
        let create_dh: extern "win64" fn(*mut D3d12DeviceObj, *const D3d12DescriptorHeapDesc, *const c_void, *mut *mut c_void) -> i32 =
            unsafe { std::mem::transmute(dv.slots[14]) };
        assert_eq!(create_dh(dev, &dh_desc, std::ptr::null(), &mut dh_raw), S_OK);
        let dh = dh_raw as *mut D3d12DescHeapObj;
        let mut rtv_h = D3d12CpuDescriptorHandle::default();
        unsafe { ((*(*dh).vtbl).get_cpu_start)(dh, &mut rtv_h) };
        let create_rtv12: extern "win64" fn(*mut D3d12DeviceObj, *mut c_void, *const c_void, D3d12CpuDescriptorHandle) =
            unsafe { std::mem::transmute(dv.slots[20]) };
        create_rtv12(dev, sc_raw, std::ptr::null(), rtv_h);

        // Upload RGB triangle into `src` committed resource
        let verts: [[f32; 7]; 3] = [
            [0.0, 0.8, 0.2, 1.0, 0.0, 0.0, 1.0],
            [0.8, -0.8, 0.2, 0.0, 1.0, 0.0, 1.0],
            [-0.8, -0.8, 0.2, 0.0, 0.0, 1.0, 1.0],
        ];
        unsafe {
            let mut mp: *mut c_void = std::ptr::null_mut();
            assert_eq!(((*(*src).vtbl).map)(src, 0, std::ptr::null(), &mut mp), S_OK);
            std::ptr::copy_nonoverlapping(verts.as_ptr() as *const u8, mp as *mut u8, std::mem::size_of_val(&verts));
            ((*(*src).vtbl).unmap)(src, 0, std::ptr::null());
        }
        let vbv = D3d12VertexBufferView {
            buffer_location: unsafe { ((*(*src).vtbl).get_gpu_va)(src) },
            size_in_bytes: std::mem::size_of_val(&verts) as u32,
            stride_in_bytes: 28,
        };
        let reset_cl: extern "win64" fn(*mut D3d12CmdListObj, *mut c_void, *mut c_void) -> i32 =
            unsafe { std::mem::transmute(clv.slots[10]) };
        let om_set: extern "win64" fn(*mut D3d12CmdListObj, u32, *const D3d12CpuDescriptorHandle, i32, *const D3d12CpuDescriptorHandle) =
            unsafe { std::mem::transmute(clv.slots[46]) };
        let clr_rtv: extern "win64" fn(*mut D3d12CmdListObj, D3d12CpuDescriptorHandle, *const [f32; 4], u32, *const D3d12Rect) =
            unsafe { std::mem::transmute(clv.slots[48]) };
        let set_vb: extern "win64" fn(*mut D3d12CmdListObj, u32, u32, *const D3d12VertexBufferView) =
            unsafe { std::mem::transmute(clv.slots[44]) };
        let set_topo: extern "win64" fn(*mut D3d12CmdListObj, u32) =
            unsafe { std::mem::transmute(clv.slots[20]) };

        assert_eq!(reset_cl(cl, alloc_raw, pso_raw), S_OK);
        om_set(cl, 1, &rtv_h, 0, std::ptr::null());
        let clear_col = [0.1f32, 0.05, 0.15, 1.0];
        clr_rtv(cl, rtv_h, &clear_col, 0, std::ptr::null());
        set_topo(cl, TOPOLOGY_TRIANGLELIST);
        set_vb(cl, 0, 1, &vbv);
        draw(cl, 3, 1, 0, 0);
        assert_eq!(close_cl(cl), S_OK);
        exec(queue, 1, list_arr.as_ptr());

        let present_sc: extern "win64" fn(*mut SwapChainObj, u32, u32) -> i32 =
            unsafe { std::mem::transmute(sv.slots[8]) };
        assert_eq!(present_sc(sc, 0, 0), S_OK);
        assert_eq!(get_bb_idx(sc), 1);

        let surf = unsafe { &(*sc).surface };
        assert_eq!(&surf.color_buf[0..4], &[25, 12, 38, 255]);
        let center_off = (60 * 160 + 80) * 4;
        assert_ne!(&surf.color_buf[center_off..center_off + 4], &[25, 12, 38, 255]);

        // Release all COM objects cleanly
        unsafe {
            ((*(*dh).vtbl).release)(dh);
            let rel_sc: extern "win64" fn(*mut SwapChainObj) -> u32 = std::mem::transmute(sv.slots[2]);
            rel_sc(sc);
            ((*(*fac).vtbl).release)(fac);
            ((*(*fence).vtbl).release)(fence);
            let rel_cl: extern "win64" fn(*mut D3d12CmdListObj) -> u32 = std::mem::transmute(clv.slots[2]);
            rel_cl(cl);
            ((*(*dst).vtbl).release)(dst);
            ((*(*src).vtbl).release)(src);
            ((*(*pso).vtbl).release)(pso);
            ((*(*(alloc_raw as *mut D3d12CmdAllocObj)).vtbl).release)(alloc_raw as *mut D3d12CmdAllocObj);
            let rel_q: extern "win64" fn(*mut D3d12CmdQueueObj) -> u32 = std::mem::transmute(qv.slots[2]);
            rel_q(queue);
            let rel_d: extern "win64" fn(*mut D3d12DeviceObj) -> u32 = std::mem::transmute(dv.slots[2]);
            rel_d(dev);
        }
    }
}

}
pub use __win_abi_impl::*;
