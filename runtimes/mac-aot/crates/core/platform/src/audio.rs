//! `HostAudio`: low-latency real-time audio device enumeration and streaming
//! (PipeWire on Linux vs WASAPI + MMCSS `Pro Audio` on Windows).

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioTransport {
    BuiltIn,
    Usb,
    Bluetooth,
    Hdmi,
    Virtual,
}

#[derive(Debug, Clone)]
pub struct AudioDeviceDesc {
    pub id: String,
    pub name: String,
    pub manufacturer: String,
    pub output_channels: u32,
    pub input_channels: u32,
    pub default_sample_rate: f64,
    pub transport: AudioTransport,
    pub is_default_output: bool,
    pub is_default_input: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioDirection {
    Output,
    Input,
}

#[derive(Debug, Clone)]
pub struct AudioStreamConfig {
    pub device_id: Option<String>,
    pub direction: AudioDirection,
    pub sample_rate: u32,
    pub channels: u32,
    pub buffer_frames: u32,
    pub low_latency: bool,
}

/// Real-time interleaved `f32` audio callback (`frames_io` length = `frames * channels`).
pub type AudioRenderCallback = Box<dyn FnMut(&mut [f32]) + Send + 'static>;

pub trait AudioStream: Send + Sync {
    fn start(&self) -> Result<(), String>;
    fn stop(&self) -> Result<(), String>;
    fn is_running(&self) -> bool;
    fn latency_frames(&self) -> u32;
    fn sample_rate(&self) -> u32;
    fn set_volume(&self, volume: f32) -> Result<(), String>;
    fn set_mute(&self, muted: bool) -> Result<(), String>;
}

/// Narrow Host Audio delegate (PipeWire vs WASAPI) — zero-cost static associated stream type.
pub trait HostAudio: Send + Sync + 'static {
    type Stream: AudioStream;

    fn backend_name(&self) -> &'static str;
    fn enumerate_devices(&self) -> Vec<AudioDeviceDesc>;
    fn open_stream(
        &self,
        config: &AudioStreamConfig,
        callback: AudioRenderCallback,
    ) -> Result<Self::Stream, String>;
    fn set_device_volume(&self, device_id: &str, volume: f32) -> Result<(), String>;
    fn set_device_mute(&self, device_id: &str, muted: bool) -> Result<(), String>;
}
