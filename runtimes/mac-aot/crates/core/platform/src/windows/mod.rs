//! Native Windows platform backend assembling all 8 static host delegates (zero `dyn`).

pub mod audio;
pub mod desktop;
pub mod exec;
pub mod gpu;
pub mod media;
pub mod os;
pub mod security;
pub mod win32_ffi;
pub mod window;

use crate::registry::{
    Platform, StaticAudio, StaticDesktop, StaticExec, StaticGpu, StaticMedia, StaticOs,
    StaticSecurity, StaticSurface, StaticWeb, StaticWindow,
};

/// Build the complete native Windows `Platform` static backend bundle (zero `dyn`).
pub fn native_platform() -> Platform {
    Platform {
        name: "windows-native",
        exec: StaticExec(exec::WindowsExec::new()),
        os: StaticOs(os::WindowsOs::new()),
        window: StaticWindow(window::WindowsWindow::new()),
        gpu: StaticGpu(gpu::WindowsGpu::new()),
        surface: StaticSurface(gpu::WindowsSurface::new()),
        audio: StaticAudio(audio::WindowsAudio::new()),
        media: StaticMedia(media::WindowsMedia::new()),
        security: StaticSecurity(security::WindowsSecurity::new()),
        desktop: StaticDesktop(desktop::WindowsDesktop::new()),
        web: StaticWeb(desktop::WindowsWeb::new()),
    }
}
