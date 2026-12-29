//! `HostDesktop` & `HostWeb`: OS desktop integration (notifications, now-playing media controls,
//! system tray, file dialogs, URL opening) and native embedded WebViews (BiDi/Chromium vs WebView2).

use crate::window::NativeWindowHandle;
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct NotificationDesc {
    pub id: String,
    pub app_id: String,
    pub title: String,
    pub subtitle: String,
    pub body: String,
    pub icon: Option<String>,
    pub silent: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaybackState {
    Stopped,
    Playing,
    Paused,
}

#[derive(Debug, Clone)]
pub struct NowPlayingInfo {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_secs: f64,
    pub position_secs: f64,
    pub state: PlaybackState,
}

#[derive(Debug, Clone)]
pub struct TrayItemDesc {
    pub id: String,
    pub title: String,
    pub tooltip: String,
    pub icon_rgba: Option<(u32, u32, Vec<u8>)>,
}

#[derive(Debug, Clone)]
pub struct FileDialogDesc {
    pub title: String,
    pub save: bool,
    pub multiple: bool,
    pub directories: bool,
    pub initial_dir: Option<PathBuf>,
    pub filters: Vec<(String, Vec<String>)>,
}

/// Narrow Host Desktop delegate (D-Bus/portal/MPRIS/SNI vs WinRT Toast/SMTC/Tray/Shell).
pub trait HostDesktop: Send + Sync + 'static {
    fn show_notification(&self, desc: &NotificationDesc) -> Result<u32, String>;
    fn cancel_notification(&self, id: &str);
    fn update_now_playing(&self, info: &NowPlayingInfo) -> Result<(), String>;
    fn upsert_tray_item(&self, item: &TrayItemDesc) -> Result<(), String>;
    fn remove_tray_item(&self, id: &str);
    fn open_url(&self, url: &str) -> Result<(), String>;
    fn open_file_dialog(&self, desc: &FileDialogDesc) -> Result<Vec<PathBuf>, String>;
}

#[derive(Debug, Clone)]
pub struct WebViewCapabilities {
    pub engine_name: String,
    pub version: String,
    pub available: bool,
    pub supports_native_child_surface: bool,
}

#[derive(Debug, Clone)]
pub struct WebViewConfig {
    pub parent: NativeWindowHandle,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub user_agent: Option<String>,
    pub user_data_dir: Option<PathBuf>,
    pub initial_url: Option<String>,
}

pub trait HostWebView: Send + Sync {
    fn navigate(&self, url: &str) -> Result<(), String>;
    fn load_html(&self, html: &str, base_url: Option<&str>) -> Result<(), String>;
    fn eval_js(&self, script: &str) -> Result<String, String>;
    fn set_bounds(&self, x: i32, y: i32, width: u32, height: u32) -> Result<(), String>;
    fn set_visible(&self, visible: bool) -> Result<(), String>;
    fn close(&self);
}

/// Narrow Host Web delegate (Chromium/BiDi vs Edge WebView2) — zero-cost static WebView type.
pub trait HostWeb: Send + Sync + 'static {
    type WebView: HostWebView;

    fn probe_capabilities(&self) -> WebViewCapabilities;
    fn create_webview(&self, config: &WebViewConfig) -> Result<Self::WebView, String>;
}
