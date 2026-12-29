//! `HostMedia`: hardware-accelerated video decoding & media capabilities
//! (NVDEC/VA-API/FFmpeg on Linux vs NVDEC/D3D11VA/MediaFoundation on Windows).

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VideoCodec {
    H264,
    Hevc,
    Vp9,
    Av1,
    ProRes,
}

#[derive(Debug, Clone)]
pub struct MediaCapabilities {
    pub backend_name: String,
    pub has_nvdec: bool,
    pub has_vaapi: bool,
    pub has_d3d11va: bool,
    pub has_media_foundation: bool,
    pub has_ffmpeg: bool,
    pub hardware_codecs: Vec<VideoCodec>,
}

#[derive(Debug, Clone)]
pub struct VideoDecoderConfig {
    pub codec: VideoCodec,
    pub width: u32,
    pub height: u32,
    pub extradata: Vec<u8>,
    pub prefer_zero_copy_gpu: bool,
}

#[derive(Debug, Clone)]
pub struct DecodedVideoFrame {
    pub pts_ns: i64,
    pub width: u32,
    pub height: u32,
    /// Zero-copy native GPU/surface handle when available (DMA-BUF fd or DXGI shared handle).
    pub gpu_handle: Option<usize>,
    /// Optional NV12/BGRA pixel payload when software fallback or CPU inspection is requested.
    pub data: Vec<u8>,
    pub stride: u32,
}

pub trait HardwareVideoDecoder: Send + Sync {
    fn decode_packet(
        &mut self,
        packet: &[u8],
        pts_ns: i64,
        keyframe: bool,
    ) -> Result<Vec<DecodedVideoFrame>, String>;
    fn flush(&mut self) -> Result<Vec<DecodedVideoFrame>, String>;
}

/// Narrow Host Media delegate (VA-API/NVDEC/FFmpeg vs D3D11VA/NVDEC/MediaFoundation) — zero-cost static decoder type.
pub trait HostMedia: Send + Sync + 'static {
    type Decoder: HardwareVideoDecoder;

    fn probe_capabilities(&self) -> MediaCapabilities;
    fn create_video_decoder(
        &self,
        config: &VideoDecoderConfig,
    ) -> Result<Self::Decoder, String>;
}
