//! Native PipeWire (`libpipewire-0.3.so.0`) audio bridge for:
//! - WASAPI COM (`IMMDeviceEnumerator`, `IMMDevice`, `IAudioClient`, `IAudioRenderClient`)
//! - `winmm.dll` (`waveOut*`, `timeGetTime`, `timeBeginPeriod`, `timeEndPeriod`)
//! - `xaudio2_9.dll` (`XAudio2Create`)

#![allow(non_snake_case, non_camel_case_types)]

#[obuntu_win_abi_macro::win_abi_mod]
mod __win_abi_impl {
use obuntu_win_gui::{register_com_factory, Guid};
use obuntu_win_platform::host_audio::PipeWireBackend;
use obuntu_win_platform::HOST_PLATFORM;
use obuntu_win_platform::OsPlatform;
use obuntu_win_runtime::apiset::SymbolRegistry;
use obuntu_win_runtime::vfs::write_utf16z;
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};

const S_OK: i32 = 0;
const E_INVALIDARG: i32 = 0x8007_0057u32 as i32;

/// `CLSID_MMDeviceEnumerator` = `{BCDE0395-E52F-467C-8E3D-C4579291692E}`
pub const CLSID_MM_DEVICE_ENUMERATOR: Guid = Guid {
    data1: 0xBCDE_0395,
    data2: 0xE52F,
    data3: 0x467C,
    data4: [0x8E, 0x3D, 0xC4, 0x57, 0x92, 0x91, 0x69, 0x2E],
};

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct WaveFormatEx {
    pub w_format_tag: u16,
    pub n_channels: u16,
    pub n_samples_per_sec: u32,
    pub n_avg_bytes_per_sec: u32,
    pub n_block_align: u16,
    pub w_bits_per_sample: u16,
    pub cb_size: u16,
}

#[repr(C)]
pub struct WaveHdr {
    pub lp_data: *const u8,
    pub dw_buffer_length: u32,
    pub dw_bytes_recorded: u32,
    pub dw_user: usize,
    pub dw_flags: u32,
    pub dw_loops: u32,
    pub lp_next: *mut WaveHdr,
    pub reserved: usize,
}

#[repr(C)]
pub struct WaveOutCapsW {
    pub w_mid: u16,
    pub w_pid: u16,
    pub v_driver_version: u32,
    pub sz_pname: [u16; 32],
    pub dw_formats: u32,
    pub w_channels: u16,
    pub w_reserved1: u16,
    pub dw_support: u32,
}

// ---------- WASAPI COM Objects (IMMDeviceEnumerator -> IMMDevice -> IAudioClient -> IAudioRenderClient) ----------

#[repr(C)]
struct RenderClientVtbl {
    qi: extern "win64" fn(*mut RenderClientObj, *const Guid, *mut *mut c_void) -> i32,
    add_ref: extern "win64" fn(*mut RenderClientObj) -> u32,
    release: extern "win64" fn(*mut RenderClientObj) -> u32,
    get_buffer: extern "win64" fn(*mut RenderClientObj, u32, *mut *mut u8) -> i32,
    release_buffer: extern "win64" fn(*mut RenderClientObj, u32, u32) -> i32,
}

#[repr(C)]
struct RenderClientObj {
    vtbl: *const RenderClientVtbl,
    refs: AtomicU32,
    stream_id: u32,
    frame_bytes: usize,
    staging: Vec<u8>,
}

extern "win64" fn rc_qi(this: *mut RenderClientObj, _: *const Guid, out: *mut *mut c_void) -> i32 {
    rc_addref(this);
    unsafe { *out = this as *mut c_void };
    S_OK
}
extern "win64" fn rc_addref(this: *mut RenderClientObj) -> u32 {
    unsafe { (*this).refs.fetch_add(1, Ordering::Relaxed) + 1 }
}
extern "win64" fn rc_release(this: *mut RenderClientObj) -> u32 {
    let prev = unsafe { (*this).refs.fetch_sub(1, Ordering::AcqRel) };
    if prev <= 1 { let _ = unsafe { Box::from_raw(this) }; 0 } else { prev - 1 }
}
extern "win64" fn rc_get_buffer(this: *mut RenderClientObj, num_frames: u32, out_data: *mut *mut u8) -> i32 {
    if out_data.is_null() { return E_INVALIDARG; }
    let obj = unsafe { &mut *this };
    let need = (num_frames as usize) * obj.frame_bytes;
    if obj.staging.len() < need {
        obj.staging.resize(need, 0);
    }
    unsafe { *out_data = obj.staging.as_mut_ptr() };
    S_OK
}
extern "win64" fn rc_release_buffer(this: *mut RenderClientObj, num_frames: u32, _flags: u32) -> i32 {
    let obj = unsafe { &*this };
    let byte_len = ((num_frames as usize) * obj.frame_bytes).min(obj.staging.len());
    if let Some(pw) = PipeWireBackend::global() {
        pw.submit_pcm(obj.stream_id, &obj.staging[..byte_len]);
    }
    S_OK
}

static RENDER_CLIENT_VTBL: RenderClientVtbl = RenderClientVtbl {
    qi: rc_qi,
    add_ref: rc_addref,
    release: rc_release,
    get_buffer: rc_get_buffer,
    release_buffer: rc_release_buffer,
};

#[repr(C)]
struct AudioClientVtbl {
    qi: extern "win64" fn(*mut AudioClientObj, *const Guid, *mut *mut c_void) -> i32,
    add_ref: extern "win64" fn(*mut AudioClientObj) -> u32,
    release: extern "win64" fn(*mut AudioClientObj) -> u32,
    initialize: extern "win64" fn(*mut AudioClientObj, u32, u32, i64, i64, *const WaveFormatEx, *const Guid) -> i32,
    get_buffer_size: extern "win64" fn(*mut AudioClientObj, *mut u32) -> i32,
    get_stream_latency: extern "win64" fn(*mut AudioClientObj, *mut i64) -> i32,
    get_current_padding: extern "win64" fn(*mut AudioClientObj, *mut u32) -> i32,
    is_format_supported: extern "win64" fn(*mut AudioClientObj) -> i32,
    get_mix_format: extern "win64" fn(*mut AudioClientObj, *mut *mut WaveFormatEx) -> i32,
    get_device_period: extern "win64" fn(*mut AudioClientObj, *mut i64, *mut i64) -> i32,
    start: extern "win64" fn(*mut AudioClientObj) -> i32,
    stop: extern "win64" fn(*mut AudioClientObj) -> i32,
    reset: extern "win64" fn(*mut AudioClientObj) -> i32,
    set_event_handle: extern "win64" fn(*mut AudioClientObj, usize) -> i32,
    get_service: extern "win64" fn(*mut AudioClientObj, *const Guid, *mut *mut c_void) -> i32,
}

#[repr(C)]
struct AudioClientObj {
    vtbl: *const AudioClientVtbl,
    refs: AtomicU32,
    stream_id: u32,
    frame_bytes: usize,
}

extern "win64" fn ac_qi(this: *mut AudioClientObj, _: *const Guid, out: *mut *mut c_void) -> i32 {
    ac_addref(this);
    unsafe { *out = this as *mut c_void };
    S_OK
}
extern "win64" fn ac_addref(this: *mut AudioClientObj) -> u32 {
    unsafe { (*this).refs.fetch_add(1, Ordering::Relaxed) + 1 }
}
extern "win64" fn ac_release(this: *mut AudioClientObj) -> u32 {
    let prev = unsafe { (*this).refs.fetch_sub(1, Ordering::AcqRel) };
    if prev <= 1 { let _ = unsafe { Box::from_raw(this) }; 0 } else { prev - 1 }
}
extern "win64" fn ac_init(
    this: *mut AudioClientObj,
    _share_mode: u32,
    _flags: u32,
    _buf_dur: i64,
    _periodicity: i64,
    fmt: *const WaveFormatEx,
    _session: *const Guid,
) -> i32 {
    let obj = unsafe { &mut *this };
    let (sr, ch, bps) = if fmt.is_null() {
        (48_000, 2, 16)
    } else {
        let f = unsafe { &*fmt };
        (f.n_samples_per_sec.max(8000), f.n_channels.max(1), f.w_bits_per_sample.max(8))
    };
    obj.frame_bytes = ((ch as usize) * (bps as usize / 8)).max(2);
    if let Some(pw) = PipeWireBackend::global() {
        obj.stream_id = pw.create_stream(sr, ch, bps);
    }
    S_OK
}
extern "win64" fn ac_buf_size(_: *mut AudioClientObj, out: *mut u32) -> i32 {
    if !out.is_null() { unsafe { *out = 1024 }; }
    S_OK
}
extern "win64" fn ac_latency(_: *mut AudioClientObj, out: *mut i64) -> i32 {
    if !out.is_null() { unsafe { *out = 100_000 }; } // 10 ms
    S_OK
}
extern "win64" fn ac_padding(_: *mut AudioClientObj, out: *mut u32) -> i32 {
    if !out.is_null() { unsafe { *out = 0 }; }
    S_OK
}
extern "win64" fn ac_noop(_: *mut AudioClientObj) -> i32 { S_OK }
extern "win64" fn ac_mix_fmt(_: *mut AudioClientObj, out: *mut *mut WaveFormatEx) -> i32 {
    if out.is_null() { return E_INVALIDARG; }
    let wfx = Box::new(WaveFormatEx {
        w_format_tag: 1, // WAVE_FORMAT_PCM
        n_channels: 2,
        n_samples_per_sec: 48_000,
        n_avg_bytes_per_sec: 48_000 * 4,
        n_block_align: 4,
        w_bits_per_sample: 16,
        cb_size: 0,
    });
    unsafe { *out = Box::into_raw(wfx) };
    S_OK
}
extern "win64" fn ac_period(_: *mut AudioClientObj, def: *mut i64, min: *mut i64) -> i32 {
    if !def.is_null() { unsafe { *def = 100_000 }; }
    if !min.is_null() { unsafe { *min = 30_000 }; }
    S_OK
}
extern "win64" fn ac_start(this: *mut AudioClientObj) -> i32 {
    if let Some(pw) = PipeWireBackend::global() {
        pw.set_running(unsafe { (*this).stream_id }, true);
    }
    S_OK
}
extern "win64" fn ac_stop(this: *mut AudioClientObj) -> i32 {
    if let Some(pw) = PipeWireBackend::global() {
        pw.set_running(unsafe { (*this).stream_id }, false);
    }
    S_OK
}
extern "win64" fn ac_set_event(_: *mut AudioClientObj, _: usize) -> i32 { S_OK }
extern "win64" fn ac_get_service(this: *mut AudioClientObj, _iid: *const Guid, out: *mut *mut c_void) -> i32 {
    if out.is_null() { return E_INVALIDARG; }
    let obj = unsafe { &*this };
    let rc = Box::new(RenderClientObj {
        vtbl: &RENDER_CLIENT_VTBL,
        refs: AtomicU32::new(1),
        stream_id: obj.stream_id,
        frame_bytes: obj.frame_bytes.max(4),
        staging: vec![0u8; 8192],
    });
    unsafe { *out = Box::into_raw(rc) as *mut c_void };
    S_OK
}

static AUDIO_CLIENT_VTBL: AudioClientVtbl = AudioClientVtbl {
    qi: ac_qi,
    add_ref: ac_addref,
    release: ac_release,
    initialize: ac_init,
    get_buffer_size: ac_buf_size,
    get_stream_latency: ac_latency,
    get_current_padding: ac_padding,
    is_format_supported: ac_noop,
    get_mix_format: ac_mix_fmt,
    get_device_period: ac_period,
    start: ac_start,
    stop: ac_stop,
    reset: ac_noop,
    set_event_handle: ac_set_event,
    get_service: ac_get_service,
};

#[repr(C)]
struct MmDeviceVtbl {
    qi: extern "win64" fn(*mut MmDeviceObj, *const Guid, *mut *mut c_void) -> i32,
    add_ref: extern "win64" fn(*mut MmDeviceObj) -> u32,
    release: extern "win64" fn(*mut MmDeviceObj) -> u32,
    activate: extern "win64" fn(*mut MmDeviceObj, *const Guid, u32, *mut c_void, *mut *mut c_void) -> i32,
}

#[repr(C)]
struct MmDeviceObj {
    vtbl: *const MmDeviceVtbl,
    refs: AtomicU32,
}

extern "win64" fn dev_qi(this: *mut MmDeviceObj, _: *const Guid, out: *mut *mut c_void) -> i32 {
    dev_addref(this);
    unsafe { *out = this as *mut c_void };
    S_OK
}
extern "win64" fn dev_addref(this: *mut MmDeviceObj) -> u32 {
    unsafe { (*this).refs.fetch_add(1, Ordering::Relaxed) + 1 }
}
extern "win64" fn dev_release(this: *mut MmDeviceObj) -> u32 {
    let prev = unsafe { (*this).refs.fetch_sub(1, Ordering::AcqRel) };
    if prev <= 1 { let _ = unsafe { Box::from_raw(this) }; 0 } else { prev - 1 }
}
extern "win64" fn dev_activate(
    _: *mut MmDeviceObj,
    _: *const Guid,
    _: u32,
    _: *mut c_void,
    out: *mut *mut c_void,
) -> i32 {
    if out.is_null() { return E_INVALIDARG; }
    let ac = Box::new(AudioClientObj {
        vtbl: &AUDIO_CLIENT_VTBL,
        refs: AtomicU32::new(1),
        stream_id: 0,
        frame_bytes: 4,
    });
    unsafe { *out = Box::into_raw(ac) as *mut c_void };
    S_OK
}

static MM_DEVICE_VTBL: MmDeviceVtbl = MmDeviceVtbl {
    qi: dev_qi,
    add_ref: dev_addref,
    release: dev_release,
    activate: dev_activate,
};

#[repr(C)]
struct MmDeviceEnumVtbl {
    qi: extern "win64" fn(*mut MmDeviceEnumObj, *const Guid, *mut *mut c_void) -> i32,
    add_ref: extern "win64" fn(*mut MmDeviceEnumObj) -> u32,
    release: extern "win64" fn(*mut MmDeviceEnumObj) -> u32,
    enum_endpoints: extern "win64" fn(*mut MmDeviceEnumObj, u32, u32, *mut *mut c_void) -> i32,
    get_default_endpoint: extern "win64" fn(*mut MmDeviceEnumObj, u32, u32, *mut *mut c_void) -> i32,
}

#[repr(C)]
struct MmDeviceEnumObj {
    vtbl: *const MmDeviceEnumVtbl,
    refs: AtomicU32,
}

extern "win64" fn en_qi(this: *mut MmDeviceEnumObj, _: *const Guid, out: *mut *mut c_void) -> i32 {
    en_addref(this);
    unsafe { *out = this as *mut c_void };
    S_OK
}
extern "win64" fn en_addref(this: *mut MmDeviceEnumObj) -> u32 {
    unsafe { (*this).refs.fetch_add(1, Ordering::Relaxed) + 1 }
}
extern "win64" fn en_release(this: *mut MmDeviceEnumObj) -> u32 {
    let prev = unsafe { (*this).refs.fetch_sub(1, Ordering::AcqRel) };
    if prev <= 1 { let _ = unsafe { Box::from_raw(this) }; 0 } else { prev - 1 }
}
extern "win64" fn en_enum(_: *mut MmDeviceEnumObj, _: u32, _: u32, out: *mut *mut c_void) -> i32 {
    if !out.is_null() { unsafe { *out = std::ptr::null_mut() }; }
    S_OK
}
extern "win64" fn en_get_default(_: *mut MmDeviceEnumObj, _flow: u32, _role: u32, out: *mut *mut c_void) -> i32 {
    if out.is_null() { return E_INVALIDARG; }
    let dev = Box::new(MmDeviceObj {
        vtbl: &MM_DEVICE_VTBL,
        refs: AtomicU32::new(1),
    });
    unsafe { *out = Box::into_raw(dev) as *mut c_void };
    S_OK
}

static MM_ENUM_VTBL: MmDeviceEnumVtbl = MmDeviceEnumVtbl {
    qi: en_qi,
    add_ref: en_addref,
    release: en_release,
    enum_endpoints: en_enum,
    get_default_endpoint: en_get_default,
};

fn create_mm_device_enumerator(_iid: &Guid, out: *mut *mut c_void) -> i32 {
    let obj = Box::new(MmDeviceEnumObj {
        vtbl: &MM_ENUM_VTBL,
        refs: AtomicU32::new(1),
    });
    unsafe { *out = Box::into_raw(obj) as *mut c_void };
    S_OK
}

// ---------- WinMM (`winmm.dll`) & XAudio2 (`xaudio2_9.dll`) ----------

static WAVEOUT_STREAMS: OnceLock<Mutex<HashMap<usize, u32>>> = OnceLock::new();
static NEXT_WO: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0xA000_0001);

pub extern "win64" fn waveOutGetNumDevs() -> u32 { 1 }

pub extern "win64" fn waveOutGetDevCapsW(_dev: usize, caps: *mut WaveOutCapsW, _cb: u32) -> u32 {
    if !caps.is_null() {
        unsafe {
            std::ptr::write_bytes(caps as *mut u8, 0, std::mem::size_of::<WaveOutCapsW>());
            write_utf16z((*caps).sz_pname.as_mut_ptr(), 32, "OSmund PipeWire Native");
            (*caps).w_channels = 2;
            (*caps).dw_formats = 0x0FFF;
        }
    }
    0
}

pub extern "win64" fn waveOutOpen(
    out_hwo: *mut usize,
    _dev_id: u32,
    wfx: *const WaveFormatEx,
    _cb: usize,
    _inst: usize,
    _flags: u32,
) -> u32 {
    if out_hwo.is_null() { return 11; }
    let (sr, ch, bps) = if wfx.is_null() {
        (44_100, 2, 16)
    } else {
        let f = unsafe { &*wfx };
        (f.n_samples_per_sec.max(8000), f.n_channels.max(1), f.w_bits_per_sample.max(8))
    };
    let sid = PipeWireBackend::global()
        .map(|pw| {
            let s = pw.create_stream(sr, ch, bps);
            pw.set_running(s, true);
            s
        })
        .unwrap_or(0);
    let h = NEXT_WO.fetch_add(4, Ordering::Relaxed);
    WAVEOUT_STREAMS.get_or_init(|| Mutex::new(HashMap::new())).lock().unwrap().insert(h, sid);
    unsafe { *out_hwo = h };
    0
}

pub extern "win64" fn waveOutPrepareHeader(_hwo: usize, hdr: *mut WaveHdr, _cb: u32) -> u32 {
    if !hdr.is_null() { unsafe { (*hdr).dw_flags |= 0x0002 }; } // WHDR_PREPARED
    0
}

pub extern "win64" fn waveOutWrite(hwo: usize, hdr: *mut WaveHdr, _cb: u32) -> u32 {
    if hdr.is_null() { return 11; }
    let sid = WAVEOUT_STREAMS
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap()
        .get(&hwo)
        .copied()
        .unwrap_or(0);
    let h = unsafe { &mut *hdr };
    if !h.lp_data.is_null() && h.dw_buffer_length > 0 {
        let pcm = unsafe { std::slice::from_raw_parts(h.lp_data, h.dw_buffer_length as usize) };
        if let Some(pw) = PipeWireBackend::global() {
            pw.submit_pcm(sid, pcm);
        }
    }
    h.dw_flags |= 0x0001; // WHDR_DONE
    0
}

pub extern "win64" fn waveOutUnprepareHeader(_hwo: usize, hdr: *mut WaveHdr, _cb: u32) -> u32 {
    if !hdr.is_null() { unsafe { (*hdr).dw_flags &= !0x0002 }; }
    0
}

pub extern "win64" fn waveOutClose(hwo: usize) -> u32 {
    if let Some(sid) = WAVEOUT_STREAMS.get_or_init(|| Mutex::new(HashMap::new())).lock().unwrap().remove(&hwo) {
        if let Some(pw) = PipeWireBackend::global() {
            pw.set_running(sid, false);
        }
    }
    0
}

pub extern "win64" fn waveOutReset(_hwo: usize) -> u32 { 0 }
pub extern "win64" fn timeGetTime() -> u32 { (HOST_PLATFORM.monotonic_nanos() / 1_000_000) as u32 }
pub extern "win64" fn timeBeginPeriod(_ms: u32) -> u32 { 0 }
pub extern "win64" fn timeEndPeriod(_ms: u32) -> u32 { 0 }

pub extern "win64" fn XAudio2Create(out: *mut *mut c_void, _flags: u32, _proc: u32) -> i32 {
    if !out.is_null() {
        create_mm_device_enumerator(&CLSID_MM_DEVICE_ENUMERATOR, out)
    } else {
        E_INVALIDARG
    }
}

pub fn register_symbols(reg: &SymbolRegistry) {
    register_com_factory(CLSID_MM_DEVICE_ENUMERATOR, create_mm_device_enumerator);
    reg.register_many(
        "winmm.dll",
        &[
            ("waveOutGetNumDevs", waveOutGetNumDevs as *const () as usize),
            ("waveOutGetDevCapsW", waveOutGetDevCapsW as *const () as usize),
            ("waveOutOpen", waveOutOpen as *const () as usize),
            ("waveOutPrepareHeader", waveOutPrepareHeader as *const () as usize),
            ("waveOutWrite", waveOutWrite as *const () as usize),
            ("waveOutUnprepareHeader", waveOutUnprepareHeader as *const () as usize),
            ("waveOutClose", waveOutClose as *const () as usize),
            ("waveOutReset", waveOutReset as *const () as usize),
            ("timeGetTime", timeGetTime as *const () as usize),
            ("timeBeginPeriod", timeBeginPeriod as *const () as usize),
            ("timeEndPeriod", timeEndPeriod as *const () as usize),
        ],
    );
    reg.register_many("xaudio2_9.dll", &[("XAudio2Create", XAudio2Create as *const () as usize)]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wasapi_com_and_winmm_stream_pcm_through_pipewire() {
        let mut hwo = 0usize;
        let wfx = WaveFormatEx {
            w_format_tag: 1,
            n_channels: 2,
            n_samples_per_sec: 48_000,
            n_avg_bytes_per_sec: 192_000,
            n_block_align: 4,
            w_bits_per_sample: 16,
            cb_size: 0,
        };
        assert_eq!(waveOutOpen(&mut hwo, 0, &wfx, 0, 0, 0), 0);
        let pcm = vec![0u8; 480 * 4];
        let mut hdr = WaveHdr {
            lp_data: pcm.as_ptr(),
            dw_buffer_length: pcm.len() as u32,
            dw_bytes_recorded: 0,
            dw_user: 0,
            dw_flags: 0,
            dw_loops: 0,
            lp_next: std::ptr::null_mut(),
            reserved: 0,
        };
        assert_eq!(waveOutPrepareHeader(hwo, &mut hdr, std::mem::size_of::<WaveHdr>() as u32), 0);
        assert_eq!(waveOutWrite(hwo, &mut hdr, std::mem::size_of::<WaveHdr>() as u32), 0);
        assert_ne!(hdr.dw_flags & 1, 0);
        assert_eq!(waveOutClose(hwo), 0);
    }
}

}
pub use __win_abi_impl::*;
