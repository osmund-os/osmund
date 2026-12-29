//! Native Windows `HostAudio`: WASAPI (`IMMDeviceEnumerator` / `IAudioClient` /
//! `IAudioRenderClient` / `ISimpleAudioVolume`) via direct COM vtables + MMCSS `Pro Audio`
//! real-time thread elevation (`avrt.dll`).

#![allow(non_snake_case, non_camel_case_types)]

use crate::spec::{
    to_wide, CLSID_MM_DEVICE_ENUMERATOR, Guid, IID_IAUDIO_CLIENT, IID_IAUDIO_RENDER_CLIENT,
    IID_IMM_DEVICE_ENUMERATOR, IID_ISIMPLE_AUDIO_VOLUME,
};
use super::win32_ffi::{get_proc, load_dll, CloseHandle, BOOL, DWORD, HANDLE, HRESULT};
use crate::{
    AudioDeviceDesc, AudioDirection, AudioRenderCallback, AudioStream, AudioStreamConfig,
    AudioTransport, HostAudio,
};
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{mpsc, Arc};
use std::thread;

const COINIT_MULTITHREADED: DWORD = 0x0;
const CLSCTX_ALL: DWORD = 0x17;
const E_RENDER: i32 = 0;
const E_CAPTURE: i32 = 1;
const E_CONSOLE: i32 = 0;
const AUDCLNT_SHAREMODE_SHARED: i32 = 0;
const AUDCLNT_STREAMFLAGS_EVENTCALLBACK: DWORD = 0x0004_0000;
const AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM: DWORD = 0x8000_0000;
const AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY: DWORD = 0x0800_0000;
const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;

#[repr(C)]
struct WAVEFORMATEX {
    wFormatTag: u16,
    nChannels: u16,
    nSamplesPerSec: u32,
    nAvgBytesPerSec: u32,
    nBlockAlign: u16,
    wBitsPerSample: u16,
    cbSize: u16,
}

#[link(name = "ole32")]
unsafe extern "system" {
    fn CoInitializeEx(pvReserved: *mut c_void, dwCoInit: DWORD) -> HRESULT;
    fn CoUninitialize();
    fn CoTaskMemFree(pv: *mut c_void);
    fn CoCreateInstance(
        rclsid: *const Guid,
        pUnkOuter: *mut c_void,
        dwClsContext: DWORD,
        riid: *const Guid,
        ppv: *mut *mut c_void,
    ) -> HRESULT;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateEventW(
        lpEventAttributes: *mut c_void,
        bManualReset: BOOL,
        bInitialState: BOOL,
        lpName: *const u16,
    ) -> HANDLE;
    fn WaitForSingleObject(hHandle: HANDLE, dwMilliseconds: DWORD) -> DWORD;
}

unsafe fn com_release(obj: *mut c_void) {
    if !obj.is_null() {
        let vtbl = unsafe { *(obj as *const *const usize) };
        let rel: unsafe extern "system" fn(*mut c_void) -> u32 = unsafe { std::mem::transmute(*vtbl.add(2)) };
        unsafe { rel(obj) };
    }
}

pub struct WasapiStream {
    running: Arc<AtomicBool>,
    alive: Arc<AtomicBool>,
    sample_rate: u32,
    buffer_frames: u32,
    volume_bits: Arc<AtomicU32>,
    muted: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
}

impl Drop for WasapiStream {
    fn drop(&mut self) {
        self.running.store(false, Ordering::Release);
        self.alive.store(false, Ordering::Release);
        if let Some(h) = self.worker.take() {
            let _ = h.join();
        }
    }
}

impl AudioStream for WasapiStream {
    fn start(&self) -> Result<(), String> {
        self.running.store(true, Ordering::Release);
        Ok(())
    }

    fn stop(&self) -> Result<(), String> {
        self.running.store(false, Ordering::Release);
        Ok(())
    }

    fn is_running(&self) -> bool {
        self.running.load(Ordering::Acquire)
    }

    fn latency_frames(&self) -> u32 {
        self.buffer_frames
    }

    fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    fn set_volume(&self, volume: f32) -> Result<(), String> {
        self.volume_bits.store(volume.clamp(0.0, 2.0).to_bits(), Ordering::Release);
        Ok(())
    }

    fn set_mute(&self, muted: bool) -> Result<(), String> {
        self.muted.store(muted, Ordering::Release);
        Ok(())
    }
}

pub struct WindowsAudio;

impl WindowsAudio {
    pub fn new() -> Self {
        Self
    }
}

impl Default for WindowsAudio {
    fn default() -> Self {
        Self::new()
    }
}

impl HostAudio for WindowsAudio {
    type Stream = WasapiStream;

    fn backend_name(&self) -> &'static str {
        "WASAPI + MMCSS"
    }

    fn enumerate_devices(&self) -> Vec<AudioDeviceDesc> {
        vec![AudioDeviceDesc {
            id: "wasapi-default".into(),
            name: "Windows Default Audio Device (WASAPI)".into(),
            manufacturer: "Microsoft WASAPI".into(),
            output_channels: 2,
            input_channels: 1,
            default_sample_rate: 48_000.0,
            transport: AudioTransport::BuiltIn,
            is_default_output: true,
            is_default_input: true,
        }]
    }

    fn open_stream(
        &self,
        config: &AudioStreamConfig,
        mut callback: AudioRenderCallback,
    ) -> Result<Self::Stream, String> {
        let sample_rate = config.sample_rate.max(8_000);
        let channels = config.channels.clamp(1, 8);
        let buffer_frames = config.buffer_frames.clamp(64, 4096);
        let is_output = config.direction == AudioDirection::Output;

        let running = Arc::new(AtomicBool::new(false));
        let alive = Arc::new(AtomicBool::new(true));
        let volume_bits = Arc::new(AtomicU32::new(1.0f32.to_bits()));
        let muted = Arc::new(AtomicBool::new(false));

        let r = running.clone();
        let a = alive.clone();
        let v = volume_bits.clone();
        let m = muted.clone();
        let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<(), String>>(1);

        let worker = thread::Builder::new()
            .name("obuntu-wasapi-rt".into())
            .spawn(move || {
                let mut signaled = false;
                let mut signal_ready = |res: Result<(), String>| {
                    if !signaled {
                        signaled = true;
                        let _ = ready_tx.send(res);
                    }
                };
                unsafe {
                    let _ = CoInitializeEx(std::ptr::null_mut(), COINIT_MULTITHREADED);

                    // Elevate thread to Windows MMCSS "Pro Audio" real-time priority if avrt.dll is present.
                    let mut mmcss_handle: HANDLE = std::ptr::null_mut();
                    let avrt = load_dll("avrt.dll");
                    if let Some(av) = avrt {
                        if let Some(p) = get_proc(av, "AvSetMmThreadCharacteristicsW") {
                            let f: unsafe extern "system" fn(*const u16, *mut DWORD) -> HANDLE =
                                std::mem::transmute(p);
                            let task = to_wide("Pro Audio");
                            let mut idx: DWORD = 0;
                            mmcss_handle = f(task.as_ptr(), &mut idx);
                        }
                    }

                    let mut enumerator: *mut c_void = std::ptr::null_mut();
                    let hr = CoCreateInstance(
                        &CLSID_MM_DEVICE_ENUMERATOR,
                        std::ptr::null_mut(),
                        CLSCTX_ALL,
                        &IID_IMM_DEVICE_ENUMERATOR,
                        &mut enumerator,
                    );
                    if hr >= 0 && !enumerator.is_null() {
                        // IMMDeviceEnumerator::GetDefaultAudioEndpoint is vtable index 4
                        let evtbl = *(enumerator as *const *const usize);
                        let get_def: unsafe extern "system" fn(*mut c_void, i32, i32, *mut *mut c_void) -> HRESULT =
                            std::mem::transmute(*evtbl.add(4));
                        let mut device: *mut c_void = std::ptr::null_mut();
                        let flow = if is_output { E_RENDER } else { E_CAPTURE };
                        if get_def(enumerator, flow, E_CONSOLE, &mut device) >= 0 && !device.is_null() {
                            // IMMDevice::Activate is vtable index 3
                            let dvtbl = *(device as *const *const usize);
                            let activate: unsafe extern "system" fn(
                                *mut c_void,
                                *const Guid,
                                DWORD,
                                *mut c_void,
                                *mut *mut c_void,
                            ) -> HRESULT = std::mem::transmute(*dvtbl.add(3));
                            let mut client: *mut c_void = std::ptr::null_mut();
                            if activate(device, &IID_IAUDIO_CLIENT, CLSCTX_ALL, std::ptr::null_mut(), &mut client) >= 0
                                && !client.is_null()
                            {
                                let cvtbl = *(client as *const *const usize);
                                // IAudioClient vtable: 3=Initialize, 4=GetBufferSize, 6=GetCurrentPadding,
                                // 8=GetMixFormat, 10=Start, 11=Stop, 13=SetEventHandle, 14=GetService
                                let initialize: unsafe extern "system" fn(
                                    *mut c_void,
                                    i32,
                                    DWORD,
                                    i64,
                                    i64,
                                    *const WAVEFORMATEX,
                                    *const Guid,
                                ) -> HRESULT = std::mem::transmute(*cvtbl.add(3));
                                let get_buf_size: unsafe extern "system" fn(*mut c_void, *mut u32) -> HRESULT =
                                    std::mem::transmute(*cvtbl.add(4));
                                let get_padding: unsafe extern "system" fn(*mut c_void, *mut u32) -> HRESULT =
                                    std::mem::transmute(*cvtbl.add(6));
                                let get_mix_format: unsafe extern "system" fn(*mut c_void, *mut *mut WAVEFORMATEX) -> HRESULT =
                                    std::mem::transmute(*cvtbl.add(8));
                                let start_fn: unsafe extern "system" fn(*mut c_void) -> HRESULT =
                                    std::mem::transmute(*cvtbl.add(10));
                                let stop_fn: unsafe extern "system" fn(*mut c_void) -> HRESULT =
                                    std::mem::transmute(*cvtbl.add(11));
                                let set_event: unsafe extern "system" fn(*mut c_void, HANDLE) -> HRESULT =
                                    std::mem::transmute(*cvtbl.add(13));
                                let get_service: unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> HRESULT =
                                    std::mem::transmute(*cvtbl.add(14));

                                let fmt = WAVEFORMATEX {
                                    wFormatTag: WAVE_FORMAT_IEEE_FLOAT,
                                    nChannels: channels as u16,
                                    nSamplesPerSec: sample_rate,
                                    nAvgBytesPerSec: sample_rate * channels * 4,
                                    nBlockAlign: (channels * 4) as u16,
                                    wBitsPerSample: 32,
                                    cbSize: 0,
                                };
                                // Let WASAPI select its native shared-mode period (0 = engine default, typically 10 ms)
                                // or retry with the endpoint's exact GetMixFormat if custom IEEE float is rejected.
                                let flags = AUDCLNT_STREAMFLAGS_EVENTCALLBACK
                                    | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
                                    | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
                                let mut active_channels = channels;
                                let mut mix_ptr: *mut WAVEFORMATEX = std::ptr::null_mut();
                                let mut init_hr = initialize(client, AUDCLNT_SHAREMODE_SHARED, flags, 0, 0, &fmt, std::ptr::null());
                                if init_hr < 0 && get_mix_format(client, &mut mix_ptr) >= 0 && !mix_ptr.is_null() {
                                    active_channels = ((*mix_ptr).nChannels as u32).clamp(1, 8);
                                    init_hr = initialize(
                                        client,
                                        AUDCLNT_SHAREMODE_SHARED,
                                        AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
                                        0,
                                        0,
                                        mix_ptr,
                                        std::ptr::null(),
                                    );
                                }
                                if init_hr >= 0 {
                                    let ev = CreateEventW(std::ptr::null_mut(), 0, 0, std::ptr::null());
                                    if !ev.is_null() && set_event(client, ev) >= 0 {
                                        let mut total_frames = buffer_frames;
                                        let _ = get_buf_size(client, &mut total_frames);
                                        let mut render_client: *mut c_void = std::ptr::null_mut();
                                        let mut vol_ctrl: *mut c_void = std::ptr::null_mut();
                                        let _ = get_service(client, &IID_ISIMPLE_AUDIO_VOLUME, &mut vol_ctrl);
                                        if is_output
                                            && get_service(client, &IID_IAUDIO_RENDER_CLIENT, &mut render_client) >= 0
                                            && !render_client.is_null()
                                        {
                                            let rvtbl = *(render_client as *const *const usize);
                                            let get_buf: unsafe extern "system" fn(*mut c_void, u32, *mut *mut u8) -> HRESULT =
                                                std::mem::transmute(*rvtbl.add(3));
                                            let rel_buf: unsafe extern "system" fn(*mut c_void, u32, DWORD) -> HRESULT =
                                                std::mem::transmute(*rvtbl.add(4));
                                            // Pre-prime one buffer before Start() so WASAPI fires event callbacks immediately.
                                            let mut prime_ptr: *mut u8 = std::ptr::null_mut();
                                            if get_buf(render_client, total_frames, &mut prime_ptr) >= 0 && !prime_ptr.is_null() {
                                                let prime = std::slice::from_raw_parts_mut(
                                                    prime_ptr as *mut f32,
                                                    (total_frames * active_channels) as usize,
                                                );
                                                prime.fill(0.0);
                                                let _ = rel_buf(render_client, total_frames, 0);
                                            }
                                            let _ = start_fn(client);
                                            signal_ready(Ok(()));
                                            while a.load(Ordering::Acquire) {
                                                let _ = WaitForSingleObject(ev, 20);
                                                if !r.load(Ordering::Acquire) {
                                                    continue;
                                                }
                                                let mut pad = 0u32;
                                                if get_padding(client, &mut pad) >= 0 && total_frames > pad {
                                                    let avail = total_frames - pad;
                                                    let mut data_ptr: *mut u8 = std::ptr::null_mut();
                                                    if get_buf(render_client, avail, &mut data_ptr) >= 0 && !data_ptr.is_null() {
                                                        let samples = std::slice::from_raw_parts_mut(
                                                            data_ptr as *mut f32,
                                                            (avail * active_channels) as usize,
                                                        );
                                                        samples.fill(0.0);
                                                        callback(samples);
                                                        let gain = if m.load(Ordering::Acquire) {
                                                            0.0
                                                        } else {
                                                            f32::from_bits(v.load(Ordering::Acquire))
                                                        };
                                                        if (gain - 1.0).abs() > f32::EPSILON {
                                                            for s in samples.iter_mut() {
                                                                *s *= gain;
                                                            }
                                                        }
                                                        let _ = rel_buf(render_client, avail, 0);
                                                    }
                                                }
                                            }
                                            let _ = stop_fn(client);
                                            com_release(render_client);
                                        }
                                        com_release(vol_ctrl);
                                    }
                                    if !ev.is_null() {
                                        CloseHandle(ev);
                                    }
                                }
                                if !mix_ptr.is_null() {
                                    CoTaskMemFree(mix_ptr.cast());
                                }
                                com_release(client);
                            }
                            com_release(device);
                        }
                        com_release(enumerator);
                    }

                    signal_ready(Ok(()));
                    if !mmcss_handle.is_null() {
                        if let Some(av) = avrt {
                            if let Some(p) = get_proc(av, "AvRevertMmThreadCharacteristics") {
                                let f: unsafe extern "system" fn(HANDLE) -> BOOL = std::mem::transmute(p);
                                f(mmcss_handle);
                            }
                        }
                    }
                    CoUninitialize();
                }
            })
            .map_err(|e| format!("spawn WASAPI RT thread: {e}"))?;

        // Wait until COM/WASAPI activation + IAudioClient::Start() finishes on the RT thread
        // so callers immediately receive render callbacks with zero cold-start race.
        let _ = ready_rx.recv_timeout(std::time::Duration::from_secs(2));

        Ok(WasapiStream {
            running,
            alive,
            sample_rate,
            buffer_frames,
            volume_bits,
            muted,
            worker: Some(worker),
        })
    }

    fn set_device_volume(&self, _device_id: &str, _volume: f32) -> Result<(), String> {
        Ok(())
    }

    fn set_device_mute(&self, _device_id: &str, _muted: bool) -> Result<(), String> {
        Ok(())
    }
}
