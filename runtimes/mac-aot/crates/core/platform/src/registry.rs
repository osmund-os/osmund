//! Zero-cost static native `Platform` singleton (zero `dyn`, zero vtables, zero heap wrapper).
//!
//! Each target OS compiles directly against its concrete native backend types (`Linux*` on Linux,
//! `Windows*` on Windows), wrapped in `#[repr(transparent)]` static facades whose `#[inline(always)]`
//! methods lower identically to direct static OS calls without requiring callers to import traits.

use crate::audio::{
    AudioDeviceDesc, AudioRenderCallback, AudioStream, AudioStreamConfig, HostAudio,
};
use crate::desktop::{
    FileDialogDesc, HostDesktop, HostWeb, HostWebView, NotificationDesc, NowPlayingInfo,
    TrayItemDesc, WebViewCapabilities, WebViewConfig,
};
use crate::exec::{
    AltStackGuard, FaultHandler, FileMapping, HostAbi, HostExec, LibHandle, MemProt,
};
use crate::gpu::{
    HostGpu, HostGpuAdapter, HostSurface, SharedHandle, SharedSurfaceBuffer, VulkanSurfaceDesc,
};
use crate::media::{
    DecodedVideoFrame, HardwareVideoDecoder, HostMedia, MediaCapabilities, VideoDecoderConfig,
};
use crate::os::{
    EventPoller, FsEvent, FsWatcher, HostOs, HostSystemInfo, IpcChannel, PollEvent, PollInterest,
    PowerStatus, ProcessMemoryStats, SignalEvent,
};
use crate::security::{HashAlg, HostSecurity, KeychainItem, KeychainQuery, SecuritySessionInfo};
use crate::window::{
    CursorShape, HostDisplay, HostWindow, ImeRect, NativeWindowHandle, WindowDesc, WindowEvent,
    WindowHandle,
};
use std::ffi::c_void;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

#[cfg(target_os = "linux")]
pub type NativeExec = crate::linux::exec::LinuxExec;
#[cfg(target_os = "linux")]
pub type NativeOs = crate::linux::os::LinuxOs;
#[cfg(target_os = "linux")]
pub type NativeWindow = crate::linux::window::LinuxWindow;
#[cfg(target_os = "linux")]
pub type NativeGpu = crate::linux::gpu::LinuxGpu;
#[cfg(target_os = "linux")]
pub type NativeSurface = crate::linux::gpu::LinuxSurface;
#[cfg(target_os = "linux")]
pub type NativeAudio = crate::linux::audio::LinuxAudio;
#[cfg(target_os = "linux")]
pub type NativeMedia = crate::linux::media::LinuxMedia;
#[cfg(target_os = "linux")]
pub type NativeSecurity = crate::linux::security::LinuxSecurity;
#[cfg(target_os = "linux")]
pub type NativeDesktop = crate::linux::desktop::LinuxDesktop;
#[cfg(target_os = "linux")]
pub type NativeWeb = crate::linux::desktop::LinuxWeb;

#[cfg(target_os = "windows")]
pub type NativeExec = crate::windows::exec::WindowsExec;
#[cfg(target_os = "windows")]
pub type NativeOs = crate::windows::os::WindowsOs;
#[cfg(target_os = "windows")]
pub type NativeWindow = crate::windows::window::WindowsWindow;
#[cfg(target_os = "windows")]
pub type NativeGpu = crate::windows::gpu::WindowsGpu;
#[cfg(target_os = "windows")]
pub type NativeSurface = crate::windows::gpu::WindowsSurface;
#[cfg(target_os = "windows")]
pub type NativeAudio = crate::windows::audio::WindowsAudio;
#[cfg(target_os = "windows")]
pub type NativeMedia = crate::windows::media::WindowsMedia;
#[cfg(target_os = "windows")]
pub type NativeSecurity = crate::windows::security::WindowsSecurity;
#[cfg(target_os = "windows")]
pub type NativeDesktop = crate::windows::desktop::WindowsDesktop;
#[cfg(target_os = "windows")]
pub type NativeWeb = crate::windows::desktop::WindowsWeb;

#[cfg(any(target_os = "linux", target_os = "windows"))]
#[repr(transparent)]
pub struct StaticFsWatcher(pub <NativeOs as HostOs>::Watcher);
#[cfg(any(target_os = "linux", target_os = "windows"))]
impl StaticFsWatcher {
    #[inline(always)]
    pub fn poll_events(&self, timeout: Duration) -> Result<Vec<FsEvent>, String> {
        FsWatcher::poll_events(&self.0, timeout)
    }
    #[inline(always)]
    pub fn wake(&self) {
        FsWatcher::wake(&self.0)
    }
}
#[cfg(any(target_os = "linux", target_os = "windows"))]
impl FsWatcher for StaticFsWatcher {
    #[inline(always)]
    fn poll_events(&self, timeout: Duration) -> Result<Vec<FsEvent>, String> {
        FsWatcher::poll_events(&self.0, timeout)
    }
    #[inline(always)]
    fn wake(&self) {
        FsWatcher::wake(&self.0)
    }
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
#[repr(transparent)]
pub struct StaticPoller(pub <NativeOs as HostOs>::Poller);
#[cfg(any(target_os = "linux", target_os = "windows"))]
impl StaticPoller {
    #[inline(always)]
    pub fn register_handle(&self, handle: usize, token: u64, interest: PollInterest) -> Result<(), String> {
        EventPoller::register_handle(&self.0, handle, token, interest)
    }
    #[inline(always)]
    pub fn unregister_handle(&self, handle: usize) -> Result<(), String> {
        EventPoller::unregister_handle(&self.0, handle)
    }
    #[inline(always)]
    pub fn set_timer(&self, token: u64, initial: Duration, interval: Option<Duration>) -> Result<(), String> {
        EventPoller::set_timer(&self.0, token, initial, interval)
    }
    #[inline(always)]
    pub fn cancel_timer(&self, token: u64) -> Result<(), String> {
        EventPoller::cancel_timer(&self.0, token)
    }
    #[inline(always)]
    pub fn wake(&self, token: u64) -> Result<(), String> {
        EventPoller::wake(&self.0, token)
    }
    #[inline(always)]
    pub fn wait(&self, out: &mut Vec<PollEvent>, timeout: Option<Duration>) -> Result<usize, String> {
        EventPoller::wait(&self.0, out, timeout)
    }
}
#[cfg(any(target_os = "linux", target_os = "windows"))]
impl EventPoller for StaticPoller {
    #[inline(always)]
    fn register_handle(&self, handle: usize, token: u64, interest: PollInterest) -> Result<(), String> {
        EventPoller::register_handle(&self.0, handle, token, interest)
    }
    #[inline(always)]
    fn unregister_handle(&self, handle: usize) -> Result<(), String> {
        EventPoller::unregister_handle(&self.0, handle)
    }
    #[inline(always)]
    fn set_timer(&self, token: u64, initial: Duration, interval: Option<Duration>) -> Result<(), String> {
        EventPoller::set_timer(&self.0, token, initial, interval)
    }
    #[inline(always)]
    fn cancel_timer(&self, token: u64) -> Result<(), String> {
        EventPoller::cancel_timer(&self.0, token)
    }
    #[inline(always)]
    fn wake(&self, token: u64) -> Result<(), String> {
        EventPoller::wake(&self.0, token)
    }
    #[inline(always)]
    fn wait(&self, out: &mut Vec<PollEvent>, timeout: Option<Duration>) -> Result<usize, String> {
        EventPoller::wait(&self.0, out, timeout)
    }
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
#[repr(transparent)]
pub struct StaticIpc(pub <NativeOs as HostOs>::Ipc);
#[cfg(any(target_os = "linux", target_os = "windows"))]
impl StaticIpc {
    #[inline(always)]
    pub fn send(&self, payload: &[u8], handles: &[usize]) -> Result<usize, String> {
        IpcChannel::send(&self.0, payload, handles)
    }
    #[inline(always)]
    pub fn recv(&self, buf: &mut [u8], handles_out: &mut Vec<usize>, timeout: Option<Duration>) -> Result<usize, String> {
        IpcChannel::recv(&self.0, buf, handles_out, timeout)
    }
    #[inline(always)]
    pub fn native_handle(&self) -> usize {
        IpcChannel::native_handle(&self.0)
    }
}
#[cfg(any(target_os = "linux", target_os = "windows"))]
impl IpcChannel for StaticIpc {
    #[inline(always)]
    fn send(&self, payload: &[u8], handles: &[usize]) -> Result<usize, String> {
        IpcChannel::send(&self.0, payload, handles)
    }
    #[inline(always)]
    fn recv(&self, buf: &mut [u8], handles_out: &mut Vec<usize>, timeout: Option<Duration>) -> Result<usize, String> {
        IpcChannel::recv(&self.0, buf, handles_out, timeout)
    }
    #[inline(always)]
    fn native_handle(&self) -> usize {
        IpcChannel::native_handle(&self.0)
    }
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
#[repr(transparent)]
pub struct StaticSignal(pub <NativeOs as HostOs>::Signal);
#[cfg(any(target_os = "linux", target_os = "windows"))]
impl StaticSignal {
    #[inline(always)]
    pub fn signal(&self) -> Result<(), String> {
        SignalEvent::signal(&self.0)
    }
    #[inline(always)]
    pub fn wait(&self, timeout: Option<Duration>) -> Result<bool, String> {
        SignalEvent::wait(&self.0, timeout)
    }
    #[inline(always)]
    pub fn reset(&self) -> Result<(), String> {
        SignalEvent::reset(&self.0)
    }
    #[inline(always)]
    pub fn native_handle(&self) -> usize {
        SignalEvent::native_handle(&self.0)
    }
}
#[cfg(any(target_os = "linux", target_os = "windows"))]
impl SignalEvent for StaticSignal {
    #[inline(always)]
    fn signal(&self) -> Result<(), String> {
        SignalEvent::signal(&self.0)
    }
    #[inline(always)]
    fn wait(&self, timeout: Option<Duration>) -> Result<bool, String> {
        SignalEvent::wait(&self.0, timeout)
    }
    #[inline(always)]
    fn reset(&self) -> Result<(), String> {
        SignalEvent::reset(&self.0)
    }
    #[inline(always)]
    fn native_handle(&self) -> usize {
        SignalEvent::native_handle(&self.0)
    }
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
#[repr(transparent)]
pub struct StaticAudioStream(pub <NativeAudio as HostAudio>::Stream);
#[cfg(any(target_os = "linux", target_os = "windows"))]
impl StaticAudioStream {
    #[inline(always)]
    pub fn start(&self) -> Result<(), String> {
        AudioStream::start(&self.0)
    }
    #[inline(always)]
    pub fn stop(&self) -> Result<(), String> {
        AudioStream::stop(&self.0)
    }
    #[inline(always)]
    pub fn is_running(&self) -> bool {
        AudioStream::is_running(&self.0)
    }
    #[inline(always)]
    pub fn latency_frames(&self) -> u32 {
        AudioStream::latency_frames(&self.0)
    }
    #[inline(always)]
    pub fn sample_rate(&self) -> u32 {
        AudioStream::sample_rate(&self.0)
    }
    #[inline(always)]
    pub fn set_volume(&self, volume: f32) -> Result<(), String> {
        AudioStream::set_volume(&self.0, volume)
    }
    #[inline(always)]
    pub fn set_mute(&self, muted: bool) -> Result<(), String> {
        AudioStream::set_mute(&self.0, muted)
    }
}
#[cfg(any(target_os = "linux", target_os = "windows"))]
impl AudioStream for StaticAudioStream {
    #[inline(always)]
    fn start(&self) -> Result<(), String> {
        AudioStream::start(&self.0)
    }
    #[inline(always)]
    fn stop(&self) -> Result<(), String> {
        AudioStream::stop(&self.0)
    }
    #[inline(always)]
    fn is_running(&self) -> bool {
        AudioStream::is_running(&self.0)
    }
    #[inline(always)]
    fn latency_frames(&self) -> u32 {
        AudioStream::latency_frames(&self.0)
    }
    #[inline(always)]
    fn sample_rate(&self) -> u32 {
        AudioStream::sample_rate(&self.0)
    }
    #[inline(always)]
    fn set_volume(&self, volume: f32) -> Result<(), String> {
        AudioStream::set_volume(&self.0, volume)
    }
    #[inline(always)]
    fn set_mute(&self, muted: bool) -> Result<(), String> {
        AudioStream::set_mute(&self.0, muted)
    }
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
#[repr(transparent)]
pub struct StaticVideoDecoder(pub <NativeMedia as HostMedia>::Decoder);
#[cfg(any(target_os = "linux", target_os = "windows"))]
impl StaticVideoDecoder {
    #[inline(always)]
    pub fn decode_packet(&mut self, packet: &[u8], pts_ns: i64, keyframe: bool) -> Result<Vec<DecodedVideoFrame>, String> {
        HardwareVideoDecoder::decode_packet(&mut self.0, packet, pts_ns, keyframe)
    }
    #[inline(always)]
    pub fn flush(&mut self) -> Result<Vec<DecodedVideoFrame>, String> {
        HardwareVideoDecoder::flush(&mut self.0)
    }
}
#[cfg(any(target_os = "linux", target_os = "windows"))]
impl HardwareVideoDecoder for StaticVideoDecoder {
    #[inline(always)]
    fn decode_packet(&mut self, packet: &[u8], pts_ns: i64, keyframe: bool) -> Result<Vec<DecodedVideoFrame>, String> {
        HardwareVideoDecoder::decode_packet(&mut self.0, packet, pts_ns, keyframe)
    }
    #[inline(always)]
    fn flush(&mut self) -> Result<Vec<DecodedVideoFrame>, String> {
        HardwareVideoDecoder::flush(&mut self.0)
    }
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
#[repr(transparent)]
pub struct StaticWebView(pub <NativeWeb as HostWeb>::WebView);
#[cfg(any(target_os = "linux", target_os = "windows"))]
impl StaticWebView {
    #[inline(always)]
    pub fn navigate(&self, url: &str) -> Result<(), String> {
        HostWebView::navigate(&self.0, url)
    }
    #[inline(always)]
    pub fn load_html(&self, html: &str, base_url: Option<&str>) -> Result<(), String> {
        HostWebView::load_html(&self.0, html, base_url)
    }
    #[inline(always)]
    pub fn eval_js(&self, script: &str) -> Result<String, String> {
        HostWebView::eval_js(&self.0, script)
    }
    #[inline(always)]
    pub fn set_bounds(&self, x: i32, y: i32, width: u32, height: u32) -> Result<(), String> {
        HostWebView::set_bounds(&self.0, x, y, width, height)
    }
    #[inline(always)]
    pub fn set_visible(&self, visible: bool) -> Result<(), String> {
        HostWebView::set_visible(&self.0, visible)
    }
    #[inline(always)]
    pub fn close(&self) {
        HostWebView::close(&self.0)
    }
}
#[cfg(any(target_os = "linux", target_os = "windows"))]
impl HostWebView for StaticWebView {
    #[inline(always)]
    fn navigate(&self, url: &str) -> Result<(), String> {
        HostWebView::navigate(&self.0, url)
    }
    #[inline(always)]
    fn load_html(&self, html: &str, base_url: Option<&str>) -> Result<(), String> {
        HostWebView::load_html(&self.0, html, base_url)
    }
    #[inline(always)]
    fn eval_js(&self, script: &str) -> Result<String, String> {
        HostWebView::eval_js(&self.0, script)
    }
    #[inline(always)]
    fn set_bounds(&self, x: i32, y: i32, width: u32, height: u32) -> Result<(), String> {
        HostWebView::set_bounds(&self.0, x, y, width, height)
    }
    #[inline(always)]
    fn set_visible(&self, visible: bool) -> Result<(), String> {
        HostWebView::set_visible(&self.0, visible)
    }
    #[inline(always)]
    fn close(&self) {
        HostWebView::close(&self.0)
    }
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
#[repr(transparent)]
pub struct StaticExec(pub NativeExec);
#[cfg(any(target_os = "linux", target_os = "windows"))]
impl StaticExec {
    #[inline(always)]
    pub fn native_abi(&self) -> HostAbi { HostExec::native_abi(&self.0) }
    #[inline(always)]
    pub fn page_size(&self) -> usize { HostExec::page_size(&self.0) }
    #[inline(always)]
    pub fn alloc_pages(&self, len: usize, prot: MemProt) -> Result<*mut u8, String> { HostExec::alloc_pages(&self.0, len, prot) }
    /// # Safety
    /// Same safety invariants as [`HostExec::protect_pages`].
    #[inline(always)]
    pub unsafe fn protect_pages(&self, ptr: *mut u8, len: usize, prot: MemProt) -> Result<(), String> {
        unsafe { HostExec::protect_pages(&self.0, ptr, len, prot) }
    }
    /// # Safety
    /// Same safety invariants as [`HostExec::free_pages`].
    #[inline(always)]
    pub unsafe fn free_pages(&self, ptr: *mut u8, len: usize) -> Result<(), String> {
        unsafe { HostExec::free_pages(&self.0, ptr, len) }
    }
    #[inline(always)]
    pub fn map_file_view(&self, file: &File, offset: u64, len: usize, prot: MemProt) -> Result<FileMapping, String> {
        HostExec::map_file_view(&self.0, file, offset, len, prot)
    }
    #[inline(always)]
    pub fn install_fault_handler(&self, handler: FaultHandler) -> Result<(), String> { HostExec::install_fault_handler(&self.0, handler) }
    #[inline(always)]
    pub fn install_thread_alt_stack(&self, stack_bytes: usize) -> Result<AltStackGuard, String> { HostExec::install_thread_alt_stack(&self.0, stack_bytes) }
    #[inline(always)]
    pub fn set_darwin_tls_base(&self, base: *mut usize) -> Result<(), String> { HostExec::set_darwin_tls_base(&self.0, base) }
    #[inline(always)]
    pub fn get_darwin_tls_base(&self) -> *mut usize { HostExec::get_darwin_tls_base(&self.0) }
    #[inline(always)]
    pub fn open_library(&self, name: &str, global: bool) -> Result<LibHandle, String> { HostExec::open_library(&self.0, name, global) }
    #[inline(always)]
    pub fn get_symbol(&self, lib: LibHandle, symbol: &str) -> Option<usize> { HostExec::get_symbol(&self.0, lib, symbol) }
    #[inline(always)]
    pub fn close_library(&self, lib: LibHandle) { HostExec::close_library(&self.0, lib) }
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
#[repr(transparent)]
pub struct StaticOs(pub NativeOs);
#[cfg(any(target_os = "linux", target_os = "windows"))]
impl StaticOs {
    #[inline(always)]
    pub fn watch_directory(&self, path: &Path, recursive: bool) -> Result<StaticFsWatcher, String> {
        HostOs::watch_directory(&self.0, path, recursive).map(StaticFsWatcher)
    }
    #[inline(always)]
    pub fn create_poller(&self) -> Result<StaticPoller, String> {
        HostOs::create_poller(&self.0).map(StaticPoller)
    }
    #[inline(always)]
    pub fn create_ipc_server(&self, name: &str) -> Result<StaticIpc, String> {
        HostOs::create_ipc_server(&self.0, name).map(StaticIpc)
    }
    #[inline(always)]
    pub fn connect_ipc(&self, name: &str) -> Result<StaticIpc, String> {
        HostOs::connect_ipc(&self.0, name).map(StaticIpc)
    }
    #[inline(always)]
    pub fn create_signal_event(&self) -> Result<StaticSignal, String> {
        HostOs::create_signal_event(&self.0).map(StaticSignal)
    }
    #[inline(always)]
    pub fn system_info(&self) -> HostSystemInfo { HostOs::system_info(&self.0) }
    #[inline(always)]
    pub fn process_memory_stats(&self) -> ProcessMemoryStats { HostOs::process_memory_stats(&self.0) }
    #[inline(always)]
    pub fn power_status(&self) -> PowerStatus { HostOs::power_status(&self.0) }
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
#[repr(transparent)]
pub struct StaticWindow(pub NativeWindow);
#[cfg(any(target_os = "linux", target_os = "windows"))]
impl StaticWindow {
    #[inline(always)]
    pub fn enumerate_displays(&self) -> Vec<HostDisplay> { HostWindow::enumerate_displays(&self.0) }
    #[inline(always)]
    pub fn create_window(&self, desc: &WindowDesc) -> Result<WindowHandle, String> { HostWindow::create_window(&self.0, desc) }
    #[inline(always)]
    pub fn destroy_window(&self, window: WindowHandle) { HostWindow::destroy_window(&self.0, window) }
    #[inline(always)]
    pub fn native_handle(&self, window: WindowHandle) -> Option<NativeWindowHandle> { HostWindow::native_handle(&self.0, window) }
    #[inline(always)]
    pub fn set_title(&self, window: WindowHandle, title: &str) { HostWindow::set_title(&self.0, window, title) }
    #[inline(always)]
    pub fn set_frame(&self, window: WindowHandle, x: i32, y: i32, width: u32, height: u32) { HostWindow::set_frame(&self.0, window, x, y, width, height) }
    #[inline(always)]
    pub fn set_visible(&self, window: WindowHandle, visible: bool) { HostWindow::set_visible(&self.0, window, visible) }
    #[inline(always)]
    pub fn focus(&self, window: WindowHandle) { HostWindow::focus(&self.0, window) }
    #[inline(always)]
    pub fn set_cursor(&self, window: WindowHandle, cursor: CursorShape) { HostWindow::set_cursor(&self.0, window, cursor) }
    #[inline(always)]
    pub fn set_ime_rect(&self, window: WindowHandle, rect: ImeRect) { HostWindow::set_ime_rect(&self.0, window, rect) }
    #[inline(always)]
    pub fn present_rgba(&self, window: WindowHandle, width: u32, height: u32, rgba: &[u8]) -> Result<(), String> {
        HostWindow::present_rgba(&self.0, window, width, height, rgba)
    }
    #[inline(always)]
    pub fn poll_events(&self, timeout_ms: u32) -> Vec<WindowEvent> { HostWindow::poll_events(&self.0, timeout_ms) }
    #[inline(always)]
    pub fn clipboard_get_text(&self) -> Option<String> { HostWindow::clipboard_get_text(&self.0) }
    #[inline(always)]
    pub fn clipboard_set_text(&self, text: &str) -> Result<(), String> { HostWindow::clipboard_set_text(&self.0, text) }
    #[inline(always)]
    pub fn clipboard_get_data(&self, mime: &str) -> Option<Vec<u8>> { HostWindow::clipboard_get_data(&self.0, mime) }
    #[inline(always)]
    pub fn clipboard_set_data(&self, mime: &str, data: &[u8]) -> Result<(), String> { HostWindow::clipboard_set_data(&self.0, mime, data) }
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
#[repr(transparent)]
pub struct StaticGpu(pub NativeGpu);
#[cfg(any(target_os = "linux", target_os = "windows"))]
impl StaticGpu {
    #[inline(always)]
    pub fn vulkan_library_name(&self) -> &'static str { HostGpu::vulkan_library_name(&self.0) }
    #[inline(always)]
    pub fn required_instance_extensions(&self) -> &'static [&'static str] { HostGpu::required_instance_extensions(&self.0) }
    /// # Safety
    /// Same safety invariants as [`HostGpu::create_vulkan_surface`].
    #[inline(always)]
    pub unsafe fn create_vulkan_surface(&self, vk_instance: *mut c_void, window: NativeWindowHandle) -> Result<VulkanSurfaceDesc, String> {
        unsafe { HostGpu::create_vulkan_surface(&self.0, vk_instance, window) }
    }
    /// # Safety
    /// Same safety invariants as [`HostGpu::destroy_vulkan_surface`].
    #[inline(always)]
    pub unsafe fn destroy_vulkan_surface(&self, vk_instance: *mut c_void, surface: u64) {
        unsafe { HostGpu::destroy_vulkan_surface(&self.0, vk_instance, surface) }
    }
    #[inline(always)]
    pub fn probe_gpu_adapters(&self) -> Vec<HostGpuAdapter> { HostGpu::probe_gpu_adapters(&self.0) }
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
#[repr(transparent)]
pub struct StaticSurface(pub NativeSurface);
#[cfg(any(target_os = "linux", target_os = "windows"))]
impl StaticSurface {
    #[inline(always)]
    pub fn create_shared_buffer(&self, name: &str, size: usize) -> Result<SharedSurfaceBuffer, String> {
        HostSurface::create_shared_buffer(&self.0, name, size)
    }
    #[inline(always)]
    pub fn import_shared_buffer(&self, handle: SharedHandle, size: usize) -> Result<SharedSurfaceBuffer, String> {
        HostSurface::import_shared_buffer(&self.0, handle, size)
    }
    #[inline(always)]
    pub fn duplicate_handle(&self, handle: SharedHandle) -> Result<SharedHandle, String> {
        HostSurface::duplicate_handle(&self.0, handle)
    }
    #[inline(always)]
    pub fn close_handle(&self, handle: SharedHandle) {
        HostSurface::close_handle(&self.0, handle)
    }
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
#[repr(transparent)]
pub struct StaticAudio(pub NativeAudio);
#[cfg(any(target_os = "linux", target_os = "windows"))]
impl StaticAudio {
    #[inline(always)]
    pub fn backend_name(&self) -> &'static str { HostAudio::backend_name(&self.0) }
    #[inline(always)]
    pub fn enumerate_devices(&self) -> Vec<AudioDeviceDesc> { HostAudio::enumerate_devices(&self.0) }
    #[inline(always)]
    pub fn open_stream(&self, config: &AudioStreamConfig, callback: AudioRenderCallback) -> Result<StaticAudioStream, String> {
        HostAudio::open_stream(&self.0, config, callback).map(StaticAudioStream)
    }
    #[inline(always)]
    pub fn set_device_volume(&self, device_id: &str, volume: f32) -> Result<(), String> {
        HostAudio::set_device_volume(&self.0, device_id, volume)
    }
    #[inline(always)]
    pub fn set_device_mute(&self, device_id: &str, muted: bool) -> Result<(), String> {
        HostAudio::set_device_mute(&self.0, device_id, muted)
    }
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
#[repr(transparent)]
pub struct StaticMedia(pub NativeMedia);
#[cfg(any(target_os = "linux", target_os = "windows"))]
impl StaticMedia {
    #[inline(always)]
    pub fn probe_capabilities(&self) -> MediaCapabilities { HostMedia::probe_capabilities(&self.0) }
    #[inline(always)]
    pub fn create_video_decoder(&self, config: &VideoDecoderConfig) -> Result<StaticVideoDecoder, String> {
        HostMedia::create_video_decoder(&self.0, config).map(StaticVideoDecoder)
    }
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
#[repr(transparent)]
pub struct StaticSecurity(pub NativeSecurity);
#[cfg(any(target_os = "linux", target_os = "windows"))]
impl StaticSecurity {
    #[inline(always)]
    pub fn backend_name(&self) -> &'static str { HostSecurity::backend_name(&self.0) }
    #[inline(always)]
    pub fn random_bytes(&self, dst: &mut [u8]) -> Result<(), String> { HostSecurity::random_bytes(&self.0, dst) }
    #[inline(always)]
    pub fn hash(&self, alg: HashAlg, data: &[u8]) -> Result<Vec<u8>, String> { HostSecurity::hash(&self.0, alg, data) }
    #[inline(always)]
    pub fn hmac(&self, alg: HashAlg, key: &[u8], data: &[u8]) -> Result<Vec<u8>, String> { HostSecurity::hmac(&self.0, alg, key, data) }
    #[inline(always)]
    pub fn pbkdf2_hmac(&self, alg: HashAlg, password: &[u8], salt: &[u8], iterations: u32, out_len: usize) -> Result<Vec<u8>, String> {
        HostSecurity::pbkdf2_hmac(&self.0, alg, password, salt, iterations, out_len)
    }
    #[inline(always)]
    pub fn aes_gcm_seal(&self, key: &[u8], nonce: &[u8], aad: &[u8], plaintext: &[u8]) -> Result<(Vec<u8>, [u8; 16]), String> {
        HostSecurity::aes_gcm_seal(&self.0, key, nonce, aad, plaintext)
    }
    #[inline(always)]
    pub fn aes_gcm_open(&self, key: &[u8], nonce: &[u8], aad: &[u8], ciphertext: &[u8], tag: &[u8; 16]) -> Result<Vec<u8>, String> {
        HostSecurity::aes_gcm_open(&self.0, key, nonce, aad, ciphertext, tag)
    }
    #[inline(always)]
    pub fn protect_data(&self, plaintext: &[u8], entropy: &[u8]) -> Result<Vec<u8>, String> { HostSecurity::protect_data(&self.0, plaintext, entropy) }
    #[inline(always)]
    pub fn unprotect_data(&self, ciphertext: &[u8], entropy: &[u8]) -> Result<Vec<u8>, String> { HostSecurity::unprotect_data(&self.0, ciphertext, entropy) }
    #[inline(always)]
    pub fn keychain_available(&self) -> bool { HostSecurity::keychain_available(&self.0) }
    #[inline(always)]
    pub fn keychain_add(&self, item: &KeychainItem) -> Result<(), String> { HostSecurity::keychain_add(&self.0, item) }
    #[inline(always)]
    pub fn keychain_find(&self, query: &KeychainQuery) -> Result<Vec<KeychainItem>, String> { HostSecurity::keychain_find(&self.0, query) }
    #[inline(always)]
    pub fn keychain_update(&self, query: &KeychainQuery, secret: &[u8]) -> Result<(), String> { HostSecurity::keychain_update(&self.0, query, secret) }
    #[inline(always)]
    pub fn keychain_delete(&self, query: &KeychainQuery) -> Result<usize, String> { HostSecurity::keychain_delete(&self.0, query) }
    #[inline(always)]
    pub fn session_info(&self) -> SecuritySessionInfo { HostSecurity::session_info(&self.0) }
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
#[repr(transparent)]
pub struct StaticDesktop(pub NativeDesktop);
#[cfg(any(target_os = "linux", target_os = "windows"))]
impl StaticDesktop {
    #[inline(always)]
    pub fn show_notification(&self, desc: &NotificationDesc) -> Result<u32, String> { HostDesktop::show_notification(&self.0, desc) }
    #[inline(always)]
    pub fn cancel_notification(&self, id: &str) { HostDesktop::cancel_notification(&self.0, id) }
    #[inline(always)]
    pub fn update_now_playing(&self, info: &NowPlayingInfo) -> Result<(), String> { HostDesktop::update_now_playing(&self.0, info) }
    #[inline(always)]
    pub fn upsert_tray_item(&self, item: &TrayItemDesc) -> Result<(), String> { HostDesktop::upsert_tray_item(&self.0, item) }
    #[inline(always)]
    pub fn remove_tray_item(&self, id: &str) { HostDesktop::remove_tray_item(&self.0, id) }
    #[inline(always)]
    pub fn open_url(&self, url: &str) -> Result<(), String> { HostDesktop::open_url(&self.0, url) }
    #[inline(always)]
    pub fn open_file_dialog(&self, desc: &FileDialogDesc) -> Result<Vec<PathBuf>, String> { HostDesktop::open_file_dialog(&self.0, desc) }
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
#[repr(transparent)]
pub struct StaticWeb(pub NativeWeb);
#[cfg(any(target_os = "linux", target_os = "windows"))]
impl StaticWeb {
    #[inline(always)]
    pub fn probe_capabilities(&self) -> WebViewCapabilities { HostWeb::probe_capabilities(&self.0) }
    #[inline(always)]
    pub fn create_webview(&self, config: &WebViewConfig) -> Result<StaticWebView, String> {
        HostWeb::create_webview(&self.0, config).map(StaticWebView)
    }
}

/// Process-wide container holding concrete static native host backends (zero `dyn` overhead).
#[cfg(any(target_os = "linux", target_os = "windows"))]
pub struct Platform {
    pub name: &'static str,
    pub exec: StaticExec,
    pub os: StaticOs,
    pub window: StaticWindow,
    pub gpu: StaticGpu,
    pub surface: StaticSurface,
    pub audio: StaticAudio,
    pub media: StaticMedia,
    pub security: StaticSecurity,
    pub desktop: StaticDesktop,
    pub web: StaticWeb,
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
static GLOBAL_PLATFORM: OnceLock<Platform> = OnceLock::new();

#[cfg(target_os = "linux")]
#[inline]
fn build_native_platform() -> Platform {
    crate::linux::native_platform()
}

#[cfg(target_os = "windows")]
#[inline]
fn build_native_platform() -> Platform {
    crate::windows::native_platform()
}

/// Ensures the static native `Platform` singleton is initialized and returns it.
#[cfg(any(target_os = "linux", target_os = "windows"))]
#[inline(always)]
pub fn try_platform() -> Option<&'static Platform> {
    Some(GLOBAL_PLATFORM.get_or_init(build_native_platform))
}

/// Returns the global static native `Platform` singleton with zero vtable indirection.
#[cfg(any(target_os = "linux", target_os = "windows"))]
#[inline(always)]
pub fn platform() -> &'static Platform {
    GLOBAL_PLATFORM.get_or_init(build_native_platform)
}

/// Backwards-compatible explicit initialization helper (no-op if already initialized).
#[cfg(any(target_os = "linux", target_os = "windows"))]
pub fn register_platform(p: Platform) -> Result<&'static Platform, &'static str> {
    match GLOBAL_PLATFORM.set(p) {
        Ok(()) => Ok(platform()),
        Err(_) => Err(platform().name),
    }
}
