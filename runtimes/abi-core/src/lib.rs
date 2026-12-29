#![forbid(unsafe_code)]
//! `osmund-abi-core`: ZERO-COST compile-time contract ONLY (zero `dyn`, zero vtables,
//! zero heap allocations, zero runtime wrapper overhead).
//!
//! `mac-aot` and `win-aot` call Vulkan/Wayland/PipeWire/Win32/DX12 directly via static
//! monomorphised associated types (`#[inline(always)]`) so LLVM emits identical machine
//! code to hand-written OS calls.

use osmund_core::OsKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GuestBinaryFormat {
    MachO,
    Pe32Plus,
    Elf64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SurfaceSpec {
    pub width: u32,
    pub height: u32,
    pub hidpi_scale_milli: u32,
}

impl SurfaceSpec {
    #[inline]
    pub const fn is_valid(self) -> bool {
        self.width > 0 && self.height > 0 && self.hidpi_scale_milli > 0
    }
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

/// Zero-`dyn` helper that validates `spec` and creates a surface via static dispatch.
#[inline]
pub fn create_validated_surface<H: RuntimeHostAdapter>(
    host: &H,
    title: &str,
    spec: SurfaceSpec,
) -> Result<u64, String> {
    if !spec.is_valid() {
        return Err("invalid surface spec: dimensions and hidpi scale must be non-zero".into());
    }
    host.surface().create_surface(title, spec)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    struct MockSurface {
        next_handle: Cell<u64>,
        destroyed: Cell<u64>,
    }
    impl SurfaceBackend for MockSurface {
        fn backend_name(&self) -> &'static str {
            "wayland-vulkan"
        }
        fn create_surface(&self, _title: &str, _spec: SurfaceSpec) -> Result<u64, String> {
            let h = self.next_handle.get();
            self.next_handle.set(h + 1);
            Ok(h)
        }
        fn destroy_surface(&self, handle: u64) -> Result<(), String> {
            self.destroyed.set(handle);
            Ok(())
        }
    }

    struct MockAudio;
    impl AudioBackend for MockAudio {
        fn backend_name(&self) -> &'static str {
            "pipewire"
        }
        fn sample_rate_hz(&self) -> u32 {
            48_000
        }
    }

    struct LinuxHost {
        surface: MockSurface,
        audio: MockAudio,
    }
    impl RuntimeHostAdapter for LinuxHost {
        type Surface = MockSurface;
        type Audio = MockAudio;
        const HOST_OS: OsKind = OsKind::Linux;

        fn supports_format(fmt: GuestBinaryFormat) -> bool {
            matches!(fmt, GuestBinaryFormat::MachO | GuestBinaryFormat::Pe32Plus)
        }
        fn surface(&self) -> &Self::Surface {
            &self.surface
        }
        fn audio(&self) -> &Self::Audio {
            &self.audio
        }
    }

    #[test]
    fn guest_formats_are_distinct() {
        assert_ne!(GuestBinaryFormat::MachO, GuestBinaryFormat::Pe32Plus);
        assert_ne!(GuestBinaryFormat::Pe32Plus, GuestBinaryFormat::Elf64);
    }

    #[test]
    fn static_host_adapter_creates_and_destroys_surfaces_without_dyn() {
        let host = LinuxHost {
            surface: MockSurface {
                next_handle: Cell::new(1),
                destroyed: Cell::new(0),
            },
            audio: MockAudio,
        };
        assert_eq!(LinuxHost::HOST_OS, OsKind::Linux);
        assert!(LinuxHost::supports_format(GuestBinaryFormat::MachO));
        assert!(LinuxHost::supports_format(GuestBinaryFormat::Pe32Plus));
        assert!(!LinuxHost::supports_format(GuestBinaryFormat::Elf64));
        assert_eq!(host.audio().sample_rate_hz(), 48_000);

        let invalid = SurfaceSpec {
            width: 0,
            height: 720,
            hidpi_scale_milli: 1000,
        };
        assert!(create_validated_surface(&host, "bad", invalid).is_err());

        let valid = SurfaceSpec {
            width: 1280,
            height: 720,
            hidpi_scale_milli: 2000,
        };
        let handle = create_validated_surface(&host, "OSmund App", valid).unwrap();
        assert_eq!(handle, 1);
        host.surface().destroy_surface(handle).unwrap();
        assert_eq!(host.surface().destroyed.get(), 1);
    }
}
