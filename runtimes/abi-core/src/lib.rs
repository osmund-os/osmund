//! `osmund-abi-core`: shared zero-Wine host adapter traits implemented once per host OS
//! (Wayland/Vulkan/PipeWire on Linux, Win32/DX12/WASAPI on Windows) and consumed by both
//! `runtimes/mac-aot` (macOS `.app`) and `runtimes/win-aot` (Windows `.exe`/`.msi`).

use osmund_core::OsKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuestBinaryFormat {
    MachO,
    Pe32Plus,
    Elf64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SurfaceSpec {
    pub width: u32,
    pub height: u32,
    pub hidpi_scale_milli: u32,
}

pub trait SurfaceBackend {
    fn backend_name(&self) -> &'static str;
    fn create_surface(&self, title: &str, spec: SurfaceSpec) -> Result<u64, String>;
    fn destroy_surface(&self, handle: u64) -> Result<(), String>;
}

pub trait AudioBackend {
    fn backend_name(&self) -> &'static str;
    fn sample_rate_hz(&self) -> u32;
}

/// Host platform adapter injected into both `mac-aot` and `win-aot`.
pub trait RuntimeHostAdapter {
    fn host_os(&self) -> OsKind;
    fn supports_format(&self, fmt: GuestBinaryFormat) -> bool;
    fn surface(&self) -> &dyn SurfaceBackend;
    fn audio(&self) -> &dyn AudioBackend;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guest_formats_are_distinct() {
        assert_ne!(GuestBinaryFormat::MachO, GuestBinaryFormat::Pe32Plus);
    }
}
