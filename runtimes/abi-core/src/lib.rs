//! `osmund-abi-core`: ZERO-COST compile-time contract ONLY (zero `dyn`, zero vtables,
//! zero heap allocations, zero runtime wrapper overhead).
//!
//! `mac-aot` and `win-aot` call Vulkan/Wayland/PipeWire/Win32/DX12 directly via static
//! monomorphised associated types (`#[inline(always)]`) so LLVM emits identical machine
//! code to hand-written OS calls.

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

/// Zero-cost static host adapter (associated types -> full monomorphisation & LLVM inlining).
pub trait RuntimeHostAdapter {
    type Surface: SurfaceBackend;
    type Audio: AudioBackend;

    const HOST_OS: OsKind;

    fn supports_format(fmt: GuestBinaryFormat) -> bool;
    fn surface(&self) -> &Self::Surface;
    fn audio(&self) -> &Self::Audio;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guest_formats_are_distinct() {
        assert_ne!(GuestBinaryFormat::MachO, GuestBinaryFormat::Pe32Plus);
    }
}
