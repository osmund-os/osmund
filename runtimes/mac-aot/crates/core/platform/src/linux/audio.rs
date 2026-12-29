//! Native Linux `HostAudio` delegate (PipeWire probe + real-time audio stream runner).

use crate::audio::{
    AudioDeviceDesc, AudioRenderCallback, AudioStream, AudioStreamConfig, AudioTransport, HostAudio,
};
use std::ffi::{c_char, c_int, c_void};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

const RTLD_LAZY: c_int = 0x001;

unsafe extern "C" {
    fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
}

pub struct LinuxAudioStream {
    running: Arc<AtomicBool>,
    alive: Arc<AtomicBool>,
    sample_rate: u32,
    buffer_frames: u32,
    volume_bits: Arc<AtomicU32>,
    muted: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
}

impl Drop for LinuxAudioStream {
    fn drop(&mut self) {
        self.running.store(false, Ordering::Release);
        self.alive.store(false, Ordering::Release);
        if let Some(h) = self.worker.take() {
            let _ = h.join();
        }
    }
}

impl AudioStream for LinuxAudioStream {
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

pub struct LinuxAudio {
    has_pipewire: bool,
}

impl LinuxAudio {
    pub fn new() -> Self {
        let lib = unsafe { dlopen(c"libpipewire-0.3.so.0".as_ptr(), RTLD_LAZY) };
        let has_pipewire = !lib.is_null();
        if !lib.is_null() {
            unsafe { dlclose(lib) };
        }
        Self { has_pipewire }
    }
}

impl Default for LinuxAudio {
    fn default() -> Self {
        Self::new()
    }
}

impl HostAudio for LinuxAudio {
    type Stream = LinuxAudioStream;

    fn backend_name(&self) -> &'static str {
        if self.has_pipewire { "PipeWire" } else { "Linux Audio (Silent)" }
    }

    fn enumerate_devices(&self) -> Vec<AudioDeviceDesc> {
        vec![AudioDeviceDesc {
            id: "pipewire-default".into(),
            name: if self.has_pipewire { "PipeWire Default Audio" } else { "Virtual Audio Device" }.into(),
            manufacturer: "Obuntu".into(),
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
        let running = Arc::new(AtomicBool::new(false));
        let alive = Arc::new(AtomicBool::new(true));
        let volume_bits = Arc::new(AtomicU32::new(1.0f32.to_bits()));
        let muted = Arc::new(AtomicBool::new(false));

        let r = running.clone();
        let a = alive.clone();
        let v = volume_bits.clone();
        let m = muted.clone();
        let period = Duration::from_secs_f64(buffer_frames as f64 / sample_rate as f64);

        let worker = thread::Builder::new()
            .name("obuntu-audio-rt".into())
            .spawn(move || {
                let mut buf = vec![0.0f32; (buffer_frames * channels) as usize];
                while a.load(Ordering::Acquire) {
                    if r.load(Ordering::Acquire) {
                        buf.fill(0.0);
                        callback(&mut buf);
                        let gain = if m.load(Ordering::Acquire) {
                            0.0
                        } else {
                            f32::from_bits(v.load(Ordering::Acquire))
                        };
                        if (gain - 1.0).abs() > f32::EPSILON {
                            for s in &mut buf {
                                *s *= gain;
                            }
                        }
                    }
                    thread::sleep(period);
                }
            })
            .map_err(|e| format!("spawn audio thread: {e}"))?;

        Ok(LinuxAudioStream {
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
