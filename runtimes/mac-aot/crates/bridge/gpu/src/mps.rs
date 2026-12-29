//! Metal Tile Pipeline & Metal Performance Shaders (`MTLTileRenderPipelineDescriptor`,
//! `MPSCommandBuffer`, `MPSGraph`, `MPSGraphTensorData`, `MPSGraphConvolution2DOpDescriptor`,
//! `MPSGraphPooling2DOpDescriptor`).

use obuntu_abi_foundation::payload::{
    add_class_method, add_method, alloc_with_payload, define_class, get_class, payload_init_if_null,
};
use obuntu_abi_foundation::support::{send, Held};
use obuntu_abi_objc::dispatch::objc_autorelease;
use obuntu_abi_objc::runtime::{objc_alloc_init, object_getClass};
use std::collections::HashMap;
use std::ffi::{c_char, c_void};
use std::sync::Mutex;

// --- MTLTileRenderPipelineDescriptor ---

struct TilePipeState {
    label: Held,
    tile_fn: Held,
    sample_count: usize,
    matches_tile: bool,
    max_threads: usize,
}
impl Default for TilePipeState {
    fn default() -> Self {
        Self { label: Held::default(), tile_fn: Held::default(), sample_count: 1, matches_tile: false, max_threads: 1024 }
    }
}
struct TilePipePayload(Mutex<TilePipeState>);
impl Default for TilePipePayload { fn default() -> Self { Self(Mutex::new(TilePipeState::default())) } }
fn tp_data(o: *mut c_void) -> Option<&'static TilePipePayload> { unsafe { payload_init_if_null::<TilePipePayload>(o) } }

extern "C-unwind" fn tp_label(o: *mut c_void, _: *const c_char) -> *mut c_void { tp_data(o).map_or(std::ptr::null_mut(), |p| p.0.lock().unwrap().label.get()) }
extern "C-unwind" fn tp_set_label(o: *mut c_void, _: *const c_char, v: *mut c_void) { if let Some(p) = tp_data(o) { p.0.lock().unwrap().label = Held::new(v); } }
extern "C-unwind" fn tp_fn(o: *mut c_void, _: *const c_char) -> *mut c_void { tp_data(o).map_or(std::ptr::null_mut(), |p| p.0.lock().unwrap().tile_fn.get()) }
extern "C-unwind" fn tp_set_fn(o: *mut c_void, _: *const c_char, v: *mut c_void) { if let Some(p) = tp_data(o) { p.0.lock().unwrap().tile_fn = Held::new(v); } }
extern "C-unwind" fn tp_samples(o: *mut c_void, _: *const c_char) -> usize { tp_data(o).map_or(1, |p| p.0.lock().unwrap().sample_count) }
extern "C-unwind" fn tp_set_samples(o: *mut c_void, _: *const c_char, v: usize) { if let Some(p) = tp_data(o) { p.0.lock().unwrap().sample_count = v.max(1); } }
extern "C-unwind" fn tp_matches(o: *mut c_void, _: *const c_char) -> bool { tp_data(o).is_some_and(|p| p.0.lock().unwrap().matches_tile) }
extern "C-unwind" fn tp_set_matches(o: *mut c_void, _: *const c_char, v: bool) { if let Some(p) = tp_data(o) { p.0.lock().unwrap().matches_tile = v; } }
extern "C-unwind" fn tp_max_thr(o: *mut c_void, _: *const c_char) -> usize { tp_data(o).map_or(1024, |p| p.0.lock().unwrap().max_threads) }
extern "C-unwind" fn tp_set_max_thr(o: *mut c_void, _: *const c_char, v: usize) { if let Some(p) = tp_data(o) { p.0.lock().unwrap().max_threads = v; } }
extern "C-unwind" fn tp_reset(o: *mut c_void, _: *const c_char) { if let Some(p) = tp_data(o) { *p.0.lock().unwrap() = TilePipeState::default(); } }

// --- MPSCommandBuffer ---

#[derive(Default)]
struct MpsCmdBufState {
    cmd_buf: Held,
    queue: Held,
}
struct MpsCmdBufPayload(Mutex<MpsCmdBufState>);
impl Default for MpsCmdBufPayload { fn default() -> Self { Self(Mutex::new(MpsCmdBufState::default())) } }
fn mcb_data(o: *mut c_void) -> Option<&'static MpsCmdBufPayload> { unsafe { payload_init_if_null::<MpsCmdBufPayload>(o) } }

extern "C-unwind" fn mcb_with_cb(_: *mut c_void, _: *const c_char, cb: *mut c_void) -> *mut c_void {
    let obj = alloc_with_payload(get_class("MPSCommandBuffer"), MpsCmdBufPayload(Mutex::new(MpsCmdBufState { cmd_buf: Held::new(cb), queue: Held::default() })));
    objc_autorelease(obj)
}
extern "C-unwind" fn mcb_from_queue(_: *mut c_void, _: *const c_char, q: *mut c_void) -> *mut c_void {
    let cb = if !q.is_null() { send(q, "commandBuffer", &[]) } else { std::ptr::null_mut() };
    let obj = alloc_with_payload(get_class("MPSCommandBuffer"), MpsCmdBufPayload(Mutex::new(MpsCmdBufState { cmd_buf: Held::new(cb), queue: Held::new(q) })));
    objc_autorelease(obj)
}
extern "C-unwind" fn mcb_init_cb(o: *mut c_void, _: *const c_char, cb: *mut c_void) -> *mut c_void {
    if let Some(p) = mcb_data(o) { p.0.lock().unwrap().cmd_buf = Held::new(cb); }
    o
}
extern "C-unwind" fn mcb_root(o: *mut c_void, _: *const c_char) -> *mut c_void { mcb_data(o).map_or(std::ptr::null_mut(), |p| p.0.lock().unwrap().cmd_buf.get()) }
extern "C-unwind" fn mcb_commit(o: *mut c_void, _: *const c_char) {
    let cb = mcb_data(o).map_or(std::ptr::null_mut(), |p| p.0.lock().unwrap().cmd_buf.get());
    if !cb.is_null() { send(cb, "commit", &[]); }
}
extern "C-unwind" fn mcb_commit_continue(o: *mut c_void, _: *const c_char) {
    if let Some(p) = mcb_data(o) {
        let (cb, q) = {
            let g = p.0.lock().unwrap();
            (g.cmd_buf.get(), g.queue.get())
        };
        if !cb.is_null() { send(cb, "commit", &[]); }
        if !q.is_null() {
            let next = send(q, "commandBuffer", &[]);
            p.0.lock().unwrap().cmd_buf = Held::new(next);
        }
    }
}
extern "C-unwind" fn mcb_wait(o: *mut c_void, _: *const c_char) {
    let cb = mcb_data(o).map_or(std::ptr::null_mut(), |p| p.0.lock().unwrap().cmd_buf.get());
    if !cb.is_null() { send(cb, "waitUntilCompleted", &[]); }
}

// --- MPSGraph, TensorData, Conv2D & Pool2D Descriptors ---

#[derive(Default)]
struct TensorDataState {
    device: Held,
    shape: Held,
    data_type: u32,
    bytes: Vec<u8>,
}
struct TensorDataPayload(Mutex<TensorDataState>);
impl Default for TensorDataPayload { fn default() -> Self { Self(Mutex::new(TensorDataState::default())) } }
fn td_data(o: *mut c_void) -> Option<&'static TensorDataPayload> { unsafe { payload_init_if_null::<TensorDataPayload>(o) } }

extern "C-unwind" fn td_init_buf(o: *mut c_void, _: *const c_char, buf: *mut c_void, shape: *mut c_void, dtype: u32) -> *mut c_void {
    if let Some(p) = td_data(o) {
        let mut g = p.0.lock().unwrap();
        g.shape = Held::new(shape);
        g.data_type = dtype;
        if !buf.is_null() {
            let len = send(buf, "length", &[]) as usize;
            let ptr = send(buf, "contents", &[]) as *const u8;
            if !ptr.is_null() && len > 0 && len < 256 * 1024 * 1024 {
                g.bytes = unsafe { std::slice::from_raw_parts(ptr, len) }.to_vec();
            }
        }
    }
    o
}
extern "C-unwind" fn td_init_data(o: *mut c_void, _: *const c_char, dev: *mut c_void, data: *mut c_void, shape: *mut c_void, dtype: u32) -> *mut c_void {
    if let Some(p) = td_data(o) {
        let mut g = p.0.lock().unwrap();
        g.device = Held::new(dev);
        g.shape = Held::new(shape);
        g.data_type = dtype;
        g.bytes = obuntu_abi_foundation::values::nsdata_to_vec(data).unwrap_or_default();
    }
    o
}
extern "C-unwind" fn td_shape(o: *mut c_void, _: *const c_char) -> *mut c_void { td_data(o).map_or(std::ptr::null_mut(), |p| p.0.lock().unwrap().shape.get()) }
extern "C-unwind" fn td_dtype(o: *mut c_void, _: *const c_char) -> u32 { td_data(o).map_or(0, |p| p.0.lock().unwrap().data_type) }
extern "C-unwind" fn td_device(o: *mut c_void, _: *const c_char) -> *mut c_void { td_data(o).map_or(std::ptr::null_mut(), |p| p.0.lock().unwrap().device.get()) }

#[derive(Default)]
struct ConvDescState {
    sx: usize, sy: usize, dx: usize, dy: usize,
    pl: usize, pr: usize, pt: usize, pb: usize,
    pad_style: usize, data_layout: usize, weight_layout: usize, groups: usize,
}
struct ConvDescPayload(Mutex<ConvDescState>);
impl Default for ConvDescPayload {
    fn default() -> Self {
        Self(Mutex::new(ConvDescState { sx: 1, sy: 1, dx: 1, dy: 1, groups: 1, ..Default::default() }))
    }
}
fn cd_data(o: *mut c_void) -> Option<&'static ConvDescPayload> { unsafe { payload_init_if_null::<ConvDescPayload>(o) } }
extern "C-unwind" fn cd_desc(_: *mut c_void, _: *const c_char, sx: usize, sy: usize, dx: usize, dy: usize) -> *mut c_void {
    let obj = objc_alloc_init(get_class("MPSGraphConvolution2DOpDescriptor"));
    if let Some(p) = cd_data(obj) {
        let mut g = p.0.lock().unwrap();
        g.sx = sx.max(1); g.sy = sy.max(1); g.dx = dx.max(1); g.dy = dy.max(1);
    }
    objc_autorelease(obj)
}
extern "C-unwind" fn cd_set_groups(o: *mut c_void, _: *const c_char, v: usize) { if let Some(p) = cd_data(o) { p.0.lock().unwrap().groups = v.max(1); } }
extern "C-unwind" fn cd_groups(o: *mut c_void, _: *const c_char) -> usize { cd_data(o).map_or(1, |p| p.0.lock().unwrap().groups) }
extern "C-unwind" fn cd_set_pad_style(o: *mut c_void, _: *const c_char, v: usize) { if let Some(p) = cd_data(o) { p.0.lock().unwrap().pad_style = v; } }
extern "C-unwind" fn cd_set_layouts(o: *mut c_void, _: *const c_char, d: usize) { if let Some(p) = cd_data(o) { p.0.lock().unwrap().data_layout = d; } }
extern "C-unwind" fn cd_set_wlayout(o: *mut c_void, _: *const c_char, w: usize) { if let Some(p) = cd_data(o) { p.0.lock().unwrap().weight_layout = w; } }
extern "C-unwind" fn cd_set_pad_l(o: *mut c_void, _: *const c_char, v: usize) { if let Some(p) = cd_data(o) { p.0.lock().unwrap().pl = v; } }
extern "C-unwind" fn cd_set_pad_r(o: *mut c_void, _: *const c_char, v: usize) { if let Some(p) = cd_data(o) { p.0.lock().unwrap().pr = v; } }
extern "C-unwind" fn cd_set_pad_t(o: *mut c_void, _: *const c_char, v: usize) { if let Some(p) = cd_data(o) { p.0.lock().unwrap().pt = v; } }
extern "C-unwind" fn cd_set_pad_b(o: *mut c_void, _: *const c_char, v: usize) { if let Some(p) = cd_data(o) { p.0.lock().unwrap().pb = v; } }

#[derive(Default)]
struct PoolDescState { kw: usize, kh: usize, sx: usize, sy: usize, pad_style: usize, data_layout: usize }
struct PoolDescPayload(Mutex<PoolDescState>);
impl Default for PoolDescPayload {
    fn default() -> Self {
        Self(Mutex::new(PoolDescState { kw: 2, kh: 2, sx: 2, sy: 2, pad_style: 0, data_layout: 0 }))
    }
}
fn pd_data(o: *mut c_void) -> Option<&'static PoolDescPayload> { unsafe { payload_init_if_null::<PoolDescPayload>(o) } }
extern "C-unwind" fn pd_desc(_: *mut c_void, _: *const c_char, kw: usize, kh: usize, sx: usize, sy: usize) -> *mut c_void {
    let obj = objc_alloc_init(get_class("MPSGraphPooling2DOpDescriptor"));
    if let Some(p) = pd_data(obj) {
        let mut g = p.0.lock().unwrap();
        g.kw = kw.max(1); g.kh = kh.max(1); g.sx = sx.max(1); g.sy = sy.max(1);
    }
    objc_autorelease(obj)
}
extern "C-unwind" fn pd_set_pad(o: *mut c_void, _: *const c_char, v: usize) { if let Some(p) = pd_data(o) { p.0.lock().unwrap().pad_style = v; } }
extern "C-unwind" fn pd_set_layout(o: *mut c_void, _: *const c_char, v: usize) { if let Some(p) = pd_data(o) { p.0.lock().unwrap().data_layout = v; } }

#[derive(Default)]
struct MpsGraphState { options: u64 }
struct MpsGraphPayload(Mutex<MpsGraphState>);
impl Default for MpsGraphPayload { fn default() -> Self { Self(Mutex::new(MpsGraphState::default())) } }
fn mg_data(o: *mut c_void) -> Option<&'static MpsGraphPayload> { unsafe { payload_init_if_null::<MpsGraphPayload>(o) } }
extern "C-unwind" fn mg_opts(o: *mut c_void, _: *const c_char) -> u64 { mg_data(o).map_or(0, |p| p.0.lock().unwrap().options) }
extern "C-unwind" fn mg_set_opts(o: *mut c_void, _: *const c_char, v: u64) { if let Some(p) = mg_data(o) { p.0.lock().unwrap().options = v; } }

pub fn register_symbols(syms: &mut HashMap<&'static str, usize>) {
    obuntu_abi_foundation::init_foundation_classes();
    let ns_obj = get_class("NSObject");

    let tp = define_class::<TilePipePayload>("MTLTileRenderPipelineDescriptor", ns_obj);
    add_method(tp, "label", tp_label as *const c_void);
    add_method(tp, "setLabel:", tp_set_label as *const c_void);
    add_method(tp, "tileFunction", tp_fn as *const c_void);
    add_method(tp, "setTileFunction:", tp_set_fn as *const c_void);
    add_method(tp, "rasterSampleCount", tp_samples as *const c_void);
    add_method(tp, "setRasterSampleCount:", tp_set_samples as *const c_void);
    add_method(tp, "threadgroupSizeMatchesTileSize", tp_matches as *const c_void);
    add_method(tp, "setThreadgroupSizeMatchesTileSize:", tp_set_matches as *const c_void);
    add_method(tp, "maxTotalThreadsPerThreadgroup", tp_max_thr as *const c_void);
    add_method(tp, "setMaxTotalThreadsPerThreadgroup:", tp_set_max_thr as *const c_void);
    add_method(tp, "reset", tp_reset as *const c_void);

    let mcb = define_class::<MpsCmdBufPayload>("MPSCommandBuffer", ns_obj);
    add_class_method(mcb, "commandBufferWithCommandBuffer:", mcb_with_cb as *const c_void);
    add_class_method(mcb, "commandBufferFromCommandQueue:", mcb_from_queue as *const c_void);
    add_method(mcb, "initWithCommandBuffer:", mcb_init_cb as *const c_void);
    add_method(mcb, "commandBuffer", mcb_root as *const c_void);
    add_method(mcb, "rootCommandBuffer", mcb_root as *const c_void);
    add_method(mcb, "commit", mcb_commit as *const c_void);
    add_method(mcb, "commitAndContinue", mcb_commit_continue as *const c_void);
    add_method(mcb, "waitUntilCompleted", mcb_wait as *const c_void);

    let td = define_class::<TensorDataPayload>("MPSGraphTensorData", ns_obj);
    add_method(td, "initWithMTLBuffer:shape:dataType:", td_init_buf as *const c_void);
    add_method(td, "initWithDevice:data:shape:dataType:", td_init_data as *const c_void);
    add_method(td, "shape", td_shape as *const c_void);
    add_method(td, "dataType", td_dtype as *const c_void);
    add_method(td, "device", td_device as *const c_void);

    let cd = define_class::<ConvDescPayload>("MPSGraphConvolution2DOpDescriptor", ns_obj);
    add_class_method(cd, "descriptorWithStrideInX:strideInY:dilationRateInX:dilationRateInY:groups:paddingLeft:paddingRight:paddingTop:paddingBottom:paddingStyle:dataLayout:weightsLayout:", cd_desc as *const c_void);
    add_class_method(cd, "descriptorWithStrideInX:strideInY:dilationRateInX:dilationRateInY:groups:paddingStyle:dataLayout:weightsLayout:", cd_desc as *const c_void);
    add_method(cd, "groups", cd_groups as *const c_void);
    add_method(cd, "setGroups:", cd_set_groups as *const c_void);
    add_method(cd, "setPaddingStyle:", cd_set_pad_style as *const c_void);
    add_method(cd, "setDataLayout:", cd_set_layouts as *const c_void);
    add_method(cd, "setWeightsLayout:", cd_set_wlayout as *const c_void);
    add_method(cd, "setPaddingLeft:", cd_set_pad_l as *const c_void);
    add_method(cd, "setPaddingRight:", cd_set_pad_r as *const c_void);
    add_method(cd, "setPaddingTop:", cd_set_pad_t as *const c_void);
    add_method(cd, "setPaddingBottom:", cd_set_pad_b as *const c_void);

    let pd = define_class::<PoolDescPayload>("MPSGraphPooling2DOpDescriptor", ns_obj);
    add_class_method(pd, "descriptorWithKernelWidth:kernelHeight:strideInX:strideInY:dilationRateInX:dilationRateInY:paddingLeft:paddingRight:paddingTop:paddingBottom:paddingStyle:dataLayout:", pd_desc as *const c_void);
    add_class_method(pd, "descriptorWithKernelWidth:kernelHeight:strideInX:strideInY:paddingStyle:dataLayout:", pd_desc as *const c_void);
    add_method(pd, "setPaddingStyle:", pd_set_pad as *const c_void);
    add_method(pd, "setDataLayout:", pd_set_layout as *const c_void);

    let mg = define_class::<MpsGraphPayload>("MPSGraph", ns_obj);
    add_method(mg, "options", mg_opts as *const c_void);
    add_method(mg, "setOptions:", mg_set_opts as *const c_void);

    for name in [
        "MTLTileRenderPipelineDescriptor",
        "MPSCommandBuffer",
        "MPSGraph",
        "MPSGraphTensorData",
        "MPSGraphConvolution2DOpDescriptor",
        "MPSGraphPooling2DOpDescriptor",
    ] {
        let cls = get_class(name);
        if !cls.is_null() {
            let meta = object_getClass(cls as *const c_void);
            syms.insert(Box::leak(format!("_OBJC_CLASS_$_{name}").into_boxed_str()), cls as usize);
            syms.insert(Box::leak(format!("_OBJC_METACLASS_$_{name}").into_boxed_str()), meta as usize);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mps_and_tile_pipeline_descriptors_register_and_store_state() {
        let mut syms = HashMap::new();
        register_symbols(&mut syms);
        assert!(syms.contains_key("_OBJC_CLASS_$_MTLTileRenderPipelineDescriptor"));
        assert!(syms.contains_key("_OBJC_CLASS_$_MPSGraph"));
        let tp = objc_alloc_init(get_class("MTLTileRenderPipelineDescriptor"));
        send(tp, "setRasterSampleCount:", &[4]);
        assert_eq!(send(tp, "rasterSampleCount", &[]) as usize, 4);
        send(tp, "reset", &[]);
        assert_eq!(send(tp, "rasterSampleCount", &[]) as usize, 1);
    }
}
