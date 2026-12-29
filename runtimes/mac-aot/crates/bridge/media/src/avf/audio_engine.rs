//! `AVAudioEngine` node graph (`AVAudioNode`, `AVAudioMixerNode`, `AVAudioPlayerNode`,
//! `AVAudioSourceNode`, `AVAudioSinkNode`, `AVAudioUnitTimePitch`, `AVAudioFile`,
//! `AVAudioPlayer`, `AVAudioRecorder`), `AVAssetExportSession`, `AVAssetImageGenerator`,
//! `AVPlayerView`, and `AVCaptureScreenInput`.

use obuntu_abi_foundation::payload::{add_class_method, add_method, alloc_with_payload, define_class, get_class, payload_init_if_null};
use obuntu_abi_foundation::strings::nsstring_to_string;
use obuntu_abi_foundation::support::{send, Held};
use obuntu_abi_objc::dispatch::objc_autorelease;
use obuntu_abi_objc::runtime::objc_alloc_init;
use std::ffi::{c_char, c_void};
use std::sync::Mutex;

// --- AVAudioEngine & Nodes ---

#[derive(Default)]
struct NodeState { engine: Held, volume: f32, pan: f32, pitch: f32, rate: f32, playing: bool }
struct NodePayload(Mutex<NodeState>);
impl Default for NodePayload {
    fn default() -> Self {
        Self(Mutex::new(NodeState { engine: Held::default(), volume: 1.0, pan: 0.0, pitch: 0.0, rate: 1.0, playing: false }))
    }
}
fn node_data(o: *mut c_void) -> Option<&'static NodePayload> { unsafe { payload_init_if_null::<NodePayload>(o) } }

extern "C-unwind" fn node_engine(o: *mut c_void, _: *const c_char) -> *mut c_void { node_data(o).map_or(std::ptr::null_mut(), |p| p.0.lock().unwrap().engine.get()) }
extern "C-unwind" fn node_vol(o: *mut c_void, _: *const c_char) -> f32 { node_data(o).map_or(1.0, |p| p.0.lock().unwrap().volume) }
extern "C-unwind" fn node_set_vol(o: *mut c_void, _: *const c_char, v: f32) { if let Some(p) = node_data(o) { p.0.lock().unwrap().volume = v; } }
extern "C-unwind" fn node_pan(o: *mut c_void, _: *const c_char) -> f32 { node_data(o).map_or(0.0, |p| p.0.lock().unwrap().pan) }
extern "C-unwind" fn node_set_pan(o: *mut c_void, _: *const c_char, v: f32) { if let Some(p) = node_data(o) { p.0.lock().unwrap().pan = v; } }
extern "C-unwind" fn node_pitch(o: *mut c_void, _: *const c_char) -> f32 { node_data(o).map_or(0.0, |p| p.0.lock().unwrap().pitch) }
extern "C-unwind" fn node_set_pitch(o: *mut c_void, _: *const c_char, v: f32) { if let Some(p) = node_data(o) { p.0.lock().unwrap().pitch = v; } }
extern "C-unwind" fn node_rate(o: *mut c_void, _: *const c_char) -> f32 { node_data(o).map_or(1.0, |p| p.0.lock().unwrap().rate) }
extern "C-unwind" fn node_set_rate(o: *mut c_void, _: *const c_char, v: f32) { if let Some(p) = node_data(o) { p.0.lock().unwrap().rate = v; } }
extern "C-unwind" fn node_play(o: *mut c_void, _: *const c_char) { if let Some(p) = node_data(o) { p.0.lock().unwrap().playing = true; } }
extern "C-unwind" fn node_pause(o: *mut c_void, _: *const c_char) { if let Some(p) = node_data(o) { p.0.lock().unwrap().playing = false; } }
extern "C-unwind" fn node_playing(o: *mut c_void, _: *const c_char) -> bool { node_data(o).is_some_and(|p| p.0.lock().unwrap().playing) }
extern "C-unwind" fn node_init_blk(o: *mut c_void, _: *const c_char, _blk: *mut c_void) -> *mut c_void { o }
extern "C-unwind" fn node_init_fmt_blk(o: *mut c_void, _: *const c_char, _fmt: *mut c_void, _blk: *mut c_void) -> *mut c_void { o }
extern "C-unwind" fn node_noop(_: *mut c_void, _: *const c_char) {}

#[derive(Default)]
struct EngineState {
    nodes: Vec<Held>,
    main_mixer: Held,
    output: Held,
    input: Held,
    running: bool,
}
struct EnginePayload(Mutex<EngineState>);
impl Default for EnginePayload { fn default() -> Self { Self(Mutex::new(EngineState::default())) } }
fn eng_data(o: *mut c_void) -> Option<&'static EnginePayload> { unsafe { payload_init_if_null::<EnginePayload>(o) } }

extern "C-unwind" fn eng_attach(o: *mut c_void, _: *const c_char, node: *mut c_void) {
    if let Some(p) = eng_data(o) {
        if let Some(np) = node_data(node) { np.0.lock().unwrap().engine = Held::new(o); }
        p.0.lock().unwrap().nodes.push(Held::new(node));
    }
}
extern "C-unwind" fn eng_detach(o: *mut c_void, _: *const c_char, node: *mut c_void) {
    if let Some(p) = eng_data(o) {
        p.0.lock().unwrap().nodes.retain(|n| n.get() != node);
    }
}
extern "C-unwind" fn eng_connect(_: *mut c_void, _: *const c_char, _a: *mut c_void, _b: *mut c_void, _fmt: *mut c_void) {}
extern "C-unwind" fn eng_mixer(o: *mut c_void, _: *const c_char) -> *mut c_void {
    let Some(p) = eng_data(o) else { return std::ptr::null_mut() };
    let mut g = p.0.lock().unwrap();
    if g.main_mixer.get().is_null() {
        let m = objc_alloc_init(get_class("AVAudioMixerNode"));
        if let Some(np) = node_data(m) { np.0.lock().unwrap().engine = Held::new(o); }
        g.main_mixer = Held::new(m);
    }
    g.main_mixer.get()
}
extern "C-unwind" fn eng_output(o: *mut c_void, _: *const c_char) -> *mut c_void {
    let Some(p) = eng_data(o) else { return std::ptr::null_mut() };
    let mut g = p.0.lock().unwrap();
    if g.output.get().is_null() {
        let n = objc_alloc_init(get_class("AVAudioOutputNode"));
        if let Some(np) = node_data(n) { np.0.lock().unwrap().engine = Held::new(o); }
        g.output = Held::new(n);
    }
    g.output.get()
}
extern "C-unwind" fn eng_input(o: *mut c_void, _: *const c_char) -> *mut c_void {
    let Some(p) = eng_data(o) else { return std::ptr::null_mut() };
    let mut g = p.0.lock().unwrap();
    if g.input.get().is_null() {
        let n = objc_alloc_init(get_class("AVAudioInputNode"));
        if let Some(np) = node_data(n) { np.0.lock().unwrap().engine = Held::new(o); }
        g.input = Held::new(n);
    }
    g.input.get()
}
extern "C-unwind" fn eng_start(o: *mut c_void, _: *const c_char, _err: *mut *mut c_void) -> bool {
    if let Some(p) = eng_data(o) { p.0.lock().unwrap().running = true; }
    true
}
extern "C-unwind" fn eng_stop(o: *mut c_void, _: *const c_char) { if let Some(p) = eng_data(o) { p.0.lock().unwrap().running = false; } }
extern "C-unwind" fn eng_running(o: *mut c_void, _: *const c_char) -> bool { eng_data(o).is_some_and(|p| p.0.lock().unwrap().running) }

// --- AVAudioFile, AVAudioPlayer, AVAudioRecorder ---

#[derive(Default)]
struct AudioFileState { url: Held, pos: i64, len: i64 }
struct AudioFilePayload(Mutex<AudioFileState>);
impl Default for AudioFilePayload { fn default() -> Self { Self(Mutex::new(AudioFileState::default())) } }
fn af_data(o: *mut c_void) -> Option<&'static AudioFilePayload> { unsafe { payload_init_if_null::<AudioFilePayload>(o) } }
extern "C-unwind" fn af_init_read(o: *mut c_void, _: *const c_char, url: *mut c_void, _err: *mut *mut c_void) -> *mut c_void {
    if let Some(p) = af_data(o) { p.0.lock().unwrap().url = Held::new(url); }
    o
}
extern "C-unwind" fn af_init_write(o: *mut c_void, _: *const c_char, url: *mut c_void, _settings: *mut c_void, _err: *mut *mut c_void) -> *mut c_void {
    if let Some(p) = af_data(o) { p.0.lock().unwrap().url = Held::new(url); }
    o
}
extern "C-unwind" fn af_url(o: *mut c_void, _: *const c_char) -> *mut c_void { af_data(o).map_or(std::ptr::null_mut(), |p| p.0.lock().unwrap().url.get()) }
extern "C-unwind" fn af_len(o: *mut c_void, _: *const c_char) -> i64 { af_data(o).map_or(0, |p| p.0.lock().unwrap().len) }
extern "C-unwind" fn af_pos(o: *mut c_void, _: *const c_char) -> i64 { af_data(o).map_or(0, |p| p.0.lock().unwrap().pos) }
extern "C-unwind" fn af_set_pos(o: *mut c_void, _: *const c_char, v: i64) { if let Some(p) = af_data(o) { p.0.lock().unwrap().pos = v; } }

struct AudioPlayerState { url: Held, del: Held, playing: bool, volume: f32, rate: f32, time: f64, duration: f64 }
impl Default for AudioPlayerState {
    fn default() -> Self {
        Self { url: Held::default(), del: Held::default(), playing: false, volume: 1.0, rate: 1.0, time: 0.0, duration: 0.0 }
    }
}
struct AudioPlayerPayload(Mutex<AudioPlayerState>);
impl Default for AudioPlayerPayload { fn default() -> Self { Self(Mutex::new(AudioPlayerState::default())) } }
fn ap_data(o: *mut c_void) -> Option<&'static AudioPlayerPayload> { unsafe { payload_init_if_null::<AudioPlayerPayload>(o) } }
extern "C-unwind" fn ap_init_url(o: *mut c_void, _: *const c_char, url: *mut c_void, _err: *mut *mut c_void) -> *mut c_void {
    if let Some(p) = ap_data(o) { p.0.lock().unwrap().url = Held::new(url); }
    o
}
extern "C-unwind" fn ap_init_data(o: *mut c_void, _: *const c_char, _data: *mut c_void, _err: *mut *mut c_void) -> *mut c_void { o }
extern "C-unwind" fn ap_play(o: *mut c_void, _: *const c_char) -> bool { if let Some(p) = ap_data(o) { p.0.lock().unwrap().playing = true; } true }
extern "C-unwind" fn ap_stop(o: *mut c_void, _: *const c_char) { if let Some(p) = ap_data(o) { p.0.lock().unwrap().playing = false; } }
extern "C-unwind" fn ap_is_playing(o: *mut c_void, _: *const c_char) -> bool { ap_data(o).is_some_and(|p| p.0.lock().unwrap().playing) }
extern "C-unwind" fn ap_vol(o: *mut c_void, _: *const c_char) -> f32 { ap_data(o).map_or(1.0, |p| p.0.lock().unwrap().volume) }
extern "C-unwind" fn ap_set_vol(o: *mut c_void, _: *const c_char, v: f32) { if let Some(p) = ap_data(o) { p.0.lock().unwrap().volume = v; } }
extern "C-unwind" fn ap_rate(o: *mut c_void, _: *const c_char) -> f32 { ap_data(o).map_or(1.0, |p| p.0.lock().unwrap().rate) }
extern "C-unwind" fn ap_set_rate(o: *mut c_void, _: *const c_char, v: f32) { if let Some(p) = ap_data(o) { p.0.lock().unwrap().rate = v; } }
extern "C-unwind" fn ap_time(o: *mut c_void, _: *const c_char) -> f64 { ap_data(o).map_or(0.0, |p| p.0.lock().unwrap().time) }
extern "C-unwind" fn ap_set_time(o: *mut c_void, _: *const c_char, v: f64) { if let Some(p) = ap_data(o) { p.0.lock().unwrap().time = v; } }
extern "C-unwind" fn ap_dur(o: *mut c_void, _: *const c_char) -> f64 { ap_data(o).map_or(0.0, |p| p.0.lock().unwrap().duration) }
extern "C-unwind" fn ap_del(o: *mut c_void, _: *const c_char) -> *mut c_void { ap_data(o).map_or(std::ptr::null_mut(), |p| p.0.lock().unwrap().del.get()) }
extern "C-unwind" fn ap_set_del(o: *mut c_void, _: *const c_char, v: *mut c_void) { if let Some(p) = ap_data(o) { p.0.lock().unwrap().del = Held::new(v); } }
extern "C-unwind" fn ap_url(o: *mut c_void, _: *const c_char) -> *mut c_void { ap_data(o).map_or(std::ptr::null_mut(), |p| p.0.lock().unwrap().url.get()) }

// --- AVAssetExportSession, AVAssetImageGenerator, AVPlayerView, AVCaptureScreenInput ---

#[derive(Default)]
struct ExportState { asset: Held, preset: Held, out_url: Held, out_type: Held, status: isize }
struct ExportPayload(Mutex<ExportState>);
impl Default for ExportPayload { fn default() -> Self { Self(Mutex::new(ExportState::default())) } }
fn ex_data(o: *mut c_void) -> Option<&'static ExportPayload> { unsafe { payload_init_if_null::<ExportPayload>(o) } }
extern "C-unwind" fn ex_init(o: *mut c_void, _: *const c_char, asset: *mut c_void, preset: *mut c_void) -> *mut c_void {
    if let Some(p) = ex_data(o) {
        let mut g = p.0.lock().unwrap();
        g.asset = Held::new(asset);
        g.preset = Held::new(preset);
    }
    o
}
extern "C-unwind" fn ex_factory(_: *mut c_void, _: *const c_char, asset: *mut c_void, preset: *mut c_void) -> *mut c_void {
    objc_autorelease(alloc_with_payload(get_class("AVAssetExportSession"), ExportPayload(Mutex::new(ExportState { asset: Held::new(asset), preset: Held::new(preset), ..Default::default() }))))
}
extern "C-unwind" fn ex_out_url(o: *mut c_void, _: *const c_char) -> *mut c_void { ex_data(o).map_or(std::ptr::null_mut(), |p| p.0.lock().unwrap().out_url.get()) }
extern "C-unwind" fn ex_set_out_url(o: *mut c_void, _: *const c_char, v: *mut c_void) { if let Some(p) = ex_data(o) { p.0.lock().unwrap().out_url = Held::new(v); } }
extern "C-unwind" fn ex_out_type(o: *mut c_void, _: *const c_char) -> *mut c_void { ex_data(o).map_or(std::ptr::null_mut(), |p| p.0.lock().unwrap().out_type.get()) }
extern "C-unwind" fn ex_set_out_type(o: *mut c_void, _: *const c_char, v: *mut c_void) { if let Some(p) = ex_data(o) { p.0.lock().unwrap().out_type = Held::new(v); } }
extern "C-unwind" fn ex_status(o: *mut c_void, _: *const c_char) -> isize { ex_data(o).map_or(0, |p| p.0.lock().unwrap().status) }
extern "C-unwind" fn ex_export(o: *mut c_void, _: *const c_char, completion: *mut c_void) {
    if let Some(p) = ex_data(o) {
        let mut g = p.0.lock().unwrap();
        let src_url = if !g.asset.get().is_null() { send(g.asset.get(), "URL", &[]) } else { std::ptr::null_mut() };
        let src_p = if !src_url.is_null() { nsstring_to_string(send(src_url, "path", &[])) } else { None };
        let dst_p = if !g.out_url.get().is_null() { nsstring_to_string(send(g.out_url.get(), "path", &[])) } else { None };
        if let (Some(s), Some(d)) = (src_p, dst_p) {
            if std::fs::copy(s, d).is_ok() { g.status = 3; } else { g.status = 4; }
        } else {
            g.status = 4;
        }
    }
    if !completion.is_null() {
        let blk = obuntu_abi_objc::blocks::block_copy(completion);
        let invoke = unsafe { *((blk as *const usize).add(2)) };
        if invoke >= 0x1000 { obuntu_abi_darwin::guest_call::call_c(invoke, &[blk as u64]); }
        obuntu_abi_objc::blocks::block_release(blk);
    }
}

#[derive(Default)]
struct ImgGenState { asset: Held, applies_transform: bool }
struct ImgGenPayload(Mutex<ImgGenState>);
impl Default for ImgGenPayload { fn default() -> Self { Self(Mutex::new(ImgGenState::default())) } }
fn ig_data(o: *mut c_void) -> Option<&'static ImgGenPayload> { unsafe { payload_init_if_null::<ImgGenPayload>(o) } }
extern "C-unwind" fn ig_init(o: *mut c_void, _: *const c_char, asset: *mut c_void) -> *mut c_void {
    if let Some(p) = ig_data(o) { p.0.lock().unwrap().asset = Held::new(asset); }
    o
}
extern "C-unwind" fn ig_factory(_: *mut c_void, _: *const c_char, asset: *mut c_void) -> *mut c_void {
    objc_autorelease(alloc_with_payload(get_class("AVAssetImageGenerator"), ImgGenPayload(Mutex::new(ImgGenState { asset: Held::new(asset), applies_transform: false }))))
}
extern "C-unwind" fn ig_applies(o: *mut c_void, _: *const c_char) -> bool { ig_data(o).is_some_and(|p| p.0.lock().unwrap().applies_transform) }
extern "C-unwind" fn ig_set_applies(o: *mut c_void, _: *const c_char, v: bool) { if let Some(p) = ig_data(o) { p.0.lock().unwrap().applies_transform = v; } }
extern "C-unwind" fn ig_copy_img(_: *mut c_void, _: *const c_char, _t: crate::time::CMTime, _actual: *mut crate::time::CMTime, _err: *mut *mut c_void) -> *mut c_void {
    std::ptr::null_mut()
}

#[derive(Default)]
struct PlayerViewState { player: Held, controls_style: isize }
struct PlayerViewPayload(Mutex<PlayerViewState>);
impl Default for PlayerViewPayload { fn default() -> Self { Self(Mutex::new(PlayerViewState::default())) } }
fn pv_data(o: *mut c_void) -> Option<&'static PlayerViewPayload> { unsafe { payload_init_if_null::<PlayerViewPayload>(o) } }
extern "C-unwind" fn pv_player(o: *mut c_void, _: *const c_char) -> *mut c_void { pv_data(o).map_or(std::ptr::null_mut(), |p| p.0.lock().unwrap().player.get()) }
extern "C-unwind" fn pv_set_player(o: *mut c_void, _: *const c_char, v: *mut c_void) { if let Some(p) = pv_data(o) { p.0.lock().unwrap().player = Held::new(v); } }
extern "C-unwind" fn pv_style(o: *mut c_void, _: *const c_char) -> isize { pv_data(o).map_or(0, |p| p.0.lock().unwrap().controls_style) }
extern "C-unwind" fn pv_set_style(o: *mut c_void, _: *const c_char, v: isize) { if let Some(p) = pv_data(o) { p.0.lock().unwrap().controls_style = v; } }

extern "C-unwind" fn si_init_display(o: *mut c_void, _: *const c_char, _display_id: u32) -> *mut c_void { o }

pub fn register() {
    let ns_obj = get_class("NSObject");
    let ns_view = get_class("NSView");
    let cap_in = get_class("AVCaptureInput");

    let node = define_class::<NodePayload>("AVAudioNode", ns_obj);
    add_method(node, "engine", node_engine as *const c_void);
    add_method(node, "reset", node_noop as *const c_void);

    let io = define_class::<NodePayload>("AVAudioIONode", node);
    let _in_node = define_class::<NodePayload>("AVAudioInputNode", io);
    let _out_node = define_class::<NodePayload>("AVAudioOutputNode", io);

    let mixer = define_class::<NodePayload>("AVAudioMixerNode", node);
    add_method(mixer, "outputVolume", node_vol as *const c_void);
    add_method(mixer, "setOutputVolume:", node_set_vol as *const c_void);
    add_method(mixer, "volume", node_vol as *const c_void);
    add_method(mixer, "setVolume:", node_set_vol as *const c_void);
    add_method(mixer, "pan", node_pan as *const c_void);
    add_method(mixer, "setPan:", node_set_pan as *const c_void);

    let pn = define_class::<NodePayload>("AVAudioPlayerNode", node);
    add_method(pn, "play", node_play as *const c_void);
    add_method(pn, "pause", node_pause as *const c_void);
    add_method(pn, "stop", node_pause as *const c_void);
    add_method(pn, "isPlaying", node_playing as *const c_void);
    add_method(pn, "volume", node_vol as *const c_void);
    add_method(pn, "setVolume:", node_set_vol as *const c_void);

    let src = define_class::<NodePayload>("AVAudioSourceNode", node);
    add_method(src, "initWithRenderBlock:", node_init_blk as *const c_void);
    add_method(src, "initWithFormat:renderBlock:", node_init_fmt_blk as *const c_void);

    let sink = define_class::<NodePayload>("AVAudioSinkNode", node);
    add_method(sink, "initWithReceiverBlock:", node_init_blk as *const c_void);

    let unit = define_class::<NodePayload>("AVAudioUnit", node);
    let tp = define_class::<NodePayload>("AVAudioUnitTimePitch", unit);
    add_method(tp, "pitch", node_pitch as *const c_void);
    add_method(tp, "setPitch:", node_set_pitch as *const c_void);
    add_method(tp, "rate", node_rate as *const c_void);
    add_method(tp, "setRate:", node_set_rate as *const c_void);

    let eng = define_class::<EnginePayload>("AVAudioEngine", ns_obj);
    add_method(eng, "attachNode:", eng_attach as *const c_void);
    add_method(eng, "detachNode:", eng_detach as *const c_void);
    add_method(eng, "connect:to:format:", eng_connect as *const c_void);
    add_method(eng, "mainMixerNode", eng_mixer as *const c_void);
    add_method(eng, "outputNode", eng_output as *const c_void);
    add_method(eng, "inputNode", eng_input as *const c_void);
    add_method(eng, "prepare", node_noop as *const c_void);
    add_method(eng, "startAndReturnError:", eng_start as *const c_void);
    add_method(eng, "pause", eng_stop as *const c_void);
    add_method(eng, "stop", eng_stop as *const c_void);
    add_method(eng, "isRunning", eng_running as *const c_void);

    let af = define_class::<AudioFilePayload>("AVAudioFile", ns_obj);
    add_method(af, "initForReading:error:", af_init_read as *const c_void);
    add_method(af, "initForWriting:settings:error:", af_init_write as *const c_void);
    add_method(af, "url", af_url as *const c_void);
    add_method(af, "length", af_len as *const c_void);
    add_method(af, "framePosition", af_pos as *const c_void);
    add_method(af, "setFramePosition:", af_set_pos as *const c_void);

    let ap = define_class::<AudioPlayerPayload>("AVAudioPlayer", ns_obj);
    add_method(ap, "initWithContentsOfURL:error:", ap_init_url as *const c_void);
    add_method(ap, "initWithData:error:", ap_init_data as *const c_void);
    add_method(ap, "prepareToPlay", ap_play as *const c_void);
    add_method(ap, "play", ap_play as *const c_void);
    add_method(ap, "pause", ap_stop as *const c_void);
    add_method(ap, "stop", ap_stop as *const c_void);
    add_method(ap, "isPlaying", ap_is_playing as *const c_void);
    add_method(ap, "volume", ap_vol as *const c_void);
    add_method(ap, "setVolume:", ap_set_vol as *const c_void);
    add_method(ap, "rate", ap_rate as *const c_void);
    add_method(ap, "setRate:", ap_set_rate as *const c_void);
    add_method(ap, "currentTime", ap_time as *const c_void);
    add_method(ap, "setCurrentTime:", ap_set_time as *const c_void);
    add_method(ap, "duration", ap_dur as *const c_void);
    add_method(ap, "delegate", ap_del as *const c_void);
    add_method(ap, "setDelegate:", ap_set_del as *const c_void);
    add_method(ap, "url", ap_url as *const c_void);

    let ar = define_class::<AudioPlayerPayload>("AVAudioRecorder", ns_obj);
    add_method(ar, "initWithURL:settings:error:", af_init_write as *const c_void);
    add_method(ar, "record", ap_play as *const c_void);
    add_method(ar, "stop", ap_stop as *const c_void);
    add_method(ar, "isRecording", ap_is_playing as *const c_void);
    add_method(ar, "url", ap_url as *const c_void);

    let ex = define_class::<ExportPayload>("AVAssetExportSession", ns_obj);
    add_class_method(ex, "exportSessionWithAsset:presetName:", ex_factory as *const c_void);
    add_method(ex, "initWithAsset:presetName:", ex_init as *const c_void);
    add_method(ex, "outputURL", ex_out_url as *const c_void);
    add_method(ex, "setOutputURL:", ex_set_out_url as *const c_void);
    add_method(ex, "outputFileType", ex_out_type as *const c_void);
    add_method(ex, "setOutputFileType:", ex_set_out_type as *const c_void);
    add_method(ex, "status", ex_status as *const c_void);
    add_method(ex, "exportAsynchronouslyWithCompletionHandler:", ex_export as *const c_void);

    let ig = define_class::<ImgGenPayload>("AVAssetImageGenerator", ns_obj);
    add_class_method(ig, "assetImageGeneratorWithAsset:", ig_factory as *const c_void);
    add_method(ig, "initWithAsset:", ig_init as *const c_void);
    add_method(ig, "appliesPreferredTrackTransform", ig_applies as *const c_void);
    add_method(ig, "setAppliesPreferredTrackTransform:", ig_set_applies as *const c_void);
    add_method(ig, "copyCGImageAtTime:actualTime:error:", ig_copy_img as *const c_void);

    let pv = define_class::<PlayerViewPayload>("AVPlayerView", if ns_view.is_null() { ns_obj } else { ns_view });
    add_method(pv, "player", pv_player as *const c_void);
    add_method(pv, "setPlayer:", pv_set_player as *const c_void);
    add_method(pv, "controlsStyle", pv_style as *const c_void);
    add_method(pv, "setControlsStyle:", pv_set_style as *const c_void);

    let si = define_class::<u8>("AVCaptureScreenInput", if cap_in.is_null() { ns_obj } else { cap_in });
    add_method(si, "initWithDisplayID:", si_init_display as *const c_void);
}
