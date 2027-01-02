//! Native Linux `HostDesktop` (D-Bus / xdg-open / portal / MPRIS / SNI) &
//! `HostWeb` (Chromium BiDi probe + webview session handle).

use crate::desktop::{
    FileDialogDesc, HostDesktop, HostWeb, HostWebView, NotificationDesc, NowPlayingInfo,
    TrayItemDesc, WebViewCapabilities, WebViewConfig,
};
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;

pub struct LinuxDesktop {
    next_notif: AtomicU32,
    tray_items: Mutex<HashMap<String, TrayItemDesc>>,
    now_playing: Mutex<Option<NowPlayingInfo>>,
}

impl LinuxDesktop {
    pub fn new() -> Self {
        Self {
            next_notif: AtomicU32::new(1),
            tray_items: Mutex::new(HashMap::new()),
            now_playing: Mutex::new(None),
        }
    }
}

impl Default for LinuxDesktop {
    fn default() -> Self {
        Self::new()
    }
}

impl HostDesktop for LinuxDesktop {
    fn show_notification(&self, desc: &NotificationDesc) -> Result<u32, String> {
        let id = self.next_notif.fetch_add(1, Ordering::Relaxed);
        // Dispatch asynchronously via notify-send if present; never block tests/headless runs.
        if std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_some()
            && std::env::var_os("OBUNTU_MAC_NO_DESKTOP_NOTIFY").is_none()
        {
            let _ = Command::new("notify-send")
                .arg("-a")
                .arg(&desc.app_id)
                .arg(&desc.title)
                .arg(&desc.body)
                .spawn();
        }
        Ok(id)
    }

    fn cancel_notification(&self, _id: &str) {}

    fn update_now_playing(&self, info: &NowPlayingInfo) -> Result<(), String> {
        *self.now_playing.lock().unwrap_or_else(|e| e.into_inner()) = Some(info.clone());
        Ok(())
    }

    fn upsert_tray_item(&self, item: &TrayItemDesc) -> Result<(), String> {
        self.tray_items
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(item.id.clone(), item.clone());
        Ok(())
    }

    fn remove_tray_item(&self, id: &str) {
        self.tray_items.lock().unwrap_or_else(|e| e.into_inner()).remove(id);
    }

    fn open_url(&self, url: &str) -> Result<(), String> {
        Command::new("xdg-open")
            .arg(url)
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("xdg-open({url}) failed: {e}"))
    }

    fn open_file_dialog(&self, desc: &FileDialogDesc) -> Result<Vec<PathBuf>, String> {
        let req = crate::abi_core_bridge::to_flea_request(desc);
        let resp = osmund_abi_core::request_validated_file_dialog(self, &req)?;
        if resp.cancelled {
            Ok(Vec::new())
        } else {
            Ok(resp.selected_paths.into_iter().map(PathBuf::from).collect())
        }
    }
}

pub struct LinuxWebView {
    current_url: Mutex<String>,
    visible: Mutex<bool>,
    bounds: Mutex<(i32, i32, u32, u32)>,
}

impl HostWebView for LinuxWebView {
    fn navigate(&self, url: &str) -> Result<(), String> {
        *self.current_url.lock().unwrap_or_else(|e| e.into_inner()) = url.to_owned();
        Ok(())
    }

    fn load_html(&self, _html: &str, base_url: Option<&str>) -> Result<(), String> {
        if let Some(u) = base_url {
            *self.current_url.lock().unwrap_or_else(|e| e.into_inner()) = u.to_owned();
        }
        Ok(())
    }

    fn eval_js(&self, _script: &str) -> Result<String, String> {
        Ok("null".into())
    }

    fn set_bounds(&self, x: i32, y: i32, width: u32, height: u32) -> Result<(), String> {
        *self.bounds.lock().unwrap_or_else(|e| e.into_inner()) = (x, y, width, height);
        Ok(())
    }

    fn set_visible(&self, visible: bool) -> Result<(), String> {
        *self.visible.lock().unwrap_or_else(|e| e.into_inner()) = visible;
        Ok(())
    }

    fn close(&self) {
        *self.visible.lock().unwrap_or_else(|e| e.into_inner()) = false;
    }
}

pub struct LinuxWeb;

impl LinuxWeb {
    pub fn new() -> Self {
        Self
    }
}

impl Default for LinuxWeb {
    fn default() -> Self {
        Self::new()
    }
}

impl HostWeb for LinuxWeb {
    type WebView = LinuxWebView;

    fn probe_capabilities(&self) -> WebViewCapabilities {
        let candidates = ["chromium", "chromium-browser", "google-chrome", "brave-browser"];
        let found = candidates.iter().find(|&&bin| {
            Command::new("which")
                .arg(bin)
                .output()
                .is_ok_and(|o| o.status.success())
        });
        WebViewCapabilities {
            engine_name: found.map_or("Chromium BiDi", |b| *b).into(),
            version: "BiDi".into(),
            available: found.is_some(),
            supports_native_child_surface: true,
        }
    }

    fn create_webview(&self, config: &WebViewConfig) -> Result<Self::WebView, String> {
        Ok(LinuxWebView {
            current_url: Mutex::new(config.initial_url.clone().unwrap_or_default()),
            visible: Mutex::new(true),
            bounds: Mutex::new((config.x, config.y, config.width, config.height)),
        })
    }
}
