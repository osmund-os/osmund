//! `xdg-desktop-portal-osmund`: zero-unsafe OSmund XDG Desktop Portal backend.

#![forbid(unsafe_code)]

mod picker;
mod screencast;
mod screenshot;
mod session;
mod shortcuts;
mod wayland;

use std::collections::HashMap;
use std::process::ExitCode;

use zbus::connection;
use zbus::zvariant::ObjectPath;

use crate::screencast::ScreenCastPortal;
use crate::screenshot::ScreenshotPortal;
use crate::shortcuts::GlobalShortcutsPortal;
use crate::wayland::{connect_wayland, default_wayland_socket};

const BUS_NAME: &str = "org.freedesktop.impl.portal.desktop.osmund";
const OBJECT_PATH: &str = "/org/freedesktop/portal/desktop";

#[tokio::main]
async fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if matches!(args.first().map(String::as_str), Some("-V" | "--version")) {
        println!("xdg-desktop-portal-osmund {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }

    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("xdg-desktop-portal-osmund: {err}");
            ExitCode::FAILURE
        }
    }
}

async fn run() -> zbus::Result<()> {
    let wl = match default_wayland_socket() {
        Some(path) => match connect_wayland(&path).await {
            Ok((bridge, ev_rx)) => {
                let c = &bridge.caps;
                eprintln!(
                    "xdg-desktop-portal-osmund: Wayland globals shortcuts={} capture={} output={} toplevel={}",
                    c.global_shortcuts.is_some(),
                    c.image_copy_capture.is_some(),
                    c.output_capture_source.is_some(),
                    c.toplevel_capture_source.is_some(),
                );
                Some((bridge, ev_rx))
            }
            Err(err) => {
                eprintln!("xdg-desktop-portal-osmund: Wayland bridge unavailable ({err})");
                None
            }
        },
        None => None,
    };

    let (bridge, ev_rx) = match wl {
        Some((b, rx)) => (Some(b), Some(rx)),
        None => (None, None),
    };

    let conn = connection::Builder::session()?
        .name(BUS_NAME)?
        .serve_at(OBJECT_PATH, ScreenshotPortal)?
        .serve_at(OBJECT_PATH, ScreenCastPortal::new())?
        .serve_at(OBJECT_PATH, GlobalShortcutsPortal::new(bridge))?
        .build()
        .await?;

    if let Some(mut rx) = ev_rx {
        let server = conn.object_server().clone();
        tokio::spawn(async move {
            while let Some(ev) = rx.recv().await {
                if let Ok(iface) = server.interface::<_, GlobalShortcutsPortal>(OBJECT_PATH).await
                    && let Ok(sh) = ObjectPath::try_from(ev.session_handle.as_str())
                {
                    let emitter = iface.signal_emitter();
                    if ev.pressed {
                        let _ = GlobalShortcutsPortal::activated(
                            emitter,
                            sh,
                            &ev.shortcut_id,
                            ev.timestamp,
                            HashMap::new(),
                        )
                        .await;
                    } else {
                        let _ = GlobalShortcutsPortal::deactivated(
                            emitter,
                            sh,
                            &ev.shortcut_id,
                            ev.timestamp,
                            HashMap::new(),
                        )
                        .await;
                    }
                }
            }
        });
    }

    let _ = tokio::signal::ctrl_c().await;
    Ok(())
}
