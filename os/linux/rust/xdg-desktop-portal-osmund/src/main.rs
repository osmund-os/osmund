//! `xdg-desktop-portal-osmund`: zero-unsafe OSmund XDG Desktop Portal backend.

#![forbid(unsafe_code)]

mod picker;
mod screencast;
mod screenshot;
mod session;
mod shortcuts;

use std::process::ExitCode;

use zbus::connection;

use crate::screencast::ScreenCastPortal;
use crate::screenshot::ScreenshotPortal;
use crate::shortcuts::GlobalShortcutsPortal;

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
    let _conn = connection::Builder::session()?
        .name(BUS_NAME)?
        .serve_at(OBJECT_PATH, ScreenshotPortal)?
        .serve_at(OBJECT_PATH, ScreenCastPortal::new())?
        .serve_at(OBJECT_PATH, GlobalShortcutsPortal::new())?
        .build()
        .await?;

    let _ = tokio::signal::ctrl_c().await;
    Ok(())
}
